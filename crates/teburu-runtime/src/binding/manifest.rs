use super::{
    BINDING_MANIFEST_VERSION, BTreeSet, BindingConstraints, BindingManifest, BindingShape,
    BindingTarget, BindingType, DateSystem, Diagnostic, DiagnosticCategory, DiagnosticLocation,
    Limits, ResolvedTarget, Severity, Workbook, binding_location_for_input,
    binding_location_for_output, binding_name_error, codes, convert_input_to_cells,
    diagnostic_for_target_error, resolve_target, validate_non_workbook_default,
    validate_target_role, validate_type_shape, validate_type_shape_for_target,
};

/// Validates the workbook-independent structure of a binding manifest.
///
/// This checks the manifest version, binding naming rules (including the
/// reserved `teburu.` prefix), case-insensitive uniqueness across inputs and
/// outputs, constraint definitions, binding type/shape consistency, and input
/// default value kind/shape/constraints (using the 1900 date system; workbook
/// date-system-specific default validation happens in
/// [`validate_manifest_with_limits`]).
///
/// Target resolution against a specific workbook (sheet/name/table existence,
/// range geometry, formula protection, overlaps, and unused/blank warnings) is
/// performed only by [`validate_manifest_with_limits`].
#[must_use]
pub fn validate_manifest_structure(manifest: &BindingManifest) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    if manifest.version != BINDING_MANIFEST_VERSION {
        diagnostics.push(Diagnostic::error(
            codes::BIND_VERSION,
            DiagnosticCategory::Binding,
            format!(
                "unsupported binding manifest version {} (expected {})",
                manifest.version, BINDING_MANIFEST_VERSION
            ),
            DiagnosticLocation::input("manifest"),
        ));
    }

    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    for (is_input, name) in manifest
        .inputs
        .iter()
        .map(|input| (true, input.name.as_str()))
        .chain(
            manifest
                .outputs
                .iter()
                .map(|output| (false, output.name.as_str())),
        )
    {
        let role = if is_input { "input" } else { "output" };
        let location = if is_input {
            DiagnosticLocation::input(name)
        } else {
            DiagnosticLocation::input(format!("output:{name}"))
        };
        if let Some(reason) = binding_name_error(name) {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_INVALID_NAME,
                    DiagnosticCategory::Binding,
                    format!("{role} binding name {name:?} is invalid: {reason}"),
                    location.clone(),
                )
                .with_note(reason),
            );
        }
        if !seen_names.insert(name.to_lowercase()) {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_DUPLICATE_NAME,
                    DiagnosticCategory::Binding,
                    format!("binding name {name:?} is duplicated (names are case-insensitive)"),
                    location,
                )
                .with_note("binding names must be unique across all inputs and outputs"),
            );
        }
    }

    let validate_definition = |is_input: bool,
                               name: &str,
                               value_type: &BindingType,
                               shape: BindingShape,
                               constraints: &BindingConstraints|
     -> Vec<Diagnostic> {
        let mut found = Vec::new();
        let role = if is_input { "input" } else { "output" };
        let location = if is_input {
            DiagnosticLocation::input(name)
        } else {
            DiagnosticLocation::input(format!("output:{name}"))
        };
        if let Err(error) = constraints.validate() {
            found.push(
                Diagnostic::error(
                    codes::BIND_INVALID_CONSTRAINTS,
                    DiagnosticCategory::Binding,
                    format!("{role} binding {name:?} has invalid constraints: {error}"),
                    location.clone(),
                )
                .with_note(error.to_string()),
            );
        }
        if let BindingType::Matrix(inner) = value_type
            && matches!(inner.as_ref(), BindingType::Matrix(_))
        {
            found.push(
                Diagnostic::error(
                    codes::BIND_INVALID_SHAPE,
                    DiagnosticCategory::Binding,
                    format!(
                        "{role} binding {name:?}: nested matrix binding types are not supported"
                    ),
                    location.clone(),
                )
                .with_note("nested matrix binding types are not supported"),
            );
        }
        if value_type.is_matrix() && shape.is_scalar() {
            found.push(
                Diagnostic::error(
                    codes::BIND_INVALID_SHAPE,
                    DiagnosticCategory::Binding,
                    format!(
                        "{role} binding {name:?}: type {} requires a matrix shape, found scalar",
                        value_type.describe()
                    ),
                    location.clone(),
                )
                .with_note("matrix binding types require a matrix shape"),
            );
        }
        if let BindingShape::Matrix { rows, cols } = shape
            && (rows == Some(0) || cols == Some(0))
        {
            found.push(
                Diagnostic::error(
                    codes::BIND_INVALID_SHAPE,
                    DiagnosticCategory::Binding,
                    format!("{role} binding {name:?}: matrix dimensions must be greater than zero"),
                    location,
                )
                .with_note("matrix dimensions must be greater than zero"),
            );
        }
        found
    };

    for input in &manifest.inputs {
        diagnostics.extend(validate_definition(
            true,
            &input.name,
            &input.value_type,
            input.shape,
            &input.constraints,
        ));
        diagnostics.extend(validate_target_role(&input.name, true, &input.target));
        if input.target.is_workbook_target() && !input.target.is_input_allowed() {
            // role diagnostic already emitted
        }
        if let Some(default) = &input.default {
            let blob_target = matches!(input.target, BindingTarget::FileInput { .. });
            if !blob_target && input.shape.is_scalar() && !default.is_scalar() {
                diagnostics.push(Diagnostic::error(
                    codes::BIND_INVALID_DEFAULT,
                    DiagnosticCategory::Binding,
                    format!(
                        "input binding {:?} default has shape {} but binding expects scalar",
                        input.name,
                        default.kind_name()
                    ),
                    DiagnosticLocation::input(input.name.clone()),
                ));
            } else if let Err(error) = validate_non_workbook_default(input, DateSystem::Date1900)
                .or_else(|_| {
                    crate::value::validate_input_value(
                        default,
                        &input.value_type,
                        &input.shape,
                        &input.constraints,
                        DateSystem::Date1900,
                    )
                })
            {
                diagnostics.push(
                    Diagnostic::error(
                        codes::BIND_INVALID_DEFAULT,
                        DiagnosticCategory::Binding,
                        format!(
                            "input binding {:?} has invalid default value: {error}",
                            input.name
                        ),
                        DiagnosticLocation::input(input.name.clone()),
                    )
                    .with_note(error.to_string()),
                );
            }
        }
    }
    for output in &manifest.outputs {
        diagnostics.extend(validate_definition(
            false,
            &output.name,
            &output.value_type,
            output.shape,
            &output.constraints,
        ));
        diagnostics.extend(validate_target_role(&output.name, false, &output.target));
    }
    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}

/// Validates a manifest against `workbook` with explicit runtime limits.
///
/// Returns deterministically sorted and deduplicated diagnostics. Errors block
/// runtime construction; warnings are informational (overlaps, blank output
/// targets, unused inputs).
#[must_use]
pub fn validate_manifest_with_limits(
    manifest: &BindingManifest,
    workbook: &Workbook,
    limits: &Limits,
) -> Vec<Diagnostic> {
    struct Entry<'a> {
        role: &'static str,
        name: &'a str,
        resolved: &'a ResolvedTarget,
        is_input: bool,
    }

    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    if manifest.version != BINDING_MANIFEST_VERSION {
        diagnostics.push(Diagnostic::error(
            codes::BIND_VERSION,
            DiagnosticCategory::Binding,
            format!(
                "unsupported binding manifest version {} (expected {})",
                manifest.version, BINDING_MANIFEST_VERSION
            ),
            DiagnosticLocation::input("manifest"),
        ));
    }

    let mut seen_names: BTreeSet<String> = BTreeSet::new();
    let system = workbook.calc_settings().date_system();

    // Validate names/uniqueness across both lists first for deterministic
    // duplicate diagnostics.
    for (is_input, name) in manifest
        .inputs
        .iter()
        .map(|input| (true, input.name.as_str()))
        .chain(
            manifest
                .outputs
                .iter()
                .map(|output| (false, output.name.as_str())),
        )
    {
        let role = if is_input { "input" } else { "output" };
        let location = if is_input {
            DiagnosticLocation::input(name)
        } else {
            DiagnosticLocation::input(format!("output:{name}"))
        };
        if let Some(reason) = binding_name_error(name) {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_INVALID_NAME,
                    DiagnosticCategory::Binding,
                    format!("{role} binding name {name:?} is invalid: {reason}"),
                    location.clone(),
                )
                .with_note(reason),
            );
        }
        if !seen_names.insert(name.to_lowercase()) {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_DUPLICATE_NAME,
                    DiagnosticCategory::Binding,
                    format!("binding name {name:?} is duplicated (names are case-insensitive)"),
                    location,
                )
                .with_note("binding names must be unique across all inputs and outputs"),
            );
        }
    }

    let mut resolved_inputs: Vec<Option<ResolvedTarget>> =
        Vec::with_capacity(manifest.inputs.len());
    for input in &manifest.inputs {
        let location = DiagnosticLocation::input(input.name.clone());
        if let Err(error) = input.constraints.validate() {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_INVALID_CONSTRAINTS,
                    DiagnosticCategory::Binding,
                    format!(
                        "input binding {:?} has invalid constraints: {error}",
                        input.name
                    ),
                    location.clone(),
                )
                .with_note(error.to_string()),
            );
        }
        diagnostics.extend(validate_target_role(&input.name, true, &input.target));
        if !input.target.is_workbook_target() {
            diagnostics.extend(validate_target_role(&input.name, true, &input.target));
            if let Some(default) = &input.default {
                let blob_target = matches!(input.target, BindingTarget::FileInput { .. });
                if !blob_target && input.shape.is_scalar() && !default.is_scalar() {
                    diagnostics.push(Diagnostic::error(
                        codes::BIND_INVALID_DEFAULT,
                        DiagnosticCategory::Binding,
                        format!(
                            "input binding {:?} default has shape {} but binding expects scalar",
                            input.name,
                            default.kind_name()
                        ),
                        location.clone(),
                    ));
                } else if let Err(error) = validate_non_workbook_default(input, system) {
                    diagnostics.push(
                        Diagnostic::error(
                            codes::BIND_INVALID_DEFAULT,
                            DiagnosticCategory::Binding,
                            format!(
                                "input binding {:?} has invalid default value: {error}",
                                input.name
                            ),
                            location.clone(),
                        )
                        .with_note(error.to_string()),
                    );
                }
            }
            resolved_inputs.push(None);
            continue;
        }
        match resolve_target(workbook, &input.target) {
            Ok(resolved) => {
                let resolved_location = binding_location_for_input(&input.name, Some(&resolved));
                if let Err(reason) = validate_type_shape(&input.value_type, input.shape, &resolved)
                {
                    diagnostics.push(
                        Diagnostic::error(
                            codes::BIND_INVALID_SHAPE,
                            DiagnosticCategory::Binding,
                            format!("input binding {:?}: {reason}", input.name),
                            resolved_location.clone(),
                        )
                        .with_note(format!("target {input}", input = input.target)),
                    );
                }
                if resolved.cell_count() > limits.max_array_cells {
                    diagnostics.push(
                        Diagnostic::error(
                            codes::BIND_INVALID_SHAPE,
                            DiagnosticCategory::Binding,
                            format!(
                                "input binding {:?} targets {} cells, exceeding max_array_cells {}",
                                input.name,
                                resolved.cell_count(),
                                limits.max_array_cells
                            ),
                            resolved_location.clone(),
                        )
                        .with_note("bind a smaller rectangular range or increase the limit"),
                    );
                }
                if !input.overwrite.allows_formula_overwrite() {
                    let mut reported = 0usize;
                    let mut total = 0usize;
                    if let Some(sheet) = workbook.sheet(&resolved.sheet_id) {
                        for (addr, cell) in sheet.data().iter_range_compact(resolved.range) {
                            if cell.formula().is_some() {
                                total += 1;
                                if reported < 8 {
                                    diagnostics.push(
                                        Diagnostic::error(
                                            codes::BIND_FORMULA_PROTECTED,
                                            DiagnosticCategory::Binding,
                                            format!(
                                                "input binding {:?} targets formula cell {}!{}; set overwrite policy to allow formula overwrite explicitly",
                                                input.name, resolved.sheet_name, addr
                                            ),
                                            DiagnosticLocation::sheet_cell(
                                                resolved.sheet_name.clone(),
                                                addr,
                                            ),
                                        )
                                        .with_note(
                                            "use OverwritePolicy::AllowFormulaOverwrite for intentional what-if overlays",
                                        ),
                                    );
                                    reported += 1;
                                }
                            }
                        }
                    }
                    if total > reported {
                        diagnostics.push(
                            Diagnostic::error(
                                codes::BIND_FORMULA_PROTECTED,
                                DiagnosticCategory::Binding,
                                format!(
                                    "input binding {:?} targets {} more formula cell(s)",
                                    input.name,
                                    total - reported
                                ),
                                location.clone(),
                            )
                            .with_note("diagnostics for protected formula cells are capped at 8 per binding"),
                        );
                    }
                }
                if let Some(default) = &input.default {
                    if !input.target.is_spill()
                        && !matches!(input.target, BindingTarget::FileInput { .. })
                        && input.shape.is_scalar()
                        && !default.is_scalar()
                    {
                        diagnostics.push(
                            Diagnostic::error(
                                codes::BIND_INVALID_DEFAULT,
                                DiagnosticCategory::Binding,
                                format!(
                                    "input binding {:?} default has shape {} but binding expects scalar",
                                    input.name,
                                    default.kind_name()
                                ),
                                location.clone(),
                            ),
                        );
                    } else if let Err(error) = convert_input_to_cells(
                        default,
                        &input.value_type,
                        &input.shape,
                        &input.constraints,
                        resolved.rows,
                        resolved.cols,
                        system,
                        limits.max_array_cells,
                    ) {
                        diagnostics.push(
                            Diagnostic::error(
                                codes::BIND_INVALID_DEFAULT,
                                DiagnosticCategory::Binding,
                                format!(
                                    "input binding {:?} has invalid default value: {error}",
                                    input.name
                                ),
                                resolved_location.clone(),
                            )
                            .with_note(error.to_string()),
                        );
                    }
                }
                resolved_inputs.push(Some(resolved));
            }
            Err(error) => {
                diagnostics.push(diagnostic_for_target_error(
                    &input.name,
                    true,
                    &input.target,
                    &error,
                ));
                resolved_inputs.push(None);
            }
        }
    }

    let mut resolved_outputs: Vec<Option<ResolvedTarget>> =
        Vec::with_capacity(manifest.outputs.len());
    for output in &manifest.outputs {
        let location = binding_location_for_output(&output.name, None);
        if let Err(error) = output.constraints.validate() {
            diagnostics.push(
                Diagnostic::error(
                    codes::BIND_INVALID_CONSTRAINTS,
                    DiagnosticCategory::Binding,
                    format!(
                        "output binding {:?} has invalid constraints: {error}",
                        output.name
                    ),
                    location.clone(),
                )
                .with_note(error.to_string()),
            );
        }
        diagnostics.extend(validate_target_role(&output.name, false, &output.target));
        if !output.target.is_workbook_target() {
            resolved_outputs.push(None);
            continue;
        }
        match resolve_target(workbook, &output.target) {
            Ok(resolved) => {
                let resolved_location = binding_location_for_output(&output.name, Some(&resolved));
                if let Err(reason) = validate_type_shape_for_target(
                    &output.value_type,
                    output.shape,
                    &resolved,
                    output.target.is_spill(),
                ) {
                    diagnostics.push(
                        Diagnostic::error(
                            codes::BIND_INVALID_SHAPE,
                            DiagnosticCategory::Binding,
                            format!("output binding {:?}: {reason}", output.name),
                            resolved_location.clone(),
                        )
                        .with_note(format!("target {target}", target = output.target)),
                    );
                }
                if resolved.cell_count() > limits.max_array_cells {
                    diagnostics.push(Diagnostic::error(
                        codes::BIND_INVALID_SHAPE,
                        DiagnosticCategory::Binding,
                        format!(
                            "output binding {:?} targets {} cells, exceeding max_array_cells {}",
                            output.name,
                            resolved.cell_count(),
                            limits.max_array_cells
                        ),
                        resolved_location.clone(),
                    ));
                }
                // Output sanity: warn when every target cell is blank in the
                // base workbook.
                let stored = workbook
                    .sheet(&resolved.sheet_id)
                    .map_or(0, |sheet| sheet.data().keys_range(resolved.range).count());
                if stored == 0 {
                    diagnostics.push(
                        Diagnostic::new(
                            codes::BIND_OUTPUT_SANITY,
                            Severity::Warning,
                            DiagnosticCategory::Binding,
                            format!(
                                "output binding {:?} targets blank cells on {}; value will be empty until inputs/formulas populate them",
                                output.name, resolved.sheet_name
                            ),
                            resolved_location,
                        )
                        .with_note("output targets should normally point at formula or populated cells"),
                    );
                }
                resolved_outputs.push(Some(resolved));
            }
            Err(error) => {
                diagnostics.push(diagnostic_for_target_error(
                    &output.name,
                    false,
                    &output.target,
                    &error,
                ));
                resolved_outputs.push(None);
            }
        }
    }

    // Overlap warnings across all boundaries (independent of input/output
    // role, deterministic manifest order).
    let mut entries: Vec<Entry<'_>> = Vec::new();
    for (index, input) in manifest.inputs.iter().enumerate() {
        if let Some(Some(resolved)) = resolved_inputs.get(index) {
            entries.push(Entry {
                role: "input",
                name: &input.name,
                resolved,
                is_input: true,
            });
        }
    }
    for (index, output) in manifest.outputs.iter().enumerate() {
        if let Some(Some(resolved)) = resolved_outputs.get(index) {
            entries.push(Entry {
                role: "output",
                name: &output.name,
                resolved,
                is_input: false,
            });
        }
    }
    for left_index in 0..entries.len() {
        for right_index in (left_index + 1)..entries.len() {
            let left = &entries[left_index];
            let right = &entries[right_index];
            if left.resolved.overlaps(right.resolved) {
                let location = if left.is_input {
                    DiagnosticLocation::input(left.name)
                } else {
                    DiagnosticLocation::input(format!("output:{}", left.name))
                };
                diagnostics.push(
                    Diagnostic::new(
                        codes::BIND_OVERLAP,
                        Severity::Warning,
                        DiagnosticCategory::Binding,
                        format!(
                            "{} binding {:?} overlaps {} binding {:?} on {}",
                            left.role, left.name, right.role, right.name, left.resolved.sheet_name
                        ),
                        location,
                    )
                    .with_related(DiagnosticLocation::sheet_range(
                        left.resolved.sheet_name.clone(),
                        left.resolved.range,
                    ))
                    .with_related(DiagnosticLocation::sheet_range(
                        right.resolved.sheet_name.clone(),
                        right.resolved.range,
                    )),
                );
            }
        }
    }

    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}

/// Validates a binding manifest against a workbook using default limits.
///
/// # Examples
///
/// ```
/// use teburu_core::{
///     Sheet, SheetId, SheetKind, SheetName, Workbook, WorkbookId,
/// };
/// use teburu_runtime::{
///     BindingManifest, BindingTarget, BindingType, InputBinding, validate_manifest,
/// };
///
/// let workbook_id = WorkbookId::derive(&[b"manifest-example"]);
/// let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
/// let mut workbook = Workbook::new(workbook_id);
/// workbook
///     .add_sheet(Sheet::new(
///         sheet_id,
///         SheetName::new("Sheet1").expect("sheet name"),
///         SheetKind::Worksheet,
///     ))
///     .expect("sheet");
/// let manifest = BindingManifest::new().with_input(InputBinding::new(
///     "quantity",
///     BindingTarget::cell("Sheet1", "A1").expect("target"),
///     BindingType::Number,
/// ));
/// assert!(validate_manifest(&manifest, &workbook).is_empty());
/// ```
#[must_use]
pub fn validate_manifest(manifest: &BindingManifest, workbook: &Workbook) -> Vec<Diagnostic> {
    validate_manifest_with_limits(manifest, workbook, &Limits::default())
}
