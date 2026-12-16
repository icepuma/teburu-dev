use super::*;

#[test]
fn validate_full_static_policy_and_errors() {
    let temp = TempDir::new("validate");
    let (workbook, manifest) = setup_quote(&temp);
    let inputs = temp.write_str("inputs.json", &inputs_json(5.0, 4.0));

    let output = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &manifest,
        "--mode",
        "full",
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    let value = output.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.runtime.validation.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("ok"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("mode"))
            .and_then(JsonValue::as_str),
        Some("full")
    );

    let output = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &manifest,
        "--mode=static",
        "--lenient",
        "--output",
        &temp.path("report.json").to_string_lossy(),
    ]);
    assert_eq!(output.code, 0);
    assert!(output.stdout.is_empty());
    let report_text = fs::read_to_string(temp.path("report.json")).expect("report file");
    let report = parse_str(&report_text, &JsonLimits::DEFAULT).expect("report json");
    assert_eq!(
        report
            .as_object()
            .and_then(|o| o.get("mode"))
            .and_then(JsonValue::as_str),
        Some("static_only")
    );

    // Syntax error formula is caught by static validation.
    let opaque = temp.write("opaque.xlsx", opaque_xlsx_bytes());
    let opaque_manifest = temp.write_str(
        "opaque-manifest.json",
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[],"outputs":[{"name":"bad","target":{"kind":"cell","sheet":"Sheet1","cell":"A1"},"value_type":{"kind":"any"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"description":""}]}"#,
    );
    let output = run_cli(&[
        "validate",
        &opaque,
        "--manifest",
        &opaque_manifest,
        "--mode",
        "static",
        "--strict",
    ]);
    assert_eq!(output.code, 1, "stderr: {}", output.stderr);
    let value = output.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("ok"))
            .and_then(JsonValue::as_bool),
        Some(false)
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
            .is_some_and(|code| code.starts_with("TB-CALC-FORMULA"))
    }));

    // Error workbook strict vs lenient policy changes outputs_allowed.
    let broken = temp.write("broken.xlsx", broken_xlsx_bytes());
    let broken_manifest = temp.write_str(
        "broken-manifest.json",
        &manifest_to_json(&broken_manifest()).expect("json"),
    );
    let strict = run_cli(&[
        "validate",
        &broken,
        "--manifest",
        &broken_manifest,
        "--strict",
    ]);
    assert_eq!(strict.code, 1);
    let strict_value = strict.json();
    assert_eq!(
        strict_value
            .as_object()
            .and_then(|o| o.get("outputs_allowed"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    let lenient = run_cli(&[
        "validate",
        &broken,
        "--manifest",
        &broken_manifest,
        "--lenient",
    ]);
    assert_eq!(lenient.code, 1);
    let lenient_value = lenient.json();
    assert_eq!(
        lenient_value
            .as_object()
            .and_then(|o| o.get("outputs_allowed"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    // Inputs flag is not used by validate; bad mode/args are deterministic usage errors.
    let output = run_cli(&[
        "validate",
        &workbook,
        "--manifest",
        &manifest,
        "--mode",
        "wild",
    ]);
    assert_eq!(output.code, 2);
    let error = output.error_json();
    assert_eq!(
        error
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.error.v1")
    );
    assert_eq!(
        error
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("usage")
    );
    let _ = inputs;
}
