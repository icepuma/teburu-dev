use super::{
    BTreeSet, CapabilityResult, InputResponse, RequestId, ResponseRecord, RunOutcome, RuntimeError,
    SessionState, WorkbookRuntime, input_value_size_bytes,
};

impl WorkbookRuntime {
    /// Supplies a batch of input responses atomically.
    ///
    /// Every response is validated against the matching pending request before
    /// any state changes. Unknown, wrong-kind, duplicate, already-resolved
    /// conflicting, or invalid responses fail without mutating state. Repeating
    /// an identical response that was already resolved in the current run is
    /// idempotent. When all pending requests (inputs and capabilities) are
    /// resolved, the workflow resumes; otherwise the session stays suspended.
    ///
    /// # Errors
    ///
    /// Returns request-protocol errors ([`RuntimeError::UnknownRequest`],
    /// [`RuntimeError::RequestKindMismatch`],
    /// [`RuntimeError::RequestAlreadyResolved`], [`RuntimeError::DuplicateResponse`],
    /// [`RuntimeError::InvalidResponse`]) or limit errors; state is unchanged
    /// on validation errors.
    pub fn provide_inputs<I>(&mut self, responses: I) -> Result<RunOutcome, RuntimeError>
    where
        I: IntoIterator<Item = InputResponse>,
    {
        let responses: Vec<InputResponse> = responses.into_iter().collect();
        if responses.is_empty() {
            if self.active_run.is_some() {
                return Ok(self.outcome());
            }
            return Err(RuntimeError::NoActiveRun);
        }
        let system = self.date_system();
        let mut seen: BTreeSet<RequestId> = BTreeSet::new();
        let mut planned: Vec<(RequestId, InputResponse)> = Vec::new();
        let mut idempotent_only = true;
        for response in &responses {
            if !seen.insert(response.id.clone()) {
                return Err(RuntimeError::DuplicateResponse {
                    id: response.id.to_string(),
                });
            }
            if let Some(request) = self.find_pending_input(&response.id) {
                let size = input_value_size_bytes(&response.value);
                if size > self.options.limits.max_input_bytes {
                    return Err(RuntimeError::LimitExceeded {
                        limit: "max_input_bytes",
                        actual: size,
                        maximum: self.options.limits.max_input_bytes,
                    });
                }
                let validated = request
                    .validate_response(response.value.clone(), system)
                    .map_err(|error| RuntimeError::InvalidResponse {
                        id: response.id.to_string(),
                        error,
                    })?;
                planned.push((response.id.clone(), validated));
                idempotent_only = false;
                continue;
            }
            if self.find_pending_capability(&response.id).is_some() {
                return Err(RuntimeError::RequestKindMismatch {
                    id: response.id.to_string(),
                    expected: "capability",
                });
            }
            match self.response_history.get(&response.id) {
                Some(ResponseRecord::Input(existing)) => {
                    if existing.value == response.value {
                        continue;
                    }
                    return Err(RuntimeError::RequestAlreadyResolved {
                        id: response.id.to_string(),
                    });
                }
                Some(ResponseRecord::Capability(_)) => {
                    return Err(RuntimeError::RequestKindMismatch {
                        id: response.id.to_string(),
                        expected: "capability",
                    });
                }
                Some(ResponseRecord::DeclinedInput | ResponseRecord::DeclinedCapability) => {
                    return Err(RuntimeError::RequestAlreadyResolved {
                        id: response.id.to_string(),
                    });
                }
                None => {
                    return Err(RuntimeError::UnknownRequest {
                        id: response.id.to_string(),
                    });
                }
            }
        }
        if planned.is_empty() {
            if idempotent_only && self.active_run.is_some() {
                return Ok(self.outcome());
            }
            return Ok(self.outcome());
        }
        let Some(run) = self.active_run.as_mut() else {
            return Err(RuntimeError::NoActiveRun);
        };
        for (id, response) in planned {
            self.pending_inputs.retain(|request| request.id != id);
            self.response_history
                .insert(id.clone(), ResponseRecord::Input(response.clone()));
            run.responses.inputs.insert(id, response);
        }
        if self.pending_inputs.is_empty() && self.pending_capabilities.is_empty() {
            self.drive_workflow()
        } else {
            self.refresh_pending_state();
            Ok(self.outcome())
        }
    }

    /// Supplies one capability response for a pending capability request.
    ///
    /// # Errors
    ///
    /// See [`Self::provide_capability_results`].
    pub fn provide_capability_result(
        &mut self,
        id: impl Into<RequestId>,
        result: CapabilityResult,
    ) -> Result<RunOutcome, RuntimeError> {
        let id = id.into();
        self.provide_capability_results(std::iter::once((id, result)))
    }

    /// Supplies capability results atomically.
    ///
    /// Results are validated for kind compatibility and configured limits
    /// before any state changes. Repeated identical results are idempotent.
    ///
    /// # Errors
    ///
    /// Returns request-protocol or capability validation errors; state is
    /// unchanged on validation failure.
    pub fn provide_capability_results<I>(&mut self, results: I) -> Result<RunOutcome, RuntimeError>
    where
        I: IntoIterator<Item = (RequestId, CapabilityResult)>,
    {
        let results: Vec<(RequestId, CapabilityResult)> = results.into_iter().collect();
        if results.is_empty() {
            if self.active_run.is_some() {
                return Ok(self.outcome());
            }
            return Err(RuntimeError::NoActiveRun);
        }
        let mut seen: BTreeSet<RequestId> = BTreeSet::new();
        let mut planned: Vec<(RequestId, CapabilityResult)> = Vec::new();
        for (id, result) in &results {
            if !seen.insert(id.clone()) {
                return Err(RuntimeError::DuplicateResponse { id: id.to_string() });
            }
            if let Some(request) = self.find_pending_capability(id) {
                result
                    .validate_for(request, &self.options.limits)
                    .map_err(|reason| RuntimeError::InvalidCapabilityResponse {
                        id: id.to_string(),
                        reason,
                    })?;
                planned.push((id.clone(), result.clone()));
                continue;
            }
            if self.find_pending_input(id).is_some() {
                return Err(RuntimeError::RequestKindMismatch {
                    id: id.to_string(),
                    expected: "input",
                });
            }
            match self.response_history.get(id) {
                Some(ResponseRecord::Capability(existing)) => {
                    if existing == result {
                        continue;
                    }
                    return Err(RuntimeError::RequestAlreadyResolved { id: id.to_string() });
                }
                Some(ResponseRecord::Input(_)) => {
                    return Err(RuntimeError::RequestKindMismatch {
                        id: id.to_string(),
                        expected: "input",
                    });
                }
                Some(ResponseRecord::DeclinedInput | ResponseRecord::DeclinedCapability) => {
                    return Err(RuntimeError::RequestAlreadyResolved { id: id.to_string() });
                }
                None => {
                    return Err(RuntimeError::UnknownRequest { id: id.to_string() });
                }
            }
        }
        if planned.is_empty() {
            return Ok(self.outcome());
        }
        let Some(run) = self.active_run.as_mut() else {
            return Err(RuntimeError::NoActiveRun);
        };
        for (id, result) in planned {
            self.pending_capabilities.retain(|request| request.id != id);
            self.response_history
                .insert(id.clone(), ResponseRecord::Capability(result.clone()));
            run.responses.capabilities.insert(id, result);
        }
        if self.pending_inputs.is_empty() && self.pending_capabilities.is_empty() {
            self.drive_workflow()
        } else {
            self.refresh_pending_state();
            Ok(self.outcome())
        }
    }

    /// Declines a batch of pending input requests atomically.
    ///
    /// Every request id is validated before any state changes. Repeating an
    /// already-declined input request (or duplicating one in the batch) is
    /// idempotent.
    ///
    /// # Errors
    ///
    /// Returns unknown/kind/conflict errors without mutating state on error.
    pub fn decline_inputs<I>(&mut self, ids: I) -> Result<RunOutcome, RuntimeError>
    where
        I: IntoIterator<Item = RequestId>,
    {
        let ids: Vec<RequestId> = ids.into_iter().collect();
        if ids.is_empty() {
            if self.active_run.is_some() {
                return Ok(self.outcome());
            }
            return Err(RuntimeError::NoActiveRun);
        }
        let mut seen: BTreeSet<RequestId> = BTreeSet::new();
        let mut planned: Vec<RequestId> = Vec::new();
        for id in ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            if self.find_pending_input(&id).is_some() {
                planned.push(id);
                continue;
            }
            if self.find_pending_capability(&id).is_some() {
                return Err(RuntimeError::RequestKindMismatch {
                    id: id.to_string(),
                    expected: "capability",
                });
            }
            match self.response_history.get(&id) {
                Some(ResponseRecord::DeclinedInput) => {}
                Some(ResponseRecord::DeclinedCapability) => {
                    return Err(RuntimeError::RequestKindMismatch {
                        id: id.to_string(),
                        expected: "capability",
                    });
                }
                Some(_) => {
                    return Err(RuntimeError::RequestAlreadyResolved { id: id.to_string() });
                }
                None => {
                    return Err(RuntimeError::UnknownRequest { id: id.to_string() });
                }
            }
        }
        if planned.is_empty() {
            return Ok(self.outcome());
        }
        let Some(run) = self.active_run.as_mut() else {
            return Err(RuntimeError::NoActiveRun);
        };
        for id in planned {
            self.pending_inputs.retain(|request| request.id != id);
            self.response_history
                .insert(id.clone(), ResponseRecord::DeclinedInput);
            run.responses.declined.insert(id);
        }
        if self.pending_inputs.is_empty() && self.pending_capabilities.is_empty() {
            self.drive_workflow()
        } else {
            self.refresh_pending_state();
            Ok(self.outcome())
        }
    }

    /// Declines a pending input request, resuming the workflow with a declined
    /// marker for the request (observed via
    /// [`super::WorkflowContext::was_declined`]).
    ///
    /// Repeating the same decline is idempotent.
    ///
    /// # Errors
    ///
    /// Returns unknown/kind/conflict errors without mutating state on error.
    pub fn decline_input(&mut self, id: impl Into<RequestId>) -> Result<RunOutcome, RuntimeError> {
        self.decline_inputs(std::iter::once(id.into()))
    }

    /// Declines a batch of pending capability requests atomically.
    ///
    /// Every request id is validated before any state changes. Repeating an
    /// already-declined capability request (or duplicating one in the batch) is
    /// idempotent.
    ///
    /// # Errors
    ///
    /// Returns unknown/kind/conflict errors without mutating state on error.
    pub fn decline_capabilities<I>(&mut self, ids: I) -> Result<RunOutcome, RuntimeError>
    where
        I: IntoIterator<Item = RequestId>,
    {
        let ids: Vec<RequestId> = ids.into_iter().collect();
        if ids.is_empty() {
            if self.active_run.is_some() {
                return Ok(self.outcome());
            }
            return Err(RuntimeError::NoActiveRun);
        }
        let mut seen: BTreeSet<RequestId> = BTreeSet::new();
        let mut planned: Vec<RequestId> = Vec::new();
        for id in ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            if self.find_pending_capability(&id).is_some() {
                planned.push(id);
                continue;
            }
            if self.find_pending_input(&id).is_some() {
                return Err(RuntimeError::RequestKindMismatch {
                    id: id.to_string(),
                    expected: "input",
                });
            }
            match self.response_history.get(&id) {
                Some(ResponseRecord::DeclinedCapability) => {}
                Some(ResponseRecord::DeclinedInput) => {
                    return Err(RuntimeError::RequestKindMismatch {
                        id: id.to_string(),
                        expected: "input",
                    });
                }
                Some(_) => {
                    return Err(RuntimeError::RequestAlreadyResolved { id: id.to_string() });
                }
                None => {
                    return Err(RuntimeError::UnknownRequest { id: id.to_string() });
                }
            }
        }
        if planned.is_empty() {
            return Ok(self.outcome());
        }
        let Some(run) = self.active_run.as_mut() else {
            return Err(RuntimeError::NoActiveRun);
        };
        for id in planned {
            self.pending_capabilities.retain(|request| request.id != id);
            self.response_history
                .insert(id.clone(), ResponseRecord::DeclinedCapability);
            run.responses.declined.insert(id);
        }
        if self.pending_inputs.is_empty() && self.pending_capabilities.is_empty() {
            self.drive_workflow()
        } else {
            self.refresh_pending_state();
            Ok(self.outcome())
        }
    }

    /// Declines a pending capability request (observed via
    /// [`super::WorkflowContext::was_declined`]).
    ///
    /// # Errors
    ///
    /// Returns unknown/kind/conflict errors without mutating state on error.
    pub fn decline_capability(
        &mut self,
        id: impl Into<RequestId>,
    ) -> Result<RunOutcome, RuntimeError> {
        self.decline_capabilities(std::iter::once(id.into()))
    }

    /// Cancels an active workflow run, clears pending requests/responses, and
    /// returns the session to `Ready`. Emitted messages and outputs remain
    /// observable until the next run/reset.
    ///
    /// # Errors
    ///
    /// Returns an error only for invalid state.
    pub fn cancel(&mut self) -> Result<RunOutcome, RuntimeError> {
        self.active_run = None;
        self.pending_inputs.clear();
        self.pending_capabilities.clear();
        self.response_history.clear();
        self.session_diagnostics.clear();
        self.state = SessionState::Ready;
        Ok(self.outcome())
    }

    /// Convenience alias for [`Self::cancel`].
    ///
    /// # Errors
    ///
    /// See [`Self::cancel`].
    pub fn cancel_run(&mut self) -> Result<RunOutcome, RuntimeError> {
        self.cancel()
    }
}

impl WorkbookRuntime {
    /// Supplies one input response for a pending input request.
    ///
    /// # Errors
    ///
    /// See [`Self::provide_inputs`].
    pub fn provide_input(&mut self, response: InputResponse) -> Result<RunOutcome, RuntimeError> {
        self.provide_inputs(std::iter::once(response))
    }
}
