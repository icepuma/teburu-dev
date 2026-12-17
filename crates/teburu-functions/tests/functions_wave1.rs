#![cfg(feature = "family-all")]

//! M6-06 Wave 1 tests: modern array reshaping, information, and reference
//! function completion.

mod common;

use common::Fixture;
use teburu_calc::MockEnvironment;
use teburu_calc::value::Value;
use teburu_core::value::ExcelError;

fn array_parts(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

fn numbers(values: &[f64]) -> Vec<Value> {
    values.iter().copied().map(Value::Number).collect()
}

#[test]
fn tocol_flattens_row_major_by_default() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=TOCOL({1,2;3,4})").value);
    assert_eq!((rows, cols), (4, 1));
    assert_eq!(values, numbers(&[1.0, 2.0, 3.0, 4.0]));
}

#[test]
fn tocol_scans_by_column_when_requested() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=TOCOL({1,2;3,4},0,TRUE)").value);
    assert_eq!((rows, cols), (4, 1));
    assert_eq!(values, numbers(&[1.0, 3.0, 2.0, 4.0]));
}

#[test]
fn tocol_ignores_blanks_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A3", 3.0);
    let (_, _, values) = array_parts(&fixture.eval("Sheet1", "=TOCOL(A1:A3,1)").value);
    assert_eq!(values, numbers(&[1.0, 3.0]));
    let (_, _, values) = array_parts(&fixture.eval("Sheet1", "=TOCOL({1,#DIV/0!,3},2)").value);
    assert_eq!(values, numbers(&[1.0, 3.0]));
    let (_, _, values) = array_parts(&fixture.eval("Sheet1", "=TOCOL({1,#DIV/0!;3,4},3)").value);
    assert_eq!(values, numbers(&[1.0, 3.0, 4.0]));
}

#[test]
fn tocol_preserves_errors_without_ignore_flag() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (_, _, values) = array_parts(&fixture.eval("Sheet1", "=TOCOL({1,#DIV/0!})").value);
    assert_eq!(values[0], Value::Number(1.0));
    assert_eq!(values[1], Value::Error(ExcelError::Div0));
}

#[test]
fn tocol_all_ignored_is_calc_error() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=TOCOL({#DIV/0!},2)"),
        ExcelError::Calc
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=TOCOL({1,2},4)"),
        ExcelError::Value
    );
}

#[test]
fn torow_flattens_rows_and_columns() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=TOROW({1,2;3,4})").value);
    assert_eq!((rows, cols), (1, 4));
    assert_eq!(values, numbers(&[1.0, 2.0, 3.0, 4.0]));
    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=TOROW({1,2;3,4},0,TRUE)").value);
    assert_eq!((rows, cols), (1, 4));
    assert_eq!(values, numbers(&[1.0, 3.0, 2.0, 4.0]));
}

#[test]
fn wraprows_wraps_and_pads() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=WRAPROWS({1,2,3,4,5},2)").value);
    assert_eq!((rows, cols), (3, 2));
    assert_eq!(values[..4], numbers(&[1.0, 2.0, 3.0, 4.0]));
    assert_eq!(values[4], Value::Number(5.0));
    assert_eq!(values[5], Value::Error(ExcelError::Na));

    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=WRAPROWS({1,2,3,4,5},2,0)").value);
    assert_eq!((rows, cols), (3, 2));
    assert_eq!(values[5], Value::Number(0.0));
}

#[test]
fn wrapcols_wraps_by_columns() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=WRAPCOLS({1;2;3;4;5},2,\"x\")")
            .value,
    );
    assert_eq!((rows, cols), (2, 3));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Number(3.0),
            Value::Number(4.0),
            Value::Number(5.0),
            Value::Text("x".to_owned()),
        ]
    );
}

#[test]
fn wrap_rejects_non_vectors_and_invalid_wrap_count() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=WRAPROWS({1,2;3,4},2)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=WRAPCOLS({1,2},0)"),
        ExcelError::Num
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=WRAPROWS({1,2},-1)"),
        ExcelError::Num
    );
}

#[test]
fn take_positive_and_negative_rows_and_columns() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=TAKE({1,2,3;4,5,6;7,8,9},2,2)")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values, numbers(&[1.0, 2.0, 4.0, 5.0]));

    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=TAKE({1,2,3;4,5,6;7,8,9},-2,-2)")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values, numbers(&[5.0, 6.0, 8.0, 9.0]));

    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=TAKE({1,2,3;4,5,6},5,2)").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values, numbers(&[1.0, 2.0, 4.0, 5.0]));
}

#[test]
fn take_omitted_column_and_zero_dimension() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=TAKE({1,2;3,4},1)").value);
    assert_eq!((rows, cols), (1, 2));
    assert_eq!(values, numbers(&[1.0, 2.0]));
    assert_eq!(
        fixture.eval_error("Sheet1", "=TAKE({1,2;3,4},0)"),
        ExcelError::Calc
    );
}

#[test]
fn drop_positive_and_negative_rows_and_columns() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=DROP({1,2,3;4,5,6;7,8,9},1,1)")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values, numbers(&[5.0, 6.0, 8.0, 9.0]));

    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=DROP({1,2,3;4,5,6;7,8,9},-1,-2)")
            .value,
    );
    assert_eq!((rows, cols), (2, 1));
    assert_eq!(values, numbers(&[1.0, 4.0]));
}

#[test]
fn drop_all_is_calc_error() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=DROP({1,2;3,4},2)"),
        ExcelError::Calc
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=DROP({1,2;3,4},0,2)"),
        ExcelError::Calc
    );
}

#[test]
fn chooserows_supports_negative_duplicates_and_array_indices() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=CHOOSEROWS({1,2;3,4;5,6},1,-1,1)")
            .value,
    );
    assert_eq!((rows, cols), (3, 2));
    assert_eq!(values, numbers(&[1.0, 2.0, 5.0, 6.0, 1.0, 2.0]));

    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=CHOOSEROWS({1,2;3,4;5,6},{1,3})")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values, numbers(&[1.0, 2.0, 5.0, 6.0]));
}

#[test]
fn choosecols_supports_negative_and_repeated_columns() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(
        &fixture
            .eval("Sheet1", "=CHOOSECOLS({1,2,3;4,5,6},3,1)")
            .value,
    );
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values, numbers(&[3.0, 1.0, 6.0, 4.0]));
}

#[test]
fn choose_rows_cols_reject_out_of_range_and_zero() {
    let fixture = Fixture::new(&["Sheet1"]);
    for formula in [
        "=CHOOSEROWS({1,2;3,4},0)",
        "=CHOOSEROWS({1,2;3,4},3)",
        "=CHOOSEROWS({1,2;3,4},-3)",
        "=CHOOSECOLS({1,2;3,4},0)",
        "=CHOOSECOLS({1,2;3,4},3)",
        "=CHOOSECOLS({1,2;3,4},-3)",
    ] {
        assert_eq!(fixture.eval_error("Sheet1", formula), ExcelError::Value);
    }
}

#[test]
fn expand_pads_with_default_and_custom_values() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=EXPAND({1,2;3,4},3,3)").value);
    assert_eq!((rows, cols), (3, 3));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Error(ExcelError::Na),
            Value::Number(3.0),
            Value::Number(4.0),
            Value::Error(ExcelError::Na),
            Value::Error(ExcelError::Na),
            Value::Error(ExcelError::Na),
            Value::Error(ExcelError::Na),
        ]
    );

    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=EXPAND({1,2},2,3,0)").value);
    assert_eq!((rows, cols), (2, 3));
    assert_eq!(values, numbers(&[1.0, 2.0, 0.0, 0.0, 0.0, 0.0]));
}

#[test]
fn expand_rejects_shrinking_and_negative_dimensions() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_error("Sheet1", "=EXPAND({1,2;3,4},1,2)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=EXPAND({1,2},2,1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=EXPAND({1,2},-1,2)"),
        ExcelError::Value
    );
}

#[test]
fn vstack_stacks_and_pads_columns_with_na() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=VSTACK({1,2},{3,4,5})").value);
    assert_eq!((rows, cols), (2, 3));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Error(ExcelError::Na),
            Value::Number(3.0),
            Value::Number(4.0),
            Value::Number(5.0),
        ]
    );
}

#[test]
fn hstack_stacks_and_pads_rows_with_na() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=HSTACK({1;2},{3,4;5,6})").value);
    assert_eq!((rows, cols), (2, 3));
    assert_eq!(
        values,
        vec![
            Value::Number(1.0),
            Value::Number(3.0),
            Value::Number(4.0),
            Value::Number(2.0),
            Value::Number(5.0),
            Value::Number(6.0),
        ]
    );
}

#[test]
fn transpose_swaps_axes() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, _) = array_parts(&fixture.eval("Sheet1", "=TRANSPOSE({1,2,3;4,5,6})").value);
    // Input is 2x3; transposed is 3x2.
    assert_eq!((rows, cols), (3, 2));
}

#[test]
fn transpose_rectangular_values_are_row_major() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) =
        array_parts(&fixture.eval("Sheet1", "=TRANSPOSE({1,2,3;4,5,6})").value);
    assert_eq!((rows, cols), (3, 2));
    assert_eq!(values, numbers(&[1.0, 4.0, 2.0, 5.0, 3.0, 6.0]));
}

#[test]
fn reshaping_functions_work_on_range_references() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    fixture.set_number("Sheet1", "B1", 3.0);
    fixture.set_number("Sheet1", "B2", 4.0);
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=TRANSPOSE(A1:B2)").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(values, numbers(&[1.0, 2.0, 3.0, 4.0]));
    let (rows, cols, values) = array_parts(&fixture.eval("Sheet1", "=TOCOL(A1:B2)").value);
    assert_eq!((rows, cols), (4, 1));
    assert_eq!(values, numbers(&[1.0, 3.0, 2.0, 4.0]));
    let (_, _, values) = array_parts(&fixture.eval("Sheet1", "=CHOOSECOLS(A1:B2,2)").value);
    assert_eq!(values, numbers(&[3.0, 4.0]));
}

#[test]
fn iseven_and_isodd_truncate_and_reject_text() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert!(fixture.eval_bool("Sheet1", "=ISEVEN(2)"));
    assert!(fixture.eval_bool("Sheet1", "=ISEVEN(-2.9)"));
    assert!(fixture.eval_bool("Sheet1", "=ISEVEN(2.9)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISEVEN(3.9)"));
    assert!(fixture.eval_bool("Sheet1", "=ISODD(3)"));
    assert!(fixture.eval_bool("Sheet1", "=ISODD(-3.1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISODD(2)"));
    assert_eq!(
        fixture.eval_error("Sheet1", "=ISEVEN(\"x\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=ISODD(1/0)"),
        ExcelError::Div0
    );
}

#[test]
fn iseven_and_isodd_lift_arrays() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (_, _, values) = array_parts(&fixture.eval("Sheet1", "=ISEVEN({1,2,3})").value);
    assert_eq!(
        values,
        vec![Value::Bool(false), Value::Bool(true), Value::Bool(false)]
    );
    let (_, _, values) = array_parts(&fixture.eval("Sheet1", "=ISODD({1,2,3})").value);
    assert_eq!(
        values,
        vec![Value::Bool(true), Value::Bool(false), Value::Bool(true)]
    );
}

#[test]
fn isnontext_inspects_all_value_kinds() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert!(!fixture.eval_bool("Sheet1", "=ISNONTEXT(\"x\")"));
    assert!(fixture.eval_bool("Sheet1", "=ISNONTEXT(1)"));
    assert!(fixture.eval_bool("Sheet1", "=ISNONTEXT(TRUE)"));
    assert!(fixture.eval_bool("Sheet1", "=ISNONTEXT(NA())"));
    let (_, _, values) = array_parts(&fixture.eval("Sheet1", "=ISNONTEXT({1,\"x\"})").value);
    assert_eq!(values, vec![Value::Bool(true), Value::Bool(false)]);
}

#[test]
fn cell_address_col_row_contents_and_type() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "B2", 42.0);
    fixture.set_text("Sheet1", "B3", "hello");
    assert_eq!(fixture.eval_text("Sheet1", "=CELL(\"address\",B2)"), "$B$2");
    assert_eq!(fixture.eval_number("Sheet1", "=CELL(\"col\",B2)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=CELL(\"row\",B2)"), 2.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=CELL(\"contents\",B2)"),
        42.0
    );
    assert_eq!(fixture.eval_text("Sheet1", "=CELL(\"type\",B2)"), "v");
    assert_eq!(fixture.eval_text("Sheet1", "=CELL(\"type\",B3)"), "l");
    assert_eq!(fixture.eval_text("Sheet1", "=CELL(\"type\",C9)"), "b");
    assert_eq!(
        fixture.eval_at("Sheet1", "C5", "=CELL(\"address\")").value,
        Value::Text("$C$5".to_owned())
    );
}

#[test]
fn cell_format_and_filename_use_capabilities_with_defaults() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    assert_eq!(fixture.eval_text("Sheet1", "=CELL(\"format\",A1)"), "G");
    assert_eq!(fixture.eval_text("Sheet1", "=CELL(\"filename\",A1)"), "");
    let mut env = MockEnvironment::default()
        .with_capability("CELL.FORMAT", "#,##0.00")
        .with_capability("CELL.FILENAME", "/tmp/book.xlsx");
    let registry = teburu_functions::builtin_registry();
    let limits = teburu_calc::Limits::default();
    let result = fixture
        .eval_with(
            "Sheet1",
            "=CELL(\"format\",A1)",
            &mut env,
            &limits,
            &registry,
        )
        .expect("eval")
        .value;
    assert_eq!(result, Value::Text("#,##0.00".to_owned()));
    let result = fixture
        .eval_with(
            "Sheet1",
            "=CELL(\"filename\",A1)",
            &mut env,
            &limits,
            &registry,
        )
        .expect("eval")
        .value;
    assert_eq!(result, Value::Text("/tmp/book.xlsx".to_owned()));
}

#[test]
fn cell_misc_info_types_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=CELL(\"color\",A1)"), 0.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=CELL(\"parentheses\",A1)"),
        0.0
    );
    assert_eq!(fixture.eval_text("Sheet1", "=CELL(\"prefix\",A1)"), "");
    assert_eq!(fixture.eval_number("Sheet1", "=CELL(\"protect\",A1)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=CELL(\"width\",A1)"), 8.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=CELL(\"bogus\",A1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CELL(\"contents\",1)"),
        ExcelError::Value
    );
}

#[test]
fn info_defaults_and_capability_overrides() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_text("Sheet1", "=INFO(\"origin\")"), "$A:$A$1");
    assert_eq!(
        fixture.eval_text("Sheet1", "=INFO(\"recalc\")"),
        "Automatic"
    );
    for key in [
        "memavail",
        "memused",
        "totmem",
        "directory",
        "osversion",
        "system",
        "release",
    ] {
        assert_eq!(
            fixture.eval_error("Sheet1", &format!(r#"=INFO("{key}")"#)),
            ExcelError::Na
        );
    }
    assert_eq!(
        fixture.eval_error("Sheet1", "=INFO(\"unknown\")"),
        ExcelError::Value
    );
    let mut env = MockEnvironment::default().with_capability("INFO.OSVERSION", "TeburuOS 1.0");
    let registry = teburu_functions::builtin_registry();
    let limits = teburu_calc::Limits::default();
    let result = fixture
        .eval_with(
            "Sheet1",
            "=INFO(\"osversion\")",
            &mut env,
            &limits,
            &registry,
        )
        .expect("eval")
        .value;
    assert_eq!(result, Value::Text("TeburuOS 1.0".to_owned()));
}

#[test]
fn sheet_and_sheets_edge_cases_and_defined_names() {
    let mut fixture = Fixture::new(&["Sheet1", "Data", "Summary"]);
    fixture.add_name("Target", "Data!A1");
    fixture.set_number("Sheet1", "A1", 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SHEET(Target)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SHEET(\"summary\")"), 3.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=SHEETS(Sheet1:Summary!A1)"),
        3.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SHEETS(A1)"), 1.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=SHEETS((A1,Sheet1!A2))"),
        1.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SHEET(\" \")"),
        ExcelError::Value
    );
}

#[test]
fn address_and_areas_edge_cases() {
    let mut fixture = Fixture::new(&["Sheet1", "Data"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    assert_eq!(
        fixture.eval_text("Sheet1", "=ADDRESS(1048576,16384)"),
        "$XFD$1048576"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=ADDRESS(1048577,1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=ADDRESS(1,16385)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=ADDRESS(2,3,2,FALSE)"),
        "R2C[3]"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=ADDRESS(2,3,3,FALSE)"),
        "R[2]C3"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=ADDRESS(1,1,1,TRUE,\"2024\")"),
        "'2024'!$A$1"
    );
    assert_eq!(fixture.eval_number("Sheet1", "=AREAS(A1)"), 1.0);
    assert_eq!(fixture.eval_error("Sheet1", "=AREAS(NA())"), ExcelError::Na);
}

#[test]
fn formulatext_named_reference_and_multi_cell_top_left() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "B1", "=1+2");
    fixture.set_formula("Sheet1", "B2", "=B1*3");
    fixture.add_name("FormulaCell", "Sheet1!B2");
    assert_eq!(
        fixture.eval_text("Sheet1", "=FORMULATEXT(FormulaCell)"),
        "=B1*3"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=FORMULATEXT(B1:B2)"), "=1+2");
    assert_eq!(
        fixture.eval_error("Sheet1", "=FORMULATEXT(C1)"),
        ExcelError::Na
    );
}

#[test]
fn subtotal_and_aggregate_keep_documented_hidden_row_limitation() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=SUBTOTAL(109,{1,2,3})"), 6.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=AGGREGATE(9,7,{1,#DIV/0!,3})"),
        4.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUBTOTAL(12,{1,2})"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AGGREGATE(20,0,{1,2})"),
        ExcelError::Value
    );
}

#[test]
fn type_error_type_n_and_na_completeness() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=TYPE(TRUE)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=TYPE(NA())"), 16.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ERROR.TYPE(#REF!)"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ERROR.TYPE(#VALUE!)"), 3.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ERROR.TYPE(#NUM!)"), 6.0);
    assert_eq!(fixture.eval_error("Sheet1", "=NA()"), ExcelError::Na);
    assert_eq!(fixture.eval_number("Sheet1", "=N(\"x\")"), 0.0);
    assert_eq!(fixture.eval_error("Sheet1", "=N(#REF!)"), ExcelError::Ref);
}

#[test]
fn workbook_counts_and_cell_properties_use_typed_overrides() {
    let f = Fixture::new(&["Sheet1", "Sheet2"]);
    assert_eq!(f.eval_number("Sheet1", r#"=INFO("numfile")"#), 2.0);
    let mut env = MockEnvironment::default()
        .with_capability("INFO.NUMFILE", "7")
        .with_capability("CELL.WIDTH", "12")
        .with_capability("CELL.WIDTH.Sheet2!A1", "18")
        .with_capability("CELL.PROTECT.Sheet2!B2", "0")
        .with_capability("CELL.COLOR", "2")
        .with_capability("CELL.PREFIX.Sheet1!B2", "'");
    let registry = teburu_functions::builtin_registry();
    for (formula, expected) in [
        (r#"=INFO("NUMFILE")"#, Value::Number(7.0)),
        (r#"=CELL("width",A1)"#, Value::Number(12.0)),
        (r#"=CELL("width",Sheet2!A1)"#, Value::Number(18.0)),
        (r#"=CELL("protect",Sheet2!B2)"#, Value::Number(0.0)),
        (r#"=CELL("prefix",B2)"#, Value::Text("'".into())),
        (r#"=CELL("color",A1)"#, Value::Error(ExcelError::Value)),
    ] {
        assert_eq!(
            f.eval_with(
                "Sheet1",
                formula,
                &mut env,
                &teburu_calc::Limits::default(),
                &registry
            )
            .unwrap()
            .value,
            expected,
            "{formula}"
        );
    }
}

#[test]
fn info_uses_workbook_mode_and_explicit_host_properties() {
    use teburu_core::workbook::{CalcMode, CalcSettings};
    let mut f = Fixture::new(&["Sheet1"]);
    f.workbook
        .set_calc_settings(CalcSettings::default().with_mode(CalcMode::Manual));
    assert_eq!(f.eval_text("Sheet1", r#"=INFO("recalc")"#), "Manual");
    let registry = teburu_functions::builtin_registry();
    for (property, answer) in [
        ("SYSTEM", "mac"),
        ("ORIGIN", "$A:$D$9"),
        ("RELEASE", "16.0"),
        ("DIRECTORY", "sandbox"),
        ("RECALC", "Automatic"),
    ] {
        let mut env =
            MockEnvironment::default().with_capability(format!("INFO.{property}"), answer);
        let result = f
            .eval_with(
                "Sheet1",
                &format!(r#"=INFO("{property}")"#),
                &mut env,
                &teburu_calc::Limits::default(),
                &registry,
            )
            .unwrap();
        assert_eq!(result.value, Value::Text(answer.into()));
    }
}
