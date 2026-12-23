use super::*;

#[test]
fn profiled_full_pass_counts_calls_without_recording_user_names() {
    let mut fixture = Fixture::new(&["Private"]);
    fixture.set_number("Private", "A1", 1.);
    fixture.set_number("Private", "A2", 2.);
    fixture.set_formula("Private", "B1", "=SUM(A1:A2)");
    fixture.set_formula("Private", "B2", "=SUM(A1:A2)+B1");
    fixture.set_formula("Private", "B3", "=PrivateFunction(A1)");
    fixture.set_formula("Private", "B4", "=ABS(1,2)");
    fixture.set_formula("Private", "B5", "=SQRT(-1)");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let mut eval = WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    let time = std::cell::Cell::new(0.);
    let (result, profile) = eval
        .evaluate_profiled(&|| {
            time.set(time.get() + 1.);
            time.get()
        })
        .expect("profile");
    assert_eq!(result, eval.evaluate_all().expect("unprofiled"));
    assert_eq!(profile.formulas, 5);
    assert!(profile.dependencies >= 3);
    assert_eq!(profile.passes, 1);
    // Wrong arity prevents dispatch. A valid call that returns an Excel error still counts.
    assert!(!profile.functions.contains_key("ABS"));
    assert_eq!(profile.functions["SQRT"], (1, 1.));
    assert_eq!(profile.functions.len(), 2);
    assert_eq!(profile.functions["SUM"], (2, 2.));
    assert!(profile.total_ms > profile.prepare_ms);

    let empty = FunctionRegistry::new();
    let mut eval = WorkbookEvaluator::new(&fixture.workbook, &empty, &mut env, &limits);
    let (_, profile) = eval.evaluate_profiled(&|| 0.).expect("empty registry");
    assert!(profile.functions.is_empty());
}

#[test]
fn sum_prefix_respects_row_order_fuel_and_non_numeric_cells() {
    let mut fixture = Fixture::new(&["Data"]);
    for (a, v) in [
        ("A1", 1e16),
        ("B1", -1e16),
        ("A2", 1.),
        ("B2", 2.),
        ("A3", 5.),
    ] {
        fixture.set_number("Data", a, v);
    }
    fixture.set_text("Data", "B3", "100");
    fixture.set_formula("Data", "C1", "=SUM(A1:B1)");
    fixture.set_formula("Data", "C2", "=SUM(A1:B2)");
    fixture.set_formula("Data", "C3", "=SUM(A1:B3)");
    fixture.set_formula("Data", "C4", "=SUM(A1:B2)");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let mut eval = WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    let result = eval.evaluate_all().expect("sum");
    let id = fixture.sheet_id("Data");
    for (a, v) in [("C1", 0.), ("C2", 3.), ("C3", 8.), ("C4", 3.)] {
        assert_eq!(
            result.cell_value(&id, CellAddr::parse_a1(a).expect("address")),
            Some(&Value::Number(v))
        );
    }
    eval.set_overlay(
        id.clone(),
        CellAddr::parse_a1("A2").expect("addr"),
        Value::Number(10.),
    );
    assert_eq!(
        eval.evaluate_all()
            .expect("overlay")
            .cell_value(&id, CellAddr::parse_a1("C2").expect("addr")),
        Some(&Value::Number(12.))
    );
    let low = limits.with_max_eval_steps(30);
    assert!(matches!(
        evaluate_workbook(&fixture.workbook, &registry, &mut env, &low),
        Err(teburu_calc::EvalError::FuelExhausted { .. })
    ));
}

#[test]
fn lookup_indexes_preserve_match_order_and_fallbacks() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=20 {
        f.set_number("S", &format!("A{i}"), f64::from((i - 1) / 2));
        f.set_number("S", &format!("B{i}"), f64::from(i));
        f.set_text("S", &format!("C{i}"), &format!("Name{i}"));
        f.set_number(
            "S",
            &format!("D{i}"),
            f64::from(if i == 20 { 0 } else { i }),
        );
        f.set_number("S", &format!("E{i}"), f64::from(i));
    }
    let cases = [
        ("=VLOOKUP(4,A1:B20,2,FALSE)", 9.),
        ("=VLOOKUP(4,A1:B20,2,TRUE)", 10.),
        ("=VLOOKUP(4.5,A1:B20,2,TRUE)", 10.),
        ("=MATCH(4,A1:A20,0)", 9.),
        ("=XLOOKUP(4,A1:A20,B1:B20)", 9.),
        ("=MATCH(\"name19\",C1:C20,0)", 19.),
        ("=MATCH(\"Name1?\",C1:C20,0)", 10.),
        ("=VLOOKUP(3,D1:E20,2,TRUE)", 20.),
        ("=IFERROR(VLOOKUP(99,A1:B20,2,FALSE),42)", 42.),
    ];
    for (i, (formula, _)) in cases.iter().enumerate() {
        f.set_formula("S", &format!("F{}", i + 1), formula);
    }
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let mut calc = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits);
    let (result, p) = calc.evaluate_profiled(&|| 0.).expect("profile");
    assert!(p.lookup_hits >= 3);
    for (i, (formula, want)) in cases.iter().enumerate() {
        assert_eq!(
            result.cell_value(&f.sheet_id("S"), CellAddr::new(i as u32 + 1, 6).unwrap()),
            Some(&Value::Number(*want)),
            "{formula}"
        );
    }
}

#[test]
fn stabilization_keeps_dynamic_dependents_and_reuses_static_results() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=24 {
        f.set_number("S", &format!("A{i}"), f64::from(i));
        f.set_formula("S", &format!("B{i}"), &format!("=A{i}+1"));
        f.set_formula("S", &format!("C{i}"), &format!("=SUM(A1:A{i})"));
        f.set_formula("S", &format!("D{i}"), &format!("=SUM(B1:B{i})"));
    }
    f.set_formula("S", "E1", "=INDIRECT(\"B1\")");
    f.set_formula("S", "E2", "=E1+2");
    // A dynamic cycle requires a second pass.
    f.set_formula("S", "Z1", "=INDIRECT(\"Z1\")");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let mut calc = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .with_options(teburu_calc::EngineOptions::default().with_tracing(false));
    let (result, p) = calc.evaluate_profiled(&|| 0.).expect("profile");
    assert_eq!(p.passes, 2);
    assert!(p.pass_stats[0].2);
    assert_eq!(p.pass_stats[1].1, 72);
    assert!(p.template_hits > 30);
    assert!(p.sum_hits >= 44);
    assert_eq!(
        result.cell_value(&f.sheet_id("S"), CellAddr::new(2, 5).unwrap()),
        Some(&Value::Number(4.))
    );
    assert_eq!(
        result.cell_value(&f.sheet_id("S"), CellAddr::new(24, 4).unwrap()),
        Some(&Value::Number(324.))
    );
    let slow = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .with_options(teburu_calc::EngineOptions::default().with_max_trace_entries(200))
        .evaluate_all()
        .unwrap();
    assert_eq!(result.values, slow.values);
    assert_eq!(result.dynamic_edges, slow.dynamic_edges);
}

#[test]
fn reused_bindings_match_independent_parsing_with_mixed_anchors() {
    let mut f = Fixture::new(&["S", "Data1", "Data2"]);
    for (i, raw) in [
        "=SUM(Data1!A$1:B1)+A1",
        "=SUM(Data1!A$1:B2)+A2",
        "=SUM(Data2!A$1:B3)+A3",
        "=SUM(Data2!A$1:B4)+A4",
        "=IF(A5=1,\"A5\",B5)",
        "=IF(A6=2,\"A6\",B6)",
        "=IF(A7=2,\"A6\",B7)",
        "=A8+1",
        "=A9+2",
        "=A10+2",
        "=SUM(A1:A1)",
        "=SUM(A1:A2)",
        "=SUM(A1:A1)",
    ]
    .iter()
    .enumerate()
    {
        f.set_formula("S", &format!("C{}", i + 1), raw);
    }
    let mut options = teburu_calc::BindOptions::default();
    let book = teburu_calc::bind_workbook(&f.workbook, &options);
    for entry in book.formulas {
        options.anchor = Some(entry.address);
        let fresh =
            teburu_calc::bind_formula(&f.workbook, &entry.sheet_id, &entry.raw_formula, &options);
        assert_eq!(entry.result, fresh);
    }
}

#[test]
fn horizontal_lookup_keeps_limits_and_nested_profile_times() {
    let mut f = Fixture::new(&["S"]);
    for (i, col) in ('A'..='T').enumerate() {
        f.set_number("S", &format!("{col}1"), (i / 2) as f64);
        f.set_formula("S", &format!("{col}2"), &format!("={}", i + 1));
    }
    f.set_formula("S", "A3", "=IF(TRUE,HLOOKUP(4,A1:T2,2,FALSE),0)");
    f.set_formula("S", "B3", "=HLOOKUP(4,A1:T2,2,TRUE)");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let tick = std::cell::Cell::new(0.);
    let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .with_options(teburu_calc::EngineOptions::default().with_tracing(false))
        .evaluate_profiled(&|| {
            tick.set(tick.get() + 1.);
            tick.get()
        })
        .unwrap();
    assert_eq!(p.lookup_hits, 1);
    assert!(p.exclusive_ms["IF"] < p.functions["IF"].1);
    for (col, want) in [(1, 9.), (2, 10.)] {
        assert_eq!(
            result.cell_value(&f.sheet_id("S"), CellAddr::new(3, col).unwrap()),
            Some(&Value::Number(want))
        );
    }
    let low = limits.with_max_array_cells(39);
    let result = f.eval_with("S", "=HLOOKUP(4,A1:T2,2,FALSE)", &mut env, &low, &registry);
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::ArrayLimitExceeded {
            cells: 40,
            limit: 39
        })
    ));
}

#[test]
fn failed_index_builds_leave_the_index_budget() {
    let mut f = Fixture::new(&["S"]);
    f.set_number("S", "A1", 1.);
    // An index does not keep text of this size.
    f.set_text("S", "A32", &"x".repeat((1 << 20) + 1));
    f.set_number("S", "B1", 1.);
    for row in 1..=4 {
        f.set_formula("S", &format!("C{row}"), "=XMATCH(1,A1:A32)");
    }
    f.set_formula("S", "C5", "=XMATCH(1,B1:B32)");
    let registry = teburu_functions::builtin_registry();
    // One index of 32 cells and 32 keys fits the budget four times.
    let limits = Limits::default().with_max_eval_steps(256);
    let mut env = MockEnvironment::default();
    let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_profiled(&|| 0.)
        .unwrap();
    assert_eq!(p.lookup_builds, 1);
    assert_eq!(p.lookup_refusals["unsupported_key"], 4);
    assert_eq!(p.lookup_refusals.get("build_budget"), None);
    for row in 1..=5 {
        assert_eq!(
            result.cell_value(&f.sheet_id("S"), CellAddr::new(row, 3).unwrap()),
            Some(&Value::Number(1.))
        );
    }
}

#[test]
fn stabilization_keeps_diagnostics_without_repeating_unrelated_work() {
    let mut f = Fixture::new(&["S"]);
    f.set_number("S", "A1", 7.);
    f.set_formula("S", "B1", "=INDIRECT(\"A1\")");
    f.set_formula("S", "B2", "=B1+1");
    f.set_formula("S", "C1", "=A1+1");
    f.set_formula("S", "C2", "=IFERROR(ABS(1,2),42)");
    f.set_formula("S", "C3", "=UnknownFunction(A1)");
    f.set_formula("S", "C4", "=CONCATENATE(A1,A1)");
    // A dynamic cycle requires a second pass.
    f.set_formula("S", "Z1", "=INDIRECT(\"Z1\")");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .with_options(teburu_calc::EngineOptions::default().with_tracing(false))
        .evaluate_profiled(&|| 0.)
        .unwrap();
    let traced = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_all()
        .unwrap();
    assert_eq!(p.pass_stats[1].1, 2);
    assert_eq!(p.functions["CONCATENATE"].0, 1);
    assert_eq!(p.functions["IFERROR"].0, 2);
    assert!(!traced.diagnostics.is_empty());
    assert_eq!(result.diagnostics, traced.diagnostics);
    assert_eq!(result.values, traced.values);
    assert_eq!(result.dynamic_edges, traced.dynamic_edges);
}

#[test]
fn approximate_lookup_uses_last_eligible_position_across_gaps_and_types() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=20 {
        f.set_formula("S", &format!("B{i}"), &format!("={i}"));
    }
    f.set_number("S", "A1", 3.);
    f.set_text("S", "A2", "Alpha");
    f.set_number("S", "A5", 8.);
    f.set_number("S", "A7", 3.);
    f.set_text("S", "A8", "Beta");
    f.set_number("S", "A9", 6.);
    f.set_number("S", "A10", 5.);
    for (i, key) in ["4", "8", "\"ALPHA\"", "\"bETA\"", "2"].iter().enumerate() {
        f.set_formula(
            "S",
            &format!("C{}", i + 1),
            &format!("=IFERROR(VLOOKUP({key},A1:B20,2,TRUE),0)"),
        );
    }
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_profiled(&|| 0.)
        .unwrap();
    for (i, want) in [7., 10., 2., 8., 0.].into_iter().enumerate() {
        assert_eq!(
            result.cell_value(&f.sheet_id("S"), CellAddr::new(i as u32 + 1, 3).unwrap()),
            Some(&Value::Number(want))
        );
    }
    assert_eq!(p.array_cells, 0);
    assert_eq!(p.lookup_hits, 4);
}

#[test]
fn cycle_only_excludes_its_own_chain_from_reuse() {
    let mut f = Fixture::new(&["S"]);
    f.set_formula("S", "A1", "=IF(FALSE,A1,7)");
    f.set_formula("S", "A2", "=A1+1");
    f.set_formula("S", "B1", "=INDIRECT(\"A1\")");
    f.set_formula("S", "B2", "=B1+1");
    f.set_formula("S", "C1", "=42");
    f.set_formula("S", "C2", "=C1+1");
    // A dynamic cycle requires a second pass.
    f.set_formula("S", "Z1", "=INDIRECT(\"Z1\")");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .with_options(teburu_calc::EngineOptions::default().with_tracing(false))
        .evaluate_profiled(&|| 0.)
        .unwrap();
    let traced = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_all()
        .unwrap();
    assert_eq!(result.values, traced.values);
    assert_eq!(result.dynamic_edges, traced.dynamic_edges);
    assert_eq!(result.diagnostics, traced.diagnostics);
    assert_eq!(p.passes, 2);
    assert_eq!(p.functions["IF"].0, 2);
    assert_eq!(p.pass_stats[1].1, 2);
}

#[test]
fn computed_lookup_column_reuses_completed_formula_table() {
    let mut f = Fixture::new(&["S"]);
    for i in 1..=20 {
        f.set_number("S", &format!("A{i}"), f64::from(i));
        f.set_formula("S", &format!("B{i}"), &format!("=A{i}*2"));
        f.set_formula(
            "S",
            &format!("C{i}"),
            &format!("=VLOOKUP(A{i},A1:B20,MATCH(4,B1:B20,0),FALSE)"),
        );
    }
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_profiled(&|| 0.)
        .unwrap();
    for row in 1..=20 {
        assert_eq!(
            result.cell_value(&f.sheet_id("S"), CellAddr::new(row, 3).unwrap()),
            Some(&Value::Number(f64::from(row * 2)))
        );
    }
    // VLOOKUP and MATCH each build one index and use it for the other rows.
    assert_eq!(p.array_cells, 0);
    assert_eq!((p.lookup_builds, p.lookup_hits), (2, 38));
    // An unrelated overlay keeps the indexes.
    let mut unrelated = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits);
    unrelated.set_overlay(f.sheet_id("S"), CellAddr::new(1, 4).unwrap(), Value::Empty);
    let (same, profile) = unrelated.evaluate_profiled(&|| 0.).unwrap();
    assert_eq!((profile.lookup_builds, profile.lookup_hits), (2, 38));
    assert_eq!(result, same);
    // An overlay inside both tables forces ordinary reads. It repeats the result of B1.
    let mut uncached = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits);
    uncached.set_overlay(
        f.sheet_id("S"),
        CellAddr::new(1, 2).unwrap(),
        Value::Number(2.),
    );
    let (reference, profile) = uncached.evaluate_profiled(&|| 0.).unwrap();
    assert_eq!(profile.array_cells, 800);
    assert_eq!(result.values, reference.values);
    let expected_before = result;

    // A changed producer must join the clean rows in the lookup index.
    let (mut session, _) =
        teburu_calc::WorkbookSessionBuilder::new(f.workbook.clone(), registry.clone())
            .build_profiled(&|| 0.)
            .unwrap();
    session
        .set_cell_value(
            &f.sheet_id("S"),
            CellAddr::new(20, 1).unwrap(),
            CellValue::Number(21.),
        )
        .unwrap();
    let edit = session.recalculate_profiled(&|| 0.).unwrap();
    let expected = evaluate_workbook(session.workbook(), &registry, &mut env, &limits).unwrap();
    assert_eq!(session.evaluation().values, expected.values);
    assert_eq!(session.evaluation().diagnostics, expected.diagnostics);
    assert_eq!(edit.lookup_hits, 38);
    assert_eq!(edit.array_cells, 0);

    // The 40 indexed searches use 640 steps. Reading the table would use 2,000.
    let low = limits.clone().with_max_eval_steps(1200);
    let indexed = evaluate_workbook(&f.workbook, &registry, &mut env, &low).unwrap();
    assert_eq!(indexed.values, expected_before.values);
    let low = limits.with_max_eval_steps(600);
    assert!(matches!(
        evaluate_workbook(&f.workbook, &registry, &mut env, &low),
        Err(teburu_calc::EvalError::FuelExhausted { .. })
    ));
}

#[test]
fn horizontal_bindings_match_fresh_parsing_and_keep_sheet_qualifiers() {
    let mut f = Fixture::new(&["S", "Input", "Other"]);
    for (col, source) in [("A", "AA"), ("B", "AB"), ("C", "AC"), ("D", "AD")] {
        f.set_formula("S", &format!("{col}1"), &format!("=Input!{source}1+1"));
        f.set_formula(
            "S",
            &format!("{col}2"),
            &format!("=SUM(Input!$A2:{source}$3)"),
        );
    }
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let (_, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_profiled(&|| 0.)
        .unwrap();
    assert_eq!(p.template_hits, 6);
    for (addr, text) in [
        ("E1", "=Other!AE1+1"),
        ("F1", "=Other!RC1+1"),
        ("E2", "=SUM(Input!$A2:rc3)"),
        ("A3", "=RA1+1"),
        ("B3", "=RC1+1"),
        ("C3", "=AA1+1"),
        ("D3", "=AB1+2"),
        ("E3", "=ZZ1+2"),
        ("F3", "=AAA1+2"),
        ("G3", "=XFE1+2"),
    ] {
        f.set_formula("S", addr, text);
    }
    let options = teburu_calc::BindOptions::default();
    for entry in teburu_calc::bind_workbook(&f.workbook, &options).formulas {
        let local = teburu_calc::BindOptions {
            anchor: Some(entry.address),
            ..options.clone()
        };
        assert_eq!(
            entry.result,
            teburu_calc::bind_formula(&f.workbook, &entry.sheet_id, &entry.raw_formula, &local),
            "{}",
            entry.raw_formula
        );
    }
}

#[test]
fn profiled_session_reuses_clean_cells_and_updates_indirect_names_and_ranges() {
    let mut fixture = Fixture::new(&["Data"]);
    let id = fixture.sheet_id("Data");
    fixture.set_number("Data", "A1", 1.);
    fixture.set_number("Data", "B2", 2.);
    fixture.set_number("Data", "C3", 3.);
    fixture.add_name("Amount", "Data!$B$2");
    fixture.set_formula("Data", "D1", "=SUM(A1:INDEX(C1:C3,3))");
    fixture.set_formula("Data", "D2", "=Amount+1");
    fixture.set_formula("Data", "D3", "=INDIRECT(IF(A1=1,\"B2\",\"C3\"))");
    fixture.set_formula("Data", "D4", "=D1+D2+D3");
    fixture.set_formula("Data", "E1", "=SUM(C3,42)");
    fixture.set_formula("Data", "E2", "=IF(TRUE,E1,E2)");
    let registry = teburu_functions::builtin_registry();
    let (mut session, first) =
        teburu_calc::WorkbookSessionBuilder::new(fixture.workbook, registry.clone())
            .build_profiled(&|| 0.)
            .expect("initial calculation");
    assert_eq!(first.formulas, 6);
    assert!(session.last_stats().full);
    for (addr, value) in [("B2", 5.), ("A1", 2.), ("B2", 7.), ("A1", 1.)] {
        session
            .set_cell_value(
                &id,
                CellAddr::parse_a1(addr).expect("address"),
                CellValue::Number(value),
            )
            .expect("edit");
        let p = session
            .recalculate_profiled(&|| 0.)
            .expect("edit calculation");
        let reference = evaluate_workbook(
            session.workbook(),
            &registry,
            &mut MockEnvironment::default(),
            &Limits::default(),
        )
        .expect("full calculation");
        assert_eq!(session.evaluation().values, reference.values);
        assert_eq!(session.evaluation().diagnostics, reference.diagnostics);
        assert_eq!(session.evaluation().dynamic_edges, reference.dynamic_edges);
        assert!(!session.last_stats().full);
        assert_eq!(session.last_stats().evaluated_cells, 4);
        assert_eq!(p.formulas, first.formulas);
        assert_eq!(p.pass_stats.len(), 1);
        assert_eq!(p.pass_stats[0].1, 2);
        assert_eq!(p.functions["INDIRECT"].0, 1);
        assert_eq!(p.prepare_ms, 0.);
    }
}

#[test]
fn fixed_clock_edits_track_offset_targets_without_cell_traces() {
    let mut f = Fixture::new(&["S"]);
    let id = f.sheet_id("S");
    f.set_number("S", "A1", 1.);
    f.set_number("S", "A2", 10.);
    f.set_number("S", "A3", 20.);
    f.set_number("S", "B1", 1.);
    f.add_name("Amount", "S!$A$2");
    f.set_formula("S", "C1", "=OFFSET(A1,B1,0)");
    f.set_formula("S", "C2", "=C1+1");
    f.set_formula("S", "D1", "=Amount+1");
    f.set_formula("S", "D2", "=TODAY()");
    f.set_formula("S", "E1", "=INDIRECT(\"A3\")+OFFSET(A1,1,0)");
    let registry = teburu_functions::builtin_registry();
    let clock = std::cell::Cell::new(0.);
    let now = || {
        clock.set(clock.get() + 1.);
        clock.get()
    };
    let (mut session, _) = teburu_calc::WorkbookSessionBuilder::new(f.workbook, registry.clone())
        .with_options(
            teburu_calc::EngineOptions::default()
                .with_fixed_clock(true)
                .with_max_trace_entries(0),
        )
        .build_profiled(&now)
        .unwrap();
    for (addr, value, count) in [
        ("F1", 9., 1),
        ("A2", 11., 4),
        ("B1", 2., 3),
        ("A2", 12., 2),
        ("A3", 21., 3),
        ("B1", 1., 3),
    ] {
        session
            .set_cell_value(
                &id,
                CellAddr::parse_a1(addr).unwrap(),
                CellValue::Number(value),
            )
            .unwrap();
        let p = session.recalculate_profiled(&now).unwrap();
        let full = evaluate_workbook(
            session.workbook(),
            &registry,
            &mut MockEnvironment::default(),
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(session.evaluation().values, full.values, "{addr}");
        assert_eq!(session.evaluation().diagnostics, full.diagnostics);
        assert_eq!(session.evaluation().dynamic_edges, full.dynamic_edges);
        assert!(session.trace().cells.is_empty());
        assert_eq!(session.last_stats().evaluated_cells, count, "{addr}");
        assert!(!p.functions.contains_key("TODAY"));
        assert_eq!(p.functions["INDIRECT"].0, 1);
        assert!(
            p.invalidation_ms > 0.
                && p.scheduling_ms > 0.
                && p.evaluation_ms > 0.
                && p.merge_ms > 0.
        );
        assert_eq!(
            p.total_ms,
            p.invalidation_ms + p.scheduling_ms + p.evaluation_ms + p.merge_ms
        );
    }
}

#[test]
fn dense_sumproduct_preserves_order_limits_and_sparse_positions() {
    let mut f = Fixture::new(&["S"]);
    for (row, value) in [1e16, -1e16, 1.0, 2.0].into_iter().enumerate() {
        f.set_number("S", &format!("A{}", row + 1), value);
        f.set_number("S", &format!("B{}", row + 1), 1.);
    }
    f.set_number("S", "D1", 10.);
    f.set_number("S", "E2", 20.);
    f.set_formula("S", "C1", "=SUMPRODUCT(A1:A4,B1:B4)");
    f.set_formula("S", "C2", "=SUMPRODUCT(D1:D2,E1:E2)");
    let registry = teburu_functions::builtin_registry();
    let mut env = MockEnvironment::default();
    let limits = Limits::default().with_max_array_cells(4);
    let id = f.sheet_id("S");
    let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
        .evaluate_profiled(&|| 0.)
        .unwrap();
    assert_eq!(
        result.cell_value(&id, CellAddr::new(1, 3).unwrap()),
        Some(&Value::Number(3.))
    );
    assert_eq!(
        result.cell_value(&id, CellAddr::new(2, 3).unwrap()),
        Some(&Value::Number(0.))
    );
    assert_eq!(p.array_cells, 4);
    let mut fallback = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits);
    fallback.set_overlay(id, CellAddr::new(1, 6).unwrap(), Value::Empty);
    assert_eq!(result, fallback.evaluate_all().unwrap());
    assert!(matches!(
        evaluate_workbook(
            &f.workbook,
            &registry,
            &mut env,
            &Limits::default().with_max_array_cells(3)
        ),
        Err(teburu_calc::EvalError::ArrayLimitExceeded { .. })
    ));
    assert!(matches!(
        evaluate_workbook(
            &f.workbook,
            &registry,
            &mut env,
            &limits.with_max_eval_steps(11)
        ),
        Err(teburu_calc::EvalError::FuelExhausted { .. })
    ));
}

#[test]
fn unchanged_offset_consumes_one_slot_in_the_dynamic_edge_budget() {
    let mut f = Fixture::new(&["S"]);
    f.set_number("S", "A1", 1.);
    f.set_number("S", "A2", 7.);
    f.set_number("S", "A3", 9.);
    f.set_number("S", "B1", 0.);
    f.set_formula("S", "C1", "=OFFSET(A1,1,0)");
    f.set_formula("S", "C2", "=IF(B1,OFFSET(A1,2,0),0)");
    let id = f.sheet_id("S");
    let registry = teburu_functions::builtin_registry();
    for cap in [1, 2] {
        let options = teburu_calc::EngineOptions::default()
            .with_fixed_clock(true)
            .with_max_dynamic_edges(cap);
        let (mut session, _) =
            teburu_calc::WorkbookSessionBuilder::new(f.workbook.clone(), registry.clone())
                .with_options(options)
                .build_profiled(&|| 0.)
                .unwrap();
        session
            .set_cell_value(&id, CellAddr::new(1, 2).unwrap(), CellValue::Number(1.))
            .unwrap();
        session.recalculate_profiled(&|| 0.).unwrap();
        assert_eq!(session.last_stats().evaluated_cells, 1);
        assert_eq!(session.dynamic_edges().len(), cap);
        assert_eq!(
            session
                .evaluation()
                .cell_value(&id, CellAddr::new(2, 3).unwrap()),
            Some(&Value::Number(9.))
        );
        assert_eq!(
            session
                .evaluation()
                .diagnostics
                .iter()
                .any(|d| d.code == teburu_calc::DIAG_DYNAMIC_PASS_LIMIT),
            cap == 1
        );
    }
}

#[test]
fn detached_sessions_with_overlays_match_new_calculations() {
    fn assert_send<T: Send>(value: T) -> T {
        value
    }
    let mut f = Fixture::new(&["S"]);
    for i in 1..=30 {
        f.set_number("S", &format!("A{i}"), f64::from(i));
        f.set_formula("S", &format!("B{i}"), &format!("=A{i}*2"));
        f.set_formula("S", &format!("C{i}"), &format!("=SUM(B$1:B{i})"));
        f.set_formula(
            "S",
            &format!("D{i}"),
            &format!("=VLOOKUP(A{i},A$1:B$30,2,FALSE)"),
        );
    }
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let sheet = f.sheet_id("S");
    let at = |row, col| (sheet.clone(), CellAddr::new(row, col).unwrap());
    let (session, profile) =
        teburu_calc::WorkbookSessionBuilder::new(f.workbook.clone(), registry.clone())
            .build_profiled(&|| 0.)
            .unwrap();
    assert!(profile.is_reusable(session.evaluation()));
    let mut detached = assert_send(session.detach());
    let mut overlays = std::collections::BTreeMap::new();
    // An input, a formula cell, an unrelated cell, then the input again.
    for (key, value) in [
        (at(3, 1), 7.),
        (at(5, 2), 1.),
        (at(1, 9), 4.),
        (at(3, 1), 8.),
    ] {
        overlays.insert(key, Value::Number(value));
        let mut session = detached.attach(Box::new(MockEnvironment::default()));
        session.set_overlays(overlays.clone());
        session.recalculate_profiled(&|| 0.).unwrap();
        let mut env = MockEnvironment::default();
        let mut fresh = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits);
        fresh.set_overlays(overlays.clone());
        let expected = fresh.evaluate_all().unwrap();
        assert_eq!(session.evaluation().values, expected.values);
        assert_eq!(session.evaluation().diagnostics, expected.diagnostics);
        detached = session.detach();
    }
    assert_eq!(
        detached.evaluation().cell_value(&sheet, at(5, 2).1),
        Some(&Value::Number(1.))
    );
}

/// Applies each edit with a new environment and compares the session with a
/// new calculation. Returns whether the session was reusable after each edit.
fn reuse_after_edits(f: Fixture, edits: &[(&str, f64)]) -> Vec<bool> {
    let registry = teburu_functions::builtin_registry();
    let id = f.sheet_id("S");
    let build = |workbook| {
        teburu_calc::WorkbookSessionBuilder::new(workbook, registry.clone())
            .with_options(teburu_calc::EngineOptions::default().with_fixed_clock(true))
            .build_profiled(&|| 0.)
            .unwrap()
    };
    let (mut session, _) = build(f.workbook);
    let mut reusable = Vec::new();
    for &(addr, value) in edits {
        session = session
            .detach()
            .attach(Box::new(MockEnvironment::default()));
        session
            .set_cell_value(
                &id,
                CellAddr::parse_a1(addr).unwrap(),
                CellValue::Number(value),
            )
            .unwrap();
        let profile = session.recalculate_profiled(&|| 0.).unwrap();
        let (full, _) = build(session.workbook().clone());
        let (actual, expected) = (session.evaluation(), full.evaluation());
        reusable.push(profile.is_reusable(actual));
        if reusable.last() == Some(&true) {
            assert_eq!(actual.values, expected.values, "{addr}={value}");
            assert_eq!(actual.spills, expected.spills, "{addr}={value}");
            assert_eq!(actual.diagnostics, expected.diagnostics, "{addr}={value}");
        }
    }
    reusable
}

#[test]
fn sessions_with_spills_or_random_numbers_match_new_calculations() {
    let inputs = |formulas: &[(&str, &str)]| {
        let mut f = Fixture::new(&["S"]);
        for i in 1..=6 {
            f.set_number("S", &format!("A{i}"), f64::from(i));
        }
        for (addr, formula) in formulas {
            f.set_formula("S", addr, formula);
        }
        f
    };
    let spills = [
        ("C1", "=SEQUENCE(A1+1)"),
        ("D1", "=SUM(C1#)"),
        ("E1", "=SORT(A1:A6,1,-1)"),
        ("F1", "=SUM(E:E)"),
        ("G1", "=A6*2"),
    ];
    // The last edit blocks the first spill.
    let edits = [("A6", 9.), ("A1", 0.), ("A1", 4.), ("A2", 7.), ("C2", 1.)];
    let mut expected = vec![true; 4];
    expected.push(false);
    assert_eq!(reuse_after_edits(inputs(&spills), &edits), expected);

    let random = [
        ("C1", "=RAND()"),
        ("C2", "=IF(A1>1,RAND(),0)"),
        ("C3", "=RANDBETWEEN(1,100)+A2"),
        ("C4", "=C1+C3"),
    ];
    let edits = [("A6", 9.), ("A1", 4.), ("A2", 5.), ("A1", 0.)];
    assert_eq!(reuse_after_edits(inputs(&random), &edits), [true; 4]);

    let both = [("C1", "=RAND()"), ("D1", "=SEQUENCE(3)")];
    assert_eq!(reuse_after_edits(inputs(&both), &[("A1", 4.)]), [false]);
}

#[test]
fn whole_columns_read_pending_spills_through_dynamic_references() {
    let mut f = Fixture::new(&["S"]);
    for (row, value) in [0., 3., 1., 3., 3., 3.].into_iter().enumerate() {
        f.set_number("S", &format!("A{}", row + 1), value);
    }
    f.set_number("S", "B6", 0.);
    for (addr, formula) in [
        ("F1", "=SUM(INDIRECT(\"F\"&(A4+1)))"),
        ("H1", "=COUNTIF(F:F,\">1\")"),
        ("J1", "=SUM(INDIRECT(\"H\"&(A5+1)))"),
        ("F8", "=OFFSET(A1,B6,0,2,1)"),
    ] {
        f.set_formula("S", addr, formula);
    }
    // J1 moves to H1, which counts F9 before F8 has spilled into it again.
    assert_eq!(reuse_after_edits(f, &[("A5", 0.)]), [true]);
}
