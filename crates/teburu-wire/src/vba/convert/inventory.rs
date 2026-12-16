use super::{
    ProcedureKind, RuntimeWireError, VbaDiagnosticInfoDto, VbaDiagnosticSeverityDto,
    VbaEventProcedureInfoDto, VbaFormInfoDto, VbaInventoryDto, VbaInventorySummaryDto,
    VbaModuleInfoDto, VbaModuleKindDto, VbaParameterInfoDto, VbaPassModeDto, VbaProcedureInfoDto,
    VbaProcedureKindDto, VbaVisibilityDto, VbaWarningInfoDto, form_spec_from_dto, form_spec_to_dto,
    invalid, u64from, usizefrom,
};

fn module_kind_to_dto(kind: teburu_vba::ModuleKind) -> VbaModuleKindDto {
    match kind {
        teburu_vba::ModuleKind::Standard => VbaModuleKindDto::Standard,
        teburu_vba::ModuleKind::Class => VbaModuleKindDto::Class,
        teburu_vba::ModuleKind::Document => VbaModuleKindDto::Document,
        teburu_vba::ModuleKind::Form => VbaModuleKindDto::Form,
    }
}

fn module_kind_from_dto(kind: VbaModuleKindDto) -> teburu_vba::ModuleKind {
    match kind {
        VbaModuleKindDto::Standard => teburu_vba::ModuleKind::Standard,
        VbaModuleKindDto::Class => teburu_vba::ModuleKind::Class,
        VbaModuleKindDto::Document => teburu_vba::ModuleKind::Document,
        VbaModuleKindDto::Form => teburu_vba::ModuleKind::Form,
    }
}

fn procedure_kind_to_dto(kind: ProcedureKind) -> VbaProcedureKindDto {
    match kind {
        ProcedureKind::Sub => VbaProcedureKindDto::Sub,
        ProcedureKind::Function => VbaProcedureKindDto::Function,
        ProcedureKind::PropertyGet => VbaProcedureKindDto::PropertyGet,
        ProcedureKind::PropertyLet => VbaProcedureKindDto::PropertyLet,
        ProcedureKind::PropertySet => VbaProcedureKindDto::PropertySet,
        ProcedureKind::Event => VbaProcedureKindDto::Event,
    }
}

fn procedure_kind_from_dto(kind: VbaProcedureKindDto) -> ProcedureKind {
    match kind {
        VbaProcedureKindDto::Sub => ProcedureKind::Sub,
        VbaProcedureKindDto::Function => ProcedureKind::Function,
        VbaProcedureKindDto::PropertyGet => ProcedureKind::PropertyGet,
        VbaProcedureKindDto::PropertyLet => ProcedureKind::PropertyLet,
        VbaProcedureKindDto::PropertySet => ProcedureKind::PropertySet,
        VbaProcedureKindDto::Event => ProcedureKind::Event,
    }
}

fn visibility_to_dto(visibility: teburu_vba::Visibility) -> VbaVisibilityDto {
    match visibility {
        teburu_vba::Visibility::Public => VbaVisibilityDto::Public,
        teburu_vba::Visibility::Private => VbaVisibilityDto::Private,
        teburu_vba::Visibility::Friend => VbaVisibilityDto::Friend,
    }
}

fn visibility_from_dto(visibility: VbaVisibilityDto) -> teburu_vba::Visibility {
    match visibility {
        VbaVisibilityDto::Public => teburu_vba::Visibility::Public,
        VbaVisibilityDto::Private => teburu_vba::Visibility::Private,
        VbaVisibilityDto::Friend => teburu_vba::Visibility::Friend,
    }
}

fn pass_mode_to_dto(mode: Option<teburu_vba::PassMode>) -> Option<VbaPassModeDto> {
    mode.map(|mode| match mode {
        teburu_vba::PassMode::ByVal => VbaPassModeDto::ByVal,
        teburu_vba::PassMode::ByRef => VbaPassModeDto::ByRef,
    })
}

fn pass_mode_from_dto(mode: Option<VbaPassModeDto>) -> Option<teburu_vba::PassMode> {
    mode.map(|mode| match mode {
        VbaPassModeDto::ByVal => teburu_vba::PassMode::ByVal,
        VbaPassModeDto::ByRef => teburu_vba::PassMode::ByRef,
    })
}

fn parameter_to_dto(parameter: &teburu_vba::VbaParameterInfo) -> VbaParameterInfoDto {
    VbaParameterInfoDto {
        name: parameter.name.clone(),
        pass_mode: pass_mode_to_dto(parameter.pass_mode),
        optional: parameter.optional,
        param_array: parameter.param_array,
        is_array: parameter.is_array,
        type_name: parameter.type_name.clone(),
    }
}

fn parameter_from_dto(dto: &VbaParameterInfoDto) -> teburu_vba::VbaParameterInfo {
    teburu_vba::VbaParameterInfo {
        name: dto.name.clone(),
        pass_mode: pass_mode_from_dto(dto.pass_mode),
        optional: dto.optional,
        param_array: dto.param_array,
        is_array: dto.is_array,
        type_name: dto.type_name.clone(),
    }
}

fn procedure_to_dto(
    procedure: &teburu_vba::VbaProcedureInfo,
) -> Result<VbaProcedureInfoDto, RuntimeWireError> {
    Ok(VbaProcedureInfoDto {
        module: procedure.module.clone(),
        name: procedure.name.clone(),
        qualified_name: procedure.qualified_name.clone(),
        kind: procedure_kind_to_dto(procedure.kind),
        visibility: visibility_to_dto(procedure.visibility),
        is_macro: procedure.is_macro,
        is_udf: procedure.is_udf,
        is_event_procedure: procedure.is_event_procedure,
        parameters: procedure.parameters.iter().map(parameter_to_dto).collect(),
        return_type: procedure.return_type.clone(),
        start_line: procedure.start_line,
    })
}

fn procedure_from_dto(dto: &VbaProcedureInfoDto) -> teburu_vba::VbaProcedureInfo {
    teburu_vba::VbaProcedureInfo {
        module: dto.module.clone(),
        name: dto.name.clone(),
        qualified_name: dto.qualified_name.clone(),
        kind: procedure_kind_from_dto(dto.kind),
        visibility: visibility_from_dto(dto.visibility),
        is_macro: dto.is_macro,
        is_udf: dto.is_udf,
        is_event_procedure: dto.is_event_procedure,
        parameters: dto.parameters.iter().map(parameter_from_dto).collect(),
        return_type: dto.return_type.clone(),
        start_line: dto.start_line,
    }
}

/// Converts a VBA inventory to wire DTO.
pub fn inventory_to_dto(
    inventory: &teburu_vba::VbaInventory,
) -> Result<VbaInventoryDto, RuntimeWireError> {
    let procedures = inventory
        .procedures
        .iter()
        .map(procedure_to_dto)
        .collect::<Result<Vec<_>, _>>()?;
    let macros = inventory
        .macros
        .iter()
        .map(procedure_to_dto)
        .collect::<Result<Vec<_>, _>>()?;
    let udfs = inventory
        .udfs
        .iter()
        .map(procedure_to_dto)
        .collect::<Result<Vec<_>, _>>()?;
    let modules = inventory
        .modules
        .iter()
        .map(|module| {
            Ok(VbaModuleInfoDto {
                name: module.name.clone(),
                kind: module_kind_to_dto(module.kind),
                procedure_count: u64from(module.procedure_count)?,
                variables: module.variables.clone(),
                constants: module.constants.clone(),
                types: module.types.clone(),
                enums: module.enums.clone(),
            })
        })
        .collect::<Result<Vec<_>, RuntimeWireError>>()?;
    let event_procedures = inventory
        .event_procedures
        .iter()
        .map(|event| VbaEventProcedureInfoDto {
            module: event.module.clone(),
            module_kind: module_kind_to_dto(event.module_kind),
            name: event.name.clone(),
            object_name: event.object_name.clone(),
            event_name: event.event_name.clone(),
            parameters: event.parameters.iter().map(parameter_to_dto).collect(),
        })
        .collect::<Vec<_>>();
    let forms = inventory
        .forms
        .iter()
        .map(|form| {
            Ok(VbaFormInfoDto {
                name: form.name.clone(),
                spec: form_spec_to_dto(&form.spec)?,
            })
        })
        .collect::<Result<Vec<_>, RuntimeWireError>>()?;
    let warnings = inventory
        .warnings
        .iter()
        .map(|warning| VbaWarningInfoDto {
            code: warning.code.clone(),
            message: warning.message.clone(),
            offset: warning.offset,
        })
        .collect::<Vec<_>>();
    let diagnostics = inventory
        .diagnostics
        .iter()
        .map(|diagnostic| VbaDiagnosticInfoDto {
            code: diagnostic.code.clone(),
            severity: match diagnostic.severity {
                teburu_vba::VbaDiagnosticSeverity::Error => VbaDiagnosticSeverityDto::Error,
                teburu_vba::VbaDiagnosticSeverity::Warning => VbaDiagnosticSeverityDto::Warning,
                teburu_vba::VbaDiagnosticSeverity::Info => VbaDiagnosticSeverityDto::Info,
            },
            message: diagnostic.message.clone(),
            module: diagnostic.module.clone(),
            procedure: diagnostic.procedure.clone(),
            line: diagnostic.line,
            column: diagnostic.column,
        })
        .collect::<Vec<_>>();
    let summary = VbaInventorySummaryDto {
        module_count: u64from(modules.len())?,
        procedure_count: u64from(procedures.len())?,
        macro_count: u64from(macros.len())?,
        udf_count: u64from(udfs.len())?,
        event_procedure_count: u64from(event_procedures.len())?,
        form_count: u64from(forms.len())?,
        warning_count: u64from(warnings.len())?,
        error_diagnostic_count: u64from(
            diagnostics
                .iter()
                .filter(|d| matches!(d.severity, VbaDiagnosticSeverityDto::Error))
                .count(),
        )?,
        warning_diagnostic_count: u64from(
            diagnostics
                .iter()
                .filter(|d| matches!(d.severity, VbaDiagnosticSeverityDto::Warning))
                .count(),
        )?,
    };
    Ok(VbaInventoryDto {
        schema: super::super::INVENTORY_SCHEMA_ID.to_string(),
        schema_version: super::super::VBA_SCHEMA_VERSION,
        project_name: inventory.project_name.clone(),
        codepage: inventory.codepage,
        protected: inventory.protected,
        executable: inventory.executable,
        summary,
        modules,
        procedures,
        macros,
        udfs,
        event_procedures,
        forms,
        warnings,
        diagnostics,
    })
}

/// Converts a wire inventory DTO to the domain inventory.
///
/// # Errors
///
/// Returns a wire error when summary counts or form specs are inconsistent.
pub fn inventory_from_dto(
    dto: &VbaInventoryDto,
) -> Result<teburu_vba::VbaInventory, RuntimeWireError> {
    let procedures = dto
        .procedures
        .iter()
        .map(procedure_from_dto)
        .collect::<Vec<_>>();
    let macros = dto
        .macros
        .iter()
        .map(procedure_from_dto)
        .collect::<Vec<_>>();
    let udfs = dto.udfs.iter().map(procedure_from_dto).collect::<Vec<_>>();
    let summary = &dto.summary;
    let expected = [
        ("module_count", dto.modules.len(), summary.module_count),
        (
            "procedure_count",
            dto.procedures.len(),
            summary.procedure_count,
        ),
        ("macro_count", dto.macros.len(), summary.macro_count),
        ("udf_count", dto.udfs.len(), summary.udf_count),
        (
            "event_procedure_count",
            dto.event_procedures.len(),
            summary.event_procedure_count,
        ),
        ("form_count", dto.forms.len(), summary.form_count),
        ("warning_count", dto.warnings.len(), summary.warning_count),
        (
            "error_diagnostic_count",
            dto.diagnostics
                .iter()
                .filter(|d| matches!(d.severity, VbaDiagnosticSeverityDto::Error))
                .count(),
            summary.error_diagnostic_count,
        ),
        (
            "warning_diagnostic_count",
            dto.diagnostics
                .iter()
                .filter(|d| matches!(d.severity, VbaDiagnosticSeverityDto::Warning))
                .count(),
            summary.warning_diagnostic_count,
        ),
    ];
    for (name, actual, declared) in expected {
        if u64from(actual)? != declared {
            return Err(invalid(
                "vba inventory summary",
                format!("summary.{name}={declared} does not match actual count {actual}"),
            ));
        }
    }
    Ok(teburu_vba::VbaInventory {
        project_name: dto.project_name.clone(),
        codepage: dto.codepage,
        protected: dto.protected,
        executable: dto.executable,
        modules: dto
            .modules
            .iter()
            .map(|module| {
                Ok(teburu_vba::VbaModuleInfo {
                    name: module.name.clone(),
                    kind: module_kind_from_dto(module.kind),
                    procedure_count: usizefrom(
                        "vba inventory.module.procedure_count",
                        module.procedure_count,
                    )?,
                    variables: module.variables.clone(),
                    constants: module.constants.clone(),
                    types: module.types.clone(),
                    enums: module.enums.clone(),
                })
            })
            .collect::<Result<Vec<_>, RuntimeWireError>>()?,
        procedures,
        macros,
        udfs,
        event_procedures: dto
            .event_procedures
            .iter()
            .map(|event| teburu_vba::VbaEventProcedureInfo {
                module: event.module.clone(),
                module_kind: module_kind_from_dto(event.module_kind),
                name: event.name.clone(),
                object_name: event.object_name.clone(),
                event_name: event.event_name.clone(),
                parameters: event.parameters.iter().map(parameter_from_dto).collect(),
            })
            .collect(),
        forms: dto
            .forms
            .iter()
            .map(|form| {
                Ok(teburu_vba::VbaFormInfo {
                    name: form.name.clone(),
                    spec: form_spec_from_dto(&form.spec)?,
                })
            })
            .collect::<Result<Vec<_>, RuntimeWireError>>()?,
        warnings: dto
            .warnings
            .iter()
            .map(|warning| teburu_vba::VbaWarningInfo {
                code: warning.code.clone(),
                message: warning.message.clone(),
                offset: warning.offset,
            })
            .collect(),
        diagnostics: dto
            .diagnostics
            .iter()
            .map(|diagnostic| teburu_vba::VbaDiagnosticInfo {
                code: diagnostic.code.clone(),
                severity: match diagnostic.severity {
                    VbaDiagnosticSeverityDto::Error => teburu_vba::VbaDiagnosticSeverity::Error,
                    VbaDiagnosticSeverityDto::Warning => teburu_vba::VbaDiagnosticSeverity::Warning,
                    VbaDiagnosticSeverityDto::Info => teburu_vba::VbaDiagnosticSeverity::Info,
                },
                message: diagnostic.message.clone(),
                module: diagnostic.module.clone(),
                procedure: diagnostic.procedure.clone(),
                line: diagnostic.line,
                column: diagnostic.column,
            })
            .collect(),
    })
}
