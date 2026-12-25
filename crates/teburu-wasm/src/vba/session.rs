use super::{
    ExecutionEvent, ExecutionLimits, InteractionReply, Interpreter, JsValue, JsonValue, Program,
    Rc, RefCell, Value, VbaBridgeHost, VbaProjectHandle, VbaSession, VbaSessionHandle,
    VbaSessionOptions, WasmError, WorkbookEvent, build_sandbox_host, execution_event_json,
    execution_report_json, extract_callback_options, file_effect_kind, js_to_json, json,
    json_to_js, map_facade, map_session_error, outcome_json, parse_project_forms,
    pending_interaction_json, vba_args_from_js, vba_capability_result_from_json, vba_state_name,
    wasm_bindgen, workbook_event_from_js,
};

#[wasm_bindgen(js_class = "VbaSession")]
impl VbaSessionHandle {
    /// Starts a macro procedure (`runMacro`/`invoke`).
    #[wasm_bindgen(js_name = "runMacro")]
    pub fn run_macro(
        &mut self,
        procedure: &str,
        args: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let parsed_args = vba_args_from_js(args)?;
            self.start_with_args(procedure, &parsed_args)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Alias of `runMacro`.
    pub fn invoke(&mut self, procedure: &str, args: Option<JsValue>) -> Result<JsValue, JsValue> {
        self.run_macro(procedure, args)
    }

    /// Alias of `runMacro`.
    pub fn start(&mut self, procedure: &str, args: Option<JsValue>) -> Result<JsValue, JsValue> {
        self.run_macro(procedure, args)
    }

    /// Triggers an explicit workbook/sheet/application/custom event.
    #[wasm_bindgen(js_name = "triggerEvent")]
    pub fn trigger_event(
        &mut self,
        event: JsValue,
        args: Option<JsValue>,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let parsed = workbook_event_from_js(event)?;
            let parsed_args = vba_args_from_js(args)?;
            self.start_event_with_args(&parsed, &parsed_args)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Resumes the session with a generic typed reply:
    /// `{kind:"input", value}` | `{kind:"message", button}` |
    /// `{kind:"capability", result}` | `{kind:"cancelled"}` |
    /// `{kind:"denied", code?, detail?}` | `{kind:"timeout", detail?}`.
    pub fn resume(&mut self, reply: JsValue) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(reply)?;
            let object = json.as_object().ok_or_else(|| {
                WasmError::invalid_argument("resume expects a reply object with `kind`")
            })?;
            let kind = object
                .get("kind")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| WasmError::invalid_argument("reply object missing string `kind`"))?;
            let reply = match kind {
                "input" => InteractionReply::Input(
                    object
                        .get("value")
                        .and_then(JsonValue::as_str)
                        .ok_or_else(|| {
                            WasmError::invalid_argument("input reply needs string `value`")
                        })?
                        .to_owned(),
                ),
                "message" => {
                    let button = object
                        .get("button")
                        .and_then(JsonValue::as_u64)
                        .and_then(|value| u32::try_from(value).ok())
                        .ok_or_else(|| {
                            WasmError::invalid_argument("message reply needs integer `button`")
                        })?;
                    InteractionReply::Message(button)
                }
                "capability" => {
                    let result = object.get("result").ok_or_else(|| {
                        WasmError::invalid_argument("capability reply needs `result`")
                    })?;
                    InteractionReply::Capability(vba_capability_result_from_json(result)?)
                }
                "cancelled" | "cancel" => InteractionReply::Cancelled,
                "denied" => InteractionReply::Denied {
                    code: object
                        .get("code")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("vba.capability.declined")
                        .to_owned(),
                    detail: object
                        .get("detail")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("request declined by host")
                        .to_owned(),
                },
                "timeout" => InteractionReply::Timeout {
                    detail: object
                        .get("detail")
                        .and_then(JsonValue::as_str)
                        .unwrap_or("host interaction timed out")
                        .to_owned(),
                },
                other => {
                    return Err(WasmError::invalid_argument(format!(
                        "unknown reply kind {other:?}"
                    )));
                }
            };
            let outcome = self
                .session
                .resume(reply)
                .map_err(|error| self.map_callback_session_err(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies an `InputBox` response for the pending input request id.
    #[wasm_bindgen(js_name = "provideInput")]
    pub fn provide_input(&mut self, request_id: &str, value: &str) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .provide_input(request_id, value)
                .map_err(|error| self.map_callback_session_err(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies a `MsgBox` button response for the pending message request id.
    #[wasm_bindgen(js_name = "provideMessage")]
    pub fn provide_message(&mut self, request_id: &str, button: u32) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .provide_message(request_id, button)
                .map_err(|error| self.map_callback_session_err(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Supplies a typed capability result for the pending request id.
    #[wasm_bindgen(js_name = "provideCapability")]
    pub fn provide_capability(
        &mut self,
        request_id: &str,
        result: JsValue,
    ) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let json = js_to_json(result)?;
            let capability = vba_capability_result_from_json(&json)?;
            let outcome = self
                .session
                .provide_capability(request_id, capability)
                .map_err(|error| self.map_callback_session_err(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Declines the pending interaction with a typed denial.
    pub fn decline(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .decline()
                .map_err(|error| self.map_callback_session_err(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Cancels the pending interaction deterministically.
    #[wasm_bindgen(js_name = "cancelPending")]
    pub fn cancel_pending(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .cancel_pending()
                .map_err(|error| self.map_callback_session_err(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Resolves the pending interaction with a typed timeout.
    pub fn timeout(&mut self) -> Result<JsValue, JsValue> {
        let result = (|| -> Result<JsonValue, WasmError> {
            let outcome = self
                .session
                .timeout()
                .map_err(|error| self.map_callback_session_err(&error))?;
            self.check_callback_error()?;
            outcome_json(&outcome)
        })();
        result.and_then(json_to_js).map_err(|error| error.to_js())
    }

    /// Cancels the active execution and discards pending state.
    pub fn cancel(&mut self) {
        self.clear_callback_error();
        self.session.cancel();
    }

    /// Resets the session to the interpreter baseline.
    pub fn reset(&mut self) {
        self.clear_callback_error();
        self.session.reset();
    }

    /// Returns the session state name.
    pub fn state(&self) -> String {
        vba_state_name(self.session.state()).to_owned()
    }

    /// Returns the pending interaction object, or `null`.
    pub fn pending(&self) -> Result<JsValue, JsValue> {
        let value = self
            .session
            .pending()
            .map_or(JsonValue::Null, pending_interaction_json);
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns the current execution report (state, result, error, fuel,
    /// events, messages, effects, pending).
    pub fn report(&self) -> Result<JsValue, JsValue> {
        let value = execution_report_json(self.session.report());
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns execution events.
    pub fn events(&self) -> Result<JsValue, JsValue> {
        let value = JsonValue::Array(
            self.session
                .report()
                .events
                .iter()
                .map(execution_event_json)
                .collect(),
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns message/prompt/form events from the current report.
    pub fn messages(&self) -> Result<JsValue, JsValue> {
        let value = JsonValue::Array(
            self.session
                .report()
                .events
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        ExecutionEvent::Message { .. }
                            | ExecutionEvent::Prompt { .. }
                            | ExecutionEvent::FormShown { .. }
                            | ExecutionEvent::FormResult { .. }
                    )
                })
                .map(execution_event_json)
                .collect(),
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns VFS file effects from the current report.
    #[wasm_bindgen(js_name = "fileEffects")]
    pub fn file_effects(&self) -> Result<JsValue, JsValue> {
        let value = JsonValue::Array(
            self.session
                .report()
                .file_effects()
                .into_iter()
                .map(|effect| {
                    json!({
                        "kind": file_effect_kind(effect.kind),
                        "path": effect.path,
                        "source": effect.source,
                        "bytes": effect.bytes,
                    })
                })
                .collect(),
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns network effects from the current report.
    #[wasm_bindgen(js_name = "networkEffects")]
    pub fn network_effects(&self) -> Result<JsValue, JsValue> {
        let value = JsonValue::Array(
            self.session
                .report()
                .network_effects()
                .into_iter()
                .map(|effect| {
                    json!({
                        "method": effect.method,
                        "url": effect.url,
                        "finalUrl": effect.final_url,
                        "status": effect.status,
                        "requestBytes": effect.request_bytes,
                        "responseBytes": effect.response_bytes,
                        "redirects": effect.redirects,
                    })
                })
                .collect(),
        );
        json_to_js(value).map_err(|error| error.to_js())
    }

    /// Returns fuel/steps consumed across the execution.
    #[wasm_bindgen(js_name = "stepsUsed")]
    pub fn steps_used(&self) -> f64 {
        self.session.report().steps as f64
    }

    /// Returns the number of journaled resume transitions.
    #[wasm_bindgen(js_name = "journalLen")]
    pub fn journal_len(&self) -> usize {
        self.session.journal_len()
    }

    /// Enables/disables explicit event dispatch (`Application.EnableEvents`).
    #[wasm_bindgen(js_name = "setEventsEnabled")]
    pub fn set_events_enabled(&mut self, enabled: bool) {
        self.session
            .interpreter_mut()
            .object_model_mut()
            .set_events_enabled(enabled);
    }

    /// Returns whether event dispatch is enabled.
    #[wasm_bindgen(js_name = "eventsEnabled")]
    pub fn events_enabled(&self) -> bool {
        self.session.interpreter().object_model().events_enabled()
    }
}

impl VbaSessionHandle {
    pub(super) fn from_project_handle(
        handle: &VbaProjectHandle,
        options: Option<JsValue>,
    ) -> Result<Self, WasmError> {
        let (options_json, callbacks_js) = extract_callback_options(options)?;
        let options: VbaSessionOptions = match options_json {
            Some(json) => serde_json::from_value(json).map_err(|error| {
                WasmError::invalid_argument(format!("invalid VBA session options: {error}"))
            })?,
            None => VbaSessionOptions::default(),
        };
        if let Some(password) = options.password.as_deref() {
            handle
                .project
                .ensure_executable_with_password(Some(password))
                .map_err(|error| map_facade(teburu::FacadeError::Vba(error)))?;
        } else {
            handle
                .project
                .ensure_executable()
                .map_err(|error| map_facade(teburu::FacadeError::Vba(error)))?;
        }
        let program = match Program::from_project(
            &handle.project,
            &teburu::teburu_vba::ParserLimits::default(),
        ) {
            Ok(program) => program,
            Err(error) => {
                return Err(map_facade(teburu::FacadeError::VbaParse(error)));
            }
        };
        let mut limits = ExecutionLimits::default();
        if let Some(overrides) = &options.limits {
            overrides.apply(&mut limits);
        }
        let base_host = build_sandbox_host(options.host.as_ref())?;
        let callbacks = Rc::new(RefCell::new(callbacks_js));
        let bridge = VbaBridgeHost {
            base: base_host,
            callbacks: Rc::clone(&callbacks),
        };
        let mut interpreter = Interpreter::with_host(program, limits, Box::new(bridge));
        if options.enable_object_model.unwrap_or(true) {
            interpreter.enable_object_model();
        }
        if options.enable_default_factories.unwrap_or(true) {
            interpreter.enable_default_object_factories();
        }
        interpreter
            .object_model_mut()
            .set_events_enabled(options.init_events_enabled.unwrap_or(true));
        if let Ok(forms) = parse_project_forms(&handle.project) {
            interpreter.set_forms(forms);
        }
        let mut session = VbaSession::new(interpreter);
        if let Some(max_resumes) = options.max_resumes {
            session = session.with_max_resumes(max_resumes);
        }
        if options.event_max_depth.is_some() || options.event_max_handlers.is_some() {
            let mut event_limits = teburu::teburu_vba::EventLimits::default();
            if let Some(depth) = options.event_max_depth {
                event_limits.max_depth = depth;
            }
            if let Some(handlers) = options.event_max_handlers {
                event_limits.max_handlers = handlers;
            }
            session.interpreter_mut().set_event_limits(event_limits);
        }
        Ok(Self { session, callbacks })
    }

    pub(super) fn start_with_args(
        &mut self,
        procedure: &str,
        args: &[Value],
    ) -> Result<JsonValue, WasmError> {
        let outcome = self.session.start(procedure, args);
        self.check_callback_error()?;
        outcome_json(&outcome)
    }

    pub(super) fn start_event_with_args(
        &mut self,
        event: &WorkbookEvent,
        args: &[Value],
    ) -> Result<JsonValue, WasmError> {
        let outcome = self.session.trigger_event_with_args(event.clone(), args);
        self.check_callback_error()?;
        let mut json = outcome_json(&outcome)?;
        if let Some(report) = self.session.interpreter().last_event_report()
            && let Some(object) = json.as_object_mut()
        {
            object.insert(
                "eventReport".to_owned(),
                json!({
                    "event": report.event,
                    "handlers": report.handlers,
                    "cancelled": report.cancelled,
                    "skippedReason": report.skipped_reason,
                }),
            );
        }
        Ok(json)
    }

    fn clear_callback_error(&self) {
        self.callbacks.borrow_mut().error = None;
    }

    fn map_callback_session_err(&self, error: &super::SessionError) -> WasmError {
        self.callbacks
            .borrow_mut()
            .error
            .take()
            .unwrap_or_else(|| map_session_error(error))
    }

    fn check_callback_error(&self) -> Result<(), WasmError> {
        let error = self.callbacks.borrow_mut().error.take();
        match error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teburu::teburu_vba::ParserLimits;

    fn make_session(source: &str) -> VbaSessionHandle {
        let module = teburu::teburu_vba::parser::parse_module_named_structured(
            source,
            Some("ThisWorkbook"),
            &ParserLimits::default(),
        )
        .expect("parse test module");
        let program = Program::from_parsed(vec![teburu::teburu_vba::ParsedModule {
            name: "ThisWorkbook".to_owned(),
            kind: teburu::teburu_vba::ModuleKind::Document,
            module,
        }]);
        let interpreter = Interpreter::new(program);
        VbaSessionHandle {
            session: VbaSession::new(interpreter),
            callbacks: Rc::new(RefCell::new(super::super::VbaCallbackState::default())),
        }
    }

    #[test]
    fn trigger_event_with_args_forwards_arguments_to_handler() {
        let mut handle = make_session(
            "Public Received As String\n\
             Sub OnPing(a As Long, b As String)\n\
                 Received = CStr(a) & \":\" & b\n\
             End Sub\n\
             Function GetReceived() As String\n\
                 GetReceived = Received\n\
             End Function\n",
        );
        let event = WorkbookEvent::Custom {
            name: "OnPing".to_owned(),
        };
        let event_json = handle
            .start_event_with_args(&event, &[Value::Long(7), Value::String("ok".to_owned())])
            .expect("trigger event with args");
        assert_eq!(event_json["state"], "completed");
        assert_eq!(
            event_json["eventReport"]["handlers"][0],
            "ThisWorkbook.OnPing"
        );

        let value = handle
            .start_with_args("GetReceived", &[])
            .expect("read received value");
        assert_eq!(value["result"]["value"], "7:ok");
    }

    #[test]
    fn callback_error_latch_clears_on_err_reset_and_cancel() {
        let mut handle = make_session("Sub Noop()\nEnd Sub\n");
        let latched = WasmError::new("teburu.host_callback_failed", "boom");
        let not_waiting = super::super::SessionError::NotWaiting {
            state: super::super::SessionState::Ready,
        };

        handle.callbacks.borrow_mut().error = Some(latched.clone());
        let err = handle.map_callback_session_err(&not_waiting);
        assert_eq!(err.code, "teburu.host_callback_failed");
        assert!(handle.callbacks.borrow().error.is_none());

        let fallback = handle.map_callback_session_err(&not_waiting);
        assert_eq!(fallback.code, "vba.session.not_waiting");

        handle.callbacks.borrow_mut().error = Some(latched.clone());
        handle.cancel();
        assert!(handle.callbacks.borrow().error.is_none());
        assert!(handle.check_callback_error().is_ok());

        handle.callbacks.borrow_mut().error = Some(latched);
        handle.reset();
        assert!(handle.callbacks.borrow().error.is_none());
        assert!(handle.check_callback_error().is_ok());
    }
}
