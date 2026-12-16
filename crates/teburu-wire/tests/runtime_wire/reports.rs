use super::*;

#[test]
fn error_analysis_explanation_and_diagnostics_roundtrip() {
    let analysis = sample_error_analysis();
    let json = encode_error_analysis_json(&analysis).expect("encode analysis");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(ERROR_ANALYSIS_SCHEMA_ID)
    );
    let decoded = decode_error_analysis_json(&json).expect("decode analysis");
    assert_eq!(decoded, analysis);
    assert_eq!(
        encode_error_analysis_json(&decoded).expect("re-encode"),
        json
    );
    assert_eq!(
        decode_error_analysis_json_bytes(json.as_bytes()).expect("bytes"),
        analysis
    );

    let explanation = sample_error_explanation();
    let json = encode_error_explanation_json(&explanation).expect("encode explanation");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(ERROR_EXPLANATION_SCHEMA_ID)
    );
    let decoded = decode_error_explanation_json(&json).expect("decode explanation");
    assert_eq!(decoded, explanation);
    assert_eq!(
        encode_error_explanation_json(&decoded).expect("re-encode"),
        json
    );
    assert_eq!(
        decode_error_explanation_json_bytes(json.as_bytes()).expect("bytes"),
        explanation
    );

    let diagnostics = analysis.diagnostics.clone();
    let json = encode_diagnostics_json(&diagnostics).expect("encode diagnostics");
    let parsed = parse_str(&json, &Default::default()).expect("parse");
    assert_eq!(
        parsed
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(DIAGNOSTICS_SCHEMA_ID)
    );
    assert_eq!(
        decode_diagnostics_json(&json).expect("decode diagnostics"),
        diagnostics
    );
    assert_eq!(
        decode_diagnostics_json_bytes(json.as_bytes()).expect("bytes"),
        diagnostics
    );
}

#[test]
fn codecs_fail_closed_on_garbage_truncated_and_limited_input() {
    let garbage = [
        "",
        "{",
        "[]",
        "null",
        "{\"schema\":1}",
        "{\"schema\":\"teburu.runtime.manifest.v1\"}",
        "{\"schema\":\"teburu.runtime.manifest.v1\",\"schema_version\":-1}",
        "{\"schema\":\"teburu.runtime.validation.v1\",\"schema_version\":1}",
    ];
    for input in garbage {
        assert!(decode_manifest_json(input).is_err(), "{input:?}");
        assert!(decode_input_spec_json(input).is_err(), "{input:?}");
        assert!(decode_validation_report_json(input).is_err(), "{input:?}");
        assert!(decode_session_export_json(input).is_err(), "{input:?}");
        assert!(decode_error_explanation_json(input).is_err(), "{input:?}");
    }
    let json = encode_manifest_json(&sample_manifest()).expect("encode");
    let tiny = RuntimeWireLimits {
        json: teburu_wire::JsonLimits {
            max_input_bytes: 10,
            max_depth: 128,
        },
        ..RuntimeWireLimits::DEFAULT
    };
    let error =
        BindingManifestDto::from_json_str_with_limits(&json, &tiny).expect_err("limit exceeded");
    assert!(matches!(error, RuntimeWireError::Json { .. }));
    assert!(decode_manifest_json(&json[..json.len() / 2]).is_err());
}

#[test]
fn manifest_all_table_regions_and_target_kinds_roundtrip() {
    let mut manifest = BindingManifest::new();
    for (name, target) in [
        (
            "cell_input",
            BindingTarget::cell("Sheet1", "A1").expect("cell"),
        ),
        (
            "range_input",
            BindingTarget::range("Sheet1", "A1:B2").expect("range"),
        ),
        ("name_input", BindingTarget::defined_name("GlobalName")),
        (
            "sheet_name_input",
            BindingTarget::defined_name_on("Sheet1", "LocalName"),
        ),
        (
            "all_input",
            BindingTarget::table_region("Table1", TableRegionKind::All),
        ),
        (
            "headers_input",
            BindingTarget::table_region("Table1", TableRegionKind::Headers),
        ),
        (
            "totals_input",
            BindingTarget::table_region("Table1", TableRegionKind::Totals),
        ),
    ] {
        manifest.add_input(InputBinding::new(name, target, BindingType::Any));
    }
    let json = encode_manifest_json(&manifest).expect("encode");
    let decoded = decode_manifest_json(&json).expect("decode");
    assert_eq!(decoded, manifest);
    assert_eq!(encode_manifest_json(&decoded).expect("reencode"), json);
}

#[test]
fn manifest_invalid_type_shape_combinations_and_constraint_bounds_rejected() {
    let nested = BindingManifest::new().with_input(InputBinding::new(
        "bad",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::matrix(BindingType::matrix(BindingType::Number)),
    ));
    assert!(matches!(
        encode_manifest_json(&nested).expect_err("nested matrix"),
        RuntimeWireError::Validation { .. }
    ));
    let scalar_shape = BindingManifest::new().with_input(
        InputBinding::new(
            "bad",
            BindingTarget::range("Sheet1", "A1:B2").expect("target"),
            BindingType::matrix(BindingType::Number),
        )
        .with_shape(BindingShape::Scalar),
    );
    assert!(encode_manifest_json(&scalar_shape).is_err());
    let zero_dims = BindingManifest::new().with_input(
        InputBinding::new(
            "bad",
            BindingTarget::range("Sheet1", "A1:B2").expect("target"),
            BindingType::matrix(BindingType::Number),
        )
        .with_shape(BindingShape::matrix_of(0, 2)),
    );
    assert!(encode_manifest_json(&zero_dims).is_err());
    let bad_lengths = BindingManifest::new().with_input(
        InputBinding::new(
            "bad",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Text,
        )
        .with_constraints(
            BindingConstraints::new()
                .with_min_length(10)
                .with_max_length(2),
        ),
    );
    assert!(encode_manifest_json(&bad_lengths).is_err());
    let empty_allowed = BindingManifest::new().with_input(
        InputBinding::new(
            "bad",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Text,
        )
        .with_constraints(BindingConstraints::new().with_allowed_values([""])),
    );
    assert!(encode_manifest_json(&empty_allowed).is_err());
}

#[test]
fn protocol_invalid_capability_policies_urls_and_unknown_variants_rejected() {
    let bad_http = CapabilityRequest::new(
        "fetch",
        CapabilityKind::Http(HttpRequestSpec::get("ftp://example.com/file")),
    );
    assert!(matches!(
        encode_capability_request_json(&bad_http).expect_err("ftp url"),
        RuntimeWireError::InvalidValue { .. }
    ));
    let zero_timeout = CapabilityRequest::new(
        "fetch",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com").with_timeout_ms(0)),
    );
    assert!(encode_capability_request_json(&zero_timeout).is_err());
    let mut empty_allow = CapabilityRequest::new(
        "vfs",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/a".to_owned(),
        }),
    );
    empty_allow.policy.allowlist = vec!["  ".to_owned()];
    assert!(encode_capability_request_json(&empty_allow).is_err());
    let mut zero_max = CapabilityRequest::new(
        "vfs",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/a".to_owned(),
        }),
    );
    zero_max.policy.max_bytes = Some(0);
    assert!(encode_capability_request_json(&zero_max).is_err());

    let unknown_cap_kind = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"id":"x","kind":{"kind":"teleport"},"policy":{"allowlist":[],"require_consent":true,"max_bytes":null,"timeout_ms":null,"allow_redirects":false},"description":"","origin":null}}"#;
    assert!(decode_capability_request_json(unknown_cap_kind).is_err());

    let valid = encode_capability_request_json(&CapabilityRequest::new(
        "env",
        CapabilityKind::EnvironmentLookup {
            name: "MODE".to_owned(),
        },
    ))
    .expect("encode valid");
    let unknown_field = valid.replacen("\"origin\":null", "\"origin\":null,\"extra\":1", 1);
    assert!(decode_capability_request_json(&unknown_field).is_err());
    let newer = valid.replacen("\"schema_version\":1", "\"schema_version\":3", 1);
    assert!(matches!(
        decode_capability_request_json(&newer).expect_err("newer"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 3, .. }
    ));
}

#[test]
fn protocol_message_event_severities_and_invalid_form_definitions() {
    for (event, severity) in [
        (MessageEvent::info("i"), "info"),
        (MessageEvent::warning("w"), "warning"),
        (MessageEvent::error("e"), "error"),
    ] {
        let json = encode_message_event_json(&event).expect("encode message");
        assert!(json.contains(&format!("\"severity\":\"{severity}\"")));
        assert_eq!(decode_message_event_json(&json).expect("decode"), event);
    }
    let bad_message = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"title":null,"text":"x","buttons":[],"icon":"none","severity":"fatal","render_hint":null}}"#;
    assert!(decode_message_event_json(bad_message).is_err());

    let bad_form = r#"{"schema":"teburu.runtime.protocol.v1","schema_version":1,"payload":{"title":"F","description":"","fields":[{"name":"a","label":"A","value_type":{"kind":"matrix","element":{"kind":"number"}},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"required":true,"default":null,"options":[],"multiline":false,"description":""}],"submit_label":"Submit","cancel_label":"Cancel"}}"#;
    assert!(decode_form_spec_json(bad_form).is_err());
}

#[test]
fn session_export_and_snapshot_reject_unknown_fields_newer_versions_and_invalid_values() {
    let mut runtime = quote_runtime();
    runtime.recalculate().expect("recalc");
    let json = encode_session_snapshot_json(&runtime).expect("snapshot");
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_session_snapshot_json(&newer).expect_err("newer snapshot"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
    let unknown = json.replacen('{', "{\"extra\":1,", 1);
    assert!(decode_session_snapshot_json(&unknown).is_err());
    let bad_cell = r#"{"schema":"teburu.runtime.session-snapshot.v1","schema_version":1,"state":"ready","base_revision":0,"working_revision":0,"recalc_generation":0,"dirty":true,"inputs":{},"direct_inputs":[{"sheet_id":"bad","cell":"a1","value":{"kind":"empty"}}],"outputs":null,"pending_inputs":[],"pending_capabilities":[],"messages":[],"workflow_outputs":{},"diagnostics":[],"error_analysis":null}"#;
    assert!(decode_session_snapshot_json(bad_cell).is_err());

    let export = SessionExport {
        state: SessionState::Ready,
        inputs: BTreeMap::new(),
        outputs: BTreeMap::new(),
        pending_inputs: Vec::new(),
        pending_capabilities: Vec::new(),
        messages: Vec::new(),
        workflow_outputs: BTreeMap::new(),
        diagnostics: Vec::new(),
        base_revision: Revision::new(0),
        working_revision: Revision::new(0),
        dirty: false,
    };
    let export_json = encode_session_export_json(&export).expect("export");
    let with_output = export_json.replacen(
        "\"outputs\":{}",
        "\"outputs\":{\"bad\":{\"kind\":\"error\",\"value\":\"#NOPE\"}}",
        1,
    );
    assert!(decode_session_export_json(&with_output).is_err());
    let newer = export_json.replacen("\"schema_version\":1", "\"schema_version\":9", 1);
    assert!(decode_session_export_json(&newer).is_err());
}

#[test]
fn session_summary_validation_rejects_inconsistent_counts_and_waiting_states() {
    let mut summary = SessionSummaryDto {
        schema: SESSION_SUMMARY_SCHEMA_ID.to_owned(),
        schema_version: 1,
        state: teburu_wire::runtime::SessionStateDto::Ready,
        base_revision: 1,
        working_revision: 2,
        recalc_generation: 3,
        dirty: false,
        input_count: 0,
        output_count: 0,
        pending_input_count: 0,
        pending_capability_count: 0,
        message_count: 0,
        workflow_output_count: 0,
        diagnostic_count: 0,
        error_count: 0,
        warning_count: 0,
    };
    summary.to_canonical_json_string().expect("valid summary");
    summary.state = teburu_wire::runtime::SessionStateDto::InputRequired;
    assert!(summary.validate().is_err());
    summary.pending_input_count = 1;
    summary.to_canonical_json_string().expect("valid waiting");
    summary.error_count = 2;
    summary.diagnostic_count = 1;
    assert!(summary.validate().is_err());
    summary.warning_count = 2;
    assert!(summary.validate().is_err());
    summary.schema_version = 2;
    assert!(matches!(
        summary.to_canonical_json_string().expect_err("version"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
}

#[test]
fn validation_report_static_mode_and_inconsistent_summary_rejected() {
    let report = ValidationReport::build(
        ValidationMode::StaticOnly,
        ValidationPolicy::Strict,
        vec![Diagnostic::warning(
            "TB-LINT-001",
            DiagnosticCategory::Validation,
            "empty reference",
            DiagnosticLocation::sheet_cell("Sheet1", addr("A1")),
        )],
        None,
        Vec::new(),
        Vec::new(),
    );
    let json = encode_validation_report_json(&report).expect("report");
    let decoded = decode_validation_report_json(&json).expect("decode");
    assert_eq!(decoded, report);
    assert_eq!(decoded.summary.warnings, 1);
    let bad_summary = json.replacen("\"warnings\":1", "\"warnings\":0", 1);
    assert!(matches!(
        decode_validation_report_json(&bad_summary).expect_err("summary mismatch"),
        RuntimeWireError::InvalidValue { .. }
    ));
}

#[test]
fn error_explanation_and_diagnostics_reject_bad_error_literals_and_unknown_fields() {
    let explanation = sample_error_explanation();
    let json = encode_error_explanation_json(&explanation).expect("encode");
    let bad_error = json.replacen("#DIV/0!", "#NOPE!", 1);
    assert!(decode_error_explanation_json(&bad_error).is_err());
    let unknown = json.replacen("\"notes\":", "\"extra\":true,\"notes\":", 1);
    assert!(decode_error_explanation_json(&unknown).is_err());

    let diagnostics = sample_error_analysis().diagnostics;
    let json = encode_diagnostics_json(&diagnostics).expect("encode diagnostics");
    let unknown = json.replacen("\"diagnostics\":", "\"extra\":1,\"diagnostics\":", 1);
    assert!(decode_diagnostics_json(&unknown).is_err());
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        decode_diagnostics_json(&newer).expect_err("newer"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
    let bad_category = json.replacen("\"category\":\"runtime\"", "\"category\":\"madeup\"", 1);
    assert!(decode_diagnostics_json(&bad_category).is_err());
}

#[test]
fn runtime_wire_limits_enforce_base64_and_json_depth() {
    let blob = InputValue::Blob(BlobValue::new("x.bin", vec![1, 2, 3, 4, 5, 6]));
    let json = encode_input_value_json(&blob).expect("blob json");
    let limits = RuntimeWireLimits {
        base64: teburu_wire::Base64Limits {
            max_encoded_bytes: 4,
            max_decoded_bytes: 2,
        },
        ..RuntimeWireLimits::DEFAULT
    };
    let value = parse_str(&json, &limits.json).expect("parse");
    let payload = value
        .as_object()
        .and_then(|object| object.get("payload"))
        .cloned()
        .expect("payload");
    let dto: InputValueDto = serde_json::from_value(payload).expect("deserialize dto");
    assert!(matches!(
        dto.to_input_value_with_limits(&limits)
            .expect_err("base64 limit"),
        RuntimeWireError::Base64 { .. }
    ));
    let shallow = RuntimeWireLimits {
        json: teburu_wire::JsonLimits {
            max_input_bytes: 1024 * 1024,
            max_depth: 1,
        },
        ..RuntimeWireLimits::DEFAULT
    };
    assert!(matches!(
        BindingManifestDto::from_json_str_with_limits(
            &encode_manifest_json(&sample_manifest()).expect("manifest"),
            &shallow
        )
        .expect_err("depth"),
        RuntimeWireError::Json { .. }
    ));
}

#[test]
fn input_values_document_newer_version_and_bad_values_rejected() {
    let dto = teburu_wire::runtime::InputValuesDocumentDto::from_inputs(
        &BTreeMap::from([("x".to_owned(), InputValue::Integer(1))]),
        &[],
    )
    .expect("doc");
    let json = dto.to_canonical_json_string().expect("json");
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        teburu_wire::runtime::InputValuesDocumentDto::from_json_str(&newer).expect_err("newer"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
    let wrong_kind = json.replacen(
        "\"x\":{\"kind\":\"integer\",\"value\":1}",
        "\"x\":{\"kind\":\"blob\",\"name\":\"b\",\"media_type\":null,\"data_base64\":\"!!!!\"}",
        1,
    );
    assert!(teburu_wire::runtime::InputValuesDocumentDto::from_json_str(&wrong_kind).is_err());
    let matrix_mismatch = r#"{"schema":"teburu.runtime.inputs.v1","schema_version":1,"inputs":{"x":{"kind":"matrix","rows":2,"cols":2,"values":[{"kind":"empty"}]}}}"#;
    assert!(teburu_wire::runtime::InputValuesDocumentDto::from_json_str(matrix_mismatch).is_err());
}
