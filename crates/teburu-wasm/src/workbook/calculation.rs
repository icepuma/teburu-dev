//! Keep the calculation session local to one open workbook. A pending edit
//! makes its previous results out of date until calculation succeeds. Cell reads
//! still show them, except for edited cells.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value as JsonValue;
use teburu::teburu_calc::{
    CalculationProfile, CellKey, EngineOptions, WorkbookEvaluation, WorkbookEvaluator,
    WorkbookSession, WorkbookSessionBuilder,
};
use teburu::teburu_core::address::{CellAddr, RangeRef};
use teburu::teburu_core::limits::Limits;
use teburu::teburu_core::sheet::{Formula as CoreFormula, FormulaKind, Sheet};
use teburu::teburu_formula::{
    Expr, Limits as FormulaLimits, parse_formula_with_limits, print_expr, translate_ast,
};
use teburu::teburu_wire::bundle::DiagnosticDto;
use wasm_bindgen::JsValue;

use super::{WorkbookHandle, cell_output, find_sheet, now_ms, parse_cell_addr};
use crate::error::{WasmError, map_eval};
use crate::util::{
    WireOutputValue, diagnostics_to_dtos, js_to_json, mock_environment_from_json,
    to_js_serializable,
};

/// One row from `readCells(sheet, range, after?)`: `[address, value, formula, styleIndex]`.
pub(super) type RangeCellRow = (String, WireOutputValue, Option<String>, Option<u32>);

#[cfg_attr(test, derive(Debug))]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecalcSummaryView {
    pub(super) evaluated_cells: usize,
    pub(super) spills: usize,
    pub(super) diagnostics: Vec<DiagnosticDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) profile: Option<CalculationProfileView>,
}

#[cfg_attr(test, derive(Debug))]
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CalculationProfileView {
    pub(super) incremental: bool,
    pub(super) dirty_cells: usize,
    pub(super) evaluated_formulas: usize,
    pub(super) invalidation_ms: f64,
    pub(super) scheduling_ms: f64,
    pub(super) evaluation_ms: f64,
    pub(super) merge_ms: f64,
    pub(super) formulas: usize,
    pub(super) dependencies: usize,
    pub(super) passes: u32,
    pub(super) prepare_ms: f64,
    pub(super) total_ms: f64,
    pub(super) functions: BTreeMap<String, (u64, f64)>,
    pub(super) parse_ms: f64,
    pub(super) graph_ms: f64,
    pub(super) template_hits: usize,
    pub(super) lookup_hits: u64,
    pub(super) lookup_builds: u64,
    pub(super) lookup_refusals: BTreeMap<String, u64>,
    pub(super) sum_hits: u64,
    pub(super) array_cells: u64,
    pub(super) pass_stats: Vec<(f64, usize, bool, bool)>,
    pub(super) exclusive_ms: BTreeMap<String, f64>,
}

/// Resolves empty shared-formula follower text by shifting the parsed master AST.
#[derive(Default)]
pub(super) struct SharedFormulaCache {
    masters: Option<BTreeMap<u32, CellAddr>>,
    parsed: BTreeMap<CellAddr, Option<Expr>>,
}

impl SharedFormulaCache {
    pub(super) fn display_formula_text(
        &mut self,
        sheet: &Sheet,
        addr: CellAddr,
        formula: &CoreFormula,
        limits: &Limits,
    ) -> String {
        if !formula.is_empty_text() {
            return formula.raw_text().to_owned();
        }
        let FormulaKind::Shared { index, master, .. } = formula.kind() else {
            return formula.raw_text().to_owned();
        };
        let Some((master_addr, master_raw)) = self.find_master(sheet, index, master) else {
            return formula.raw_text().to_owned();
        };
        let rows = i64::from(addr.row()) - i64::from(master_addr.row());
        let cols = i64::from(addr.col()) - i64::from(master_addr.col());
        let formula_limits = formula_limits_from(limits);
        let cached = self.parsed.entry(master_addr).or_insert_with(|| {
            parse_formula_with_limits(&master_raw, &formula_limits)
                .ok()
                .map(|parsed| parsed.expr().clone())
        });
        if let Some(expr) = cached.as_ref()
            && let Ok(shifted) = translate_ast(expr, rows, cols)
        {
            return print_expr(&shifted);
        }
        formula.raw_text().to_owned()
    }

    fn find_master(
        &mut self,
        sheet: &Sheet,
        index: u32,
        hint: Option<CellAddr>,
    ) -> Option<(CellAddr, String)> {
        let master_at = |addr| {
            let cell = sheet.data().get_compact(addr)?;
            let formula = cell.formula()?;
            (!formula.is_empty_text()
                && matches!(formula.kind(), FormulaKind::Shared { index: i, .. } if i == index))
            .then(|| (addr, formula.raw_text().to_owned()))
        };
        if let Some(found) = hint.and_then(master_at) {
            return Some(found);
        }
        let addresses = self.masters.get_or_insert_with(|| {
            let mut first = BTreeMap::new();
            for (addr, cell) in sheet.data().iter_compact() {
                if let Some(formula) = cell.formula()
                    && !formula.is_empty_text()
                    && let FormulaKind::Shared { index, .. } = formula.kind()
                {
                    first.entry(index).or_insert(addr);
                }
            }
            first
        });
        addresses.get(&index).copied().and_then(master_at)
    }
}

fn formula_limits_from(limits: &Limits) -> FormulaLimits {
    FormulaLimits {
        max_nesting_depth: usize::try_from(limits.max_formula_depth)
            .unwrap_or(usize::MAX)
            .max(1),
        max_ast_nodes: usize::try_from(limits.max_formula_ast_nodes)
            .unwrap_or(usize::MAX)
            .max(1),
        ..FormulaLimits::default()
    }
}

impl WorkbookHandle {
    pub(super) fn current_evaluation(&self) -> Option<&WorkbookEvaluation> {
        self.evaluation.as_ref().or_else(|| {
            self.session
                .as_ref()
                .filter(|s| s.pending_edits_is_empty())
                .map(|s| s.evaluation())
        })
    }

    /// Returns the results to display: the current ones, or else the last ones.
    pub(super) fn shown_evaluation(&self) -> Option<&WorkbookEvaluation> {
        self.current_evaluation()
            .or_else(|| self.session.as_ref().map(|s| s.evaluation()))
            .or(self.previous.as_ref())
    }

    /// Drops the previous result of an edited cell and the cells it spilled into.
    pub(super) fn forget_result(&mut self, key: &CellKey) {
        let Some(previous) = &mut self.previous else {
            return;
        };
        previous.values.remove(key);
        previous.spill_owners.remove(key);
        if previous.spills.remove(key).is_some() {
            let values = &mut previous.values;
            previous.spill_owners.retain(|child, owner| {
                let keep = owner != key;
                if !keep {
                    values.remove(child);
                }
                keep
            });
        }
    }

    pub(super) fn read_cells_rows(
        &self,
        sheet: &str,
        range: &str,
        after: Option<String>,
    ) -> Result<Vec<RangeCellRow>, WasmError> {
        let worksheet = find_sheet(self, sheet)?;
        let mut range = RangeRef::parse_a1(range)
            .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
        let cursor = after.map(|a| parse_cell_addr(&a)).transpose()?;
        if let Some(addr) = cursor {
            if !range.contains(addr) {
                return Err(WasmError::invalid_argument("cursor outside range"));
            }
            // Resume at the start of this row so later rows keep their left edge.
            range = CellAddr::new(addr.row(), range.top_left().col())
                .and_then(|start| RangeRef::from_addrs(start, range.bottom_right()))
                .map_err(|error| WasmError::invalid_argument(error.to_string()))?;
        }
        let wanted = |addr: CellAddr| range.contains(addr) && cursor.is_none_or(|last| addr > last);
        let id = worksheet.id();
        let mut stored = worksheet
            .data()
            .iter_range_compact(range)
            .filter(|(addr, _)| wanted(*addr))
            .peekable();
        let bounds = (id.clone(), range.top_left())..=(id.clone(), range.bottom_right());
        let mut spilled = self
            .shown_evaluation()
            .into_iter()
            .flat_map(|results| results.spill_owners.range(bounds.clone()))
            .map(|((_, addr), _)| *addr)
            .filter(|addr| wanted(*addr))
            .peekable();
        let mut rows = Vec::new();
        while rows.len() < 1024 {
            let next = stored.peek().map(|(addr, _)| *addr);
            // A formatted empty cell can also hold a spilled value.
            if let Some(addr) = spilled.next_if(|addr| next.is_none_or(|next| *addr <= next))
                && next != Some(addr)
            {
                let value = cell_output(self, id, addr, None)?;
                rows.push((addr.to_a1(), value, None, None));
                continue;
            }
            let Some((addr, cell)) = stored.next() else {
                break;
            };
            let value = cell_output(self, id, addr, cell.cached_value())?;
            let formula = cell
                .formula()
                .map(|formula| self.display_formula_text(worksheet, addr, formula));
            rows.push((addr.to_a1(), value, formula, cell.style_index()));
        }
        Ok(rows)
    }

    pub(super) fn calculate(
        &mut self,
        options: Option<JsValue>,
        profiled: bool,
    ) -> Result<JsValue, JsValue> {
        let options = options
            .filter(|v| !v.is_undefined() && !v.is_null())
            .map(js_to_json)
            .transpose()
            .map_err(|error| error.to_js())?;
        self.calculate_view(options.as_ref(), profiled, &now_ms)
            .and_then(|summary| to_js_serializable(&summary))
            .map_err(|error| error.to_js())
    }

    pub(super) fn calculate_view(
        &mut self,
        options: Option<&JsonValue>,
        profiled: bool,
        now: &dyn Fn() -> f64,
    ) -> Result<RecalcSummaryView, WasmError> {
        let environment_json = options.and_then(|v| v.get("environment"));
        let mut environment = mock_environment_from_json(environment_json)?;
        let incremental = profiled
            && environment_json.is_none()
            && options
                .and_then(|v| v.get("incremental"))
                .and_then(JsonValue::as_bool)
                == Some(true)
            && !self.document.workbook().calc_settings().iterate();

        // Take ownership before evaluating. After a failure, only cell reads can
        // use the results of this session.
        if let Some(session) = self.session.take() {
            if incremental {
                // A new environment restarts the random numbers, as in a full calculation.
                let restarted = mock_environment_from_json(None)?;
                let mut session = Box::new(session.detach().attach(Box::new(restarted)));
                match session.recalculate_profiled(now) {
                    Ok(profile) if profile.is_reusable(session.evaluation()) => {
                        let result = session_summary(&session, profile);
                        self.session = Some(session);
                        return Ok(result);
                    }
                    Ok(_) => {
                        self.previous = Some(session.into_evaluation());
                    }
                    Err(error) => {
                        self.previous = Some(session.into_evaluation());
                        return Err(map_eval(error));
                    }
                }
            } else {
                self.previous = Some(session.into_evaluation());
            }
        }
        let registry = teburu::teburu_functions::builtin_registry();
        let workbook = self.document.workbook();
        let limits = self.document.limits();
        if incremental {
            let (session, profile) = WorkbookSessionBuilder::new(workbook.clone(), registry)
                // Keep the dynamic reference stack. The browser does not expose
                // per-cell trace records and uses a fixed clock for this session.
                .with_options(
                    EngineOptions::default()
                        .with_fixed_clock(true)
                        .with_max_trace_entries(0),
                )
                .with_limits(limits)
                .with_boxed_environment(Box::new(environment))
                .build_profiled(now)
                .map_err(map_eval)?;
            let reusable = profile.is_reusable(session.evaluation());
            let result = session_summary(&session, profile);
            self.previous = None;
            if reusable {
                self.evaluation = None;
                self.session = Some(Box::new(session));
            } else {
                self.evaluation = Some(session.into_evaluation());
            }
            return Ok(result);
        }
        let mut evaluator = WorkbookEvaluator::new(workbook, &registry, &mut environment, limits);
        let (evaluation, profile) = if profiled {
            let (evaluation, profile) = evaluator.evaluate_profiled(now).map_err(map_eval)?;
            let count = profile.formulas;
            (evaluation, Some(profile_view(profile, false, count, count)))
        } else {
            (evaluator.evaluate_all().map_err(map_eval)?, None)
        };
        let result = summary(&evaluation, profile);
        self.previous = None;
        self.evaluation = Some(evaluation);
        Ok(result)
    }
}

fn session_summary(
    session: &WorkbookSession<'_>,
    profile: CalculationProfile,
) -> RecalcSummaryView {
    let stats = session.last_stats();
    summary(
        session.evaluation(),
        Some(profile_view(
            profile,
            !stats.full,
            stats.dirty_cells,
            stats.evaluated_cells,
        )),
    )
}

fn summary(
    evaluation: &WorkbookEvaluation,
    profile: Option<CalculationProfileView>,
) -> RecalcSummaryView {
    RecalcSummaryView {
        evaluated_cells: evaluation.len(),
        spills: evaluation.spills.len(),
        diagnostics: diagnostics_to_dtos(&evaluation.diagnostics),
        profile,
    }
}

fn profile_view(
    p: CalculationProfile,
    incremental: bool,
    dirty: usize,
    evaluated: usize,
) -> CalculationProfileView {
    CalculationProfileView {
        incremental,
        dirty_cells: dirty,
        evaluated_formulas: evaluated,
        invalidation_ms: p.invalidation_ms,
        scheduling_ms: p.scheduling_ms,
        evaluation_ms: p.evaluation_ms,
        merge_ms: p.merge_ms,
        formulas: p.formulas,
        dependencies: p.dependencies,
        passes: p.passes,
        prepare_ms: p.prepare_ms,
        total_ms: p.total_ms,
        functions: p.functions,
        parse_ms: p.parse_ms,
        graph_ms: p.graph_ms,
        template_hits: p.template_hits,
        lookup_hits: p.lookup_hits,
        lookup_builds: p.lookup_builds,
        lookup_refusals: p.lookup_refusals,
        sum_hits: p.sum_hits,
        array_cells: p.array_cells,
        pass_stats: p.pass_stats,
        exclusive_ms: p.exclusive_ms,
    }
}
