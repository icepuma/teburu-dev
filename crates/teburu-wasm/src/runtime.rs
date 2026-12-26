//! `WorkbookRuntime` facade: binding manifests, typed inputs/outputs,
//! suspend/resume workflows, host callbacks, validation, diagnostics, and
//! session introspection.

mod callbacks;
mod conversion;
mod inputs;

use callbacks::{HostState, JsHostProvider, JsWorkflow};
use conversion::{
    error_analysis_dto, error_explanation_dto, host_callback, messages_to_json, outcome_to_json,
    outputs_to_json, parse_capability_results, parse_named_inputs,
};

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::Serialize;
use serde_json::{Map, Value as JsonValue, json};
use teburu::bundle::{import_bundle_json, import_bundle_zip_bytes};
use teburu::runtime::Runtime;
use teburu::teburu_core::address::CellAddr;
use teburu::teburu_core::document::WorkbookDocument;
use teburu::teburu_runtime::{
    CapabilityResult, CellInput, InputResponse, InputValue, MessageEvent, OutputValue, RequestId,
    RunOutcome, RuntimeError, SessionState, WorkbookRuntime,
};
use teburu::teburu_wire::runtime::{
    InputResponseDto, InputSpecDto, SessionExportDto, SessionSnapshotDto, SessionSummaryDto,
    ValidationReportDto,
};
use teburu::workbook::ImportedWorkbook;
use wasm_bindgen::prelude::*;
use wasm_bindgen::{JsCast, JsValue};

use crate::error::{WasmError, map_bundle, map_facade, map_runtime_error, map_runtime_wire};
use crate::util::{
    capability_request_json, capability_result_from_json, diagnostics_json, diagnostics_to_js,
    input_request_json, input_value_from_json, js_to_json, js_value_to_string, json_to_js,
    manifest_dto, manifest_from_js, message_event_json, output_value_json,
    parse_capability_result_pair, parse_runtime_options_and_environment, parse_validation_options,
    strip_property, to_js_serializable,
};
use crate::workbook::{EdgeView, NodeView};

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a map_err adapter over owned error values"
)]
fn map_runtime(error: RuntimeError) -> WasmError {
    map_runtime_error(&error, error.to_string())
}

/// JS `WorkbookRuntime` handle.
#[wasm_bindgen(js_name = "WorkbookRuntime")]
pub struct WorkbookRuntimeHandle {
    runtime: Runtime,
    host_state: Option<Rc<RefCell<HostState>>>,
}

impl std::fmt::Debug for WorkbookRuntimeHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkbookRuntimeHandle")
            .field("state", &self.runtime.session_state().as_str())
            .finish()
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeGraphView<'a> {
    nodes: Vec<NodeView<'a>>,
    edges: Vec<EdgeView<'a>>,
    node_count: usize,
    edge_count: usize,
}

#[wasm_bindgen(js_class = "WorkbookRuntime")]
impl WorkbookRuntimeHandle {
    /// Creates a runtime from workbook bytes, a binding manifest, and options.
    #[wasm_bindgen(js_name = "fromBytes")]
    pub fn from_bytes(
        bytes: &[u8],
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<WorkbookRuntimeHandle, JsValue> {
        Self::from_bytes_internal(bytes, manifest, options).map_err(|error| error.to_js())
    }

    /// Creates a runtime from a canonical single-file JSON bundle.
    #[wasm_bindgen(js_name = "fromBundleJson")]
    pub fn from_bundle_json(
        json: &str,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<WorkbookRuntimeHandle, JsValue> {
        Self::from_bundle_json_internal(json, manifest, options).map_err(|error| error.to_js())
    }

    /// Creates a runtime from a deterministic ZIP bundle.
    #[wasm_bindgen(js_name = "fromBundleZip")]
    pub fn from_bundle_zip(
        bytes: &[u8],
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<WorkbookRuntimeHandle, JsValue> {
        Self::from_bundle_zip_internal(bytes, manifest, options).map_err(|error| error.to_js())
    }

    /// Creates a runtime from bundle bytes in `"json"` or `"zip"` format.
    #[wasm_bindgen(js_name = "fromBundleBytes")]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "wasm-bindgen export accepts Option<String> for a JS optional string"
    )]
    pub fn from_bundle_bytes(
        bytes: &[u8],
        format: Option<String>,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<WorkbookRuntimeHandle, JsValue> {
        let result = match format.as_deref().unwrap_or("json") {
            "json" => std::str::from_utf8(bytes)
                .map_err(|error| {
                    WasmError::invalid_argument(format!("bundle JSON is not UTF-8: {error}"))
                })
                .and_then(|text| Self::from_bundle_json_internal(text, manifest, options)),
            "zip" | "zip_container" => Self::from_bundle_zip_internal(bytes, manifest, options),
            other => Err(WasmError::invalid_argument(format!(
                "unknown bundle format {other:?}; expected \"json\" or \"zip\""
            ))),
        };
        result.map_err(|error| error.to_js())
    }

    /// Registers a JS workflow callback under `name`.
    ///
    /// `declaredInputs` is an array of `InputSpecDto` objects (may be empty).
    /// `stepFn` receives `{inputs, capabilities, declined}` and returns
    /// `{kind: "suspend"|"completed"|"failed", inputs?, capabilities?,
    /// messages?, outputs?, code?, message?}`.
    #[wasm_bindgen(js_name = "registerWorkflow")]
    pub fn register_workflow(
        &mut self,
        name: &str,
        declared_inputs: JsValue,
        step_fn: JsValue,
    ) -> Result<(), JsValue> {
        let result = (|| -> Result<(), WasmError> {
            let step_function: js_sys::Function = step_fn.dyn_into().map_err(|_| {
                WasmError::invalid_argument("registerWorkflow expects a step callback function")
            })?;
            let declared_json = if declared_inputs.is_null() || declared_inputs.is_undefined() {
                JsonValue::Array(Vec::new())
            } else {
                js_to_json(declared_inputs)?
            };
            let declared_values = declared_json.as_array().ok_or_else(|| {
                WasmError::invalid_argument(
                    "declaredInputs must be an array of InputSpecDto objects",
                )
            })?;
            let mut specs = Vec::with_capacity(declared_values.len());
            for value in declared_values {
                let dto: InputSpecDto = serde_json::from_value(value.clone()).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid workflow InputSpecDto: {error}"))
                })?;
                specs.push(dto.to_spec().map_err(|error| {
                    WasmError::invalid_argument(format!("invalid workflow InputSpecDto: {error}"))
                })?);
            }
            let callback = step_function.clone();
            self.runtime
                .inner_mut()
                .register_workflow(name, specs, move || {
                    Box::new(JsWorkflow::new(callback.clone()))
                })
                .map_err(map_runtime)?;
            Ok(())
        })();
        result.map_err(|error| error.to_js())
    }

    /// Lists registered workflow names.
    #[wasm_bindgen(js_name = "workflows")]
    pub fn workflows(&self) -> Result<JsValue, JsValue> {
        let names: Vec<String> = self
            .runtime
            .inner()
            .workflows()
            .into_iter()
            .map(ToOwned::to_owned)
            .collect();
        to_js_serializable(&names).map_err(|error| error.to_js())
    }

    /// Returns the current session state string (`ready`, `input_required`,
    /// `capability_required`, `completed`, `failed`).
    #[wasm_bindgen(js_name = "sessionState")]
    pub fn session_state(&self) -> String {
        self.runtime.session_state().as_str().to_owned()
    }

    /// Returns the canonical binding manifest JSON string.
    #[wasm_bindgen(js_name = "manifestJson")]
    pub fn manifest_json(&self) -> Result<String, JsValue> {
        teburu::runtime::manifest_to_json(self.runtime.manifest())
            .map_err(|error| map_facade(error).to_js())
    }

    /// Returns the binding manifest as a `BindingManifestDto` JS object.
    #[wasm_bindgen(js_name = "manifest")]
    pub fn manifest_js(&self) -> Result<JsValue, JsValue> {
        manifest_dto(self.runtime.manifest())
            .and_then(|dto| to_js_serializable(&dto))
            .map_err(|error| error.to_js())
    }

    /// Returns manifest/target validation diagnostics.
    #[wasm_bindgen(js_name = "manifestDiagnostics")]
    pub fn manifest_diagnostics(&self) -> Result<JsValue, JsValue> {
        diagnostics_to_js(self.runtime.inner().manifest_diagnostics())
            .map_err(|error| error.to_js())
    }

    /// Returns the workbook 1900/1904 date system string.
    #[wasm_bindgen(js_name = "dateSystem")]
    pub fn date_system(&self) -> String {
        match self.runtime.inner().date_system() {
            teburu::teburu_core::date::DateSystem::Date1900 => "1900".to_owned(),
            teburu::teburu_core::date::DateSystem::Date1904 => "1904".to_owned(),
        }
    }

    /// Runs one deterministic recalculation (`run()` alias of
    /// `recalculate()`).
    #[wasm_bindgen(js_name = "run")]
    pub fn run(&mut self) -> Result<JsValue, JsValue> {
        self.recalculate()
    }

    /// Recalculates and returns a compact summary.
    #[wasm_bindgen(js_name = "recalculate")]
    pub fn recalculate(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let summary = self
                .runtime
                .recalculate()
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            let diagnostics = diagnostics_json(&summary.diagnostics)?;
            let outputs = self.runtime.read_outputs().map_err(map_runtime)?;
            let outputs = outputs_to_json(&outputs)?;
            Ok(json!({
                "evaluated": summary.evaluated,
                "changed": summary.changed,
                "errorCells": summary.error_cells,
                "state": self.runtime.session_state().as_str(),
                "generation": summary.generation,
                "workingRevision": summary.working_revision.get(),
                "outputs": outputs,
                "diagnostics": diagnostics,
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Reads one fresh typed output as an `OutputValueDto` object.
    #[wasm_bindgen(js_name = "output")]
    pub fn output(&self, name: &str) -> Result<JsValue, JsValue> {
        self.read_output(name)
    }

    /// Reads one fresh typed output (`OutputValueDto`).
    #[wasm_bindgen(js_name = "readOutput")]
    pub fn read_output(&self, name: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let value = self.runtime.read_output(name).map_err(map_runtime)?;
            output_value_json(&value)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Reads all fresh typed outputs (`Record<string, OutputValueDto>`).
    #[wasm_bindgen(js_name = "readOutputs")]
    pub fn read_outputs(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outputs = self.runtime.read_outputs().map_err(map_runtime)?;
            outputs_to_json(&outputs)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns freshness metadata for an output.
    #[wasm_bindgen(js_name = "outputMetadata")]
    pub fn output_metadata(&self, name: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let metadata = self.runtime.output_metadata(name).map_err(map_runtime)?;
            Ok(json!({
                "fresh": metadata.fresh,
                "recalcGeneration": metadata.recalc_generation,
                "workingRevision": metadata.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns named workflow outputs.
    #[wasm_bindgen(js_name = "workflowOutputs")]
    pub fn workflow_outputs(&self) -> Result<JsValue, JsValue> {
        let result = outputs_to_json(self.runtime.workflow_outputs()).and_then(json_to_js);
        result.map_err(|error| error.to_js())
    }

    /// Resets all inputs/overlays/results/pending requests to the base
    /// workbook.
    #[wasm_bindgen(js_name = "reset")]
    pub fn reset(&mut self) {
        self.clear_host_error();
        self.runtime.reset();
    }

    /// Runs validation (`{mode?: "full"|"static", policy?: "strict"|"lenient",
    /// lints?: "recommended"|"none"}`) and returns a `ValidationReportDto`.
    #[wasm_bindgen(js_name = "validate")]
    pub fn validate(&mut self, options: Option<JsValue>) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsValue, WasmError> {
            let options = parse_validation_options(options)?;
            let report = self
                .runtime
                .inner_mut()
                .validate_with(options)
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            let dto = ValidationReportDto::from_report(&report).map_err(map_runtime_wire)?;
            to_js_serializable(&dto)
        })();
        result.map_err(|error| error.to_js())
    }

    /// Explains an error-valued cell from the last recalculation, or returns
    /// `null`.
    #[wasm_bindgen(js_name = "explainError")]
    pub fn explain_error(&self, sheet: &str, cell: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsValue, WasmError> {
            let addr = CellAddr::parse_a1(cell).map_err(|error| {
                WasmError::invalid_argument(format!("invalid cell address {cell:?}: {error}"))
            })?;
            match self.runtime.inner().explain_error(sheet, addr) {
                Some(explanation) => to_js_serializable(&error_explanation_dto(&explanation)),
                None => Ok(JsValue::NULL),
            }
        })();
        result.map_err(|error| error.to_js())
    }

    /// Explains an error-valued output from the last recalculation, or returns
    /// `null`.
    #[wasm_bindgen(js_name = "explainOutput")]
    pub fn explain_output(&self, output: &str) -> Result<JsValue, JsValue> {
        let result = match self.runtime.inner().explain_output(output) {
            Some(explanation) => to_js_serializable(&error_explanation_dto(&explanation)),
            None => Ok(JsValue::NULL),
        };
        result.map_err(|error| error.to_js())
    }

    /// Returns cached post-calc error analysis, or `null`.
    #[wasm_bindgen(js_name = "errorAnalysis")]
    pub fn error_analysis(&self) -> Result<JsValue, JsValue> {
        let result = match self.runtime.inner().error_analysis() {
            Some(analysis) => error_analysis_dto(analysis).and_then(|dto| to_js_serializable(&dto)),
            None => Ok(JsValue::NULL),
        };
        result.map_err(|error| error.to_js())
    }

    /// Maps each input binding name to the output bindings it can affect.
    #[wasm_bindgen(js_name = "inputToOutputDependencies")]
    pub fn input_to_output_dependencies(&self) -> Result<JsValue, JsValue> {
        to_js_serializable(&self.runtime.inner().input_to_output_dependencies())
            .map_err(|error| error.to_js())
    }

    /// Output binding names affected by an input.
    #[wasm_bindgen(js_name = "outputsAffectedByInput")]
    pub fn outputs_affected_by_input(&self, input: &str) -> Result<JsValue, JsValue> {
        let outputs = self.runtime.inner().outputs_affected_by_input(input);
        to_js_serializable(&outputs).map_err(|error| error.to_js())
    }

    /// Maps error cell keys to affected output binding names.
    #[wasm_bindgen(js_name = "errorToAffectedOutputs")]
    pub fn error_to_affected_outputs(&self) -> Result<JsValue, JsValue> {
        to_js_serializable(&self.runtime.inner().error_to_affected_outputs())
            .map_err(|error| error.to_js())
    }

    /// Returns the runtime's projected property graph snapshot.
    #[wasm_bindgen(js_name = "graph")]
    pub fn graph(&self) -> Result<JsValue, JsValue> {
        let graph = self.runtime.inner().graph();
        let view = RuntimeGraphView {
            nodes: graph.nodes().iter().map(NodeView).collect(),
            edges: graph.edges().iter().map(EdgeView).collect(),
            node_count: graph.node_count(),
            edge_count: graph.edge_count(),
        };
        to_js_serializable(&view).map_err(|error| error.to_js())
    }

    /// Captures a reproducible `SessionSnapshotDto` object.
    #[wasm_bindgen(js_name = "snapshot")]
    pub fn snapshot(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsValue, WasmError> {
            let dto =
                SessionSnapshotDto::capture(self.runtime.inner()).map_err(map_runtime_wire)?;
            to_js_serializable(&dto)
        })();
        result.map_err(|error| error.to_js())
    }

    /// Captures a reproducible snapshot as canonical JSON.
    #[wasm_bindgen(js_name = "snapshotJson")]
    pub fn snapshot_json(&self) -> Result<String, JsValue> {
        self.runtime
            .snapshot_json()
            .map_err(|error| map_facade(error).to_js())
    }

    /// Exports a `SessionExportDto` object.
    #[wasm_bindgen(js_name = "exportSession")]
    pub fn export_session(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsValue, WasmError> {
            let export = self.runtime.inner().export_session().map_err(map_runtime)?;
            let dto = SessionExportDto::from_export(&export).map_err(map_runtime_wire)?;
            to_js_serializable(&dto)
        })();
        result.map_err(|error| error.to_js())
    }

    /// Exports the session as canonical JSON.
    #[wasm_bindgen(js_name = "exportSessionJson")]
    pub fn export_session_json(&self) -> Result<String, JsValue> {
        self.runtime
            .export_session_json()
            .map_err(|error| map_facade(error).to_js())
    }

    /// Returns a compact `SessionSummaryDto` object.
    #[wasm_bindgen(js_name = "summary")]
    pub fn summary(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsValue, WasmError> {
            let dto = SessionSummaryDto::capture(self.runtime.inner()).map_err(map_runtime_wire)?;
            to_js_serializable(&dto)
        })();
        result.map_err(|error| error.to_js())
    }

    /// Returns the summary as canonical JSON.
    #[wasm_bindgen(js_name = "summaryJson")]
    pub fn summary_json(&self) -> Result<String, JsValue> {
        self.runtime
            .summary_json()
            .map_err(|error| map_facade(error).to_js())
    }
}

impl WorkbookRuntimeHandle {
    fn from_bytes_internal(
        bytes: &[u8],
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let manifest = manifest_from_js(manifest)?;
        let (options_json, host_js) = strip_property(options, "hostProvider")?;
        let (runtime_options, environment) = parse_runtime_options_and_environment(options_json)?;
        let imported = ImportedWorkbook::from_bytes_with_limits(bytes, &runtime_options.limits)
            .map_err(map_facade)?;
        let document = imported.into_document();
        Self::build(document, manifest, runtime_options, environment, host_js)
    }

    fn from_bundle_json_internal(
        json: &str,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let restored = import_bundle_json(json).map_err(map_facade)?;
        Self::from_restored(restored, manifest, options)
    }

    fn from_bundle_zip_internal(
        bytes: &[u8],
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let restored = import_bundle_zip_bytes(bytes).map_err(map_facade)?;
        Self::from_restored(restored, manifest, options)
    }

    fn from_restored(
        restored: teburu::RestoredBundle,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        teburu::bundle::verify_restored_bundle_blobs(&restored).map_err(map_facade)?;
        restored.require_emittable().map_err(map_bundle)?;
        let document = restored.into_document().map_err(map_bundle)?;
        Self::build_from_document(document, manifest, options)
    }

    pub(crate) fn from_document_clone(
        document: WorkbookDocument,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, JsValue> {
        Self::build_from_document(document, manifest, options).map_err(|error| error.to_js())
    }

    fn build_from_document(
        document: WorkbookDocument,
        manifest: JsValue,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let manifest = manifest_from_js(manifest)?;
        let (options_json, host_js) = strip_property(options, "hostProvider")?;
        let (runtime_options, environment) = parse_runtime_options_and_environment(options_json)?;
        Self::build(document, manifest, runtime_options, environment, host_js)
    }

    fn build(
        document: WorkbookDocument,
        manifest: teburu::teburu_runtime::BindingManifest,
        options: teburu::teburu_runtime::RuntimeOptions,
        environment: teburu::teburu_calc::MockEnvironment,
        host_js: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let mut runtime =
            WorkbookRuntime::with_environment(document, manifest, options, Box::new(environment))
                .map_err(map_runtime)?;
        let mut host_state = None;
        if let Some(host_js) = host_js {
            let input_callback = host_callback(&host_js, "onInput")?;
            let capability_callback = host_callback(&host_js, "onCapability")?;
            let provider = JsHostProvider::new(input_callback, capability_callback);
            host_state = Some(Rc::clone(&provider.state));
            runtime.set_host_provider(Box::new(provider));
        }
        Ok(Self {
            runtime: Runtime::from_runtime(runtime),
            host_state,
        })
    }

    fn clear_host_error(&self) {
        if let Some(state) = &self.host_state {
            state.borrow_mut().error = None;
        }
    }

    fn map_host_runtime_err(&self, error: RuntimeError) -> WasmError {
        let callback_error = self
            .host_state
            .as_ref()
            .and_then(|state| state.borrow_mut().error.take());
        callback_error.unwrap_or_else(|| map_runtime(error))
    }

    fn check_host_error(&self) -> Result<(), WasmError> {
        let Some(state) = &self.host_state else {
            return Ok(());
        };
        let error = state.borrow_mut().error.take();
        match error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn parse_input_responses(&self, json: &JsonValue) -> Result<Vec<InputResponse>, WasmError> {
        let mut responses = Vec::new();
        match json {
            JsonValue::Array(items) => {
                for item in items {
                    let object = item.as_object().ok_or_else(|| {
                        WasmError::invalid_argument("input response entry must be an object")
                    })?;
                    let id = object
                        .get("id")
                        .and_then(JsonValue::as_str)
                        .ok_or_else(|| {
                            WasmError::invalid_argument("input response entry missing `id`")
                        })?
                        .to_owned();
                    let value = object.get("value").ok_or_else(|| {
                        WasmError::invalid_argument("input response entry missing `value`")
                    })?;
                    responses.push(InputResponse::new(id, input_value_from_json(value)?));
                }
            }
            JsonValue::Object(map) => {
                for (key, value) in map {
                    let id = self.resolve_pending_input_id(key);
                    responses.push(InputResponse::new(id, input_value_from_json(value)?));
                }
            }
            _ => {
                return Err(WasmError::invalid_argument(
                    "provideInputs expects an array or object of responses",
                ));
            }
        }
        Ok(responses)
    }

    fn resolve_pending_input_id(&self, key: &str) -> String {
        self.runtime
            .pending_inputs()
            .iter()
            .find(|request| request.id.as_str() == key || request.spec.name == key)
            .map_or_else(|| key.to_owned(), |request| request.id.as_str().to_owned())
    }
}

#[cfg(test)]
mod tests;
