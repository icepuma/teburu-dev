//! Keep the calculation session local to one open workbook. A pending edit
//! makes its previous results unavailable until calculation succeeds.

use super::{WorkbookHandle, now_ms};
use crate::error::{WasmError, map_facade};
use crate::util::{diagnostics_json, js_to_json, json_to_js, mock_environment_from_json};
use serde_json::{Value as JsonValue, json};
use teburu::teburu_calc::{
    CalculationProfile, DIAG_DYNAMIC_PASS_LIMIT, DIAG_STABILIZATION_LIMIT, EngineOptions,
    EvalError, WorkbookEvaluation, WorkbookEvaluator, WorkbookSession, WorkbookSessionBuilder,
};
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

    pub(super) fn calculate(
        &mut self,
        options: Option<JsValue>,
        profiled: bool,
    ) -> Result<JsValue, JsValue> {
        self.calculate_json(options, profiled)
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    fn calculate_json(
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

        // Take ownership before evaluating. A failure must discard partial changes.
        if let Some(mut session) = self.session.take()
            && incremental
            && !session.pending_edits_is_empty()
        {
            let profile = session.recalculate_profiled(&now_ms).map_err(map_eval)?;
            if reusable(&session, &profile) {
                let result = session_summary(&session, &profile)?;
                self.session = Some(session);
                return Ok(result);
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
