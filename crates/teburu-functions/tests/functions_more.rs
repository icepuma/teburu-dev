#![cfg(feature = "family-all")]

//! Additional dynamic-array, reference, and date pilot function tests.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{FunctionCategory, FunctionRegistry, RegistryError};
use teburu_core::value::ExcelError;
use teburu_functions::register_builtin_functions;

fn array(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn filter_rows_columns_empty_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array(
        &fixture
            .eval("Sheet1", "=FILTER({1,2;3,4;5,6},{TRUE;FALSE;TRUE})")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Number(5.0),
            Value::Number(6.0)
        ]
    );
    let (rows, cols, values) = array(
        &fixture
            .eval("Sheet1", "=FILTER({1,2,3},{TRUE,FALSE,TRUE})")
            .value,
    );
    assert_eq!((rows, cols), (1, 2));
    assert_eq!(values, vec![Value::Number(1.0), Value::Number(3.0)]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FILTER({1,2},{FALSE,FALSE})"),
        ExcelError::Calc
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=FILTER({1,2},{FALSE,FALSE},\"none\")"),
        "none"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FILTER({1,2;3,4},{TRUE})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FILTER({1,2},{TRUE,#N/A})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FILTER({1,2},{\"x\",TRUE})"),
        ExcelError::Value
    );
}

#[test]
fn sort_orders_rows_and_columns_with_omitted_and_invalid_options() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (_, _, values) = array(&fixture.eval("Sheet1", "=SORT({3;1;2})").value);
    assert_eq!(
        values,
        vec![Value::Number(1.0), Value::Number(2.0), Value::Number(3.0)]
    );
    let (_, _, values) = array(&fixture.eval("Sheet1", "=SORT({3;1;2},1,-1)").value);
    assert_eq!(
        values,
        vec![Value::Number(3.0), Value::Number(2.0), Value::Number(1.0)]
    );
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=SORT({2,1;4,3},2,1)").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(
        values,
        vec![
            Value::Number(2.0),
            Value::Number(1.0),
            Value::Number(4.0),
            Value::Number(3.0)
        ]
    );
    let (_, _, values) = array(&fixture.eval("Sheet1", "=SORT({3,1,2},1,1,TRUE)").value);
    assert_eq!(
        values,
        vec![Value::Number(1.0), Value::Number(2.0), Value::Number(3.0)]
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SORT({1,2},3)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SORT({1,2},1,0)"),
        ExcelError::Value
    );
    let (_, _, values) = array(
        &fixture
            .eval("Sheet1", "=SORT({\"b\",\"a\",\"C\"},1,1,TRUE)")
            .value,
    );
    assert_eq!(
        values,
        vec![
            Value::Text("a".to_owned()),
            Value::Text("b".to_owned()),
            Value::Text("C".to_owned())
        ]
    );
}

#[test]
fn sortby_supports_multiple_keys_and_orientation() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (_, _, values) = array(
        &fixture
            .eval("Sheet1", "=SORTBY({1;2;3},{30;10;20},1)")
            .value,
    );
    assert_eq!(
        values,
        vec![Value::Number(2.0), Value::Number(3.0), Value::Number(1.0)]
    );
    let (_, _, values) = array(
        &fixture
            .eval("Sheet1", "=SORTBY({\"x\",\"y\",\"z\"},{3,1,2},1)")
            .value,
    );
    assert_eq!(
        values,
        vec![
            Value::Text("y".to_owned()),
            Value::Text("z".to_owned()),
            Value::Text("x".to_owned())
        ]
    );
    let (rows, cols, values) = array(
        &fixture
            .eval("Sheet1", "=SORTBY({1,10;1,20;2,5},{1;1;2},1,{10;20;5},-1)")
            .value,
    );
    assert_eq!((rows, cols), (3, 2));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(20.0),
            Value::Number(1.0),
            Value::Number(10.0),
            Value::Number(2.0),
            Value::Number(5.0)
        ]
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SORTBY({1;2},1)"),
        ExcelError::Value
    );
}

#[test]
fn unique_dedupes_rows_columns_and_exactly_once() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=UNIQUE({1,2;3,4;1,2})").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Number(3.0),
            Value::Number(4.0)
        ]
    );
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=UNIQUE({1,2,1;3,4,3},TRUE)").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Number(3.0),
            Value::Number(4.0)
        ]
    );
    let (_, _, values) = array(
        &fixture
            .eval("Sheet1", "=UNIQUE({1;2;1;3},FALSE,TRUE)")
            .value,
    );
    assert_eq!(values, vec![Value::Number(2.0), Value::Number(3.0)]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=UNIQUE({1;1},FALSE,TRUE)"),
        ExcelError::Calc
    );
    let (_, _, values) = array(&fixture.eval("Sheet1", "=UNIQUE({\"a\";\"A\";\"b\"})").value);
    assert_eq!(
        values,
        vec![Value::Text("a".to_owned()), Value::Text("b".to_owned())]
    );
}

#[test]
fn sequence_handles_defaults_negative_steps_and_limits() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=SEQUENCE(2,3,5,-1)").value);
    assert_eq!((rows, cols), (2, 3));
    assert_eq!(
        values,
        vec![
            Value::Number(5.0),
            Value::Number(4.0),
            Value::Number(3.0),
            Value::Number(2.0),
            Value::Number(1.0),
            Value::Number(0.0)
        ]
    );
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=SEQUENCE(3)").value);
    assert_eq!((rows, cols), (3, 1));
    assert_eq!(
        values,
        vec![Value::Number(1.0), Value::Number(2.0), Value::Number(3.0)]
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SEQUENCE(0)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SEQUENCE(2,1,1E308,1E308)"),
        ExcelError::Num
    );
}

#[test]
fn randarray_respects_bounds_whole_numbers_and_seed() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let registry = teburu_functions::builtin_registry();
    let limits = teburu_calc::Limits::default();
    let mut env = teburu_calc::MockEnvironment::default().with_seed(1234);
    let sheet = fixture.sheet_id("Sheet1");
    let first = fixture
        .eval_with(
            "Sheet1",
            "=RANDARRAY(2,2,1,10,TRUE)",
            &mut env,
            &limits,
            &registry,
        )
        .expect("eval");
    let (rows, cols, values) = array(&first.value);
    assert_eq!((rows, cols), (2, 2));
    for value in values {
        let number = value.as_number().expect("number");
        assert!((1.0..=10.0).contains(&number));
        assert_eq!(number.fract(), 0.0);
    }
    let mut env2 = teburu_calc::MockEnvironment::default().with_seed(1234);
    let second = fixture
        .eval_with(
            "Sheet1",
            "=RANDARRAY(2,2,1,10,TRUE)",
            &mut env2,
            &limits,
            &registry,
        )
        .expect("eval");
    assert_eq!(first.value, second.value);
    let mut env3 = teburu_calc::MockEnvironment::default();
    let error = fixture
        .eval_with(
            "Sheet1",
            "=RANDARRAY(2,2,10,1)",
            &mut env3,
            &limits,
            &registry,
        )
        .expect("eval");
    assert_eq!(error.value, Value::Error(ExcelError::Value));
    let _ = (sheet, &mut fixture);
}

#[test]
fn xmatch_exact_approximate_wildcard_and_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=XMATCH(2,{1,2,3})"), 2.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=XMATCH(2,{1,2,2,3},0,-1)"),
        3.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=XMATCH(2.5,{1,2,3},-1)"),
        2.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=XMATCH(2.5,{1,2,3},1)"), 3.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=XMATCH(\"b*\",{\"alpha\",\"beta\",\"b\"},2)"),
        2.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=XMATCH(9,{1,2,3})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=XMATCH(1,{1,2;3,4})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=XMATCH(1,{1,2},5)"),
        ExcelError::Value
    );
}

#[test]
fn address_formats_a1_r1c1_absolute_and_sheet_quoting() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=ADDRESS(1,1)"), "$A$1");
    assert_eq!(fixture.eval_text("Sheet1", "=ADDRESS(2,3,2)"), "C$2");
    assert_eq!(fixture.eval_text("Sheet1", "=ADDRESS(2,3,3)"), "$C2");
    assert_eq!(fixture.eval_text("Sheet1", "=ADDRESS(2,3,4)"), "C2");
    assert_eq!(fixture.eval_text("Sheet1", "=ADDRESS(1,2,1,FALSE)"), "R1C2");
    assert_eq!(
        fixture.eval_text("Sheet1", "=ADDRESS(1,2,4,FALSE)"),
        "R[1]C[2]"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=ADDRESS(1,1,1,TRUE,\"My Sheet\")"),
        "'My Sheet'!$A$1"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=ADDRESS(1,1,1,TRUE,\"Data\")"),
        "Data!$A$1"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=ADDRESS(0,1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=ADDRESS(1,1,5)"),
        ExcelError::Value
    );
}

#[test]
fn areas_sheet_sheets_and_formulatext_reference_functions() {
    let mut fixture = Fixture::new(&["Sheet1", "Data", "Summary"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_formula("Sheet1", "B1", "=A1*2");
    fixture.set_formula("Sheet1", "C1", "=AREAS((A1,A2))");
    fixture.set_formula("Sheet1", "C2", "=SHEET()");
    fixture.set_formula("Sheet1", "C3", "=SHEET(Data!A1)");
    fixture.set_formula("Sheet1", "C4", "=SHEET(\"Summary\")");
    fixture.set_formula("Sheet1", "C5", "=SHEETS()");
    fixture.set_formula("Sheet1", "C6", "=SHEETS(Sheet1:Data!A1)");
    fixture.set_formula("Sheet1", "C7", "=FORMULATEXT(B1)");
    fixture.set_formula("Sheet1", "C8", "=FORMULATEXT(A1)");
    let registry = teburu_functions::builtin_registry();
    let mut env = teburu_calc::MockEnvironment::default();
    let limits = teburu_calc::Limits::default();
    let out = teburu_calc::evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits)
        .expect("eval");
    let sheet = fixture.sheet_id("Sheet1");
    let addr = |a: &str| teburu_core::address::CellAddr::parse_a1(a).expect("addr");
    assert_eq!(
        out.cell_value(&sheet, addr("C1")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("C2")),
        Some(&Value::Number(1.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("C3")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("C4")),
        Some(&Value::Number(3.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("C5")),
        Some(&Value::Number(3.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("C6")),
        Some(&Value::Number(2.0))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("C7")),
        Some(&Value::Text("=A1*2".to_owned()))
    );
    assert_eq!(
        out.cell_value(&sheet, addr("C8")),
        Some(&Value::Error(ExcelError::Na))
    );
}

#[test]
fn time_normalizes_arguments_and_reports_bounds() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=TIME(12,0,0)"), 0.5);
    assert_eq!(
        fixture.eval_number("Sheet1", "=TIME(0,90,0)"),
        90.0 / 1440.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=TIME(27,0,0)"), 3.0 / 24.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=TIME(-1,0,0)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TIME(0,0,32768)"),
        ExcelError::Num
    );
}

#[test]
fn weekday_handles_return_types_and_systems() {
    let fixture = Fixture::new(&["Sheet1"]);
    // 2024-01-01 was a Monday.
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKDAY(DATE(2024,1,1))"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKDAY(DATE(2024,1,1),2)"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKDAY(DATE(2024,1,1),3)"),
        0.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKDAY(DATE(2024,1,1),11)"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKDAY(DATE(2024,1,1),17)"),
        2.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=WEEKDAY(1)"), 1.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=WEEKDAY(DATE(2024,1,1),99)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=WEEKDAY(-1)"),
        ExcelError::Num
    );
}

#[test]
fn weeknum_supports_week_starts_and_iso_weeks() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKNUM(DATE(2024,1,1))"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKNUM(DATE(2024,1,7),1)"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKNUM(DATE(2024,1,7),2)"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKNUM(DATE(2024,1,7),21)"),
        1.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKNUM(DATE(2020,12,31),21)"),
        53.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKNUM(DATE(2021,1,1),21)"),
        53.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=WEEKNUM(DATE(2021,1,4),21)"),
        1.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=WEEKNUM(1,3)"),
        ExcelError::Num
    );
}

#[test]
fn all_new_functions_are_registered_with_metadata_and_arity() {
    let registry = teburu_functions::builtin_registry();
    let expected = [
        ("FILTER", FunctionCategory::Array),
        ("SORT", FunctionCategory::Array),
        ("SORTBY", FunctionCategory::Array),
        ("UNIQUE", FunctionCategory::Array),
        ("SEQUENCE", FunctionCategory::Array),
        ("RANDARRAY", FunctionCategory::Array),
        ("XMATCH", FunctionCategory::Lookup),
        ("INDIRECT", FunctionCategory::Lookup),
        ("OFFSET", FunctionCategory::Lookup),
        ("ADDRESS", FunctionCategory::Lookup),
        ("AREAS", FunctionCategory::Lookup),
        ("SHEET", FunctionCategory::Lookup),
        ("SHEETS", FunctionCategory::Lookup),
        ("FORMULATEXT", FunctionCategory::Lookup),
        ("TIME", FunctionCategory::Date),
        ("WEEKDAY", FunctionCategory::Date),
        ("WEEKNUM", FunctionCategory::Date),
    ];
    for (name, category) in expected {
        let metadata = registry.metadata(name).expect(name);
        assert_eq!(metadata.category, category, "{name}");
    }
    assert!(registry.contains("INDIRECT"));
    assert!(registry.contains("OFFSET"));
    assert_eq!(registry.metadata("SEQUENCE").expect("meta").min_args, 1);
    let mut target = FunctionRegistry::new();
    register_builtin_functions(&mut target).expect("register");
    let error = register_builtin_functions(&mut target).expect_err("duplicate");
    assert!(matches!(error, RegistryError::DuplicateFunction { .. }));
}

#[test]
fn new_functions_handle_arity_and_error_propagation() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SEQUENCE()"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FILTER({1,2})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=XMATCH(1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=ADDRESS(1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TIME(1,2)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=WEEKDAY()"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=INDIRECT(#DIV/0!)"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=OFFSET(1,0,0)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_error("Sheet1", "=AREAS(1)"), ExcelError::Value);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SHEETS(1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORMULATEXT(1)"),
        ExcelError::Value
    );
}

#[test]
fn filter_and_sort_work_on_range_references_with_operators() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 3.0);
    fixture.set_number("Sheet1", "A2", 1.0);
    fixture.set_number("Sheet1", "A3", 2.0);
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=SORT(A1:A3)").value);
    assert_eq!((rows, cols), (3, 1));
    assert_eq!(
        values,
        vec![Value::Number(1.0), Value::Number(2.0), Value::Number(3.0)]
    );
    let (rows, cols, values) = array(&fixture.eval("Sheet1", "=SORT(FILTER(A1:A3,A1:A3>1))").value);
    assert_eq!((rows, cols), (2, 1));
    assert_eq!(values, vec![Value::Number(2.0), Value::Number(3.0)]);
    let (_, _, values) = array(&fixture.eval("Sheet1", "=SORTBY({3;1;2},{3;2;1},)").value);
    assert_eq!(
        values,
        vec![Value::Number(2.0), Value::Number(1.0), Value::Number(3.0)]
    );
}

#[test]
fn address_quotes_apostrophes_and_sheet_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=ADDRESS(1,1,1,TRUE,\"O'Brien\")"),
        "'O''Brien'!$A$1"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SHEET(\"Missing\")"),
        ExcelError::Na
    );
    assert_eq!(fixture.eval_error("Sheet1", "=AREAS(1)"), ExcelError::Value);
}

#[test]
fn date_weekday_and_weeknum_handle_1904_and_1900_leap_day() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.workbook.set_calc_settings(
        teburu_core::workbook::CalcSettings::new()
            .with_date_system(teburu_core::date::DateSystem::Date1904),
    );
    // 2024-01-01 is serial 43830 in the 1904 system and is a Monday.
    assert_eq!(fixture.eval_number("Sheet1", "=WEEKDAY(43830)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=WEEKNUM(43830,21)"), 1.0);
    fixture
        .workbook
        .set_calc_settings(teburu_core::workbook::CalcSettings::new());
    assert_eq!(fixture.eval_number("Sheet1", "=WEEKDAY(60)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=WEEKNUM(60,1)"), 9.0);
}

#[test]
fn binary_lookup_matches_sorted_vectors_in_both_directions() {
    let fixture = Fixture::new(&["Sheet1"]);
    for (keys, mode) in [("{1,3,5,7}", 2), ("{7;5;3;1}", -2)] {
        for key in 0..=8 {
            for kind in -1..=1 {
                let expected = fixture
                    .eval("Sheet1", &format!("=XMATCH({key},{keys},{kind})"))
                    .value;
                let formula = format!("=XMATCH({key},{keys},{kind},{mode})");
                assert_eq!(
                    fixture.eval("Sheet1", &formula).value,
                    expected,
                    "{formula}"
                );
            }
        }
    }
    for (formula, expected) in [
        ("=XLOOKUP(4,{1,3,5},{10,30,50},0,-1,2)", 30.0),
        ("=XLOOKUP(4,{5;3;1},{50;30;10},0,1,-2)", 50.0),
        ("=XLOOKUP(9,{1,3,5},{10,30,50},42,0,2)", 42.0),
        ("=XMATCH(3,{1,3,3,5},0,2)", 2.0),
        ("=XMATCH(3,{5,3,3,1},0,-2)", 3.0),
        (r#"=XMATCH("B",{"a","b","c"},0,2)"#, 2.0),
        (r#"=XMATCH("b*",{"a","ba","bb"},2,-2)"#, 3.0),
        (r#"=XMATCH(4,{1,"a",4},0,2)"#, 3.0),
    ] {
        assert_eq!(
            fixture.eval_number("Sheet1", formula),
            expected,
            "{formula}"
        );
    }
    assert_eq!(
        fixture.eval_error("Sheet1", "=XLOOKUP(1,{1},{2},0,0,3)"),
        ExcelError::Value
    );
}

#[test]
fn binary_lookup_probes_only_a_small_part_of_a_range() {
    use teburu_calc::{Limits, MockEnvironment};
    let mut fixture = Fixture::new(&["Sheet1"]);
    for row in 1..=1024 {
        fixture.set_number("Sheet1", &format!("A{row}"), f64::from(row));
    }
    fixture.set_number("Sheet1", "B1024", 42.0);
    let limits = Limits::default()
        .with_max_eval_steps(64)
        .with_max_array_cells(16);
    let registry = teburu_functions::builtin_registry();
    for (formula, expected) in [
        ("=XMATCH(1024,A1:A1024,0,2)", 1024.0),
        ("=XLOOKUP(1024,A1:A1024,B1:B1024,1/0,0,2)", 42.0),
        ("=XLOOKUP(1025,A1:A1024,B1:B1024,99,0,2)", 99.0),
    ] {
        let result = fixture
            .eval_with(
                "Sheet1",
                formula,
                &mut MockEnvironment::default(),
                &limits,
                &registry,
            )
            .expect("bounded lookup");
        assert_eq!(result.value, Value::Number(expected), "{formula}");
    }
}

#[test]
fn lookup_returns_the_selected_row_or_column_within_limits() {
    use teburu_calc::{EvalError, Limits, MockEnvironment};
    let mut fixture = Fixture::new(&["Sheet1"]);
    for (addr, value) in [
        ("A1", 1.0),
        ("A2", 2.0),
        ("B1", 3.0),
        ("B2", 4.0),
        ("C2", 5.0),
        ("B3", 6.0),
    ] {
        fixture.set_number("Sheet1", addr, value);
    }
    let registry = teburu_functions::builtin_registry();
    for (formula, rows, cols, last) in [
        ("=XLOOKUP(2,A1:A2,B1:C2,,0,2)", 1, 2, 5.0),
        ("=XLOOKUP(3,A1:B1,A2:B3,,0,2)", 2, 1, 6.0),
    ] {
        let eval = |limit| {
            fixture.eval_with(
                "Sheet1",
                formula,
                &mut MockEnvironment::default(),
                &Limits::default().with_max_array_cells(limit),
                &registry,
            )
        };
        assert!(matches!(
            eval(1),
            Err(EvalError::ArrayLimitExceeded { cells: 2, limit: 1 })
        ));
        for limit in [2, 3] {
            assert_eq!(
                array(&eval(limit).expect("within limit").value),
                (rows, cols, vec![Value::Number(4.0), Value::Number(last)])
            );
        }
    }
}
