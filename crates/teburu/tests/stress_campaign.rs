//! M12-06 stress campaign: large/feature-rich synthetic workbook + macro
//! project, plus the curated wild corpus across import, graph, runtime, VBA
//! (parse-only for wild macros), lossless bundle export/import, emit, and
//! re-import via our own validators.
//!
//! Wild macros are never executed here. Wild fixtures are robustness-only and
//! never treated as a semantic oracle.

use std::fs;
use std::path::Path;

use teburu::bundle::{
    emit_bundle, export_bundle_json, export_bundle_ndjson, export_bundle_zip_bytes,
    import_bundle_json, import_bundle_ndjson, import_bundle_zip_bytes,
    verify_restored_bundle_blobs,
};
use teburu::runtime::Runtime;
use teburu::teburu_core::{CellValue, Limits, WorkbookDocument};
use teburu::teburu_ooxml::fixtures::{
    ConditionalFormattingFixture, DefinedNameFixture, TableColumnFixture, TableFixture,
    WorkbookFixtureBuilder,
};
use teburu::teburu_ooxml::validate::validate_bytes;
use teburu::teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, InputValue, OutputBinding,
    OutputValue, RuntimeOptions, SessionState,
};
use teburu::teburu_vba::{FixtureModule, Value as VbaValue, VbaAttachOptions, VbaProjectBuilder};
use teburu::vba::{compile_project, parse_project, summarize_project};
use teburu::workbook::ImportedWorkbook;
use teburu_testkit::load_demo_set_1;
use teburu_testkit::workloads::dense_xlsx;

fn assert_bundle_roundtrip(
    bytes: &[u8],
    document: &WorkbookDocument,
    label: &str,
    expect_f0: bool,
) {
    let json = export_bundle_json(document)
        .unwrap_or_else(|error| panic!("{label}: bundle json export: {error}"));
    let restored_json = import_bundle_json(&json)
        .unwrap_or_else(|error| panic!("{label}: bundle json import: {error}"));
    verify_restored_bundle_blobs(&restored_json)
        .unwrap_or_else(|error| panic!("{label}: bundle json blobs: {error}"));
    let emitted_json = emit_bundle(&restored_json)
        .unwrap_or_else(|error| panic!("{label}: bundle json emit: {error}"));
    assert_eq!(emitted_json.bytes, bytes, "{label}: json emit bytes");
    assert_eq!(
        emitted_json.report.f0_byte_identical, expect_f0,
        "{label}: json F0"
    );
    let reexport_json = export_bundle_json(
        restored_json
            .document()
            .unwrap_or_else(|error| panic!("{label}: restored json doc: {error}")),
    )
    .unwrap_or_else(|error| panic!("{label}: bundle json re-export: {error}"));
    assert_eq!(reexport_json, json, "{label}: json canonical re-export");

    let ndjson = export_bundle_ndjson(document)
        .unwrap_or_else(|error| panic!("{label}: bundle ndjson export: {error}"));
    let restored_ndjson = import_bundle_ndjson(&ndjson)
        .unwrap_or_else(|error| panic!("{label}: bundle ndjson import: {error}"));
    verify_restored_bundle_blobs(&restored_ndjson)
        .unwrap_or_else(|error| panic!("{label}: bundle ndjson blobs: {error}"));
    let emitted_ndjson = emit_bundle(&restored_ndjson)
        .unwrap_or_else(|error| panic!("{label}: bundle ndjson emit: {error}"));
    assert_eq!(emitted_ndjson.bytes, bytes, "{label}: ndjson emit bytes");
    assert_eq!(
        emitted_ndjson.report.f0_byte_identical, expect_f0,
        "{label}: ndjson F0"
    );
    let reexport_ndjson = export_bundle_ndjson(
        restored_ndjson
            .document()
            .unwrap_or_else(|error| panic!("{label}: restored ndjson doc: {error}")),
    )
    .unwrap_or_else(|error| panic!("{label}: bundle ndjson re-export: {error}"));
    assert_eq!(
        reexport_ndjson, ndjson,
        "{label}: ndjson canonical re-export"
    );

    let zip = export_bundle_zip_bytes(document)
        .unwrap_or_else(|error| panic!("{label}: bundle zip export: {error}"));
    let restored_zip = import_bundle_zip_bytes(&zip)
        .unwrap_or_else(|error| panic!("{label}: bundle zip import: {error}"));
    verify_restored_bundle_blobs(&restored_zip)
        .unwrap_or_else(|error| panic!("{label}: bundle zip blobs: {error}"));
    let emitted_zip = emit_bundle(&restored_zip)
        .unwrap_or_else(|error| panic!("{label}: bundle zip emit: {error}"));
    assert_eq!(emitted_zip.bytes, bytes, "{label}: zip emit bytes");
    assert_eq!(
        emitted_zip.report.f0_byte_identical, expect_f0,
        "{label}: zip F0"
    );
    let reexport_zip = export_bundle_zip_bytes(
        restored_zip
            .document()
            .unwrap_or_else(|error| panic!("{label}: restored zip doc: {error}")),
    )
    .unwrap_or_else(|error| panic!("{label}: bundle zip re-export: {error}"));
    assert_eq!(reexport_zip, zip, "{label}: zip canonical re-export");
}

fn synthetic_stress_vba_project() -> Vec<u8> {
    let main_source = concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Option Explicit\r\n",
        "Public Function StressMain() As Long\r\n",
        "    Dim i As Long\r\n",
        "    Dim total As Long\r\n",
        "    For i = 1 To 500\r\n",
        "        total = total + i\r\n",
        "        Sheet1.Range(\"A1\").Value = i\r\n",
        "    Next i\r\n",
        "    Sheet1.Range(\"B1\").Value = total\r\n",
        "    Sheet1.Range(\"B2\").Formula = \"=B1*2\"\r\n",
        "    StressMain = total\r\n",
        "End Function\r\n",
    );
    let mut builder = VbaProjectBuilder::new()
        .with_project_name("StressProject")
        .with_module(FixtureModule::standard("Module1", main_source));
    for index in 2..=24 {
        let source = format!(
            "Attribute VB_Name = \"Module{index}\"\r\nPublic Function Helper{index}(ByVal x As Long) As Long\r\n    Helper{index} = x + {index}\r\nEnd Function\r\n"
        );
        builder = builder.with_module(FixtureModule::standard(format!("Module{index}"), source));
    }
    builder.build().expect("stress VBA project builds")
}

fn synthetic_stress_macro_workbook(project_bytes: &[u8]) -> Vec<u8> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(project_bytes.to_vec());
    builder.enable_styles();
    builder.enable_connections();
    builder.set_custom_xml("<root xmlns=\"urn:stress\"><n>1</n></root>");
    builder.add_opaque_part(
        "xl/future/stress.bin",
        "application/vnd.teburu.stress",
        b"stress-opaque-payload".to_vec(),
    );
    builder.add_defined_name(DefinedNameFixture::workbook(
        "StressData",
        "=Sheet1!$A$1:$B$2",
    ));
    builder.add_workbook_extension(
        "{DDDD0000-0000-0000-0000-000000000001}",
        r#"<x:wbStress xmlns:x="urn:stress"><x:keep>1</x:keep></x:wbStress>"#,
    );
    let sheet = builder.sheet_mut(0).expect("default sheet");
    sheet
        .set_value("A1", CellValue::number(1.0).expect("finite"))
        .expect("A1");
    sheet
        .set_value("A2", CellValue::number(2.0).expect("finite"))
        .expect("A2");
    sheet.set_formula("C1", "=A1+A2").expect("C1");
    sheet.set_value("A4", CellValue::text("Item")).expect("A4");
    sheet.set_value("B4", CellValue::text("Qty")).expect("B4");
    sheet.set_value("A5", CellValue::text("alpha")).expect("A5");
    sheet
        .set_value("B5", CellValue::number(3.0).expect("finite"))
        .expect("B5");
    sheet.set_value("A6", CellValue::text("beta")).expect("A6");
    sheet
        .set_value("B6", CellValue::number(4.0).expect("finite"))
        .expect("B6");
    sheet.add_table(
        TableFixture::new(1, "StressTable", "A4:B6")
            .with_column(TableColumnFixture::new(1, "Item"))
            .with_column(TableColumnFixture::new(2, "Qty").with_totals_function("sum")),
    );
    sheet
        .add_comment("C1", "Stress", "stress comment")
        .expect("comment");
    sheet.enable_drawing_chart();
    sheet.add_pivot_table("StressPivot");
    sheet.add_list_data_validation("A1:A2", "\"1,2,3\"");
    sheet.add_conditional_formatting(ConditionalFormattingFixture::cell_is(
        "A1:A2",
        "greaterThan",
        "0",
        1,
    ));
    sheet
        .add_hyperlink("D1", "https://example.invalid/stress")
        .expect("hyperlink");
    sheet.set_merged_cells(&["D1:E1"]);
    sheet.set_auto_filter("A4:B6");
    sheet.add_query_table("StressQuery");
    sheet.add_extension(
        "{CCCC0000-0000-0000-0000-000000000002}",
        r#"<x:stress xmlns:x="urn:stress"><x:keep>2</x:keep></x:stress>"#,
    );
    builder.build().expect("stress macro workbook builds")
}

#[test]
fn large_dense_synthetic_stress_import_graph_runtime_bundle_emit_reimport() {
    let dataset = dense_xlsx(320, 32).expect("dense synthetic workbook");
    assert!(dataset.cells >= 10_000, "dense cells={}", dataset.cells);
    assert!(
        dataset.formulas >= 160,
        "dense formulas={}",
        dataset.formulas
    );
    let limits = Limits::default();
    let report = validate_bytes(&dataset.bytes, &limits);
    assert!(report.is_valid(), "dense validator: {:#?}", report.errors());

    let imported = ImportedWorkbook::from_bytes(&dataset.bytes).expect("import dense");
    assert!(imported.is_f0_eligible());
    let graph = imported.graph();
    assert!(graph.node_count() > dataset.cells);
    let repeat_graph = imported.graph();
    assert_eq!(graph.node_count(), repeat_graph.node_count());
    assert_eq!(graph.edge_count(), repeat_graph.edge_count());
    assert!(graph.edge_count() >= dataset.formulas);

    let evaluation = imported.evaluate().expect("evaluate dense");
    assert!(!evaluation.values.is_empty());

    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "seed",
            BindingTarget::cell("Sheet1", "A1").expect("input target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "double",
            BindingTarget::cell("Sheet1", "AF1").expect("output target"),
            BindingType::Number,
        ));
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("dense runtime");
    runtime
        .set_inputs([("seed", InputValue::Number(21.0))])
        .expect("set input");
    runtime.recalculate().expect("recalc input");
    assert_eq!(
        runtime.read_output("double").expect("output"),
        OutputValue::Number(42.0)
    );
    let validation = runtime.validate().expect("dense validate");
    assert!(
        validation.ok,
        "dense validation: {:?}",
        validation.diagnostics
    );
    runtime.reset();
    runtime.recalculate().expect("recalc reset");
    assert_eq!(
        runtime.read_output("double").expect("reset output"),
        OutputValue::Number(66.0)
    );

    assert_bundle_roundtrip(&dataset.bytes, imported.document(), "large-dense", true);
    let emitted = imported.emit().expect("F0 emit dense");
    assert_eq!(emitted.bytes, dataset.bytes);
    assert!(validate_bytes(&emitted.bytes, &limits).is_valid());
    let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport dense");
    assert_eq!(
        reimported.workbook().sheets().len(),
        imported.workbook().sheets().len()
    );
}

#[test]
fn feature_rich_macro_project_stress_import_graph_vba_bundle_emit_reimport() {
    let project_bytes = synthetic_stress_vba_project();
    let workbook_bytes = synthetic_stress_macro_workbook(&project_bytes);
    let limits = Limits::default();
    let report = validate_bytes(&workbook_bytes, &limits);
    assert!(
        report.is_valid(),
        "stress xlsm validator: {:#?}",
        report.errors()
    );

    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import stress xlsm");
    assert_eq!(imported.vba_project_bytes(), Some(project_bytes.as_slice()));
    assert!(imported.graph().node_count() > 0);
    let project = parse_project(&project_bytes).expect("parse stress project");
    let summary = summarize_project(&project);
    assert!(
        summary.modules.len() >= 12,
        "modules: {:?}",
        summary.modules
    );
    let compiled = compile_project(&project).expect("compile stress project");
    assert!(
        compiled
            .procedure_names()
            .iter()
            .any(|name| name == "Module1.StressMain"),
        "procedures: {:?}",
        compiled.procedure_names()
    );

    let manifest = BindingManifest::new()
        .with_output(OutputBinding::new(
            "total",
            BindingTarget::cell("Sheet1", "B1").expect("output target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "doubled",
            BindingTarget::cell("Sheet1", "B2").expect("output target"),
            BindingType::Number,
        ));
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("stress runtime");
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach stress vba");
    let outcome = runtime
        .run_macro("Module1.StressMain", &[])
        .expect("run stress macro");
    assert_eq!(
        outcome.state,
        SessionState::Completed,
        "report={:?}",
        runtime.vba_report()
    );
    assert_eq!(runtime.vba_result(), Some(VbaValue::Long(125_250)));
    runtime.recalculate().expect("post-macro recalc");
    assert_eq!(
        runtime.read_output("total").expect("total"),
        OutputValue::Number(125_250.0)
    );
    assert_eq!(
        runtime.read_output("doubled").expect("doubled"),
        OutputValue::Number(250_500.0)
    );

    let document = runtime.base_document().clone();
    let emitted = teburu::bundle::emit_document_default(&document).expect("emit stress macro");
    assert_ne!(emitted.bytes, workbook_bytes);
    let emitted_report = validate_bytes(&emitted.bytes, &limits);
    assert!(
        emitted_report.is_valid(),
        "emitted stress validator: {:#?}",
        emitted_report.errors()
    );
    assert!(emitted.report.vba_project_preserved);
    assert_eq!(
        emitted.report.vba_project_sha256,
        Some(teburu::teburu_core::sha256_hex(&project_bytes))
    );

    let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport stress xlsm");
    assert_eq!(
        reimported.vba_project_bytes(),
        Some(project_bytes.as_slice()),
        "vbaProject.bin preserved byte-for-byte"
    );
    let evaluation = reimported
        .evaluate()
        .expect("evaluate reimported macro workbook");
    assert!(!evaluation.values.is_empty());
    assert_bundle_roundtrip(&emitted.bytes, &document, "stress-macro", false);
}

const WILD_STRESS_PARTS: usize = 12;

fn wild_partition_buckets(files: &[teburu_testkit::WildFile], parts: usize) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by(|&left, &right| {
        files[right]
            .bytes
            .cmp(&files[left].bytes)
            .then(left.cmp(&right))
    });
    let mut loads = vec![0u64; parts];
    let mut buckets = vec![Vec::new(); parts];
    for index in order {
        let part = (0..parts)
            .min_by_key(|&candidate| (loads[candidate], candidate))
            .unwrap_or(0);
        buckets[part].push(index);
        loads[part] = loads[part].saturating_add(files[index].bytes);
    }
    for bucket in &mut buckets {
        bucket.sort_unstable();
    }
    buckets
}

fn run_wild_stress_part(part: usize, parts: usize) {
    let corpus = load_demo_set_1().expect("load demo-set-1");
    let report = corpus
        .verify()
        .expect("verify demo-set-1 provenance/hashes/licenses");
    assert_eq!(report.file_count, 100);
    assert_eq!(report.total_bytes, 2_093_248);
    let limits = Limits::default();
    let mut handled_files = 0usize;
    let mut package_files = 0usize;
    let mut imported_count = 0usize;
    let mut typed_import_failures = 0usize;
    let mut evaluation_ok = 0usize;
    let mut evaluation_typed_failures = 0usize;
    let mut runtime_ok = 0usize;
    let mut runtime_typed_failures = 0usize;
    let mut vba_parts_seen = 0usize;
    let mut vba_projects_parsed = 0usize;
    let mut vba_project_parse_failures = 0usize;
    let mut raw_vba_parsed = 0usize;
    let mut raw_vba_failures = 0usize;

    let buckets = wild_partition_buckets(corpus.files(), parts);
    for &index in &buckets[part] {
        let file = &corpus.files()[index];
        handled_files += 1;
        let id = file.id.as_str();
        let path = corpus.root().join(&file.local_path);
        let bytes = fs::read(&path)
            .unwrap_or_else(|error| panic!("{id}: read {}: {error}", path.display()));
        let extension = Path::new(&file.local_path)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase);
        let is_package = extension
            .as_deref()
            .is_some_and(|ext| matches!(ext, "xlsx" | "xlsm" | "xltx" | "xltm"));
        if !is_package {
            if file.local_path.ends_with("vbaProject.bin") {
                let before = bytes.clone();
                match parse_project(&bytes) {
                    Ok(project) => {
                        assert!(!project.modules().is_empty(), "{id}: modules");
                        assert_eq!(bytes, before, "{id}: parse is read-only");
                        raw_vba_parsed += 1;
                    }
                    Err(error) => {
                        assert!(!error.to_string().is_empty(), "{id}: typed error");
                        raw_vba_failures += 1;
                    }
                }
            }
            continue;
        }
        package_files += 1;
        let validator_before = validate_bytes(&bytes, &limits);
        match ImportedWorkbook::from_bytes(&bytes) {
            Err(error) => {
                assert!(
                    !error.to_string().is_empty(),
                    "{id}: typed import error has empty message"
                );
                typed_import_failures += 1;
            }
            Ok(imported) => {
                imported_count += 1;
                assert!(
                    validator_before.is_valid(),
                    "{id}: imported wild fixture failed own validator: {:#?}",
                    validator_before.errors()
                );
                let graph = imported.graph();
                assert!(graph.node_count() > 0, "{id}: graph nodes");
                let repeat_graph = imported.graph();
                assert_eq!(graph.node_count(), repeat_graph.node_count(), "{id}");
                assert_eq!(graph.edge_count(), repeat_graph.edge_count(), "{id}");

                match imported.evaluate() {
                    Ok(_) => evaluation_ok += 1,
                    Err(error) => {
                        assert!(!error.to_string().is_empty(), "{id}");
                        evaluation_typed_failures += 1;
                    }
                }

                match Runtime::from_document(
                    imported.document().clone(),
                    BindingManifest::new(),
                    RuntimeOptions::default(),
                ) {
                    Ok(mut runtime) => match runtime.recalculate() {
                        Ok(_) => runtime_ok += 1,
                        Err(error) => {
                            assert!(!error.to_string().is_empty(), "{id}");
                            runtime_typed_failures += 1;
                        }
                    },
                    Err(error) => {
                        assert!(!error.to_string().is_empty(), "{id}");
                        runtime_typed_failures += 1;
                    }
                }

                if let Some(vba_bytes) = imported.vba_project_bytes() {
                    vba_parts_seen += 1;
                    let before = vba_bytes.to_vec();
                    match parse_project(vba_bytes) {
                        Ok(project) => {
                            let _ = project.metadata();
                            vba_projects_parsed += 1;
                        }
                        Err(error) => {
                            assert!(!error.to_string().is_empty(), "{id}");
                            vba_project_parse_failures += 1;
                        }
                    }
                    assert_eq!(
                        imported.vba_project_bytes(),
                        Some(before.as_slice()),
                        "{id}: read-only VBA parse"
                    );
                }

                assert_bundle_roundtrip(&bytes, imported.document(), &file.id, true);
                let emitted = imported.emit().expect("wild F0 emit");
                assert_eq!(emitted.bytes, bytes, "{id}: direct F0 emit");
                assert!(validate_bytes(&emitted.bytes, &limits).is_valid());
                let reimported = ImportedWorkbook::from_bytes(&emitted.bytes)
                    .unwrap_or_else(|error| panic!("{id}: reimport emitted: {error}"));
                assert_eq!(
                    reimported.workbook().sheets().len(),
                    imported.workbook().sheets().len(),
                    "{id}: reimport sheet count"
                );
            }
        }
    }

    assert!(
        handled_files > 0,
        "wild stress part {part}/{parts} handled no files"
    );
    println!(
        "wild stress part {part}/{parts}: files={handled_files} packages={package_files} imported={imported_count} typed_import_failures={typed_import_failures} evaluation_ok={evaluation_ok} evaluation_typed_failures={evaluation_typed_failures} runtime_ok={runtime_ok} runtime_typed_failures={runtime_typed_failures} vba_parts={vba_parts_seen} vba_parsed={vba_projects_parsed} vba_parse_failures={vba_project_parse_failures} raw_vba_parsed={raw_vba_parsed} raw_vba_failures={raw_vba_failures}"
    );
}

#[test]
fn wild_partition_assignment_covers_every_file_once() {
    let corpus = load_demo_set_1().expect("load demo-set-1");
    let buckets = wild_partition_buckets(corpus.files(), WILD_STRESS_PARTS);
    let mut seen = vec![false; corpus.files().len()];
    for bucket in &buckets {
        for &index in bucket {
            assert!(!seen[index], "file index {index} assigned twice");
            seen[index] = true;
        }
    }
    assert!(seen.into_iter().all(|assigned| assigned));
}

macro_rules! wild_stress_part_tests {
    ($($name:ident => $part:expr),+ $(,)?) => {
        $(
            #[test]
            fn $name() {
                run_wild_stress_part($part, WILD_STRESS_PARTS);
            }
        )+
    };
}

wild_stress_part_tests!(
    wild_corpus_stress_part_00 => 0,
    wild_corpus_stress_part_01 => 1,
    wild_corpus_stress_part_02 => 2,
    wild_corpus_stress_part_03 => 3,
    wild_corpus_stress_part_04 => 4,
    wild_corpus_stress_part_05 => 5,
    wild_corpus_stress_part_06 => 6,
    wild_corpus_stress_part_07 => 7,
    wild_corpus_stress_part_08 => 8,
    wild_corpus_stress_part_09 => 9,
    wild_corpus_stress_part_10 => 10,
    wild_corpus_stress_part_11 => 11,
);
