use super::{
    CellAddr, CellInput, InputResponse, JsValue, JsonValue, RequestId, WasmError,
    WorkbookRuntimeHandle, capability_request_json, diagnostics_json, input_request_json,
    input_value_from_json, js_to_json, json, json_to_js, map_runtime, messages_to_json,
    outcome_to_json, parse_capability_results, parse_named_inputs, wasm_bindgen,
};

#[wasm_bindgen(js_class = "WorkbookRuntime")]
impl WorkbookRuntimeHandle {
    /// Sets one named input.
    #[wasm_bindgen(js_name = "setInput")]
    pub fn set_input(&mut self, name: &str, value: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let input = crate::util::input_value_from_js(value)?;
            let outcome = self
                .runtime
                .inner_mut()
                .set_input(name, input)
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Sets a batch of named inputs atomically (`{name: value}`).
    #[wasm_bindgen(js_name = "setInputs")]
    pub fn set_inputs(&mut self, inputs: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(inputs)?;
            let entries = parse_named_inputs(&json)?;
            let outcome = self
                .runtime
                .inner_mut()
                .set_inputs(entries)
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Sets a batch of direct cell inputs atomically (`[{sheet, cell, value}]`).
    #[wasm_bindgen(js_name = "setCellInputs")]
    pub fn set_cell_inputs(&mut self, inputs: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(inputs)?;
            let items = json.as_array().ok_or_else(|| {
                WasmError::invalid_argument(
                    "setCellInputs expects an array of {sheet, cell, value}",
                )
            })?;
            let mut parsed = Vec::with_capacity(items.len());
            for item in items {
                let object = item.as_object().ok_or_else(|| {
                    WasmError::invalid_argument("cell input entry must be an object")
                })?;
                let sheet = object
                    .get("sheet")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| WasmError::invalid_argument("cell input missing `sheet`"))?;
                let cell = object
                    .get("cell")
                    .and_then(JsonValue::as_str)
                    .ok_or_else(|| WasmError::invalid_argument("cell input missing `cell`"))?;
                let addr = CellAddr::parse_a1(cell).map_err(|error| {
                    WasmError::invalid_argument(format!("invalid cell address {cell:?}: {error}"))
                })?;
                let value = object
                    .get("value")
                    .ok_or_else(|| WasmError::invalid_argument("cell input missing `value`"))?;
                parsed.push(CellInput::new(sheet, addr, input_value_from_json(value)?));
            }
            let outcome = self
                .runtime
                .inner_mut()
                .set_cell_inputs(parsed)
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Sets one direct cell input.
    #[wasm_bindgen(js_name = "setCellInput")]
    pub fn set_cell_input(
        &mut self,
        sheet: &str,
        cell: &str,
        value: JsValue,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let addr = CellAddr::parse_a1(cell).map_err(|error| {
                WasmError::invalid_argument(format!("invalid cell address {cell:?}: {error}"))
            })?;
            let outcome = self
                .runtime
                .inner_mut()
                .set_cell_input(sheet, addr, crate::util::input_value_from_js(value)?)
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Applies manifest defaults for all inputs that declare one.
    #[wasm_bindgen(js_name = "applyInputDefaults")]
    pub fn apply_input_defaults(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .runtime
                .inner_mut()
                .apply_input_defaults()
                .map_err(map_runtime)?;
            Ok(json!({
                "applied": outcome.applied,
                "unchanged": outcome.unchanged,
                "workingRevision": outcome.working_revision.get(),
            }))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Reverts one named input to the base workbook value.
    #[wasm_bindgen(js_name = "revertInput")]
    pub fn revert_input(&mut self, name: &str) -> Result<bool, JsValue> {
        self.runtime
            .inner_mut()
            .revert_input(name)
            .map_err(|error| map_runtime(error).to_js())
    }

    /// Prefills an input response for workflows.
    #[wasm_bindgen(js_name = "prefillInput")]
    pub fn prefill_input(&mut self, key: &str, value: JsValue) -> Result<(), JsValue> {
        let result = (|| -> Result<(), WasmError> {
            self.runtime
                .inner_mut()
                .prefill_input(key, crate::util::input_value_from_js(value)?);
            Ok(())
        })();
        result.map_err(|error| error.to_js())
    }

    /// Prefills a capability result for workflows.
    #[wasm_bindgen(js_name = "prefillCapability")]
    pub fn prefill_capability(&mut self, key: &str, result: JsValue) -> Result<(), JsValue> {
        let parsed = (|| -> Result<(), WasmError> {
            let capability = crate::util::capability_result_from_js(result)?;
            self.runtime.inner_mut().prefill_capability(key, capability);
            Ok(())
        })();
        parsed.map_err(|error| error.to_js())
    }

    /// Returns pending input requests (`InputRequestDto[]`).
    #[wasm_bindgen(js_name = "pendingInputs")]
    pub fn pending_inputs(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut list = Vec::new();
            for request in self.runtime.pending_inputs() {
                list.push(input_request_json(request)?);
            }
            Ok(JsonValue::Array(list))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns pending form requests (input requests whose kind is `form`).
    #[wasm_bindgen(js_name = "pendingForms")]
    pub fn pending_forms(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut list = Vec::new();
            for request in self.runtime.pending_inputs() {
                if matches!(
                    request.spec.kind,
                    teburu::teburu_runtime::InputKind::Form { .. }
                ) {
                    list.push(input_request_json(request)?);
                }
            }
            Ok(JsonValue::Array(list))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns pending capability requests (`CapabilityRequestDto[]`).
    #[wasm_bindgen(js_name = "pendingCapabilities")]
    pub fn pending_capabilities(&self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let mut list = Vec::new();
            for request in self.runtime.pending_capabilities() {
                list.push(capability_request_json(request)?);
            }
            Ok(JsonValue::Array(list))
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Returns messages emitted during the current/last run
    /// (`MessageEventDto[]`).
    #[wasm_bindgen(js_name = "messages")]
    pub fn messages(&self) -> Result<JsValue, JsValue> {
        let result = messages_to_json(self.runtime.messages()).and_then(json_to_js);
        result.map_err(|error| error.to_js())
    }

    /// Returns session diagnostics (`DiagnosticDto[]`).
    #[wasm_bindgen(js_name = "sessionDiagnostics")]
    pub fn session_diagnostics(&self) -> Result<JsValue, JsValue> {
        diagnostics_json(self.runtime.session_diagnostics())
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }

    /// Starts a registered workflow run.
    #[wasm_bindgen(js_name = "runWorkflow")]
    pub fn run_workflow(&mut self, name: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .runtime
                .inner_mut()
                .run_workflow(name)
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies input responses (`[{id, value}]` or `{idOrName: value}`).
    #[wasm_bindgen(js_name = "provideInputs")]
    pub fn provide_inputs(&mut self, responses: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(responses)?;
            let parsed = self.parse_input_responses(&json)?;
            let outcome = self
                .runtime
                .inner_mut()
                .provide_inputs(parsed)
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies one input response.
    #[wasm_bindgen(js_name = "provideInput")]
    pub fn provide_input(&mut self, id: &str, value: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let parsed = crate::util::input_value_from_js(value)?;
            let outcome = self
                .runtime
                .inner_mut()
                .provide_input(InputResponse::new(id, parsed))
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies capability results (`[{id, result}]` or `{id: result}`).
    #[wasm_bindgen(js_name = "provideCapabilityResults")]
    pub fn provide_capability_results(&mut self, results: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(results)?;
            let pairs = parse_capability_results(&json)?;
            let outcome = self
                .runtime
                .inner_mut()
                .provide_capability_results(
                    pairs
                        .into_iter()
                        .map(|(id, result)| (RequestId::new(id), result)),
                )
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies one capability result.
    #[wasm_bindgen(js_name = "provideCapabilityResult")]
    pub fn provide_capability_result(
        &mut self,
        id: &str,
        result: JsValue,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let parsed = crate::util::capability_result_from_js(result)?;
            let outcome = self
                .runtime
                .inner_mut()
                .provide_capability_result(RequestId::new(id), parsed)
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Declines a pending input request.
    #[wasm_bindgen(js_name = "declineInput")]
    pub fn decline_input(&mut self, id: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .runtime
                .inner_mut()
                .decline_input(RequestId::new(id))
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Declines a pending capability request.
    #[wasm_bindgen(js_name = "declineCapability")]
    pub fn decline_capability(&mut self, id: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .runtime
                .inner_mut()
                .decline_capability(RequestId::new(id))
                .map_err(|error| self.map_host_runtime_err(error))?;
            self.check_host_error()?;
            outcome_to_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Cancels an active workflow run.
    #[wasm_bindgen(js_name = "cancel")]
    pub fn cancel(&mut self) -> Result<JsValue, JsValue> {
        self.cancel_json()
            .and_then(json_to_js)
            .map_err(|error| error.to_js())
    }
}

impl WorkbookRuntimeHandle {
    pub(super) fn cancel_json(&mut self) -> Result<JsonValue, WasmError> {
        self.clear_host_error();
        let outcome = self
            .runtime
            .inner_mut()
            .cancel_run()
            .map_err(|error| self.map_host_runtime_err(error))?;
        self.clear_host_error();
        outcome_to_json(&outcome)
    }
}
