//! Keep the calculation session local to one open workbook. A pending edit
//! makes its previous results out of date until calculation succeeds. Cell reads
//! still show them, except for edited cells.

use std::collections::BTreeMap;

use super::{WorkbookHandle, cell_output, find_sheet, now_ms, parse_cell_addr};
use crate::error::{WasmError, map_facade};
use crate::util::{diagnostics_json, js_to_json, json_to_js, mock_environment_from_json};
use serde_json::{Value as JsonValue, json};
use teburu::teburu_calc::{
    CalculationProfile, CellKey, EngineOptions, EvalError, WorkbookEvaluation, WorkbookEvaluator,
    WorkbookSession, WorkbookSessionBuilder,
};
use teburu::teburu_core::address::{CellAddr, RangeRef};
use teburu::teburu_core::sheet::{Formula as CoreFormula, FormulaKind, Sheet};
use teburu::teburu_formula::{
    Expr, Limits as FormulaLimits, parse_formula_with_limits, print_expr, translate_ast,
};
use wasm_bindgen::JsValue;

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
        let cached = self.parsed.entry(master_addr).or_insert_with(|| {
            parse_formula_with_limits(&master_raw, &FormulaLimits::default())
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

    pub(super) fn read_cells_json(
        &self,
        sheet: &str,
        range: &str,
        after: Option<String>,
    ) -> Result<JsonValue, WasmError> {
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
        let mut shared_formulas = SharedFormulaCache::default();
        while rows.len() < 1024 {
            let next = stored.peek().map(|(addr, _)| *addr);
            // A formatted empty cell can also hold a spilled value.
            if let Some(addr) = spilled.next_if(|addr| next.is_none_or(|next| *addr <= next))
                && next != Some(addr)
            {
                let value = cell_output(self, id, addr, None)?;
                rows.push(json!([addr.to_a1(), value, null, null]));
                continue;
            }
            let Some((addr, cell)) = stored.next() else {
                break;
            };
            let value = cell_output(self, id, addr, cell.cached_value())?;
            rows.push(json!([
                addr.to_a1(),
                value,
                cell.formula()
                    .map(|formula| shared_formulas.display_formula_text(worksheet, addr, formula)),
                cell.style_index()
            ]));
        }
        Ok(JsonValue::Array(rows))
    }

    pub(super) fn calculate(
        &mut self,
        options: Option<JsValue>,
        profiled: bool,
    ) -> Result<JsValue, JsValue> {
        self.calculate_json(options, profiled)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    pub(super) fn calculate_json(
        &mut self,
        options: Option<JsValue>,
        profiled: bool,
    ) -> Result<JsonValue, WasmError> {
        let options = options
            .filter(|v| !v.is_undefined() && !v.is_null())
            .map(js_to_json)
            .transpose()?;
        let environment_json = options.as_ref().and_then(|v| v.get("environment"));
        let mut environment = mock_environment_from_json(environment_json)?;
        let incremental = profiled
            && environment_json.is_none()
            && options
                .as_ref()
                .and_then(|v| v.get("incremental"))
                .and_then(JsonValue::as_bool)
                == Some(true)
            && !self.document.workbook().calc_settings().iterate();

        // Take ownership before evaluating. After a failure, only cell reads can
        // use the results of this session.
        if let Some(session) = self.session.take() {
            if incremental && !session.pending_edits_is_empty() {
                // A new environment restarts the random numbers, as in a full calculation.
                let restarted = mock_environment_from_json(None)?;
                let mut session = Box::new(session.detach().attach(Box::new(restarted)));
                let outcome = session.recalculate_profiled(&now_ms);
                if let Ok(profile) = &outcome
                    && profile.is_reusable(session.evaluation())
                {
                    let result = session_summary(&session, profile)?;
                    self.session = Some(session);
                    return Ok(result);
                }
                self.previous = Some(session.into_evaluation());
                outcome.map_err(map_eval)?;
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
                .with_options(EngineOptions::default().with_fixed_clock(true).with_max_trace_entries(0))
                .with_limits(limits)
                .with_boxed_environment(Box::new(environment))
                .build_profiled(&now_ms)
                .map_err(map_eval)?;
            let result = session_summary(&session, &profile)?;
            self.previous = None;
            if profile.is_reusable(session.evaluation()) {
                self.evaluation = None;
                self.session = Some(Box::new(session));
            } else {
                self.evaluation = Some(session.into_evaluation());
            }
            return Ok(result);
        }
        let mut evaluator = WorkbookEvaluator::new(workbook, &registry, &mut environment, limits);
        let (evaluation, profile) = if profiled {
            let (evaluation, profile) = evaluator.evaluate_profiled(&now_ms).map_err(map_eval)?;
            let count = profile.formulas;
            (
                evaluation,
                Some(profile_json(&profile, false, count, count)),
            )
        } else {
            (evaluator.evaluate_all().map_err(map_eval)?, None)
        };
        let result = summary(&evaluation, profile)?;
        self.previous = None;
        self.evaluation = Some(evaluation);
        Ok(result)
    }
}

fn map_eval(error: EvalError) -> WasmError {
    map_facade(teburu::FacadeError::Evaluation(error))
}

fn session_summary(
    session: &WorkbookSession<'_>,
    profile: &CalculationProfile,
) -> Result<JsonValue, WasmError> {
    let stats = session.last_stats();
    summary(
        session.evaluation(),
        Some(profile_json(
            profile,
            !stats.full,
            stats.dirty_cells,
            stats.evaluated_cells,
        )),
    )
}

fn summary(
    evaluation: &WorkbookEvaluation,
    profile: Option<JsonValue>,
) -> Result<JsonValue, WasmError> {
    let mut result = json!({
        "evaluatedCells": evaluation.len(),
        "spills": evaluation.spills.len(),
        "diagnostics": diagnostics_json(&evaluation.diagnostics)?,
    });
    if let Some(profile) = profile {
        result["profile"] = profile;
    }
    Ok(result)
}

fn profile_json(
    p: &CalculationProfile,
    incremental: bool,
    dirty: usize,
    evaluated: usize,
) -> JsonValue {
    json!({
        "incremental": incremental, "dirtyCells": dirty, "evaluatedFormulas": evaluated,
        "invalidationMs":p.invalidation_ms, "schedulingMs":p.scheduling_ms,
        "evaluationMs":p.evaluation_ms, "mergeMs":p.merge_ms,
        "formulas":p.formulas,"dependencies":p.dependencies,"passes":p.passes,
        "prepareMs":p.prepare_ms,"totalMs":p.total_ms,"functions":p.functions,
        "parseMs":p.parse_ms,"graphMs":p.graph_ms,"templateHits":p.template_hits,
        "lookupHits":p.lookup_hits,"lookupBuilds":p.lookup_builds,
        "lookupRefusals":p.lookup_refusals,"sumHits":p.sum_hits,
        "arrayCells":p.array_cells,"passStats":p.pass_stats,"exclusiveMs":p.exclusive_ms
    })
}
