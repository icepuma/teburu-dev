use super::*;

#[test]
fn explain_cell_output_and_not_found() {
    let temp = TempDir::new("explain");
    let workbook = temp.write("broken.xlsx", broken_xlsx_bytes());
    let manifest = temp.write_str(
        "manifest.json",
        &manifest_to_json(&broken_manifest()).expect("json"),
    );
    let inputs = temp.write_str("inputs.json", &inputs_json(2.0, 3.0));

    let cell = run_cli(&[
        "explain",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--target",
        "Sheet1!C1",
    ]);
    assert_eq!(cell.code, 0, "stderr: {}", cell.stderr);
    let value = cell.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.explain-result.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("found"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    let explanation = value
        .as_object()
        .and_then(|o| o.get("explanation"))
        .and_then(JsonValue::as_object)
        .expect("explanation");
    assert_eq!(
        explanation.get("error").and_then(JsonValue::as_str),
        Some("#DIV/0!")
    );
    assert_eq!(
        explanation.get("kind").and_then(JsonValue::as_str),
        Some("div0")
    );
    assert!(
        explanation
            .get("root_causes")
            .and_then(JsonValue::as_array)
            .is_some_and(|roots| !roots.is_empty())
    );

    let output = run_cli(&[
        "explain",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--target",
        "output:broken",
    ]);
    assert_eq!(output.code, 0, "stderr: {}", output.stderr);
    let value = output.json();
    let explanation = value
        .as_object()
        .and_then(|o| o.get("explanation"))
        .and_then(JsonValue::as_object)
        .expect("explanation");
    assert_eq!(
        explanation
            .get("target")
            .and_then(|t| t.get("kind"))
            .and_then(JsonValue::as_str),
        Some("output")
    );

    let not_error = run_cli(&[
        "explain",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--target",
        "Sheet1!A3",
    ]);
    assert_eq!(not_error.code, 1);
    let value = not_error.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("found"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );
    assert!(
        value
            .as_object()
            .and_then(|o| o.get("explanation"))
            .is_some_and(JsonValue::is_null)
    );

    let bad_target = run_cli(&[
        "explain",
        &workbook,
        "--manifest",
        &manifest,
        "--inputs",
        &inputs,
        "--target",
        "not-a-target",
    ]);
    assert_eq!(bad_target.code, 2);
    assert_eq!(
        bad_target
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("usage")
    );
}

#[test]
fn info_emit_and_bundle_export_import_roundtrips() {
    let temp = TempDir::new("bundle");
    let (workbook, manifest) = setup_quote(&temp);
    let original = quote_xlsx_bytes();

    let info = run_cli(&["info", &workbook]);
    assert_eq!(info.code, 0, "stderr: {}", info.stderr);
    let value = info.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.info-result.v1")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("format"))
            .and_then(JsonValue::as_str),
        Some("xlsx")
    );

    let emitted_path = temp.path("emitted.xlsx");
    let emitted = run_cli(&[
        "emit",
        &workbook,
        "--output",
        &emitted_path.to_string_lossy(),
    ]);
    assert_eq!(emitted.code, 0, "stderr: {}", emitted.stderr);
    assert_eq!(fs::read(&emitted_path).expect("emitted file"), original);
    assert_eq!(
        emitted
            .json()
            .as_object()
            .and_then(|o| o.get("f0_byte_identical"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    let json_bundle = temp.path("bundle.json");
    let exported_json = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &json_bundle.to_string_lossy(),
        "--format",
        "json",
    ]);
    assert_eq!(exported_json.code, 0, "stderr: {}", exported_json.stderr);
    assert_eq!(
        exported_json
            .json()
            .as_object()
            .and_then(|o| o.get("schema"))
            .and_then(JsonValue::as_str),
        Some("teburu.cli.bundle-export-result.v1")
    );
    let imported_path = temp.path("restored.json.xlsx");
    let imported = run_cli(&[
        "bundle",
        "import",
        &json_bundle.to_string_lossy(),
        "--output",
        &imported_path.to_string_lossy(),
    ]);
    assert_eq!(imported.code, 0, "stderr: {}", imported.stderr);
    assert_eq!(fs::read(&imported_path).expect("imported xlsx"), original);

    let zip_bundle = temp.path("bundle.zip");
    let exported_zip = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &zip_bundle.to_string_lossy(),
        "--format",
        "zip",
    ]);
    assert_eq!(exported_zip.code, 0, "stderr: {}", exported_zip.stderr);
    let restored_zip = temp.path("restored-zip.xlsx");
    let imported_zip = run_cli(&[
        "bundle",
        "import",
        &zip_bundle.to_string_lossy(),
        "--output",
        &restored_zip.to_string_lossy(),
    ]);
    assert_eq!(imported_zip.code, 0, "stderr: {}", imported_zip.stderr);
    assert_eq!(fs::read(&restored_zip).expect("zip restored"), original);

    let ndjson_dir = temp.path("bundle-ndjson");
    let exported_ndjson = run_cli(&[
        "bundle",
        "export",
        &workbook,
        "--output",
        &ndjson_dir.to_string_lossy(),
        "--format",
        "ndjson",
    ]);
    assert_eq!(
        exported_ndjson.code, 0,
        "stderr: {}",
        exported_ndjson.stderr
    );
    assert!(ndjson_dir.join("manifest.json").is_file());
    assert!(ndjson_dir.join("nodes.ndjson").is_file());
    assert!(ndjson_dir.join("blobs").is_dir());
    let restored_ndjson = temp.path("restored-ndjson.xlsx");
    let imported_ndjson = run_cli(&[
        "bundle",
        "import",
        &ndjson_dir.to_string_lossy(),
        "--output",
        &restored_ndjson.to_string_lossy(),
    ]);
    assert_eq!(
        imported_ndjson.code, 0,
        "stderr: {}",
        imported_ndjson.stderr
    );
    assert_eq!(
        fs::read(&restored_ndjson).expect("ndjson restored"),
        original
    );

    // Tampered bundle/missing blob fails closed with exit 2 JSON error.
    let tampered_path = temp.write_str(
        "tampered.json",
        r#"{"manifest":{},"package_entries":[],"nodes":[],"edges":[],"blobs":[]}"#,
    );
    let failed = run_cli(&[
        "bundle",
        "import",
        &tampered_path,
        "--output",
        &temp.path("nope.xlsx").to_string_lossy(),
    ]);
    assert_eq!(failed.code, 2);
    assert_eq!(
        failed
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("bundle")
    );

    // Missing output flag is usage error.
    let bad_args = run_cli(&["bundle", "export", &workbook]);
    assert_eq!(bad_args.code, 2);
    assert_eq!(
        bad_args
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("usage")
    );
    let _ = manifest;
}
