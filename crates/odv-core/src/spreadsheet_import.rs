use std::collections::{BTreeMap, BTreeSet, VecDeque};

use thiserror::Error;

use crate::ast::{BlockNode, NodeId, Visibility};
use crate::model::calc::{
    CalcModel, CalcNumber, CalcScalar, Dimension, MetricAxis, MetricSpec, PivotSpec, SparseInput,
};
use crate::model::lists::{
    ColumnType, ListViewSpec, StructuredList, TypedColumn, TypedRecord, TypedValue,
};

const MAX_SPREADSHEET_BYTES: usize = 64 * 1024 * 1024;
const MAX_CELLS_PER_IMPORT: usize = 200_000;
const MAX_ISLAND_CELLS: usize = 50_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpreadsheetFormat {
    Xlsx,
    Ods,
}

#[derive(Debug, Error)]
pub enum SpreadsheetImportError {
    #[error("Unsupported or invalid spreadsheet format: {0}")]
    InvalidFormat(String),
    #[error("Spreadsheet is password-protected (encrypted)")]
    Encrypted,
    #[error("Spreadsheet exceeds size limits: {0}")]
    TooLarge(String),
    #[error("Failed to parse spreadsheet: {0}")]
    Parse(String),
    #[error("No tables or data islands detected in spreadsheet")]
    NoTablesDetected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableSourceKind {
    NamedTable,
    ContiguousIsland,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcPromotionSuggestion {
    pub row_dimension_name: String,
    pub col_dimension_name: String,
    pub row_items: Vec<String>,
    pub col_items: Vec<String>,
    pub suggested_metric_name: String,
    pub detected_formula_hints: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcPromotionConfig {
    pub model_id: String,
    pub title: String,
    pub row_dimension_name: String,
    pub col_dimension_name: String,
    pub metric_name: String,
    pub global_formulas: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportDestination {
    SemanticTable,
    StructuredList,
    CalcModel(CalcPromotionConfig),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableImportSelection {
    pub candidate_id: String,
    pub destination: ImportDestination,
    pub title_override: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawCellValue {
    Empty,
    Number(CalcNumber),
    Text(String),
    Bool(bool),
    Date(String),
    Currency(CalcNumber, Option<String>),
    Url(String),
}

impl RawCellValue {
    fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Text(s) | Self::Date(s) | Self::Url(s) => s.trim().is_empty(),
            _ => false,
        }
    }

    fn display_text(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Number(n) => CalcScalar::Number(*n).format_display(None, None),
            Self::Currency(n, cur) => {
                CalcScalar::Number(*n).format_display(Some("#,##0.00"), cur.as_deref())
            }
            Self::Text(s) | Self::Date(s) | Self::Url(s) => s.clone(),
            Self::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedTable {
    pub id: String,
    pub sheet_name: String,
    pub name: String,
    pub source_kind: TableSourceKind,
    pub range_label: String,
    pub headers: Vec<String>,
    pub inferred_columns: Vec<TypedColumn>,
    pub rows: Vec<Vec<RawCellValue>>,
    pub row_count: usize,
    pub col_count: usize,
    pub calc_promotion_hint: Option<CalcPromotionSuggestion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpreadsheetInspection {
    pub format: SpreadsheetFormat,
    pub candidates: Vec<DetectedTable>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct RawCellEntry {
    value: RawCellValue,
    formula: Option<String>,
}

type CellGrid = BTreeMap<(u32, u32), RawCellEntry>;

pub fn inspect_spreadsheet_bytes(
    bytes: &[u8],
) -> Result<SpreadsheetInspection, SpreadsheetImportError> {
    if bytes.is_empty() {
        return Err(SpreadsheetImportError::InvalidFormat("Empty file".into()));
    }
    if bytes.len() > MAX_SPREADSHEET_BYTES {
        return Err(SpreadsheetImportError::TooLarge(format!(
            "File size {} exceeds {} bytes",
            bytes.len(),
            MAX_SPREADSHEET_BYTES
        )));
    }
    if craft_ods::is_ods(bytes) {
        return inspect_ods_bytes(bytes);
    }
    match gridcraft_xlsx::sniff(bytes) {
        gridcraft_xlsx::Format::Ods => inspect_ods_bytes(bytes),
        gridcraft_xlsx::Format::Xlsx => inspect_xlsx_bytes(bytes),
        gridcraft_xlsx::Format::Encrypted => Err(SpreadsheetImportError::Encrypted),
        other => Err(SpreadsheetImportError::InvalidFormat(format!(
            "Expected .xlsx or .ods spreadsheet, got {other:?}"
        ))),
    }
}

pub fn inspect_xlsx_bytes(bytes: &[u8]) -> Result<SpreadsheetInspection, SpreadsheetImportError> {
    if bytes.is_empty() {
        return Err(SpreadsheetImportError::InvalidFormat("Empty file".into()));
    }
    if bytes.len() > MAX_SPREADSHEET_BYTES {
        return Err(SpreadsheetImportError::TooLarge(format!(
            "XLSX exceeds {} bytes",
            MAX_SPREADSHEET_BYTES
        )));
    }
    match gridcraft_xlsx::sniff(bytes) {
        gridcraft_xlsx::Format::Encrypted => return Err(SpreadsheetImportError::Encrypted),
        gridcraft_xlsx::Format::Xlsx => {}
        other => {
            return Err(SpreadsheetImportError::InvalidFormat(format!(
                "Not an .xlsx package ({other:?})"
            )));
        }
    }

    let (workbook, report) = gridcraft_xlsx::read_xlsx(bytes).map_err(|err| match err {
        gridcraft_xlsx::IoError::TooLarge(msg) => SpreadsheetImportError::TooLarge(msg),
        gridcraft_xlsx::IoError::Zip(msg) | gridcraft_xlsx::IoError::Xml(msg) => {
            SpreadsheetImportError::Parse(msg)
        }
        gridcraft_xlsx::IoError::Format(msg) => SpreadsheetImportError::InvalidFormat(msg),
    })?;

    let mut candidates = Vec::new();
    for (sheet_idx, sheet) in workbook.sheets.iter().enumerate() {
        let mut grid: CellGrid = BTreeMap::new();
        for (coord, cell) in sheet.cells.iter() {
            if grid.len() >= MAX_CELLS_PER_IMPORT {
                break;
            }
            let raw = gridcraft_value_to_raw(&cell.value);
            let formula = cell.formula.as_ref().map(|f| f.text.clone());
            if !raw.is_empty() || formula.is_some() {
                grid.insert(
                    (coord.row, coord.col),
                    RawCellEntry {
                        value: raw,
                        formula,
                    },
                );
            }
        }

        let mut covered: BTreeSet<(u32, u32)> = BTreeSet::new();
        for (t_idx, tbl) in sheet.tables.iter().enumerate() {
            let r0 = tbl.range.start.row;
            let c0 = tbl.range.start.col;
            let r1 = tbl.range.end.row;
            let c1 = tbl.range.end.col;
            if r1 < r0 || c1 < c0 {
                continue;
            }
            let cells = (r1 - r0 + 1) as usize * (c1 - c0 + 1) as usize;
            if cells > MAX_ISLAND_CELLS {
                continue;
            }
            for r in r0..=r1 {
                for c in c0..=c1 {
                    covered.insert((r, c));
                }
            }
            let explicit_headers = if tbl.header_row && !tbl.columns.is_empty() {
                Some(
                    tbl.columns
                        .iter()
                        .map(|col| col.name.clone())
                        .collect::<Vec<_>>(),
                )
            } else {
                None
            };
            let table_name = if tbl.name.trim().is_empty() {
                format!("{} Table {}", sheet.name, t_idx + 1)
            } else {
                tbl.name.clone()
            };
            if let Some(cand) = build_candidate_from_rect(RectParams {
                id: format!("xlsx-s{sheet_idx}-t{t_idx}"),
                sheet_name: &sheet.name,
                name: table_name,
                source_kind: TableSourceKind::NamedTable,
                r0,
                c0,
                r1,
                c1,
                grid: &grid,
                explicit_headers,
                first_row_is_header: tbl.header_row,
            }) {
                candidates.push(cand);
            }
        }

        let islands = extract_contiguous_islands(&grid, &covered);
        for (i_idx, (r0, c0, r1, c1)) in islands.into_iter().enumerate() {
            let table_name = format!("{} #{}", sheet.name, i_idx + 1);
            if let Some(cand) = build_candidate_from_rect(RectParams {
                id: format!("xlsx-s{sheet_idx}-i{i_idx}"),
                sheet_name: &sheet.name,
                name: table_name,
                source_kind: TableSourceKind::ContiguousIsland,
                r0,
                c0,
                r1,
                c1,
                grid: &grid,
                explicit_headers: None,
                first_row_is_header: true,
            }) {
                candidates.push(cand);
            }
        }
    }

    if candidates.is_empty() {
        return Err(SpreadsheetImportError::NoTablesDetected);
    }

    Ok(SpreadsheetInspection {
        format: SpreadsheetFormat::Xlsx,
        candidates,
        warnings: report.warnings,
    })
}

pub fn inspect_ods_bytes(bytes: &[u8]) -> Result<SpreadsheetInspection, SpreadsheetImportError> {
    if bytes.is_empty() {
        return Err(SpreadsheetImportError::InvalidFormat("Empty file".into()));
    }
    if bytes.len() > MAX_SPREADSHEET_BYTES {
        return Err(SpreadsheetImportError::TooLarge(format!(
            "ODS exceeds {} bytes",
            MAX_SPREADSHEET_BYTES
        )));
    }

    let opts = craft_ods::Options {
        max_cells: MAX_CELLS_PER_IMPORT as u64,
        max_merges: 20_000,
        max_text: 16 << 20,
        truncate_text: false,
        max_cell_text: 65_536,
        ..Default::default()
    };

    let book = craft_ods::read(bytes, &opts).map_err(|err| match err {
        craft_ods::Error::Encrypted => SpreadsheetImportError::Encrypted,
        craft_ods::Error::TooLarge(msg) => SpreadsheetImportError::TooLarge(msg),
        craft_ods::Error::Invalid(msg) => SpreadsheetImportError::InvalidFormat(msg),
        craft_ods::Error::Xml(msg) => SpreadsheetImportError::Parse(msg),
        other => SpreadsheetImportError::Parse(other.to_string()),
    })?;

    let mut candidates = Vec::new();
    let mut warnings = Vec::new();
    if book.text_truncated {
        warnings.push("ODS text truncated at safety limit".into());
    }

    for (sheet_idx, sheet) in book.sheets.iter().enumerate() {
        let mut grid: CellGrid = BTreeMap::new();
        for (coord, cell) in &sheet.cells {
            if cell.covered {
                continue;
            }
            let raw = ods_cell_to_raw(cell);
            let formula = cell.formula.clone();
            if !raw.is_empty() || formula.is_some() {
                grid.insert(
                    (coord.row, coord.col),
                    RawCellEntry {
                        value: raw,
                        formula,
                    },
                );
            }
        }

        let islands = extract_contiguous_islands(&grid, &BTreeSet::new());
        for (i_idx, (r0, c0, r1, c1)) in islands.into_iter().enumerate() {
            let table_name = if i_idx == 0 {
                sheet.name.clone()
            } else {
                format!("{} #{}", sheet.name, i_idx + 1)
            };
            if let Some(cand) = build_candidate_from_rect(RectParams {
                id: format!("ods-s{sheet_idx}-i{i_idx}"),
                sheet_name: &sheet.name,
                name: table_name,
                source_kind: TableSourceKind::ContiguousIsland,
                r0,
                c0,
                r1,
                c1,
                grid: &grid,
                explicit_headers: None,
                first_row_is_header: true,
            }) {
                candidates.push(cand);
            }
        }
    }

    if candidates.is_empty() {
        return Err(SpreadsheetImportError::NoTablesDetected);
    }

    Ok(SpreadsheetInspection {
        format: SpreadsheetFormat::Ods,
        candidates,
        warnings,
    })
}

pub fn build_blocks_for_selections(
    inspection: &SpreadsheetInspection,
    selections: &[TableImportSelection],
    next_id: &mut impl FnMut() -> NodeId,
) -> Result<Vec<BlockNode>, SpreadsheetImportError> {
    let mut blocks = Vec::new();
    for sel in selections {
        let Some(cand) = inspection
            .candidates
            .iter()
            .find(|c| c.id == sel.candidate_id)
        else {
            return Err(SpreadsheetImportError::Parse(format!(
                "Unknown table candidate '{}'",
                sel.candidate_id
            )));
        };
        let title = sel
            .title_override
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .unwrap_or(&cand.name)
            .to_string();

        let id = next_id();
        let block = match &sel.destination {
            ImportDestination::SemanticTable => {
                let rows = cand
                    .rows
                    .iter()
                    .map(|row| row.iter().map(RawCellValue::display_text).collect())
                    .collect();
                BlockNode::Table {
                    id,
                    title: Some(title),
                    headers: cand.headers.clone(),
                    rows,
                    visibility: Visibility::All,
                }
            }
            ImportDestination::StructuredList => {
                let list_id = sanitize_identifier(&title, "list");
                let records = cand
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(r_idx, row)| {
                        let mut cells = BTreeMap::new();
                        for (col, val) in cand.inferred_columns.iter().zip(row.iter()) {
                            let tv = raw_to_typed_value(val, &col.col_type);
                            if !tv.is_empty() {
                                cells.insert(col.id.clone(), tv);
                            }
                        }
                        TypedRecord::new(format!("rec-{}", r_idx + 1), cells)
                    })
                    .collect();

                BlockNode::StructuredList {
                    id,
                    list: StructuredList {
                        id: list_id,
                        title,
                        columns: cand.inferred_columns.clone(),
                        records,
                        default_view: ListViewSpec::default(),
                    },
                    visibility: Visibility::All,
                }
            }
            ImportDestination::CalcModel(cfg) => {
                let model = promote_candidate_to_calc_model(cand, cfg);
                BlockNode::Calc {
                    id,
                    model,
                    visibility: Visibility::All,
                }
            }
        };
        blocks.push(block);
    }
    Ok(blocks)
}

fn promote_candidate_to_calc_model(cand: &DetectedTable, cfg: &CalcPromotionConfig) -> CalcModel {
    let col_items: Vec<String> = cand.headers.iter().skip(1).cloned().collect();
    let mut row_items = Vec::new();
    let mut inputs = Vec::new();

    for (r_idx, row) in cand.rows.iter().enumerate() {
        let row_label = row
            .first()
            .map(RawCellValue::display_text)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Row {}", r_idx + 1));
        if !row_items.contains(&row_label) {
            row_items.push(row_label.clone());
        }
        for (c_idx, col_item) in col_items.iter().enumerate() {
            let Some(cell) = row.get(c_idx + 1) else {
                continue;
            };
            let scalar = raw_to_calc_scalar(cell);
            if scalar != CalcScalar::Empty {
                let mut coord = BTreeMap::new();
                coord.insert(cfg.row_dimension_name.clone(), row_label.clone());
                coord.insert(cfg.col_dimension_name.clone(), col_item.clone());
                inputs.push(SparseInput {
                    metric: cfg.metric_name.clone(),
                    coord,
                    value: scalar,
                });
            }
        }
    }

    let mut metrics = vec![MetricSpec {
        name: cfg.metric_name.clone(),
        dimensions: vec![
            cfg.row_dimension_name.clone(),
            cfg.col_dimension_name.clone(),
        ],
        formula: None,
        number_format: None,
        unit: None,
    }];

    for (name, formula) in &cfg.global_formulas {
        if !name.trim().is_empty() && !formula.trim().is_empty() {
            metrics.push(MetricSpec {
                name: name.trim().to_string(),
                dimensions: vec![
                    cfg.row_dimension_name.clone(),
                    cfg.col_dimension_name.clone(),
                ],
                formula: Some(formula.trim().to_string()),
                number_format: None,
                unit: None,
            });
        }
    }

    CalcModel {
        id: cfg.model_id.clone(),
        title: cfg.title.clone(),
        dimensions: vec![
            Dimension {
                name: cfg.row_dimension_name.clone(),
                items: row_items,
            },
            Dimension {
                name: cfg.col_dimension_name.clone(),
                items: col_items,
            },
        ],
        metrics,
        inputs,
        default_view: PivotSpec {
            rows: vec![cfg.row_dimension_name.clone()],
            columns: vec![cfg.col_dimension_name.clone()],
            filters: BTreeMap::new(),
            metric_axis: MetricAxis::Rows,
            show_totals: true,
        },
        equation_latex: None,
    }
}

fn gridcraft_value_to_raw(val: &gridcraft_core::Value) -> RawCellValue {
    match val {
        gridcraft_core::Value::Empty => RawCellValue::Empty,
        gridcraft_core::Value::Number(n) => {
            if n.is_finite() {
                RawCellValue::Number(CalcNumber::new(*n))
            } else {
                RawCellValue::Empty
            }
        }
        gridcraft_core::Value::Text(s) => {
            let txt = s.to_string();
            if looks_like_url(&txt) {
                RawCellValue::Url(txt)
            } else {
                RawCellValue::Text(txt)
            }
        }
        gridcraft_core::Value::Bool(b) => RawCellValue::Bool(*b),
        gridcraft_core::Value::Error(e) => RawCellValue::Text(e.as_str().to_string()),
        gridcraft_core::Value::Array(arr) => arr
            .data
            .first()
            .map(gridcraft_value_to_raw)
            .unwrap_or(RawCellValue::Empty),
    }
}

fn ods_cell_to_raw(cell: &craft_ods::Cell) -> RawCellValue {
    match cell.value_type {
        Some(craft_ods::ValueType::Currency) => {
            if let Some(craft_ods::Value::Number(n)) = cell.value()
                && n.is_finite()
            {
                return RawCellValue::Currency(CalcNumber::new(n), cell.currency.clone());
            }
        }
        Some(craft_ods::ValueType::Date) => {
            if let Some(raw) = &cell.raw {
                return RawCellValue::Date(raw.clone());
            }
        }
        _ => {}
    }

    match cell.value() {
        Some(craft_ods::Value::Number(n)) if n.is_finite() => {
            RawCellValue::Number(CalcNumber::new(n))
        }
        Some(craft_ods::Value::Bool(b)) => RawCellValue::Bool(b),
        Some(craft_ods::Value::Text(s)) => {
            let txt = s.to_string();
            if looks_like_url(&txt) {
                RawCellValue::Url(txt)
            } else {
                RawCellValue::Text(txt)
            }
        }
        Some(craft_ods::Value::Error(e)) => RawCellValue::Text(e.as_str().to_string()),
        _ => {
            if cell.text.trim().is_empty() {
                RawCellValue::Empty
            } else if looks_like_url(&cell.text) {
                RawCellValue::Url(cell.text.clone())
            } else {
                RawCellValue::Text(cell.text.clone())
            }
        }
    }
}

fn extract_contiguous_islands(
    grid: &CellGrid,
    covered: &BTreeSet<(u32, u32)>,
) -> Vec<(u32, u32, u32, u32)> {
    let mut visited: BTreeSet<(u32, u32)> = covered.clone();
    let mut rects = Vec::new();

    for &(start_r, start_c) in grid.keys() {
        if visited.contains(&(start_r, start_c)) {
            continue;
        }
        let mut queue = VecDeque::new();
        queue.push_back((start_r, start_c));
        visited.insert((start_r, start_c));

        let mut min_r = start_r;
        let mut max_r = start_r;
        let mut min_c = start_c;
        let mut max_c = start_c;
        let mut count = 0usize;

        while let Some((r, c)) = queue.pop_front() {
            count += 1;
            min_r = min_r.min(r);
            max_r = max_r.max(r);
            min_c = min_c.min(c);
            max_c = max_c.max(c);
            if count >= MAX_ISLAND_CELLS {
                break;
            }
            let neighbors = [
                r.checked_sub(1).map(|nr| (nr, c)),
                r.checked_add(1).map(|nr| (nr, c)),
                c.checked_sub(1).map(|nc| (r, nc)),
                c.checked_add(1).map(|nc| (r, nc)),
            ];
            for nb in neighbors.into_iter().flatten() {
                if grid.contains_key(&nb) && visited.insert(nb) {
                    queue.push_back(nb);
                }
            }
        }

        let area = (max_r - min_r + 1) as usize * (max_c - min_c + 1) as usize;
        if area <= MAX_ISLAND_CELLS && (max_r > min_r || max_c > min_c) {
            // Mark all cells inside bounding rectangle as visited so overlapping islands don't duplicate
            for r in min_r..=max_r {
                for c in min_c..=max_c {
                    if grid.contains_key(&(r, c)) {
                        visited.insert((r, c));
                    }
                }
            }
            rects.push((min_r, min_c, max_r, max_c));
        }
    }

    rects
}

struct RectParams<'a> {
    id: String,
    sheet_name: &'a str,
    name: String,
    source_kind: TableSourceKind,
    r0: u32,
    c0: u32,
    r1: u32,
    c1: u32,
    grid: &'a CellGrid,
    explicit_headers: Option<Vec<String>>,
    first_row_is_header: bool,
}

fn build_candidate_from_rect(params: RectParams<'_>) -> Option<DetectedTable> {
    let RectParams {
        id,
        sheet_name,
        name,
        source_kind,
        r0,
        c0,
        r1,
        c1,
        grid,
        explicit_headers,
        first_row_is_header,
    } = params;
    let col_count = (c1 - c0 + 1) as usize;
    if col_count == 0 {
        return None;
    }

    let mut headers = Vec::with_capacity(col_count);
    let data_start_row = if let Some(exp) = explicit_headers {
        for i in 0..col_count {
            let h = exp
                .get(i)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Column {}", i + 1));
            headers.push(h);
        }
        if first_row_is_header { r0 + 1 } else { r0 }
    } else if first_row_is_header && r1 > r0 {
        for c in c0..=c1 {
            let text = grid
                .get(&(r0, c))
                .map(|e| e.value.display_text())
                .unwrap_or_default();
            let h = if text.trim().is_empty() {
                format!("Column {}", (c - c0) + 1)
            } else {
                text.trim().to_string()
            };
            headers.push(h);
        }
        r0 + 1
    } else {
        for c in c0..=c1 {
            headers.push(format!("Column {}", (c - c0) + 1));
        }
        r0
    };

    let mut rows = Vec::new();
    let mut formula_hints = Vec::new();
    for r in data_start_row..=r1 {
        let mut row = Vec::with_capacity(col_count);
        let mut non_empty = false;
        for c in c0..=c1 {
            if let Some(entry) = grid.get(&(r, c)) {
                if !entry.value.is_empty() {
                    non_empty = true;
                }
                if let Some(fml) = &entry.formula
                    && formula_hints.len() < 8
                    && !formula_hints.contains(fml)
                {
                    formula_hints.push(fml.clone());
                }
                row.push(entry.value.clone());
            } else {
                row.push(RawCellValue::Empty);
            }
        }
        if non_empty {
            rows.push(row);
        }
    }

    if rows.is_empty() && headers.is_empty() {
        return None;
    }

    let inferred_columns = infer_columns(&headers, &rows);
    let calc_promotion_hint = detect_calc_promotion(&name, &headers, &rows, formula_hints);
    let range_label = format!(
        "{}!{}{}:{}{}",
        sheet_name,
        col_to_letters(c0),
        r0 + 1,
        col_to_letters(c1),
        r1 + 1
    );

    Some(DetectedTable {
        id,
        sheet_name: sheet_name.to_string(),
        name,
        source_kind,
        range_label,
        headers,
        inferred_columns,
        row_count: rows.len(),
        col_count,
        rows,
        calc_promotion_hint,
    })
}

fn infer_columns(headers: &[String], rows: &[Vec<RawCellValue>]) -> Vec<TypedColumn> {
    let mut used_ids = BTreeSet::new();
    let mut cols = Vec::with_capacity(headers.len());

    for (idx, header) in headers.iter().enumerate() {
        let base_id = sanitize_identifier(header, &format!("col_{}", idx + 1));
        let mut col_id = base_id.clone();
        let mut suffix = 2usize;
        while !used_ids.insert(col_id.clone()) {
            col_id = format!("{base_id}_{suffix}");
            suffix += 1;
        }

        let mut numbers = 0usize;
        let mut currencies = 0usize;
        let mut bools = 0usize;
        let mut dates = 0usize;
        let mut urls = 0usize;
        let mut texts = 0usize;
        let mut currency_unit: Option<String> = None;
        let mut distinct_texts = BTreeSet::new();

        for row in rows {
            let Some(cell) = row.get(idx) else {
                continue;
            };
            match cell {
                RawCellValue::Empty => {}
                RawCellValue::Number(_) => numbers += 1,
                RawCellValue::Currency(_, unit) => {
                    currencies += 1;
                    if currency_unit.is_none() {
                        currency_unit = unit.clone();
                    }
                }
                RawCellValue::Bool(_) => bools += 1,
                RawCellValue::Date(_) => dates += 1,
                RawCellValue::Url(_) => urls += 1,
                RawCellValue::Text(s) => {
                    texts += 1;
                    if distinct_texts.len() <= 12 {
                        distinct_texts.insert(s.trim().to_string());
                    }
                }
            }
        }

        let total = numbers + currencies + bools + dates + urls + texts;
        let (col_type, number_format, unit) = if total == 0 {
            (ColumnType::Text, None, None)
        } else if currencies > 0 && currencies + numbers == total {
            (ColumnType::Currency, Some("#,##0.00".into()), currency_unit)
        } else if numbers == total {
            (ColumnType::Number, Some("#,##0.##".into()), None)
        } else if bools == total {
            (ColumnType::Bool, None, None)
        } else if dates == total {
            (ColumnType::Date, None, None)
        } else if urls == total {
            (ColumnType::Url, None, None)
        } else if texts == total
            && rows.len() >= 3
            && !distinct_texts.is_empty()
            && distinct_texts.len() <= 6
            && distinct_texts.len() < rows.len()
        {
            (
                ColumnType::Choice {
                    options: distinct_texts.into_iter().collect(),
                },
                None,
                None,
            )
        } else {
            (ColumnType::Text, None, None)
        };

        cols.push(TypedColumn {
            id: col_id,
            label: header.clone(),
            col_type,
            number_format,
            unit,
        });
    }

    cols
}

fn detect_calc_promotion(
    table_name: &str,
    headers: &[String],
    rows: &[Vec<RawCellValue>],
    detected_formula_hints: Vec<String>,
) -> Option<CalcPromotionSuggestion> {
    if headers.len() < 2 || rows.len() < 2 {
        return None;
    }

    let mut row_items = Vec::new();
    let mut seen_labels = BTreeSet::new();
    for row in rows {
        let first = row.first()?;
        let label = first.display_text().trim().to_string();
        if label.is_empty() || !seen_labels.insert(label.clone()) {
            return None;
        }
        row_items.push(label);
    }

    let mut numeric_cells = 0usize;
    let mut total_value_cells = 0usize;
    for row in rows {
        for cell in row.iter().skip(1) {
            if !cell.is_empty() {
                total_value_cells += 1;
                if matches!(cell, RawCellValue::Number(_) | RawCellValue::Currency(..)) {
                    numeric_cells += 1;
                }
            }
        }
    }

    if total_value_cells == 0 || numeric_cells * 2 < total_value_cells {
        return None;
    }

    let row_dim = headers
        .first()
        .map(|h| h.trim())
        .filter(|h| !h.is_empty())
        .unwrap_or("Item")
        .to_string();
    let col_items: Vec<String> = headers.iter().skip(1).cloned().collect();

    Some(CalcPromotionSuggestion {
        row_dimension_name: row_dim,
        col_dimension_name: "Period".to_string(),
        row_items,
        col_items,
        suggested_metric_name: sanitize_identifier(table_name, "Amount"),
        detected_formula_hints,
    })
}

fn raw_to_typed_value(raw: &RawCellValue, col_type: &ColumnType) -> TypedValue {
    match raw {
        RawCellValue::Empty => TypedValue::Empty,
        RawCellValue::Number(n) | RawCellValue::Currency(n, _) => TypedValue::Number(*n),
        RawCellValue::Bool(b) => TypedValue::Bool(*b),
        RawCellValue::Date(s) => TypedValue::Date(s.clone()),
        RawCellValue::Url(s) => TypedValue::Url(s.clone()),
        RawCellValue::Text(s) => match col_type {
            ColumnType::Choice { .. } => TypedValue::Choice(s.clone()),
            ColumnType::Url => TypedValue::Url(s.clone()),
            ColumnType::Date => TypedValue::Date(s.clone()),
            _ => TypedValue::Text(s.clone()),
        },
    }
}

fn raw_to_calc_scalar(raw: &RawCellValue) -> CalcScalar {
    match raw {
        RawCellValue::Empty => CalcScalar::Empty,
        RawCellValue::Number(n) | RawCellValue::Currency(n, _) => CalcScalar::Number(*n),
        RawCellValue::Bool(b) => CalcScalar::Bool(*b),
        RawCellValue::Text(s) | RawCellValue::Date(s) | RawCellValue::Url(s) => {
            CalcScalar::Text(s.clone())
        }
    }
}

fn looks_like_url(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("https://") || t.starts_with("http://")
}

fn sanitize_identifier(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else if (ch == ' ' || ch == '-') && !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

fn col_to_letters(mut col: u32) -> String {
    let mut chars = Vec::new();
    loop {
        let rem = (col % 26) as u8;
        chars.push((b'A' + rem) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}
