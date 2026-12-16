use super::{
    BindingShape, BindingTarget, BindingType, ConversionError, DateSystem, Diagnostic,
    DiagnosticCategory, DiagnosticLocation, InputBinding, InputValue, ResolvedTarget, Severity,
    TargetResolutionError, binding_name_error, codes,
};

/// Validates a single binding name (empty/length/reserved-prefix/character rules).
///
/// # Errors
///
/// Returns a static explanation when `name` violates the manifest naming rules:
/// names must be non-empty, at most 255 characters, start with an ASCII letter
/// or underscore, contain only ASCII letters, digits, `_`, `-`, and `.`, and
/// must not start with the reserved `teburu.` prefix (case-insensitive).
pub fn validate_binding_name(name: &str) -> Result<(), &'static str> {
    binding_name_error(name).map_or(Ok(()), Err)
}

pub(super) fn validate_type_shape(
    value_type: &BindingType,
    shape: BindingShape,
    resolved: &ResolvedTarget,
) -> Result<(), String> {
    validate_type_shape_for_target(value_type, shape, resolved, false)
}

pub(super) fn validate_type_shape_for_target(
    value_type: &BindingType,
    shape: BindingShape,
    resolved: &ResolvedTarget,
    allow_matrix_on_single_cell: bool,
) -> Result<(), String> {
    if let BindingType::Matrix(inner) = value_type
        && matches!(inner.as_ref(), BindingType::Matrix(_))
    {
        return Err("nested matrix binding types are not supported".to_owned());
    }
    if value_type.is_matrix() && shape.is_scalar() {
        return Err(format!(
            "type {} requires a matrix shape, found scalar",
            value_type.describe()
        ));
    }
    if let BindingShape::Matrix { rows, cols } = shape
        && (rows == Some(0) || cols == Some(0))
    {
        return Err("matrix dimensions must be greater than zero".to_owned());
    }
    let target_cells = resolved.cell_count();
    if resolved.is_single_cell() {
        if let BindingShape::Matrix {
            rows: Some(rows),
            cols: Some(cols),
        } = shape
            && !allow_matrix_on_single_cell
            && (rows != 1 || cols != 1)
        {
            return Err(format!(
                "target is a single cell but shape requires {rows}x{cols}"
            ));
        }
    } else {
        match shape {
            BindingShape::Scalar => {
                return Err(format!(
                    "scalar binding targets a {}x{} range",
                    resolved.rows, resolved.cols
                ));
            }
            BindingShape::Matrix { rows, cols } => {
                if let Some(rows) = rows
                    && rows != resolved.rows
                {
                    return Err(format!(
                        "shape requires {rows} rows but target has {} rows",
                        resolved.rows
                    ));
                }
                if let Some(cols) = cols
                    && cols != resolved.cols
                {
                    return Err(format!(
                        "shape requires {cols} columns but target has {} columns",
                        resolved.cols
                    ));
                }
            }
        }
    }
    if target_cells == 0 {
        return Err("target range has no cells".to_owned());
    }
    Ok(())
}

pub(super) fn diagnostic_for_target_error(
    binding_name: &str,
    is_input: bool,
    target: &BindingTarget,
    error: &TargetResolutionError,
) -> Diagnostic {
    let location = if is_input {
        DiagnosticLocation::input(binding_name)
    } else {
        DiagnosticLocation::input(format!("output:{binding_name}"))
    };
    let role = if is_input { "input" } else { "output" };
    let (code, severity) = match error {
        TargetResolutionError::AmbiguousDefinedName { .. } => {
            (codes::BIND_AMBIGUOUS, Severity::Error)
        }
        TargetResolutionError::UnboundedRange { .. } => {
            (codes::BIND_INVALID_SHAPE, Severity::Error)
        }
        _ => (codes::BIND_UNRESOLVED_TARGET, Severity::Error),
    };
    Diagnostic::new(
        code,
        severity,
        DiagnosticCategory::Binding,
        format!("{role} binding {binding_name:?} target {target}: {error}"),
        location,
    )
    .with_note(format!("binding target: {target}"))
}

fn non_empty_target_field(value: &str) -> bool {
    !value.trim().is_empty() && value.chars().count() <= 512 && !value.chars().any(char::is_control)
}

fn target_field_diagnostics(
    target: &BindingTarget,
    location: &DiagnosticLocation,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut push = |field: &str, reason: &str| {
        diagnostics.push(
            Diagnostic::error(
                codes::BIND_TARGET_FIELD,
                DiagnosticCategory::Binding,
                format!("binding target field {field:?} is invalid: {reason}"),
                location.clone(),
            )
            .with_note(format!("target kind: {}", target.kind_str()))
            .with_note(reason),
        );
    };
    match target {
        BindingTarget::Cell { sheet, .. }
        | BindingTarget::Range { sheet, .. }
        | BindingTarget::Spill { sheet, .. } => {
            if sheet.trim().is_empty() {
                push("sheet", "sheet name cannot be empty");
            }
        }
        BindingTarget::DefinedName { name, .. } => {
            if name.trim().is_empty() {
                push("name", "defined name cannot be empty");
            }
        }
        BindingTarget::TableRegion { table, .. } => {
            if table.trim().is_empty() {
                push("table", "table name cannot be empty");
            }
        }
        BindingTarget::WorkflowArgument {
            workflow,
            parameter,
            position,
        } => {
            if !non_empty_target_field(workflow) {
                push("workflow", "workflow name must be non-empty and bounded");
            }
            if !non_empty_target_field(parameter) {
                push("parameter", "argument name must be non-empty and bounded");
            }
            if *position == Some(u32::MAX) {
                push("position", "argument position is out of range");
            }
        }
        BindingTarget::ProcedureArgument {
            procedure,
            parameter,
            position,
        } => {
            if !non_empty_target_field(procedure) {
                push("procedure", "procedure name must be non-empty and bounded");
            }
            if !non_empty_target_field(parameter) {
                push("parameter", "argument name must be non-empty and bounded");
            }
            if *position == Some(u32::MAX) {
                push("position", "argument position is out of range");
            }
        }
        BindingTarget::PromptField { name, .. }
        | BindingTarget::MessageResponse { name, .. }
        | BindingTarget::HostInput { name, .. }
        | BindingTarget::FileInput { name, .. }
        | BindingTarget::MessageEvent { name } => {
            if !non_empty_target_field(name) {
                push("name", "name must be non-empty and bounded");
            }
            if let BindingTarget::HostInput {
                capability: Some(capability),
                ..
            } = target
                && !non_empty_target_field(capability)
            {
                push(
                    "capability",
                    "capability name must be non-empty and bounded",
                );
            }
            if let BindingTarget::FileInput {
                media_types,
                max_bytes,
                ..
            } = target
            {
                if media_types.iter().any(|media| media.trim().is_empty()) {
                    push("media_types", "media types cannot contain empty entries");
                }
                if *max_bytes == Some(0) {
                    push("max_bytes", "max_bytes must be greater than zero");
                }
            }
        }
        BindingTarget::FormField { form, field } => {
            if !non_empty_target_field(form) {
                push("form", "form name must be non-empty and bounded");
            }
            if !non_empty_target_field(field) {
                push("field", "field name must be non-empty and bounded");
            }
        }
        BindingTarget::WorkflowReturn { workflow } => {
            if !non_empty_target_field(workflow) {
                push("workflow", "workflow name must be non-empty and bounded");
            }
        }
        BindingTarget::ProcedureReturn { procedure } => {
            if !non_empty_target_field(procedure) {
                push("procedure", "procedure name must be non-empty and bounded");
            }
        }
    }
    diagnostics
}

pub(super) fn validate_target_role(
    name: &str,
    is_input: bool,
    target: &BindingTarget,
) -> Vec<Diagnostic> {
    let location = if is_input {
        DiagnosticLocation::input(name)
    } else {
        DiagnosticLocation::input(format!("output:{name}"))
    };
    let role = if is_input { "input" } else { "output" };
    let mut diagnostics = target_field_diagnostics(target, &location);
    let allowed = if is_input {
        target.is_input_allowed()
    } else {
        target.is_output_allowed()
    };
    if !allowed {
        diagnostics.push(
            Diagnostic::error(
                codes::BIND_TARGET_ROLE,
                DiagnosticCategory::Binding,
                format!(
                    "{role} binding {name:?} cannot use target kind {} ({target})",
                    target.kind_str()
                ),
                location,
            )
            .with_note(if is_input {
                "spill/return/message-event targets are output-only"
            } else {
                "workflow/prompt/form/host/file input targets are input-only"
            }),
        );
    }
    diagnostics
}

pub(super) fn validate_non_workbook_default(
    binding: &InputBinding,
    system: DateSystem,
) -> Result<(), ConversionError> {
    let Some(default) = &binding.default else {
        return Ok(());
    };
    match &binding.target {
        BindingTarget::FileInput {
            media_types,
            max_bytes,
            ..
        } => match default {
            InputValue::Blob(blob) => {
                let size = u64::try_from(blob.data.len()).unwrap_or(u64::MAX);
                if let Some(limit) = max_bytes
                    && size > *limit
                {
                    return Err(ConversionError::BlobTooLarge {
                        size,
                        limit: *limit,
                    });
                }
                if !media_types.is_empty() {
                    let accepted = blob.media_type.as_ref().is_some_and(|media| {
                        media_types
                            .iter()
                            .any(|allowed| allowed.eq_ignore_ascii_case(media))
                    });
                    if !accepted {
                        return Err(ConversionError::constraint(
                            "media_type",
                            format!(
                                "blob media type {:?} is not one of {media_types:?}",
                                blob.media_type
                            ),
                        ));
                    }
                }
                Ok(())
            }
            other => Err(ConversionError::TypeMismatch {
                expected: "blob".to_owned(),
                actual: other.kind_name(),
            }),
        },
        BindingTarget::FormField { .. } | BindingTarget::PromptField { .. } => {
            crate::value::validate_input_value(
                default,
                &binding.value_type,
                &binding.shape,
                &binding.constraints,
                system,
            )
        }
        _ => crate::value::validate_input_value(
            default,
            &binding.value_type,
            &binding.shape,
            &binding.constraints,
            system,
        ),
    }
}
