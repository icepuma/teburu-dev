use super::*;

#[test]
fn manifest_roundtrip_all_binding_targets_types_constraints_defaults() {
    let manifest = sample_manifest();
    let json = encode_manifest_json(&manifest).expect("encode manifest");
    assert!(!json.contains('\n'));
    assert!(json.starts_with('{'));
    assert!(json.contains(&format!("\"schema\":\"{MANIFEST_SCHEMA_ID}\"")));
    assert!(json.contains("\"schema_version\":1"));
    assert!(json.contains("\"version\":1"));
    let decoded = decode_manifest_json(&json).expect("decode manifest");
    assert_eq!(decoded, manifest);
    assert_eq!(encode_manifest_json(&decoded).expect("re-encode"), json);
    assert_eq!(
        decode_manifest_json_bytes(&json.clone().into_bytes()).expect("bytes decode"),
        manifest
    );
    assert_eq!(
        encode_manifest_json_bytes(&manifest).expect("bytes encode"),
        json.as_bytes()
    );
}

#[test]
fn manifest_dto_fields_cover_all_options() {
    let manifest = sample_manifest();
    let dto = BindingManifestDto::from_manifest(&manifest).expect("dto");
    assert_eq!(dto.schema, MANIFEST_SCHEMA_ID);
    assert_eq!(dto.schema_version, MANIFEST_SCHEMA_VERSION);
    assert_eq!(dto.version, BINDING_MANIFEST_VERSION);
    assert_eq!(dto.inputs.len(), 4);
    assert_eq!(dto.outputs.len(), 2);
    assert_eq!(dto.inputs[0].description, "order quantity");
    assert!(matches!(
        dto.inputs[1].overwrite,
        teburu_wire::runtime::OverwritePolicyDto::AllowFormulaOverwrite
    ));
    assert!(dto.inputs[1].default.is_some());
    assert_eq!(dto.to_manifest().expect("domain"), manifest);
}

#[test]
fn manifest_canonical_encoding_is_key_order_independent() {
    let manifest = sample_manifest();
    let canonical = encode_manifest_json(&manifest).expect("canonical");
    let reordered = r#"{
      "outputs": [],
      "inputs": [],
      "version": 1,
      "schema_version": 1,
      "schema": "teburu.runtime.manifest.v1"
    }"#;
    let decoded = decode_manifest_json(reordered).expect("decode empty");
    assert!(decoded.inputs.is_empty());
    let reencoded = encode_manifest_json(&decoded).expect("encode empty");
    assert_eq!(
        reencoded,
        format!(
            "{{\"inputs\":[],\"outputs\":[],\"schema\":\"{MANIFEST_SCHEMA_ID}\",\"schema_version\":1,\"version\":1}}"
        )
    );
    assert_ne!(canonical, reencoded);
}

#[test]
fn manifest_unknown_fields_rejected_at_top_level_and_nested() {
    let manifest = sample_manifest();
    let json = encode_manifest_json(&manifest).expect("encode");
    let mut value = parse_str(&json, &Default::default()).expect("parse");
    value
        .as_object_mut()
        .expect("object")
        .insert("extra".to_owned(), JsonValue::Bool(true));
    let error = decode_manifest_json(&serde_json::to_string(&value).expect("json"))
        .expect_err("unknown top-level field");
    assert!(matches!(error, RuntimeWireError::Json { .. }), "{error:?}");

    let nested = json.replacen(
        "\"description\":\"order quantity\"",
        "\"description\":\"order quantity\",\"bogus\":1",
        1,
    );
    assert_ne!(nested, json);
    let error = decode_manifest_json(&nested).expect_err("unknown nested field");
    assert!(matches!(error, RuntimeWireError::Json { .. }), "{error:?}");
}

#[test]
fn manifest_newer_versions_and_wrong_schema_rejected() {
    let json = encode_manifest_json(&sample_manifest()).expect("encode");
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    let error = decode_manifest_json(&newer).expect_err("newer schema");
    assert!(matches!(
        error,
        RuntimeWireError::UnsupportedSchemaVersion {
            found: 2,
            supported: 1,
            ..
        }
    ));
    let zero = json.replacen("\"schema_version\":1", "\"schema_version\":0", 1);
    assert!(matches!(
        decode_manifest_json(&zero).expect_err("zero schema"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 0, .. }
    ));
    let wrong_schema = json.replacen(MANIFEST_SCHEMA_ID, "teburu.runtime.manifest.v9", 1);
    assert!(matches!(
        decode_manifest_json(&wrong_schema).expect_err("wrong schema"),
        RuntimeWireError::UnsupportedSchema { .. }
    ));
    let newer_manifest = json.replacen("\"version\":1", "\"version\":2", 1);
    assert!(matches!(
        decode_manifest_json(&newer_manifest).expect_err("newer manifest version"),
        RuntimeWireError::UnsupportedSchemaVersion { found: 2, .. }
    ));
}

#[test]
fn manifest_reserved_and_duplicate_names_rejected() {
    let workbook = quote_runtime();
    let _ = workbook;
    let reserved = BindingManifest::new().with_input(InputBinding::new(
        "teburu.internal",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::Number,
    ));
    let error = encode_manifest_json(&reserved).expect_err("reserved name");
    let RuntimeWireError::Validation { diagnostics, .. } = error else {
        panic!("expected validation error, got {error:?}");
    };
    assert!(diagnostics.iter().any(|d| d.code == "TB-BIND-002"));

    let duplicate = BindingManifest::new()
        .with_input(InputBinding::new(
            "Quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ));
    let error = encode_manifest_json(&duplicate).expect_err("duplicate name");
    let RuntimeWireError::Validation { diagnostics, .. } = error else {
        panic!("expected validation error, got {error:?}");
    };
    assert!(diagnostics.iter().any(|d| d.code == "TB-BIND-001"));
}

#[test]
fn manifest_invalid_defaults_constraints_and_canonical_addresses_rejected() {
    let bad_default = BindingManifest::new().with_input(
        InputBinding::new(
            "count",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Integer,
        )
        .with_default(InputValue::Text("not-integer".to_owned())),
    );
    assert!(matches!(
        encode_manifest_json(&bad_default).expect_err("bad default"),
        RuntimeWireError::Validation { .. }
    ));

    let bad_constraints = BindingManifest::new().with_input(
        InputBinding::new(
            "count",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        )
        .with_constraints(BindingConstraints::new().with_min(10.0).with_max(1.0)),
    );
    assert!(encode_manifest_json(&bad_constraints).is_err());

    let json = r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"q","target":{"kind":"cell","sheet":"Sheet1","cell":"a1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#;
    let error = decode_manifest_json(json).expect_err("non-canonical cell");
    assert!(matches!(error, RuntimeWireError::InvalidValue { .. }));
}

#[test]
fn manifest_migration_framework_reports_schema_and_version() {
    let value = parse_str(
        r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[],"outputs":[]}"#,
        &Default::default(),
    )
    .expect("parse");
    assert_eq!(
        manifest_schema_version(&value).expect("version"),
        MANIFEST_SCHEMA_VERSION
    );
    let migrated = migrate_manifest_to_current(value).expect("migrate current");
    assert_eq!(
        migrated
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(MANIFEST_SCHEMA_ID)
    );
    assert!(teburu_wire::runtime::MANIFEST_MIGRATIONS.is_empty());
    assert_eq!(
        teburu_wire::runtime::manifest_schema_id(),
        MANIFEST_SCHEMA_ID
    );
}

#[test]
fn protocol_input_specs_roundtrip_all_kinds() {
    let form = FormSpec::new("Customer details")
        .with_description("enter fields")
        .with_labels("Send", "Cancel")
        .with_field(
            FormFieldSpec::new("name", "Name", BindingType::Text)
                .with_constraints(BindingConstraints::new().with_min_length(1))
                .with_default(InputValue::Text("Ada".to_owned()))
                .with_description("full name"),
        )
        .with_field(
            FormFieldSpec::new("priority", "Priority", BindingType::Text)
                .with_options(["low", "normal", "high"])
                .optional()
                .with_default(InputValue::Text("normal".to_owned())),
        )
        .with_field(FormFieldSpec::new("notes", "Notes", BindingType::Text).multiline());

    let specs = vec![
        InputSpec::value("count", BindingType::Integer)
            .with_constraints(BindingConstraints::new().with_min(1.0).with_max(99.0))
            .with_default(InputValue::Integer(5))
            .with_description("how many"),
        InputSpec::prompt("name", "Enter your name"),
        InputSpec::prompt_titled("title_prompt", "Title", "Message"),
        InputSpec::message_button(
            "choice",
            "Proceed?",
            vec![
                MessageButton::new("yes", "Yes"),
                MessageButton::new("no", "No"),
            ],
        )
        .with_icon(MessageIcon::Question)
        .with_default_button("yes"),
        InputSpec::form("details", form),
        InputSpec::form_field(
            "single",
            FormFieldSpec::new("age", "Age", BindingType::Integer).optional(),
        ),
        InputSpec::file_blob("upload", ["text/plain", "application/pdf"]).with_max_bytes(1024),
        InputSpec::value("grid", BindingType::matrix(BindingType::Number))
            .with_shape(BindingShape::matrix_of(2, 2)),
    ];
    for spec in specs {
        let json = encode_input_spec_json(&spec).expect("encode spec");
        let value = parse_str(&json, &Default::default()).expect("parse");
        let object = value.as_object().expect("object");
        assert_eq!(
            object.get("schema").and_then(JsonValue::as_str),
            Some(PROTOCOL_SCHEMA_ID)
        );
        assert!(object.contains_key("payload"));
        let decoded = decode_input_spec_json(&json).expect("decode spec");
        assert_eq!(decoded, spec);
        assert_eq!(encode_input_spec_json(&decoded).expect("re-encode"), json);
        assert_eq!(
            decode_input_spec_json_bytes(&json.clone().into_bytes()).expect("bytes"),
            spec
        );
    }
}
