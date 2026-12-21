//! Defined names built on computed references and volatile functions.
mod common;

use common::Fixture;

use teburu_calc::value::Value;
use teburu_calc::{MockEnvironment, evaluate_workbook, workbook_session_builder};
use teburu_core::address::CellAddr;
use teburu_core::limits::Limits;

fn addr(cell: &str) -> CellAddr {
    CellAddr::parse_a1(cell).expect("cell")
}

fn fixture(names: &[(&str, &str)], formulas: &[(&str, &str)]) -> Fixture {
    let mut fixture = Fixture::new(&["S"]);
    for row in 1..=5 {
        fixture.set_number("S", &format!("A{row}"), f64::from(row));
        fixture.set_number("S", &format!("B{row}"), f64::from(row * 10));
    }
    for (name, text) in names {
        fixture.add_name(name, text);
    }
    for (cell, text) in formulas {
        fixture.set_formula("S", cell, text);
    }
    fixture
}

#[test]
fn names_evaluate_computed_references() {
    let names = [
        ("dyn", "=OFFSET(S!$A$1,0,0,3,1)"),
        ("text_ref", "=INDIRECT(\"S!A1:A3\")"),
        ("crossing", "=S!$A$2:$B$2 S!$B$1:$B$5"),
        ("computed", "=S!$A$1:OFFSET(S!$A$1,3,0)"),
        ("plain", "=S!$A$1:$A$2"),
        ("plain_union", "=(plain,S!$B$1)"),
        ("mixed_union", "=(dyn,S!$B$1)"),
        ("alias", "=dyn"),
    ];
    let cases = [
        ("=SUM(dyn)", 6.),
        ("=ROWS(dyn)", 3.),
        ("=SUM(text_ref)", 6.),
        ("=SUM(crossing)", 20.),
        ("=SUM(computed)", 10.),
        ("=SUM(plain_union)", 13.),
        ("=SUM(mixed_union)", 16.),
        ("=SUM(alias)", 6.),
        ("=SUM(OFFSET(dyn,1,0))", 9.),
    ];
    for (raw, expected) in cases {
        let fixture = fixture(&names, &[("D1", raw)]);
        let registry = teburu_functions::builtin_registry();
        let mut environment = MockEnvironment::default();
        let result = evaluate_workbook(
            &fixture.workbook,
            &registry,
            &mut environment,
            &Limits::default(),
        )
        .expect("evaluates");
        assert_eq!(
            result.formula_value(&fixture.sheet_id("S"), addr("D1")),
            Some(&Value::Number(expected)),
            "{raw}"
        );
    }
}

#[test]
fn spill_references_through_names_follow_the_computed_anchor() {
    let names = [
        ("moved", "=OFFSET(S!$D$1,0,1)"),
        ("spilled", "=S!$E$1#"),
        ("fixed", "=S!$E$1"),
    ];
    let formulas = [
        ("D1", "=7"),
        ("E1", "=SEQUENCE(3)"),
        ("G1", "=SUM(spilled)"),
        ("G2", "=SUM(fixed#)"),
    ];
    let fixture = fixture(&names, &formulas);
    let registry = teburu_functions::builtin_registry();
    let mut environment = MockEnvironment::default();
    let limits = Limits::default();
    let result = evaluate_workbook(&fixture.workbook, &registry, &mut environment, &limits)
        .expect("evaluates");
    for cell in ["G1", "G2"] {
        assert_eq!(
            result.formula_value(&fixture.sheet_id("S"), addr(cell)),
            Some(&Value::Number(6.)),
            "{cell}"
        );
    }
}

fn recalculate_twice(
    fixture: &Fixture,
    edit: Option<(&str, f64)>,
    cells: &[&str],
) -> [Vec<Option<Value>>; 2] {
    let registry = teburu_functions::builtin_registry();
    let mut environment = MockEnvironment::default();
    let limits = Limits::default();
    let mut session = workbook_session_builder(fixture.workbook.clone(), registry)
        .with_environment(&mut environment)
        .with_limits(&limits)
        .build();
    let sheet = fixture.sheet_id("S");
    let read = |session: &mut teburu_calc::WorkbookSession<'_>| {
        let result = session.recalculate().expect("calculates");
        let value = |cell: &&str| result.value(&sheet, addr(cell)).cloned();
        cells.iter().map(value).collect()
    };
    let first = read(&mut session);
    if let Some((cell, value)) = edit {
        session.set_overlay(sheet.clone(), addr(cell), Value::Number(value));
    }
    [first, read(&mut session)]
}

#[test]
fn edits_inside_a_computed_name_reach_its_users() {
    for refers_to in [
        "=S!$A$1:OFFSET(S!$A$1,3,0)",
        "=OFFSET(S!$A$1,0,0,4,1)",
        "=INDIRECT(\"S!A1:A4\")",
    ] {
        let fixture = fixture(&[("area", refers_to)], &[("D1", "=SUM(area)")]);
        let [_, second] = recalculate_twice(&fixture, Some(("A3", 103.)), &["D1"]);
        assert_eq!(second, [Some(Value::Number(110.))], "{refers_to}");
    }
}

#[test]
fn volatile_functions_in_names_recalculate() {
    let names = [("rnd", "=RAND()"), ("nested", "=1+rnd")];
    let formulas = [("D1", "=RAND()"), ("D2", "=rnd"), ("D3", "=nested")];
    let fixture = fixture(&names, &formulas);
    let [first, second] = recalculate_twice(&fixture, None, &["D1", "D2", "D3"]);
    for (first, second) in first.iter().zip(&second) {
        assert!(matches!(first, Some(Value::Number(_))));
        assert_ne!(first, second);
    }
}

#[test]
fn names_that_use_each_other_twice_are_classified_once() {
    let mut names: Vec<(String, String)> = (0..30)
        .map(|level| {
            let next = level + 1;
            (
                format!("level_x{level}"),
                format!("=IF(FALSE,level_x{next}+level_x{next},1)"),
            )
        })
        .collect();
    names.push(("level_x30".to_owned(), "=S!$A$1+S!$A$2".to_owned()));
    // A cycle reached through a doubled chain, and one reached from outside it.
    names.push(("ring_a".to_owned(), "=ring_b+ring_b".to_owned()));
    names.push(("ring_b".to_owned(), "=ring_a+ring_a".to_owned()));
    let names: Vec<_> = names
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let formulas = [
        ("D1", "=level_x0"),
        ("D2", "=ring_a"),
        ("D3", "=ring_b"),
        ("D4", "=level_x29"),
    ];
    let fixture = fixture(&names, &formulas);
    let [first, second] = recalculate_twice(&fixture, None, &["D1", "D2", "D3", "D4"]);
    let error = Some(Value::Error(teburu_core::value::ExcelError::Name));
    let one = Some(Value::Number(1.));
    assert_eq!(first, [one.clone(), error.clone(), error, one]);
    assert_eq!(first, second);
}

#[test]
fn the_name_depth_limit_does_not_depend_on_binding_order() {
    let names: Vec<(String, String)> = (0..40)
        .map(|level| (format!("level_x{level}"), format!("=level_x{}", level + 1)))
        .chain([("level_x40".to_owned(), "=S!$A$1".to_owned())])
        .collect();
    let names: Vec<_> = names
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let deep = "=level_x7";
    let allowed = "=level_x8";
    let error = Some(Value::Error(teburu_core::value::ExcelError::Name));
    let one = Some(Value::Number(1.));
    for (formulas, expected) in [
        ([("D1", deep), ("D2", allowed)], [&error, &one]),
        ([("D1", allowed), ("D2", deep)], [&one, &error]),
    ] {
        let fixture = fixture(&names, &formulas);
        let [first, _] = recalculate_twice(&fixture, None, &["D1", "D2"]);
        assert_eq!(first.iter().collect::<Vec<_>>(), expected);
    }
}
