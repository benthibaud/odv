mod eval;
mod formula;
mod project;
mod types;

pub use eval::{CalcDocumentContext, CalcEngine, CellKey};
pub use formula::effective_metric_dimensions;
pub use project::{
    ProjectedCell, ProjectedRow, ProjectedTable, project_table, render_calc_table_html,
    render_calc_table_plain_summary,
};
pub use types::{
    CalcError, CalcModel, CalcNumber, CalcScalar, Coord, Dimension, MetricAxis, MetricSpec,
    PivotSpec, SparseInput, validate_equation_latex,
};
