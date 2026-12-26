//! Tests for persistent lookup/criteria indexes, invalidation,
//! `WorkbookSession::recalculate_in_place`, sparse dirty scheduling, and
//! repeat-query + streaming criteria aggregates across all `*IF`/`*IFS` functions.

use super::*;
use teburu_calc::{EngineOptions, EvalError, WorkbookSessionBuilder};

#[test]
fn persistent_lookup_index_reused_across_edits_and_invalidated_on_mutations() {
    let mut f = Fixture::new(&["S"]);
    let sheet = f.sheet_id("S");
    f.set_number("S", "A1", 10.0);
    for row in 1..=200 {
        f.set_number("S", &format!("B{row}"), f64::from(row));
        f.set_formula("S", &format!("C{row}"), &format!("=B{row}*2+1"));
    }
    for row in 1..=20 {
        f.set_formula(
            "S",
            &format!("D{row}"),
            &format!("=VLOOKUP($A$1+{row},$B$1:$C$200,2,FALSE)"),
        );
    }
    // Also exercise lazy approximate lane population on an exact-only table.
    f.set_formula("S", "E1", "=VLOOKUP($A$1+0.5,$B$1:$C$200,2,TRUE)");

    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let (mut session, initial) = WorkbookSessionBuilder::new(f.workbook.clone(), registry.clone())
        .with_limits(&limits)
        .build_profiled(&|| 0.0)
        .expect("initial build");
    assert_eq!((initial.lookup_builds, initial.lookup_hits), (1, 20));
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(23.0))
    );
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("E1").unwrap()),
        Some(&Value::Number(21.0))
    );

    // 1. Unrelated cell edit reuses persisted lookup index with zero rebuilds.
    session
        .set_cell_value(
            &sheet,
            CellAddr::parse_a1("A1").unwrap(),
            CellValue::Number(50.0),
        )
        .unwrap();
    let p1 = session.recalculate_profiled(&|| 0.0).expect("edit A1");
    assert_eq!((p1.lookup_builds, p1.lookup_hits), (0, 21));
    assert_eq!(p1.array_cells, 0);
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(103.0))
    );
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("E1").unwrap()),
        Some(&Value::Number(101.0))
    );

    // 2. Unrelated runtime overlay reuses persisted lookup index too.
    session.set_overlay(
        sheet.clone(),
        CellAddr::parse_a1("A1").unwrap(),
        Value::Number(100.0),
    );
    let p2 = session.recalculate_profiled(&|| 0.0).expect("overlay A1");
    assert_eq!((p2.lookup_builds, p2.lookup_hits), (0, 21));
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(203.0))
    );

    // 3. Edit inside B1:C200 evicts and rebuilds the lookup index.
    session.clear_overlays();
    let _ = session.recalculate_in_place().expect("clear overlays");
    session
        .set_cell_value(
            &sheet,
            CellAddr::parse_a1("B51").unwrap(),
            CellValue::Number(500.0),
        )
        .unwrap();
    let p3 = session.recalculate_profiled(&|| 0.0).expect("edit B51");
    assert_eq!(p3.lookup_builds, 1);
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Error(ExcelError::Na))
    );
    let mut env = MockEnvironment::default();
    let full = evaluate_workbook(session.workbook(), &registry, &mut env, &limits).unwrap();
    assert_eq!(session.evaluation().values, full.values);

    // 4. Overlay inside the lookup table bypasses the index and returns overlay result.
    session
        .set_cell_value(
            &sheet,
            CellAddr::parse_a1("B51").unwrap(),
            CellValue::Number(51.0),
        )
        .unwrap();
    let _ = session.recalculate_in_place().unwrap();
    session.set_overlay(
        sheet.clone(),
        CellAddr::parse_a1("C51").unwrap(),
        Value::Number(9999.0),
    );
    let p4 = session.recalculate_profiled(&|| 0.0).expect("overlay C51");
    assert_eq!(p4.lookup_builds, 0);
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(9999.0))
    );
    session.clear_overlays();
    let _ = session.recalculate_in_place().unwrap();
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(103.0))
    );

    // 5. DetachedSession move preserves warm index; clone starts with empty index.
    let detached = session.detach();
    let cloned = detached.clone();

    let mut moved = detached.attach(Box::new(MockEnvironment::default()));
    moved
        .set_cell_value(
            &sheet,
            CellAddr::parse_a1("A1").unwrap(),
            CellValue::Number(60.0),
        )
        .unwrap();
    let p_moved = moved.recalculate_profiled(&|| 0.0).unwrap();
    assert_eq!((p_moved.lookup_builds, p_moved.lookup_hits), (0, 21));
    assert_eq!(
        moved.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(123.0))
    );

    let mut from_clone = cloned.attach(Box::new(MockEnvironment::default()));
    from_clone
        .set_cell_value(
            &sheet,
            CellAddr::parse_a1("A1").unwrap(),
            CellValue::Number(60.0),
        )
        .unwrap();
    let p_clone = from_clone.recalculate_profiled(&|| 0.0).unwrap();
    assert_eq!((p_clone.lookup_builds, p_clone.lookup_hits), (1, 20));
    assert_eq!(from_clone.evaluation().values, moved.evaluation().values);

    // 6. Formula change clears persisted indexes and matches full recalculation.
    moved
        .set_cell_formula(&sheet, CellAddr::parse_a1("C61").unwrap(), "=B61*10")
        .unwrap();
    let _ = moved.recalculate_in_place().unwrap();
    assert_eq!(
        moved.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(610.0))
    );
    let full2 = evaluate_workbook(moved.workbook(), &registry, &mut env, &limits).unwrap();
    assert_eq!(moved.evaluation().values, full2.values);

    // 7. A dynamic spill that expands into the lookup table evicts the persisted index.
    let mut sp_f = Fixture::new(&["S"]);
    let sp_sheet = sp_f.sheet_id("S");
    sp_f.set_number("S", "A1", 1.0);
    for row in 1..=23 {
        sp_f.set_number("S", &format!("B{row}"), f64::from(row));
        sp_f.set_number("S", &format!("C{row}"), f64::from(row * 10));
    }
    sp_f.set_formula("S", "C23", "=IF(A1=1,230,SEQUENCE(2,1,900,1))");
    sp_f.set_formula("S", "D1", "=VLOOKUP(23,B1:C24,2,FALSE)");
    sp_f.set_formula("S", "D2", "=VLOOKUP(24,B1:C24,2,FALSE)");
    let (mut sp_session, _) = WorkbookSessionBuilder::new(sp_f.workbook, registry.clone())
        .with_limits(&limits)
        .build_profiled(&|| 0.0)
        .unwrap();
    assert_eq!(
        sp_session.value(&sp_sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(230.0))
    );
    sp_session
        .set_cell_value(
            &sp_sheet,
            CellAddr::parse_a1("A1").unwrap(),
            CellValue::Number(2.0),
        )
        .unwrap();
    let _ = sp_session.recalculate_in_place().unwrap();
    let sp_full = evaluate_workbook(sp_session.workbook(), &registry, &mut env, &limits).unwrap();
    assert_eq!(sp_session.evaluation().values, sp_full.values);
    assert_eq!(
        sp_session.value(&sp_sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(900.0))
    );
}

#[test]
fn recalculate_in_place_and_sparse_non_in_order_schedule_parity() {
    let mut f = Fixture::new(&["S"]);
    let sheet = f.sheet_id("S");
    // Out-of-order formulas: A1..A4 depend on D1..D4 so graph is NOT in_order.
    f.set_number("S", "Z1", 5.0);
    for row in 1..=4 {
        f.set_formula("S", &format!("A{row}"), &format!("=D{row}+10"));
    }
    // 120 unrelated formulas so dirty fraction is < 1/8 (triggers sparse rank path).
    for row in 1..=120 {
        f.set_number("S", &format!("B{row}"), f64::from(row));
        f.set_formula("S", &format!("C{row}"), &format!("=B{row}*3"));
    }
    for row in 1..=4 {
        f.set_formula("S", &format!("D{row}"), &format!("=$Z$1+{row}"));
    }

    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env_a = MockEnvironment::default();
    let mut env_b = MockEnvironment::default();
    let mut s_inplace = WorkbookSessionBuilder::new(f.workbook.clone(), registry.clone())
        .with_environment(&mut env_a)
        .with_limits(&limits)
        .build();
    let mut s_classic = WorkbookSessionBuilder::new(f.workbook, registry)
        .with_environment(&mut env_b)
        .with_limits(&limits)
        .build();

    let stats1 = s_inplace.recalculate_in_place().expect("initial in-place");
    let res1 = s_classic.recalculate().expect("initial classic");
    assert_eq!(stats1, res1.stats());
    assert_eq!(s_inplace.evaluation().values, res1.evaluation.values);
    assert_eq!(
        s_inplace.value(&sheet, CellAddr::parse_a1("A1").unwrap()),
        Some(&Value::Number(16.0))
    );

    // Sparse incremental edit (8 dirty nodes out of 128 -> rank-sorted sparse path).
    s_inplace
        .set_cell_value(
            &sheet,
            CellAddr::parse_a1("Z1").unwrap(),
            CellValue::Number(20.0),
        )
        .unwrap();
    s_classic
        .set_cell_value(
            &sheet,
            CellAddr::parse_a1("Z1").unwrap(),
            CellValue::Number(20.0),
        )
        .unwrap();

    // Tight per-call fuel budget must fail cleanly and preserve pending edits + limits.
    let tiny = limits.clone().with_max_eval_steps(2);
    let err = s_inplace
        .recalculate_in_place_with_limits(&tiny)
        .expect_err("expected FuelExhausted");
    assert!(matches!(err, EvalError::FuelExhausted { .. }));
    assert!(!s_inplace.pending_edits_is_empty());

    // Subsequent normal in-place recalc succeeds and matches classic recalculate + full.
    let stats2 = s_inplace
        .recalculate_in_place_with_limits(&limits)
        .expect("retry in-place");
    let res2 = s_classic.recalculate().expect("classic");
    assert_eq!(stats2, res2.stats());
    assert_eq!(s_inplace.evaluation().values, res2.evaluation.values);
    assert_eq!(
        s_inplace.value(&sheet, CellAddr::parse_a1("A4").unwrap()),
        Some(&Value::Number(34.0))
    );
    let full = s_classic.recalculate_full().expect("full");
    assert_eq!(s_inplace.evaluation().values, full.evaluation.values);
}

#[test]
fn criteria_aggregate_repeat_index_streaming_and_locale_parity() {
    let mut f = Fixture::new(&["S"]);
    let sheet = f.sheet_id("S");
    // Build a 40-row table with text, blanks, empty strings, errors, numeric text, and numbers.
    for row in 1..=40 {
        match row % 5 {
            0 => {
                // Leave column A blank on rows 5, 10, ..., 40.
                f.set_number("S", &format!("B{row}"), f64::from(row));
            }
            1 => {
                f.set_text("S", &format!("A{row}"), "Alpha");
                f.set_number("S", &format!("B{row}"), f64::from(row * 10));
            }
            2 => {
                f.set_text("S", &format!("A{row}"), "alpha");
                f.set_number("S", &format!("B{row}"), f64::from(row * 10));
            }
            3 => {
                f.set_text("S", &format!("A{row}"), "Beta");
                f.set_number("S", &format!("B{row}"), f64::from(row * 10));
            }
            _ => {
                f.set_text("S", &format!("A{row}"), "");
                f.set_number("S", &format!("B{row}"), f64::from(row));
            }
        }
        f.set_number("S", &format!("C{row}"), f64::from(row % 3));
    }
    // Non-matching error in criteria column (must never match or propagate).
    f.set_value("S", "A3", CellValue::Error(ExcelError::Na));
    // Non-matching error in target column (must NOT propagate when querying Alpha).
    f.set_text("S", "A38", "Gamma");
    f.set_value("S", "B38", CellValue::Error(ExcelError::Div0));
    // Numeric text cell (tests locale-sensitive numeric text fallback).
    f.set_text("S", "A37", "1,5");
    f.set_number("S", "B37", 77.0);

    let formulas = [
        // 1st, 2nd, 3rd+ exact queries on (A1:A40, B1:B40) exercise 1st-scan -> 2nd-build -> 3rd-hit
        "=SUMIF(A1:A40,\"ALPHA\",B1:B40)",
        "=SUMIF(A1:A40,\"beta\",B1:B40)",
        "=SUMIF(A1:A40,\"\",B1:B40)",
        "=AVERAGEIF(A1:A40,\"alpha\",B1:B40)",
        "=AVERAGEIF(A1:A40,\"missing\",B1:B40)",
        "=MINIFS(B1:B40,A1:A40,\"alpha\")",
        "=MAXIFS(B1:B40,A1:A40,\"alpha\")",
        "=MINIFS(B1:B40,A1:A40,\"missing\")",
        "=MAXIFS(B1:B40,A1:A40,\"missing\")",
        // Error in matching target row propagates; non-matching does not.
        "=SUMIF(A1:A40,\"gamma\",B1:B40)",
        "=AVERAGEIF(A1:A40,\"gamma\",B1:B40)",
        "=MAXIFS(B1:B40,A1:A40,\"gamma\")",
        // COUNTIF reuses (A1:A40, Some(B1:B40)) CriteriaTable + handles whole-column omitted blanks.
        "=COUNTIF(A1:A40,\"alpha\")",
        "=COUNTIF(A1:A40,\"\")",
        "=COUNTIF(A1:A40,\"<>\")",
        "=COUNTIF(A:A,\"\")",
        "=COUNTIF(A:A,\"alpha\")",
        // Multi-pair *IFS & target==pair reuse & whole-column COUNTIFS.
        "=SUMIFS(B1:B40,A1:A40,\"alpha\",B1:B40,\">=100\")",
        "=AVERAGEIFS(B1:B40,A1:A40,\"alpha\",C1:C40,\">0\")",
        "=COUNTIFS(A1:A40,\"alpha\",C1:C40,\">0\")",
        "=COUNTIFS(A:A,\"\",C:C,\"\")",
        "=MINIFS(B1:B40,A1:A40,\"alpha\",B1:B40,\">50\")",
        "=MAXIFS(B1:B40,A1:A40,\"alpha\",B1:B40,\"<200\")",
        // 2-arg SUMIF and AVERAGEIF (target == criteria).
        "=SUMIF(B1:B40,\">100\")",
        "=AVERAGEIF(B1:B40,\">100\")",
        // Numeric text query ("1,5" matches 1.5 under de-DE, not under en-US).
        "=SUMIF(A1:A40,1.5,B1:B40)",
        "=COUNTIF(A1:A40,1.5)",
    ];
    for (idx, formula) in formulas.iter().enumerate() {
        f.set_formula("S", &format!("E{}", idx + 1), formula);
    }

    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();

    // Compare indexed/streaming evaluation against plain fallback (overlay on A1 forces fallback).
    for locale in [Locale::en_us(), Locale::de_de()] {
        let mut env_fast = MockEnvironment::default().with_locale(locale.clone());
        let (fast, profile) =
            WorkbookEvaluator::new(&f.workbook, &registry, &mut env_fast, &limits)
                .with_options(EngineOptions::default().with_tracing(false))
                .evaluate_profiled(&|| 0.0)
                .expect("fast eval");
        // 3rd+ exact queries on (A1:A40, B1:B40) + COUNTIF reuse hit CriteriaTable.
        assert!(
            profile.sum_hits >= 5,
            "expected CriteriaTable hits, got {profile:?}"
        );

        let mut env_plain = MockEnvironment::default().with_locale(locale.clone());
        let mut plain_eval =
            WorkbookEvaluator::new(&f.workbook, &registry, &mut env_plain, &limits);
        // Overlay on A1 with its exact existing value disables indexes/streaming for A1:A40.
        plain_eval.set_overlay(
            sheet.clone(),
            CellAddr::parse_a1("A1").unwrap(),
            Value::Text("Alpha".into()),
        );
        plain_eval.set_overlay(
            sheet.clone(),
            CellAddr::parse_a1("B1").unwrap(),
            Value::Number(10.0),
        );
        plain_eval.set_overlay(
            sheet.clone(),
            CellAddr::parse_a1("C1").unwrap(),
            Value::Number(1.0),
        );
        let plain = plain_eval.evaluate_all().expect("plain eval");
        for (idx, formula) in formulas.iter().enumerate() {
            let addr = CellAddr::new((idx + 1) as u32, 5).unwrap();
            assert_eq!(
                fast.cell_value(&sheet, addr),
                plain.cell_value(&sheet, addr),
                "mismatch for {formula} in locale {:?}",
                locale.id()
            );
        }
    }

    // Verify DetachedSession evicts locale-sensitive CriteriaTable on scalar edit when locale switches en-US -> de-DE.
    let mut loc_f = f.workbook.clone();
    loc_f
        .sheet_mut(&sheet)
        .unwrap()
        .data_mut()
        .set_value(CellAddr::parse_a1("G1").unwrap(), CellValue::Number(1.0));
    loc_f.sheet_mut(&sheet).unwrap().data_mut().insert(
        CellAddr::parse_a1("F1").unwrap(),
        teburu_core::sheet::Cell::from_formula(teburu_core::sheet::Formula::normal(
            "=SUMIF(A1:A40,G1,B1:B40)",
        )),
    );
    let mut s_en = WorkbookSessionBuilder::new(loc_f, registry.clone())
        .with_boxed_environment(Box::new(
            MockEnvironment::default().with_locale(Locale::en_us()),
        ))
        .with_limits(&limits)
        .build();
    let _ = s_en.recalculate_in_place().unwrap();
    let e26 = CellAddr::parse_a1("E26").unwrap();
    assert_eq!(s_en.value(&sheet, e26), Some(&Value::Number(0.0)));

    let mut s_de = s_en.detach().attach(Box::new(
        MockEnvironment::default().with_locale(Locale::de_de()),
    ));
    // Scalar-only edit to G1 (no pending_formula_change!) forces begin_pass locale eviction.
    s_de.set_cell_value(
        &sheet,
        CellAddr::parse_a1("G1").unwrap(),
        CellValue::Number(1.5),
    )
    .unwrap();
    let _ = s_de.recalculate_in_place().unwrap();
    assert_eq!(
        s_de.value(&sheet, CellAddr::parse_a1("F1").unwrap()),
        Some(&Value::Number(77.0))
    );

    // Verify tight fuel budget fails cleanly inside direct_criteria_scan.
    let tight = Limits::default().with_max_eval_steps(10);
    let mut env_tight = MockEnvironment::default();
    let err = evaluate_formula(
        &f.workbook,
        &registry,
        &mut env_tight,
        &tight,
        &sheet,
        "=SUMIFS(B1:B40,A1:A40,\"alpha\",B1:B40,\">=100\")",
    )
    .expect_err("expected FuelExhausted");
    assert!(matches!(err, EvalError::FuelExhausted { .. }));
}

#[test]
fn removed_imported_spill_siblings_invalidate_dependents_and_persisted_indexes() {
    let mut f = Fixture::new(&["S"]);
    let sheet = f.sheet_id("S");
    f.set_number("S", "Z1", 0.0);
    let range = RangeRef::parse_a1("A1:A3").unwrap();
    f.workbook.sheet_mut(&sheet).unwrap().data_mut().insert(
        CellAddr::parse_a1("A1").unwrap(),
        teburu_core::sheet::Cell::from_formula(teburu_core::sheet::Formula::new(
            "=IF(Z1=0,10,SEQUENCE(3))",
            teburu_core::sheet::FormulaKind::dynamic_array(Some(range)),
        )),
    );
    f.set_number("S", "A2", 2.0);
    f.set_number("S", "A3", 3.0);
    for col in 2..=16u32 {
        let addr = CellAddr::new(2, col).unwrap();
        f.workbook
            .sheet_mut(&sheet)
            .unwrap()
            .data_mut()
            .set_value(addr, CellValue::Number(f64::from(col * 10)));
    }
    f.set_formula("S", "C1", "=A2");
    f.set_formula("S", "D1", "=IF(A3>0,HLOOKUP(2,A2:P2,1,FALSE),0)");

    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let mut session = WorkbookSessionBuilder::new(f.workbook, registry)
        .with_environment(&mut env)
        .with_limits(&limits)
        .build();
    let _ = session.recalculate_in_place().unwrap();
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("C1").unwrap()),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(2.0))
    );

    // Editing A3 removes cached sibling A2; A2 must be added to pending_edits so
    // C1 recalculates and persisted Table(A2:P2) is evicted.
    session
        .set_cell_value(
            &sheet,
            CellAddr::parse_a1("A3").unwrap(),
            CellValue::Number(77.0),
        )
        .unwrap();
    let _ = session.recalculate_in_place().unwrap();
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("C1").unwrap()),
        Some(&Value::Empty)
    );
    assert_eq!(
        session.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Error(ExcelError::Na))
    );
    let full = session.recalculate_full().unwrap();
    assert_eq!(
        full.value(&sheet, CellAddr::parse_a1("C1").unwrap()),
        Some(&Value::Empty)
    );
    assert_eq!(
        full.value(&sheet, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Error(ExcelError::Na))
    );
}

#[test]
fn criteria_tail_scan_non_adjacent_columns_and_lazy_ordered_enforce_fuel() {
    let registry = teburu_functions::builtin_registry();
    let tight = Limits::default().with_max_eval_steps(20);

    // 1. direct_target_scan tail loop must enforce fuel even when target column is empty.
    let mut f1 = Fixture::new(&["S"]);
    let s1 = f1.sheet_id("S");
    for row in 1..=200 {
        f1.set_text("S", &format!("A{row}"), "x");
    }
    let mut env1 = MockEnvironment::default();
    for formula in [
        "=SUMIFS(B1:B200,A1:A200,\"x\")",
        "=SUMIF(A1:A200,\"x\",Z1:Z200)",
    ] {
        let err = evaluate_formula(&f1.workbook, &registry, &mut env1, &tight, &s1, formula)
            .expect_err("expected FuelExhausted on empty-target tail scan");
        assert!(
            matches!(err, EvalError::FuelExhausted { .. }),
            "{formula}: got {err:?}"
        );
    }

    // 2. Non-adjacent columns (A and Q, abs_diff == 16) must not decode intervening B:P
    //    without charging fuel: when A and Q are empty, B:P is untouched; when A is
    //    populated, fuel is charged and tight budget fails cleanly.
    let mut f2 = Fixture::new(&["S"]);
    let s2 = f2.sheet_id("S");
    for row in 1..=200u32 {
        for col in 2..=16u32 {
            f2.workbook
                .sheet_mut(&s2)
                .unwrap()
                .data_mut()
                .set_value(CellAddr::new(row, col).unwrap(), CellValue::Number(1.0));
        }
    }
    let mut env2 = MockEnvironment::default();
    let empty_res = evaluate_formula(
        &f2.workbook,
        &registry,
        &mut env2,
        &tight,
        &s2,
        "=SUMIF(A1:A200,\"x\",Q1:Q200)",
    )
    .expect("empty A and Q should not scan dense B:P");
    assert_eq!(empty_res.value, Value::Number(0.0));

    for row in 1..=200 {
        f2.set_text("S", &format!("A{row}"), "x");
    }
    let err2 = evaluate_formula(
        &f2.workbook,
        &registry,
        &mut env2,
        &tight,
        &s2,
        "=SUMIF(A1:A200,\"x\",Q1:Q200)",
    )
    .expect_err("populated A with empty Q must exhaust tight fuel");
    assert!(matches!(err2, EvalError::FuelExhausted { .. }));

    // 3. Lazy build_ordered on a persisted exact-only Table must deduct from
    //    index build budget instead of scanning unbudgeted under tight limits.
    let mut f3 = Fixture::new(&["S"]);
    let s3 = f3.sheet_id("S");
    f3.set_number("S", "A1", 0.0);
    for row in 1..=200 {
        f3.set_number("S", &format!("B{row}"), f64::from(row));
        f3.set_number("S", &format!("C{row}"), f64::from(row * 2));
    }
    f3.set_formula(
        "S",
        "D1",
        "=IF(A1=0,VLOOKUP(10,B1:C200,2,FALSE),VLOOKUP(10.5,B1:C200,2,TRUE))",
    );
    let mut session = WorkbookSessionBuilder::new(f3.workbook, registry)
        .with_limits(&Limits::default())
        .build();
    let _ = session.recalculate_in_place().expect("initial exact table");
    assert_eq!(
        session.value(&s3, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(20.0))
    );
    session
        .set_cell_value(
            &s3,
            CellAddr::parse_a1("A1").unwrap(),
            CellValue::Number(1.0),
        )
        .unwrap();
    let err3 = session
        .recalculate_in_place_with_limits(&tight)
        .expect_err("lazy build_ordered must respect build_budget and exhaust fuel");
    assert!(matches!(err3, EvalError::FuelExhausted { .. }));
    // Subsequent recalc with normal limits succeeds.
    let _ = session.recalculate_in_place().expect("normal recalc");
    assert_eq!(
        session.value(&s3, CellAddr::parse_a1("D1").unwrap()),
        Some(&Value::Number(20.0))
    );
}
