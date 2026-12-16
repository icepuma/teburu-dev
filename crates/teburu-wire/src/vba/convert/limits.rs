use super::{
    DeferAllHost, RuntimeWireError, VbaEventLimits, VbaEventLimitsDto, VbaExecutionLimits,
    VbaExecutionLimitsDto, VbaHostConfigDto, finite, invalid, u64from, usizefrom,
};

/// Converts execution limits to wire DTO form.
pub fn execution_limits_to_dto(
    limits: &VbaExecutionLimits,
) -> Result<VbaExecutionLimitsDto, RuntimeWireError> {
    Ok(VbaExecutionLimitsDto {
        max_steps: limits.max_steps,
        max_call_depth: u64from(limits.max_call_depth)?,
        max_array_cells: u64from(limits.max_array_cells)?,
        max_string_bytes: u64from(limits.max_string_bytes)?,
        max_collection_items: u64from(limits.max_collection_items)?,
        max_objects: u64from(limits.max_objects)?,
    })
}

/// Converts execution limit DTO to domain limits.
pub fn execution_limits_from_dto(
    dto: &VbaExecutionLimitsDto,
) -> Result<VbaExecutionLimits, RuntimeWireError> {
    let limits = VbaExecutionLimits {
        max_steps: dto.max_steps,
        max_call_depth: usizefrom("vba execution limits.max_call_depth", dto.max_call_depth)?,
        max_array_cells: usizefrom("vba execution limits.max_array_cells", dto.max_array_cells)?,
        max_string_bytes: usizefrom(
            "vba execution limits.max_string_bytes",
            dto.max_string_bytes,
        )?,
        max_collection_items: usizefrom(
            "vba execution limits.max_collection_items",
            dto.max_collection_items,
        )?,
        max_objects: usizefrom("vba execution limits.max_objects", dto.max_objects)?,
    };
    limits.validate().map_err(|error| {
        invalid(
            "vba execution limits",
            format!("invalid execution limits: {error}"),
        )
    })?;
    Ok(limits)
}

/// Converts event limits to wire DTO form.
pub fn event_limits_to_dto(limits: &VbaEventLimits) -> Result<VbaEventLimitsDto, RuntimeWireError> {
    Ok(VbaEventLimitsDto {
        max_depth: u64from(limits.max_depth)?,
        max_handlers: u64from(limits.max_handlers)?,
    })
}

/// Converts event limit DTO to domain limits.
pub fn event_limits_from_dto(dto: &VbaEventLimitsDto) -> Result<VbaEventLimits, RuntimeWireError> {
    let limits = VbaEventLimits {
        max_depth: usizefrom("vba event limits.max_depth", dto.max_depth)?,
        max_handlers: usizefrom("vba event limits.max_handlers", dto.max_handlers)?,
    };
    if limits.max_depth == 0 || limits.max_handlers == 0 {
        return Err(invalid(
            "vba event limits",
            "event limits must be greater than zero",
        ));
    }
    Ok(limits)
}

/// Converts deterministic host config to DTO.
pub fn host_config_to_dto(host: &DeferAllHost) -> Result<VbaHostConfigDto, RuntimeWireError> {
    Ok(VbaHostConfigDto {
        now_serial: host
            .now_serial
            .map(|v| finite("vba host.now_serial", v))
            .transpose()?,
        timer_seconds: host
            .timer_seconds
            .map(|v| finite("vba host.timer_seconds", v))
            .transpose()?,
        locale: host.locale.clone(),
        code_page: host.code_page,
        rng_seed: host.rng_seed,
    })
}

/// Converts host config DTO to [`DeferAllHost`].
pub fn host_config_from_dto(dto: &VbaHostConfigDto) -> Result<DeferAllHost, RuntimeWireError> {
    Ok(DeferAllHost {
        now_serial: dto
            .now_serial
            .map(|v| finite("vba host.now_serial", v))
            .transpose()?,
        timer_seconds: dto
            .timer_seconds
            .map(|v| finite("vba host.timer_seconds", v))
            .transpose()?,
        locale: dto.locale.clone(),
        code_page: dto.code_page,
        rng_seed: dto.rng_seed,
    })
}
