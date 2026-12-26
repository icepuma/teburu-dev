use super::{
    AutomationPlan, BTreeMap, CliError, Component, EXIT_ERRORS, EXIT_OK, ExplainTarget,
    FacadeError, JsonLimits, LintConfig, Path, PathBuf, RecalcMode, Runtime, RuntimeOptions,
    ValidationMode, ValidationOptions, ValidationPolicy, Value, apply_input_document,
    apply_prefills, build_run_result, diagnostics_payload, drive_workflow, emit_bundle,
    export_bundle_json_bytes, export_bundle_ndjson, export_bundle_zip_bytes, fs,
    import_bundle_json_bytes, import_bundle_ndjson, import_bundle_zip_bytes, import_workbook_file,
    json, load_inputs_document, load_manifest, outcome_exit_code, parse_options, parse_policy,
    parse_str, parse_validation_mode, print_bundle_help, print_emit_help, print_explain_help,
    print_info_help, print_run_help, print_validate_help, read_file, report_value, write_binary,
    write_json_output,
};

pub(super) fn cmd_validate(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(
        args,
        &["--manifest", "--mode", "--output"],
        &["--strict", "--lenient", "--help", "-h"],
    )?;
    if options.flag("--help") || options.flag("-h") {
        print_validate_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let manifest_path = options.required(&["--manifest"], "--manifest <manifest.json>")?;
    let mode = parse_validation_mode(options.value(&["--mode"]))?;
    let policy = parse_policy(&options, ValidationPolicy::Strict)?;
    let imported = import_workbook_file(workbook_path)?;
    let manifest = load_manifest(manifest_path)?;
    let runtime = imported.runtime(manifest, RuntimeOptions::default())?;
    let mut runtime = Runtime::from_runtime(runtime);
    let validation_options = ValidationOptions {
        mode,
        policy,
        lints: LintConfig::recommended(),
    };
    let report = runtime.validate_with(validation_options)?;
    let output = options.value(&["--output"]).map(Path::new);
    write_json_output(&report_value(&report)?, output)?;
    Ok(if report.ok { EXIT_OK } else { EXIT_ERRORS })
}

pub(super) fn cmd_run(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(
        args,
        &[
            "--manifest",
            "--inputs",
            "--workflow",
            "--responses",
            "--prefill",
            "--output",
        ],
        &["--strict", "--lenient", "--help", "-h"],
    )?;
    if options.flag("--help") || options.flag("-h") {
        print_run_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let manifest_path = options.required(&["--manifest"], "--manifest <manifest.json>")?;
    let inputs_path = options.required(&["--inputs"], "--inputs <inputs.json>")?;
    let policy = parse_policy(&options, ValidationPolicy::Lenient)?;
    let imported = import_workbook_file(workbook_path)?;
    let manifest = load_manifest(manifest_path)?;
    let inputs_document = load_inputs_document(inputs_path)?;
    let runtime = Runtime::from_runtime(imported.runtime(
        manifest,
        RuntimeOptions::default().with_recalc_mode(RecalcMode::Manual),
    )?);
    let mut runtime = runtime;
    apply_input_document(&mut runtime, &inputs_document)?;
    runtime.recalculate()?;
    let output = options.value(&["--output"]).map(Path::new);

    if let Some(workflow_name) = options.value(&["--workflow"]) {
        let prefill = match options.value(&["--prefill"]) {
            Some(path) => AutomationPlan::from_file(Path::new(path))?,
            None => AutomationPlan::default(),
        };
        apply_prefills(&mut runtime, &prefill);
        let responses = match options.value(&["--responses"]) {
            Some(path) => AutomationPlan::from_file(Path::new(path))?,
            None => AutomationPlan::default(),
        };
        let outcome = drive_workflow(&mut runtime, workflow_name, &responses)?;
        let result = build_run_result(runtime.inner(), None, true)?;
        write_json_output(&result, output)?;
        return Ok(outcome_exit_code(outcome.state));
    }

    let validation_options = ValidationOptions {
        mode: ValidationMode::Full,
        policy,
        lints: LintConfig::recommended(),
    };
    let report = runtime.validate_with(validation_options)?;
    let result = build_run_result(runtime.inner(), Some(&report), report.outputs_allowed)?;
    write_json_output(&result, output)?;
    Ok(if report.ok { EXIT_OK } else { EXIT_ERRORS })
}

fn parse_target(target: &str) -> Result<ExplainTarget, CliError> {
    if let Some(name) = target.strip_prefix("output:") {
        if name.is_empty() {
            return Err(CliError::usage("--target output: requires an output name"));
        }
        return Ok(ExplainTarget::Output(name.to_owned()));
    }
    let Some((sheet, cell_text)) = target.rsplit_once('!') else {
        return Err(CliError::usage(
            "--target must be <sheet>!<cell> or output:<name>",
        ));
    };
    if sheet.is_empty() {
        return Err(CliError::usage("--target cell requires a sheet name"));
    }
    let cell = teburu::wire::runtime::parse_canonical_cell(cell_text)
        .map_err(|error| CliError::usage(format!("invalid --target cell: {error}")))?;
    Ok(ExplainTarget::Cell {
        sheet: sheet.to_owned(),
        cell,
    })
}

pub(super) fn cmd_explain(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(
        args,
        &[
            "--manifest",
            "--inputs",
            "--target",
            "--responses",
            "--prefill",
            "--output",
        ],
        &["--help", "-h"],
    )?;
    if options.flag("--help") || options.flag("-h") {
        print_explain_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let manifest_path = options.required(&["--manifest"], "--manifest <manifest.json>")?;
    let inputs_path = options.required(&["--inputs"], "--inputs <inputs.json>")?;
    let target_text = options.required(&["--target"], "--target <cell|output:name>")?;
    let target = parse_target(target_text)?;
    let imported = import_workbook_file(workbook_path)?;
    let manifest = load_manifest(manifest_path)?;
    let inputs_document = load_inputs_document(inputs_path)?;
    let mut runtime = Runtime::from_runtime(imported.runtime(manifest, RuntimeOptions::default())?);
    // Optional automation prefills are accepted for symmetry with `run`;
    // pending workflow responses have no effect because explain does not start
    // a workflow.
    if let Some(path) = options.value(&["--prefill"]) {
        let plan = AutomationPlan::from_file(Path::new(path))?;
        apply_prefills(&mut runtime, &plan);
    }
    if let Some(path) = options.value(&["--responses"]) {
        let _ = AutomationPlan::from_file(Path::new(path))?;
    }
    apply_input_document(&mut runtime, &inputs_document)?;
    runtime.recalculate()?;
    let explanation = match &target {
        ExplainTarget::Cell { sheet, cell } => runtime.explain_error(sheet, *cell),
        ExplainTarget::Output(name) => runtime.explain_output(name),
    };
    let found = explanation.is_some();
    let explanation_value = match explanation {
        Some(explanation) => {
            let envelope = teburu::wire::runtime::encode_error_explanation_json(&explanation)
                .map_err(FacadeError::from)?;
            let value = parse_str(&envelope, &JsonLimits::DEFAULT)?;
            value
                .as_object()
                .and_then(|object| object.get("payload"))
                .cloned()
                .ok_or_else(|| CliError::new("schema", "missing explanation payload"))?
        }
        None => Value::Null,
    };
    let result = json!({
        "schema": "teburu.cli.explain-result.v1",
        "schema_version": 1,
        "target": target_text,
        "found": found,
        "explanation": explanation_value,
    });
    let output = options.value(&["--output"]).map(Path::new);
    write_json_output(&result, output)?;
    Ok(if found { EXIT_OK } else { EXIT_ERRORS })
}

pub(super) fn cmd_info(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(args, &["--output"], &["--help", "-h"])?;
    if options.flag("--help") || options.flag("-h") {
        print_info_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let imported = import_workbook_file(workbook_path)?;
    let info = imported.info();
    let caps = imported.capabilities();
    let fidelity = imported.fidelity();
    let value = json!({
        "schema": "teburu.cli.info-result.v1",
        "schema_version": 1,
        "format": info.kind().as_str(),
        "namespace": info.namespace_flavor().as_str(),
        "extension_hint": info.extension_hint(),
        "workbook_part": info.workbook_part().as_str(),
        "content_type": info.workbook_content_type(),
        "f0_eligible": imported.is_f0_eligible(),
        "capabilities": {
            "part_count": caps.part_count,
            "relationship_part_count": caps.relationship_part_count,
            "worksheet_count": caps.worksheet_count,
            "opaque_part_count": caps.opaque_part_count(),
            "opaque_parts": caps.opaque_parts.iter().map(|part| part.as_str().to_owned()).collect::<Vec<_>>(),
            "has_vba_project": caps.has_vba_project,
            "has_external_links": caps.has_external_links,
            "has_tables": caps.has_tables,
            "has_charts": caps.has_charts,
            "has_drawings": caps.has_drawings,
            "has_pivot_tables": caps.has_pivot_tables,
            "has_pivot_caches": caps.has_pivot_caches,
            "has_slicers": caps.has_slicers,
            "has_connections": caps.has_connections,
            "has_query_tables": caps.has_query_tables,
            "has_comments": caps.has_comments,
            "has_threaded_comments": caps.has_threaded_comments,
            "has_signatures": caps.has_signatures,
            "has_custom_xml": caps.has_custom_xml,
            "has_active_x": caps.has_active_x,
            "has_web_extensions": caps.has_web_extensions,
            "has_opaque_parts": caps.has_opaque_parts(),
        },
        "fidelity": {
            "opaque_features": fidelity.opaque_features(),
            "edit_blockers": fidelity.edit_blockers(),
            "notes": fidelity.notes(),
        },
        "diagnostics": diagnostics_payload(imported.diagnostics())?,
    });
    let output = options.value(&["--output"]).map(Path::new);
    write_json_output(&value, output)?;
    Ok(EXIT_OK)
}

pub(super) fn cmd_emit(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(args, &["--output"], &["--help", "-h"])?;
    if options.flag("--help") || options.flag("-h") {
        print_emit_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let output_path = options.required(&["--output"], "--output <workbook.xlsx>")?;
    let imported = import_workbook_file(workbook_path)?;
    let emitted = imported.emit_borrowed()?;
    write_binary(output_path, &emitted.bytes)?;
    let value = json!({
        "schema": "teburu.cli.emit-result.v1",
        "schema_version": 1,
        "bytes": emitted.bytes.len(),
        "output_sha256": emitted.report.output_sha256,
        "f0_byte_identical": emitted.report.f0_byte_identical,
        "pass_through": emitted.report.pass_through,
        "preserved_opaque_features": emitted.report.preserved_opaque_features.len(),
        "vba_project_preserved": emitted.report.vba_project_preserved,
    });
    write_json_output(&value, None)?;
    Ok(EXIT_OK)
}

fn safe_relative_path(name: &str) -> Result<PathBuf, CliError> {
    if name.is_empty() || name.contains('\\') || name.starts_with('/') {
        return Err(CliError::new(
            "bundle",
            format!("unsafe bundle entry path {name:?}"),
        ));
    }
    let mut result = PathBuf::new();
    for component in Path::new(name).components() {
        match component {
            Component::Normal(part) => result.push(part),
            _ => {
                return Err(CliError::new(
                    "bundle",
                    format!("unsafe bundle entry path {name:?}"),
                ));
            }
        }
    }
    Ok(result)
}

fn write_directory_map(root: &Path, entries: &BTreeMap<String, Vec<u8>>) -> Result<(), CliError> {
    fs::create_dir_all(root).map_err(|error| {
        CliError::new(
            "io",
            format!("cannot create output directory {}: {error}", root.display()),
        )
    })?;
    for (name, bytes) in entries {
        let relative = safe_relative_path(name)?;
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                CliError::new(
                    "io",
                    format!("cannot create directory {}: {error}", parent.display()),
                )
            })?;
        }
        fs::write(&path, bytes).map_err(|error| {
            CliError::new("io", format!("cannot write {}: {error}", path.display()))
        })?;
    }
    Ok(())
}

fn read_regular_file_limited(
    path: &Path,
    max_bytes: usize,
    limit_name: &'static str,
) -> Result<Vec<u8>, CliError> {
    use std::io::Read as _;

    let metadata = fs::symlink_metadata(path).map_err(|error| {
        CliError::new("io", format!("cannot inspect {}: {error}", path.display()))
    })?;
    if !metadata.file_type().is_file() {
        return Err(CliError::new(
            "bundle",
            format!("bundle entry {} is not a regular file", path.display()),
        ));
    }
    if metadata.len() > max_bytes as u64 {
        return Err(CliError::new(
            "bundle",
            format!(
                "bundle entry {} ({} bytes) exceeds {limit_name} ({max_bytes} bytes)",
                path.display(),
                metadata.len()
            ),
        ));
    }
    let file = fs::File::open(path)
        .map_err(|error| CliError::new("io", format!("cannot read {}: {error}", path.display())))?;
    let mut bytes = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| CliError::new("io", format!("cannot read {}: {error}", path.display())))?;
    if bytes.len() > max_bytes {
        return Err(CliError::new(
            "bundle",
            format!(
                "bundle entry {} exceeds {limit_name} ({max_bytes} bytes)",
                path.display()
            ),
        ));
    }
    Ok(bytes)
}

fn read_directory_map(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, CliError> {
    let root_meta = fs::symlink_metadata(root).map_err(|_| {
        CliError::new(
            "bundle",
            format!("bundle directory {} does not exist", root.display()),
        )
    })?;
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return Err(CliError::new(
            "bundle",
            format!("bundle path {} must be a regular directory", root.display()),
        ));
    }
    let limits = teburu::wire::bundle::BundleLimits::default();
    let mut entries = BTreeMap::new();
    let mut total_bytes: u64 = 0;
    let mut total_blob_bytes: u64 = 0;
    let mut blob_count: usize = 0;
    let read_dir = fs::read_dir(root).map_err(|error| {
        CliError::new(
            "io",
            format!("cannot read bundle directory {}: {error}", root.display()),
        )
    })?;
    for entry in read_dir {
        let entry = entry.map_err(|error| CliError::new("io", error.to_string()))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| CliError::new("bundle", "non-UTF-8 bundle entry name"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| CliError::new("io", error.to_string()))?;
        let path = entry.path();
        if file_type.is_symlink() {
            return Err(CliError::new(
                "bundle",
                format!("symlink bundle entry is not allowed: {name:?}"),
            ));
        }
        if name == "blobs" && file_type.is_dir() {
            let blob_entries = fs::read_dir(&path).map_err(|error| {
                CliError::new(
                    "io",
                    format!("cannot read blobs directory {}: {error}", path.display()),
                )
            })?;
            for blob in blob_entries {
                let blob = blob.map_err(|error| CliError::new("io", error.to_string()))?;
                let blob_name = blob
                    .file_name()
                    .into_string()
                    .map_err(|_| CliError::new("bundle", "non-UTF-8 blob name"))?;
                let blob_type = blob
                    .file_type()
                    .map_err(|error| CliError::new("io", error.to_string()))?;
                let blob_path = blob.path();
                if blob_type.is_symlink() || !blob_type.is_file() {
                    return Err(CliError::new(
                        "bundle",
                        format!("unexpected nested entry in blobs directory: {blob_name:?}"),
                    ));
                }
                if entries.len() >= limits.max_zip_entries {
                    return Err(CliError::new(
                        "bundle",
                        format!(
                            "bundle directory exceeds max_zip_entries ({})",
                            limits.max_zip_entries
                        ),
                    ));
                }
                blob_count = blob_count.saturating_add(1);
                if blob_count > limits.max_blobs {
                    return Err(CliError::new(
                        "bundle",
                        format!("bundle directory exceeds max_blobs ({})", limits.max_blobs),
                    ));
                }
                let bytes =
                    read_regular_file_limited(&blob_path, limits.max_blob_bytes, "max_blob_bytes")?;
                total_blob_bytes = total_blob_bytes.saturating_add(bytes.len() as u64);
                if total_blob_bytes > limits.max_total_blob_bytes as u64 {
                    return Err(CliError::new(
                        "bundle",
                        format!(
                            "bundle blobs exceed max_total_blob_bytes ({})",
                            limits.max_total_blob_bytes
                        ),
                    ));
                }
                total_bytes = total_bytes.saturating_add(bytes.len() as u64);
                if total_bytes > limits.max_zip_uncompressed_bytes {
                    return Err(CliError::new(
                        "bundle",
                        format!(
                            "bundle directory exceeds max_zip_uncompressed_bytes ({})",
                            limits.max_zip_uncompressed_bytes
                        ),
                    ));
                }
                entries.insert(format!("blobs/{blob_name}"), bytes);
            }
        } else if file_type.is_file() {
            if entries.len() >= limits.max_zip_entries {
                return Err(CliError::new(
                    "bundle",
                    format!(
                        "bundle directory exceeds max_zip_entries ({})",
                        limits.max_zip_entries
                    ),
                ));
            }
            let bytes =
                read_regular_file_limited(&path, limits.max_bundle_bytes, "max_bundle_bytes")?;
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            if total_bytes > limits.max_zip_uncompressed_bytes {
                return Err(CliError::new(
                    "bundle",
                    format!(
                        "bundle directory exceeds max_zip_uncompressed_bytes ({})",
                        limits.max_zip_uncompressed_bytes
                    ),
                ));
            }
            entries.insert(name, bytes);
        } else {
            return Err(CliError::new(
                "bundle",
                format!("unexpected bundle container entry {name:?}"),
            ));
        }
    }
    Ok(entries)
}

fn parse_bundle_format(value: &str, allow_ndjson: bool) -> Result<&'static str, CliError> {
    match value {
        "json" => Ok("json"),
        "zip" => Ok("zip"),
        "ndjson" if allow_ndjson => Ok("ndjson"),
        other => Err(CliError::usage(format!(
            "invalid --format {other:?} (expected json{} or zip)",
            if allow_ndjson { ", ndjson" } else { "" }
        ))),
    }
}

pub(super) fn cmd_bundle_export(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(args, &["--output", "--format"], &["--help", "-h"])?;
    if options.flag("--help") || options.flag("-h") {
        print_bundle_help();
        return Ok(EXIT_OK);
    }
    let workbook_path = options.single_positional("workbook.xlsx")?;
    let output_path = options.required(&["--output"], "--output <path>")?;
    let format = parse_bundle_format(options.value(&["--format"]).unwrap_or("json"), true)?;
    let imported = import_workbook_file(workbook_path)?;
    let (bytes, entries) = match format {
        "json" => {
            let bytes = export_bundle_json_bytes(imported.document())?;
            let len = bytes.len();
            write_binary(output_path, &bytes)?;
            (len, 1usize)
        }
        "zip" => {
            let bytes = export_bundle_zip_bytes(imported.document())?;
            let len = bytes.len();
            write_binary(output_path, &bytes)?;
            (len, 1usize)
        }
        "ndjson" => {
            let map = export_bundle_ndjson(imported.document())?;
            let total: usize = map.values().map(Vec::len).sum();
            let entries = map.len();
            write_directory_map(Path::new(output_path), &map)?;
            (total, entries)
        }
        other => {
            return Err(CliError::usage(format!(
                "unsupported bundle export format {other:?}"
            )));
        }
    };
    let value = json!({
        "schema": "teburu.cli.bundle-export-result.v1",
        "schema_version": 1,
        "format": format,
        "entries": entries,
        "bytes": bytes,
        "output": output_path,
    });
    write_json_output(&value, None)?;
    Ok(EXIT_OK)
}

pub(super) fn cmd_bundle_import(args: &[String]) -> Result<u8, CliError> {
    let options = parse_options(args, &["--output", "--format"], &["--help", "-h"])?;
    if options.flag("--help") || options.flag("-h") {
        print_bundle_help();
        return Ok(EXIT_OK);
    }
    let bundle_path = options.single_positional("bundle")?;
    let output_path = options.required(&["--output"], "--output <workbook.xlsx>")?;
    let path = Path::new(bundle_path);
    let format = match options.value(&["--format"]) {
        Some(value) => parse_bundle_format(value, true)?,
        None => {
            if path.is_dir() {
                "ndjson"
            } else if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
            {
                "zip"
            } else {
                "json"
            }
        }
    };
    let restored = match format {
        "json" => {
            let bytes = read_file(bundle_path)?;
            import_bundle_json_bytes(&bytes)?
        }
        "zip" => {
            let bytes = read_file(bundle_path)?;
            import_bundle_zip_bytes(&bytes)?
        }
        "ndjson" => {
            let map = read_directory_map(path)?;
            import_bundle_ndjson(&map)?
        }
        other => {
            return Err(CliError::usage(format!(
                "unsupported bundle import format {other:?}"
            )));
        }
    };
    let emitted = emit_bundle(&restored)?;
    write_binary(output_path, &emitted.bytes)?;
    let value = json!({
        "schema": "teburu.cli.bundle-import-result.v1",
        "schema_version": 1,
        "format": format,
        "revision": restored.revision().get(),
        "read_only": restored.is_read_only(),
        "bytes": emitted.bytes.len(),
        "output_sha256": emitted.report.output_sha256,
        "f0_byte_identical": emitted.report.f0_byte_identical,
        "output": output_path,
    });
    write_json_output(&value, None)?;
    Ok(EXIT_OK)
}
