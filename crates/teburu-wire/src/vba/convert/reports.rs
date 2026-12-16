use super::{
    DeferAllHost, RuntimeWireError, RuntimeWireLimits, VbaEventLimits, VbaExecutionLimits,
    VbaExecutionReport, VbaExecutionReportDto, VbaSessionSnapshotDto, VbaSessionStateDto,
    diagnostic_domain, diagnostic_dto, event_limits_from_dto, event_limits_to_dto,
    execution_event_from_dto, execution_event_to_dto, execution_limits_from_dto,
    execution_limits_to_dto, host_config_from_dto, host_config_to_dto, invalid,
    journal_record_from_dto, journal_record_to_dto, pending_interaction_from_dto_with_limits,
    pending_interaction_to_dto, runtime_error_from_dto, runtime_error_to_dto,
    session_state_from_dto, session_state_to_dto, task_from_dto, task_to_dto, u64from, usizefrom,
    vba_value_from_dto, vba_value_to_dto,
};

/// Converts a VBA execution report to wire DTO.
pub fn execution_report_to_dto(
    report: &VbaExecutionReport,
) -> Result<VbaExecutionReportDto, RuntimeWireError> {
    let diagnostics = teburu_vba::report_diagnostics(report);
    Ok(VbaExecutionReportDto {
        state: session_state_to_dto(report.state),
        result: report.result.as_ref().map(vba_value_to_dto).transpose()?,
        error: report
            .error
            .as_ref()
            .map(runtime_error_to_dto)
            .transpose()?,
        steps: report.steps,
        events: report
            .events
            .iter()
            .map(execution_event_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending: report
            .pending
            .as_ref()
            .map(pending_interaction_to_dto)
            .transpose()?,
        resumes: u64from(report.resumes)?,
        diagnostics: diagnostics
            .iter()
            .map(diagnostic_dto)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

/// Converts a wire execution report DTO to the domain type.
///
/// # Errors
///
/// Returns a wire error for invalid/unsupported embedded values.
pub fn execution_report_from_dto(
    dto: &VbaExecutionReportDto,
    limits: &RuntimeWireLimits,
) -> Result<VbaExecutionReport, RuntimeWireError> {
    let state = session_state_from_dto(dto.state);
    if state == teburu_vba::SessionState::InputRequired && dto.pending.is_none() {
        return Err(invalid(
            "vba execution report",
            "waiting report has no pending interaction",
        ));
    }
    if state != teburu_vba::SessionState::InputRequired && dto.pending.is_some() {
        return Err(invalid(
            "vba execution report",
            "non-waiting report carries a pending interaction",
        ));
    }
    // Validate diagnostics decode even though they are derived data.
    for diagnostic in &dto.diagnostics {
        let _ = diagnostic_domain(diagnostic)?;
    }
    let _ = limits;
    Ok(VbaExecutionReport {
        state,
        result: dto.result.as_ref().map(vba_value_from_dto).transpose()?,
        error: dto.error.as_ref().map(runtime_error_from_dto).transpose()?,
        steps: dto.steps,
        events: dto
            .events
            .iter()
            .map(execution_event_from_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending: dto
            .pending
            .as_ref()
            .map(|pending| pending_interaction_from_dto_with_limits(pending, limits))
            .transpose()?,
        resumes: usizefrom("vba execution report.resumes", dto.resumes)?,
    })
}

/// Converts an exported session state snapshot to wire DTO with its effective
/// limits/host configuration.
///
/// # Errors
///
/// Returns a wire error for non-finite values, invalid limits, or malformed
/// protocol payloads.
pub fn session_snapshot_to_dto(
    snapshot: &teburu_vba::SessionStateSnapshot,
    execution_limits: &VbaExecutionLimits,
    event_limits: &VbaEventLimits,
    host: &DeferAllHost,
    max_resumes: usize,
) -> Result<VbaSessionSnapshotDto, RuntimeWireError> {
    Ok(VbaSessionSnapshotDto {
        schema: super::super::SESSION_SNAPSHOT_SCHEMA_ID.to_string(),
        schema_version: super::super::VBA_SCHEMA_VERSION,
        state: session_state_to_dto(snapshot.state),
        task: snapshot.task.as_ref().map(task_to_dto).transpose()?,
        journal: snapshot
            .journal
            .iter()
            .map(journal_record_to_dto)
            .collect::<Result<Vec<_>, _>>()?,
        pending: snapshot
            .pending
            .as_ref()
            .map(pending_interaction_to_dto)
            .transpose()?,
        recorded_steps: snapshot.recorded_steps,
        resumes: u64from(snapshot.resumes)?,
        report: execution_report_to_dto(&snapshot.report)?,
        execution_limits: execution_limits_to_dto(execution_limits)?,
        event_limits: event_limits_to_dto(event_limits)?,
        host: host_config_to_dto(host)?,
        max_resumes: u64from(max_resumes)?,
    })
}

/// Converts a wire session snapshot DTO to the domain snapshot state.
///
/// # Errors
///
/// Returns a wire error for inconsistent state/pending/report couplings or
/// invalid protocol payloads.
pub fn session_snapshot_from_dto(
    dto: &VbaSessionSnapshotDto,
    limits: &RuntimeWireLimits,
) -> Result<teburu_vba::SessionStateSnapshot, RuntimeWireError> {
    let _ = execution_limits_from_dto(&dto.execution_limits)?;
    let _ = event_limits_from_dto(&dto.event_limits)?;
    let _ = host_config_from_dto(&dto.host)?;
    let state = session_state_from_dto(dto.state);
    if dto.state == VbaSessionStateDto::InputRequired && dto.pending.is_none() {
        return Err(invalid(
            "vba session snapshot",
            "waiting snapshot has no pending interaction",
        ));
    }
    if dto.state != VbaSessionStateDto::InputRequired && dto.pending.is_some() {
        return Err(invalid(
            "vba session snapshot",
            "non-waiting snapshot carries a pending interaction",
        ));
    }
    if dto.report.state != dto.state {
        return Err(invalid(
            "vba session snapshot",
            "report state does not match snapshot state",
        ));
    }
    if let Some(pending) = &dto.pending
        && pending.id != pending.summary.id
    {
        return Err(invalid(
            "vba session snapshot",
            "pending interaction id does not match summary id",
        ));
    }
    Ok(teburu_vba::SessionStateSnapshot {
        state,
        task: dto.task.as_ref().map(task_from_dto).transpose()?,
        journal: dto
            .journal
            .iter()
            .map(|record| journal_record_from_dto(record, limits))
            .collect::<Result<Vec<_>, _>>()?,
        pending: dto
            .pending
            .as_ref()
            .map(|pending| pending_interaction_from_dto_with_limits(pending, limits))
            .transpose()?,
        recorded_steps: dto.recorded_steps,
        resumes: usizefrom("vba session snapshot.resumes", dto.resumes)?,
        report: execution_report_from_dto(&dto.report, limits)?,
    })
}
