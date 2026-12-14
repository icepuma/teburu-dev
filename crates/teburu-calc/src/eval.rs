//! Bound-IR and formula evaluator.
//!
//! [`Evaluator`] evaluates [`BoundFormula`] IR in a cell context using a
//! metadata-driven [`FunctionRegistry`], injected [`CalcEnvironment`], and
//! shared [`Limits`]. It resolves worksheet references, defined names, tables,
//! and formula cells recursively with memoization and cycle detection.
//!
//! # Behavior summary
//!
//! - Formula cells are evaluated recursively on demand and memoized in
//!   deterministic order. Circular cell/name dependencies return `#REF!` plus a
//!   `TB-CALC-CYCLE` diagnostic (documented best-effort; Excel's non-iterative
//!   display behavior is not used as an oracle).
//! - Unknown functions return `#NAME?` plus `TB-CALC-FUNCTION-UNKNOWN`.
//!   Wrong arity returns `#VALUE!` plus `TB-CALC-FUNCTION-ARITY`.
//! - Opaque bound formulas (parse error, data table, untranslatable shared
//!   formula) return `#VALUE!` with the binder diagnostics preserved.
//! - Fuel exhaustion, array-size overruns, and recursion limits return typed
//!   [`EvalError`] values rather than Excel errors.
//! - External references are never followed and evaluate to `#REF!` with an
//!   unsupported diagnostic. Links to a missing/unresolved sheet, range, table,
//!   or name evaluate to `#REF!` / `#NAME?` as appropriate.
//! - `LET`/`LAMBDA` are evaluated as lexical closures over the binder's
//!   numeric [`LocalId`]s. `MAP`/`REDUCE`/`SCAN`/`BYROW`/`BYCOL`/`MAKEARRAY`
//!   invoke closures through the shared function context.
//! - Array results are produced as bounded [`crate::value::Array`] values but
//!   are **not** spilled into neighbouring cells in this slice; `A1#` spill
//!   references evaluate the anchor cell value (spill range materialization is
//!   a documented follow-up).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use teburu_core::address::{CellAddr, CellRef, RangeRef};
use teburu_core::date::DateSystem;
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::ids::SheetId;
use teburu_core::limits::Limits;
use teburu_core::sheet::CellContent;
use teburu_core::value::ExcelError;
use teburu_core::workbook::{DefinedNameScope, Workbook};
use teburu_formula::{BinaryOp, Expr};

use crate::binder::{
    BindOptions, BindResult, DIAG_FUNCTION_UNKNOWN, DIAG_NAME_OPAQUE, DIAG_SPILL_INVALID,
    bind_formula, bind_formula_ast,
};
use crate::coerce::Locale;
use crate::env::{CalcEnvironment, Fuel};
use crate::error::{DIAG_CYCLE, DIAG_FUNCTION_ARITY, DIAG_UNSUPPORTED, EvalError, FunctionError};
use crate::ir::{
    BoundExpr, BoundExprKind, BoundFormula, BoundName, BoundReference, BoundStructuredReference,
    CallTarget, DefinedNameDefinition, DefinedNameTarget, FormulaContext, FunctionSymbol, LocalId,
    LocalRef, NameResolution, ReferenceResolution, SheetTarget, StructuredStatus,
};
use crate::operators::{apply_binary, apply_percent, apply_unary};
use crate::registry::{CallArg, FunctionContext, FunctionMetadata, FunctionRegistry};
use crate::value::{
    Array, ArrayError, LambdaClosure, Reference, Value, excel_error_from_literal, normalize_range,
};

/// Key identifying one cell in a workbook.
pub type CellKey = (SheetId, CellAddr);

/// Pre-bound formula cached by a workbook evaluation pass.
#[derive(Debug, Clone)]
pub(crate) enum PreboundCell {
    /// Successfully bound formula IR.
    Bound(Box<BoundFormula>),
    /// Binder classified the formula as opaque.
    Opaque,
}

/// Result of evaluating one formula or cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    /// Evaluated value (references dereferenced to scalars/arrays).
    pub value: Value,
    /// Deterministically sorted, deduplicated runtime/binding diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

impl Evaluation {
    /// Consumes the evaluation and returns its value.
    #[must_use]
    pub fn into_value(self) -> Value {
        self.value
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct NameKey {
    scope: DefinedNameScope,
    name: String,
}

struct SavedContext {
    sheet_id: SheetId,
    sheet_name: String,
    anchor: Option<CellAddr>,
    context: FormulaContext,
    frames: Vec<BTreeMap<LocalId, Value>>,
    expr_depth: u32,
}

/// Stateful bound-IR evaluator with memoization, cycle detection, fuel, and
/// injected environment.
pub struct Evaluator<'a> {
    workbook: &'a Workbook,
    registry: &'a FunctionRegistry,
    environment: &'a mut dyn CalcEnvironment,
    limits: &'a Limits,
    fuel: Fuel,
    frames: Vec<BTreeMap<LocalId, Value>>,
    current_sheet_id: SheetId,
    current_sheet_name: String,
    current_anchor: Option<CellAddr>,
    current_context: FormulaContext,
    expr_depth: u32,
    lambda_depth: u32,
    cell_stack: Vec<CellKey>,
    cell_stack_set: BTreeSet<CellKey>,
    name_stack: Vec<NameKey>,
    cell_cache: BTreeMap<CellKey, Value>,
    overlays: BTreeMap<CellKey, Value>,
    prebound: Option<&'a BTreeMap<CellKey, PreboundCell>>,
    diagnostics: Vec<Diagnostic>,
}

impl std::fmt::Debug for Evaluator<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Evaluator")
            .field("fuel", &self.fuel)
            .field("current_sheet_name", &self.current_sheet_name)
            .field("current_anchor", &self.current_anchor)
            .field("cell_cache_len", &self.cell_cache.len())
            .finish()
    }
}

impl<'a> Evaluator<'a> {
    /// Creates an evaluator with fresh caches and fuel from
    /// `limits.max_eval_steps`.
    #[must_use]
    pub fn new(
        workbook: &'a Workbook,
        registry: &'a FunctionRegistry,
        environment: &'a mut dyn CalcEnvironment,
        limits: &'a Limits,
    ) -> Self {
        let (sheet_id, sheet_name) = workbook
            .sheets()
            .first()
            .map(|sheet| (sheet.id().clone(), sheet.name().as_str().to_owned()))
            .unwrap_or_else(|| {
                (
                    SheetId::derive(&[b"teburu-calc-empty-workbook"]),
                    String::new(),
                )
            });
        Self {
            workbook,
            registry,
            environment,
            limits,
            fuel: Fuel::new(limits.max_eval_steps),
            frames: Vec::new(),
            current_sheet_id: sheet_id,
            current_sheet_name: sheet_name,
            current_anchor: None,
            current_context: FormulaContext::DynamicArray,
            expr_depth: 0,
            lambda_depth: 0,
            cell_stack: Vec::new(),
            cell_stack_set: BTreeSet::new(),
            name_stack: Vec::new(),
            cell_cache: BTreeMap::new(),
            overlays: BTreeMap::new(),
            prebound: None,
            diagnostics: Vec::new(),
        }
    }

    /// Installs pre-bound formulas for cell evaluation (used by workbook
    /// evaluation to avoid rebinding on demand).
    #[must_use]
    pub(crate) fn with_prebound(mut self, prebound: &'a BTreeMap<CellKey, PreboundCell>) -> Self {
        self.prebound = Some(prebound);
        self
    }

    /// Replaces the runtime cell overlay map (inputs/what-if values).
    pub fn set_overlays(&mut self, overlays: BTreeMap<CellKey, Value>) {
        self.overlays = overlays;
    }

    /// Sets one runtime overlay value.
    pub fn set_overlay(&mut self, sheet_id: SheetId, addr: CellAddr, value: Value) {
        self.overlays.insert((sheet_id, addr), value);
    }

    /// Removes all runtime overlays.
    pub fn clear_overlays(&mut self) {
        self.overlays.clear();
    }

    /// Returns the remaining evaluation fuel.
    #[must_use]
    pub const fn remaining_fuel(&self) -> u64 {
        self.fuel.remaining()
    }

    /// Evaluates one bound formula in its recorded cell context.
    ///
    /// Diagnostics are returned for this evaluation and cleared for subsequent
    /// top-level calls; the cell cache and fuel counter persist for the
    /// evaluator lifetime.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_bound(&mut self, bound: &BoundFormula) -> Result<Evaluation, EvalError> {
        self.diagnostics.clear();
        self.frames.clear();
        self.expr_depth = 0;
        self.current_sheet_id = bound.sheet_id.clone();
        self.current_sheet_name = bound.sheet_name.clone();
        self.current_anchor = bound.anchor;
        self.current_context = bound.context;
        let value = self.eval_bound_root(bound)?;
        let value = self.deref_final(value)?;
        Ok(Evaluation {
            value,
            diagnostics: self.take_diagnostics(),
        })
    }

    /// Evaluates a cell (value, overlay, or formula with recursive dependency
    /// resolution).
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_cell(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Evaluation, EvalError> {
        self.diagnostics.clear();
        let value = self.eval_cell_inner(sheet_id, addr)?;
        let value = self.deref_final(value)?;
        Ok(Evaluation {
            value,
            diagnostics: self.take_diagnostics(),
        })
    }

    /// Binds and evaluates raw formula text in a sheet context (no cell
    /// anchor).
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_formula(
        &mut self,
        sheet_id: &SheetId,
        raw_formula: &str,
    ) -> Result<Evaluation, EvalError> {
        self.evaluate_formula_at(sheet_id, None, raw_formula)
    }

    /// Binds and evaluates raw formula text with an explicit cell anchor.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_formula_at(
        &mut self,
        sheet_id: &SheetId,
        anchor: Option<CellAddr>,
        raw_formula: &str,
    ) -> Result<Evaluation, EvalError> {
        let options = self.bind_options(anchor);
        let result = bind_formula(self.workbook, sheet_id, raw_formula, &options);
        self.evaluate_bind_result(result, sheet_id, anchor)
    }

    /// Binds a pre-parsed AST and evaluates it in a sheet/cell context.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_ast(
        &mut self,
        sheet_id: &SheetId,
        anchor: Option<CellAddr>,
        raw_formula: &str,
        root: &Expr,
    ) -> Result<Evaluation, EvalError> {
        let options = self.bind_options(anchor);
        let result = bind_formula_ast(self.workbook, sheet_id, raw_formula, root, &options);
        self.evaluate_bind_result(result, sheet_id, anchor)
    }

    fn evaluate_bind_result(
        &mut self,
        result: BindResult,
        sheet_id: &SheetId,
        anchor: Option<CellAddr>,
    ) -> Result<Evaluation, EvalError> {
        self.diagnostics.clear();
        self.frames.clear();
        self.expr_depth = 0;
        let BindResult {
            bound, diagnostics, ..
        } = result;
        self.diagnostics.extend(diagnostics);
        let Some(bound) = bound else {
            return Ok(Evaluation {
                value: Value::Error(ExcelError::Value),
                diagnostics: self.take_diagnostics(),
            });
        };
        if bound.sheet_name.is_empty() {
            if let Some(sheet) = self.workbook.sheet(sheet_id) {
                self.current_sheet_name = sheet.name().as_str().to_owned();
            }
        } else {
            self.current_sheet_name = bound.sheet_name.clone();
        }
        self.current_sheet_id = sheet_id.clone();
        self.current_anchor = bound.anchor.or(anchor);
        self.current_context = bound.context;
        let raw = self.eval_bound_root(&bound)?;
        let value = self.deref_final(raw)?;
        Ok(Evaluation {
            value,
            diagnostics: self.take_diagnostics(),
        })
    }

    fn bind_options(&self, anchor: Option<CellAddr>) -> BindOptions {
        bind_options_for(self.registry, self.limits, anchor)
    }

    pub(crate) fn take_diagnostics(&mut self) -> Vec<Diagnostic> {
        let mut diagnostics = std::mem::take(&mut self.diagnostics);
        diagnostics.sort();
        diagnostics.dedup();
        diagnostics
    }

    pub(crate) fn take_all_diagnostics(&mut self) -> Vec<Diagnostic> {
        self.take_diagnostics()
    }

    pub(crate) fn evaluate_cell_value(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        let value = self.eval_cell_inner(sheet_id, addr)?;
        self.deref_final(value)
    }

    fn push_diag(&mut self, code: &str, severity: Severity, message: impl Into<String>) {
        let location = match self.current_anchor {
            Some(addr) => DiagnosticLocation::sheet_cell(self.current_sheet_name.clone(), addr),
            None => DiagnosticLocation::sheet(self.current_sheet_name.clone()),
        };
        self.diagnostics.push(Diagnostic::new(
            code,
            severity,
            DiagnosticCategory::Calculation,
            message,
            location,
        ));
    }

    fn replace_context(
        &mut self,
        sheet_id: SheetId,
        sheet_name: String,
        anchor: Option<CellAddr>,
        context: FormulaContext,
        frames: Vec<BTreeMap<LocalId, Value>>,
    ) -> SavedContext {
        SavedContext {
            sheet_id: std::mem::replace(&mut self.current_sheet_id, sheet_id),
            sheet_name: std::mem::replace(&mut self.current_sheet_name, sheet_name),
            anchor: std::mem::replace(&mut self.current_anchor, anchor),
            context: std::mem::replace(&mut self.current_context, context),
            frames: std::mem::replace(&mut self.frames, frames),
            expr_depth: std::mem::replace(&mut self.expr_depth, 0),
        }
    }

    fn restore_context(&mut self, saved: SavedContext) {
        self.current_sheet_id = saved.sheet_id;
        self.current_sheet_name = saved.sheet_name;
        self.current_anchor = saved.anchor;
        self.current_context = saved.context;
        self.frames = saved.frames;
        self.expr_depth = saved.expr_depth;
    }

    fn eval_bound_root(&mut self, bound: &BoundFormula) -> Result<Value, EvalError> {
        self.eval_expr(&bound.root)
    }

    fn eval_formula_cell(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
        raw: &str,
    ) -> Result<Value, EvalError> {
        let key = (sheet_id.clone(), addr);
        let prebound_entry: Option<&'a PreboundCell> =
            self.prebound.and_then(|prebound| prebound.get(&key));
        if let Some(entry) = prebound_entry {
            return match entry {
                PreboundCell::Bound(bound) => {
                    let saved = self.replace_context(
                        bound.sheet_id.clone(),
                        bound.sheet_name.clone(),
                        bound.anchor.or(Some(addr)),
                        bound.context,
                        Vec::new(),
                    );
                    let result = self.eval_bound_root(bound);
                    let result = match result {
                        Ok(value) => self.deref_final(value),
                        Err(error) => Err(error),
                    };
                    self.restore_context(saved);
                    result
                }
                PreboundCell::Opaque => Ok(Value::Error(ExcelError::Value)),
            };
        }
        let options = self.bind_options(Some(addr));
        let result = bind_formula(self.workbook, sheet_id, raw, &options);
        let BindResult {
            bound, diagnostics, ..
        } = result;
        self.diagnostics.extend(diagnostics);
        let Some(bound) = bound else {
            return Ok(Value::Error(ExcelError::Value));
        };
        let saved = self.replace_context(
            bound.sheet_id.clone(),
            bound.sheet_name.clone(),
            bound.anchor.or(Some(addr)),
            bound.context,
            Vec::new(),
        );
        let raw_result = self.eval_bound_root(&bound);
        let result = match raw_result {
            Ok(value) => self.deref_final(value),
            Err(error) => Err(error),
        };
        self.restore_context(saved);
        result
    }

    fn eval_cell_inner(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Result<Value, EvalError> {
        let key = (sheet_id.clone(), addr);
        if let Some(value) = self.overlays.get(&key) {
            return Ok(value.clone());
        }
        if let Some(value) = self.cell_cache.get(&key) {
            self.fuel.consume(1)?;
            return Ok(value.clone());
        }
        if self.cell_stack_set.contains(&key) {
            let message = format!(
                "circular reference detected at {} on sheet {}",
                addr,
                self.workbook
                    .sheet(sheet_id)
                    .map(|sheet| sheet.name().as_str())
                    .unwrap_or("<unknown>")
            );
            self.push_diag(DIAG_CYCLE, Severity::Error, message);
            return Ok(Value::Error(ExcelError::Ref));
        }
        if self.cell_stack.len() >= self.limits.max_formula_depth as usize {
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        self.fuel.consume(1)?;
        let cell = self
            .workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.cell(addr));
        let value = match cell.map(|cell| cell.content()) {
            None => Value::Empty,
            Some(CellContent::Value(value)) => Value::from(value.clone()),
            Some(CellContent::Formula(formula)) => {
                self.cell_stack.push(key.clone());
                self.cell_stack_set.insert(key.clone());
                let result = self.eval_formula_cell(sheet_id, addr, formula.raw_text());
                self.cell_stack.pop();
                self.cell_stack_set.remove(&key);
                result?
            }
        };
        self.cell_cache.insert(key, value.clone());
        Ok(value)
    }

    fn deref_final(&mut self, value: Value) -> Result<Value, EvalError> {
        match value {
            Value::Reference(reference) => self.deref_reference(&reference),
            other => Ok(other),
        }
    }

    fn deref_reference(&mut self, reference: &Reference) -> Result<Value, EvalError> {
        let Some(area) = reference.single_area() else {
            return Ok(Value::Error(ExcelError::Value));
        };
        if area.is_single_cell() {
            let addr = area.top_left();
            return self.eval_cell_inner(&area.sheet_id, addr);
        }
        let array = self.reference_to_array_inner(reference)?;
        Ok(Value::Array(array))
    }

    fn reference_to_array_inner(&mut self, reference: &Reference) -> Result<Array, EvalError> {
        let Some(area) = reference.single_area() else {
            return Ok(Array::single(Value::Error(ExcelError::Value)));
        };
        let cell_count = area.bounds.cell_count();
        if cell_count > self.limits.max_array_cells {
            return Err(EvalError::ArrayLimitExceeded {
                cells: cell_count,
                limit: self.limits.max_array_cells,
            });
        }
        let rows = area.bounds.row_count() as usize;
        let cols = area.bounds.col_count() as usize;
        let capacity = usize::try_from(cell_count).map_err(|_| EvalError::ArrayLimitExceeded {
            cells: cell_count,
            limit: self.limits.max_array_cells,
        })?;
        let top = area.bounds.top_left();
        let bottom = area.bounds.bottom_right();
        let mut values = Vec::with_capacity(capacity);
        for row in top.row()..=bottom.row() {
            for col in top.col()..=bottom.col() {
                let Some(addr) = CellAddr::new(row, col).ok() else {
                    return Ok(Array::single(Value::Error(ExcelError::Ref)));
                };
                self.fuel.consume(1)?;
                let value = self.eval_cell_inner(&area.sheet_id, addr)?;
                values.push(value);
            }
        }
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(array),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
        }
    }

    fn eval_expr(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        self.fuel.consume(1)?;
        self.expr_depth = self.expr_depth.saturating_add(1);
        if self.expr_depth > self.limits.max_formula_depth {
            self.expr_depth -= 1;
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let result = self.eval_expr_inner(expr);
        self.expr_depth -= 1;
        result
    }

    fn eval_expr_inner(&mut self, expr: &BoundExpr) -> Result<Value, EvalError> {
        match &expr.kind {
            BoundExprKind::Number(value) => {
                if value.is_finite() {
                    Ok(Value::Number(*value))
                } else {
                    Ok(Value::Error(ExcelError::Num))
                }
            }
            BoundExprKind::Text(text) => Ok(Value::Text(text.clone())),
            BoundExprKind::Boolean(boolean) => Ok(Value::Bool(*boolean)),
            BoundExprKind::Error(literal) => Ok(Value::Error(excel_error_from_literal(*literal))),
            BoundExprKind::Missing => Ok(Value::Missing),
            BoundExprKind::Reference(reference) => Ok(self.resolve_reference(reference)),
            BoundExprKind::StructuredReference(structured) => {
                Ok(self.resolve_structured_reference(structured))
            }
            BoundExprKind::Name(name) => self.eval_name(name),
            BoundExprKind::LocalRef(local) => Ok(self.eval_local_ref(local)),
            BoundExprKind::Unary { op, operand } => {
                let value = self.eval_expr(operand)?;
                let value = self.deref_final(value)?;
                let locale = self.environment.locale().clone();
                apply_unary(*op, &value, &locale, self.limits.max_array_cells)
            }
            BoundExprKind::Percent(operand) => {
                let value = self.eval_expr(operand)?;
                let value = self.deref_final(value)?;
                let locale = self.environment.locale().clone();
                apply_percent(&value, &locale, self.limits.max_array_cells)
            }
            BoundExprKind::Binary { op, left, right } => {
                if matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union) {
                    let left_value = self.eval_expr(left)?;
                    let right_value = self.eval_expr(right)?;
                    return Ok(apply_reference_operator(*op, left_value, right_value));
                }
                let left_value = self.eval_expr(left)?;
                let left_value = self.deref_final(left_value)?;
                let right_value = self.eval_expr(right)?;
                let right_value = self.deref_final(right_value)?;
                let locale = self.environment.locale().clone();
                apply_binary(
                    *op,
                    &left_value,
                    &right_value,
                    &locale,
                    self.limits.max_array_cells,
                )
            }
            BoundExprKind::Call {
                callee,
                target,
                args,
            } => self.eval_call(callee.as_deref(), target, args),
            BoundExprKind::Array(array) => self.eval_array_constant(array),
            BoundExprKind::Let { bindings, body } => self.eval_let(bindings, body),
            BoundExprKind::Lambda { params, body } => Ok(self.eval_lambda(params, body)),
            BoundExprKind::Spill {
                operand,
                valid,
                reason,
                ..
            } => {
                if !*valid {
                    let message = reason
                        .clone()
                        .unwrap_or_else(|| "invalid spill reference".to_owned());
                    self.push_diag(DIAG_SPILL_INVALID, Severity::Error, message);
                    return Ok(Value::Error(ExcelError::Ref));
                }
                let value = self.eval_expr(operand)?;
                self.deref_final(value)
            }
            BoundExprKind::ImplicitIntersection(operand) => {
                self.eval_implicit_intersection(operand)
            }
        }
    }

    fn resolve_reference(&mut self, reference: &BoundReference) -> Value {
        match &reference.resolution {
            ReferenceResolution::Local(SheetTarget::Single {
                sheet_id,
                sheet_name,
            }) => Value::Reference(Reference::single(
                sheet_id.clone(),
                sheet_name.clone(),
                normalize_range(reference.bounds),
            )),
            ReferenceResolution::Local(SheetTarget::ThreeD {
                sheet_ids,
                sheet_names,
                ..
            }) => {
                let mut areas = Vec::with_capacity(sheet_ids.len());
                for (sheet_id, sheet_name) in sheet_ids.iter().zip(sheet_names.iter()) {
                    areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(reference.bounds),
                    ));
                }
                if areas.is_empty() {
                    Value::Error(ExcelError::Ref)
                } else {
                    Value::Reference(Reference::from_areas(areas))
                }
            }
            ReferenceResolution::External { target, .. } => {
                self.push_diag(
                    DIAG_UNSUPPORTED,
                    Severity::Error,
                    format!(
                        "external workbook reference {} is not evaluated",
                        target.display_label()
                    ),
                );
                Value::Error(ExcelError::Ref)
            }
            ReferenceResolution::Unresolved(_) => Value::Error(ExcelError::Ref),
        }
    }

    fn resolve_structured_reference(&self, structured: &BoundStructuredReference) -> Value {
        if !matches!(structured.status, StructuredStatus::Resolved) {
            return Value::Error(ExcelError::Ref);
        }
        let (Some(sheet_id), Some(sheet_name), Some(bounds)) = (
            structured.sheet_id.as_ref(),
            structured.sheet_name.as_ref(),
            structured.bounds,
        ) else {
            return Value::Error(ExcelError::Ref);
        };
        Value::Reference(Reference::single(
            sheet_id.clone(),
            sheet_name.clone(),
            normalize_range(bounds),
        ))
    }

    fn eval_name(&mut self, name: &BoundName) -> Result<Value, EvalError> {
        match &name.resolution {
            NameResolution::Defined {
                name: canonical,
                scope,
                definition,
                refers_to,
                ..
            } => match definition {
                DefinedNameDefinition::Reference { targets, .. } => {
                    Ok(self.reference_targets_value(targets))
                }
                DefinedNameDefinition::Value { .. } => {
                    self.eval_defined_name_value(canonical, scope, refers_to)
                }
                DefinedNameDefinition::Opaque { code, message } => {
                    self.push_diag(
                        DIAG_NAME_OPAQUE,
                        Severity::Error,
                        format!("defined name '{canonical}' is opaque ({code}: {message})"),
                    );
                    Ok(Value::Error(ExcelError::Name))
                }
            },
            NameResolution::External { target, .. } => {
                self.push_diag(
                    DIAG_UNSUPPORTED,
                    Severity::Error,
                    format!(
                        "external name reference {} is not evaluated",
                        target.display_label()
                    ),
                );
                Ok(Value::Error(ExcelError::Ref))
            }
            NameResolution::Unresolved { .. } => Ok(Value::Error(ExcelError::Name)),
        }
    }

    fn reference_targets_value(&self, targets: &[DefinedNameTarget]) -> Value {
        if targets.is_empty() {
            return Value::Error(ExcelError::Ref);
        }
        let mut areas = Vec::new();
        for target in targets {
            match target {
                DefinedNameTarget::Reference(reference) => match &reference.resolution {
                    ReferenceResolution::Local(SheetTarget::Single {
                        sheet_id,
                        sheet_name,
                    }) => areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(reference.bounds),
                    )),
                    ReferenceResolution::Local(SheetTarget::ThreeD {
                        sheet_ids,
                        sheet_names,
                        ..
                    }) => {
                        for (sheet_id, sheet_name) in sheet_ids.iter().zip(sheet_names.iter()) {
                            areas.push(crate::value::Area::new(
                                sheet_id.clone(),
                                sheet_name.clone(),
                                normalize_range(reference.bounds),
                            ));
                        }
                    }
                    ReferenceResolution::External { .. } | ReferenceResolution::Unresolved(_) => {
                        return Value::Error(ExcelError::Ref);
                    }
                },
                DefinedNameTarget::Structured(structured) => {
                    if !matches!(structured.status, StructuredStatus::Resolved) {
                        return Value::Error(ExcelError::Ref);
                    }
                    let (Some(sheet_id), Some(sheet_name), Some(bounds)) = (
                        structured.sheet_id.as_ref(),
                        structured.sheet_name.as_ref(),
                        structured.bounds,
                    ) else {
                        return Value::Error(ExcelError::Ref);
                    };
                    areas.push(crate::value::Area::new(
                        sheet_id.clone(),
                        sheet_name.clone(),
                        normalize_range(bounds),
                    ));
                }
                DefinedNameTarget::External { .. } => return Value::Error(ExcelError::Ref),
            }
        }
        if areas.is_empty() {
            Value::Error(ExcelError::Ref)
        } else {
            Value::Reference(Reference::from_areas(areas))
        }
    }

    fn eval_defined_name_value(
        &mut self,
        canonical_name: &str,
        scope: &DefinedNameScope,
        refers_to: &str,
    ) -> Result<Value, EvalError> {
        let key = NameKey {
            scope: scope.clone(),
            name: canonical_name.to_lowercase(),
        };
        if self.name_stack.contains(&key) {
            self.push_diag(
                DIAG_CYCLE,
                Severity::Error,
                format!("circular defined-name reference involving '{canonical_name}'"),
            );
            return Ok(Value::Error(ExcelError::Ref));
        }
        if self.name_stack.len() >= self.limits.max_formula_depth as usize {
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let context_sheet = match scope {
            DefinedNameScope::Sheet(sheet_id) => self
                .workbook
                .sheet(sheet_id)
                .map(|sheet| (sheet_id.clone(), sheet.name().as_str().to_owned())),
            DefinedNameScope::Workbook => self
                .workbook
                .sheets()
                .first()
                .map(|sheet| (sheet.id().clone(), sheet.name().as_str().to_owned())),
        };
        let Some((sheet_id, sheet_name)) = context_sheet else {
            return Ok(Value::Error(ExcelError::Ref));
        };
        self.name_stack.push(key);
        let options = self.bind_options(None);
        let bind_result = bind_formula(self.workbook, &sheet_id, refers_to, &options);
        let BindResult {
            bound, diagnostics, ..
        } = bind_result;
        self.diagnostics.extend(diagnostics);
        let result = if let Some(bound) = bound {
            let saved = self.replace_context(
                sheet_id,
                sheet_name,
                None,
                FormulaContext::DynamicArray,
                Vec::new(),
            );
            let eval_result = self.eval_expr(&bound.root);
            self.restore_context(saved);
            eval_result
        } else {
            Ok(Value::Error(ExcelError::Name))
        };
        self.name_stack.pop();
        result
    }

    fn eval_local_ref(&mut self, local: &LocalRef) -> Value {
        for frame in self.frames.iter().rev() {
            if let Some(value) = frame.get(&local.id) {
                return value.clone();
            }
        }
        self.push_diag(
            crate::binder::DIAG_NAME_UNKNOWN,
            Severity::Error,
            format!(
                "local name '{}' is not bound in the runtime scope",
                local.name
            ),
        );
        Value::Error(ExcelError::Name)
    }

    fn eval_let(
        &mut self,
        bindings: &[crate::ir::LocalBinding],
        body: &BoundExpr,
    ) -> Result<Value, EvalError> {
        let frame = BTreeMap::new();
        self.frames.push(frame);
        let mut outcome: Result<Value, EvalError> = Ok(Value::Missing);
        for binding in bindings {
            match self.eval_expr(&binding.value) {
                Ok(value) => {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.insert(binding.id, value);
                    }
                }
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            }
        }
        if outcome.is_ok() {
            outcome = self.eval_expr(body);
        }
        self.frames.pop();
        outcome
    }

    fn eval_lambda(&mut self, params: &[crate::ir::LambdaParam], body: &BoundExpr) -> Value {
        let mut captured = BTreeMap::new();
        for frame in &self.frames {
            for (id, value) in frame {
                captured.insert(*id, value.clone());
            }
        }
        let closure = LambdaClosure::new(
            params.to_vec(),
            body.clone(),
            self.current_sheet_id.clone(),
            self.current_sheet_name.clone(),
            self.current_anchor,
            self.current_context,
            captured,
        );
        Value::lambda(closure)
    }

    fn eval_array_constant(&mut self, array: &crate::ir::BoundArray) -> Result<Value, EvalError> {
        if array.rows.is_empty() {
            return Ok(Value::Error(ExcelError::Calc));
        }
        let Some(first_row) = array.rows.first() else {
            return Ok(Value::Error(ExcelError::Calc));
        };
        let cols = first_row.len();
        if cols == 0 {
            return Ok(Value::Error(ExcelError::Value));
        }
        let rows = array.rows.len();
        let cells = (rows as u64).saturating_mul(cols as u64);
        if cells > self.limits.max_array_cells {
            return Err(EvalError::ArrayLimitExceeded {
                cells,
                limit: self.limits.max_array_cells,
            });
        }
        if array.rows.iter().any(|row| row.len() != cols) {
            return Ok(Value::Error(ExcelError::Value));
        }
        let mut values = Vec::with_capacity(rows.saturating_mul(cols));
        for row in &array.rows {
            for item in row {
                let value = self.eval_expr(item)?;
                let value = self.deref_final(value)?;
                let value = match value {
                    Value::Array(_) | Value::Reference(_) | Value::Lambda(_) => {
                        Value::Error(ExcelError::Value)
                    }
                    other => other,
                };
                values.push(value);
            }
        }
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(Value::Array(array)),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Value::Error(ExcelError::Value)),
        }
    }

    fn eval_implicit_intersection(&mut self, operand: &BoundExpr) -> Result<Value, EvalError> {
        let raw = self.eval_expr(operand)?;
        match raw {
            Value::Error(error) => Ok(Value::Error(error)),
            Value::Reference(reference) => {
                let anchor = self.current_anchor;
                for area in reference.areas() {
                    let top = area.top_left();
                    let bottom = area.bottom_right();
                    let single_col = top.col() == bottom.col();
                    let single_row = top.row() == bottom.row();
                    if let Some(anchor) = anchor {
                        if single_col
                            && area.sheet_id == self.current_sheet_id
                            && area.bounds.contains(anchor)
                        {
                            return self.eval_cell_inner(&area.sheet_id, anchor);
                        }
                        if single_col
                            && anchor.row() >= top.row()
                            && anchor.row() <= bottom.row()
                            && let Ok(addr) = CellAddr::new(anchor.row(), top.col())
                        {
                            return self.eval_cell_inner(&area.sheet_id, addr);
                        }
                        if single_row
                            && anchor.col() >= top.col()
                            && anchor.col() <= bottom.col()
                            && let Ok(addr) = CellAddr::new(top.row(), anchor.col())
                        {
                            return self.eval_cell_inner(&area.sheet_id, addr);
                        }
                        if area.bounds.contains(anchor) {
                            return self.eval_cell_inner(&area.sheet_id, anchor);
                        }
                    }
                    if area.is_single_cell() {
                        return self.eval_cell_inner(&area.sheet_id, top);
                    }
                }
                Ok(Value::Error(ExcelError::Value))
            }
            Value::Array(array) => {
                if array.len() == 1 {
                    Ok(array
                        .get(0, 0)
                        .cloned()
                        .unwrap_or(Value::Error(ExcelError::Value)))
                } else {
                    Ok(Value::Error(ExcelError::Value))
                }
            }
            other => self.deref_final(other),
        }
    }

    fn eval_call(
        &mut self,
        callee: Option<&BoundExpr>,
        target: &CallTarget,
        args: &[BoundExpr],
    ) -> Result<Value, EvalError> {
        match target {
            CallTarget::Function(symbol) => self.eval_function_call(symbol, args),
            CallTarget::Local(local) => {
                let callable = self.eval_local_ref(local);
                if let Value::Error(error) = callable {
                    return Ok(Value::Error(error));
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    let value = self.eval_expr(arg)?;
                    values.push(self.deref_final(value)?);
                }
                self.invoke_lambda(&callable, values)
            }
            CallTarget::Expression => {
                let Some(callee) = callee else {
                    return Ok(Value::Error(ExcelError::Value));
                };
                let callable = self.eval_expr(callee)?;
                let callable = self.deref_final(callable)?;
                if let Value::Error(error) = callable {
                    return Ok(Value::Error(error));
                }
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    let value = self.eval_expr(arg)?;
                    values.push(self.deref_final(value)?);
                }
                self.invoke_lambda(&callable, values)
            }
        }
    }

    fn eval_function_call(
        &mut self,
        symbol: &FunctionSymbol,
        args: &[BoundExpr],
    ) -> Result<Value, EvalError> {
        let resolved: Option<(FunctionMetadata, Arc<dyn crate::registry::Function>)> = {
            let registry = self.registry;
            let entry = registry
                .lookup(&symbol.canonical_name)
                .or_else(|| registry.lookup(&symbol.raw_name));
            entry.map(|entry| (entry.metadata().clone(), entry.function()))
        };
        let Some((metadata, function)) = resolved else {
            self.push_diag(
                DIAG_FUNCTION_UNKNOWN,
                Severity::Error,
                format!("unknown function '{}'", symbol.raw_name),
            );
            return Ok(Value::Error(ExcelError::Name));
        };
        if !metadata.accepts_arity(args.len()) {
            self.push_diag(
                DIAG_FUNCTION_ARITY,
                Severity::Error,
                format!(
                    "function {} called with {} argument(s); expected {}..{}",
                    metadata.canonical_name,
                    args.len(),
                    metadata.min_args,
                    metadata
                        .max_args
                        .map_or_else(|| "unbounded".to_owned(), |max| max.to_string())
                ),
            );
            return Ok(Value::Error(ExcelError::Value));
        }
        let call_args: Vec<CallArg<'_>> = match metadata.arg_mode {
            crate::registry::ArgMode::Value => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                        continue;
                    }
                    let value = self.eval_expr(arg)?;
                    let value = self.deref_final(value)?;
                    call_args.push(CallArg::Value(value));
                }
                call_args
            }
            crate::registry::ArgMode::Reference => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                        continue;
                    }
                    let value = self.eval_expr(arg)?;
                    call_args.push(CallArg::Value(value));
                }
                call_args
            }
            crate::registry::ArgMode::Lazy => {
                let mut call_args = Vec::with_capacity(args.len());
                for arg in args {
                    if matches!(arg.kind, BoundExprKind::Missing) {
                        call_args.push(CallArg::Missing);
                    } else {
                        call_args.push(CallArg::Lazy(arg));
                    }
                }
                call_args
            }
        };
        match function.call(self, &call_args) {
            Ok(value) => Ok(value),
            Err(FunctionError::Excel(error)) => Ok(Value::Error(error)),
            Err(FunctionError::Eval(error)) => Err(error),
        }
    }

    fn invoke_lambda(&mut self, callable: &Value, args: Vec<Value>) -> Result<Value, EvalError> {
        let closure = match callable {
            Value::Lambda(closure) => Arc::clone(closure),
            Value::Error(error) => return Ok(Value::Error(*error)),
            _ => return Ok(Value::Error(ExcelError::Value)),
        };
        if args.len() > closure.params.len() {
            return Ok(Value::Error(ExcelError::Value));
        }
        self.lambda_depth = self.lambda_depth.saturating_add(1);
        if self.lambda_depth > self.limits.max_formula_depth {
            self.lambda_depth -= 1;
            return Err(EvalError::RecursionLimitExceeded {
                limit: self.limits.max_formula_depth,
            });
        }
        let mut param_frame = BTreeMap::new();
        for (index, param) in closure.params.iter().enumerate() {
            let value = args.get(index).cloned().unwrap_or(Value::Missing);
            param_frame.insert(param.id, value);
        }
        let frames = vec![closure.captured.clone(), param_frame];
        let saved = self.replace_context(
            closure.sheet_id.clone(),
            closure.sheet_name.clone(),
            closure.anchor,
            closure.context,
            frames,
        );
        let result = match self.eval_expr(&closure.body) {
            Ok(value) => self.deref_final(value),
            Err(error) => Err(error),
        };
        self.restore_context(saved);
        self.lambda_depth -= 1;
        result
    }
}

fn apply_reference_operator(op: BinaryOp, left: Value, right: Value) -> Value {
    if let Value::Error(error) = left {
        return Value::Error(error);
    }
    if let Value::Error(error) = right {
        return Value::Error(error);
    }
    let (Value::Reference(left_reference), Value::Reference(right_reference)) = (left, right)
    else {
        return Value::Error(ExcelError::Value);
    };
    match op {
        BinaryOp::Range => {
            let (Some(left_area), Some(right_area)) =
                (left_reference.single_area(), right_reference.single_area())
            else {
                return Value::Error(ExcelError::Value);
            };
            if left_area.sheet_id != right_area.sheet_id {
                return Value::Error(ExcelError::Ref);
            }
            let ltop = left_area.top_left();
            let lbottom = left_area.bottom_right();
            let rtop = right_area.top_left();
            let rbottom = right_area.bottom_right();
            let top_row = ltop.row().min(rtop.row());
            let top_col = ltop.col().min(rtop.col());
            let bottom_row = lbottom.row().max(rbottom.row());
            let bottom_col = lbottom.col().max(rbottom.col());
            let (Some(top_left), Some(bottom_right)) = (
                CellAddr::new(top_row, top_col).ok(),
                CellAddr::new(bottom_row, bottom_col).ok(),
            ) else {
                return Value::Error(ExcelError::Ref);
            };
            match RangeRef::cells(CellRef::new(top_left), CellRef::new(bottom_right)) {
                Ok(bounds) => Value::Reference(Reference::single(
                    left_area.sheet_id.clone(),
                    left_area.sheet_name.clone(),
                    bounds,
                )),
                Err(_) => Value::Error(ExcelError::Ref),
            }
        }
        BinaryOp::Intersect => {
            let mut areas = Vec::new();
            for left_area in left_reference.areas() {
                for right_area in right_reference.areas() {
                    if left_area.sheet_id != right_area.sheet_id {
                        continue;
                    }
                    let ltop = left_area.top_left();
                    let lbottom = left_area.bottom_right();
                    let rtop = right_area.top_left();
                    let rbottom = right_area.bottom_right();
                    let top_row = ltop.row().max(rtop.row());
                    let top_col = ltop.col().max(rtop.col());
                    let bottom_row = lbottom.row().min(rbottom.row());
                    let bottom_col = lbottom.col().min(rbottom.col());
                    if top_row > bottom_row || top_col > bottom_col {
                        continue;
                    }
                    let (Some(top_left), Some(bottom_right)) = (
                        CellAddr::new(top_row, top_col).ok(),
                        CellAddr::new(bottom_row, bottom_col).ok(),
                    ) else {
                        continue;
                    };
                    if let Ok(bounds) =
                        RangeRef::cells(CellRef::new(top_left), CellRef::new(bottom_right))
                    {
                        areas.push(crate::value::Area::new(
                            left_area.sheet_id.clone(),
                            left_area.sheet_name.clone(),
                            bounds,
                        ));
                    }
                }
            }
            if areas.is_empty() {
                Value::Error(ExcelError::Null)
            } else {
                Value::Reference(Reference::from_areas(areas))
            }
        }
        BinaryOp::Union => {
            let mut areas = left_reference.areas().to_vec();
            for area in right_reference.areas() {
                if !areas.contains(area) {
                    areas.push(area.clone());
                }
            }
            if areas.is_empty() {
                Value::Error(ExcelError::Ref)
            } else {
                Value::Reference(Reference::from_areas(areas))
            }
        }
        _ => Value::Error(ExcelError::Value),
    }
}

impl FunctionContext for Evaluator<'_> {
    fn evaluate(&mut self, arg: &CallArg<'_>) -> Result<Value, EvalError> {
        match arg {
            CallArg::Missing => Ok(Value::Missing),
            CallArg::Value(value) => Ok(value.clone()),
            CallArg::Lazy(expr) => self.eval_expr(expr),
        }
    }

    fn evaluate_value(&mut self, arg: &CallArg<'_>) -> Result<Value, EvalError> {
        let value = self.evaluate(arg)?;
        self.deref_final(value)
    }

    fn consume_fuel(&mut self, steps: u64) -> Result<(), EvalError> {
        self.fuel.consume(steps)
    }

    fn locale(&self) -> &Locale {
        self.environment.locale()
    }

    fn date_system(&self) -> DateSystem {
        self.workbook.calc_settings().date_system()
    }

    fn workbook(&self) -> &Workbook {
        self.workbook
    }

    fn current_sheet_id(&self) -> &SheetId {
        &self.current_sheet_id
    }

    fn current_sheet_name(&self) -> &str {
        &self.current_sheet_name
    }

    fn current_address(&self) -> Option<CellAddr> {
        self.current_anchor
    }

    fn cell_value(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Result<Value, EvalError> {
        self.eval_cell_inner(sheet_id, addr)
    }

    fn is_formula_cell(&self, sheet_id: &SheetId, addr: CellAddr) -> bool {
        self.workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.cell(addr))
            .and_then(|cell| cell.formula())
            .is_some()
    }

    fn formula_text(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<String> {
        self.workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.cell(addr))
            .and_then(|cell| cell.formula())
            .map(|formula| formula.raw_text().to_owned())
    }

    fn reference_to_array(&mut self, reference: &Reference) -> Result<Array, EvalError> {
        self.reference_to_array_inner(reference)
    }

    fn make_array(&self, rows: usize, cols: usize, values: Vec<Value>) -> Result<Array, EvalError> {
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(array),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
        }
    }

    fn call_lambda(&mut self, callable: &Value, args: Vec<Value>) -> Result<Value, EvalError> {
        self.invoke_lambda(callable, args)
    }

    fn environment(&self) -> &dyn CalcEnvironment {
        self.environment
    }

    fn environment_mut(&mut self) -> &mut dyn CalcEnvironment {
        self.environment
    }

    fn capability(&self, name: &str) -> Option<String> {
        self.environment.capability(name)
    }

    fn max_array_cells(&self) -> u64 {
        self.limits.max_array_cells
    }
}

/// Convenience: bind and evaluate formula text without a cell anchor.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
pub fn evaluate_formula(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    sheet_id: &SheetId,
    raw_formula: &str,
) -> Result<Evaluation, EvalError> {
    let mut evaluator = Evaluator::new(workbook, registry, environment, limits);
    evaluator.evaluate_formula(sheet_id, raw_formula)
}

/// Convenience: bind and evaluate formula text with an explicit cell anchor.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
pub fn evaluate_formula_at(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    sheet_id: &SheetId,
    anchor: Option<CellAddr>,
    raw_formula: &str,
) -> Result<Evaluation, EvalError> {
    let mut evaluator = Evaluator::new(workbook, registry, environment, limits);
    evaluator.evaluate_formula_at(sheet_id, anchor, raw_formula)
}

/// Convenience: bind a pre-parsed AST and evaluate it in a cell context.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_formula_ast(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
    sheet_id: &SheetId,
    anchor: Option<CellAddr>,
    raw_formula: &str,
    root: &Expr,
) -> Result<Evaluation, EvalError> {
    let mut evaluator = Evaluator::new(workbook, registry, environment, limits);
    evaluator.evaluate_ast(sheet_id, anchor, raw_formula, root)
}

/// Builds binder options from core limits and registry custom-function names.
pub(crate) fn bind_options_for(
    registry: &FunctionRegistry,
    limits: &Limits,
    anchor: Option<CellAddr>,
) -> BindOptions {
    let formula_limits = teburu_formula::Limits {
        max_nesting_depth: usize::try_from(limits.max_formula_depth).unwrap_or(usize::MAX),
        max_ast_nodes: usize::try_from(limits.max_formula_ast_nodes).unwrap_or(usize::MAX),
        ..teburu_formula::Limits::default()
    };
    let mut options = BindOptions::new()
        .with_limits(formula_limits)
        .with_extra_functions(registry.extra_function_names());
    options.anchor = anchor;
    options
}
