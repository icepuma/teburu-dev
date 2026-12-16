use super::{
    ActiveRun, BTreeMap, BTreeSet, CapabilityKind, CapabilityRequest, CapabilityResult, Diagnostic,
    DiagnosticCategory, DiagnosticLocation, InputRequest, InputResponse, InputSpec, InputValue,
    RegisteredWorkflow, RequestId, ResponseBatch, ResponseRecord, RunOutcome, RuntimeError,
    SessionState, WorkbookRuntime, Workflow, WorkflowContext, WorkflowStep, codes,
    input_value_size_bytes,
};

impl WorkbookRuntime {
    /// Registers a workflow factory under `name` with declared input specs.
    ///
    /// The factory is invoked on each `run_workflow` call to create a fresh
    /// task instance. Declared input specs are validated (unique names,
    /// definitions, defaults) and exposed via [`Self::declared_inputs`].
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::DuplicateWorkflow`] or
    /// [`RuntimeError::InvalidWorkflowSpec`].
    pub fn register_workflow<F>(
        &mut self,
        name: impl Into<String>,
        declared_inputs: Vec<InputSpec>,
        factory: F,
    ) -> Result<(), RuntimeError>
    where
        F: Fn() -> Box<dyn Workflow> + 'static,
    {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(RuntimeError::InvalidWorkflowSpec {
                reason: "workflow name cannot be empty".to_owned(),
            });
        }
        if self.workflows.contains_key(&name) {
            return Err(RuntimeError::DuplicateWorkflow { name });
        }
        let system = self.date_system();
        let mut seen = BTreeSet::new();
        for spec in &declared_inputs {
            if !seen.insert(spec.name.clone()) {
                return Err(RuntimeError::InvalidWorkflowSpec {
                    reason: format!("duplicate declared input name {:?}", spec.name),
                });
            }
            spec.validate_definition(system).map_err(|error| {
                RuntimeError::InvalidWorkflowSpec {
                    reason: format!("declared input {:?} is invalid: {error}", spec.name),
                }
            })?;
        }
        self.workflows.insert(
            name,
            RegisteredWorkflow {
                declared_inputs,
                factory: Box::new(factory),
            },
        );
        Ok(())
    }

    /// Registers a workflow without declared input metadata.
    ///
    /// # Errors
    ///
    /// See [`Self::register_workflow`].
    pub fn register_workflow_simple<F>(
        &mut self,
        name: impl Into<String>,
        factory: F,
    ) -> Result<(), RuntimeError>
    where
        F: Fn() -> Box<dyn Workflow> + 'static,
    {
        self.register_workflow(name, Vec::new(), factory)
    }

    pub(super) fn outcome(&self) -> RunOutcome {
        RunOutcome {
            state: self.state,
            pending_inputs: self.pending_inputs.clone(),
            pending_capabilities: self.pending_capabilities.clone(),
            messages: self.messages.clone(),
            outputs: self.workflow_outputs.clone(),
            diagnostics: self.session_diagnostics.clone(),
        }
    }

    fn pending_diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for request in &self.pending_inputs {
            diagnostics.push(
                Diagnostic::warning(
                    codes::REQ_INPUT_REQUIRED,
                    DiagnosticCategory::Runtime,
                    format!(
                        "input required: {} (request {})",
                        request.spec.name, request.id
                    ),
                    DiagnosticLocation::input(request.spec.name.clone()),
                )
                .with_note(format!("request_id: {}", request.id)),
            );
        }
        for request in &self.pending_capabilities {
            diagnostics.push(
                Diagnostic::warning(
                    codes::CAP_REQUIRED,
                    DiagnosticCategory::Runtime,
                    format!(
                        "capability required: {} (request {})",
                        request.capability_name(),
                        request.id
                    ),
                    DiagnosticLocation::capability(request.capability_name()),
                )
                .with_note(format!("request_id: {}", request.id)),
            );
        }
        diagnostics.sort();
        diagnostics.dedup();
        diagnostics
    }

    pub(super) fn refresh_pending_state(&mut self) {
        self.session_diagnostics = self.pending_diagnostics();
        self.state = if !self.pending_inputs.is_empty() {
            SessionState::InputRequired
        } else if !self.pending_capabilities.is_empty() {
            SessionState::CapabilityRequired
        } else {
            SessionState::Ready
        };
    }

    fn fail_run(&mut self, diagnostic: Diagnostic) {
        self.active_run = None;
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.session_diagnostics = vec![diagnostic];
        self.state = SessionState::Failed;
    }

    /// Starts a registered workflow run.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownWorkflow`], [`RuntimeError::RunActive`]
    /// when a run is already suspended, or workflow/limit errors.
    pub fn run_workflow(&mut self, name: &str) -> Result<RunOutcome, RuntimeError> {
        if self.active_run.is_some() || self.state.is_waiting() {
            return Err(RuntimeError::RunActive {
                state: self.state.as_str(),
            });
        }
        let task = {
            let registered =
                self.workflows
                    .get(name)
                    .ok_or_else(|| RuntimeError::UnknownWorkflow {
                        name: name.to_owned(),
                    })?;
            (registered.factory)()
        };
        self.messages.clear();
        self.workflow_outputs.clear();
        self.session_diagnostics.clear();
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.response_history.clear();
        self.state = SessionState::Ready;
        self.active_run = Some(ActiveRun {
            workflow_name: name.to_owned(),
            task,
            responses: ResponseBatch::default(),
            http_requests: 0,
            iterations: 0,
        });
        self.drive_workflow()
    }

    fn validate_request_batch(
        &self,
        inputs: &[InputRequest],
        capabilities: &[CapabilityRequest],
        seen_history: &BTreeSet<RequestId>,
    ) -> Result<(), RuntimeError> {
        let system = self.date_system();
        let mut ids: BTreeSet<RequestId> = BTreeSet::new();
        for request in inputs {
            if request.id.as_str().trim().is_empty() {
                return Err(RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: "request id cannot be empty".to_owned(),
                });
            }
            if !ids.insert(request.id.clone()) || seen_history.contains(&request.id) {
                return Err(RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: "duplicate request id within run".to_owned(),
                });
            }
            request.spec.validate_definition(system).map_err(|error| {
                RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: format!("invalid input spec: {error}"),
                }
            })?;
        }
        for request in capabilities {
            if request.id.as_str().trim().is_empty() {
                return Err(RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: "request id cannot be empty".to_owned(),
                });
            }
            if !ids.insert(request.id.clone()) || seen_history.contains(&request.id) {
                return Err(RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason: "duplicate request id within run".to_owned(),
                });
            }
            request
                .validate_definition(&self.options.limits)
                .map_err(|reason| RuntimeError::InvalidWorkflowRequest {
                    id: request.id.to_string(),
                    reason,
                })?;
        }
        Ok(())
    }

    fn record_input_resolution(
        &mut self,
        run: &mut ActiveRun,
        request: &InputRequest,
        response: InputResponse,
    ) {
        self.response_history
            .insert(request.id.clone(), ResponseRecord::Input(response.clone()));
        run.responses.inputs.insert(request.id.clone(), response);
    }

    fn record_capability_resolution(
        &mut self,
        run: &mut ActiveRun,
        request: &CapabilityRequest,
        result: CapabilityResult,
    ) {
        self.response_history.insert(
            request.id.clone(),
            ResponseRecord::Capability(result.clone()),
        );
        run.responses
            .capabilities
            .insert(request.id.clone(), result);
    }

    pub(super) fn drive_workflow(&mut self) -> Result<RunOutcome, RuntimeError> {
        let max_iterations = self.options.max_workflow_iterations.max(1);
        for _ in 0..max_iterations {
            let Some(mut run) = self.active_run.take() else {
                return Err(RuntimeError::NoActiveRun);
            };
            let mut context = WorkflowContext {
                responses: &run.responses,
                emitted_messages: Vec::new(),
                emitted_outputs: BTreeMap::new(),
            };
            let step = run.task.step(&mut context);
            let WorkflowContext {
                responses: _,
                emitted_messages,
                emitted_outputs,
            } = context;
            run.responses = ResponseBatch::default();
            run.iterations = run.iterations.saturating_add(1);

            if self.messages.len().saturating_add(emitted_messages.len())
                > self.options.max_messages
            {
                self.fail_run(Diagnostic::error(
                    codes::LIMIT_EXCEEDED,
                    DiagnosticCategory::Limit,
                    format!("message limit {} exceeded", self.options.max_messages),
                    DiagnosticLocation::input(format!("workflow:{}", run.workflow_name)),
                ));
                return Err(RuntimeError::MessageLimitExceeded {
                    maximum: self.options.max_messages,
                });
            }
            self.messages.extend(emitted_messages);
            self.workflow_outputs.extend(emitted_outputs);

            match step {
                WorkflowStep::Completed => {
                    self.active_run = None;
                    self.pending_inputs.clear();
                    self.pending_capabilities.clear();
                    self.session_diagnostics.clear();
                    self.state = SessionState::Completed;
                    return Ok(self.outcome());
                }
                WorkflowStep::Failed { code, message } => {
                    let code = code.unwrap_or_else(|| codes::REQ_WORKFLOW_FAILED.to_owned());
                    self.fail_run(
                        Diagnostic::error(
                            code,
                            DiagnosticCategory::Runtime,
                            message,
                            DiagnosticLocation::input(format!("workflow:{}", run.workflow_name)),
                        )
                        .with_note("workflow failed"),
                    );
                    return Ok(self.outcome());
                }
                WorkflowStep::Suspend {
                    inputs,
                    capabilities,
                } => {
                    if inputs.is_empty() && capabilities.is_empty() {
                        self.fail_run(Diagnostic::error(
                            codes::REQ_INVALID_REQUEST,
                            DiagnosticCategory::Runtime,
                            "workflow suspended without any requests",
                            DiagnosticLocation::input(format!("workflow:{}", run.workflow_name)),
                        ));
                        return Err(RuntimeError::InvalidWorkflowSpec {
                            reason: "workflow suspended without any requests".to_owned(),
                        });
                    }
                    let history_ids: BTreeSet<RequestId> =
                        self.response_history.keys().cloned().collect();
                    if let Err(error) =
                        self.validate_request_batch(&inputs, &capabilities, &history_ids)
                    {
                        self.fail_run(Diagnostic::error(
                            codes::REQ_INVALID_REQUEST,
                            DiagnosticCategory::Runtime,
                            error.to_string(),
                            DiagnosticLocation::input(format!("workflow:{}", run.workflow_name)),
                        ));
                        return Err(error);
                    }
                    let http_new = capabilities
                        .iter()
                        .filter(|request| matches!(request.kind, CapabilityKind::Http(_)))
                        .count() as u32;
                    run.http_requests = run.http_requests.saturating_add(http_new);
                    if run.http_requests > self.options.limits.max_network_requests {
                        let actual = u64::from(run.http_requests);
                        let maximum = u64::from(self.options.limits.max_network_requests);
                        self.fail_run(Diagnostic::error(
                            codes::LIMIT_EXCEEDED,
                            DiagnosticCategory::Limit,
                            format!(
                                "network capability request limit exceeded: {actual} > {maximum}"
                            ),
                            DiagnosticLocation::capability("http"),
                        ));
                        return Err(RuntimeError::LimitExceeded {
                            limit: "max_network_requests",
                            actual,
                            maximum,
                        });
                    }

                    let mut unresolved_inputs = Vec::new();
                    let mut unresolved_capabilities = Vec::new();
                    let system = self.date_system();
                    let max_input_bytes = self.options.limits.max_input_bytes;

                    for request in inputs {
                        let prefilled = self
                            .prefilled_inputs
                            .get(request.id.as_str())
                            .or_else(|| self.prefilled_inputs.get(&request.spec.name))
                            .cloned();
                        let resolved_value = if let Some(value) = prefilled {
                            Some(value)
                        } else if let Some(provider) = self.host_provider.as_mut() {
                            provider
                                .provide_input(&request)
                                .map(|response| response.value)
                        } else {
                            None
                        };
                        if let Some(value) = resolved_value {
                            let size = input_value_size_bytes(&value);
                            if size > max_input_bytes {
                                let diagnostic = Diagnostic::error(
                                    codes::LIMIT_EXCEEDED,
                                    DiagnosticCategory::Limit,
                                    format!(
                                        "input response for {} exceeds max_input_bytes: {size} > {max_input_bytes}",
                                        request.id
                                    ),
                                    DiagnosticLocation::input(request.spec.name.clone()),
                                );
                                self.fail_run(diagnostic);
                                return Err(RuntimeError::LimitExceeded {
                                    limit: "max_input_bytes",
                                    actual: size,
                                    maximum: max_input_bytes,
                                });
                            }
                            let response = match request.validate_response(value, system) {
                                Ok(response) => response,
                                Err(error) => {
                                    self.fail_run(Diagnostic::error(
                                        codes::REQ_INVALID_RESPONSE,
                                        DiagnosticCategory::Runtime,
                                        format!(
                                            "invalid prefilled/host response for {}: {error}",
                                            request.id
                                        ),
                                        DiagnosticLocation::input(request.spec.name.clone()),
                                    ));
                                    return Err(RuntimeError::InvalidResponse {
                                        id: request.id.to_string(),
                                        error,
                                    });
                                }
                            };
                            self.record_input_resolution(&mut run, &request, response);
                        } else {
                            unresolved_inputs.push(request);
                        }
                    }

                    for request in capabilities {
                        let prefilled = self
                            .prefilled_capabilities
                            .get(request.id.as_str())
                            .cloned();
                        let resolved_result = if let Some(result) = prefilled {
                            Some(result)
                        } else if let Some(provider) = self.host_provider.as_mut() {
                            provider.resolve_capability(&request)
                        } else {
                            None
                        };
                        if let Some(result) = resolved_result {
                            if let Err(reason) = result.validate_for(&request, &self.options.limits)
                            {
                                self.fail_run(Diagnostic::error(
                                    codes::CAP_INVALID_RESPONSE,
                                    DiagnosticCategory::Capability,
                                    format!(
                                        "invalid prefilled/host capability result for {}: {reason}",
                                        request.id
                                    ),
                                    DiagnosticLocation::capability(request.capability_name()),
                                ));
                                return Err(RuntimeError::InvalidCapabilityResponse {
                                    id: request.id.to_string(),
                                    reason,
                                });
                            }
                            self.record_capability_resolution(&mut run, &request, result);
                        } else {
                            unresolved_capabilities.push(request);
                        }
                    }

                    if unresolved_inputs.is_empty() && unresolved_capabilities.is_empty() {
                        self.active_run = Some(run);
                        continue;
                    }
                    self.pending_inputs = unresolved_inputs;
                    self.pending_capabilities = unresolved_capabilities;
                    self.active_run = Some(run);
                    self.refresh_pending_state();
                    return Ok(self.outcome());
                }
            }
        }
        let workflow_label = self
            .active_run
            .as_ref()
            .map_or_else(|| "workflow".to_owned(), |run| run.workflow_name.clone());
        self.fail_run(Diagnostic::error(
            codes::LIMIT_EXCEEDED,
            DiagnosticCategory::Limit,
            format!(
                "workflow iteration limit {} exceeded",
                self.options.max_workflow_iterations
            ),
            DiagnosticLocation::input(format!("workflow:{workflow_label}")),
        ));
        Err(RuntimeError::WorkflowIterationLimitExceeded {
            limit: self.options.max_workflow_iterations,
        })
    }

    pub(super) fn find_pending_input(&self, id: &RequestId) -> Option<&InputRequest> {
        self.pending_inputs.iter().find(|request| &request.id == id)
    }

    pub(super) fn find_pending_capability(&self, id: &RequestId) -> Option<&CapabilityRequest> {
        self.pending_capabilities
            .iter()
            .find(|request| &request.id == id)
    }
}

impl WorkbookRuntime {
    /// Prefills an input response keyed by request id or spec name.
    pub fn prefill_input(&mut self, key: impl Into<String>, value: InputValue) {
        self.prefilled_inputs.insert(key.into(), value);
    }
}

impl WorkbookRuntime {
    /// Prefills a capability result keyed by request id.
    pub fn prefill_capability(&mut self, key: impl Into<String>, result: CapabilityResult) {
        self.prefilled_capabilities.insert(key.into(), result);
    }
}

impl WorkbookRuntime {
    /// Clears all prefilled input/capability responses.
    pub fn clear_prefills(&mut self) {
        self.prefilled_inputs.clear();
        self.prefilled_capabilities.clear();
    }
}
