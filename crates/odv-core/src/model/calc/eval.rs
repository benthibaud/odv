use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;

use gridcraft_core::{Array, DateSystem, Value};
use gridcraft_functions::{Arg, Ctx as FnCtx};
use gridcraft_numfmt::text_function;

use crate::ast::{BlockNode, DocumentAst};
use crate::model::lists::{FilterOp, ListAggregateOp, ListFilter, StructuredList, TypedValue};

use super::formula::*;
use super::types::*;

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
    pub(super) effective_dims: BTreeMap<String, Vec<String>>,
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

pub(super) fn coerce_number(val: &CalcScalar) -> Result<f64, CalcError> {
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

pub(super) fn eval_binary(op: BinaryOp, left: &CalcScalar, right: &CalcScalar) -> CalcScalar {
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
