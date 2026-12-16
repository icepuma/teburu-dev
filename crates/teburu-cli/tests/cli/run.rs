use super::*;

#[test]
fn run_inputs_recalc_outputs_json_and_validation_policy() {
    let temp = TempDir::new("run");
    let (workbook, manifest) = setup_quote(&temp);
    let inputs = temp.write_str("inputs.json", &inputs_json(5.0, 4.0));
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    let value = output.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.run-result.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("ready")
    );
    let outputs = value
        .as_object()
        .and_then(|o| o.get("outputs"))
        .and_then(JsonValue::as_object)
        .expect("outputs");
    assert_eq!(
        outputs
            .get("total")
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_f64),
        Some(20.0)
    );
    assert_eq!(
        outputs
            .get("label")
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("low")
    );
    let validation = value
        .as_object()
        .and_then(|o| o.get("validation"))
        .and_then(JsonValue::as_object)
        .expect("validation");
    assert_eq!(
        validation.get("ok").and_then(JsonValue::as_bool),
        Some(true)
    );

    // Direct cell input combined with named inputs.
    let direct_inputs = r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"price":{"kind":"number","value":2.0}},"cells":[{"sheet":"Sheet1","cell":"A1","value":{"kind":"number","value":7.0}}]}"#;
    let direct_path = temp.write_str("direct-inputs.json", direct_inputs);
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &direct_path,
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    let value = output.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .and_then(|o| o.get("total"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_f64),
        Some(14.0)
    );

    // Broken workbook: lenient surfaces outputs alongside errors (exit 1);
    // strict blocks outputs (exit 1, outputs null).
    let broken = temp.write("broken.xlsx", broken_xlsx_bytes());
    let broken_manifest = temp.write_str(
        "broken-manifest.json",
        &manifest_to_json(&broken_manifest()).expect("json"),
    );
    let broken_inputs = temp.write_str("broken-inputs.json", &inputs_json(2.0, 3.0));
    let lenient = run_cli(&[
        "run",
        &broken,
        "--manifest",
        &broken_manifest,
        "--inputs",
        &broken_inputs,
    ]);
    assert_eq!(lenient.code, 1, "stderr: {}", lenient.stderr);
    let lenient_value = lenient.json();
    assert!(
        lenient_value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .is_some_and(JsonValue::is_object)
    );
    assert_eq!(
        lenient_value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .and_then(|o| o.get("broken"))
            .and_then(|o| o.get("kind"))
            .and_then(JsonValue::as_str),
        Some("error")
    );
    let strict = run_cli(&[
        "run",
        &broken,
        "--manifest",
        &broken_manifest,
        "--inputs",
        &broken_inputs,
        "--strict",
    ]);
    assert_eq!(strict.code, 1);
    let strict_value = strict.json();
    assert_eq!(
        strict_value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .and_then(JsonValue::as_str),
        None
    );
    assert!(
        strict_value
            .as_object()
            .and_then(|o| o.get("outputs"))
            .is_some_and(JsonValue::is_null)
    );

    // Bad input type is an API error (exit 2, stderr JSON kind runtime).
    let bad_inputs = temp.write_str(
        "bad-inputs.json",
        r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"quantity":{"kind":"text","value":"nope"}}}"#,
    );
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &bad_inputs,
    ]);
    assert_eq!(output.code, 2);
    let error = output.error_json();
    assert_eq!(
        error
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("runtime")
    );

    // Malformed inputs schema is an inputs error (exit 2).
    let malformed = temp.write_str(
        "malformed-inputs.json",
        r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{},"extra":1}"#,
    );
    let output = run_cli(&[
        "run",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &malformed,
    ]);
    assert_eq!(output.code, 2);
    let error = output.error_json();
    assert_eq!(
        error
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("inputs")
    );
}
