//! Keep the calculation session local to one open workbook. A pending edit
//! makes its previous results out of date until calculation succeeds. Cell reads
//! still show them, except for edited cells.

use super::{WorkbookHandle, cell_output, find_sheet, now_ms, parse_cell_addr};
use crate::error::{WasmError, map_facade};
use crate::util::{diagnostics_json, js_to_json, json_to_js, mock_environment_from_json};
use serde_json::{Value as JsonValue, json};
use teburu::teburu_calc::{
    CalculationProfile, CellKey, DIAG_DYNAMIC_PASS_LIMIT, DIAG_STABILIZATION_LIMIT, EngineOptions,
    EvalError, WorkbookEvaluation, WorkbookEvaluator, WorkbookSession, WorkbookSessionBuilder,
};
use teburu::teburu_core::address::{CellAddr, RangeRef};
use wasm_bindgen::JsValue;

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
                cell.formula().map(teburu::teburu_core::Formula::raw_text),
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
        if let Some(mut session) = self.session.take() {
            if incremental && !session.pending_edits_is_empty() {
                let outcome = session.recalculate_profiled(&now_ms);
                if let Ok(profile) = &outcome
                    && reusable(&session, profile)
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
            if reusable(&session, &profile) {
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

// A fresh calculation resets the deterministic random stream and discovers
// spill obstructions and incomplete dynamic dependency sets from scratch.
fn reusable(session: &WorkbookSession<'_>, profile: &CalculationProfile) -> bool {
    session.evaluation().spills.is_empty()
        && !session.evaluation().diagnostics.iter().any(|d| {
            matches!(
                d.code.as_str(),
                DIAG_DYNAMIC_PASS_LIMIT | DIAG_STABILIZATION_LIMIT
            )
        })
        && !["RAND", "RANDARRAY", "RANDBETWEEN"]
            .iter()
            .any(|name| profile.functions.contains_key(*name))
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
