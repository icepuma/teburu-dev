//! Workbook-level formula evaluation with deterministic scheduling and
//! memoization.
//!
//! [`WorkbookEvaluator`] binds every formula in a [`Workbook`] once, evaluates
//! formula cells on demand in deterministic sheet-tab/row-major order with
//! shared memoization, resolves referenced cells/ranges/names/tables, and
//! returns computed values plus sorted, deduplicated diagnostics. Runtime input
//! overlays can be supplied to model what-if inputs without mutating the
//! workbook.
//!
//! Dynamic arrays are currently computed as bounded array values at the anchor
//! cell but are not spilled into neighbouring cells; iterative recalculation
//! for circular references is not enabled (cycles yield `#REF!` plus a
//! `TB-CALC-CYCLE` diagnostic). These are documented follow-ups.

use std::collections::BTreeMap;

use teburu_core::address::CellAddr;
use teburu_core::diagnostic::Diagnostic;
use teburu_core::ids::SheetId;
use teburu_core::limits::Limits;
use teburu_core::workbook::Workbook;

use crate::binder::bind_workbook;
use crate::env::CalcEnvironment;
use crate::error::EvalError;
use crate::eval::{CellKey, Evaluation, Evaluator, PreboundCell, bind_options_for};
use crate::registry::FunctionRegistry;
use crate::value::Value;

/// Results of evaluating all formula cells in a workbook.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkbookEvaluation {
    /// Computed formula-cell values keyed by deterministic `(sheet, address)`.
    pub values: BTreeMap<CellKey, Value>,
    /// Deterministically sorted and deduplicated binding + runtime diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

impl WorkbookEvaluation {
    /// Returns the computed formula value for a cell, if the cell holds a
    /// formula.
    #[must_use]
    pub fn formula_value(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<&Value> {
        self.values.get(&(sheet_id.clone(), addr))
    }

    /// Returns the number of evaluated formula cells.
    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Returns whether no formula cells were evaluated.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// Workbook evaluation engine holding references to the workbook, registry,
/// injected environment, limits, and runtime overlays.
pub struct WorkbookEvaluator<'a> {
    workbook: &'a Workbook,
    registry: &'a FunctionRegistry,
    environment: &'a mut dyn CalcEnvironment,
    limits: &'a Limits,
    overlays: BTreeMap<CellKey, Value>,
}

impl std::fmt::Debug for WorkbookEvaluator<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkbookEvaluator")
            .field("overlay_count", &self.overlays.len())
            .finish()
    }
}

impl<'a> WorkbookEvaluator<'a> {
    /// Creates a workbook evaluator.
    #[must_use]
    pub fn new(
        workbook: &'a Workbook,
        registry: &'a FunctionRegistry,
        environment: &'a mut dyn CalcEnvironment,
        limits: &'a Limits,
    ) -> Self {
        Self {
            workbook,
            registry,
            environment,
            limits,
            overlays: BTreeMap::new(),
        }
    }

    /// Sets one runtime input/overlay value for a cell.
    pub fn set_overlay(&mut self, sheet_id: SheetId, addr: CellAddr, value: Value) {
        self.overlays.insert((sheet_id, addr), value);
    }

    /// Replaces all runtime overlays.
    pub fn set_overlays(&mut self, overlays: BTreeMap<CellKey, Value>) {
        self.overlays = overlays;
    }

    /// Clears all runtime overlays.
    pub fn clear_overlays(&mut self) {
        self.overlays.clear();
    }

    /// Returns whether any runtime overlays are set.
    #[must_use]
    pub fn has_overlays(&self) -> bool {
        !self.overlays.is_empty()
    }

    /// Evaluates every formula cell in the workbook in deterministic order.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit (fuel, array cells,
    /// recursion depth) is exhausted.
    pub fn evaluate_all(&mut self) -> Result<WorkbookEvaluation, EvalError> {
        let options = bind_options_for(self.registry, self.limits, None);
        let bound = bind_workbook(self.workbook, &options);
        let mut diagnostics = bound.diagnostics.clone();
        let mut prebound = BTreeMap::new();
        let mut order = Vec::new();
        for entry in bound.formulas {
            let key = (entry.sheet_id.clone(), entry.address);
            order.push(key.clone());
            match entry.result.bound {
                Some(formula) => {
                    prebound.insert(key, PreboundCell::Bound(Box::new(formula)));
                }
                None => {
                    prebound.insert(key, PreboundCell::Opaque);
                }
            }
        }
        let overlays = self.overlays.clone();
        let mut evaluator = Evaluator::new(
            self.workbook,
            self.registry,
            &mut *self.environment,
            self.limits,
        )
        .with_prebound(&prebound);
        evaluator.set_overlays(overlays);
        let mut values = BTreeMap::new();
        for (sheet_id, addr) in order {
            let value = evaluator.evaluate_cell_value(&sheet_id, addr)?;
            values.insert((sheet_id, addr), value);
        }
        diagnostics.extend(evaluator.take_all_diagnostics());
        diagnostics.sort();
        diagnostics.dedup();
        Ok(WorkbookEvaluation {
            values,
            diagnostics,
        })
    }

    /// Evaluates one cell (value, overlay, or formula) without computing all
    /// formulas.
    ///
    /// # Errors
    ///
    /// Returns [`EvalError`] when a resource limit is exhausted.
    pub fn evaluate_cell(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Evaluation, EvalError> {
        let overlays = self.overlays.clone();
        let mut evaluator = Evaluator::new(
            self.workbook,
            self.registry,
            &mut *self.environment,
            self.limits,
        );
        evaluator.set_overlays(overlays);
        evaluator.evaluate_cell(sheet_id, addr)
    }
}

/// Convenience: evaluate every formula in `workbook` with no runtime overlays.
///
/// # Errors
///
/// Returns [`EvalError`] when a resource limit is exhausted.
pub fn evaluate_workbook(
    workbook: &Workbook,
    registry: &FunctionRegistry,
    environment: &mut dyn CalcEnvironment,
    limits: &Limits,
) -> Result<WorkbookEvaluation, EvalError> {
    let mut evaluator = WorkbookEvaluator::new(workbook, registry, environment, limits);
    evaluator.evaluate_all()
}
