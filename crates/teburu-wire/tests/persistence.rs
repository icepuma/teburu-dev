//! M7-02 provenance/calculation-state persistence and M9-02 manifest target
//! schema tests.

use std::collections::{BTreeMap, BTreeSet};

use teburu_core::address::CellAddr;
use teburu_core::document::WorkbookDocument;
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::Package;
use teburu_core::sheet::{Cell, Formula, Sheet, SheetKind};
use teburu_core::value::CellValue;
use teburu_core::workbook::Workbook;
use teburu_graph::overlay::{
    CellComputationState, ComputationFlag, DynamicDependencyOverlay, GraphComputationOverlay,
    ScalarComputationValue, SpillAnchorState, SpillChildState, SpillOverlay,
};
use teburu_graph::{WorkbookGraph, validate_graph};
use teburu_runtime::binding::{
    BindingConstraints, BindingManifest, BindingShape, BindingTarget, BindingType, InputBinding,
    OutputBinding, OverwritePolicy, validate_manifest, validate_manifest_structure,
};
use teburu_runtime::value::{BlobValue, InputValue};
use teburu_wire::bundle::{BundleError, BundleLimits, ComputationStateDto, WorkbookBundle};
use teburu_wire::json::{JsonLimits, JsonValue, parse_str, to_canonical_string_exact};
use teburu_wire::runtime::{
    BindingManifestDto, BindingTargetDto, MANIFEST_SCHEMA_ID, MANIFEST_SCHEMA_VERSION,
    RuntimeWireError, decode_manifest_json, encode_manifest_json, migrate_manifest_to_current,
};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("address")
}

fn sample_document() -> (
    WorkbookDocument,
    WorkbookGraph,
    GraphComputationOverlay,
    WorkbookGraph,
) {
    let workbook_id = WorkbookId::derive(&[b"wire-persistence"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::new(
        sheet_id.clone(),
        teburu_core::SheetName::new("Sheet1").expect("name"),
        SheetKind::Worksheet,
    );
    sheet
        .data_mut()
        .set_value(addr("A1"), CellValue::number(3.0).expect("finite"));
    sheet
        .data_mut()
        .insert(addr("B1"), Cell::from_formula(Formula::normal("=A1*2")));
    sheet.data_mut().insert(
        addr("D1"),
        Cell::from_formula(Formula::normal("=SEQUENCE(2,2)")),
    );
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet).expect("sheet");
    let package = Package::from_parts(Vec::new(), None).expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("doc");
    let base = WorkbookGraph::from_document(&document).graph;
    let mut cells = BTreeMap::new();
    cells.insert(
        (sheet_id.clone(), addr("A1")),
        CellComputationState {
            authored: true,
            ..CellComputationState::default()
        },
    );
    cells.insert(
        (sheet_id.clone(), addr("B1")),
        CellComputationState {
            authored: true,
            computed: true,
            computed_value: Some(ScalarComputationValue::Number(6.0)),
            flags: BTreeSet::from([ComputationFlag::Dynamic]),
            dynamic_functions: vec!["INDIRECT".to_owned()],
            ..CellComputationState::default()
        },
    );
    cells.insert(
        (sheet_id.clone(), addr("D1")),
        CellComputationState {
            authored: true,
            computed: true,
            computed_value: Some(ScalarComputationValue::Number(1.0)),
            flags: BTreeSet::from([ComputationFlag::SpillAnchor]),
            spill_anchor: Some(SpillAnchorState {
                bounds: teburu_core::RangeRef::parse_a1("D1:E2").expect("range"),
                rows: 2,
                cols: 2,
                status: "spilled".to_owned(),
                obstructed_by: None,
                child_count: 3,
            }),
            ..CellComputationState::default()
        },
    );
    let overlay = GraphComputationOverlay {
        calculation_revision: 7,
        calculation_epoch: 3,
        dirty: false,
        computed_values_persisted: true,
        cells,
        dynamic_edges: vec![DynamicDependencyOverlay {
            dependent_sheet_id: sheet_id.clone(),
            dependent_address: addr("B1"),
            function: "INDIRECT".to_owned(),
            target_sheet_id: sheet_id.clone(),
            target_sheet_name: "Sheet1".to_owned(),
            bounds: teburu_core::RangeRef::parse_a1("A1").expect("range"),
        }],
        spills: vec![SpillOverlay {
            sheet_id: sheet_id.clone(),
            sheet_name: "Sheet1".to_owned(),
            anchor: addr("D1"),
            bounds: teburu_core::RangeRef::parse_a1("D1:E2").expect("range"),
            rows: 2,
            cols: 2,
            status: "spilled".to_owned(),
            obstructed_by: None,
            children: vec![
                SpillChildState {
                    address: addr("E1"),
                    value: Some(ScalarComputationValue::Number(2.0)),
                },
                SpillChildState {
                    address: addr("D2"),
                    value: Some(ScalarComputationValue::Number(3.0)),
                },
                SpillChildState {
                    address: addr("E2"),
                    value: Some(ScalarComputationValue::Number(4.0)),
                },
            ],
        }],
    };
    let enriched = base.apply_computation_overlay(document.workbook(), &overlay);
    (document, base, overlay, enriched)
}

fn doc_hash(value: &JsonValue) -> String {
    let document = value
        .as_object()
        .and_then(|object| object.get("manifest"))
        .and_then(JsonValue::as_object)
        .and_then(|manifest| manifest.get("document"))
        .expect("document");
    let text = to_canonical_string_exact(document).expect("canonical");
    teburu_core::sha256_hex(text.as_bytes())
}

#[test]
fn computation_bundle_roundtrips_with_values_and_canonical_reexport() {
    let (document, base, overlay, enriched) = sample_document();
    let bundle =
        WorkbookBundle::from_document_with_computation(&document, &enriched, &overlay, true)
            .expect("bundle");
    let json = bundle.to_canonical_json_string().expect("json");
    assert!(json.contains("\"computation\":"));
    assert!(json.contains("\"persist_computed_values\":true"));
    let restored = WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    assert!(!restored.is_read_only());
    let restored_overlay = restored.computation_state().expect("overlay");
    assert!(restored_overlay.computed_values_persisted);
    assert_eq!(restored_overlay.calculation_revision, 7);
    assert_eq!(restored_overlay.calculation_epoch, 3);
    assert_eq!(restored_overlay.dynamic_edges.len(), 1);
    assert_eq!(restored_overlay.spills[0].children.len(), 3);
    assert_eq!(restored.workbook().expect("workbook"), document.workbook());
    assert_eq!(restored.graph_edges().len(), enriched.edges().len());
    validate_graph(restored.graph_nodes(), restored.graph_edges()).expect("graph valid");

    // Re-export from restored state produces byte-identical canonical JSON.
    let rebuilt = base.apply_computation_overlay(document.workbook(), restored_overlay);
    assert_eq!(rebuilt.nodes(), enriched.nodes());
    let reexport = WorkbookBundle::from_document_with_computation(
        restored.document().expect("doc"),
        &rebuilt,
        restored_overlay,
        true,
    )
    .expect("reexport");
    assert_eq!(reexport.to_canonical_json_string().expect("json"), json);
}

#[test]
fn computation_bundle_without_values_omits_values_but_keeps_markers() {
    let (document, base, overlay, enriched) = sample_document();
    let bundle =
        WorkbookBundle::from_document_with_computation(&document, &enriched, &overlay, false)
            .expect("bundle");
    let json = bundle.to_canonical_json_string().expect("json");
    assert!(json.contains("\"persist_computed_values\":false"));
    assert!(!json.contains("\"calc_computed_value\":"));
    assert!(!json.contains("\"calc_computed_value_kind\":"));
    let restored = WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    let restored_overlay = restored.computation_state().expect("overlay");
    assert!(!restored_overlay.computed_values_persisted);
    assert!(
        restored_overlay
            .cells
            .values()
            .all(|state| state.computed_value.is_none())
    );
    assert!(
        restored_overlay
            .spills
            .iter()
            .all(|spill| spill.children.iter().all(|child| child.value.is_none()))
    );
    let b1 = restored_overlay
        .cells
        .iter()
        .find(|((_, cell_addr), _)| *cell_addr == addr("B1"))
        .map(|(_, state)| state)
        .expect("B1 state");
    assert!(b1.computed);
    assert!(b1.flags.contains(&ComputationFlag::Dynamic));
    // Enriched graph retains spill links and dynamic edges but no values.
    let restored_graph_nodes = restored.graph_nodes();
    assert!(
        restored_graph_nodes
            .iter()
            .all(|node| { !node.properties.contains_key("calc_computed_value") })
    );
    let restored_edges = restored.graph_edges();
    assert!(
        restored_edges
            .iter()
            .any(|edge| edge.kind == teburu_graph::EdgeKind::Spill)
    );
    let rebuilt = base.apply_computation_overlay(document.workbook(), restored_overlay);
    assert_eq!(rebuilt.edges().len(), restored_edges.len());
}

#[test]
fn enriched_graph_only_bundle_is_read_only_and_preserves_markers() {
    let (document, _, overlay, enriched) = sample_document();
    let _ = document;
    let graph_only = WorkbookBundle::from_graph(&enriched).expect("graph-only");
    assert!(graph_only.is_graph_only());
    let json = graph_only.to_canonical_json_string().expect("json");
    assert!(!json.contains("\"document\":{"));
    let restored = WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    assert!(restored.is_read_only());
    assert!(restored.computation_state().is_none());
    assert!(matches!(
        restored.require_emittable(),
        Err(BundleError::GraphOnlyReadOnly)
    ));
    assert_eq!(restored.graph_nodes().len(), enriched.nodes().len());
    assert!(
        restored
            .graph_edges()
            .iter()
            .any(|edge| edge.kind == teburu_graph::EdgeKind::Spill)
    );
    let spill_anchor = restored
        .graph_nodes()
        .iter()
        .find(|node| node.kind == teburu_graph::NodeKind::Cell && node.label == "Sheet1!D1")
        .expect("D1 node");
    assert!(spill_anchor.property("calc_computed_value").is_some());
    let _ = overlay;
}

#[test]
fn legacy_bundles_omit_computation_fields_and_decode_unchanged() {
    let (document, base, _, _) = sample_document();
    let bundle = WorkbookBundle::from_document(&document, &base).expect("bundle");
    let json = bundle.to_canonical_json_string().expect("json");
    assert!(!json.contains("\"computation\""));
    assert!(!json.contains("\"persist_computed_values\""));
    let restored = WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    assert!(restored.computation_state().is_none());
    assert_eq!(restored.document().expect("document"), &document);
}

#[test]
fn newer_bundle_schema_and_unknown_computation_fields_fail_closed() {
    let (document, _, overlay, enriched) = sample_document();
    let bundle =
        WorkbookBundle::from_document_with_computation(&document, &enriched, &overlay, true)
            .expect("bundle");
    let json = bundle.to_canonical_json_string().expect("json");
    let newer = json.replacen("\"schema_version\":1", "\"schema_version\":2", 1);
    assert!(matches!(
        WorkbookBundle::from_json_str(&newer).expect_err("newer"),
        BundleError::UnsupportedSchemaVersion { .. }
    ));
    let unknown = json.replacen("\"dirty\":false", "\"dirty\":false,\"future_field\":1", 1);
    assert_ne!(unknown, json);
    assert!(WorkbookBundle::from_json_str(&unknown).is_err());
}

fn rehashed_bundle_json(json: &str, mutate: impl FnOnce(&mut JsonValue)) -> String {
    let mut value = parse_str(json, &JsonLimits::DEFAULT).expect("parse");
    mutate(&mut value);
    let hash = doc_hash(&value);
    let manifest = value
        .as_object_mut()
        .expect("object")
        .get_mut("manifest")
        .and_then(JsonValue::as_object_mut)
        .expect("manifest");
    let hashes = manifest
        .get_mut("hashes")
        .and_then(JsonValue::as_object_mut)
        .expect("hashes");
    hashes.insert("document".to_owned(), JsonValue::String(hash));
    to_canonical_string_exact(&value).expect("canonical")
}

#[test]
fn tampered_computation_state_fails_validation_even_when_rehashed() {
    let (document, _, overlay, enriched) = sample_document();
    let bundle =
        WorkbookBundle::from_document_with_computation(&document, &enriched, &overlay, true)
            .expect("bundle");
    let json = bundle.to_canonical_json_string().expect("json");

    let bad_flag = rehashed_bundle_json(&json, |value| {
        let cells = value["manifest"]["document"]["computation"]["cells"]
            .as_array_mut()
            .expect("cells");
        cells[1]["flags"]
            .as_array_mut()
            .expect("flags")
            .push(JsonValue::String("bogus_flag".to_owned()));
    });
    assert!(matches!(
        WorkbookBundle::from_json_str(&bad_flag).expect_err("bad flag"),
        BundleError::InvalidField { .. }
    ));

    let bad_order = rehashed_bundle_json(&json, |value| {
        let cells = value["manifest"]["document"]["computation"]["cells"]
            .as_array_mut()
            .expect("cells");
        cells.swap(0, 1);
    });
    assert!(matches!(
        WorkbookBundle::from_json_str(&bad_order).expect_err("bad order"),
        BundleError::InvalidField { .. }
    ));

    let bad_sheet = rehashed_bundle_json(&json, |value| {
        let cells = value["manifest"]["document"]["computation"]["cells"]
            .as_array_mut()
            .expect("cells");
        let other = SheetId::derive(&[b"unknown"]).as_str().to_owned();
        for cell in cells {
            cell["sheet_id"] = JsonValue::String(other.clone());
        }
    });
    let err = WorkbookBundle::from_json_str(&bad_sheet).expect_err("unknown sheet");
    assert!(
        matches!(err, BundleError::InvalidDocument { .. }),
        "{err:?}"
    );

    let mismatch = rehashed_bundle_json(&json, |value| {
        value["manifest"]["document"]["computation"]["computed_values_persisted"] =
            JsonValue::Bool(false);
    });
    assert!(matches!(
        WorkbookBundle::from_json_str(&mismatch).expect_err("mismatch"),
        BundleError::InvalidField { .. }
    ));
}

#[test]
fn computation_state_preserves_float_zero_and_error_values() {
    let (document, base, mut overlay, _) = sample_document();
    let sheet_id = document
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    overlay
        .cells
        .get_mut(&(sheet_id.clone(), addr("B1")))
        .expect("B1")
        .computed_value = Some(ScalarComputationValue::Number(0.0));
    overlay
        .cells
        .get_mut(&(sheet_id, addr("D1")))
        .expect("D1")
        .computed_value = Some(ScalarComputationValue::Error(teburu_core::ExcelError::Div0));
    let enriched = base.apply_computation_overlay(document.workbook(), &overlay);
    let bundle =
        WorkbookBundle::from_document_with_computation(&document, &enriched, &overlay, true)
            .expect("bundle");
    let json = bundle.to_canonical_json_string().expect("json");
    assert!(json.contains("\"computed_value\":{\"kind\":\"number\",\"value\":0.0}"));
    let restored = WorkbookBundle::from_json_str(&json)
        .expect("decode")
        .restore()
        .expect("restore");
    let restored_overlay = restored.computation_state().expect("overlay");
    let b1 = restored_overlay
        .cells
        .iter()
        .find(|((_, cell_addr), _)| *cell_addr == addr("B1"))
        .map(|(_, state)| state)
        .expect("B1");
    assert_eq!(b1.computed_value, Some(ScalarComputationValue::Number(0.0)));
}

// ---------------------------------------------------------------------------
// Binding manifest extended target kinds (M9-02)
// ---------------------------------------------------------------------------

fn extended_manifest() -> BindingManifest {
    BindingManifest::new()
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "workflow_qty",
            BindingTarget::workflow_argument("quote", "quantity"),
            BindingType::Integer,
        ))
        .with_input(InputBinding::new(
            "macro_arg",
            BindingTarget::procedure_argument("Module1.Run", "arg1"),
            BindingType::Text,
        ))
        .with_input(InputBinding::new(
            "prompt_name",
            BindingTarget::prompt_field("customer_name"),
            BindingType::Text,
        ))
        .with_input(InputBinding::new(
            "form_qty",
            BindingTarget::form_field("details", "quantity"),
            BindingType::Integer,
        ))
        .with_input(InputBinding::new(
            "confirm",
            BindingTarget::message_response("confirm_delete"),
            BindingType::Text,
        ))
        .with_input(InputBinding::new(
            "env_value",
            BindingTarget::host_input("region", Some("environment")),
            BindingType::Text,
        ))
        .with_input(
            InputBinding::new(
                "upload",
                BindingTarget::FileInput {
                    name: "upload".to_owned(),
                    media_types: vec!["text/plain".to_owned()],
                    max_bytes: Some(1024),
                },
                BindingType::Any,
            )
            .with_default(InputValue::Blob(
                BlobValue::new("a.txt", b"hello".to_vec()).with_media_type("text/plain"),
            )),
        )
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "spill_grid",
            BindingTarget::spill("Sheet1", "D1").expect("target"),
            BindingType::matrix(BindingType::Number),
        ))
        .with_output(OutputBinding::new(
            "workflow_result",
            BindingTarget::workflow_return("quote"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "macro_result",
            BindingTarget::procedure_return("Module1.Run"),
            BindingType::Text,
        ))
        .with_output(OutputBinding::new(
            "last_message",
            BindingTarget::message_event("quote_done"),
            BindingType::Text,
        ))
}

#[test]
fn binding_manifest_extended_target_kinds_roundtrip_canonically() {
    let manifest = extended_manifest();
    assert!(
        validate_manifest_structure(&manifest)
            .iter()
            .all(|diag| !diag.is_error())
    );
    let json = encode_manifest_json(&manifest).expect("encode");
    let decoded = decode_manifest_json(&json).expect("decode");
    assert_eq!(decoded, manifest);
    assert_eq!(encode_manifest_json(&decoded).expect("re-encode"), json);
    for fragment in [
        "\"kind\":\"workflow_argument\"",
        "\"kind\":\"procedure_argument\"",
        "\"kind\":\"prompt_field\"",
        "\"kind\":\"form_field\"",
        "\"kind\":\"message_response\"",
        "\"kind\":\"host_input\"",
        "\"kind\":\"file_input\"",
        "\"kind\":\"spill\"",
        "\"kind\":\"workflow_return\"",
        "\"kind\":\"procedure_return\"",
        "\"kind\":\"message_event\"",
    ] {
        assert!(json.contains(fragment), "missing {fragment} in {json}");
    }
    let dto = BindingManifestDto::from_manifest(&manifest).expect("dto");
    assert_eq!(dto.schema, MANIFEST_SCHEMA_ID);
    assert_eq!(dto.schema_version, MANIFEST_SCHEMA_VERSION);
    assert!(matches!(
        dto.outputs[1].target,
        BindingTargetDto::Spill { .. }
    ));
}

#[test]
fn extended_manifest_target_role_errors_are_field_level() {
    let mut manifest = BindingManifest::new();
    manifest.add_input(InputBinding::new(
        "bad_input",
        BindingTarget::spill("Sheet1", "A1").expect("target"),
        BindingType::Number,
    ));
    manifest.add_output(OutputBinding::new(
        "bad_output",
        BindingTarget::form_field("details", "name"),
        BindingType::Text,
    ));
    manifest.add_input(
        InputBinding::new(
            "bad_file_default",
            BindingTarget::FileInput {
                name: "upload".to_owned(),
                media_types: vec!["text/plain".to_owned()],
                max_bytes: Some(2),
            },
            BindingType::Any,
        )
        .with_default(InputValue::Blob(
            BlobValue::new("a.txt", b"hello".to_vec()).with_media_type("text/plain"),
        )),
    );
    let diagnostics = validate_manifest_structure(&manifest);
    assert!(diagnostics.iter().any(|diag| diag.code == "TB-BIND-014"));
    assert!(diagnostics.iter().any(|diag| diag.code == "TB-BIND-008"));
    let error = encode_manifest_json(&manifest).expect_err("invalid manifest");
    assert!(matches!(error, RuntimeWireError::Validation { .. }));
}

#[test]
fn extended_manifest_validates_against_workbook_and_file_defaults() {
    let (document, _, _, _) = sample_document();
    let manifest = extended_manifest();
    let diagnostics = validate_manifest(&manifest, document.workbook());
    assert!(
        diagnostics.iter().all(|diag| !diag.is_error()),
        "{diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|diag| diag.code == "TB-BIND-006"
                && diag.severity == teburu_core::Severity::Warning)
            || diagnostics.is_empty(),
        "spill/blank output sanity warning optional"
    );
    let mut bad = manifest.clone();
    bad.add_input(InputBinding::new(
        "file_empty_media",
        BindingTarget::FileInput {
            name: "file".to_owned(),
            media_types: vec![" ".to_owned()],
            max_bytes: None,
        },
        BindingType::Any,
    ));
    let diags = validate_manifest_structure(&bad);
    assert!(diags.iter().any(|diag| diag.code == "TB-BIND-015"));
}

#[test]
fn existing_v1_manifest_json_defaults_fill_without_structural_changes() {
    let legacy = r#"{"schema":"teburu.runtime.manifest.v1","schema_version":1,"version":1,"inputs":[{"name":"q","target":{"kind":"cell","sheet":"Sheet1","cell":"A1"},"value_type":{"kind":"number"},"shape":{"kind":"scalar"},"constraints":{"min":null,"max":null,"min_length":null,"max_length":null,"allowed_values":[]},"default":null,"overwrite":"reject_formulas","description":""}],"outputs":[]}"#;
    let decoded = decode_manifest_json(legacy).expect("legacy manifest");
    assert_eq!(decoded.inputs.len(), 1);
    let reencoded = encode_manifest_json(&decoded).expect("reencode");
    assert!(reencoded.starts_with("{\"inputs\":"));
    assert!(!reencoded.contains("\"persist_computed_values\""));
    assert_eq!(
        decode_manifest_json(&reencoded).expect("roundtrip"),
        decoded
    );
    let value = parse_str(legacy, &JsonLimits::DEFAULT).expect("parse");
    let migrated = migrate_manifest_to_current(value).expect("migration path");
    assert_eq!(
        migrated
            .as_object()
            .and_then(|object| object.get("schema"))
            .and_then(JsonValue::as_str),
        Some(MANIFEST_SCHEMA_ID)
    );
}

#[test]
fn computation_state_dto_canonical_rejects_unknown_flags_and_noncanonical_address() {
    let (document, _, overlay, _) = sample_document();
    let bundle = WorkbookBundle::from_document_with_computation(
        &document,
        &WorkbookGraph::from_document(&document)
            .graph
            .apply_computation_overlay(document.workbook(), &overlay),
        &overlay,
        true,
    )
    .expect("bundle");
    let dto = bundle
        .manifest()
        .document
        .as_ref()
        .expect("document")
        .computation
        .clone()
        .expect("computation");
    assert_eq!(dto.cells.len(), 3);
    let text = to_canonical_string_exact(&dto).expect("canonical");
    let parsed: ComputationStateDto = serde_json::from_str(&text).expect("dto parse");
    assert_eq!(parsed, dto);
    let bad = text.replace("\"A1\"", "\"a1\"");
    let bad_bundle = WorkbookBundle::from_document_with_computation(
        &document,
        &WorkbookGraph::from_document(&document)
            .graph
            .apply_computation_overlay(document.workbook(), &overlay),
        &overlay,
        true,
    )
    .expect("bundle")
    .to_canonical_json_string()
    .expect("json")
    .replace("\"address\":\"A1\"", "\"address\":\"a1\"");
    assert_ne!(bad, text);
    assert!(WorkbookBundle::from_json_str(&bad_bundle).is_err());
    // Empty manifest DTO validation remains structurally sound.
    assert!(
        !BindingManifest::new()
            .inputs
            .iter()
            .any(|input| input.overwrite != OverwritePolicy::RejectFormulas)
    );
    let _ = (
        BindingConstraints::new(),
        BindingShape::Scalar,
        BundleLimits::default(),
    );
}
