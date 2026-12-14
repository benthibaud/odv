use std::collections::{BTreeMap, BTreeSet};

use super::types::*;

// ---------------------------------------------------------------------------
// Formula parser & AST
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Expr {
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
pub(super) enum UnaryOp {
    Plus,
    Minus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BinaryOp {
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

pub(super) fn parse_formula(input: &str) -> Result<Expr, CalcError> {
    let trimmed = input.trim().strip_prefix('=').unwrap_or(input).trim();
    if trimmed.is_empty() {
        return Err(CalcError::Parse("Empty formula".into()));
    }
    let tokens = tokenize(trimmed)?;
    let mut parser = Parser { tokens, pos: 0 };
    parser.parse_formula()
}

pub(super) fn is_dimensional_aggregate(name: &str) -> bool {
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

pub(super) fn canonical_fn_name(name: &str) -> &str {
    if name.eq_ignore_ascii_case("AVG") {
        "AVERAGE"
    } else {
        name
    }
}

pub(super) fn collect_direct_metric_refs(
    expr: &Expr,
    under_aggregate: bool,
    out: &mut Vec<String>,
) {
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

pub(super) fn enumerate_coords_for_dims(
    model: &CalcModel,
    dims: &[String],
) -> Result<Vec<Coord>, CalcError> {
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
