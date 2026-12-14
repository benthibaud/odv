use std::collections::BTreeMap;

use crate::ast::escape_html;

use super::eval::*;
use super::formula::*;
use super::types::*;

// ---------------------------------------------------------------------------
// Read-only Tabular Projection & Pivoting
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedCell {
    pub text: String,
    pub numeric: bool,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedRow {
    pub labels: Vec<String>,
    pub cells: Vec<ProjectedCell>,
    pub is_total: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedTable {
    pub id: String,
    pub title: String,
    pub row_header_labels: Vec<String>,
    pub col_headers: Vec<String>,
    pub rows: Vec<ProjectedRow>,
    pub unit_note: Option<String>,
    pub equation_latex: Option<String>,
}

fn axis_tuples(
    model: &CalcModel,
    dims: &[String],
    filters: &BTreeMap<String, String>,
) -> Vec<Vec<(String, String)>> {
    let active_dims: Vec<&String> = dims.iter().filter(|d| !filters.contains_key(*d)).collect();
    if active_dims.is_empty() {
        return vec![Vec::new()];
    }
    let mut tuples: Vec<Vec<(String, String)>> = vec![Vec::new()];
    for dim_name in active_dims {
        let items = model
            .dimension(dim_name)
            .map(|d| d.items.as_slice())
            .unwrap_or(&[]);
        if items.is_empty() {
            continue;
        }
        let mut next = Vec::with_capacity(tuples.len() * items.len());
        for base in &tuples {
            for item in items {
                let mut cloned = base.clone();
                cloned.push((dim_name.clone(), item.clone()));
                next.push(cloned);
            }
        }
        tuples = next;
    }
    tuples
}

fn format_tuple_label(tuple: &[(String, String)]) -> String {
    if tuple.is_empty() {
        "Value".to_string()
    } else {
        tuple
            .iter()
            .map(|(_, item)| item.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

fn eval_cell_over_slice(
    model: &CalcModel,
    engine: &CalcEngine,
    metric_name: &str,
    fixed: &BTreeMap<String, String>,
) -> CalcScalar {
    let dims = engine
        .effective_dims
        .get(metric_name)
        .cloned()
        .unwrap_or_default();
    let mut projected_fixed = BTreeMap::new();
    for d in &dims {
        if let Some(v) = fixed.get(d) {
            projected_fixed.insert(d.clone(), v.clone());
        }
    }
    let missing: Vec<String> = dims
        .iter()
        .filter(|d| !projected_fixed.contains_key(*d))
        .cloned()
        .collect();
    let Ok(tails) = enumerate_coords_for_dims(model, &missing) else {
        return CalcScalar::Error(CalcError::UnknownReference(metric_name.to_string()));
    };
    if tails.len() == 1 {
        let mut full = projected_fixed;
        for (k, v) in &tails[0].0 {
            full.insert(k.clone(), v.clone());
        }
        return engine.value(metric_name, &Coord(full));
    }
    let mut sum = 0.0_f64;
    for tail in tails {
        let mut full = projected_fixed.clone();
        for (k, v) in tail.0 {
            full.insert(k, v);
        }
        match engine.value(metric_name, &Coord(full)) {
            CalcScalar::Empty => {}
            CalcScalar::Number(n) => sum += n.as_f64(),
            CalcScalar::Error(e) => return CalcScalar::Error(e),
            _ => {}
        }
    }
    CalcScalar::number(sum)
}

/// Project `model` into a read-only `ProjectedTable` using `pivot` without ever mutating `model`.
pub fn project_table(model: &CalcModel, pivot: &PivotSpec) -> ProjectedTable {
    let engine = CalcEngine::from_model(model);
    let mut row_dims = pivot.rows.clone();
    let mut col_dims = pivot.columns.clone();

    if row_dims.is_empty() && col_dims.is_empty() {
        for (idx, d) in model.dimensions.iter().enumerate() {
            if pivot.filters.contains_key(&d.name) {
                continue;
            }
            if idx == 0 {
                col_dims.push(d.name.clone());
            } else {
                row_dims.push(d.name.clone());
            }
        }
    }

    let row_tuples = axis_tuples(model, &row_dims, &pivot.filters);
    let col_tuples = axis_tuples(model, &col_dims, &pivot.filters);
    let metrics = &model.metrics;

    let mut row_header_labels = Vec::new();
    let mut col_headers = Vec::new();
    let mut rows = Vec::new();

    match pivot.metric_axis {
        MetricAxis::Rows => {
            row_header_labels.push("Metric".to_string());
            for d in row_dims.iter().filter(|d| !pivot.filters.contains_key(*d)) {
                row_header_labels.push(d.clone());
            }
            for ct in &col_tuples {
                col_headers.push(format_tuple_label(ct));
            }
            if pivot.show_totals && col_tuples.len() > 1 {
                col_headers.push("Total".to_string());
            }

            for metric in metrics {
                let fmt = metric.number_format.as_deref();
                let unit = metric.unit.as_deref();
                for rt in &row_tuples {
                    let mut labels = vec![metric.name.clone()];
                    for (_, item) in rt {
                        labels.push(item.clone());
                    }
                    let mut cells = Vec::new();
                    let mut row_sum = 0.0_f64;
                    let mut row_has_num = false;
                    let mut row_err: Option<CalcError> = None;

                    for ct in &col_tuples {
                        let mut fixed = pivot.filters.clone();
                        for (d, i) in rt {
                            fixed.insert(d.clone(), i.clone());
                        }
                        for (d, i) in ct {
                            fixed.insert(d.clone(), i.clone());
                        }
                        let scalar = eval_cell_over_slice(model, &engine, &metric.name, &fixed);
                        if let Some(n) = scalar.as_f64() {
                            row_sum += n;
                            row_has_num = true;
                        } else if let CalcScalar::Error(ref e) = scalar
                            && row_err.is_none()
                        {
                            row_err = Some(e.clone());
                        }
                        cells.push(ProjectedCell {
                            text: scalar.format_display(fmt, unit),
                            numeric: scalar.as_f64().is_some(),
                            is_error: scalar.is_error(),
                        });
                    }
                    if pivot.show_totals && col_tuples.len() > 1 {
                        let total_scalar = if let Some(err) = row_err {
                            CalcScalar::Error(err)
                        } else if row_has_num {
                            CalcScalar::number(row_sum)
                        } else {
                            CalcScalar::Empty
                        };
                        cells.push(ProjectedCell {
                            text: total_scalar.format_display(fmt, unit),
                            numeric: total_scalar.as_f64().is_some(),
                            is_error: total_scalar.is_error(),
                        });
                    }
                    rows.push(ProjectedRow {
                        labels,
                        cells,
                        is_total: false,
                    });
                }
            }
        }
        MetricAxis::Columns => {
            for d in row_dims.iter().filter(|d| !pivot.filters.contains_key(*d)) {
                row_header_labels.push(d.clone());
            }
            if row_header_labels.is_empty() {
                row_header_labels.push("Item".to_string());
            }
            for metric in metrics {
                for ct in &col_tuples {
                    if ct.is_empty() {
                        col_headers.push(metric.name.clone());
                    } else {
                        col_headers.push(format!("{} ({})", metric.name, format_tuple_label(ct)));
                    }
                }
            }

            for rt in &row_tuples {
                let labels = if rt.is_empty() {
                    vec!["Value".to_string()]
                } else {
                    rt.iter().map(|(_, item)| item.clone()).collect()
                };
                let mut cells = Vec::new();
                for metric in metrics {
                    let fmt = metric.number_format.as_deref();
                    let unit = metric.unit.as_deref();
                    for ct in &col_tuples {
                        let mut fixed = pivot.filters.clone();
                        for (d, i) in rt {
                            fixed.insert(d.clone(), i.clone());
                        }
                        for (d, i) in ct {
                            fixed.insert(d.clone(), i.clone());
                        }
                        let scalar = eval_cell_over_slice(model, &engine, &metric.name, &fixed);
                        cells.push(ProjectedCell {
                            text: scalar.format_display(fmt, unit),
                            numeric: scalar.as_f64().is_some(),
                            is_error: scalar.is_error(),
                        });
                    }
                }
                rows.push(ProjectedRow {
                    labels,
                    cells,
                    is_total: false,
                });
            }

            if pivot.show_totals && row_tuples.len() > 1 {
                let mut labels = vec!["Total".to_string()];
                labels.resize(row_header_labels.len(), String::new());
                let mut cells = Vec::new();
                for metric in metrics {
                    let fmt = metric.number_format.as_deref();
                    let unit = metric.unit.as_deref();
                    for ct in &col_tuples {
                        let mut fixed = pivot.filters.clone();
                        for (d, i) in ct {
                            fixed.insert(d.clone(), i.clone());
                        }
                        let scalar = eval_cell_over_slice(model, &engine, &metric.name, &fixed);
                        cells.push(ProjectedCell {
                            text: scalar.format_display(fmt, unit),
                            numeric: scalar.as_f64().is_some(),
                            is_error: scalar.is_error(),
                        });
                    }
                }
                rows.push(ProjectedRow {
                    labels,
                    cells,
                    is_total: true,
                });
            }
        }
    }

    let unit_note = if pivot.filters.is_empty() {
        None
    } else {
        let parts: Vec<String> = pivot
            .filters
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        Some(parts.join(", "))
    };

    ProjectedTable {
        id: model.id.clone(),
        title: model.title.clone(),
        row_header_labels,
        col_headers,
        rows,
        unit_note,
        equation_latex: model.equation_latex.clone(),
    }
}

/// Render a `ProjectedTable` into semantic HTML (or valid XHTML5 for ePub 3).
pub fn render_calc_table_html(table: &ProjectedTable, compact: bool, xhtml: bool) -> String {
    let mut out = String::new();
    let cls = if compact {
        "calc-table calc-table-compact"
    } else {
        "calc-table"
    };
    out.push_str(&format!(
        "<figure class=\"{cls}\" data-calc-id=\"{}\">\n",
        escape_html(&table.id)
    ));
    if !table.title.trim().is_empty() {
        out.push_str(&format!(
            "<figcaption>{}</figcaption>\n",
            escape_html(&table.title)
        ));
    }
    if let Some(filter_note) = &table.unit_note {
        out.push_str(&format!(
            "<p class=\"calc-filter\">{}</p>\n",
            escape_html(filter_note)
        ));
    }
    out.push_str("<table>\n<thead>\n<tr>");
    for rh in &table.row_header_labels {
        out.push_str(&format!("<th>{}</th>", escape_html(rh)));
    }
    for ch in &table.col_headers {
        out.push_str(&format!("<th>{}</th>", escape_html(ch)));
    }
    out.push_str("</tr>\n</thead>\n<tbody>\n");

    let max_rows = if compact { 6 } else { usize::MAX };
    for row in table.rows.iter().take(max_rows) {
        let row_cls = if row.is_total {
            " class=\"calc-total\""
        } else {
            ""
        };
        out.push_str(&format!("<tr{row_cls}>"));
        for lbl in &row.labels {
            out.push_str(&format!("<th>{}</th>", escape_html(lbl)));
        }
        for cell in &row.cells {
            let td_cls = if cell.is_error {
                " class=\"calc-error\""
            } else if cell.numeric {
                " class=\"calc-num\""
            } else {
                ""
            };
            out.push_str(&format!("<td{td_cls}>{}</td>", escape_html(&cell.text)));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody>\n</table>\n");
    if let Some(eq) = &table.equation_latex
        && !xhtml
    {
        out.push_str(&format!(
            "<p class=\"calc-equation\"><code>{}</code></p>\n",
            escape_html(eq)
        ));
    }
    out.push_str("</figure>\n");
    out
}

/// Plain text summary of a projected table for presenter notes / layout measurement.
pub fn render_calc_table_plain_summary(table: &ProjectedTable) -> String {
    let mut lines = Vec::new();
    if !table.title.is_empty() {
        lines.push(table.title.clone());
    }
    let mut header = table.row_header_labels.join(" | ");
    if !table.col_headers.is_empty() {
        if !header.is_empty() {
            header.push_str(" | ");
        }
        header.push_str(&table.col_headers.join(" | "));
    }
    if !header.is_empty() {
        lines.push(header);
    }
    for row in &table.rows {
        let mut parts: Vec<String> = row.labels.clone();
        for cell in &row.cells {
            parts.push(cell.text.clone());
        }
        lines.push(parts.join(" | "));
    }
    lines.join("\n")
}
