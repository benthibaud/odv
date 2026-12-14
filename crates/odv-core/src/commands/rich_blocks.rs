use super::CommandOutcome;
use crate::ast::{BlockNode, NodeId, Visibility};
use crate::editor::EditorState;
use crate::model::calc::{CalcModel, CalcScalar, Coord, MetricAxis};
use crate::model::lists::{ColumnType, StructuredList, TypedColumn, TypedRecord, TypedValue};
use crate::model::selection::Selection;
use std::collections::BTreeMap;

pub(super) fn apply_insert_blocks(
    editor: &mut EditorState,
    blocks: Vec<BlockNode>,
) -> CommandOutcome {
    if blocks.is_empty() {
        return CommandOutcome::NoOp;
    }
    let anchor_id = editor.selection.focus.map(|c| c.block_id);
    let first_id = editor.history.apply(|doc| {
        let insert_idx = anchor_id
            .and_then(|id| doc.index_of(id))
            .map(|i| i + 1)
            .unwrap_or(doc.blocks.len());
        let mut first_inserted = None;
        let mut allocated = Vec::with_capacity(blocks.len());
        for mut blk in blocks {
            let new_id = doc.alloc_id();
            if first_inserted.is_none() {
                first_inserted = Some(new_id);
            }
            match &mut blk {
                BlockNode::Heading { id, .. }
                | BlockNode::Paragraph { id, .. }
                | BlockNode::Blockquote { id, .. }
                | BlockNode::List { id, .. }
                | BlockNode::Aside { id, .. }
                | BlockNode::Media { id, .. }
                | BlockNode::Calc { id, .. }
                | BlockNode::Table { id, .. }
                | BlockNode::StructuredList { id, .. }
                | BlockNode::PageBreak { id, .. }
                | BlockNode::ThematicBreak { id } => *id = new_id,
            }
            allocated.push(blk);
        }
        doc.blocks.splice(insert_idx..insert_idx, allocated);
        first_inserted
    });
    if let Some(id) = first_id {
        editor.selection = Selection::caret(id, 0);
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

fn apply_active_block_mutation<F>(editor: &mut EditorState, mut f: F) -> CommandOutcome
where
    F: FnMut(&mut BlockNode) -> bool,
{
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let applied = editor.history.apply(|doc| {
        let blk = doc.block_mut(cur.block_id)?;
        f(blk).then_some(())
    });
    if applied.is_some() {
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

pub(super) fn apply_insert_media(
    editor: &mut EditorState,
    media_id: String,
    alt: String,
    paper_url: Option<String>,
) -> CommandOutcome {
    if crate::media::validate_media_id(&media_id).is_err() {
        return CommandOutcome::NoOp;
    }
    apply_insert_blocks(
        editor,
        vec![BlockNode::Media {
            id: NodeId(0),
            media_id,
            alt,
            paper_url: paper_url.filter(|u| !u.trim().is_empty()),
            visibility: Visibility::All,
        }],
    )
}

pub(super) fn apply_active_media_alt(editor: &mut EditorState, alt: String) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Media { alt: cur_alt, .. } = blk {
            if *cur_alt == alt {
                return false;
            }
            *cur_alt = alt.clone();
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_media_paper_url(
    editor: &mut EditorState,
    paper_url: Option<String>,
) -> CommandOutcome {
    let cleaned = paper_url.filter(|u| !u.trim().is_empty());
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Media { paper_url: cur, .. } = blk {
            if *cur == cleaned {
                return false;
            }
            *cur = cleaned.clone();
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_insert_default_table(
    editor: &mut EditorState,
    title: String,
) -> CommandOutcome {
    let title = (!title.trim().is_empty()).then_some(title);
    apply_insert_blocks(
        editor,
        vec![BlockNode::Table {
            id: NodeId(0),
            title,
            headers: vec!["Col 1".to_string(), "Col 2".to_string()],
            rows: vec![
                vec!["A1".to_string(), "B1".to_string()],
                vec!["A2".to_string(), "B2".to_string()],
            ],
            visibility: Visibility::All,
        }],
    )
}

pub(super) fn apply_active_table_title(
    editor: &mut EditorState,
    title: Option<String>,
) -> CommandOutcome {
    let cleaned = title.filter(|t| !t.trim().is_empty());
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Table { title: cur, .. } = blk {
            if *cur == cleaned {
                return false;
            }
            *cur = cleaned.clone();
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_table_add_row(editor: &mut EditorState) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Table { headers, rows, .. } = blk {
            let cols = headers.len().max(rows.first().map_or(1, Vec::len)).max(1);
            rows.push(vec![String::new(); cols]);
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_table_remove_row(
    editor: &mut EditorState,
    index: usize,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Table { rows, .. } = blk
            && rows.len() > 1
        {
            let target = index.min(rows.len() - 1);
            rows.remove(target);
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_table_add_col(editor: &mut EditorState) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Table { headers, rows, .. } = blk {
            let next_n = headers.len() + 1;
            headers.push(format!("Col {next_n}"));
            for row in rows.iter_mut() {
                row.push(String::new());
            }
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_table_remove_col(
    editor: &mut EditorState,
    index: usize,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Table { headers, rows, .. } = blk
            && headers.len() > 1
        {
            let target = index.min(headers.len() - 1);
            headers.remove(target);
            for row in rows.iter_mut() {
                if target < row.len() {
                    row.remove(target);
                }
            }
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_table_header(
    editor: &mut EditorState,
    col: usize,
    value: String,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Table { headers, .. } = blk
            && let Some(cell) = headers.get_mut(col)
        {
            if *cell == value {
                return false;
            }
            *cell = value.clone();
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_table_cell(
    editor: &mut EditorState,
    row: usize,
    col: usize,
    value: String,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Table { headers, rows, .. } = blk
            && let Some(r) = rows.get_mut(row)
        {
            let needed = col + 1;
            if r.len() < needed && needed <= headers.len().max(needed) {
                r.resize(needed, String::new());
            }
            if let Some(cell) = r.get_mut(col) {
                if *cell == value {
                    return false;
                }
                *cell = value.clone();
                return true;
            }
        }
        false
    })
}

pub(super) fn apply_insert_default_structured_list(
    editor: &mut EditorState,
    title: String,
) -> CommandOutcome {
    let list_id = format!("list_{}", editor.document().blocks.len().saturating_add(1));
    let mut cells = BTreeMap::new();
    cells.insert("name".to_string(), TypedValue::Text("Item 1".to_string()));
    cells.insert("amount".to_string(), TypedValue::number(100.0));
    let list = StructuredList {
        id: list_id,
        title: if title.trim().is_empty() {
            "List".to_string()
        } else {
            title
        },
        columns: vec![
            TypedColumn::new("name", "Name", ColumnType::Text),
            TypedColumn::new("amount", "Amount", ColumnType::Number),
        ],
        records: vec![TypedRecord::new("r1", cells)],
        default_view: Default::default(),
    };
    apply_insert_blocks(
        editor,
        vec![BlockNode::StructuredList {
            id: NodeId(0),
            list,
            visibility: Visibility::All,
        }],
    )
}

pub(super) fn apply_active_list_title(editor: &mut EditorState, title: String) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::StructuredList { list, .. } = blk {
            if list.title == title {
                return false;
            }
            list.title = title.clone();
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_list_add_record(editor: &mut EditorState) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::StructuredList { list, .. } = blk {
            let mut n = list.records.len() + 1;
            let mut rec_id = format!("r{n}");
            while list.records.iter().any(|r| r.id == rec_id) {
                n += 1;
                rec_id = format!("r{n}");
            }
            list.records.push(TypedRecord::new(rec_id, BTreeMap::new()));
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_list_remove_record(
    editor: &mut EditorState,
    index: usize,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::StructuredList { list, .. } = blk
            && list.records.len() > 1
        {
            let target = index.min(list.records.len() - 1);
            list.records.remove(target);
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_list_add_col(editor: &mut EditorState) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::StructuredList { list, .. } = blk {
            let mut n = list.columns.len() + 1;
            let mut col_id = format!("col_{n}");
            while list.columns.iter().any(|c| c.id == col_id) {
                n += 1;
                col_id = format!("col_{n}");
            }
            list.columns.push(TypedColumn::new(
                col_id,
                format!("Field {n}"),
                ColumnType::Text,
            ));
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_list_col_label(
    editor: &mut EditorState,
    col: usize,
    label: String,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::StructuredList { list, .. } = blk
            && let Some(column) = list.columns.get_mut(col)
        {
            if column.label == label {
                return false;
            }
            column.label = label.clone();
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_list_cycle_col_type(
    editor: &mut EditorState,
    col: usize,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::StructuredList { list, .. } = blk
            && let Some(column) = list.columns.get_mut(col)
        {
            column.col_type = match &column.col_type {
                ColumnType::Text => ColumnType::Number,
                ColumnType::Number => ColumnType::Currency,
                ColumnType::Currency => ColumnType::Date,
                ColumnType::Date => ColumnType::Bool,
                ColumnType::Bool => ColumnType::Url,
                ColumnType::Url | ColumnType::Choice { .. } => ColumnType::Text,
            };
            true
        } else {
            false
        }
    })
}

fn parse_typed_value_for_column(col_type: &ColumnType, raw: &str) -> TypedValue {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return TypedValue::Empty;
    }
    match col_type {
        ColumnType::Number | ColumnType::Currency => trimmed
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .map(TypedValue::number)
            .unwrap_or_else(|| TypedValue::Text(raw.to_string())),
        ColumnType::Bool => match trimmed.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "oui" => TypedValue::Bool(true),
            "false" | "0" | "no" | "non" => TypedValue::Bool(false),
            _ => TypedValue::Text(raw.to_string()),
        },
        ColumnType::Date => TypedValue::Date(raw.to_string()),
        ColumnType::Url => TypedValue::Url(raw.to_string()),
        ColumnType::Choice { .. } => TypedValue::Choice(raw.to_string()),
        ColumnType::Text => TypedValue::Text(raw.to_string()),
    }
}

pub(super) fn apply_active_list_cell(
    editor: &mut EditorState,
    record_idx: usize,
    col_idx: usize,
    raw_value: String,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::StructuredList { list, .. } = blk
            && let Some(column) = list.columns.get(col_idx).cloned()
            && let Some(rec) = list.records.get_mut(record_idx)
        {
            let next_val = parse_typed_value_for_column(&column.col_type, &raw_value);
            if next_val == TypedValue::Empty {
                rec.cells.remove(&column.id);
            } else {
                rec.cells.insert(column.id, next_val);
            }
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_insert_default_calc(editor: &mut EditorState, title: String) -> CommandOutcome {
    let calc_id = format!("calc_{}", editor.document().blocks.len().saturating_add(1));
    let mut model = CalcModel::new(
        calc_id,
        if title.trim().is_empty() {
            "Model".to_string()
        } else {
            title
        },
    );
    model.add_dimension("Period", ["Q1", "Q2"]);
    model.add_input_metric("Revenue", ["Period"], None, None);
    model.add_input_metric("Cost", ["Period"], None, None);
    model.add_formula_metric("Margin", ["Period"], "Revenue - Cost", None, None);
    model.set_input_value(
        "Revenue",
        Coord::from_pairs(&[("Period", "Q1")]),
        CalcScalar::number(100.0),
    );
    model.set_input_value(
        "Revenue",
        Coord::from_pairs(&[("Period", "Q2")]),
        CalcScalar::number(120.0),
    );
    model.set_input_value(
        "Cost",
        Coord::from_pairs(&[("Period", "Q1")]),
        CalcScalar::number(60.0),
    );
    model.set_input_value(
        "Cost",
        Coord::from_pairs(&[("Period", "Q2")]),
        CalcScalar::number(70.0),
    );
    model.default_view.columns = vec!["Period".to_string()];
    model.default_view.metric_axis = MetricAxis::Rows;
    model.default_view.show_totals = true;

    apply_insert_blocks(
        editor,
        vec![BlockNode::Calc {
            id: NodeId(0),
            model,
            visibility: Visibility::All,
        }],
    )
}

pub(super) fn apply_active_calc_title(editor: &mut EditorState, title: String) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Calc { model, .. } = blk {
            if model.title == title {
                return false;
            }
            model.title = title.clone();
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_calc_add_metric(
    editor: &mut EditorState,
    is_formula: bool,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Calc { model, .. } = blk {
            let mut n = model.metrics.len() + 1;
            let prefix = if is_formula { "Formula" } else { "Metric" };
            let mut name = format!("{prefix}{n}");
            while model.metrics.iter().any(|m| m.name == name) {
                n += 1;
                name = format!("{prefix}{n}");
            }
            let dims: Vec<String> = model
                .dimensions
                .first()
                .map(|d| vec![d.name.clone()])
                .unwrap_or_default();
            if is_formula {
                model.add_formula_metric(name, dims, "0", None, None);
            } else {
                model.add_input_metric(name, dims, None, None);
            }
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_calc_add_dim_item(editor: &mut EditorState) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Calc { model, .. } = blk {
            if let Some(dim) = model.dimensions.first_mut() {
                let mut n = dim.items.len() + 1;
                let mut item = format!("Item {n}");
                while dim.items.iter().any(|it| it == &item) {
                    n += 1;
                    item = format!("Item {n}");
                }
                dim.items.push(item);
            } else {
                model.add_dimension("Period", ["Item 1"]);
                model.default_view.columns = vec!["Period".to_string()];
            }
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_calc_rename_metric(
    editor: &mut EditorState,
    metric_idx: usize,
    name: String,
) -> CommandOutcome {
    let trimmed = name.trim().to_string();
    if trimmed.is_empty() {
        return CommandOutcome::NoOp;
    }
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Calc { model, .. } = blk
            && let Some(metric) = model.metrics.get(metric_idx)
        {
            let old_name = metric.name.clone();
            if old_name == trimmed || model.metrics.iter().any(|m| m.name == trimmed) {
                return false;
            }
            if let Some(m) = model.metrics.get_mut(metric_idx) {
                m.name = trimmed.clone();
            }
            for input in &mut model.inputs {
                if input.metric == old_name {
                    input.metric = trimmed.clone();
                }
            }
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_calc_metric_formula(
    editor: &mut EditorState,
    metric_idx: usize,
    formula: Option<String>,
) -> CommandOutcome {
    let cleaned = formula.filter(|f| !f.trim().is_empty());
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Calc { model, .. } = blk
            && let Some(m) = model.metrics.get_mut(metric_idx)
        {
            if m.formula == cleaned {
                return false;
            }
            m.formula = cleaned.clone();
            true
        } else {
            false
        }
    })
}

pub(super) fn apply_active_calc_input_value(
    editor: &mut EditorState,
    metric_idx: usize,
    item_idx: usize,
    raw_value: String,
) -> CommandOutcome {
    apply_active_block_mutation(editor, |blk| {
        if let BlockNode::Calc { model, .. } = blk
            && let Some(metric) = model.metrics.get(metric_idx).cloned()
        {
            if metric.formula.is_some() {
                return false;
            }
            let coord = if let Some(dim_name) = metric.dimensions.first()
                && let Some(dim) = model.dimensions.iter().find(|d| &d.name == dim_name)
            {
                let Some(item_name) = dim.items.get(item_idx) else {
                    return false;
                };
                Coord::from_pairs(&[(dim_name.as_str(), item_name.as_str())])
            } else {
                Coord::default()
            };
            let trimmed = raw_value.trim();
            let scalar = if trimmed.is_empty() {
                CalcScalar::Empty
            } else if let Ok(num) = trimmed.replace(',', ".").parse::<f64>()
                && num.is_finite()
            {
                CalcScalar::number(num)
            } else {
                CalcScalar::Text(raw_value.clone())
            };
            model.set_input_value(metric.name, coord, scalar);
            true
        } else {
            false
        }
    })
}
