use super::*;

#[test]
fn two_argument_aggregates_receive_the_filtered_total_set() {
    let fixture = Fixture::new(&["Sheet1"]);
    let ratio = "LAMBDA(subset,totalset,SUM(subset)/SUM(totalset))";
    let (_, _, cells) = array_value(
        fixture
            .eval(
                "Sheet1",
                &format!(
                    "=GROUPBY({{1;1;2;2}},{{1;2;3;4}},{ratio},0,0,,{{TRUE;FALSE;TRUE;FALSE}})"
                ),
            )
            .value,
    );
    assert_eq!(cells[1], Value::Number(0.25));
    for (mode, expected) in [(0, 0.25), (1, 1.0 / 3.0), (2, 0.1)] {
        let (_, _, cells) = array_value(
            fixture
                .eval(
                    "Sheet1",
                    &format!(
                        "=PIVOTBY({{1;1;2;2}},{{1;2;1;2}},{{1;2;3;4}},{ratio},0,0,,0,,,{mode})"
                    ),
                )
                .value,
        );
        assert_eq!(cells[1], Value::Number(expected));
    }
}

#[test]
fn sparse_pivot_checks_the_full_shape_before_aggregation() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.eval_with(
        "Sheet1",
        "=PIVOTBY(SEQUENCE(100),SEQUENCE(100),SEQUENCE(100),SUM,2,-1,,1)",
        &mut MockEnvironment::default(),
        &Limits::default().with_max_array_cells(100),
        &teburu_functions::builtin_registry(),
    );
    assert!(
        matches!(
            result,
            Err(EvalError::ArrayLimitExceeded {
                cells: 10404,
                limit: 100
            })
        ),
        "{result:?}"
    );
}

#[test]
fn trim_references_match_all_axis_modes_on_a_sparse_sheet() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_number("Sheet1", "B3", 2.0);
    f.set_number("Sheet1", "D4", 5.0);
    for (op, rows, cols) in [(".:", 8, 4), (":.", 4, 4), (".:.", 2, 3)] {
        let reference = format!("A1{op}E10");
        for (function, expected) in [("ROWS", rows), ("COLUMNS", cols), ("SUM", 7)] {
            let formula = format!("={function}({reference})");
            assert_eq!(
                f.eval_number("Sheet1", &formula),
                f64::from(expected),
                "{formula}"
            );
        }
    }
    for (x, r) in [(0, 10), (1, 8), (2, 4), (3, 2)] {
        for (y, c) in [(0, 5), (1, 4), (2, 4), (3, 3)] {
            let formula =
                format!("=ROWS(TRIMRANGE(A1:E10,{x},{y}))*100+COLUMNS(TRIMRANGE(A1:E10,{x},{y}))");
            assert_eq!(
                f.eval_number("Sheet1", &formula),
                f64::from(100 * r + c),
                "{formula}"
            );
        }
    }
    assert_eq!(
        f.eval_number("Sheet1", "=ROWS(TRIMRANGE(J1:K100,0,0))"),
        100.0
    );
    assert_eq!(f.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:E10,,0))"), 2.0);
}

#[test]
fn trim_reference_edges_include_false_zero_and_error_cells() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_bool("Sheet1", "C2", false);
    f.set_number("Sheet1", "E3", 0.0);
    f.set_formula("Sheet1", "B4", "=1/0");
    assert_eq!(f.eval_number("Sheet1", "=ROWS(A1.:.F8)"), 3.0);
    assert_eq!(f.eval_number("Sheet1", "=COLUMNS(A1.:.F8)"), 4.0);
    assert_eq!(f.eval_error("Sheet1", "=SUM(A1.:.F8)"), ExcelError::Div0);
    assert_eq!(f.eval_error("Sheet1", "=TRIMRANGE(1/0)"), ExcelError::Div0);
    assert_eq!(
        f.eval_number("Sheet1", "=ROWS(TRIMRANGE(A1:F8,\"3\",TRUE))"),
        3.0
    );
}

#[test]
fn groupby_subtotals_use_source_rows_and_preserve_parent_order() {
    let f = Fixture::new(&["Sheet1"]);
    let base = "=GROUPBY({1,1;2,1;1,2;1,1},{2;30;8;2},AVERAGE,0,";
    for (options, expected) in [
        ("2,-2", [8., 2., 4., 30., 30., 10.5]),
        ("-2,-2", [10.5, 4., 8., 2., 30., 30.]),
        (",2", [2., 8., 4., 30., 30., 10.5]),
    ] {
        let (rows, cols, cells) = array_value(f.eval("Sheet1", &format!("{base}{options})")).value);
        assert_eq!((rows, cols), (6, 3));
        for (row, n) in cells.as_chunks::<3>().0.iter().zip(expected) {
            assert_eq!(row[2], Value::Number(n));
        }
    }
    for options in ["3", "-3", "2,,,1"] {
        assert_eq!(
            f.eval_error("Sheet1", &format!("{base}{options})")),
            ExcelError::Value
        );
    }
    let (_, _, cells) = array_value(f.eval("Sheet1", &format!("{base}0,-2,,1)")).value);
    assert_eq!(cells[2], Value::Number(8.));
}

#[test]
fn pivotby_subtotals_cross_both_axes_without_double_counting() {
    let f = Fixture::new(&["Sheet1"]);
    let formula = "=PIVOTBY({1,1;1,2;2,1;2,1},{1,1;1,2;1,1;2,1},{1;2;4;8},SUM,0,2,,-2)";
    let (rows, cols, cells) = array_value(f.eval("Sheet1", formula).value);
    assert_eq!((rows, cols), (6, 8));
    for (r, expected) in [
        (2, [3., 3., 1., 2., 0., 0.]),
        (4, [12., 4., 4., 0., 8., 8.]),
        (5, [15., 7., 5., 2., 8., 8.]),
    ] {
        assert_eq!(
            &cells[r * cols + 2..(r + 1) * cols],
            &expected.map(Value::Number)
        );
    }
    let result = f.eval_with(
        "Sheet1",
        formula,
        &mut MockEnvironment::default(),
        &Limits::default().with_max_array_cells(47),
        &teburu_functions::builtin_registry(),
    );
    assert!(matches!(
        result,
        Err(EvalError::ArrayLimitExceeded { cells: 48, .. })
    ));
}

#[test]
fn value_sorts_keep_subtotals_fixed_and_use_hidden_axis_totals() {
    let f = Fixture::new(&["Sheet1"]);
    let (_, _, cells) = array_value(
        f.eval("Sheet1", "=GROUPBY({1,1;1,2;2,1},{2;8;30},SUM,0,2,-3)")
            .value,
    );
    assert_eq!(cells[2], Value::Number(8.));
    assert_eq!(cells[8], Value::Number(10.));
    let (_, _, cells) = array_value(
        f.eval(
            "Sheet1",
            "=PIVOTBY({1;1;2;2},{1;2;1;2},{2;4;1;9},SUM,0,0,-2,0,-2)",
        )
        .value,
    );
    assert_eq!(cells, [2., 9., 1., 1., 4., 2.].map(Value::Number));
    assert_eq!(
        f.eval_error("Sheet1", "=PIVOTBY({1;2},{1;2},{2;4},SUM,0,0,-3,0)"),
        ExcelError::Value
    );
}

#[test]
fn pivot_parent_totals_are_independent_of_visible_subtotals() {
    let f = Fixture::new(&["Sheet1"]);
    for function in [
        "PERCENTOF",
        "LAMBDA(subset,totalset,SUM(subset)/SUM(totalset))",
    ] {
        for depth in [0, 2] {
            for (mode, expected) in [(3, 0.25), (4, 0.2)] {
                let formula = format!(
                    "=PIVOTBY({{1,1;1,2;2,1;1,1;1,1}},{{1,1;1,1;1,1;1,2;2,1}},{{1;3;10;4;6}},{function},0,{depth},,{depth},,,{mode})"
                );
                let (_, _, cells) = array_value(f.eval("Sheet1", &formula).value);
                assert_eq!(cells[2], Value::Number(expected), "{formula}");
            }
        }
    }
}

#[test]
fn grouping_function_vectors_keep_each_group_and_its_totals_together() {
    let f = Fixture::new(&["Sheet1"]);
    for (formula, rows, cols, expected) in [
        (
            "GROUPBY({1;1;2},{3;7;9},HSTACK(SUM,LAMBDA(x,MAX(x))),0,1)",
            3,
            3,
            vec![1., 10., 7., 2., 9., 9.],
        ),
        (
            "GROUPBY({1;1;2},{3;7;9},VSTACK(SUM,MIN),0,0,-2)",
            4,
            2,
            vec![1., 10., 1., 3., 2., 9., 2., 9.],
        ),
        (
            "PIVOTBY({1;1;1},{1;1;2},{3;7;9},HSTACK(SUM,MIN),0,0,,1)",
            1,
            7,
            vec![1., 10., 3., 9., 9., 19., 3.],
        ),
        (
            "PIVOTBY({1;1;1},{1;1;2},{3;7;9},VSTACK(SUM,MAX),0,0,,0)",
            2,
            3,
            vec![1., 10., 9., 1., 7., 9.],
        ),
    ] {
        let (r, c, values) = array_value(f.eval("Sheet1", formula).value);
        assert_eq!((r, c), (rows, cols), "{formula}");
        assert!(
            values.starts_with(&expected.into_iter().map(Value::Number).collect::<Vec<_>>()),
            "{formula}: {values:?}"
        );
    }
}

#[test]
fn grouping_sort_vectors_follow_hierarchy_or_table_priority() {
    let f = Fixture::new(&["Sheet1"]);
    for (formula, expected) in [
        (
            "GROUPBY({1,1;1,2;2,1;2,2},{1;2;3;4},SUM,0,0,{-2,-1})",
            vec![4., 3., 2., 1.],
        ),
        (
            "GROUPBY({1,1;1,2;2,1;2,2},{1;2;3;4},SUM,0,0,{-2;-1},,1)",
            vec![4., 2., 3., 1.],
        ),
        (
            "PIVOTBY({1;1;1;1},{1,1;1,2;2,1;2,2},{1;2;3;4},SUM,0,0,,0,{-1,2})",
            vec![3., 4., 1., 2.],
        ),
    ] {
        let (_, c, v) = array_value(f.eval("Sheet1", formula).value);
        let measures = if c == 3 {
            v.into_iter().skip(2).step_by(3).collect()
        } else {
            v[1..].to_vec()
        };
        assert_eq!(
            measures,
            expected.into_iter().map(Value::Number).collect::<Vec<_>>(),
            "{formula}"
        );
    }
    for order in ["{1,-1}", "{1,3}", "{1,2;2,1}", "{0,1}"] {
        assert_eq!(
            f.eval(
                "Sheet1",
                &format!("GROUPBY({{1,1;2,2}},{{3;4}},SUM,0,0,{order})")
            )
            .value,
            Value::Error(ExcelError::Value)
        );
    }
}

#[test]
fn pivot_headers_preserve_field_types_and_leading_totals() {
    let f = Fixture::new(&["Sheet1"]);
    let (rows,cols,v)=array_value(f.eval("Sheet1",r#"PIVOTBY({"Item";"A";"A"},{"Year","Quarter";2025,1;2025,2},{"Units";4;6},SUM,3,0,,-1)"#).value);
    assert_eq!((rows, cols), (3, 4));
    assert_eq!(
        v,
        vec![
            Value::Empty,
            Value::Text("Total".into()),
            Value::Number(2025.),
            Value::Number(2025.),
            Value::Text("Item".into()),
            Value::Empty,
            Value::Number(1.),
            Value::Number(2.),
            Value::Text("A".into()),
            Value::Number(10.),
            Value::Number(4.),
            Value::Number(6.)
        ]
    );
}

#[test]
fn grouping_vectors_check_expanded_spills_and_isolate_errors() {
    let f = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    for (formula, cells) in [
        ("GROUPBY({1;2},{3;4},HSTACK(SUM,MAX),0,0)", 6),
        ("PIVOTBY({1;2},{1;1},{3;4},VSTACK(SUM,MAX),0,0,,0)", 8),
        ("PIVOTBY({1;1},{1,1;1,2},{3;4},SUM,2,0,,0)", 9),
    ] {
        for limit in [cells - 1, cells] {
            let result = f.eval_with(
                "Sheet1",
                formula,
                &mut MockEnvironment::default(),
                &Limits::default().with_max_array_cells(limit),
                &registry,
            );
            if limit == cells {
                assert!(
                    matches!(result.unwrap().value, Value::Array(_)),
                    "{formula}"
                );
            } else {
                assert!(
                    matches!(result,Err(EvalError::ArrayLimitExceeded{cells:n,..}) if n==cells),
                    "{formula}: {result:?}"
                );
            }
        }
    }
    let (_, _, v) = array_value(
        f.eval(
            "Sheet1",
            "GROUPBY({1;2},{2;#N/A},HSTACK(SUM,PERCENTOF),0,0)",
        )
        .value,
    );
    assert_eq!(v[1], Value::Number(2.));
    assert_eq!(v[2], Value::Error(ExcelError::Na));
}

#[test]
fn grouping_reads_function_and_sort_vectors_from_cells() {
    let mut f = Fixture::new(&["Sheet1"]);
    f.set_text("Sheet1", "D1", "SUM");
    f.set_text("Sheet1", "E1", "MAX");
    f.set_number("Sheet1", "F1", -1.);
    f.set_number("Sheet1", "F2", 2.);
    let (r, c, values) = array_value(
        f.eval("Sheet1", "GROUPBY({1,1;2,1;2,1},{5;2;1},D1:E1,0,0,F1:F2)")
            .value,
    );
    assert_eq!((r, c), (2, 4));
    assert_eq!(values, [2., 1., 3., 2., 1., 1., 5., 5.].map(Value::Number));
}

#[test]
fn grouping_counts_do_not_inherit_numeric_errors() {
    let f = Fixture::new(&["Sheet1"]);
    let (_, _, v) = array_value(
        f.eval(
            "Sheet1",
            r#"GROUPBY({1;1;1;1},{2;#N/A;"";TRUE},HSTACK(SUM,COUNT,COUNTA),0,0)"#,
        )
        .value,
    );
    assert_eq!(
        v,
        [
            Value::Number(1.),
            Value::Error(ExcelError::Na),
            Value::Number(1.),
            Value::Number(4.)
        ]
    );
}

#[test]
fn grouping_variance_uses_sample_and_population_denominators() {
    let f = Fixture::new(&["Sheet1"]);
    let (_, _, v) = array_value(
        f.eval(
            "Sheet1",
            "GROUPBY({1;1;1;2},{2;4;6;4},HSTACK(VAR.S,VAR.P,STDEV.S,STDEV.P),0,0)",
        )
        .value,
    );
    assert_eq!(
        v,
        [
            Value::Number(1.),
            Value::Number(4.),
            Value::Number(8. / 3.),
            Value::Number(2.),
            Value::Number((8_f64 / 3.).sqrt()),
            Value::Number(2.),
            Value::Error(ExcelError::Div0),
            Value::Number(0.),
            Value::Error(ExcelError::Div0),
            Value::Number(0.)
        ]
    );
}

#[test]
fn pivot_crossed_subtotals_and_margins_use_the_selected_basis() {
    let f = Fixture::new(&["Sheet1"]);
    // The top-left parent has 8 units. Its row has 14 and its column has 18.
    for (mode, crossed, right, bottom) in [
        (0, 8. / 18., 11. / 24., 1.),
        (1, 8. / 14., 1., 14. / 24.),
        (2, 8. / 24., 11. / 24., 14. / 24.),
        (3, 8. / 18., 11. / 14., 1.),
        (4, 8. / 14., 1., 14. / 18.),
    ] {
        for depth in [2, -2] {
            let formula = format!(
                "=PIVOTBY({{1,1;1,2;2,1;1,1;1,1}},{{1,1;1,1;1,1;1,2;2,1}},{{1;3;10;4;6}},PERCENTOF,0,{depth},,{depth},,,{mode})"
            );
            let (rows, cols, cells) = array_value(f.eval("Sheet1", &formula).value);
            assert_eq!((rows, cols), (6, 8));
            let (leaf, parent, total) = if depth > 0 { (0, 2, 5) } else { (2, 1, 0) };
            for (r, c, expected) in [
                (parent, parent, crossed),
                (leaf, total, right),
                (total, leaf, bottom),
                (total, total, 1.),
            ] {
                assert_eq!(
                    cells[r * cols + 2 + c],
                    Value::Number(expected),
                    "{formula} at {r},{c}"
                );
            }
        }
    }
}

#[test]
fn automatic_headers_include_horizontal_measure_captions() {
    let f = Fixture::new(&["Sheet1"]);
    let (r, c, values) = array_value(
        f.eval(
            "Sheet1",
            r#"=GROUPBY({"Key";1;1},{"Cost";3;7},HSTACK(SUM,MAX),,0)"#,
        )
        .value,
    );
    assert_eq!((r, c), (2, 3));
    assert_eq!(
        values,
        vec![
            Value::Text("Key".into()),
            Value::Text("Cost - SUM".into()),
            Value::Text("Cost - MAX".into()),
            Value::Number(1.),
            Value::Number(10.),
            Value::Number(7.)
        ]
    );
    let (r, c, values) = array_value(
        f.eval(
            "Sheet1",
            r#"=PIVOTBY({"Key";1;1},{"Region";2;2},{"Cost";3;7},HSTACK(SUM,MAX),,0,,0)"#,
        )
        .value,
    );
    assert_eq!((r, c), (3, 3));
    assert_eq!(values[1], Value::Number(2.));
    assert_eq!(values[4], Value::Text("Cost - SUM".into()));
    assert_eq!(values[5], Value::Text("Cost - MAX".into()));
    assert_eq!(values[7], Value::Number(10.));
    assert_eq!(values[8], Value::Number(7.));
}
