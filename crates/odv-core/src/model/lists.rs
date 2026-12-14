use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ast::escape_html;
use crate::model::calc::{CalcError, CalcNumber, CalcScalar};

/// Column schema type for a Grist-inspired structured list.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ColumnType {
    #[default]
    Text,
    Number,
    Currency,
    Date,
    Bool,
    Choice {
        #[serde(default)]
        options: Vec<String>,
    },
    Url,
}

/// Typed column definition inside a `StructuredList`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypedColumn {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub col_type: ColumnType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

impl TypedColumn {
    pub fn new(id: impl Into<String>, label: impl Into<String>, col_type: ColumnType) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            col_type,
            number_format: None,
            unit: None,
        }
    }
}

/// Typed cell value stored in `TypedRecord` (JSON-native, zero SQLite).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum TypedValue {
    #[default]
    Empty,
    Text(String),
    Number(CalcNumber),
    Date(String),
    Bool(bool),
    Choice(String),
    Url(String),
}

impl TypedValue {
    pub fn number(value: f64) -> Self {
        if value.is_finite() {
            Self::Number(CalcNumber::new(value))
        } else {
            Self::Text(value.to_string())
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Text(s) | Self::Date(s) | Self::Choice(s) | Self::Url(s) => s.trim().is_empty(),
            Self::Number(_) | Self::Bool(_) => false,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(n.as_f64()),
            Self::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Self::Text(s) => s
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite()),
            _ => None,
        }
    }

    pub fn as_text(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Text(s) | Self::Date(s) | Self::Choice(s) | Self::Url(s) => s.clone(),
            Self::Number(n) => CalcScalar::Number(*n).format_display(None, None),
            Self::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        }
    }

    pub fn format_display(&self, col: Option<&TypedColumn>) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Number(n) => {
                let fmt = col.and_then(|c| c.number_format.as_deref());
                let unit = col.and_then(|c| c.unit.as_deref());
                CalcScalar::Number(*n).format_display(fmt, unit)
            }
            Self::Bool(b) => if *b { "✓" } else { "✗" }.to_string(),
            Self::Text(s) | Self::Date(s) | Self::Choice(s) | Self::Url(s) => s.clone(),
        }
    }

    pub fn cmp_for_sort(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Empty, Self::Empty) => Ordering::Equal,
            (Self::Empty, _) => Ordering::Greater,
            (_, Self::Empty) => Ordering::Less,
            (Self::Number(a), Self::Number(b)) => a.cmp(b),
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            _ => {
                let ta = self.as_text().to_lowercase();
                let tb = other.as_text().to_lowercase();
                ta.cmp(&tb)
            }
        }
    }
}

/// One record (card/row) in a `StructuredList`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypedRecord {
    pub id: String,
    #[serde(default)]
    pub cells: BTreeMap<String, TypedValue>,
}

impl TypedRecord {
    pub fn new(id: impl Into<String>, cells: BTreeMap<String, TypedValue>) -> Self {
        Self {
            id: id.into(),
            cells,
        }
    }

    pub fn get(&self, col_id: &str) -> &TypedValue {
        self.cells.get(col_id).unwrap_or(&TypedValue::Empty)
    }
}

/// Read-only filter operator applied during projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterOp {
    Equals,
    NotEquals,
    Contains,
    Gt,
    Gte,
    Lt,
    Lte,
    IsEmpty,
    IsNotEmpty,
}

/// Filter criterion on a single column.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ListFilter {
    pub column: String,
    pub op: FilterOp,
    #[serde(default)]
    pub value: TypedValue,
}

impl ListFilter {
    pub fn matches(&self, record: &TypedRecord) -> bool {
        let cell = record.get(&self.column);
        match self.op {
            FilterOp::IsEmpty => cell.is_empty(),
            FilterOp::IsNotEmpty => !cell.is_empty(),
            FilterOp::Equals => values_equal(cell, &self.value),
            FilterOp::NotEquals => !values_equal(cell, &self.value),
            FilterOp::Contains => {
                let needle = self.value.as_text().to_lowercase();
                if needle.is_empty() {
                    true
                } else {
                    cell.as_text().to_lowercase().contains(&needle)
                }
            }
            FilterOp::Gt | FilterOp::Gte | FilterOp::Lt | FilterOp::Lte => {
                let ord = match (cell.as_f64(), self.value.as_f64()) {
                    (Some(a), Some(b)) => a.total_cmp(&b),
                    _ => cell.cmp_for_sort(&self.value),
                };
                match self.op {
                    FilterOp::Gt => ord == Ordering::Greater,
                    FilterOp::Gte => ord != Ordering::Less,
                    FilterOp::Lt => ord == Ordering::Less,
                    FilterOp::Lte => ord != Ordering::Greater,
                    _ => false,
                }
            }
        }
    }
}

fn values_equal(a: &TypedValue, b: &TypedValue) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(na), Some(nb)) => (na - nb).abs() <= 1e-9,
        _ => a.as_text().trim().eq_ignore_ascii_case(b.as_text().trim()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    #[default]
    Asc,
    Desc,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ListSort {
    pub column: String,
    #[serde(default)]
    pub direction: SortDirection,
}

/// Read-only projection view configuration (filters, sorts, grouping, visible columns).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct ListViewSpec {
    #[serde(default)]
    pub filters: Vec<ListFilter>,
    #[serde(default)]
    pub sorts: Vec<ListSort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    #[serde(default)]
    pub visible_columns: Vec<String>,
}

/// Grist-inspired structured typed list stored directly in `document.json` (no SQLite).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructuredList {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub columns: Vec<TypedColumn>,
    #[serde(default)]
    pub records: Vec<TypedRecord>,
    #[serde(default)]
    pub default_view: ListViewSpec,
}

/// Aggregate operations usable by `calc_model` or inline document expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListAggregateOp {
    Sum,
    Avg,
    Min,
    Max,
    Count,
}

impl StructuredList {
    pub fn column(&self, col_id_or_label: &str) -> Option<&TypedColumn> {
        self.columns
            .iter()
            .find(|c| c.id == col_id_or_label || c.label.eq_ignore_ascii_case(col_id_or_label))
    }

    /// Compute an aggregate over matching records without mutating the list.
    pub fn aggregate(
        &self,
        op: ListAggregateOp,
        column: Option<&str>,
        filters: &[ListFilter],
    ) -> CalcScalar {
        let matching: Vec<&TypedRecord> = self
            .records
            .iter()
            .filter(|rec| filters.iter().all(|f| f.matches(rec)))
            .collect();

        if op == ListAggregateOp::Count && column.is_none() {
            return CalcScalar::number(matching.len() as f64);
        }

        let Some(col_name) = column else {
            return CalcScalar::Error(CalcError::UnknownReference(
                "Missing column name for aggregate".into(),
            ));
        };
        let Some(col) = self.column(col_name) else {
            return CalcScalar::Error(CalcError::UnknownReference(format!(
                "{}.{}",
                self.id, col_name
            )));
        };

        if op == ListAggregateOp::Count {
            let count = matching
                .iter()
                .filter(|rec| !rec.get(&col.id).is_empty())
                .count();
            return CalcScalar::number(count as f64);
        }

        let mut numbers = Vec::new();
        for rec in matching {
            if let Some(n) = rec.get(&col.id).as_f64() {
                numbers.push(n);
            }
        }

        match op {
            ListAggregateOp::Sum => CalcScalar::number(numbers.iter().sum()),
            ListAggregateOp::Avg => {
                if numbers.is_empty() {
                    CalcScalar::Error(CalcError::DivZero)
                } else {
                    CalcScalar::number(numbers.iter().sum::<f64>() / numbers.len() as f64)
                }
            }
            ListAggregateOp::Min => match numbers.into_iter().reduce(f64::min) {
                Some(v) => CalcScalar::number(v),
                None => CalcScalar::Empty,
            },
            ListAggregateOp::Max => match numbers.into_iter().reduce(f64::max) {
                Some(v) => CalcScalar::number(v),
                None => CalcScalar::Empty,
            },
            ListAggregateOp::Count => CalcScalar::Empty,
        }
    }
}

/// Projected row after filtering, sorting and column selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedListRow {
    pub record_id: String,
    pub cells: Vec<String>,
}

/// Optional group bucket when `group_by` is active in `ListViewSpec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedListGroup {
    pub group_label: Option<String>,
    pub rows: Vec<ProjectedListRow>,
}

/// Read-only projection of a `StructuredList`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedList {
    pub id: String,
    pub title: String,
    pub columns: Vec<TypedColumn>,
    pub groups: Vec<ProjectedListGroup>,
    pub total_records: usize,
    pub matched_records: usize,
}

/// Project a `StructuredList` in read-only mode (filters, stable sorts, grouping, visible columns).
pub fn project_list(list: &StructuredList, view_override: Option<&ListViewSpec>) -> ProjectedList {
    let view = view_override.unwrap_or(&list.default_view);

    let columns: Vec<TypedColumn> = if view.visible_columns.is_empty() {
        list.columns.clone()
    } else {
        let mut selected = Vec::new();
        for col_id in &view.visible_columns {
            if let Some(col) = list.columns.iter().find(|c| &c.id == col_id) {
                selected.push(col.clone());
            }
        }
        if selected.is_empty() {
            list.columns.clone()
        } else {
            selected
        }
    };

    let mut filtered: Vec<&TypedRecord> = list
        .records
        .iter()
        .filter(|rec| view.filters.iter().all(|f| f.matches(rec)))
        .collect();

    if !view.sorts.is_empty() {
        filtered.sort_by(|a, b| {
            for sort in &view.sorts {
                let ord = a.get(&sort.column).cmp_for_sort(b.get(&sort.column));
                let directed = match sort.direction {
                    SortDirection::Asc => ord,
                    SortDirection::Desc => ord.reverse(),
                };
                if directed != Ordering::Equal {
                    return directed;
                }
            }
            Ordering::Equal
        });
    }

    let matched_records = filtered.len();
    let group_col = view
        .group_by
        .as_deref()
        .and_then(|cid| list.column(cid))
        .map(|c| c.id.clone());

    let mut groups: Vec<ProjectedListGroup> = Vec::new();
    if let Some(group_col_id) = group_col {
        let group_col_def = list.column(&group_col_id);
        let mut buckets: Vec<(String, Vec<ProjectedListRow>)> = Vec::new();
        for rec in filtered {
            let label = rec.get(&group_col_id).format_display(group_col_def);
            let group_key = if label.trim().is_empty() {
                "—".to_string()
            } else {
                label
            };
            let row = build_projected_row(rec, &columns);
            if let Some((_, rows)) = buckets.iter_mut().find(|(k, _)| k == &group_key) {
                rows.push(row);
            } else {
                buckets.push((group_key, vec![row]));
            }
        }
        for (label, rows) in buckets {
            groups.push(ProjectedListGroup {
                group_label: Some(label),
                rows,
            });
        }
    } else {
        let rows = filtered
            .into_iter()
            .map(|rec| build_projected_row(rec, &columns))
            .collect();
        groups.push(ProjectedListGroup {
            group_label: None,
            rows,
        });
    }

    ProjectedList {
        id: list.id.clone(),
        title: list.title.clone(),
        columns,
        groups,
        total_records: list.records.len(),
        matched_records,
    }
}

fn build_projected_row(rec: &TypedRecord, columns: &[TypedColumn]) -> ProjectedListRow {
    let cells = columns
        .iter()
        .map(|col| rec.get(&col.id).format_display(Some(col)))
        .collect();
    ProjectedListRow {
        record_id: rec.id.clone(),
        cells,
    }
}

/// Render a projected `StructuredList` as a semantic HTML/XHTML table (A4/Letter, 16:9).
pub fn render_list_table_html(projected: &ProjectedList, xhtml: bool) -> String {
    let mut out = String::new();
    out.push_str("<section class=\"odv-structured-list odv-list-table\">\n");
    if !projected.title.trim().is_empty() {
        out.push_str(&format!(
            "<h4 class=\"odv-list-title\">{}</h4>\n",
            escape_html(&projected.title)
        ));
    }
    out.push_str("<table class=\"odv-semantic-table\">\n<thead><tr>");
    for col in &projected.columns {
        out.push_str(&format!("<th>{}</th>", escape_html(&col.label)));
    }
    out.push_str("</tr></thead>\n<tbody>\n");

    let col_span = projected.columns.len().max(1);
    for group in &projected.groups {
        if let Some(label) = &group.group_label {
            out.push_str(&format!(
                "<tr class=\"odv-list-group-row\"><th colspan=\"{col_span}\">{}</th></tr>\n",
                escape_html(label)
            ));
        }
        for row in &group.rows {
            out.push_str("<tr>");
            for (idx, cell) in row.cells.iter().enumerate() {
                let is_numeric = projected.columns.get(idx).is_some_and(|c| {
                    matches!(c.col_type, ColumnType::Number | ColumnType::Currency)
                });
                let cls = if is_numeric {
                    " class=\"odv-cell-num\""
                } else {
                    ""
                };
                out.push_str(&format!("<td{cls}>{}</td>", escape_html(cell)));
            }
            out.push_str("</tr>\n");
        }
    }

    if projected.matched_records == 0 {
        out.push_str(&format!(
            "<tr><td colspan=\"{col_span}\" class=\"odv-list-empty\">—</td></tr>\n"
        ));
    }

    let _ = xhtml;
    out.push_str("</tbody>\n</table>\n</section>\n");
    out
}

/// Render a projected `StructuredList` as readable stacked cards (ePub 3 & Portrait 9:16).
pub fn render_list_cards_html(projected: &ProjectedList) -> String {
    let mut out = String::new();
    out.push_str("<section class=\"odv-structured-list odv-list-cards\">\n");
    if !projected.title.trim().is_empty() {
        out.push_str(&format!(
            "<h4 class=\"odv-list-title\">{}</h4>\n",
            escape_html(&projected.title)
        ));
    }

    for group in &projected.groups {
        if let Some(label) = &group.group_label {
            out.push_str(&format!(
                "<h5 class=\"odv-list-group-title\">{}</h5>\n",
                escape_html(label)
            ));
        }
        for row in &group.rows {
            out.push_str("<article class=\"odv-list-card\">\n<dl class=\"odv-card-fields\">\n");
            for (col, val) in projected.columns.iter().zip(row.cells.iter()) {
                let display_val = if val.trim().is_empty() { "—" } else { val };
                out.push_str(&format!(
                    "<div class=\"odv-card-field\"><dt>{}</dt><dd>{}</dd></div>\n",
                    escape_html(&col.label),
                    escape_html(display_val)
                ));
            }
            out.push_str("</dl>\n</article>\n");
        }
    }

    if projected.matched_records == 0 {
        out.push_str("<p class=\"odv-list-empty\">—</p>\n");
    }

    out.push_str("</section>\n");
    out
}

/// Plain-text summary used by layout measurement, Mind Map previews and presenter notes.
pub fn render_list_plain_summary(list: &StructuredList) -> String {
    let projected = project_list(list, None);
    let mut lines = Vec::new();
    if !projected.title.trim().is_empty() {
        lines.push(projected.title.clone());
    }
    if !projected.columns.is_empty() {
        let header: Vec<&str> = projected.columns.iter().map(|c| c.label.as_str()).collect();
        lines.push(header.join(" | "));
    }
    for group in &projected.groups {
        if let Some(label) = &group.group_label {
            lines.push(format!("[{label}]"));
        }
        for row in &group.rows {
            lines.push(row.cells.join(" | "));
        }
    }
    lines.join("\n")
}

/// Render a simple frozen semantic table (`BlockNode::Table`) as HTML/XHTML.
pub fn render_semantic_table_html(
    title: Option<&str>,
    headers: &[String],
    rows: &[Vec<String>],
) -> String {
    let mut out = String::new();
    out.push_str("<section class=\"odv-table-block\">\n");
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        out.push_str(&format!(
            "<h4 class=\"odv-table-title\">{}</h4>\n",
            escape_html(t)
        ));
    }
    out.push_str("<table class=\"odv-semantic-table\">\n");
    if !headers.is_empty() {
        out.push_str("<thead><tr>");
        for h in headers {
            out.push_str(&format!("<th>{}</th>", escape_html(h)));
        }
        out.push_str("</tr></thead>\n");
    }
    out.push_str("<tbody>\n");
    for row in rows {
        out.push_str("<tr>");
        for cell in row {
            out.push_str(&format!("<td>{}</td>", escape_html(cell)));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody>\n</table>\n</section>\n");
    out
}

/// Plain-text summary for a frozen semantic table (`BlockNode::Table`).
pub fn render_semantic_table_plain_summary(
    title: Option<&str>,
    headers: &[String],
    rows: &[Vec<String>],
) -> String {
    let mut lines = Vec::new();
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        lines.push(t.to_string());
    }
    if !headers.is_empty() {
        lines.push(headers.join(" | "));
    }
    for row in rows {
        lines.push(row.join(" | "));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_list() -> StructuredList {
        let mut r1 = BTreeMap::new();
        r1.insert("item".into(), TypedValue::Text("Laptop".into()));
        r1.insert("cat".into(), TypedValue::Choice("Hardware".into()));
        r1.insert("price".into(), TypedValue::number(1200.0));

        let mut r2 = BTreeMap::new();
        r2.insert("item".into(), TypedValue::Text("License".into()));
        r2.insert("cat".into(), TypedValue::Choice("Software".into()));
        r2.insert("price".into(), TypedValue::number(300.0));

        let mut r3 = BTreeMap::new();
        r3.insert("item".into(), TypedValue::Text("Monitor".into()));
        r3.insert("cat".into(), TypedValue::Choice("Hardware".into()));
        r3.insert("price".into(), TypedValue::number(450.0));

        StructuredList {
            id: "expenses".into(),
            title: "Expenses".into(),
            columns: vec![
                TypedColumn::new("item", "Item", ColumnType::Text),
                TypedColumn::new(
                    "cat",
                    "Category",
                    ColumnType::Choice {
                        options: vec!["Hardware".into(), "Software".into()],
                    },
                ),
                TypedColumn {
                    id: "price".into(),
                    label: "Price".into(),
                    col_type: ColumnType::Currency,
                    number_format: Some("#,##0.00".into()),
                    unit: Some("EUR".into()),
                },
            ],
            records: vec![
                TypedRecord::new("r1", r1),
                TypedRecord::new("r2", r2),
                TypedRecord::new("r3", r3),
            ],
            default_view: ListViewSpec::default(),
        }
    }

    #[test]
    fn filter_sort_group_are_readonly_and_accurate() {
        let list = sample_list();
        let view = ListViewSpec {
            filters: vec![ListFilter {
                column: "price".into(),
                op: FilterOp::Gte,
                value: TypedValue::number(400.0),
            }],
            sorts: vec![ListSort {
                column: "price".into(),
                direction: SortDirection::Asc,
            }],
            group_by: Some("cat".into()),
            visible_columns: vec!["item".into(), "price".into()],
        };
        let proj = project_list(&list, Some(&view));
        assert_eq!(proj.total_records, 3);
        assert_eq!(proj.matched_records, 2);
        assert_eq!(proj.groups.len(), 1);
        assert_eq!(proj.groups[0].group_label.as_deref(), Some("Hardware"));
        assert_eq!(proj.groups[0].rows[0].cells[0], "Monitor");
        assert_eq!(proj.groups[0].rows[1].cells[0], "Laptop");
        // Underlying list unchanged
        assert_eq!(list.records.len(), 3);
    }

    #[test]
    fn aggregate_handles_sum_avg_count_and_errors_honestly() {
        let list = sample_list();
        let hw_filter = vec![ListFilter {
            column: "cat".into(),
            op: FilterOp::Equals,
            value: TypedValue::Text("Hardware".into()),
        }];
        assert_eq!(
            list.aggregate(ListAggregateOp::Sum, Some("price"), &hw_filter)
                .as_f64(),
            Some(1650.0)
        );
        assert_eq!(
            list.aggregate(ListAggregateOp::Avg, Some("price"), &hw_filter)
                .as_f64(),
            Some(825.0)
        );
        assert_eq!(
            list.aggregate(ListAggregateOp::Count, None, &hw_filter)
                .as_f64(),
            Some(2.0)
        );
        assert!(
            list.aggregate(ListAggregateOp::Sum, Some("missing"), &[])
                .is_error()
        );
    }
}
