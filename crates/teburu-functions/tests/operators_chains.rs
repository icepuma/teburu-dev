//! Long operator chains must not use one stack frame per operator.
mod common;

use common::Fixture;
use teburu_calc::binder::{BindFailure, BindOptions, bind_formula};
use teburu_calc::value::Value;
use teburu_calc::{MockEnvironment, evaluate_workbook};
use teburu_core::address::CellAddr;
use teburu_core::limits::Limits;
use teburu_core::value::ExcelError;

fn on_small_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(test)
        .expect("thread")
        .join()
        .expect("no panic");
}

fn calculate(raw: &str) -> [Option<Value>; 2] {
    let mut fixture = Fixture::new(&["S"]);
    fixture.set_number("S", "A1", 2.);
    fixture.set_formula("S", "B1", raw);
    fixture.set_formula("S", "B2", "=A1+1");
    let registry = teburu_functions::builtin_registry();
    let mut environment = MockEnvironment::default();
    let evaluation = evaluate_workbook(
        &fixture.workbook,
        &registry,
        &mut environment,
        &Limits::default(),
    )
    .expect("one formula cannot fail the workbook");
    ["B1", "B2"].map(|cell| {
        let address = CellAddr::parse_a1(cell).expect("cell");
        evaluation
            .formula_value(&fixture.sheet_id("S"), address)
            .cloned()
    })
}

#[test]
fn long_chains_calculate() {
    on_small_stack(|| {
        let ok = Some(Value::Number(3.));
        let sum = format!("={}", vec!["$A$1"; 1_000].join("+"));
        assert_eq!(calculate(&sum), [Some(Value::Number(2_000.)), ok.clone()]);
        let mixed = format!("=1{}", "-A1%*2".repeat(400));
        assert!(matches!(calculate(&mixed), [Some(Value::Number(_)), b] if b == ok));
        let union = format!("=SUM(({}))", vec!["A1:A2"; 600].join(","));
        assert!(matches!(calculate(&union), [Some(_), b] if b == ok));
    });
}

#[test]
fn excessive_chains_fail_only_their_own_cell() {
    on_small_stack(|| {
        for raw in [
            format!("=1{}", "%".repeat(8_000)),
            format!("={}", vec!["1"; 4_000].join("&")),
            format!("=A1{}", "#".repeat(8_000)),
            format!("=A1{}", "#".repeat(100)),
            format!("=F{}", "(1)".repeat(2_700)),
        ] {
            let [cell, other] = calculate(&raw);
            assert!(matches!(cell, Some(Value::Error(_))), "{cell:?}");
            assert_eq!(other, Some(Value::Number(3.)));
            let fixture = Fixture::new(&["S"]);
            let bound = bind_formula(
                &fixture.workbook,
                &fixture.sheet_id("S"),
                &raw,
                &BindOptions::default(),
            );
            assert!(
                matches!(
                    bound.failure,
                    Some(BindFailure::Parse {
                        kind: teburu_formula::ParseErrorKind::NestingLimitExceeded,
                        ..
                    })
                ),
                "{:?}",
                bound.failure
            );
        }
    });
}

#[test]
fn nesting_beyond_the_evaluation_limit_fails_only_its_own_cell() {
    // The parser counts 201 levels here and the evaluator about 400.
    let raw = format!("={}1{}", "ABS(".repeat(200), ")+1".repeat(200));
    let run = move || {
        let expected = [
            Some(Value::Error(ExcelError::Value)),
            Some(Value::Number(3.)),
        ];
        assert_eq!(calculate(&raw), expected);
        let raw = format!("={}1{}", "ABS(".repeat(100), ")+1".repeat(100));
        assert_eq!(calculate(&raw)[0], Some(Value::Number(101.)));
    };
    // Debug builds need more stack for this many nested calls.
    let thread = std::thread::Builder::new().stack_size(16 << 20);
    thread.spawn(run).expect("thread").join().expect("no panic");
}

#[test]
fn the_workbook_graph_projects_long_chains() {
    on_small_stack(|| {
        // The second formula is outside the compact arithmetic projection.
        for operator in ["+", "&"] {
            let mut fixture = Fixture::new(&["S"]);
            fixture.set_number("S", "A1", 2.);
            let raw = format!("={}", vec!["A1"; 1_000].join(operator));
            fixture.set_formula("S", "B1", &raw);
            let revision = teburu_core::ids::Revision::new(1);
            let result =
                teburu_graph::build_workbook_graph_from_workbook(&fixture.workbook, revision);
            assert!(!result.graph.nodes().is_empty());
        }
    });
}
