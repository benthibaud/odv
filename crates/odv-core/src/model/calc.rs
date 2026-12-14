use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

use gridcraft_core::{Array, CellError, DateSystem, Value};
use gridcraft_functions::{Arg, Ctx as FnCtx};
use gridcraft_math::{MathList, check as check_latex, layout as layout_latex};
use gridcraft_numfmt::{NumberFormat, format_value, text_function};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ast::{BlockNode, DocumentAst, escape_html};
use crate::model::lists::{FilterOp, ListAggregateOp, ListFilter, StructuredList, TypedValue};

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

// ---------------------------------------------------------------------------
// Formula parser & AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Literal(CalcScalar),
    Ref {
        metric: String,
        items: Vec<String>,
        slices: Vec<(String, String)>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnaryOp {
    Plus,
    Minus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Dot,
}

fn tokenize(input: &str) -> Result<Vec<Token>, CalcError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            '[' => {
                tokens.push(Token::LBracket);
                i += 1;
            }
            ']' => {
                tokens.push(Token::RBracket);
                i += 1;
            }
            ',' | ';' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            '.' => {
                tokens.push(Token::Dot);
                i += 1;
            }
            '=' => {
                tokens.push(Token::Eq);
                i += 1;
            }
            '!' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Ne);
                    i += 2;
                } else {
                    return Err(CalcError::Parse("Expected '=' after '!'".into()));
                }
            }
            '<' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Le);
                    i += 2;
                } else if i + 1 < chars.len() && chars[i + 1] == '>' {
                    tokens.push(Token::Ne);
                    i += 2;
                } else {
                    tokens.push(Token::Lt);
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Ge);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                let mut text = String::new();
                let mut closed = false;
                while i < chars.len() {
                    if chars[i] == '"' {
                        if i + 1 < chars.len() && chars[i + 1] == '"' {
                            text.push('"');
                            i += 2;
                        } else {
                            closed = true;
                            i += 1;
                            break;
                        }
                    } else {
                        text.push(chars[i]);
                        i += 1;
                    }
                }
                if !closed {
                    return Err(CalcError::Parse("Unterminated string literal".into()));
                }
                tokens.push(Token::Text(text));
            }
            c if c.is_ascii_digit() => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                if i < chars.len()
                    && chars[i] == '.'
                    && i + 1 < chars.len()
                    && chars[i + 1].is_ascii_digit()
                {
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                    let exp_pos = i;
                    i += 1;
                    if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                        i += 1;
                    }
                    if i < chars.len() && chars[i].is_ascii_digit() {
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                    } else {
                        i = exp_pos;
                    }
                }
                let raw: String = chars[start..i].iter().collect();
                let num = raw
                    .parse::<f64>()
                    .map_err(|_| CalcError::Parse(format!("Invalid number literal: {raw}")))?;
                tokens.push(Token::Number(num));
            }
            c if is_ident_start(c) => {
                let start = i;
                i += 1;
                while i < chars.len() && is_ident_continue(chars[i]) {
                    i += 1;
                }
                let ident: String = chars[start..i].iter().collect();
                tokens.push(Token::Ident(ident));
            }
            other => {
                return Err(CalcError::Parse(format!("Unexpected character '{other}'")));
            }
        }
    }
    Ok(tokens)
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn parse_formula(&mut self) -> Result<Expr, CalcError> {
        let expr = self.parse_comparison()?;
        if let Some(tok) = self.peek() {
            return Err(CalcError::Parse(format!(
                "Unexpected trailing token: {tok:?}"
            )));
        }
        Ok(expr)
    }

    fn parse_comparison(&mut self) -> Result<Expr, CalcError> {
        let mut left = self.parse_additive()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Eq => BinaryOp::Eq,
                Token::Ne => BinaryOp::Ne,
                Token::Lt => BinaryOp::Lt,
                Token::Le => BinaryOp::Le,
                Token::Gt => BinaryOp::Gt,
                Token::Ge => BinaryOp::Ge,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_additive()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, CalcError> {
        let mut left = self.parse_multiplicative()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Plus => BinaryOp::Add,
                Token::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_multiplicative()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, CalcError> {
        let mut left = self.parse_power()?;
        while let Some(tok) = self.peek() {
            let op = match tok {
                Token::Star => BinaryOp::Mul,
                Token::Slash => BinaryOp::Div,
                _ => break,
            };
            self.pos += 1;
            let right = self.parse_power()?;
            left = Expr::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_power(&mut self) -> Result<Expr, CalcError> {
        let base = self.parse_unary()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.pos += 1;
            let exp = self.parse_power()?;
            Ok(Expr::Binary {
                op: BinaryOp::Pow,
                left: Box::new(base),
                right: Box::new(exp),
            })
        } else {
            Ok(base)
        }
    }

    fn parse_unary(&mut self) -> Result<Expr, CalcError> {
        match self.peek() {
            Some(Token::Plus) => {
                self.pos += 1;
                Ok(Expr::Unary {
                    op: UnaryOp::Plus,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            Some(Token::Minus) => {
                self.pos += 1;
                Ok(Expr::Unary {
                    op: UnaryOp::Minus,
                    expr: Box::new(self.parse_unary()?),
                })
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, CalcError> {
        let Some(tok) = self.next() else {
            return Err(CalcError::Parse("Unexpected end of formula".into()));
        };
        match tok {
            Token::Number(n) => Ok(Expr::Literal(CalcScalar::number(n))),
            Token::Text(t) => Ok(Expr::Literal(CalcScalar::Text(t))),
            Token::LParen => {
                let inner = self.parse_comparison()?;
                match self.next() {
                    Some(Token::RParen) => Ok(inner),
                    _ => Err(CalcError::Parse("Expected ')'".into())),
                }
            }
            Token::Ident(name) => {
                if name.eq_ignore_ascii_case("TRUE")
                    && !matches!(
                        self.peek(),
                        Some(Token::LParen | Token::Dot | Token::LBracket)
                    )
                {
                    return Ok(Expr::Literal(CalcScalar::Bool(true)));
                }
                if name.eq_ignore_ascii_case("FALSE")
                    && !matches!(
                        self.peek(),
                        Some(Token::LParen | Token::Dot | Token::LBracket)
                    )
                {
                    return Ok(Expr::Literal(CalcScalar::Bool(false)));
                }

                // Dotted function name like STDEV.S(...) or STDEV.P(...)
                let mut fn_name = name.clone();
                let mut items = Vec::new();
                while matches!(self.peek(), Some(Token::Dot)) {
                    self.pos += 1;
                    match self.next() {
                        Some(Token::Ident(part)) => {
                            fn_name.push('.');
                            fn_name.push_str(&part);
                            items.push(part);
                        }
                        Some(Token::Number(n)) => {
                            let part = n.to_string();
                            fn_name.push('.');
                            fn_name.push_str(&part);
                            items.push(part);
                        }
                        _ => {
                            return Err(CalcError::Parse("Expected identifier after '.'".into()));
                        }
                    }
                }

                if matches!(self.peek(), Some(Token::LParen)) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.parse_comparison()?);
                            match self.peek() {
                                Some(Token::Comma) => {
                                    self.pos += 1;
                                }
                                Some(Token::RParen) => break,
                                _ => {
                                    return Err(CalcError::Parse(
                                        "Expected ',' or ')' in function call".into(),
                                    ));
                                }
                            }
                        }
                    }
                    self.pos += 1; // consume RParen
                    return Ok(Expr::Call {
                        name: fn_name,
                        args,
                    });
                }

                let mut slices = Vec::new();
                if matches!(self.peek(), Some(Token::LBracket)) {
                    self.pos += 1;
                    if !matches!(self.peek(), Some(Token::RBracket)) {
                        loop {
                            let dim = match self.next() {
                                Some(Token::Ident(d)) => d,
                                _ => {
                                    return Err(CalcError::Parse(
                                        "Expected dimension name inside [...]".into(),
                                    ));
                                }
                            };
                            if !matches!(self.next(), Some(Token::Eq)) {
                                return Err(CalcError::Parse(
                                    "Expected '=' in dimension slice".into(),
                                ));
                            }
                            let item = match self.next() {
                                Some(Token::Text(t)) | Some(Token::Ident(t)) => t,
                                _ => {
                                    return Err(CalcError::Parse(
                                        "Expected item name in dimension slice".into(),
                                    ));
                                }
                            };
                            slices.push((dim, item));
                            match self.peek() {
                                Some(Token::Comma) => self.pos += 1,
                                Some(Token::RBracket) => break,
                                _ => {
                                    return Err(CalcError::Parse(
                                        "Expected ',' or ']' in dimension slice".into(),
                                    ));
                                }
                            }
                        }
                    }
                    self.pos += 1; // consume RBracket
                }

                Ok(Expr::Ref {
                    metric: name,
                    items,
                    slices,
                })
            }
            other => Err(CalcError::Parse(format!("Unexpected token: {other:?}"))),
        }
    }
}

fn parse_formula(input: &str) -> Result<Expr, CalcError> {
    let trimmed = input.trim().strip_prefix('=').unwrap_or(input).trim();
    if trimmed.is_empty() {
        return Err(CalcError::Parse("Empty formula".into()));
    }
    let tokens = tokenize(trimmed)?;
    let mut parser = Parser { tokens, pos: 0 };
    parser.parse_formula()
}

fn is_dimensional_aggregate(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "SUM"
            | "AVERAGE"
            | "AVG"
            | "MIN"
            | "MAX"
            | "COUNT"
            | "MEDIAN"
            | "STDEV"
            | "STDEV.S"
            | "STDEV.P"
    )
}

fn canonical_fn_name(name: &str) -> &str {
    if name.eq_ignore_ascii_case("AVG") {
        "AVERAGE"
    } else {
        name
    }
}

fn collect_direct_metric_refs(expr: &Expr, under_aggregate: bool, out: &mut Vec<String>) {
    match expr {
        Expr::Literal(_) => {}
        Expr::Ref {
            metric,
            items,
            slices,
        } => {
            if !under_aggregate && items.is_empty() && slices.is_empty() && !out.contains(metric) {
                out.push(metric.clone());
            }
        }
        Expr::Unary { expr, .. } => collect_direct_metric_refs(expr, under_aggregate, out),
        Expr::Binary { left, right, .. } => {
            collect_direct_metric_refs(left, under_aggregate, out);
            collect_direct_metric_refs(right, under_aggregate, out);
        }
        Expr::Call { name, args } => {
            let agg = under_aggregate || is_dimensional_aggregate(name);
            for arg in args {
                collect_direct_metric_refs(arg, agg, out);
            }
        }
    }
}

/// Effective ordered dimensions of a metric (explicit or inferred for formula metrics).
pub fn effective_metric_dimensions(model: &CalcModel, metric_name: &str) -> Vec<String> {
    fn infer(model: &CalcModel, metric_name: &str, visited: &mut BTreeSet<String>) -> Vec<String> {
        let Some(metric) = model.metric(metric_name) else {
            return Vec::new();
        };
        if !metric.dimensions.is_empty() {
            return metric.dimensions.clone();
        }
        let Some(formula) = &metric.formula else {
            return Vec::new();
        };
        if !visited.insert(metric_name.to_string()) {
            return Vec::new();
        }
        let Ok(expr) = parse_formula(formula) else {
            return Vec::new();
        };
        let mut refs = Vec::new();
        collect_direct_metric_refs(&expr, false, &mut refs);
        let mut dims = Vec::new();
        for dep in refs {
            for d in infer(model, &dep, visited) {
                if !dims.contains(&d) {
                    dims.push(d);
                }
            }
        }
        dims
    }

    let mut visited = BTreeSet::new();
    infer(model, metric_name, &mut visited)
}

fn enumerate_coords_for_dims(model: &CalcModel, dims: &[String]) -> Result<Vec<Coord>, CalcError> {
    if dims.is_empty() {
        return Ok(vec![Coord::scalar()]);
    }
    let mut coords = vec![BTreeMap::new()];
    for dim_name in dims {
        let Some(dim) = model.dimension(dim_name) else {
            return Err(CalcError::UnknownReference(format!(
                "Dimension '{dim_name}'"
            )));
        };
        let mut next = Vec::with_capacity(coords.len() * dim.items.len().max(1));
        for base in &coords {
            for item in &dim.items {
                let mut cloned = base.clone();
                cloned.insert(dim_name.clone(), item.clone());
                next.push(cloned);
            }
        }
        coords = next;
    }
    Ok(coords.into_iter().map(Coord).collect())
}

// ---------------------------------------------------------------------------
// Incremental Sparse DAG Engine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellKey {
    pub metric: String,
    pub coord: Coord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VisitState {
    Visiting,
    Visited,
}

struct OdvFnCtx;

impl FnCtx for OdvFnCtx {
    fn date_system(&self) -> DateSystem {
        DateSystem::D1900
    }

    fn now_serial(&self) -> f64 {
        0.0
    }

    fn random(&mut self) -> f64 {
        0.5
    }
}

/// Incremental sparse DAG engine for `CalcModel`.
#[derive(Debug, Clone)]
pub struct CalcEngine {
    model: CalcModel,
    parsed: BTreeMap<String, Result<Expr, CalcError>>,
    effective_dims: BTreeMap<String, Vec<String>>,
    inputs: BTreeMap<CellKey, CalcScalar>,
    values: BTreeMap<CellKey, CalcScalar>,
    deps: BTreeMap<CellKey, BTreeSet<CellKey>>,
    dependents: BTreeMap<CellKey, BTreeSet<CellKey>>,
    dirty: BTreeSet<CellKey>,
    eval_count: u64,
    last_recalculated: Vec<CellKey>,
    lists: BTreeMap<String, StructuredList>,
}

impl CalcEngine {
    pub fn from_model(model: &CalcModel) -> Self {
        Self::from_model_with_lists(model, &[])
    }

    pub fn from_model_with_lists(model: &CalcModel, lists: &[&StructuredList]) -> Self {
        let mut parsed = BTreeMap::new();
        let mut effective_dims = BTreeMap::new();
        for metric in &model.metrics {
            effective_dims.insert(
                metric.name.clone(),
                effective_metric_dimensions(model, &metric.name),
            );
            if let Some(formula) = &metric.formula {
                parsed.insert(metric.name.clone(), parse_formula(formula));
            }
        }

        let mut inputs = BTreeMap::new();
        let mut values = BTreeMap::new();
        for inp in &model.inputs {
            let key = CellKey {
                metric: inp.metric.clone(),
                coord: Coord(inp.coord.clone()),
            };
            inputs.insert(key.clone(), inp.value.clone());
            values.insert(key, inp.value.clone());
        }

        let mut dirty = BTreeSet::new();
        for metric in &model.metrics {
            if metric.formula.is_none() {
                continue;
            }
            let dims = effective_dims
                .get(&metric.name)
                .cloned()
                .unwrap_or_default();
            match enumerate_coords_for_dims(model, &dims) {
                Ok(coords) => {
                    for coord in coords {
                        dirty.insert(CellKey {
                            metric: metric.name.clone(),
                            coord,
                        });
                    }
                }
                Err(err) => {
                    values.insert(
                        CellKey {
                            metric: metric.name.clone(),
                            coord: Coord::scalar(),
                        },
                        CalcScalar::Error(err),
                    );
                }
            }
        }

        let mut list_map = BTreeMap::new();
        for list in lists {
            list_map.insert(list.id.clone(), (*list).clone());
        }

        let mut engine = Self {
            model: model.clone(),
            parsed,
            effective_dims,
            inputs,
            values,
            deps: BTreeMap::new(),
            dependents: BTreeMap::new(),
            dirty,
            eval_count: 0,
            last_recalculated: Vec::new(),
            lists: list_map,
        };
        engine.recalculate();
        engine
    }

    pub fn eval_count(&self) -> u64 {
        self.eval_count
    }

    pub fn last_recalculated(&self) -> &[CellKey] {
        &self.last_recalculated
    }

    pub fn set_input(&mut self, metric: &str, coord: Coord, value: CalcScalar) {
        let key = CellKey {
            metric: metric.to_string(),
            coord,
        };
        if value == CalcScalar::Empty {
            self.inputs.remove(&key);
            self.values.remove(&key);
        } else {
            self.inputs.insert(key.clone(), value.clone());
            self.values.insert(key.clone(), value);
        }
        self.mark_dependents_dirty(&key);
    }

    fn mark_dependents_dirty(&mut self, root: &CellKey) {
        let mut stack = vec![root.clone()];
        let mut seen = BTreeSet::new();
        while let Some(node) = stack.pop() {
            if let Some(children) = self.dependents.get(&node) {
                for child in children {
                    if seen.insert(child.clone()) {
                        self.dirty.insert(child.clone());
                        stack.push(child.clone());
                    }
                }
            }
        }
    }

    pub fn recalculate(&mut self) {
        self.last_recalculated.clear();
        let pending: Vec<CellKey> = self.dirty.iter().cloned().collect();
        let mut visit = BTreeMap::new();
        for key in pending {
            if self.dirty.contains(&key) {
                self.eval_node(&key, &mut visit);
            }
        }
        self.dirty.clear();
    }

    fn eval_node(
        &mut self,
        key: &CellKey,
        visit: &mut BTreeMap<CellKey, VisitState>,
    ) -> CalcScalar {
        if let Some(state) = visit.get(key) {
            return match state {
                VisitState::Visiting => CalcScalar::Error(CalcError::Cycle(key.metric.clone())),
                VisitState::Visited => self.values.get(key).cloned().unwrap_or(CalcScalar::Empty),
            };
        }

        let Some(metric) = self.model.metric(&key.metric).cloned() else {
            return CalcScalar::Error(CalcError::UnknownReference(key.metric.clone()));
        };

        if metric.formula.is_none() {
            visit.insert(key.clone(), VisitState::Visited);
            return self.inputs.get(key).cloned().unwrap_or(CalcScalar::Empty);
        }

        if !self.dirty.contains(key)
            && let Some(cached) = self.values.get(key)
        {
            visit.insert(key.clone(), VisitState::Visited);
            return cached.clone();
        }

        visit.insert(key.clone(), VisitState::Visiting);

        let result = match self.parsed.get(&key.metric) {
            Some(Ok(expr)) => {
                let expr = expr.clone();
                let mut recorded_deps = BTreeSet::new();
                let val = self.eval_expr(&expr, &key.coord, visit, &mut recorded_deps);
                self.replace_dependencies(key, recorded_deps);
                val
            }
            Some(Err(err)) => CalcScalar::Error(err.clone()),
            None => CalcScalar::Empty,
        };

        self.values.insert(key.clone(), result.clone());
        self.dirty.remove(key);
        self.eval_count += 1;
        self.last_recalculated.push(key.clone());
        visit.insert(key.clone(), VisitState::Visited);
        result
    }

    fn replace_dependencies(&mut self, node: &CellKey, next_deps: BTreeSet<CellKey>) {
        if let Some(prev) = self.deps.get(node) {
            for old in prev {
                if let Some(rev) = self.dependents.get_mut(old) {
                    rev.remove(node);
                }
            }
        }
        for dep in &next_deps {
            self.dependents
                .entry(dep.clone())
                .or_default()
                .insert(node.clone());
        }
        self.deps.insert(node.clone(), next_deps);
    }

    fn resolve_ref_coord(
        &self,
        metric_name: &str,
        target_coord: &Coord,
        items: &[String],
        slices: &[(String, String)],
    ) -> Result<Coord, CalcError> {
        let Some(target_dims) = self.effective_dims.get(metric_name) else {
            return Err(CalcError::UnknownReference(metric_name.to_string()));
        };
        let mut resolved = target_coord.project(target_dims);

        for (dim, item) in slices {
            let Some(dim_def) = self.model.dimension(dim) else {
                return Err(CalcError::UnknownReference(format!("Dimension '{dim}'")));
            };
            if !dim_def.items.contains(item) {
                return Err(CalcError::UnknownReference(format!("{metric_name}.{item}")));
            }
            if !target_dims.contains(dim) {
                return Err(CalcError::DimensionMismatch(format!(
                    "Metric '{metric_name}' does not have dimension '{dim}'"
                )));
            }
            resolved.0.insert(dim.clone(), item.clone());
        }

        for item in items {
            let matching_dims: Vec<&String> = target_dims
                .iter()
                .filter(|d| {
                    self.model
                        .dimension(d)
                        .is_some_and(|def| def.items.contains(item))
                })
                .collect();
            if matching_dims.is_empty() {
                return Err(CalcError::UnknownReference(format!("{metric_name}.{item}")));
            }
            if matching_dims.len() > 1 {
                return Err(CalcError::DimensionMismatch(format!(
                    "Ambiguous item '{item}' on metric '{metric_name}'"
                )));
            }
            resolved.0.insert(matching_dims[0].clone(), item.clone());
        }

        for dim in target_dims {
            if !resolved.0.contains_key(dim) {
                return Err(CalcError::DimensionMismatch(format!(
                    "Missing dimension '{dim}' when referencing '{metric_name}'"
                )));
            }
        }
        Ok(resolved)
    }

    fn collect_aggregate_keys(
        &self,
        metric_name: &str,
        target_coord: &Coord,
        items: &[String],
        slices: &[(String, String)],
    ) -> Result<Vec<CellKey>, CalcError> {
        let Some(target_dims) = self.effective_dims.get(metric_name) else {
            return Err(CalcError::UnknownReference(metric_name.to_string()));
        };
        let mut fixed = target_coord.project(target_dims).0;
        for (dim, item) in slices {
            let Some(dim_def) = self.model.dimension(dim) else {
                return Err(CalcError::UnknownReference(format!("Dimension '{dim}'")));
            };
            if !dim_def.items.contains(item) {
                return Err(CalcError::UnknownReference(format!("{metric_name}.{item}")));
            }
            fixed.insert(dim.clone(), item.clone());
        }
        for item in items {
            let matching_dims: Vec<&String> = target_dims
                .iter()
                .filter(|d| {
                    self.model
                        .dimension(d)
                        .is_some_and(|def| def.items.contains(item))
                })
                .collect();
            if matching_dims.len() != 1 {
                return Err(CalcError::UnknownReference(format!("{metric_name}.{item}")));
            }
            fixed.insert(matching_dims[0].clone(), item.clone());
        }

        let remaining_dims: Vec<String> = target_dims
            .iter()
            .filter(|d| !fixed.contains_key(*d))
            .cloned()
            .collect();
        let tail_coords = enumerate_coords_for_dims(&self.model, &remaining_dims)?;
        let mut keys = Vec::with_capacity(tail_coords.len());
        for tail in tail_coords {
            let mut full = fixed.clone();
            for (k, v) in tail.0 {
                full.insert(k, v);
            }
            keys.push(CellKey {
                metric: metric_name.to_string(),
                coord: Coord(full),
            });
        }
        Ok(keys)
    }

    fn eval_expr(
        &mut self,
        expr: &Expr,
        target_coord: &Coord,
        visit: &mut BTreeMap<CellKey, VisitState>,
        recorded_deps: &mut BTreeSet<CellKey>,
    ) -> CalcScalar {
        match expr {
            Expr::Literal(val) => val.clone(),
            Expr::Ref {
                metric,
                items,
                slices,
            } => match self.resolve_ref_coord(metric, target_coord, items, slices) {
                Ok(coord) => {
                    let dep_key = CellKey {
                        metric: metric.clone(),
                        coord,
                    };
                    recorded_deps.insert(dep_key.clone());
                    self.eval_node(&dep_key, visit)
                }
                Err(err) => CalcScalar::Error(err),
            },
            Expr::Unary { op, expr } => {
                let inner = self.eval_expr(expr, target_coord, visit, recorded_deps);
                match inner {
                    CalcScalar::Error(e) => CalcScalar::Error(e),
                    _ => match coerce_number(&inner) {
                        Ok(n) => CalcScalar::number(match op {
                            UnaryOp::Plus => n,
                            UnaryOp::Minus => -n,
                        }),
                        Err(e) => CalcScalar::Error(e),
                    },
                }
            }
            Expr::Binary { op, left, right } => {
                let l = self.eval_expr(left, target_coord, visit, recorded_deps);
                if l.is_error() {
                    return l;
                }
                let r = self.eval_expr(right, target_coord, visit, recorded_deps);
                if r.is_error() {
                    return r;
                }
                eval_binary(*op, &l, &r)
            }
            Expr::Call { name, args } => {
                self.eval_function(name, args, target_coord, visit, recorded_deps)
            }
        }
    }

    fn eval_function(
        &mut self,
        name: &str,
        args: &[Expr],
        target_coord: &Coord,
        visit: &mut BTreeMap<CellKey, VisitState>,
        recorded_deps: &mut BTreeSet<CellKey>,
    ) -> CalcScalar {
        let upper = name.to_ascii_uppercase();
        if upper == "IF" {
            if args.len() < 2 || args.len() > 3 {
                return CalcScalar::Error(CalcError::Eval("IF expects 2 or 3 arguments".into()));
            }
            let cond = self.eval_expr(&args[0], target_coord, visit, recorded_deps);
            if cond.is_error() {
                return cond;
            }
            let truthy = match cond {
                CalcScalar::Bool(b) => b,
                CalcScalar::Number(n) => n.as_f64() != 0.0,
                CalcScalar::Empty => false,
                CalcScalar::Text(t) => !t.is_empty(),
                CalcScalar::Error(e) => return CalcScalar::Error(e),
            };
            return if truthy {
                self.eval_expr(&args[1], target_coord, visit, recorded_deps)
            } else if args.len() == 3 {
                self.eval_expr(&args[2], target_coord, visit, recorded_deps)
            } else {
                CalcScalar::Bool(false)
            };
        }

        if upper == "TEXT" {
            if args.len() != 2 {
                return CalcScalar::Error(CalcError::Eval("TEXT expects 2 arguments".into()));
            }
            let val = self.eval_expr(&args[0], target_coord, visit, recorded_deps);
            if val.is_error() {
                return val;
            }
            let fmt = self.eval_expr(&args[1], target_coord, visit, recorded_deps);
            if fmt.is_error() {
                return fmt;
            }
            let code = match fmt {
                CalcScalar::Text(s) => s,
                _ => return CalcScalar::Error(CalcError::Eval("TEXT format must be text".into())),
            };
            return match text_function(&val.to_gridcraft_value(), &code, DateSystem::D1900) {
                Ok(s) => CalcScalar::Text(s),
                Err(e) => CalcScalar::from_gridcraft_value(Value::Error(e)),
            };
        }

        if let Some(agg_op) = match upper.as_str() {
            "LIST_SUM" => Some(ListAggregateOp::Sum),
            "LIST_AVG" => Some(ListAggregateOp::Avg),
            "LIST_MIN" => Some(ListAggregateOp::Min),
            "LIST_MAX" => Some(ListAggregateOp::Max),
            "LIST_COUNT" => Some(ListAggregateOp::Count),
            _ => None,
        } {
            return self.eval_list_aggregate(agg_op, args, target_coord, visit, recorded_deps);
        }

        let canonical = canonical_fn_name(&upper);
        let Some(spec) = gridcraft_functions::lookup(canonical) else {
            return CalcScalar::Error(CalcError::UnknownReference(format!("Function '{name}'")));
        };

        let mut fn_args = Vec::with_capacity(args.len());
        let is_agg = is_dimensional_aggregate(&upper);
        for arg in args {
            if is_agg
                && let Expr::Ref {
                    metric,
                    items,
                    slices,
                } = arg
            {
                let keys = match self.collect_aggregate_keys(metric, target_coord, items, slices) {
                    Ok(k) => k,
                    Err(e) => return CalcScalar::Error(e),
                };
                if keys.is_empty() {
                    fn_args.push(Arg::val(Value::Empty));
                    continue;
                }
                let mut vals = Vec::with_capacity(keys.len());
                for k in keys {
                    recorded_deps.insert(k.clone());
                    let v = self.eval_node(&k, visit);
                    if v.is_error() {
                        return v;
                    }
                    vals.push(v.to_gridcraft_value());
                }
                if let Some(arr) = Array::new(vals.len(), 1, vals) {
                    fn_args.push(Arg::reference(Value::from(arr)));
                } else {
                    fn_args.push(Arg::val(Value::Empty));
                }
                continue;
            }

            let val = self.eval_expr(arg, target_coord, visit, recorded_deps);
            if val.is_error() {
                return val;
            }
            fn_args.push(Arg::val(val.to_gridcraft_value()));
        }

        let mut ctx = OdvFnCtx;
        let out = gridcraft_functions::call(spec, &fn_args, &mut ctx);
        CalcScalar::from_gridcraft_value(out)
    }

    fn eval_list_aggregate(
        &mut self,
        op: ListAggregateOp,
        args: &[Expr],
        target_coord: &Coord,
        visit: &mut BTreeMap<CellKey, VisitState>,
        recorded_deps: &mut BTreeSet<CellKey>,
    ) -> CalcScalar {
        let min_args = if op == ListAggregateOp::Count { 1 } else { 2 };
        let max_args = min_args + 2;
        if args.len() < min_args || args.len() > max_args {
            return CalcScalar::Error(CalcError::Eval(format!(
                "List aggregate expects between {min_args} and {max_args} arguments"
            )));
        }

        let mut evaluated_args = Vec::with_capacity(args.len());
        for arg in args {
            let v = self.eval_expr(arg, target_coord, visit, recorded_deps);
            if v.is_error() {
                return v;
            }
            let s = match v {
                CalcScalar::Text(s) => s,
                CalcScalar::Number(n) => CalcScalar::Number(n).format_display(None, None),
                CalcScalar::Bool(b) => if b { "TRUE" } else { "FALSE" }.to_string(),
                CalcScalar::Empty => String::new(),
                CalcScalar::Error(e) => return CalcScalar::Error(e),
            };
            evaluated_args.push(s);
        }

        let list_id = &evaluated_args[0];
        let Some(list) = self.lists.get(list_id).cloned() else {
            return CalcScalar::Error(CalcError::UnknownReference(format!("List '{list_id}'")));
        };

        let (col_name, filter_idx) = if op == ListAggregateOp::Count {
            (None, 1)
        } else {
            (Some(evaluated_args[1].as_str()), 2)
        };

        let mut filters = Vec::new();
        if evaluated_args.len() > filter_idx {
            let filter_col = &evaluated_args[filter_idx];
            let filter_val = if evaluated_args.len() > filter_idx + 1 {
                evaluated_args[filter_idx + 1].clone()
            } else if let Some(item) = target_coord.get(filter_col) {
                item.to_string()
            } else {
                return CalcScalar::Error(CalcError::DimensionMismatch(format!(
                    "Missing filter value or dimension '{filter_col}'"
                )));
            };
            filters.push(ListFilter {
                column: filter_col.clone(),
                op: FilterOp::Equals,
                value: TypedValue::Text(filter_val),
            });
        }

        list.aggregate(op, col_name, &filters)
    }

    pub fn value(&self, metric: &str, coord: &Coord) -> CalcScalar {
        let key = CellKey {
            metric: metric.to_string(),
            coord: coord.clone(),
        };
        self.values.get(&key).cloned().unwrap_or(CalcScalar::Empty)
    }

    pub fn total(&self, metric: &str) -> CalcScalar {
        let Some(dims) = self.effective_dims.get(metric) else {
            return CalcScalar::Error(CalcError::UnknownReference(metric.to_string()));
        };
        let Ok(coords) = enumerate_coords_for_dims(&self.model, dims) else {
            return CalcScalar::Error(CalcError::UnknownReference(metric.to_string()));
        };
        let mut sum = 0.0_f64;
        for coord in coords {
            let val = self.value(metric, &coord);
            match val {
                CalcScalar::Empty => {}
                CalcScalar::Number(n) => sum += n.as_f64(),
                CalcScalar::Error(e) => return CalcScalar::Error(e),
                _ => {}
            }
        }
        CalcScalar::number(sum)
    }
}

fn coerce_number(val: &CalcScalar) -> Result<f64, CalcError> {
    match val {
        CalcScalar::Empty => Ok(0.0),
        CalcScalar::Number(n) => Ok(n.as_f64()),
        CalcScalar::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        CalcScalar::Text(t) => t
            .trim()
            .parse::<f64>()
            .map_err(|_| CalcError::Eval(format!("Cannot coerce '{t}' to number"))),
        CalcScalar::Error(e) => Err(e.clone()),
    }
}

fn eval_binary(op: BinaryOp, left: &CalcScalar, right: &CalcScalar) -> CalcScalar {
    match op {
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Pow => {
            let l = match coerce_number(left) {
                Ok(n) => n,
                Err(e) => return CalcScalar::Error(e),
            };
            let r = match coerce_number(right) {
                Ok(n) => n,
                Err(e) => return CalcScalar::Error(e),
            };
            match op {
                BinaryOp::Add => CalcScalar::number(l + r),
                BinaryOp::Sub => CalcScalar::number(l - r),
                BinaryOp::Mul => CalcScalar::number(l * r),
                BinaryOp::Div => {
                    if r == 0.0 {
                        CalcScalar::Error(CalcError::DivZero)
                    } else {
                        CalcScalar::number(l / r)
                    }
                }
                BinaryOp::Pow => CalcScalar::number(l.powf(r)),
                _ => CalcScalar::Empty,
            }
        }
        BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
            let cmp = match (left, right) {
                (CalcScalar::Number(a), CalcScalar::Number(b)) => {
                    a.as_f64().partial_cmp(&b.as_f64())
                }
                (CalcScalar::Text(a), CalcScalar::Text(b)) => Some(a.cmp(b)),
                (CalcScalar::Bool(a), CalcScalar::Bool(b)) => Some(a.cmp(b)),
                _ => match (coerce_number(left), coerce_number(right)) {
                    (Ok(a), Ok(b)) => a.partial_cmp(&b),
                    _ => Some(Ordering::Equal),
                },
            };
            let Some(ord) = cmp else {
                return CalcScalar::Bool(false);
            };
            let res = match op {
                BinaryOp::Eq => ord == Ordering::Equal,
                BinaryOp::Ne => ord != Ordering::Equal,
                BinaryOp::Lt => ord == Ordering::Less,
                BinaryOp::Le => ord != Ordering::Greater,
                BinaryOp::Gt => ord == Ordering::Greater,
                BinaryOp::Ge => ord != Ordering::Less,
                _ => false,
            };
            CalcScalar::Bool(res)
        }
    }
}

// ---------------------------------------------------------------------------
// Inline document resolution ({Marge.Total}, {Marge.Q1}, {Model.Marge.Total})
// ---------------------------------------------------------------------------

struct EvaluatedModel {
    model: CalcModel,
    engine: CalcEngine,
}

/// Read-only document-wide cache of evaluated `CalcModel` blocks and `StructuredList` blocks for inline resolution.
#[derive(Default)]
pub struct CalcDocumentContext {
    models: Vec<EvaluatedModel>,
    lists: Vec<StructuredList>,
}

impl CalcDocumentContext {
    pub fn from_doc(doc: &DocumentAst) -> Self {
        let mut lists = Vec::new();
        for block in &doc.blocks {
            if let BlockNode::StructuredList { list, .. } = block {
                lists.push(list.clone());
            }
        }
        let list_refs: Vec<&StructuredList> = lists.iter().collect();
        let mut models = Vec::new();
        for block in &doc.blocks {
            if let BlockNode::Calc { model, .. } = block {
                let engine = CalcEngine::from_model_with_lists(model, &list_refs);
                models.push(EvaluatedModel {
                    model: model.clone(),
                    engine,
                });
            }
        }
        Self { models, lists }
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty() && self.lists.is_empty()
    }

    pub fn resolve_inline_expr(&self, expr: &str) -> Result<String, CalcError> {
        let parts: Vec<&str> = expr
            .split('.')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            return Err(CalcError::UnknownReference(expr.to_string()));
        }

        // 1) Optional ModelId prefix
        if let Some(m) = self.models.iter().find(|em| em.model.id == parts[0])
            && parts.len() >= 2
        {
            return self.resolve_in_model(m, parts[1], &parts[2..]);
        }

        // 2) Direct Metric name across models
        for em in &self.models {
            if em.model.metric(parts[0]).is_some() {
                return self.resolve_in_model(em, parts[0], &parts[1..]);
            }
        }

        // 3) StructuredList inline aggregate: {ListId.Count} or {ListId.Col.Sum|Avg|Min|Max|Count}
        if let Some(list) = self.lists.iter().find(|l| l.id == parts[0]) {
            if parts.len() == 2 && parts[1].eq_ignore_ascii_case("Count") {
                return Ok(list
                    .aggregate(ListAggregateOp::Count, None, &[])
                    .format_display(None, None));
            }
            if parts.len() == 3 {
                let op = match parts[2].to_ascii_lowercase().as_str() {
                    "sum" => Some(ListAggregateOp::Sum),
                    "avg" => Some(ListAggregateOp::Avg),
                    "min" => Some(ListAggregateOp::Min),
                    "max" => Some(ListAggregateOp::Max),
                    "count" => Some(ListAggregateOp::Count),
                    _ => None,
                };
                if let Some(op) = op {
                    let scalar = list.aggregate(op, Some(parts[1]), &[]);
                    let col = list.column(parts[1]);
                    return Ok(scalar.format_display(
                        col.and_then(|c| c.number_format.as_deref()),
                        col.and_then(|c| c.unit.as_deref()),
                    ));
                }
            }
        }

        Err(CalcError::UnknownReference(expr.to_string()))
    }

    fn resolve_in_model(
        &self,
        em: &EvaluatedModel,
        metric_name: &str,
        items: &[&str],
    ) -> Result<String, CalcError> {
        let Some(spec) = em.model.metric(metric_name) else {
            return Err(CalcError::UnknownReference(metric_name.to_string()));
        };
        let fmt = spec.number_format.as_deref();
        let unit = spec.unit.as_deref();

        if items.is_empty() {
            let dims = em
                .engine
                .effective_dims
                .get(metric_name)
                .cloned()
                .unwrap_or_default();
            if dims.is_empty() {
                let v = em.engine.value(metric_name, &Coord::scalar());
                return Ok(v.format_display(fmt, unit));
            }
            let total = em.engine.total(metric_name);
            return Ok(total.format_display(fmt, unit));
        }

        if items.len() == 1 && items[0].eq_ignore_ascii_case("Total") {
            let total = em.engine.total(metric_name);
            return Ok(total.format_display(fmt, unit));
        }

        let dims = em
            .engine
            .effective_dims
            .get(metric_name)
            .cloned()
            .unwrap_or_default();
        let mut fixed = BTreeMap::new();
        for item in items {
            let matching_dims: Vec<&String> = dims
                .iter()
                .filter(|d| {
                    em.model
                        .dimension(d)
                        .is_some_and(|def| def.items.iter().any(|x| x == item))
                })
                .collect();
            if matching_dims.len() != 1 {
                return Err(CalcError::UnknownReference(format!("{metric_name}.{item}")));
            }
            fixed.insert(matching_dims[0].clone(), (*item).to_string());
        }

        let remaining: Vec<String> = dims
            .iter()
            .filter(|d| !fixed.contains_key(*d))
            .cloned()
            .collect();
        let tail_coords = enumerate_coords_for_dims(&em.model, &remaining)?;
        if tail_coords.len() == 1 {
            let mut full = fixed;
            for (k, v) in &tail_coords[0].0 {
                full.insert(k.clone(), v.clone());
            }
            let val = em.engine.value(metric_name, &Coord(full));
            return Ok(val.format_display(fmt, unit));
        }

        let mut sum = 0.0_f64;
        for tail in tail_coords {
            let mut full = fixed.clone();
            for (k, v) in tail.0 {
                full.insert(k, v);
            }
            match em.engine.value(metric_name, &Coord(full)) {
                CalcScalar::Empty => {}
                CalcScalar::Number(n) => sum += n.as_f64(),
                CalcScalar::Error(e) => return Ok(e.as_display_code().to_string()),
                _ => {}
            }
        }
        Ok(CalcScalar::number(sum).format_display(fmt, unit))
    }

    pub fn resolve_inline_text(&self, text: &str) -> String {
        if self.is_empty() || !text.contains('{') {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            let after_open = &rest[start + 1..];
            let Some(end) = after_open.find('}') else {
                out.push_str(&rest[start..]);
                return out;
            };
            let expr = after_open[..end].trim();
            let first_ident = expr.split('.').next().unwrap_or("").trim();
            let looks_like_calc_ref = !first_ident.is_empty()
                && (self.models.iter().any(|em| {
                    em.model.id == first_ident || em.model.metric(first_ident).is_some()
                }) || self.lists.iter().any(|l| l.id == first_ident));

            if looks_like_calc_ref {
                match self.resolve_inline_expr(expr) {
                    Ok(rendered) => out.push_str(&rendered),
                    Err(err) => out.push_str(err.as_display_code()),
                }
            } else {
                out.push('{');
                out.push_str(&after_open[..end]);
                out.push('}');
            }
            rest = &after_open[end + 1..];
        }
        out.push_str(rest);
        out
    }
}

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
