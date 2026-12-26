use super::*;

#[test]
fn cli_help_examples_match_documented_commands() {
    let docs = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/CLI.md"))
        .expect("docs/CLI.md");
    for command in ["validate", "run", "explain", "info", "emit"] {
        let help = run_cli(&[command, "--help"]);
        assert_eq!(help.code, 0, "{command} --help");
        assert!(
            help.stdout.contains(&format!("teburu {command} ")),
            "{command} help missing usage"
        );
        assert!(
            docs.contains(&format!("teburu {command} ")),
            "docs/CLI.md missing {command} usage example"
        );
    }
    let bundle_help = run_cli(&["bundle", "--help"]);
    assert_eq!(bundle_help.code, 0);
    for example in ["teburu bundle export", "teburu bundle import"] {
        assert!(bundle_help.stdout.contains(example));
        assert!(docs.contains(example));
    }
}

#[test]
fn help_version_and_error_reporting() {
    let help = run_cli(&["--help"]);
    assert_eq!(help.code, 0);
    assert!(help.stdout.contains("validate"));
    assert!(help.stdout.contains("run"));
    assert!(help.stdout.contains("explain"));
    assert!(help.stdout.contains("bundle export"));

    let validate_help = run_cli(&["validate", "--help"]);
    assert_eq!(validate_help.code, 0);
    assert!(validate_help.stdout.contains("--manifest"));

    let run_help = run_cli(&["run", "--help"]);
    assert_eq!(run_help.code, 0);
    for workflow in ["prompt", "form", "http", "host_object"] {
        assert!(run_help.stdout.contains(workflow));
    }

    let version = run_cli(&["--version"]);
    assert_eq!(version.code, 0);
    assert!(version.stdout.starts_with("teburu "));

    let unknown = run_cli(&["frobnicate"]);
    assert_eq!(unknown.code, 2);
    let value = unknown.error_json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.error.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("usage")
    );

    let missing = run_cli(&[
        "validate",
        "no-such-file.xlsx",
        "--manifest",
        "missing.json",
    ]);
    assert_eq!(missing.code, 2);
    assert_eq!(
        missing
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("io")
    );

    let temp = TempDir::new("bad-manifest");
    let workbook = temp.write("quote.xlsx", quote_xlsx_bytes());
    let bad_manifest = temp.write_str(
        "bad.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":2,"version":1,"inputs":[],"outputs":[]}"#,
    );
    let invalid = run_cli(&["validate", &workbook, "--manifest", &bad_manifest]);
    assert_eq!(invalid.code, 2);
    assert_eq!(
        invalid
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("schema")
    );
    let _ = Path::new(&workbook);
    let _ = Limits::default();
}

#[test]
fn run_remaining_capability_and_message_workflows() {
    let temp = TempDir::new("workflow-more");
    let (workbook, manifest, inputs) = workflow_setup(&temp);

    let message_responses = temp.write_str(
        "message-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"inputs":{"message":{"kind":"text","value":"ok"}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "message",
        &["--responses", &message_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("choice"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("ok")
    );

    let env_responses = temp.write_str(
        "env-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"environment":{"kind":"environment_lookup","value":"production"}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "environment",
        &["--responses", &env_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("env_value"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("production")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("env_present"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    let clip_responses = temp.write_str(
        "clip-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"clipboard":{"kind":"clipboard","text":"clip text","bytes_base64":"AQI="}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "clipboard",
        &["--responses", &clip_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("clipboard_text"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("clip text")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("clipboard_bytes"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(2)
    );

    let external_responses = temp.write_str(
        "external-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"external_data":{"kind":"external_data","payload_base64":"cGF5bG9hZA=="}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "external_data",
        &["--responses", &external_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("external_payload"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("payload")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("external_bytes"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(7)
    );

    let custom_responses = temp.write_str(
        "custom-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"custom":{"kind":"custom","value":{"kind":"integer","value":42}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "custom",
        &["--responses", &custom_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("custom_value"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(42)
    );
}

#[test]
fn validate_target_errors_unused_warning_and_reserved_manifest_names() {
    let temp = TempDir::new("validate-errors");
    let (workbook, manifest) = setup_quote(&temp);

    let missing_sheet_manifest = temp.write_str(
        "missing-sheet.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"x","target":{"kind":"cell","sheet":"Missing","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#,
    );
    let error = run_cli(&["validate", &workbook, "--manifest", &missing_sheet_manifest]);
    assert_eq!(error.code, 2);
    assert_eq!(
        error
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("runtime")
    );

    let reserved_manifest = temp.write_str(
        "reserved.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"teburu.reserved","target":{"kind":"cell","sheet":"Sheet1","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#,
    );
    let error = run_cli(&["validate", &workbook, "--manifest", &reserved_manifest]);
    assert_eq!(error.code, 2);
    assert_eq!(
        error
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("schema")
    );

    // Unused input binding produces a warning; validation still ok / exit 0.
    let warning_manifest = temp.write_str(
        "warning-manifest.json",
        &manifest_to_json(&quote_manifest().with_input(InputBinding::new(
            "unused",
            BindingTarget::cell("Sheet1", "E1").expect("target"),
            BindingType::Number,
        )))
        .expect("json"),
    );
    let report = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &warning_manifest,
        "--mode",
        "static",
    ]);
    assert_eq!(report.code, 0, "stderr: {}", report.stderr);
    let value = report.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("ok"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    let diagnostics = value
        .as_object()
        .and_then(|o| o.get("diagnostics"))
        .and_then(JsonValue::as_array)
        .expect("diagnostics");
    assert!(diagnostics.iter().any(|d| {
        d.as_object()
            .and_then(|o| o.get("code"))
            .and_then(JsonValue::as_str)
            == Some("TB-BIND-009")
    }));
    let _ = manifest;
}

#[test]
fn run_output_file_and_bundle_directory_missing_blob_fails_closed() {
    let temp = TempDir::new("output-and-bundle");
    let (workbook, manifest) = setup_quote(&temp);
    let inputs = temp.write_str("inputs.json", &inputs_json(3.0, 6.0));
    let result_path = temp.path("result.json");
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--output",
        &result_path.to_string_lossy(),
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    assert!(output.stdout.is_empty());
    let text = fs::read_to_string(&result_path).expect("result file");
    let value = parse_str(&text, &JsonLimits::DEFAULT).expect("result json");
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .and_then(|o| o.get("total"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_f64),
        Some(18.0)
    );

    // NDJSON export, remove a blob, and verify import fails closed with exit 2.
    let ndjson_dir = temp.path("bundle-dir");
    let exported = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &ndjson_dir.to_string_lossy(),
        "--format",
        "ndjson",
    ]);
    assert_eq!(exported.code, 0, "stderr: {}", exported.stderr);
    let blob_to_remove = fs::read_dir(ndjson_dir.join("blobs"))
        .expect("read blobs")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .next()
        .expect("blob file");
    fs::remove_file(blob_to_remove).expect("remove blob");
    let import_output = run_cli(&[
        "bundle",
        "import",
        &ndjson_dir.to_string_lossy(),
        "--output",
        &temp.path("out.xlsx").to_string_lossy(),
    ]);
    assert_eq!(import_output.code, 2);
    assert_eq!(
        import_output
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("bundle")
    );
}

#[test]
fn cli_quote_calculator_scenario_run_and_validate_parity() {
    let temp = TempDir::new("scenario-quote");
    let (workbook, manifest) = setup_quote(&temp);
    let inputs = temp.write_str("inputs.json", &inputs_json(10.0, 50.0));
    let validate = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &manifest,
        "--mode",
        "static",
    ]);
    assert_eq!(validate.code, 0, "stderr: {}", validate.stderr);
    let run = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
    ]);
    assert_eq!(run.code, 0, "stderr: {}", run.stderr);
    let value = run.json();
    let outputs = value
        .as_object()
        .and_then(|object| object.get("outputs"))
        .and_then(JsonValue::as_object)
        .expect("outputs");
    assert_eq!(
        outputs
            .get("total")
            .and_then(|value| value.as_object())
            .and_then(|object| object.get("value"))
            .and_then(JsonValue::as_f64),
        Some(500.0)
    );
    assert_eq!(
        outputs
            .get("label")
            .and_then(|value| value.as_object())
            .and_then(|object| object.get("value"))
            .and_then(JsonValue::as_str),
        Some("high")
    );
}

#[test]
fn cli_extended_manifest_invalid_target_role_is_schema_error() {
    let temp = TempDir::new("extended-manifest");
    let workbook = temp.write("quote.xlsx", quote_xlsx_bytes());
    let manifest = temp.write_str(
        "manifest.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"bad","target":{"kind":"spill","sheet":"Sheet1","anchor":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#,
    );
    let output = run_cli(&["validate", &workbook, "--manifest", &manifest]);
    assert_eq!(output.code, 2);
    let error = output.error_json();
    assert_eq!(
        error
            .as_object()
            .and_then(|object| object.get("error"))
            .and_then(|value| value.as_object())
            .and_then(|object| object.get("kind"))
            .and_then(JsonValue::as_str),
        Some("schema")
    );
}

#[cfg(unix)]
#[test]
fn bundle_directory_import_rejects_symlinks() {
    use std::os::unix::fs::symlink;

    let temp = TempDir::new("bundle-symlink");
    let (workbook, _) = setup_quote(&temp);
    let ndjson_dir = temp.path("bundle-dir");
    let exported = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &ndjson_dir.to_string_lossy(),
        "--format",
        "ndjson",
    ]);
    assert_eq!(exported.code, 0, "stderr: {}", exported.stderr);

    // Replace manifest.json with a symlink to a moved copy.
    let external_manifest = temp.path("external-manifest.json");
    fs::rename(ndjson_dir.join("manifest.json"), &external_manifest).expect("move manifest");
    symlink(&external_manifest, ndjson_dir.join("manifest.json")).expect("symlink manifest");
    let import_manifest = run_cli(&[
        "bundle",
        "import",
        &ndjson_dir.to_string_lossy(),
        "--output",
        &temp.path("out1.xlsx").to_string_lossy(),
    ]);
    assert_eq!(import_manifest.code, 2);
    assert_eq!(
        import_manifest
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("bundle")
    );

    // Restore regular manifest.json and replace one blob with a symlink.
    fs::remove_file(ndjson_dir.join("manifest.json")).expect("unlink manifest");
    fs::rename(&external_manifest, ndjson_dir.join("manifest.json")).expect("restore manifest");
    let blob_path = fs::read_dir(ndjson_dir.join("blobs"))
        .expect("read blobs")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .next()
        .expect("blob file");
    let external_blob = temp.path("external-blob");
    fs::rename(&blob_path, &external_blob).expect("move blob");
    symlink(&external_blob, &blob_path).expect("symlink blob");
    let import_blob = run_cli(&[
        "bundle",
        "import",
        &ndjson_dir.to_string_lossy(),
        "--output",
        &temp.path("out2.xlsx").to_string_lossy(),
    ]);
    assert_eq!(import_blob.code, 2);
    assert_eq!(
        import_blob
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("bundle")
    );
}
