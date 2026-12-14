use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

use gridcraft_core::{CellError, DateSystem, Value};
use gridcraft_math::{MathList, check as check_latex, layout as layout_latex};
use gridcraft_numfmt::{NumberFormat, format_value};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical finite/NaN wrapper so `DocumentAst` can keep `Eq` and `PartialEq`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CalcNumber(pub f64);

impl CalcNumber {
    pub fn new(value: f64) -> Self {
        if value == 0.0 { Self(0.0) } else { Self(value) }
    }

    pub fn as_f64(self) -> f64 {
        self.0
    }

    fn canonical_bits(self) -> u64 {
        if self.0.is_nan() {
            f64::NAN.to_bits()
        } else if self.0 == 0.0 {
            0.0_f64.to_bits()
        } else {
            self.0.to_bits()
        }
    }
}

impl PartialEq for CalcNumber {
    fn eq(&self, other: &Self) -> bool {
        self.canonical_bits() == other.canonical_bits()
    }
}

impl Eq for CalcNumber {}

impl Hash for CalcNumber {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.canonical_bits().hash(state);
    }
}

impl PartialOrd for CalcNumber {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CalcNumber {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// Explicit calculation errors (never masked as fake success).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Error)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum CalcError {
    #[error("Division by zero")]
    DivZero,
    #[error("Circular dependency: {0}")]
    Cycle(String),
    #[error("Unknown reference: {0}")]
    UnknownReference(String),
    #[error("Formula syntax error: {0}")]
    Parse(String),
    #[error("Evaluation error: {0}")]
    Eval(String),
    #[error("Dimension mismatch: {0}")]
    DimensionMismatch(String),
    #[error("Invalid LaTeX equation: {0}")]
    InvalidEquation(String),
}

impl CalcError {
    pub fn as_display_code(&self) -> &'static str {
        match self {
            Self::DivZero => "#DIV/0!",
            Self::Cycle(_) => "#CYCLE!",
            Self::UnknownReference(_) => "#REF!",
            Self::Parse(_) => "#PARSE!",
            Self::Eval(_) => "#VALUE!",
            Self::DimensionMismatch(_) => "#DIM!",
            Self::InvalidEquation(_) => "#MATH!",
        }
    }
}

/// Scalar value stored in sparse inputs, DAG cache and inline projections.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum CalcScalar {
    #[default]
    Empty,
    Number(CalcNumber),
    Text(String),
    Bool(bool),
    Error(CalcError),
}

impl CalcScalar {
    pub fn number(n: f64) -> Self {
        if n.is_finite() {
            Self::Number(CalcNumber::new(n))
        } else {
            Self::Error(CalcError::Eval("Non-finite numeric result".into()))
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(n.as_f64()),
            _ => None,
        }
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    pub fn to_gridcraft_value(&self) -> Value {
        match self {
            Self::Empty => Value::Empty,
            Self::Number(n) => Value::number(n.as_f64()),
            Self::Text(s) => Value::text(s.as_str()),
            Self::Bool(b) => Value::Bool(*b),
            Self::Error(e) => Value::Error(match e {
                CalcError::DivZero => CellError::Div0,
                CalcError::Cycle(_) => CellError::Circ,
                CalcError::UnknownReference(_) => CellError::Ref,
                CalcError::Parse(_) | CalcError::Eval(_) | CalcError::DimensionMismatch(_) => {
                    CellError::Value
                }
                CalcError::InvalidEquation(_) => CellError::Calc,
            }),
        }
    }

    pub fn from_gridcraft_value(value: Value) -> Self {
        match value {
            Value::Empty => Self::Empty,
            Value::Number(n) => Self::number(n),
            Value::Text(s) => Self::Text(s.to_string()),
            Value::Bool(b) => Self::Bool(b),
            Value::Error(e) => Self::Error(match e {
                CellError::Div0 => CalcError::DivZero,
                CellError::Circ => CalcError::Cycle("Function cycle".into()),
                CellError::Ref => CalcError::UnknownReference("Reference error".into()),
                _ => CalcError::Eval(e.as_str().to_string()),
            }),
            Value::Array(arr) => match arr.data.first() {
                Some(first) => Self::from_gridcraft_value(first.clone()),
                None => Self::Empty,
            },
        }
    }

    pub fn format_display(&self, number_format: Option<&str>, unit: Option<&str>) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Error(e) => e.as_display_code().to_string(),
            Self::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            Self::Text(t) => t.clone(),
            Self::Number(n) => {
                let fmt = number_format
                    .filter(|s| !s.trim().is_empty())
                    .map(NumberFormat::parse_cached)
                    .unwrap_or_else(NumberFormat::general);
                let formatted = format_value(&Value::number(n.as_f64()), &fmt, DateSystem::D1900);
                let base = formatted.text;
                match unit.map(str::trim).filter(|u| !u.is_empty()) {
                    Some(u) => format!("{base} {u}"),
                    None => base,
                }
            }
        }
    }
}

/// Named coordinate mapping dimension name -> item name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct Coord(pub BTreeMap<String, String>);

impl Coord {
    pub fn scalar() -> Self {
        Self(BTreeMap::new())
    }

    pub fn from_pairs(pairs: &[(&str, &str)]) -> Self {
        let mut map = BTreeMap::new();
        for (dim, item) in pairs {
            map.insert((*dim).to_string(), (*item).to_string());
        }
        Self(map)
    }

    pub fn get(&self, dim: &str) -> Option<&str> {
        self.0.get(dim).map(String::as_str)
    }

    /// Project this coordinate onto the subset of dimensions `dims` (automatic broadcasting).
    pub fn project(&self, dims: &[String]) -> Self {
        let mut map = BTreeMap::new();
        for dim in dims {
            if let Some(item) = self.0.get(dim) {
                map.insert(dim.clone(), item.clone());
            }
        }
        Self(map)
    }

    pub fn matches_filter(&self, filter: &BTreeMap<String, String>) -> bool {
        filter
            .iter()
            .all(|(dim, item)| self.0.get(dim).is_none_or(|actual| actual == item))
    }
}

/// Named dimension with ordered items (Lotus Improv category).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dimension {
    pub name: String,
    pub items: Vec<String>,
}

/// Named metric (input or global formula).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricSpec {
    pub name: String,
    #[serde(default)]
    pub dimensions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

/// Sparse input cell stored in `CalcModel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SparseInput {
    pub metric: String,
    #[serde(default)]
    pub coord: BTreeMap<String, String>,
    pub value: CalcScalar,
}

/// Whether metrics appear as rows or columns in a projected table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MetricAxis {
    #[default]
    Rows,
    Columns,
}

/// Read-only view configuration for projecting and pivoting a `CalcModel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PivotSpec {
    #[serde(default)]
    pub rows: Vec<String>,
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub filters: BTreeMap<String, String>,
    #[serde(default)]
    pub metric_axis: MetricAxis,
    #[serde(default = "default_show_totals")]
    pub show_totals: bool,
}

fn default_show_totals() -> bool {
    true
}

impl Default for PivotSpec {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            columns: Vec::new(),
            filters: BTreeMap::new(),
            metric_axis: MetricAxis::Rows,
            show_totals: true,
        }
    }
}

/// Single-source dimensional calculation block stored inside `DocumentAst`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcModel {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub dimensions: Vec<Dimension>,
    #[serde(default)]
    pub metrics: Vec<MetricSpec>,
    #[serde(default)]
    pub inputs: Vec<SparseInput>,
    #[serde(default)]
    pub default_view: PivotSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equation_latex: Option<String>,
}

impl CalcModel {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            dimensions: Vec::new(),
            metrics: Vec::new(),
            inputs: Vec::new(),
            default_view: PivotSpec::default(),
            equation_latex: None,
        }
    }

    pub fn add_dimension(
        &mut self,
        name: impl Into<String>,
        items: impl IntoIterator<Item = impl Into<String>>,
    ) {
        let name = name.into();
        let items: Vec<String> = items.into_iter().map(Into::into).collect();
        if let Some(existing) = self.dimensions.iter_mut().find(|d| d.name == name) {
            existing.items = items;
        } else {
            self.dimensions.push(Dimension { name, items });
        }
    }

    pub fn add_input_metric(
        &mut self,
        name: impl Into<String>,
        dimensions: impl IntoIterator<Item = impl Into<String>>,
        number_format: Option<&str>,
        unit: Option<&str>,
    ) {
        self.upsert_metric(MetricSpec {
            name: name.into(),
            dimensions: dimensions.into_iter().map(Into::into).collect(),
            formula: None,
            number_format: number_format.map(str::to_string),
            unit: unit.map(str::to_string),
        });
    }

    pub fn add_formula_metric(
        &mut self,
        name: impl Into<String>,
        dimensions: impl IntoIterator<Item = impl Into<String>>,
        formula: impl Into<String>,
        number_format: Option<&str>,
        unit: Option<&str>,
    ) {
        self.upsert_metric(MetricSpec {
            name: name.into(),
            dimensions: dimensions.into_iter().map(Into::into).collect(),
            formula: Some(formula.into()),
            number_format: number_format.map(str::to_string),
            unit: unit.map(str::to_string),
        });
    }

    fn upsert_metric(&mut self, spec: MetricSpec) {
        if let Some(existing) = self.metrics.iter_mut().find(|m| m.name == spec.name) {
            *existing = spec;
        } else {
            self.metrics.push(spec);
        }
    }

    pub fn set_input_value(&mut self, metric: impl Into<String>, coord: Coord, value: CalcScalar) {
        let metric = metric.into();
        if value == CalcScalar::Empty {
            self.inputs
                .retain(|entry| !(entry.metric == metric && entry.coord == coord.0));
            return;
        }
        if let Some(existing) = self
            .inputs
            .iter_mut()
            .find(|entry| entry.metric == metric && entry.coord == coord.0)
        {
            existing.value = value;
        } else {
            self.inputs.push(SparseInput {
                metric,
                coord: coord.0,
                value,
            });
        }
    }

    pub fn set_equation_latex(&mut self, latex: impl Into<String>) -> Result<(), CalcError> {
        let latex = latex.into();
        validate_equation_latex(&latex)?;
        self.equation_latex = Some(latex);
        Ok(())
    }

    pub fn dimension(&self, name: &str) -> Option<&Dimension> {
        self.dimensions.iter().find(|d| d.name == name)
    }

    pub fn metric(&self, name: &str) -> Option<&MetricSpec> {
        self.metrics.iter().find(|m| m.name == name)
    }
}

/// Validate and lay out a LaTeX equation using `gridcraft-math` (RaTeX gate).
pub fn validate_equation_latex(latex: &str) -> Result<MathList, CalcError> {
    check_latex(latex).map_err(|e| CalcError::InvalidEquation(e.message))?;
    layout_latex(latex).map_err(|e| CalcError::InvalidEquation(e.message))
}
