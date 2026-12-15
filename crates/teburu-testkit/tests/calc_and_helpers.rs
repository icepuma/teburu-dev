//! Exercises the extended testkit: calc fixture/macros/environment/assertions,
//! fixture metadata loader, golden helpers, OOXML/VBA builders, fake host,
//! workload generators, and wild-corpus screening metadata.

use teburu_calc::CalcEnvironment;
use teburu_core::Limits;
use teburu_core::value::ExcelError;
use teburu_testkit::calc::{
    FormulaFixture, TestEnvironmentBuilder, assert_array_shape, assert_bool, assert_dynamic_edge,
    assert_empty, assert_error, assert_iterative, assert_no_diagnostics, assert_number,
    assert_spill_obstructed, assert_spilled, assert_text, deterministic_calc_environment,
    deterministic_host,
};
use teburu_testkit::workloads::{sparse_large_xlsx, sparse_xlsx};
use teburu_testkit::{
    FIXTURE_METADATA_SCHEMA, FixtureMetadata, NamespaceFlavor, OoxmlWorkbookKind, ScreeningSummary,
    VbaProjectBuilder, WorkbookFixtureBuilder, assert_formula_bool, assert_formula_error,
    assert_formula_number, assert_formula_text, assert_golden_number, assert_golden_sha256,
    assert_golden_value, build_vba_project, chain_formula_workbook, dense_xlsx,
    dynamic_ref_workbook, fake_host, formula_samples, host_with_environment_and_vfs,
    iterative_workbook, linear_formula_workbook, locate_fixture, lookup_criteria_workbook,
    minimal_vba_project, minimal_xlsx, quarantine_entries, quarantine_policy, screening_checklist,
    screening_summary, spill_workbook, table_xlsx, vba_benchmark_module, workbook_with_cells,
};

#[test]
fn formula_fixture_macros_and_assertions() {
    let fixture = FormulaFixture::new()
        .with_number("A1", 2.0)
        .expect("A1")
        .with_number("A2", 3.5)
        .expect("A2")
        .with_text("B1", "mixed Case")
        .expect("B1")
        .with_bool("C1", true)
        .expect("C1");
    assert_formula_number!(fixture, "=SUM(A1:A2)", 5.5);
    assert_formula_number!(fixture, "=SQRT(A1*A2)", 2.6457513110645907, 1e-12);
    assert_formula_text!(fixture, "=UPPER(B1)", "MIXED CASE");
    assert_formula_bool!(fixture, "=C1", true);
    assert_formula_error!(fixture, "=1/0", ExcelError::Div0);

    let value = fixture.evaluate_formula("=A1*3").expect("eval").value;
    assert_number(&value, 6.0, 0.0);
    late_assert_value_eq(&value, "A1*3");
    let text = fixture.evaluate_formula("=B1").expect("eval").value;
    assert_text(&text, "mixed Case");
    let boolean = fixture.evaluate_formula("=C1").expect("eval").value;
    assert_bool(&boolean, true);
    let error = fixture.evaluate_formula("=1/0").expect("eval").value;
    assert_error(&error, ExcelError::Div0);
}

fn late_assert_value_eq(value: &teburu_calc::Value, _label: &str) {
    assert_golden_value(value, &teburu_calc::Value::Number(6.0), 1e-12);
    assert_golden_number(3.0, 3.0 + 1e-13, 1e-12);
}

#[test]
fn fake_environment_clock_rng_locale_and_capabilities() {
    let env = TestEnvironmentBuilder::new()
        .with_clock(2026, 12, 15, 9, 30, 0)
        .expect("clock")
        .with_seed(7)
        .with_locale(teburu_calc::Locale::de_de())
        .with_capability("MODE", "test")
        .with_hidden_row("Sheet1", 2)
        .with_filtered_row("Sheet1", 3)
        .build();
    assert_eq!(env.locale().id().tag(), "de-DE");
    assert_eq!(env.capability("MODE").as_deref(), Some("test"));
    assert!(env.is_row_hidden("Sheet1", 2));
    assert!(env.is_row_filtered("Sheet1", 3));
    assert_eq!(env.date().year(), 2026);
    assert_eq!(
        deterministic_calc_environment().locale().id().tag(),
        "en-US"
    );

    let fixture = FormulaFixture::new()
        .with_sheet_name("Sheet1")
        .with_environment(env)
        .with_seed(42);
    let first = fixture.evaluate_formula("=RAND()").expect("rand").value;
    let second = fixture.evaluate_formula("=RAND()").expect("rand").value;
    assert_eq!(first, second, "cloned fixture environment is deterministic");

    let clock = FormulaFixture::new().with_environment(
        TestEnvironmentBuilder::new()
            .with_clock(2026, 12, 15, 0, 0, 0)
            .expect("clock")
            .build(),
    );
    assert_formula_bool!(clock, "=TODAY()=DATE(2026,12,15)", true);
}

#[test]
fn spill_dynamic_iterative_and_trace_helpers() {
    let spill = FormulaFixture::new()
        .with_formula("A1", "=SEQUENCE(2,3)")
        .expect("A1");
    let outcome = spill.evaluate().expect("evaluate");
    assert_spilled(&outcome, "Sheet1", "A1", 2, 3);
    assert_number(
        outcome.value("Sheet1", "B2").expect("spill child"),
        5.0,
        0.0,
    );
    assert_no_diagnostics(&outcome);

    let obstructed = FormulaFixture::new()
        .with_formula("A1", "=SEQUENCE(2,2)")
        .expect("A1")
        .with_number("B1", 5.0)
        .expect("B1");
    let outcome = obstructed.evaluate().expect("evaluate");
    assert_spill_obstructed(&outcome, "Sheet1", "A1", Some("B1"));

    let dynamic = FormulaFixture::new()
        .with_number("A2", 42.0)
        .expect("A2")
        .with_formula("C1", "=INDIRECT(\"A2\")")
        .expect("C1");
    let outcome = dynamic.evaluate().expect("evaluate");
    assert_dynamic_edge(&outcome, "Sheet1", "C1", "INDIRECT", "Sheet1", "A2");
    assert_number(outcome.value("Sheet1", "C1").expect("C1"), 42.0, 0.0);

    let iterative = FormulaFixture::new()
        .with_formula("A1", "=A1*0.5+1")
        .expect("A1")
        .with_iterative(50, 1e-6);
    let outcome = iterative.evaluate().expect("evaluate");
    assert_iterative(&outcome, "Sheet1", "A1", true);
    assert_number(outcome.value("Sheet1", "A1").expect("A1"), 2.0, 1e-4);

    let array = FormulaFixture::new()
        .evaluate_formula("=SEQUENCE(2,2)")
        .expect("seq")
        .value;
    let values = assert_array_shape(&array, 2, 2);
    assert_eq!(values.len(), 4);
    let empty = teburu_calc::Value::Empty;
    assert_empty(&empty);
}

#[test]
fn fixtures_metadata_golden_and_paths() {
    let metadata_json = format!(
        r#"{{"schema":"{FIXTURE_METADATA_SCHEMA}","name":"sample","bytes":5,"sha256":"2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824","features":["calc"]}}"#
    );
    let metadata = FixtureMetadata::from_json_str(&metadata_json).expect("metadata");
    assert_eq!(metadata.name, "sample");
    assert_eq!(metadata.features, vec!["calc"]);
    metadata.verify_bytes(b"hello").expect("integrity");
    assert!(metadata.verify_bytes(b"hell").is_err());
    assert!(FixtureMetadata::from_json_str("{}").is_err());

    let manifest_path = locate_fixture("wild/demo-set-1/manifest.json").expect("safe path");
    assert!(manifest_path.is_file());
    assert!(locate_fixture("../Cargo.toml").is_err());
    assert!(locate_fixture("/etc/passwd").is_err());

    let bytes = minimal_xlsx().expect("minimal xlsx");
    assert!(bytes.starts_with(b"PK"));
    assert_golden_sha256(
        b"hello",
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
    );
    let cells = workbook_with_cells(
        &[("A1", teburu_core::CellValue::number(2.0).expect("finite"))],
        &[("A2", "=A1*3")],
    )
    .expect("workbook cells");
    assert!(cells.starts_with(b"PK"));
    let _ = NamespaceFlavor::Strict;
    let _ = OoxmlWorkbookKind::Xlsx;
}

#[test]
fn ooxml_vba_and_host_helpers() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    let vba = minimal_vba_project().expect("vba fixture");
    builder.set_vba_project(vba.clone());
    let xlsm = builder.build().expect("xlsm");
    assert!(xlsm.starts_with(b"PK"));
    let project = teburu_vba::VbaProject::parse(&vba).expect("parse vba");
    assert!(project.module("Module1").is_some());

    let multi = build_vba_project(
        "Helpers",
        &[(
            "Module2",
            "Attribute VB_Name = \"Module2\"\r\nPublic Function Twice(ByVal x As Long) As Long\r\n    Twice = x * 2\r\nEnd Function\r\n",
        )],
    )
    .expect("vba project");
    let parsed = teburu_vba::VbaProject::parse(&multi).expect("parse multi");
    assert!(parsed.module("Module2").is_some());
    let source = vba_benchmark_module(10);
    assert!(source.contains("LoopSum"));
    let _ = VbaProjectBuilder::new();

    let host = fake_host();
    assert!(format!("{host:?}").contains("MockHost"));
    let host = host_with_environment_and_vfs("MODE", "test", "/x", b"data".to_vec());
    assert_eq!(host.vfs_file("/x"), Some(b"data".as_slice()));
    let _ = deterministic_host();
    let _ = teburu_testkit::host::host_with_input(
        "name",
        teburu_testkit::calc::InputValue::text("Ada"),
    );
}

#[test]
fn workload_generators_are_deterministic_and_parseable() {
    let dense = dense_xlsx(4, 3).expect("dense xlsx");
    assert_eq!(dense.cells, 12);
    assert_eq!(dense.formulas, 4);
    assert!(teburu_ooxml::read_package(&dense.bytes, &Limits::default()).is_ok());
    let dense_again = dense_xlsx(4, 3).expect("dense xlsx again");
    assert_eq!(dense.bytes, dense_again.bytes);
    let sparse = sparse_xlsx().expect("sparse xlsx");
    assert!(teburu_ooxml::read_package(&sparse.bytes, &Limits::default()).is_ok());
    let sparse_large = sparse_large_xlsx(16).expect("sparse large xlsx");
    assert_eq!(sparse_large.cells, 17);
    assert_eq!(sparse_large.formulas, 0);
    assert!(teburu_ooxml::read_package(&sparse_large.bytes, &Limits::default()).is_ok());
    let sparse_large_again = sparse_large_xlsx(16).expect("sparse large xlsx again");
    assert_eq!(sparse_large.bytes, sparse_large_again.bytes);
    let table = table_xlsx(3).expect("table xlsx");
    assert!(teburu_ooxml::read_package(&table.bytes, &Limits::default()).is_ok());

    let linear = linear_formula_workbook(10).expect("linear");
    let registry = teburu_calc::FunctionRegistry::with_builtins();
    let mut env = teburu_calc::MockEnvironment::default();
    let eval = teburu_calc::evaluate_workbook(&linear, &registry, &mut env, &Limits::default())
        .expect("evaluate linear");
    assert_eq!(eval.len(), 10);

    let chain = chain_formula_workbook(10).expect("chain");
    let mut env = teburu_calc::MockEnvironment::default();
    assert!(
        teburu_calc::evaluate_workbook(&chain, &registry, &mut env, &Limits::default()).is_ok()
    );

    let lookup = lookup_criteria_workbook(20).expect("lookup");
    let mut env = teburu_calc::MockEnvironment::default();
    let eval = teburu_calc::evaluate_workbook(&lookup, &registry, &mut env, &Limits::default())
        .expect("evaluate lookup");
    assert_eq!(eval.len(), 5);
    assert!(!eval.has_errors(), "lookup formulas must evaluate cleanly");

    let spill = spill_workbook(2, 2).expect("spill");
    let mut env = teburu_calc::MockEnvironment::default();
    let eval = teburu_calc::evaluate_workbook(&spill, &registry, &mut env, &Limits::default())
        .expect("evaluate spill");
    assert_eq!(eval.len(), 4);

    let dynamic = dynamic_ref_workbook().expect("dynamic");
    let mut env = teburu_calc::MockEnvironment::default();
    let eval = teburu_calc::evaluate_workbook(&dynamic, &registry, &mut env, &Limits::default())
        .expect("evaluate dynamic");
    assert!(!eval.dynamic_edges.is_empty());

    let iterative = iterative_workbook(50).expect("iterative");
    let mut env = teburu_calc::MockEnvironment::default();
    let eval = teburu_calc::evaluate_workbook(&iterative, &registry, &mut env, &Limits::default())
        .expect("evaluate iterative");
    assert!(!eval.iterative.is_empty());

    assert!(formula_samples().len() >= 20);
}

#[test]
fn workload_generators_reject_empty_dimensions() {
    assert!(dense_xlsx(0, 1).is_err());
    assert!(dense_xlsx(1, 0).is_err());
    assert!(table_xlsx(0).is_err());
}

#[test]
fn wild_screening_checklist_and_quarantine_metadata() {
    let corpus = teburu_testkit::load_demo_set_1().expect("demo-set-1 manifest");
    let summary: ScreeningSummary = screening_summary(&corpus);
    assert_eq!(summary.total_files, 100);
    assert_eq!(summary.adversarial_files, 15);
    assert!(summary.quarantined_files >= summary.adversarial_files);
    assert!(summary.checklist_complete);
    assert!(screening_checklist().len() >= 8);
    assert!(!quarantine_policy().is_empty());
    let entries = quarantine_entries(&corpus);
    assert!(!entries.is_empty());
    assert!(entries.iter().all(|entry| entry.parse_only));
    assert!(entries.iter().any(|entry| entry.category == "adversarial"));
    assert!(quarantine_entries(&corpus).len() == entries.len());
    assert_eq!(quarantine_entries(&corpus)[0].id, entries[0].id);
}
