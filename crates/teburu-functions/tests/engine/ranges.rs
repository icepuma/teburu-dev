//! Checks that indexed, retained and clipped range reads match plain reads.

use super::*;
use teburu_calc::{CalculationProfile, EvalError, WorkbookEvaluation};

fn run(
    f: &Fixture,
    limits: &Limits,
) -> Result<(WorkbookEvaluation, CalculationProfile), EvalError> {
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    WorkbookEvaluator::new(&f.workbook, &registry, &mut env, limits).evaluate_profiled(&|| 0.)
}

/// An unrelated overlay disables every index and retained copy.
fn run_plain(f: &Fixture) -> WorkbookEvaluation {
    let registry = teburu_functions::builtin_registry();
    let (mut env, limits) = (MockEnvironment::default(), Limits::default());
    let mut eval = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits);
    eval.set_overlay(
        f.sheet_id("S"),
        CellAddr::parse_a1("ZZ999").unwrap(),
        Value::Empty,
    );
    eval.evaluate_all().unwrap()
}

fn value(f: &Fixture, result: &WorkbookEvaluation, addr: &str) -> Value {
    result
        .cell_value(&f.sheet_id("S"), CellAddr::parse_a1(addr).unwrap())
        .cloned()
        .unwrap_or(Value::Empty)
}

#[test]
fn computed_lookup_arguments_use_the_index() {
    for formulas in [false, true] {
        let mut f = Fixture::new(&["S"]);
        for i in 1..=20 {
            f.set_number("S", &format!("A{i}"), f64::from(i));
            if formulas {
                f.set_formula("S", &format!("B{i}"), &format!("=A{i}*2"));
            } else {
                f.set_number("S", &format!("B{i}"), f64::from(i * 2));
            }
            f.set_formula(
                "S",
                &format!("D{i}"),
                &format!("=VLOOKUP(A{i},A$1:B$20,F$1+1,F$2)"),
            );
        }
        f.set_number("S", "F1", 1.);
        f.set_value("S", "F2", CellValue::Bool(false));
        let (result, p) = run(&f, &Limits::default()).unwrap();
        assert_eq!(value(&f, &result, "D20"), Value::Number(40.));
        assert_eq!((p.lookup_builds, p.lookup_hits), (1, 19), "{formulas}");
        assert_eq!(p.array_cells, 0, "{formulas}");
        assert_eq!(result.values, run_plain(&f).values);
    }
}

#[test]
fn computed_lookup_arguments_keep_their_errors() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=20 {
        f.set_number("S", &format!("A{i}"), f64::from(i));
        f.set_formula("S", &format!("B{i}"), &format!("=A{i}*2"));
    }
    f.set_formula("S", "F1", "=1/0");
    f.set_formula("S", "F2", "=NA()");
    f.set_number("S", "F3", 0.);
    f.set_number("S", "F4", 3.);
    for (row, (formula, want)) in [
        ("=VLOOKUP(4,A1:B20,F1,F2)", ExcelError::Div0),
        ("=VLOOKUP(4,A1:B20,2,F2)", ExcelError::Na),
        ("=VLOOKUP(4,A1:B20,F3,F2)", ExcelError::Value),
        ("=VLOOKUP(4,A1:B20,F4,FALSE)", ExcelError::Ref),
        ("=VLOOKUP(F1,A1:B20,F2,FALSE)", ExcelError::Div0),
        ("=VLOOKUP(99,A1:B20,F4-1,FALSE)", ExcelError::Na),
    ]
    .into_iter()
    .enumerate()
    {
        let addr = format!("D{}", row + 1);
        f.set_formula("S", &addr, formula);
        let (result, _) = run(&f, &Limits::default()).unwrap();
        assert_eq!(value(&f, &result, &addr), Value::Error(want), "{formula}");
        assert_eq!(result.values, run_plain(&f).values, "{formula}");
    }
    // The array limit still applies before the column is known to be wrong.
    let low = Limits::default().with_max_array_cells(39);
    let mut f2 = Fixture::new(&["S"]);
    f2.set_number("S", "B20", 1.);
    f2.set_formula("S", "D1", "=VLOOKUP(4,A1:B20,1/0,FALSE)");
    assert!(matches!(
        run(&f2, &low),
        Err(EvalError::ArrayLimitExceeded {
            cells: 40,
            limit: 39
        })
    ));
}

#[test]
fn error_keys_do_not_prevent_an_index() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=40 {
        f.set_number("S", &format!("A{i}"), f64::from(i));
    }
    f.set_value("S", "A7", CellValue::Error(ExcelError::Na));
    f.set_formula("S", "C1", "=MATCH(40,A1:A40,0)");
    f.set_formula("S", "C2", "=MATCH(7,A1:A40,0)");
    f.set_formula("S", "C3", "=MATCH(7,A1:A40,1)");
    let (result, p) = run(&f, &Limits::default()).unwrap();
    assert_eq!(value(&f, &result, "C1"), Value::Number(40.));
    assert_eq!(value(&f, &result, "C2"), Value::Error(ExcelError::Na));
    assert_eq!(value(&f, &result, "C3"), Value::Number(6.));
    assert_eq!((p.lookup_builds, p.lookup_hits), (1, 2));
    assert_eq!(result.values, run_plain(&f).values);
}

#[test]
fn retained_ranges_survive_an_unrelated_spill_but_not_their_own() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=20 {
        f.set_number("S", &format!("A{i}"), f64::from(i));
        f.set_number("S", &format!("B{i}"), f64::from(i * 2));
    }
    f.set_formula("S", "H1", "=SEQUENCE(2)");
    for i in 1..=5 {
        f.set_formula(
            "S",
            &format!("D{i}"),
            &format!("=VLOOKUP({i},A1:B20,2,FALSE)"),
        );
        f.set_formula("S", &format!("E{i}"), &format!("=SUM(A1:A{})", 10 + i));
    }
    let (result, p) = run(&f, &Limits::default()).unwrap();
    assert_eq!(p.lookup_refusals.get("evaluation_state"), None);
    // A spill can add a second pass with the same reads.
    assert!(p.lookup_hits >= 4 && p.sum_hits >= 4, "{p:?}");
    assert_eq!(p.array_cells, 0);
    assert_eq!(result.values, run_plain(&f).values);

    // The spill reaches the ranges that the lookups and totals read.
    f.set_formula("S", "H1", "=SEQUENCE(40)+100");
    for i in 1..=5 {
        f.set_formula(
            "S",
            &format!("J{i}"),
            &format!("=MATCH({},H1:H60,0)", 110 + i),
        );
        f.set_formula("S", &format!("K{i}"), "=SUM(H1:H60)");
    }
    let (result, _) = run(&f, &Limits::default()).unwrap();
    assert_eq!(value(&f, &result, "J5"), Value::Number(15.));
    assert_eq!(value(&f, &result, "K1"), Value::Number(4820.));
    assert_eq!(result.values, run_plain(&f).values);
}

#[test]
fn running_sums_skip_text_booleans_and_blanks() {
    let mut f = Fixture::new(&["S"]);
    f.set_text("S", "A1", "Amount");
    f.set_formula("S", "A2", "=\"\"");
    f.set_value("S", "A3", CellValue::Bool(true));
    for i in 4..=30 {
        f.set_number("S", &format!("A{i}"), 0.1 * f64::from(i));
    }
    for i in 4..=30 {
        f.set_formula("S", &format!("C{i}"), &format!("=SUM(A$1:A{i})"));
    }
    let (result, p) = run(&f, &Limits::default()).unwrap();
    assert_eq!(p.sum_hits, 26);
    assert_eq!(result.values, run_plain(&f).values);
    // An error still reaches every total that includes it.
    f.set_value("S", "A20", CellValue::Error(ExcelError::Div0));
    let (result, _) = run(&f, &Limits::default()).unwrap();
    assert!(matches!(value(&f, &result, "C19"), Value::Number(_)));
    assert_eq!(value(&f, &result, "C20"), Value::Error(ExcelError::Div0));
    assert_eq!(value(&f, &result, "C30"), Value::Error(ExcelError::Div0));
    assert_eq!(result.values, run_plain(&f).values);
}

#[test]
fn array_cache_keeps_the_range_in_use() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=200 {
        f.set_number("S", &format!("A{i}"), f64::from(i));
    }
    f.set_formula("S", "A1", "=1");
    // LARGE copies its range. Read one range between nine others.
    for i in 1..=9 {
        f.set_formula("S", &format!("C{}", 2 * i - 1), "=LARGE(A1:A20,1)");
        let start = 20 * i + 1;
        let end = (start + 19).min(200);
        f.set_formula(
            "S",
            &format!("C{}", 2 * i),
            &format!("=LARGE(A{start}:A{end},1)"),
        );
    }
    let (_, p) = run(&f, &Limits::default()).unwrap();
    assert_eq!(p.array_cells, 200, "each range is copied once");
}

#[test]
fn whole_columns_use_the_stored_extent() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=20 {
        f.set_number("S", &format!("A{i}"), f64::from(i));
        f.set_number("S", &format!("B{i}"), f64::from(i * 2));
    }
    let n = Value::Number;
    let na = Value::Error(ExcelError::Na);
    let blanks = f64::from(teburu_core::address::MAX_ROWS) - 20.;
    let cases = [
        ("=INDEX(A:B,5,2)", n(10.)),
        ("=INDEX(B:B,MATCH(7,A:A,0))", n(14.)),
        ("=INDEX(A:B,1048576,2)", Value::Empty),
        ("=VLOOKUP(7,A:B,2,FALSE)", n(14.)),
        ("=VLOOKUP(7.5,A:B,2)", n(14.)),
        ("=VLOOKUP(99,A:B,2,FALSE)", na.clone()),
        ("=VLOOKUP(7,A:B,3,FALSE)", Value::Error(ExcelError::Ref)),
        ("=LOOKUP(7.5,A:A,B:B)", n(14.)),
        ("=LOOKUP(7.5,A:B)", n(14.)),
        ("=MATCH(99,A:A,0)", na),
        ("=MATCH(99,A:A,1)", n(20.)),
        ("=MATCH(Z99,A:A,0)", n(21.)),
        ("=XMATCH(Z99,A:A,0,-1)", n(1_048_576.)),
        ("=XLOOKUP(7,A:A,B:B)", n(14.)),
        ("=SUMIF(A:A,\">18\",B:B)", n(78.)),
        ("=SUMIFS(B:B,A:A,\">18\")", n(78.)),
        ("=COUNTIFS(A:A,\">18\")", n(2.)),
        ("=COUNTIFS(A:A,\"\")", n(blanks)),
        ("=COUNTIFS(A:A,\"\",B:B,\">1\")", n(0.)),
        ("=AVERAGEIF(A:A,\">18\",B:B)", n(39.)),
        ("=AVERAGEIFS(B:B,A:A,\">18\")", n(39.)),
        ("=MAXIFS(B:B,A:A,\"<5\")", n(8.)),
        ("=SUMPRODUCT(A:A,B:B)", n(5740.)),
    ];
    let limits = Limits::default();
    let registry = teburu_functions::builtin_registry();
    for (formula, want) in cases {
        let mut env = MockEnvironment::default();
        let got = f.eval_with("S", formula, &mut env, &limits, &registry);
        assert_eq!(got.unwrap().value, want, "{formula}");
    }
}

#[test]
fn whole_columns_include_spilled_cells_beyond_the_stored_extent() {
    let mut f = Fixture::new(&["S"]);
    f.set_formula("S", "A1", "=SEQUENCE(50)");
    f.set_formula("S", "C1", "=MATCH(50,A:A,0)");
    f.set_formula("S", "C2", "=SUMIF(A:A,\">48\")");
    f.set_formula("S", "C3", "=VLOOKUP(40,A:B,1,FALSE)");
    f.set_formula("S", "C4", "=MATCH(Z99,A:A,0)");
    // Dynamic references do not order the spill before the reader.
    f.set_formula("S", "C5", "=MATCH(50,INDIRECT(\"A1:A60\"),0)");
    f.set_formula("S", "C6", "=VLOOKUP(40,OFFSET(A1,0,0,60,2),1,FALSE)");
    let (result, _) = run(&f, &Limits::default()).unwrap();
    for (addr, want) in [
        ("C1", 50.),
        ("C2", 99.),
        ("C3", 40.),
        ("C4", 51.),
        ("C5", 50.),
        ("C6", 40.),
    ] {
        assert_eq!(value(&f, &result, addr), Value::Number(want), "{addr}");
    }
}

#[test]
fn many_indexed_lookups_stay_within_the_default_step_limit() {
    for lookup in [
        "VLOOKUP(A{i},A1:D2000,4,FALSE)",
        "VLOOKUP(A{i},A1:D2000,4,TRUE)",
        "INDEX(D1:D2000,MATCH(A{i},A1:A2000,0))",
        "INDEX(D1:D2000,MATCH(A{i},A1:A2000,1))",
        "XLOOKUP(A{i},A1:A2000,D1:D2000)",
    ] {
        let mut f = Fixture::new(&["S"]);
        for i in 1..=2000 {
            f.set_number("S", &format!("A{i}"), f64::from(i));
            f.set_formula("S", &format!("D{i}"), &format!("=A{i}*2"));
            let formula = lookup.replace("{i}", &i.to_string());
            f.set_formula("S", &format!("F{i}"), &format!("={formula}"));
            f.set_formula("S", &format!("G{i}"), &format!("={formula}+1"));
            f.set_formula("S", &format!("H{i}"), &format!("={formula}+2"));
        }
        let registry = teburu_functions::builtin_registry();
        let mut env = MockEnvironment::default();
        let limits = Limits::default();
        let result = teburu_calc::evaluate_workbook(&f.workbook, &registry, &mut env, &limits)
            .unwrap_or_else(|error| panic!("{lookup}: {error}"));
        assert_eq!(
            result.cell_value(&f.sheet_id("S"), CellAddr::parse_a1("H2000").unwrap()),
            Some(&Value::Number(4002.)),
            "{lookup}"
        );
    }
}
