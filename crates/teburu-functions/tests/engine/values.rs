use super::*;

#[test]
fn value_and_array_model_distinguishes_empty_from_empty_text_and_bounds_arrays() {
    assert_eq!(Value::Empty, Value::empty());
    assert_ne!(Value::Empty, Value::Text(String::new()));
    assert_eq!(Value::Text(String::new()).as_text(), Some(""));
    assert_eq!(Value::Missing, Value::missing());
    assert_ne!(Value::Missing, Value::Empty);
    assert_eq!(
        Value::number(f64::NAN),
        Err(teburu_core::value::ValueError::NonFiniteNumber)
    );
    assert_eq!(Value::number(2.5).expect("finite"), Value::Number(2.5));
    assert_eq!(Value::from(true), Value::Bool(true));
    assert_eq!(Value::from("hi"), Value::Text("hi".to_owned()));
    assert_eq!(Value::from(ExcelError::Na), Value::Error(ExcelError::Na));
    assert_eq!(Value::from(CellValue::Number(1.0)), Value::Number(1.0));
    assert_eq!(
        Value::from(CellValue::Empty).to_scalar_cell_value(),
        Some(CellValue::Empty)
    );
    assert_eq!(
        Value::Missing.to_scalar_cell_value(),
        Some(CellValue::Empty)
    );
    assert_eq!(
        Value::Array(Array::single(Value::Number(1.0))).to_scalar_cell_value(),
        None
    );

    let array = Array::new(
        2,
        2,
        vec![
            Value::Number(1.0),
            Value::Number(2.0),
            Value::Number(3.0),
            Value::Number(4.0),
        ],
    )
    .expect("array");
    assert_eq!(array.rows(), 2);
    assert_eq!(array.cols(), 2);
    assert_eq!(array.get(1, 0), Some(&Value::Number(3.0)));
    assert_eq!(array.row(0).expect("row").len(), 2);
    assert_eq!(array.iter().count(), 4);
    assert_eq!(array.values().len(), 4);
    assert_eq!(Array::new(0, 1, vec![]), Err(ArrayError::Empty));
    assert_eq!(
        Array::new(2, 2, vec![Value::Empty]),
        Err(ArrayError::ShapeMismatch {
            expected: 4,
            actual: 1
        })
    );
    assert!(matches!(
        Array::new_bounded(2, 2, vec![Value::Empty; 4], 3),
        Err(ArrayError::LimitExceeded { cells: 4, limit: 3 })
    ));
    assert_eq!(
        Array::from_rows(vec![
            vec![Value::Number(1.0)],
            vec![Value::Number(2.0), Value::Number(3.0)]
        ]),
        Err(ArrayError::ShapeMismatch {
            expected: 1,
            actual: 2
        })
    );
    assert_eq!(
        Value::Number(-0.0),
        Value::Number(0.0),
        "negative zero equals positive zero"
    );
    assert_eq!(Value::Error(ExcelError::Div0).to_string(), "#DIV/0!");
    assert_eq!(
        excel_error_from_literal(ErrorLiteral::External),
        ExcelError::Ref
    );
    assert_eq!(
        excel_error_from_literal(ErrorLiteral::Python),
        ExcelError::Python
    );
}

#[test]
fn reference_areas_3d_spans_and_lambda_closures_are_structural_values() {
    let id = SheetId::derive(&[b"ref-test"]);
    let bounds = RangeRef::parse_a1("A1:B2").expect("range");
    let area = Area::new(id.clone(), "Sheet1", bounds);
    assert_eq!(area.cell_count(), 4);
    assert!(!area.is_single_cell());
    let reference = Reference::single(id.clone(), "Sheet1", bounds);
    assert_eq!(reference.areas().len(), 1);
    assert_eq!(reference.cell_count(), 4);
    assert!(reference.first_area().is_some());
    let union = Reference::from_areas(vec![area.clone(), Area::new(id.clone(), "Sheet2", bounds)]);
    assert_eq!(union.areas().len(), 2);
    assert_eq!(union.single_area(), None);
    assert_eq!(union.cell_count(), 8);

    let formula = parse_formula("LAMBDA(x,x+1)").expect("parse");
    assert!(matches!(formula.expr().kind, ExprKind::Call { .. }));
    let lambda_body = BoundExpr::new(
        BoundExprKind::LocalRef(teburu_calc::ir::LocalRef {
            id: 0,
            name: "x".to_owned(),
        }),
        Span::new(0, 1),
    );
    let closure = LambdaClosure::new(
        vec![teburu_calc::ir::LambdaParam {
            id: 0,
            name: "x".to_owned(),
            normalized_name: "x".to_owned(),
            span: Span::new(0, 1),
        }],
        lambda_body,
        id,
        "Sheet1",
        None,
        FormulaContext::DynamicArray,
        BTreeMap::new(),
    );
    let lambda = Value::lambda(closure.clone());
    assert_eq!(lambda.as_lambda().map(LambdaClosure::arity), Some(1));
    assert_eq!(lambda, Value::lambda(closure));
}

#[test]
fn coercion_matrix_covers_empty_text_bool_number_error_and_locale() {
    let locale = Locale::en_us();
    assert_eq!(coerce_to_number(&Value::Empty, &locale), Ok(0.0));
    assert_eq!(coerce_to_number(&Value::Missing, &locale), Ok(0.0));
    assert_eq!(
        coerce_to_number(&Value::Text(String::new()), &locale),
        Err(ExcelError::Value)
    );
    assert_eq!(
        coerce_to_number(&Value::Text(" 12.5 ".to_owned()), &locale),
        Ok(12.5)
    );
    assert_eq!(coerce_to_number(&Value::Bool(true), &locale), Ok(1.0));
    assert_eq!(coerce_to_number(&Value::Bool(false), &locale), Ok(0.0));
    assert_eq!(
        coerce_to_number(&Value::Error(ExcelError::Na), &locale),
        Err(ExcelError::Na)
    );
    assert_eq!(
        coerce_to_number(&Value::Array(Array::single(Value::Number(1.0))), &locale),
        Err(ExcelError::Value)
    );

    assert_eq!(coerce_to_text(&Value::Empty, &locale), Ok(String::new()));
    assert_eq!(
        coerce_to_text(&Value::Text(String::new()), &locale),
        Ok(String::new())
    );
    assert_eq!(
        coerce_to_text(&Value::Number(1234.5), &locale),
        Ok("1234.5".to_owned())
    );
    assert_eq!(
        coerce_to_text(&Value::Bool(true), &locale),
        Ok("TRUE".to_owned())
    );
    assert_eq!(
        coerce_to_text(&Value::Bool(false), &locale),
        Ok("FALSE".to_owned())
    );
    assert_eq!(
        coerce_to_text(&Value::Error(ExcelError::Ref), &locale),
        Err(ExcelError::Ref)
    );

    assert_eq!(coerce_to_bool(&Value::Empty), Ok(false));
    assert_eq!(coerce_to_bool(&Value::Missing), Ok(false));
    assert_eq!(coerce_to_bool(&Value::Number(0.0)), Ok(false));
    assert_eq!(coerce_to_bool(&Value::Number(-2.0)), Ok(true));
    assert_eq!(coerce_to_bool(&Value::Bool(true)), Ok(true));
    assert_eq!(coerce_to_bool(&Value::Text("true".to_owned())), Ok(true));
    assert_eq!(
        coerce_to_bool(&Value::Text(" FALSE ".to_owned())),
        Ok(false)
    );
    assert_eq!(
        coerce_to_bool(&Value::Text("yes".to_owned())),
        Err(ExcelError::Value)
    );
    assert_eq!(
        coerce_to_bool(&Value::Text(String::new())),
        Err(ExcelError::Value)
    );
    assert_eq!(
        coerce_to_bool(&Value::Error(ExcelError::Div0)),
        Err(ExcelError::Div0)
    );
}

#[test]
fn numeric_text_parsing_handles_grouping_percent_currency_sign_and_locale_swaps() {
    let us = Locale::en_us();
    assert_eq!(parse_number_text("1,234.5", &us), Ok(1234.5));
    assert_eq!(parse_number_text("-12.5%", &us), Ok(-0.125));
    assert_eq!(parse_number_text("$1,000", &us), Ok(1000.0));
    assert_eq!(parse_number_text("(2.5)", &us), Ok(-2.5));
    assert_eq!(parse_number_text("1e3", &us), Ok(1000.0));
    assert_eq!(parse_number_text("1,2", &us), Err(ExcelError::Value));
    assert_eq!(parse_number_text("12 34", &us), Err(ExcelError::Value));
    assert_eq!(parse_number_text("NaN", &us), Err(ExcelError::Value));
    assert_eq!(parse_number_text("", &us), Err(ExcelError::Value));
    assert_eq!(parse_number_text("1e400", &us), Err(ExcelError::Num));
    assert_eq!(parse_number_text("1,234,567.89", &us), Ok(1234567.89));

    let de = Locale::new(',', Some('.'));
    assert_eq!(parse_number_text("1.234,5", &de), Ok(1234.5));
    assert_eq!(parse_number_text("12,5", &de), Ok(12.5));
    assert_eq!(parse_number_text("1.5", &de), Err(ExcelError::Value));

    let no_grouping = Locale::new('.', None);
    assert_eq!(
        parse_number_text("1,234", &no_grouping),
        Err(ExcelError::Value)
    );
    assert_eq!(parse_number_text("1234", &no_grouping), Ok(1234.0));
}

#[test]
fn general_number_formatting_uses_capped_significant_digits_and_locale_decimal() {
    let us = Locale::en_us();
    assert_eq!(format_number_general(1234.5, &us), "1234.5");
    assert_eq!(format_number_general(0.0, &us), "0");
    assert_eq!(format_number_general(-0.0, &us), "0");
    assert_eq!(
        format_number_general(1.234_567_890_123_456, &us),
        "1.23456789012346"
    );
    assert_eq!(format_number_general(1e11, &us), "1E+11");
    assert_eq!(format_number_general(0.0001, &us), "0.0001");
    assert_eq!(format_number_general(0.00001, &us), "1E-05");
    let de = Locale::new(',', Some('.'));
    assert_eq!(format_number_general(1234.5, &de), "1234,5");
}

#[test]
fn operators_arithmetic_unary_percent_concat_and_error_precedence() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=1+2*3"), 7.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=2^3^2"),
        64.0,
        "left-associative power"
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=-3^2"),
        9.0,
        "unary minus before power"
    );
    assert_eq!(fixture.eval_number("Sheet1", "=+\"2\""), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=50%"), 0.5);
    assert_eq!(fixture.eval_text("Sheet1", "=\"a\"&1"), "a1");
    assert_eq!(fixture.eval_text("Sheet1", "=TRUE&\"x\""), "TRUEx");
    assert_eq!(fixture.eval_number("Sheet1", "=10-3-2"), 5.0);
    assert_eq!(fixture.eval_number("Sheet1", "=8/2*3"), 12.0);
    assert_eq!(fixture.eval_error("Sheet1", "=1/0"), ExcelError::Div0);
    assert_eq!(fixture.eval_error("Sheet1", "=0^-1"), ExcelError::Div0);
    assert_eq!(fixture.eval_error("Sheet1", "=1e308*10"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=0^0"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=(-8)^(1/3)"), ExcelError::Num);
    assert_eq!(fixture.eval_error("Sheet1", "=\"x\"+1"), ExcelError::Value);
    assert_eq!(
        fixture.eval_error("Sheet1", "=#DIV/0!+#REF!"),
        ExcelError::Div0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=#N/A&#VALUE!"),
        ExcelError::Na
    );
    assert_eq!(fixture.eval_error("Sheet1", "=-#DIV/0!"), ExcelError::Div0);
    assert_eq!(fixture.eval_error("Sheet1", "=#REF!/2"), ExcelError::Ref);
}

#[test]
fn comparisons_use_type_ordering_case_insensitivity_and_blanks() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 0.0);
    assert!(fixture.eval_bool("Sheet1", "=\"ABC\"=\"abc\""));
    assert!(!fixture.eval_bool("Sheet1", "=\"ABC\"=\"abd\""));
    assert!(!fixture.eval_bool("Sheet1", "=1=\"1\""));
    assert!(fixture.eval_bool("Sheet1", "=1<\"a\""));
    assert!(fixture.eval_bool("Sheet1", "=\"a\"<TRUE"));
    assert!(fixture.eval_bool("Sheet1", "=FALSE<TRUE"));
    assert!(fixture.eval_bool("Sheet1", "=1<>2"));
    assert!(fixture.eval_bool("Sheet1", "=2>=2"));
    assert!(fixture.eval_bool("Sheet1", "=1<=1"));
    assert!(fixture.eval_bool("Sheet1", "=A1=0"));
    assert!(fixture.eval_bool("Sheet1", "=B1=0"));
    assert!(fixture.eval_bool("Sheet1", "=B1=\"\""));
    assert!(fixture.eval_bool("Sheet1", "=B1=FALSE"));
    assert!(fixture.eval_bool("Sheet1", "=-0=0"));
    assert_eq!(fixture.eval_error("Sheet1", "=1<#DIV/0!"), ExcelError::Div0);
    assert_eq!(fixture.eval_error("Sheet1", "=#REF!>#N/A"), ExcelError::Ref);
}

#[test]
fn operators_lift_and_broadcast_arrays_and_preserve_element_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let (rows, cols, values) = array_data(&fixture.eval("Sheet1", "={1,2;3,4}*10").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(
        values,
        vec![
            Value::Number(10.0),
            Value::Number(20.0),
            Value::Number(30.0),
            Value::Number(40.0)
        ]
    );
    let (rows, cols, values) = array_data(&fixture.eval("Sheet1", "={1,2}+{10;20}").value);
    assert_eq!((rows, cols), (2, 2));
    assert_eq!(
        values,
        vec![
            Value::Number(11.0),
            Value::Number(12.0),
            Value::Number(21.0),
            Value::Number(22.0)
        ]
    );
    let (rows, cols, values) = array_data(&fixture.eval("Sheet1", "={1,2}+{1,2,3}").value);
    assert_eq!((rows, cols), (1, 3));
    assert_eq!(
        values,
        vec![
            Value::Number(2.0),
            Value::Number(4.0),
            Value::Error(ExcelError::Na)
        ]
    );
    let (_, _, values) = array_data(&fixture.eval("Sheet1", "={1,#DIV/0!}+1").value);
    assert_eq!(
        values,
        vec![Value::Number(2.0), Value::Error(ExcelError::Div0)]
    );
    let (_, _, values) = array_data(&fixture.eval("Sheet1", "={\"a\",\"b\"}&\"!\"").value);
    assert_eq!(
        values,
        vec![Value::Text("a!".to_owned()), Value::Text("b!".to_owned())]
    );
    let (_, _, values) = array_data(&fixture.eval("Sheet1", "=({1,2}={2,2})").value);
    assert_eq!(values, vec![Value::Bool(false), Value::Bool(true)]);
}

#[test]
fn reference_operators_intersect_union_and_range_work_on_workbook_areas() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "B1", 2.0);
    fixture.set_number("Sheet1", "A2", 3.0);
    fixture.set_number("Sheet1", "B2", 4.0);
    fixture.set_number("Sheet1", "B3", 5.0);
    fixture.set_number("Sheet1", "C3", 6.0);

    assert_eq!(fixture.eval_number("Sheet1", "=SUM(A1:B2 B2:C3)"), 4.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUM(A1:A2 C1:C2)"),
        ExcelError::Null
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SUM((A1,A2,A1))"), 4.0);
    assert_eq!(fixture.eval_number("Sheet1", "=A1+B2"), 5.0);
    assert_eq!(fixture.eval_number("Sheet1", "=SUM(A1:B2)"), 10.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUM(A1:A2 C3)"),
        ExcelError::Null
    );
}
