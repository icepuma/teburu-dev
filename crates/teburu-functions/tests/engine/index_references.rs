//! Checks `INDEX` as an operand of a reference operator, as in `A1:INDEX(...)`.

use super::*;
use teburu_calc::{EngineOptions, WorkbookSessionBuilder};

fn sheet() -> Fixture {
    let mut f = Fixture::new(&["S"]);
    for row in 1..=10 {
        f.set_number("S", &format!("A{row}"), f64::from(row));
        f.set_number("S", &format!("B{row}"), f64::from(row * 10));
        f.set_number("S", &format!("C{row}"), f64::from(row * 100));
    }
    f
}

fn eval(f: &Fixture, formula: &str) -> Value {
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    f.eval_with("S", formula, &mut env, &Limits::default(), &registry)
        .unwrap()
        .value
}

#[test]
fn index_is_a_reference_for_reference_operators() {
    let mut f = sheet();
    f.add_name("computed", "=S!$A$1:INDEX(S!$A$1:$A$5,4)");
    f.add_name("last", "=INDEX(S!$A$1:$A$10,COUNT(S!$A$1:$A$3))");
    f.add_name("alias", "=last");
    let n = Value::Number;
    for (formula, want) in [
        ("=SUM(A1:INDEX(A1:A10,3))", n(6.)),
        ("=SUM(INDEX(A1:A10,3):A1)", n(6.)),
        ("=SUM(INDEX(A1:A10,2):INDEX(A1:A10,4))", n(9.)),
        ("=SUM(A1:INDEX(A1:B10,2,2))", n(33.)),
        ("=SUM(A1:INDEX(A:B,3,1))", n(6.)),
        // Zero selects the complete row or column.
        ("=SUM(A2:INDEX(A1:B10,0,2))", n(605.)),
        ("=SUM(A2:INDEX(A1:B10,2,0))", n(22.)),
        ("=SUM(A2:INDEX(A1:B10,0,0))", n(605.)),
        // One number selects a column in a single row.
        ("=SUM(A2:INDEX(A2:C2,2))", n(22.)),
        ("=SUM(A1:INDEX(C1:C10,2))", n(333.)),
        ("=SUM((A1,INDEX(B1:B10,2)))", n(21.)),
        ("=SUM(A1:B3 INDEX(A1:B10,2,0))", n(22.)),
        ("=SUM(computed)", n(10.)),
        ("=SUM(A1:last)", n(6.)),
        ("=SUM(A1:alias)", n(6.)),
        ("=ROWS(A1:INDEX(A1:A10,7))", n(7.)),
        ("=VLOOKUP(2,A1:INDEX(A1:C10,5,3),3,FALSE)", n(200.)),
        ("=SUM(A1:INDEX(A1:A10,INDEX(A1:A10,3)))", n(6.)),
        ("=SUM(A1:INDEX(A1:A10,11))", Value::Error(ExcelError::Ref)),
        (
            "=SUM(A1:INDEX(A1:A10,1,1,2))",
            Value::Error(ExcelError::Ref),
        ),
        ("=SUM(A1:INDEX(A1:A10,-1))", Value::Error(ExcelError::Value)),
        ("=SUM(A1:INDEX({1,2},1))", Value::Error(ExcelError::Value)),
    ] {
        assert_eq!(eval(&f, formula), want, "{formula}");
    }
}

#[test]
fn index_stays_a_value_everywhere_else() {
    let mut f = sheet();
    f.set_text("S", "D1", "5");
    f.set_value("S", "D2", CellValue::Bool(true));
    let n = Value::Number;
    for (formula, want) in [
        ("=INDEX(A1:B9,2,1)", n(2.)),
        ("=SUM(INDEX(A1:B10,0,2))", n(550.)),
        ("=SUM(INDEX(A1:B10,2,0))", n(22.)),
        // SUM converts a text value but would skip a referenced text cell.
        ("=SUM(INDEX(D1:D2,1))", n(5.)),
        ("=SUM(INDEX(D1:D2,2))", n(1.)),
        ("=MATCH(INDEX(A1:A10,4),A1:A10,0)", n(4.)),
        ("=IF(INDEX(D1:D2,2),INDEX(B1:B10,3),0)", n(30.)),
        ("=INDEX({1,2;3,4},2,2)", n(4.)),
        ("=INDEX(A1:A10,11)", Value::Error(ExcelError::Ref)),
        ("=SUM(A1:A3)+INDEX(A1:A10,3)", n(9.)),
    ] {
        assert_eq!(eval(&f, formula), want, "{formula}");
    }
}

#[test]
fn index_ranges_add_no_edges_inside_their_source() {
    let mut f = Fixture::new(&["S"]);
    for row in 1..=1500 {
        f.set_formula("S", &format!("A{row}"), "=1");
        f.set_formula(
            "S",
            &format!("C{row}"),
            &format!("=SUM(A$1:INDEX(A$1:A$1500,{row}))"),
        );
        f.set_formula("S", &format!("D{row}"), "=INDEX(A$1:A$1500,2)");
    }
    let registry = teburu_functions::builtin_registry();
    let (mut env, limits) = (MockEnvironment::default(), Limits::default());
    let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_profiled(&|| 0.)
        .unwrap();
    assert_eq!(p.passes, 1);
    assert!(result.dynamic_edges.is_empty());
    assert!(result.diagnostics.is_empty());
    let cell = |addr: &str| result.cell_value(&f.sheet_id("S"), CellAddr::parse_a1(addr).unwrap());
    assert_eq!(cell("C1500"), Some(&Value::Number(1500.)));

    // This range contains column B, which no argument names.
    f.set_formula("S", "E1", "=SUM(A1:INDEX(C1:C10,2))");
    let (result, _) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_profiled(&|| 0.)
        .unwrap();
    assert_eq!(result.dynamic_edges.len(), 1);
}

#[test]
fn edits_match_a_fresh_calculation() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |limit: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) % limit
    };
    let mut f = sheet();
    f.add_name("part", "=S!$A$1:INDEX(S!$C$1:$C$10,S!$G$2)");
    // Formulas inside the ranges, and one that reads another range.
    f.set_formula("S", "B4", "=A4*2");
    f.set_formula("S", "B7", "=SUM(A1:INDEX(A1:A10,G1))");
    f.set_formula("S", "C3", "=B7+1");
    f.set_formula("S", "H1", "=SUM(A1:INDEX(A1:A10,G1))");
    f.set_formula("S", "H2", "=SUM(A1:INDEX(C1:C10,G1))");
    f.set_formula("S", "H3", "=SUM(part)");
    f.set_formula("S", "H4", "=SUM(INDEX(A1:C10,G1,1):INDEX(A1:C10,G2,3))");
    f.set_formula("S", "H5", "=H1+H4+INDEX(C1:C10,G1)");
    // A computed row, and a range that can come to contain its own cell.
    f.set_formula("S", "G3", "=MOD(G1+G2,10)+1");
    f.set_formula("S", "H6", "=SUM(A1:INDEX(C1:C10,G3))");
    f.set_formula("S", "D12", "=SUM(B11:INDEX(E11:E20,G1))");
    f.set_number("S", "G1", 3.);
    f.set_number("S", "G2", 5.);
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    for tracing in [true, false] {
        let options = EngineOptions::default().with_tracing(tracing);
        let mut session = WorkbookSessionBuilder::new(f.workbook.clone(), registry.clone())
            .with_options(options)
            .build();
        session.recalculate().unwrap();
        for step in 0..300 {
            let (addr, value) = if random(2) == 0 {
                (format!("G{}", 1 + random(2)), random(12))
            } else {
                let col = ["A", "B", "C"][random(3) as usize];
                (format!("{col}{}", 1 + random(10)), random(50))
            };
            if ["B4", "B7", "C3"].contains(&addr.as_str()) {
                continue;
            }
            let key = CellAddr::parse_a1(&addr).unwrap();
            session
                .set_cell_value(&f.sheet_id("S"), key, CellValue::Number(value as f64))
                .unwrap();
            session.recalculate().unwrap();
            let mut env = MockEnvironment::default();
            let fresh = evaluate_workbook(session.workbook(), &registry, &mut env, &limits);
            let fresh = fresh.unwrap();
            assert_eq!(
                session.evaluation().values,
                fresh.values,
                "step {step}: {addr} = {value}"
            );
            assert_eq!(session.evaluation().dynamic_edges, fresh.dynamic_edges);
        }
    }
}
