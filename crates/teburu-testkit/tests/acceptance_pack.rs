//! Integration tests for the deferred Excel acceptance pack (M3-30/M8-18).

use std::path::Path;

use teburu_testkit::acceptance::{
    EXCEL_ACCEPTANCE_PACK_JSON, EXCEL_ACCEPTANCE_PACK_SCHEMA, ExcelAcceptancePack,
};
use teburu_testkit::{WildCategory, load_demo_set_1};
use teburu_wire::json::{JsonLimits, JsonValue, parse_bytes};

#[test]
fn builtin_acceptance_pack_references_real_wild_manifest_fixtures() {
    let pack = ExcelAcceptancePack::builtin().expect("builtin acceptance pack parses");
    assert_eq!(pack.schema, EXCEL_ACCEPTANCE_PACK_SCHEMA);
    assert_eq!(pack.status, "unexecuted");
    assert!(!pack.excel_validated);
    assert!(!pack.any_executed());

    let corpus = load_demo_set_1().expect("load demo-set-1 manifest");
    for case in pack.wild_cases() {
        let manifest_id = case.manifest_id.as_deref().expect("wild case manifest_id");
        let file = corpus
            .file(manifest_id)
            .unwrap_or_else(|| panic!("{}: unknown wild fixture {manifest_id}", case.id));
        assert_eq!(
            file.local_path, case.fixture_ref,
            "{}: fixture_ref must match manifest local_path",
            case.id
        );
        assert!(
            matches!(file.category, WildCategory::Demo | WildCategory::Vba),
            "{}: wild case should not point at adversarial/raw fixture",
            case.id
        );
        if case
            .checks
            .iter()
            .any(|check| check == "macro_not_auto_run")
        {
            assert!(
                file.may_contain_macros() || file.is_vba(),
                "{}: macro check should target macro-bearing fixture",
                case.id
            );
            assert!(!file.automatic_macro_execution_allowed());
        }
    }
    assert!(
        !corpus.automatic_macro_execution_allowed(),
        "wild macros are never auto-executed"
    );

    for case in pack.synthetic_cases() {
        assert!(
            case.fixture_ref.contains("teburu-ooxml"),
            "{}: synthetic fixture reference should point at teburu-ooxml fixtures/tests",
            case.id
        );
    }
    assert!(pack.cases.iter().all(|case| !case.executed));
    assert!(
        pack.checks
            .iter()
            .any(|(id, _)| id == "open_without_repair")
    );
    assert!(pack.checks.iter().any(|(id, _)| id == "recalculate"));
    assert!(pack.checks.iter().any(|(id, _)| id == "feature_preserved"));
    assert!(pack.checks.iter().any(|(id, _)| id == "macro_not_auto_run"));
}

#[test]
fn optional_acceptance_harness_scripts_exist_and_stay_unexecuted() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let value = parse_bytes(EXCEL_ACCEPTANCE_PACK_JSON.as_bytes(), &JsonLimits::DEFAULT)
        .expect("acceptance pack JSON parses");
    let harnesses = value
        .as_object()
        .and_then(|root| root.get("harness_options"))
        .and_then(JsonValue::as_array)
        .expect("harness_options array");
    assert!(
        harnesses.len() >= 2,
        "expected Office.js and desktop COM harness options"
    );
    for harness in harnesses {
        let object = harness.as_object().expect("harness object");
        assert_eq!(
            object.get("executed").and_then(JsonValue::as_bool),
            Some(false),
            "optional harnesses must remain marked unexecuted"
        );
        let script = object
            .get("script")
            .and_then(JsonValue::as_str)
            .expect("harness script path");
        let path = root.join(script);
        assert!(path.is_file(), "missing optional harness script {script}");
        let source = std::fs::read_to_string(&path).expect("read harness script");
        assert!(!source.trim().is_empty(), "{script} should not be empty");
    }
}
