use super::*;

#[test]
fn input_values_document_roundtrip_and_validation() {
    let mut named = BTreeMap::new();
    named.insert("quantity".to_owned(), InputValue::Number(5.0));
    named.insert(
        "flags".to_owned(),
        InputValue::matrix_from_rows(vec![vec![InputValue::Bool(true), InputValue::Bool(false)]])
            .expect("matrix"),
    );
    let cells = vec![
        CellInput::new("Sheet1", addr("C1"), InputValue::Text("direct".to_owned())),
        CellInput::new("Sheet1", addr("C2"), InputValue::Integer(9)),
    ];
    let dto = teburu_wire::runtime::InputValuesDocumentDto::from_inputs(&named, &cells)
        .expect("document");
    assert_eq!(dto.schema, INPUTS_SCHEMA_ID);
    let json = dto.to_canonical_json_string().expect("json");
    let decoded = teburu_wire::runtime::InputValuesDocumentDto::from_json_str(&json)
        .expect("decode document");
    assert_eq!(decoded, dto);
    assert_eq!(decoded.named_inputs().expect("named"), named);
    assert_eq!(decoded.cell_inputs().expect("cells"), cells);

    let bad = r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{},"cells":[{"sheet":"Sheet1","cell":"c1","value":{"kind":"empty"}}]}"#;
    assert!(teburu_wire::runtime::InputValuesDocumentDto::from_json_str(bad).is_err());

    let unknown = r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{},"cells":[],"extra":1}"#;
    assert!(teburu_wire::runtime::InputValuesDocumentDto::from_json_str(unknown).is_err());
}

#[test]
fn validation_report_roundtrips_with_analysis_requests_and_summary() {
    let analysis = sample_error_analysis();
    let diagnostics = analysis.diagnostics.clone();
    let report = ValidationReport::build(
        ValidationMode::Full,
        ValidationPolicy::Lenient,
        diagnostics,
        Some(analysis),
        vec![InputRequest::new("ask", InputSpec::prompt("name", "Name"))],
        vec![CapabilityRequest::new(
            "fetch",
            CapabilityKind::EnvironmentLookup {
                name: "MODE".to_owned(),
            },
        )],
    );
    let json = encode_validation_report_json(&report).expect("encode report");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(VALIDATION_SCHEMA_ID)
    );
    let decoded = decode_validation_report_json(&json).expect("decode report");
    assert_eq!(decoded, report);
    assert_eq!(
        encode_validation_report_json(&decoded).expect("re-encode"),
        json
    );
    let dto = ValidationReportDto::from_json_str(&json).expect("dto");
    assert_eq!(dto.to_report().expect("domain"), report);
    assert_eq!(
        decode_validation_report_json_bytes(json.as_bytes()).expect("bytes"),
        report
    );

    assert_eq!(dto.summary.errors, 1);
    assert_eq!(dto.summary.error_cells, 2);
    assert_eq!(dto.summary.root_cause_cells, 1);
}

#[test]
fn validation_report_tampered_derived_fields_and_newer_version_rejected() {
    let report = ValidationReport::build(
        ValidationMode::StaticOnly,
        ValidationPolicy::Strict,
        Vec::new(),
        None,
        Vec::new(),
        Vec::new(),
    );
    let json = encode_validation_report_json(&report).expect("encode");
    let tampered = json.replacen("\"ok\":true", "\"ok\":false", 1);
    assert_ne!(tampered, json);
    assert!(matches!(
        decode_validation_report_json(&tampered).expect_err("tampered"),
        RuntimeWireError::InvalidValue { .. }
    ));
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_validation_report_json(&newer).expect_err("newer"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
    let unknown = json.replacen("\"ok\":true", "\"ok\":true,\"surprise\":1", 1);
    assert!(decode_validation_report_json(&unknown).is_err());
}
