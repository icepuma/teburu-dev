//! Calc -> graph computation-overlay projection (M7-01/M7-02).
//!
//! Converts bound formula dependencies and a [`WorkbookEvaluation`] or
//! [`WorkbookSession`] into a deterministic
//! [`GraphComputationOverlay`] that can be merged into the static
//! `teburu-graph` projection. The conversion is pure and deterministic: all
//! maps are ordered, function lists are sorted/deduplicated, and no ambient
//! I/O or randomized iteration is used.

use std::collections::{BTreeMap, BTreeSet};

use teburu_core::address::CellAddr;
use teburu_core::ids::SheetId;
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::Workbook;
use teburu_graph::overlay::{
    CellComputationState, ComputationFlag, DynamicDependencyOverlay, GraphComputationOverlay,
    ScalarComputationValue, SpillAnchorState, SpillChildState, SpillOverlay,
};

use crate::binder::{BoundCellFormula, BoundWorkbook};
use crate::deps::{Dependency, extract_dependencies};
use crate::engine::WorkbookSession;
use crate::spill::SpillStatus;
use crate::value::Value;
use crate::workbook_eval::WorkbookEvaluation;

fn scalar_from_cell(value: &CellValue) -> ScalarComputationValue {
    match value {
        CellValue::Empty => ScalarComputationValue::Empty,
        CellValue::Number(number) => ScalarComputationValue::Number(*number),
        CellValue::Text(text) => ScalarComputationValue::Text(text.clone()),
        CellValue::Bool(flag) => ScalarComputationValue::Bool(*flag),
        CellValue::Error(error) => ScalarComputationValue::Error(*error),
    }
}

/// Converts a calc runtime value into a scalar computation value. Arrays use
/// their top-left scalar (spill children carry the remaining elements in the
/// spill records); references/lambdas/empty yield `Empty`.
#[must_use]
pub fn scalar_from_calc_value(value: &Value) -> ScalarComputationValue {
    match value {
        Value::Empty | Value::Missing | Value::Reference(_) | Value::Lambda(_) => {
            ScalarComputationValue::Empty
        }
        Value::Number(number) => ScalarComputationValue::Number(*number),
        Value::Text(text) => ScalarComputationValue::Text(text.clone()),
        Value::Bool(flag) => ScalarComputationValue::Bool(*flag),
        Value::Error(error) => ScalarComputationValue::Error(*error),
        Value::Array(array) => array
            .values()
            .first()
            .map_or(ScalarComputationValue::Empty, scalar_from_calc_value),
    }
}

fn dependencies_state(
    formulas: &BTreeMap<(&SheetId, CellAddr), &BoundCellFormula>,
    sheet_id: &SheetId,
    address: CellAddr,
    state: &mut CellComputationState,
) {
    let Some(entry) = formulas.get(&(sheet_id, address)) else {
        return;
    };
    let mut unresolved = entry
        .result
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .count();
    if let Some(formula) = entry.result.bound.as_ref() {
        let deps = extract_dependencies(formula);
        unresolved = unresolved.saturating_add(deps.diagnostics.len());
        for dependency in &deps.dependencies {
            match dependency {
                Dependency::Dynamic { function, .. } => {
                    state.flags.insert(ComputationFlag::Dynamic);
                    state.dynamic_functions.push(function.clone());
                }
                Dependency::Volatile { function } => {
                    state.flags.insert(ComputationFlag::Volatile);
                    state.volatile_functions.push(function.clone());
                }
                Dependency::Capability { function } => {
                    state.flags.insert(ComputationFlag::Capability);
                    state.capability_functions.push(function.clone());
                }
                Dependency::Host { function, .. } => {
                    state.flags.insert(ComputationFlag::Host);
                    state.host_functions.push(function.clone());
                }
                Dependency::External { .. } => {
                    state.flags.insert(ComputationFlag::External);
                }
                _ => {}
            }
        }
    }
    if entry.result.bound.is_none() {
        state.flags.insert(ComputationFlag::Unresolved);
        unresolved = unresolved.max(1);
    }
    if unresolved > 0 {
        state.flags.insert(ComputationFlag::Unresolved);
        state.unresolved_references = unresolved;
    }
}

/// Builds a computation overlay from a workbook, bound formula set, and
/// evaluation snapshot.
#[must_use]
pub fn computation_overlay_from_evaluation(
    workbook: &Workbook,
    bound: &BoundWorkbook,
    evaluation: &WorkbookEvaluation,
    calculation_revision: u64,
    calculation_epoch: u64,
    dirty: bool,
    computed_values_persisted: bool,
) -> GraphComputationOverlay {
    let sheet_names: BTreeMap<SheetId, String> = workbook
        .sheets()
        .iter()
        .map(|sheet| (sheet.id().clone(), sheet.name().as_str().to_owned()))
        .collect();
    let formulas: BTreeMap<_, _> = bound
        .formulas
        .iter()
        .map(|entry| ((&entry.sheet_id, entry.address), entry))
        .collect();
    let mut cells: BTreeMap<(SheetId, CellAddr), CellComputationState> = BTreeMap::new();

    // Authored stored cells + formula results/markers.
    for sheet in workbook.sheets() {
        let sheet_id = sheet.id().clone();
        for (addr, cell) in sheet.data().iter_compact() {
            let key = (sheet_id.clone(), addr);
            if let Some(formula) = cell.formula() {
                let mut state = CellComputationState {
                    authored: true,
                    computed: false,
                    dirty: false,
                    computed_value: None,
                    flags: BTreeSet::new(),
                    dynamic_functions: Vec::new(),
                    volatile_functions: Vec::new(),
                    capability_functions: Vec::new(),
                    host_functions: Vec::new(),
                    unresolved_references: 0,
                    spill_owner: None,
                    spill_anchor: None,
                };
                dependencies_state(&formulas, &sheet_id, addr, &mut state);
                let computed_value = evaluation.values.get(&key);
                if let Some(value) = computed_value {
                    state.computed = true;
                    if computed_values_persisted {
                        let scalar = scalar_from_calc_value(value);
                        if scalar.is_error() {
                            state.flags.insert(ComputationFlag::Error);
                        }
                        state.computed_value = Some(scalar);
                    }
                } else if computed_values_persisted && let Some(cached) = formula.cached_value() {
                    let scalar = scalar_from_cell(cached);
                    if scalar.is_error() {
                        state.flags.insert(ComputationFlag::Error);
                    }
                    state.computed_value = Some(scalar);
                }
                if let Some(info) = evaluation.spills.get(&key) {
                    let child_count = evaluation
                        .spill_owners
                        .values()
                        .filter(|owner| **owner == key)
                        .count() as u64;
                    let child_count = if child_count == 0 {
                        info.child_count()
                    } else {
                        child_count
                    };
                    state.flags.insert(ComputationFlag::SpillAnchor);
                    state.spill_anchor = Some(SpillAnchorState {
                        bounds: info.bounds,
                        rows: info.rows,
                        cols: info.cols,
                        status: info.status.as_str().to_owned(),
                        obstructed_by: info.obstructed_by,
                        child_count,
                    });
                }
                if dirty {
                    state.dirty = true;
                    state.flags.insert(ComputationFlag::Dirty);
                }
                state.normalize();
                cells.insert(key, state);
            } else if let Some(cached) = cell.value() {
                let mut state = CellComputationState {
                    authored: true,
                    ..CellComputationState::default()
                };
                let _ = cached;
                state.normalize();
                cells.insert(key, state);
            }
        }
    }

    // Spill layouts and synthetic child-cell computation state.
    let mut spills: Vec<SpillOverlay> = Vec::with_capacity(evaluation.spills.len());
    for (anchor_key, info) in &evaluation.spills {
        let mut child_entries: Vec<(CellAddr, Option<ScalarComputationValue>)> = evaluation
            .spill_owners
            .iter()
            .filter(|(_, owner)| *owner == anchor_key)
            .map(|(child, _)| {
                let value = if computed_values_persisted {
                    evaluation.values.get(child).map(scalar_from_calc_value)
                } else {
                    None
                };
                (child.1, value)
            })
            .collect();
        if child_entries.is_empty() && matches!(info.status, SpillStatus::Spilled) {
            // Be robust for hydrated evaluations where spill_owners was not
            // separately materialized but values exist across the spill range.
            let top = info.bounds.top_left();
            let bottom = info.bounds.bottom_right();
            for row in top.row()..=bottom.row() {
                for col in top.col()..=bottom.col() {
                    let Ok(addr) = CellAddr::new(row, col) else {
                        continue;
                    };
                    if addr == anchor_key.1 {
                        continue;
                    }
                    let value = if computed_values_persisted {
                        evaluation
                            .values
                            .get(&(anchor_key.0.clone(), addr))
                            .map(scalar_from_calc_value)
                    } else {
                        None
                    };
                    child_entries.push((addr, value));
                }
            }
        }
        child_entries.sort_by_key(|(addr, _)| *addr);
        child_entries.dedup_by_key(|(addr, _)| *addr);
        let children: Vec<SpillChildState> = child_entries
            .into_iter()
            .map(|(address, value)| SpillChildState { address, value })
            .collect();
        for child in &children {
            let key = (anchor_key.0.clone(), child.address);
            if cells.contains_key(&key) {
                continue;
            }
            let mut state = CellComputationState {
                authored: false,
                computed: true,
                dirty: false,
                computed_value: child.value.clone(),
                ..CellComputationState::default()
            };
            state.flags.insert(ComputationFlag::SpillChild);
            state.spill_owner = Some(anchor_key.clone());
            if child
                .value
                .as_ref()
                .is_some_and(ScalarComputationValue::is_error)
            {
                state.flags.insert(ComputationFlag::Error);
            }
            state.normalize();
            cells.insert(key, state);
        }
        spills.push(SpillOverlay {
            sheet_id: anchor_key.0.clone(),
            sheet_name: sheet_names
                .get(&anchor_key.0)
                .cloned()
                .unwrap_or_else(|| anchor_key.0.to_string().to_owned()),
            anchor: anchor_key.1,
            bounds: info.bounds,
            rows: info.rows,
            cols: info.cols,
            status: info.status.as_str().to_owned(),
            obstructed_by: info.obstructed_by,
            children,
        });
    }

    let dynamic_edges = evaluation
        .dynamic_edges
        .iter()
        .map(|edge| DynamicDependencyOverlay {
            dependent_sheet_id: edge.dependent.0.clone(),
            dependent_address: edge.dependent.1,
            function: edge.function.clone(),
            target_sheet_id: edge.sheet_id.clone(),
            target_sheet_name: edge.sheet_name.clone(),
            bounds: edge.bounds,
        })
        .collect();

    let mut overlay = GraphComputationOverlay {
        calculation_revision,
        calculation_epoch,
        dirty,
        computed_values_persisted,
        cells,
        dynamic_edges,
        spills,
    };
    overlay.normalize();
    overlay
}

/// Builds a computation overlay directly from an incremental session.
#[must_use]
pub fn computation_overlay_from_session(
    session: &WorkbookSession<'_>,
    computed_values_persisted: bool,
) -> GraphComputationOverlay {
    computation_overlay_from_evaluation(
        session.workbook(),
        session.bound_workbook(),
        session.evaluation(),
        session.revision(),
        session.epoch(),
        !session.pending_edits_is_empty(),
        computed_values_persisted,
    )
}

/// Convenience: converts a scalar `ExcelError` into a graph scalar value.
#[must_use]
pub fn scalar_from_excel_error(error: ExcelError) -> ScalarComputationValue {
    ScalarComputationValue::Error(error)
}
