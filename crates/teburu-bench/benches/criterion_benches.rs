//! Criterion micro/macro benchmarks for Teburu (M1-23/M12-08).
//!
//! Smoke: `cargo bench -p teburu-bench --bench criterion_benches -- --test`
//! Full:  `cargo bench -p teburu-bench --bench criterion_benches`

use std::hint::black_box;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use teburu::bundle::{
    emit_document_default, export_bundle_json, export_bundle_ndjson, export_bundle_zip_bytes,
    import_bundle_json, import_bundle_zip_bytes,
};
use teburu::runtime::Runtime;
use teburu::teburu_calc::{
    BindOptions, MockEnvironment, bind_workbook, build_calc_graph, evaluate_workbook,
    workbook_session_builder,
};
use teburu::teburu_core::address::CellAddr;
use teburu::teburu_core::document::WorkbookDocument;
use teburu::teburu_core::value::CellValue;
use teburu::teburu_core::{Limits, sha256_hex};
use teburu::teburu_formula::parse_formula;
use teburu::teburu_runtime::{
    BindingManifest, BindingTarget, BindingType, InputBinding, InputValue, OutputBinding,
};
use teburu::teburu_vba::{
    ExecutionLimits, Interpreter, PendingInteractionKind, Program, RuntimeWorkbookHost,
    SandboxHost, SessionOutcome, Value as VbaValue, VbaProject, VbaSession,
};
use teburu::teburu_wire::base64;
use teburu::workbook::ImportedWorkbook;
use teburu_testkit::{
    FixtureModule, FormulaFixture, VbaProjectBuilder, chain_formula_workbook, dense_xlsx,
    formula_samples, linear_formula_workbook, lookup_criteria_workbook, spill_workbook,
    vba_benchmark_module,
};

fn bench_formula_parse(c: &mut Criterion) {
    let samples = formula_samples();
    c.bench_function("formula_parse_samples", |bencher| {
        bencher.iter(|| {
            let mut total = 0usize;
            for formula in samples {
                let parsed = parse_formula(formula).expect("formula parses");
                total += parsed.raw().len();
            }
            black_box(total);
        });
    });
}

fn bench_formula_bind(c: &mut Criterion) {
    let workbook = linear_formula_workbook(500).expect("fixture");
    let options = BindOptions::new();
    c.bench_function("formula_bind_500", |bencher| {
        bencher.iter(|| {
            let bound = bind_workbook(&workbook, &options);
            black_box(bound.len());
        });
    });
}

fn bench_calc_dependency_graph(c: &mut Criterion) {
    let workbook = chain_formula_workbook(500).expect("fixture");
    let bound = bind_workbook(&workbook, &BindOptions::new());
    c.bench_function("calc_dependency_graph_500", |bencher| {
        bencher.iter(|| {
            let graph = build_calc_graph(&workbook, &bound);
            black_box(graph.node_count());
        });
    });
}

fn bench_calc_full_recalc(c: &mut Criterion) {
    let workbook = linear_formula_workbook(500).expect("fixture");
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    c.bench_function("calc_full_recalc_500", |bencher| {
        bencher.iter(|| {
            let mut env = MockEnvironment::default();
            let evaluation =
                evaluate_workbook(&workbook, &registry, &mut env, &limits).expect("evaluation");
            black_box(evaluation.len());
        });
    });
}

fn bench_calc_lookup_criteria(c: &mut Criterion) {
    let workbook = lookup_criteria_workbook(500).expect("fixture");
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    c.bench_function("calc_lookup_criteria_500_rows", |bencher| {
        bencher.iter(|| {
            let mut env = MockEnvironment::default();
            let evaluation =
                evaluate_workbook(&workbook, &registry, &mut env, &limits).expect("evaluation");
            black_box(evaluation.len());
        });
    });
}

fn bench_calc_spill_and_iterative(c: &mut Criterion) {
    let registry = teburu::teburu_functions::builtin_registry();
    let limits = Limits::default();
    let spill = spill_workbook(16, 16).expect("fixture");
    c.bench_function("calc_spill_16x16", |bencher| {
        bencher.iter(|| {
            let mut env = MockEnvironment::default();
            let evaluation =
                evaluate_workbook(&spill, &registry, &mut env, &limits).expect("evaluation");
            black_box(evaluation.len());
        });
    });
    let iterative = teburu_testkit::iterative_workbook(80).expect("fixture");
    c.bench_function("calc_iterative_80", |bencher| {
        bencher.iter(|| {
            let mut env = MockEnvironment::default();
            let evaluation =
                evaluate_workbook(&iterative, &registry, &mut env, &limits).expect("evaluation");
            black_box(evaluation.iterative.len());
        });
    });
}

fn bench_calc_incremental_edit(c: &mut Criterion) {
    let workbook = linear_formula_workbook(1000).expect("fixture");
    let sheet_id = workbook
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    let addr = CellAddr::parse_a1("A1").expect("A1");
    let mut session =
        workbook_session_builder(workbook, teburu::teburu_functions::builtin_registry()).build();
    session.recalculate_full().expect("initial recalc");
    let mut tick = 0u64;
    c.bench_function("calc_incremental_single_edit_1000", |bencher| {
        bencher.iter(|| {
            tick = tick.wrapping_add(1);
            let value = CellValue::number((tick % 1000 + 1) as f64).expect("finite");
            session
                .set_cell_value(&sheet_id, addr, value)
                .expect("edit");
            let result = session.recalculate().expect("recalc");
            black_box(result.stats().evaluated_cells);
        });
    });
}

fn bench_ooxml(c: &mut Criterion) {
    let dataset = dense_xlsx(40, 8).expect("fixture");
    let bytes = dataset.bytes;
    let imported = ImportedWorkbook::from_bytes(&bytes).expect("import");
    c.bench_function("ooxml_import_dense_320_cells", |bencher| {
        bencher.iter(|| {
            let imported = ImportedWorkbook::from_bytes(&bytes).expect("import");
            black_box(imported.workbook().cell_count());
        });
    });
    c.bench_function("ooxml_graph_dense_320_cells", |bencher| {
        bencher.iter(|| {
            let graph = imported.graph();
            black_box(graph.node_count());
        });
    });
    c.bench_function("ooxml_emit_f0", |bencher| {
        bencher.iter(|| {
            let emitted = imported.emit().expect("emit");
            black_box(emitted.bytes.len());
        });
    });
    let mut document = imported.into_document();
    let sheet_id = document
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet")
        .id()
        .clone();
    document
        .apply_a1_edit(
            &sheet_id,
            "A1",
            teburu::teburu_core::document::CellEdit::SetValue(
                CellValue::number(9999.0).expect("finite"),
            ),
        )
        .expect("edit");
    c.bench_function("ooxml_patch_emit", |bencher| {
        bencher.iter(|| {
            let emitted = emit_document_default(&document).expect("emit");
            black_box(emitted.bytes.len());
        });
    });
}

fn bench_bundle_codecs(c: &mut Criterion) {
    let dataset = dense_xlsx(20, 6).expect("fixture");
    let imported = ImportedWorkbook::from_bytes(&dataset.bytes).expect("import");
    let document = Arc::new(imported.into_document());
    let json = export_bundle_json(&document).expect("json");
    let zip = export_bundle_zip_bytes(&document).expect("zip");
    c.bench_function("bundle_json_export", |bencher| {
        bencher.iter(|| {
            let output = export_bundle_json(&document).expect("json");
            black_box(output.len());
        });
    });
    c.bench_function("bundle_json_import", |bencher| {
        bencher.iter(|| {
            let restored = import_bundle_json(&json).expect("import");
            black_box(restored.document().expect("doc").revision());
        });
    });
    c.bench_function("bundle_ndjson_export", |bencher| {
        bencher.iter(|| {
            let entries = export_bundle_ndjson(&document).expect("ndjson");
            black_box(entries.len());
        });
    });
    c.bench_function("bundle_zip_export", |bencher| {
        bencher.iter(|| {
            let bytes = export_bundle_zip_bytes(&document).expect("zip");
            black_box(bytes.len());
        });
    });
    c.bench_function("bundle_zip_import", |bencher| {
        bencher.iter(|| {
            let restored = import_bundle_zip_bytes(&zip).expect("import");
            black_box(restored.document().expect("doc").revision());
        });
    });
    let blob: Vec<u8> = (0..64 * 1024).map(|i| (i % 251) as u8).collect();
    c.bench_function("wire_blob_base64_sha256_64k", |bencher| {
        bencher.iter(|| {
            let encoded = base64::encode(&blob);
            let decoded = base64::decode(&encoded).expect("decode");
            black_box(sha256_hex(&decoded));
        });
    });
}

fn bench_runtime(c: &mut Criterion) {
    let mut builder = teburu_testkit::WorkbookFixtureBuilder::new(
        teburu_testkit::OoxmlWorkbookKind::Xlsx,
        teburu_testkit::NamespaceFlavor::Transitional,
    );
    {
        let sheet = builder.sheet_mut(0).expect("sheet");
        sheet
            .set_value("A1", CellValue::number(1.0).expect("finite"))
            .expect("A1");
        sheet.set_formula("B1", "=A1*2").expect("B1");
        for row in 2..=24u32 {
            sheet
                .set_formula(&format!("B{row}"), format!("=B{}+1", row - 1))
                .expect("chain");
        }
    }
    let bytes = builder.build().expect("fixture");
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "in",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "out",
            BindingTarget::cell("Sheet1", "B24").expect("target"),
            BindingType::Number,
        ));
    let mut runtime = Runtime::from_xlsx(&bytes, manifest).expect("runtime");
    let mut tick = 0u64;
    c.bench_function("runtime_input_recalc_read_chain24", |bencher| {
        bencher.iter(|| {
            tick = tick.wrapping_add(1);
            runtime
                .set_input("in", InputValue::Number((tick % 100 + 1) as f64))
                .expect("input");
            runtime.recalculate().expect("recalc");
            let output = runtime.read_output("out").expect("output");
            black_box(output);
        });
    });
}

fn bench_vba(c: &mut Criterion) {
    let source = vba_benchmark_module(500);
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("Module1", source.clone()))
        .build()
        .expect("vba");
    c.bench_function("vba_parse_project", |bencher| {
        bencher.iter(|| {
            let project = VbaProject::parse(&project_bytes).expect("parse");
            black_box(project.modules().len());
        });
    });
    let project = VbaProject::parse(&project_bytes).expect("parse");
    c.bench_function("vba_compile_program", |bencher| {
        bencher.iter(|| {
            let program =
                Program::from_project(&project, &teburu::teburu_vba::ParserLimits::default())
                    .expect("compile");
            black_box(program.procedure_names().len());
        });
    });
    let program = Program::from_source(&source).expect("program");
    let mut interpreter = Interpreter::new(program.clone());
    c.bench_function("vba_call_add", |bencher| {
        bencher.iter(|| {
            let value = interpreter
                .run("Add", &[VbaValue::Long(2), VbaValue::Long(3)])
                .expect("call");
            black_box(value);
        });
    });
    let mut loop_interpreter = Interpreter::with_limits(
        program.clone(),
        ExecutionLimits {
            max_steps: 100_000_000,
            ..ExecutionLimits::default()
        },
    );
    c.bench_function("vba_loop_500", |bencher| {
        bencher.iter(|| {
            let value = loop_interpreter
                .run("LoopSum", &[VbaValue::Long(500)])
                .expect("loop");
            black_box(value);
        });
    });
    let range_program = Program::from_source(&vba_benchmark_module(50)).expect("program");
    let workbook = FormulaFixture::new()
        .with_number("A1", 0.0)
        .expect("A1")
        .build_workbook()
        .expect("workbook");
    let package =
        teburu::teburu_core::package::Package::from_parts(Vec::new(), None).expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("doc");
    let mut range_interpreter = Interpreter::with_host(
        range_program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    range_interpreter.enable_object_model();
    range_interpreter.set_workbook_host(Box::new(RuntimeWorkbookHost::new(document)));
    c.bench_function("vba_range_write_50", |bencher| {
        bencher.iter(|| {
            range_interpreter.run("BenchLoop", &[]).expect("range loop");
        });
    });
    let ask_program = Program::from_source(
        "Public Function AskOnce() As String\r\n    AskOnce = \"got:\" & InputBox(\"value?\")\r\nEnd Function\r\n",
    )
    .expect("program");
    c.bench_function("vba_input_resume", |bencher| {
        bencher.iter(|| {
            let mut host = SandboxHost::new();
            host.defer_inputs = true;
            let mut interpreter = Interpreter::with_host(
                ask_program.clone(),
                ExecutionLimits::default(),
                Box::new(host),
            );
            interpreter.enable_object_model();
            let mut session = VbaSession::new(interpreter);
            match session.start("AskOnce", &[]) {
                SessionOutcome::InputRequired { pending, .. } => {
                    let id = match &pending.kind {
                        PendingInteractionKind::Input(_) => pending.id.clone(),
                        _ => panic!("expected input pending"),
                    };
                    let outcome = session.provide_input(&id, "x").expect("resume");
                    black_box(outcome);
                }
                other => panic!("expected InputRequired, got {other:?}"),
            }
        });
    });
}

criterion_group!(
    benches,
    bench_formula_parse,
    bench_formula_bind,
    bench_calc_dependency_graph,
    bench_calc_full_recalc,
    bench_calc_lookup_criteria,
    bench_calc_spill_and_iterative,
    bench_calc_incremental_edit,
    bench_ooxml,
    bench_bundle_codecs,
    bench_runtime,
    bench_vba,
);
criterion_main!(benches);
