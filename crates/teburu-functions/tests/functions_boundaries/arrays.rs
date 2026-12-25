//! Boundary cases for arrays functions.
use super::*;

#[test]
fn unique_compares_types_text_case_and_blanks() {
    let mut f = Fixture::new(&["S"]);
    // A5 is blank. The formulas give an empty text, both zeros and an error.
    for (addr, formula) in [
        ("A1", "=1"),
        ("A2", "=\"1\""),
        ("A3", "=TRUE"),
        ("A4", "=\"\""),
        ("A6", "=0"),
        ("A7", "=-0"),
        ("A8", "=\"É\""),
        ("A9", "=\"é\""),
        ("A10", "=NA()"),
        ("A11", "=NA()"),
        ("A12", "=1"),
    ] {
        f.set_formula("S", addr, formula);
    }
    let rows = |formula: &str| {
        let Value::Array(result) = f.eval("S", formula).value else {
            panic!("expected array for {formula}")
        };
        result.values().to_vec()
    };
    let text = |text: &str| Value::Text(text.into());
    assert_eq!(
        rows("=UNIQUE(A1:A12)"),
        [
            Value::Number(1.),
            text("1"),
            Value::Bool(true),
            text(""),
            Value::Empty,
            Value::Number(0.),
            text("É"),
            Value::Error(ExcelError::Na),
        ]
    );
    assert_eq!(
        rows("=UNIQUE(A1:A12,FALSE,TRUE)"),
        [text("1"), Value::Bool(true), text(""), Value::Empty]
    );
    // All cells of a row count, also when they swap places.
    array(
        &f,
        "=UNIQUE({1,2;2,1;1,2;1,3})",
        (3, 2),
        &[1., 2., 2., 1., 1., 3.],
    );
    array(
        &f,
        "=UNIQUE({1,2,1,1;2,1,2,3},TRUE,TRUE)",
        (2, 2),
        &[2., 1., 1., 3.],
    );
}

#[test]
fn unique_keeps_the_order_of_many_rows() {
    let f = Fixture::new(&["S"]);
    // Descending numbers, then the same ones again.
    let expected: Vec<f64> = (1..=20_000).rev().map(f64::from).collect();
    array(
        &f,
        "=UNIQUE(20000-MOD(SEQUENCE(40000,1,0),20000))",
        (20_000, 1),
        &expected,
    );
}

#[test]
fn index_returns_whole_axes_and_checks_area() {
    let f = Fixture::new(&["S"]);
    array(&f, "=INDEX({1,2;3,4},0,0,1)", (2, 2), &[1., 2., 3., 4.]);
    array(&f, "=INDEX({1,2;3,4},,2)", (2, 1), &[2., 4.]);
    array(&f, "=INDEX({1,2;3,4},2,0)", (1, 2), &[3., 4.]);
    array(&f, "=INDEX({1,2},0)", (1, 2), &[1., 2.]);
    errors(
        &f,
        ExcelError::Ref,
        &[
            "=INDEX({1,2},1,1,2)",
            "=INDEX({1,2},0,3)",
            "=INDEX({1;2},3,0)",
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &["=INDEX({1,2},-1,1)", "=INDEX({1,2},1,-1)", "=CHOOSE(0,2)"],
    );
    numbers(&f, &[("=CHOOSE(1,,2)", 0.)]);
}

#[test]
fn lookup_orientation_selects_a_row_or_column() {
    let mut f = Fixture::new(&["S"]);
    for (addr, n) in [("A1", 3.), ("B1", 1.), ("A2", 2.), ("B2", 4.)] {
        f.set_number("S", addr, n);
    }
    array(&f, "=XLOOKUP(1,{3,1},{3,1;2,4})", (2, 1), &[1., 4.]);
    array(&f, "=XLOOKUP(1,A1:B1,A1:B2)", (2, 1), &[1., 4.]);
    array(&f, "=XLOOKUP(2,{3;2},{3,1;2,4})", (1, 2), &[2., 4.]);
    numbers(
        &f,
        &[
            ("=MATCH(2,A1:B1,-1)", 1.),
            ("=MATCH(2,A1:A2,-1)", 2.),
            ("=MATCH(TRUE,{FALSE,TRUE},0)", 2.),
            ("=MATCH(FALSE,{FALSE,TRUE},1)", 1.),
            ("=XLOOKUP(2,{1,2},{3,4})", 4.),
            ("=XLOOKUP(2,{1;2},{3;4})", 4.),
            ("=XLOOKUP(3,{1;2},{3;4},0,0)", 0.),
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=XLOOKUP(1,{1,2},{1;2})",
            "=XLOOKUP(1,{1;2},{1,2})",
            "=XLOOKUP(1,A1:B1,A1:A2)",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=MATCH(5,{3,2},-1)",
            "=MATCH(0,{1;2},1)",
            "=MATCH(1,{1,2;3,4},0)",
            "=LOOKUP(0,{1,2})",
        ],
    );
    errors(
        &f,
        ExcelError::Div0,
        &[
            "=MATCH(#DIV/0!,A1:A2,0)",
            "=INDEX(#DIV/0!,1)",
            "=XLOOKUP(#DIV/0!,A1:A2,B1:B2)",
            "=XMATCH(#DIV/0!,A1:A2)",
            "=LOOKUP(#DIV/0!,A1:A2)",
            "=VLOOKUP(#DIV/0!,A1:B2,2)",
        ],
    );
}

#[test]
fn logical_arrays_and_error_codes() {
    use ExcelError::*;
    let mut f = Fixture::new(&["S"]);
    for (code, error) in (1..).zip([
        Null,
        Div0,
        Value,
        Ref,
        Name,
        Num,
        Na,
        GettingData,
        Spill,
        Calc,
        Connect,
        Blocked,
        Unknown,
        Field,
        Busy,
        Python,
    ]) {
        f.set_value("S", "A1", CellValue::Error(error));
        numbers(&f, &[("=ERROR.TYPE(A1)", f64::from(code))]);
    }
    assert!(f.eval_bool("S", "=AND({TRUE,1,\"ignore\"})"));
    assert!(!f.eval_bool("S", "=OR({FALSE,0,\"ignore\"})"));
    errors(
        &f,
        Na,
        &[
            "=NOT(#N/A)",
            "=OR({FALSE,#N/A})",
            "=SWITCH(#N/A,1,2)",
            "=N(#N/A)",
            "=ERROR.TYPE(1)",
        ],
    );
    errors(&f, Value, &["=NOT(\"bad\")", "=AND({\"text\"})"]);
}

#[test]
fn grouping_labels_distinguish_measures_for_the_same_field() {
    let f = Fixture::new(&["S"]);
    let formula = r#"=GROUPBY({"Key";TRUE;TRUE},{"Cost";1;3},HSTACK(SUM,VAR.S,VAR.P,STDEV.P),3,0)"#;
    let Value::Array(a) = f.eval("S", formula).value else {
        panic!("expected grouped measures")
    };
    assert_eq!(
        a.row(0).unwrap(),
        [
            "Key",
            "Cost - SUM",
            "Cost - VAR.S",
            "Cost - VAR.P",
            "Cost - STDEV.P"
        ]
        .map(|s| Value::Text(s.into()))
    );
    assert_eq!(
        a.row(1).unwrap(),
        [
            Value::Bool(true),
            Value::Number(4.),
            Value::Number(2.),
            Value::Number(1.),
            Value::Number(1.)
        ]
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=GROUPBY({1;#N/A},{1;2},SUM,0,0)",
            "=GROUPBY({1;2},{1;2},SUM,#N/A,0)",
        ],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=GROUPBY({1;2},{1;2},{1,2;3,4},0,0)",
            "=GROUPBY({1;2},{1;2},42,0,0)",
        ],
    );
}

#[test]
fn array_selection_checks_dimensions_and_indices() {
    let f = Fixture::new(&["S"]);
    array(&f, "=EXPAND({1;2},,2,0)", (2, 2), &[1., 0., 2., 0.]);
    array(&f, "=CHOOSEROWS({1;2;3},{-1,1})", (2, 1), &[3., 1.]);
    errors(
        &f,
        ExcelError::Value,
        &[
            "=SEQUENCE(1,0)",
            "=RANDARRAY(0,1)",
            "=RANDARRAY(1,0)",
            "=TOROW({1,2},4)",
            "=CHOOSEROWS({1;2},,2)",
            "=EXPAND({1;2},3,2,{1,2})",
        ],
    );
    errors(
        &f,
        ExcelError::Na,
        &["=CHOOSECOLS({1,2},#N/A)", "=CHOOSEROWS({1;2},{1,#N/A})"],
    );
}

#[test]
fn sorting_and_uniqueness_preserve_cell_types() {
    let f = Fixture::new(&["S"]);
    let Value::Array(sorted) = f.eval("S", r#"=SORT({TRUE;#N/A;"2";FALSE;1;#N/A})"#).value else {
        panic!("expected sorted column")
    };
    assert_eq!(
        sorted.values(),
        &[
            Value::Number(1.),
            Value::Text("2".into()),
            Value::Bool(false),
            Value::Bool(true),
            Value::Error(ExcelError::Na),
            Value::Error(ExcelError::Na)
        ]
    );
    let Value::Array(unique) = f
        .eval("S", "=UNIQUE({TRUE,TRUE,#N/A,#N/A,FALSE},TRUE)")
        .value
    else {
        panic!("expected unique columns")
    };
    assert_eq!(
        unique.values(),
        &[
            Value::Bool(true),
            Value::Error(ExcelError::Na),
            Value::Bool(false)
        ]
    );
    array(&f, "=UNIQUE({1,1,2,3},TRUE,TRUE)", (1, 2), &[2., 3.]);
    array(&f, "=SORTBY({2,1,3},{1,1,0})", (1, 3), &[3., 2., 1.]);
    errors(
        &f,
        ExcelError::Calc,
        &["=UNIQUE({1,1},TRUE,TRUE)", "=FILTER({1;2},{FALSE;FALSE})"],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            "=SORTBY({1;2},{1,2;3,4})",
            "=SORTBY({1;2},{1;2},0)",
            "=SORT({1,2},2,1,TRUE)",
            "=CHOOSE(4294967297,10,20)",
            "=SORT({2,1},4294967297)",
            "=SORT({2;1},4294967297,1,TRUE)",
        ],
    );
    errors(&f, ExcelError::Ref, &["=INDEX({1,2,3,4,5},4294967296)"]);
}

#[test]
fn unique_charges_fuel_per_keyed_cell() {
    let mut f = Fixture::new(&["S"]);
    for row in 1..=80u32 {
        f.set_number("S", &format!("A{row}"), f64::from(row % 10));
    }
    let registry = teburu_functions::builtin_registry();
    let limits = teburu_calc::Limits::default().with_max_eval_steps(50);
    let mut env = teburu_calc::MockEnvironment::default();
    let res = f.eval_with("S", "=UNIQUE(A1:A80)", &mut env, &limits, &registry);
    assert!(
        matches!(res, Err(teburu_calc::EvalError::FuelExhausted { .. })),
        "{res:?}"
    );
}
