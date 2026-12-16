//! Integration tests for the calculation engine and pilot function set.

mod common;

use std::collections::BTreeMap;

use common::Fixture;
use teburu_calc::binder::DIAG_FUNCTION_UNKNOWN;
use teburu_calc::builtins::register_all as register_builtin_functions;
use teburu_calc::coerce::{
    Locale, coerce_to_bool, coerce_to_number, coerce_to_text, format_number_general,
    parse_number_text,
};
use teburu_calc::error::{DIAG_ARRAY_LIMIT, DIAG_CYCLE, DIAG_FUEL_EXHAUSTED, DIAG_FUNCTION_ARITY};
use teburu_calc::functions::FunctionOrigin;
use teburu_calc::ir::{BoundArray, BoundExpr, BoundExprKind, BoundFormula, FormulaContext};
use teburu_calc::registry::{
    CallArg, FunctionCategory, FunctionContext, FunctionFactory, FunctionMetadata,
    FunctionRegistry, RegistryError, Volatility,
};
use teburu_calc::value::{
    Area, Array, ArrayError, LambdaClosure, Reference, Value, excel_error_from_literal,
};
use teburu_calc::{
    ArgMode, CalcEnvironment, Evaluator, Limits, MockEnvironment, WorkbookEvaluator,
    evaluate_formula, evaluate_formula_ast, evaluate_workbook,
};
use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::date::{CivilDate, CivilTime, DateSystem};
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{CalcSettings, DefinedNameScope, Workbook};
use teburu_formula::ast::ErrorLiteral;
use teburu_formula::{Expr, ExprKind, Span, UnaryOp, parse_formula};

fn array_data(value: &Value) -> (usize, usize, Vec<Value>) {
    match value {
        Value::Array(array) => (array.rows(), array.cols(), array.values().to_vec()),
        other => panic!("expected array, got {other:?}"),
    }
}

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

#[test]
fn environment_clock_rng_locale_and_capability_are_deterministic() {
    let env = MockEnvironment::from_civil(2026, 1, 2, 12, 30, 0).expect("env");
    let (date, time) = env.now();
    assert_eq!(date, CivilDate::new(2026, 1, 2).expect("date"));
    assert_eq!(time, CivilTime::from_hms(12, 30, 0).expect("time"));
    assert_eq!(env.today(), date);
    assert_eq!(env.locale(), &Locale::en_us());
    assert_eq!(env.capability("http"), None);

    let mut first = MockEnvironment::default()
        .with_seed(42)
        .with_capability("http", "ok");
    let mut second = MockEnvironment::default()
        .with_seed(42)
        .with_capability("http", "ok");
    let sequence_a: Vec<u64> = (0..5).map(|_| first.next_random().to_bits()).collect();
    let sequence_b: Vec<u64> = (0..5).map(|_| second.next_random().to_bits()).collect();
    assert_eq!(sequence_a, sequence_b);
    assert!(first.next_random() >= 0.0 && first.next_random() < 1.0);
    assert_eq!(first.capability("http"), Some("ok".to_owned()));
    let mut different = MockEnvironment::default().with_seed(43);
    assert_ne!(different.next_random().to_bits(), sequence_a[0]);
}

#[test]
fn volatile_today_now_and_rand_use_injected_environment_and_workbook_date_system() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let today = fixture
        .eval_with("Sheet1", "=TODAY()", &mut env, &limits, &registry)
        .expect("today")
        .value;
    let expected_today = DateSystem::Date1900
        .date_to_serial(CivilDate::new(2026, 1, 1).expect("date"))
        .expect("serial");
    assert_eq!(today, Value::Number(expected_today));

    let mut env = MockEnvironment::from_civil(2026, 1, 2, 12, 30, 0).expect("env");
    let now = fixture
        .eval_with("Sheet1", "=NOW()", &mut env, &limits, &registry)
        .expect("now")
        .value;
    let expected_now = DateSystem::Date1900
        .date_time_to_serial(
            CivilDate::new(2026, 1, 2).expect("date"),
            CivilTime::from_hms(12, 30, 0).expect("time"),
        )
        .expect("serial");
    assert_eq!(now, Value::Number(expected_now));

    let mut env_a = MockEnvironment::default().with_seed(7);
    let first = fixture
        .eval_with("Sheet1", "=RAND()", &mut env_a, &limits, &registry)
        .expect("rand")
        .value;
    let second = fixture
        .eval_with("Sheet1", "=RAND()", &mut env_a, &limits, &registry)
        .expect("rand")
        .value;
    assert_ne!(first, second, "RAND advances the injected RNG");
    let mut env_b = MockEnvironment::default().with_seed(7);
    let repeat = fixture
        .eval_with("Sheet1", "=RAND()", &mut env_b, &limits, &registry)
        .expect("rand")
        .value;
    assert_eq!(first, repeat);
    let between = fixture
        .eval_with(
            "Sheet1",
            "=RANDBETWEEN(1,3)",
            &mut env_b,
            &limits,
            &registry,
        )
        .expect("randbetween")
        .value;
    assert!(
        matches!(between, Value::Number(number) if number.fract() == 0.0 && (1.0..=3.0).contains(&number))
    );
    let bad = fixture
        .eval_with(
            "Sheet1",
            "=RANDBETWEEN(3,1)",
            &mut env_b,
            &limits,
            &registry,
        )
        .expect("randbetween")
        .value;
    assert_eq!(bad, Value::Error(ExcelError::Num));

    fixture
        .workbook
        .set_calc_settings(CalcSettings::new().with_date_system(DateSystem::Date1904));
    let mut env_1904 = MockEnvironment::default();
    let date_1904 = fixture
        .eval_with(
            "Sheet1",
            "=DATE(2024,1,1)",
            &mut env_1904,
            &limits,
            &registry,
        )
        .expect("date")
        .value;
    let expected_1904 = DateSystem::Date1904
        .date_to_serial(CivilDate::new(2024, 1, 1).expect("date"))
        .expect("serial");
    assert_eq!(date_1904, Value::Number(expected_1904));
    assert_eq!(fixture.eval_number("Sheet1", "=DATE(1904,1,1)"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=YEAR(0)"), 1904.0);
}

#[test]
fn fuel_array_cells_and_recursion_limits_return_typed_eval_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let low_fuel = Limits::default().with_max_eval_steps(2);
    let result = fixture.eval_with("Sheet1", "=1+2+3", &mut env, &low_fuel, &registry);
    assert_eq!(
        result,
        Err(teburu_calc::EvalError::FuelExhausted { limit: 2 })
    );
    assert_eq!(
        teburu_calc::EvalError::FuelExhausted { limit: 2 }.code(),
        DIAG_FUEL_EXHAUSTED
    );

    let low_array = Limits::default().with_max_array_cells(2);
    let result = fixture.eval_with("Sheet1", "={1,2,3}", &mut env, &low_array, &registry);
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::ArrayLimitExceeded { cells: 3, limit: 2 })
    ));
    assert_eq!(
        teburu_calc::EvalError::ArrayLimitExceeded { cells: 3, limit: 2 }.code(),
        DIAG_ARRAY_LIMIT
    );
    let result = fixture.eval_with("Sheet1", "={1,2,3}*2", &mut env, &low_array, &registry);
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::ArrayLimitExceeded { cells: 3, limit: 2 })
    ));
    let result = fixture.eval_with("Sheet1", "=A1:A3", &mut env, &low_array, &registry);
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::ArrayLimitExceeded { cells: 3, limit: 2 })
    ));

    let sheet_id = fixture.sheet_id("Sheet1");
    let root = BoundExpr::new(
        BoundExprKind::Unary {
            op: UnaryOp::Minus,
            operand: Box::new(BoundExpr::new(BoundExprKind::Number(1.0), Span::new(1, 2))),
        },
        Span::new(0, 2),
    );
    let bound = BoundFormula {
        raw: "=-1".to_owned(),
        sheet_id,
        sheet_name: "Sheet1".to_owned(),
        anchor: None,
        context: FormulaContext::DynamicArray,
        array_formula_range: None,
        spill_range: None,
        uses_implicit_intersection: false,
        uses_spill: false,
        root,
    };
    let limits = Limits::default().with_max_formula_depth(1);
    let mut env = MockEnvironment::default();
    let mut evaluator = Evaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    let result = evaluator.evaluate_bound(&bound);
    assert_eq!(
        result,
        Err(teburu_calc::EvalError::RecursionLimitExceeded { limit: 1 })
    );
}

#[test]
fn registry_metadata_aliases_duplicate_detection_and_custom_functions() {
    let registry = FunctionRegistry::with_builtins();
    assert!(registry.len() > 60);
    assert!(registry.contains("sum"));
    assert!(registry.contains("_xlfn.XLOOKUP"));
    assert_eq!(
        registry.resolve_canonical("concatenate"),
        Some("CONCAT".to_owned())
    );
    assert_eq!(registry.resolve_canonical("no_such"), None);
    let today = registry.metadata("TODAY").expect("TODAY metadata");
    assert_eq!(today.volatility, Volatility::Volatile);
    assert_eq!(today.category, FunctionCategory::Date);
    let if_meta = registry.metadata("IF").expect("IF metadata");
    assert_eq!(if_meta.arg_mode, ArgMode::Lazy);
    assert_eq!(if_meta.min_args, 2);
    assert_eq!(if_meta.max_args, Some(3));
    let sum_meta = registry.metadata("SUM").expect("SUM metadata");
    assert_eq!(sum_meta.arg_mode, ArgMode::Reference);
    assert!(sum_meta.max_args.is_none());
    let xlookup = registry.metadata("XLOOKUP").expect("XLOOKUP metadata");
    assert_eq!(xlookup.prefix.as_deref(), Some("_xlfn."));
    assert_eq!(
        registry
            .metadata("error.type")
            .expect("error.type")
            .canonical_name,
        "ERROR.TYPE"
    );
    assert!(!registry.by_category(FunctionCategory::Text).is_empty());

    let mut duplicate_registry = FunctionRegistry::new();
    register_builtin_functions(&mut duplicate_registry).expect("register builtins");
    let metadata = FunctionMetadata::new("SUM", 1, Some(1), FunctionCategory::Math);
    let error = duplicate_registry
        .register_closure(metadata.clone(), |_ctx, _args| Ok(Value::Number(0.0)))
        .expect_err("duplicate canonical");
    assert!(matches!(error, RegistryError::DuplicateFunction { name } if name == "SUM"));

    let mut alias_conflict = FunctionRegistry::new();
    alias_conflict
        .register_closure(
            FunctionMetadata::new("FOO", 0, Some(0), FunctionCategory::Math).with_alias("BAR"),
            |_ctx, _args| Ok(Value::Empty),
        )
        .expect("first");
    let error = alias_conflict
        .register_closure(
            FunctionMetadata::new("BAZ", 0, Some(0), FunctionCategory::Math).with_alias("BAR"),
            |_ctx, _args| Ok(Value::Empty),
        )
        .expect_err("duplicate alias");
    assert!(matches!(error, RegistryError::DuplicateAlias { alias, .. } if alias == "BAR"));
    let error = alias_conflict
        .register_closure(
            FunctionMetadata::new("BAR", 0, Some(0), FunctionCategory::Math),
            |_ctx, _args| Ok(Value::Empty),
        )
        .expect_err("function collides with alias");
    assert!(matches!(
        error,
        RegistryError::FunctionCollidesWithAlias { .. }
    ));
    let error = alias_conflict
        .register_closure(
            FunctionMetadata::new("FOO2", 2, Some(1), FunctionCategory::Math),
            |_ctx, _args| Ok(Value::Empty),
        )
        .expect_err("invalid arity");
    assert!(matches!(error, RegistryError::InvalidMetadata { .. }));

    let filtered = registry.filter(|meta| meta.category == FunctionCategory::Logical);
    assert!(filtered.contains("IF"));
    assert!(!filtered.contains("SUM"));
}

#[test]
fn custom_closure_factory_and_lazy_argument_registration_evaluate_end_to_end() {
    struct MyFactory;
    impl FunctionFactory for MyFactory {
        fn create(&self) -> Vec<teburu_calc::FunctionDefinition> {
            vec![teburu_calc::FunctionDefinition::new(
                FunctionMetadata::new("FACTORYFN", 0, Some(0), FunctionCategory::UserDefined)
                    .with_origin(FunctionOrigin::Custom),
                std::sync::Arc::new(FactoryFn),
            )]
        }
    }
    #[derive(Debug)]
    struct FactoryFn;
    impl teburu_calc::Function for FactoryFn {
        fn call(
            &self,
            _ctx: &mut dyn FunctionContext,
            _args: &[CallArg<'_>],
        ) -> teburu_calc::FunctionResult<Value> {
            Ok(Value::Text("from-factory".to_owned()))
        }
    }

    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 20.0);
    let mut registry = FunctionRegistry::with_builtins();
    registry
        .register_closure(
            FunctionMetadata::new("MYDOUBLE", 1, Some(1), FunctionCategory::UserDefined)
                .with_origin(FunctionOrigin::Custom)
                .with_version("1.1"),
            |ctx, args| {
                let value = ctx.evaluate_value(&args[0])?;
                let locale = ctx.locale().clone();
                let number = coerce_to_number(&value, &locale)?;
                Ok(Value::Number(number * 2.0))
            },
        )
        .expect("custom registered");
    registry
        .register_closure(
            FunctionMetadata::new("CHOOSEARG", 2, Some(2), FunctionCategory::UserDefined)
                .with_origin(FunctionOrigin::Custom)
                .with_arg_mode(ArgMode::Lazy),
            |ctx, args| {
                let index = ctx.evaluate_value(&args[0])?;
                let locale = ctx.locale().clone();
                let index = coerce_to_number(&index, &locale)?;
                if index >= 1.0 {
                    Ok(ctx.evaluate_value(&args[1])?)
                } else {
                    Ok(Value::Number(-1.0))
                }
            },
        )
        .expect("lazy custom registered");

    registry.register_factory(&MyFactory).expect("factory");

    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let factory = fixture
        .eval_with("Sheet1", "=FACTORYFN()", &mut env, &limits, &registry)
        .expect("factory custom eval");
    assert_eq!(factory.value, Value::Text("from-factory".to_owned()));
    let numeric = fixture
        .eval_with("Sheet1", "=MYDOUBLE(21)", &mut env, &limits, &registry)
        .expect("custom numeric");
    assert_eq!(numeric.value, Value::Number(42.0));
    let lazy = fixture
        .eval_with("Sheet1", "=CHOOSEARG(0,1/0)", &mut env, &limits, &registry)
        .expect("lazy custom");
    assert_eq!(lazy.value, Value::Number(-1.0));
    let chosen = fixture
        .eval_with("Sheet1", "=CHOOSEARG(1,1/0)", &mut env, &limits, &registry)
        .expect("lazy custom");
    assert_eq!(chosen.value, Value::Error(ExcelError::Div0));

    let sheet_id = fixture.sheet_id("Sheet1");
    let mut evaluator = Evaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    let direct = evaluator
        .evaluate_formula(&sheet_id, "=MYDOUBLE(5)")
        .expect("direct");
    assert_eq!(direct.value, Value::Number(10.0));
}

#[test]
fn unknown_function_arity_errors_and_opaque_formulas_report_diagnostics() {
    let fixture = Fixture::new(&["Sheet1"]);
    let unknown = fixture.eval("Sheet1", "=NO_SUCH_FUNCTION(1)");
    assert_eq!(unknown.value, Value::Error(ExcelError::Name));
    assert!(
        unknown
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DIAG_FUNCTION_UNKNOWN)
    );
    let arity = fixture.eval("Sheet1", "=ABS()");
    assert_eq!(arity.value, Value::Error(ExcelError::Value));
    assert!(
        arity
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DIAG_FUNCTION_ARITY)
    );
    let too_many = fixture.eval("Sheet1", "=ABS(1,2)");
    assert_eq!(too_many.value, Value::Error(ExcelError::Value));
    let opaque = fixture.eval("Sheet1", "=SUM(");
    assert_eq!(opaque.value, Value::Error(ExcelError::Value));
    assert!(!opaque.diagnostics.is_empty());
}

#[test]
fn workbook_evaluation_resolves_dependencies_ranges_and_is_deterministic() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.set_number("Sheet1", "A1", 2.0);
    fixture.set_number("Sheet1", "A2", 3.0);
    fixture.set_formula("Sheet1", "B1", "=A1*3");
    fixture.set_formula("Sheet1", "B2", "=SUM(A1:A2)");
    fixture.set_formula("Sheet1", "C1", "=B1+B2+Sheet2!A1");
    fixture.set_number("Sheet2", "A1", 5.0);
    fixture.set_formula("Sheet2", "B1", "=Sheet1!C1*2");

    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let first =
        evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits).expect("workbook eval");
    let mut env2 = MockEnvironment::default();
    let second = evaluate_workbook(&fixture.workbook, &registry, &mut env2, &limits)
        .expect("workbook eval repeat");
    assert_eq!(first, second);
    assert!(
        first.diagnostics.is_empty(),
        "diagnostics: {:?}",
        first.diagnostics
    );
    let sheet1 = fixture.sheet_id("Sheet1");
    let sheet2 = fixture.sheet_id("Sheet2");
    assert_eq!(
        first.formula_value(&sheet1, CellAddr::parse_a1("B1").expect("addr")),
        Some(&Value::Number(6.0))
    );
    assert_eq!(
        first.formula_value(&sheet1, CellAddr::parse_a1("B2").expect("addr")),
        Some(&Value::Number(5.0))
    );
    assert_eq!(
        first.formula_value(&sheet1, CellAddr::parse_a1("C1").expect("addr")),
        Some(&Value::Number(16.0))
    );
    assert_eq!(
        first.formula_value(&sheet2, CellAddr::parse_a1("B1").expect("addr")),
        Some(&Value::Number(32.0))
    );
    assert_eq!(first.len(), 4);

    let mut env3 = MockEnvironment::default();
    let mut evaluator = WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env3, &limits);
    let single = evaluator
        .evaluate_cell(&sheet1, CellAddr::parse_a1("C1").expect("addr"))
        .expect("single cell");
    assert_eq!(single.value, Value::Number(16.0));
    assert!(single.diagnostics.is_empty());
}

#[test]
fn workbook_evaluation_handles_defined_names_tables_and_scoped_names() {
    let mut fixture = Fixture::new(&["Data", "Summary"]);
    fixture.set_number("Data", "A1", 10.0);
    fixture.set_number("Data", "A2", 20.0);
    fixture.set_number("Data", "A3", 30.0);
    fixture.add_name("Rate", "=0.5");
    fixture.add_name("Total", "=SUM(Data!$A$1:$A$3)");
    fixture.add_scoped_name("Summary", "LocalTotal", "=Data!$A$1");
    fixture.set_formula("Data", "B1", "=Total*Rate");
    fixture.set_formula("Summary", "A1", "=Rate+LocalTotal");
    fixture.add_table(1, "Sales", "Data", "D1:E4", &["Amount", "Qty"], true, false);
    for (row, (amount, qty)) in [(2, 1), (4, 2), (6, 3)].into_iter().enumerate() {
        let r = row + 2;
        fixture.set_number("Data", &format!("D{r}"), f64::from(amount));
        fixture.set_number("Data", &format!("E{r}"), f64::from(qty));
    }
    fixture.set_formula("Data", "F1", "=SUM(Sales[Amount])");
    fixture.set_formula("Data", "F2", "=SUMPRODUCT(Sales[Amount],Sales[Qty])");

    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let result = evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits).expect("eval");
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let data = fixture.sheet_id("Data");
    let summary = fixture.sheet_id("Summary");
    assert_eq!(
        result.formula_value(&data, CellAddr::parse_a1("B1").expect("addr")),
        Some(&Value::Number(30.0))
    );
    assert_eq!(
        result.formula_value(&data, CellAddr::parse_a1("F1").expect("addr")),
        Some(&Value::Number(12.0))
    );
    assert_eq!(
        result.formula_value(&data, CellAddr::parse_a1("F2").expect("addr")),
        Some(&Value::Number(28.0))
    );
    assert_eq!(
        result.formula_value(&summary, CellAddr::parse_a1("A1").expect("addr")),
        Some(&Value::Number(10.5))
    );
    let _ = DefinedNameScope::Workbook;
}

#[test]
fn workbook_cycles_return_ref_errors_with_diagnostics_and_no_stack_overflow() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=B1+1");
    fixture.set_formula("Sheet1", "B1", "=A1+1");
    fixture.set_formula("Sheet1", "C1", "=C1+1");
    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let result = evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits)
        .expect("cycle evaluation returns values");
    let sheet = fixture.sheet_id("Sheet1");
    for cell in ["A1", "B1", "C1"] {
        assert_eq!(
            result.formula_value(&sheet, CellAddr::parse_a1(cell).expect("addr")),
            Some(&Value::Error(ExcelError::Ref)),
            "cycle cell {cell}"
        );
    }
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DIAG_CYCLE)
    );
}

#[test]
fn workbook_overlays_change_dependents_without_mutating_workbook_and_re_evaluate_deterministically()
{
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_formula("Sheet1", "B1", "=A1*10");
    fixture.set_formula("Sheet1", "C1", "=B1+1");
    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let sheet = fixture.sheet_id("Sheet1");
    let addr_a1 = CellAddr::parse_a1("A1").expect("addr");
    let mut evaluator = WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    evaluator.set_overlay(sheet.clone(), addr_a1, Value::Number(5.0));
    assert!(evaluator.has_overlays());
    let overlaid = evaluator.evaluate_all().expect("overlay eval");
    assert_eq!(
        overlaid.formula_value(&sheet, CellAddr::parse_a1("C1").expect("addr")),
        Some(&Value::Number(51.0))
    );
    evaluator.clear_overlays();
    let base = evaluator.evaluate_all().expect("base eval");
    assert_eq!(
        base.formula_value(&sheet, CellAddr::parse_a1("C1").expect("addr")),
        Some(&Value::Number(11.0))
    );
    assert_eq!(
        fixture
            .workbook
            .sheet(&sheet)
            .and_then(|sheet| sheet.cell(addr_a1))
            .and_then(|cell| cell.value()),
        Some(&CellValue::Number(1.0))
    );
}

#[test]
fn workbook_evaluation_reports_unknown_functions_and_opaque_formulas_without_panicking() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=UNKNOWN_FN(1)");
    fixture.set_formula("Sheet1", "A2", "=SUM(");
    fixture.set_formula("Sheet1", "A3", "=ABS()");
    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let result = evaluate_workbook(&fixture.workbook, &registry, &mut env, &limits).expect("eval");
    let sheet = fixture.sheet_id("Sheet1");
    assert_eq!(
        result.formula_value(&sheet, CellAddr::parse_a1("A1").expect("addr")),
        Some(&Value::Error(ExcelError::Name))
    );
    assert_eq!(
        result.formula_value(&sheet, CellAddr::parse_a1("A2").expect("addr")),
        Some(&Value::Error(ExcelError::Value))
    );
    assert_eq!(
        result.formula_value(&sheet, CellAddr::parse_a1("A3").expect("addr")),
        Some(&Value::Error(ExcelError::Value))
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_FUNCTION_UNKNOWN)
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_FUNCTION_ARITY)
    );
}

#[test]
fn whole_column_sum_is_sparse_and_large_array_materialization_is_bounded() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A1000000", 2.0);
    fixture.set_formula("Sheet1", "B1", "=SUM(A:A)");
    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default().with_max_array_cells(10);
    let sheet = fixture.sheet_id("Sheet1");
    let result = WorkbookEvaluator::new(&fixture.workbook, &registry, &mut env, &limits)
        .evaluate_cell(&sheet, CellAddr::parse_a1("B1").expect("addr"))
        .expect("sparse whole-column sum");
    assert_eq!(result.value, Value::Number(3.0));

    let mut env2 = MockEnvironment::default();
    let error = fixture
        .eval_with("Sheet1", "=A:A", &mut env2, &limits, &registry)
        .expect_err("whole column materialization exceeds array limit");
    assert!(matches!(
        error,
        teburu_calc::EvalError::ArrayLimitExceeded { .. }
    ));
}

#[test]
fn evaluate_ast_convenience_and_formula_ast_round_trip() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 4.0);
    let sheet = fixture.sheet_id("Sheet1");
    let parsed = parse_formula("=A1+6").expect("parse");
    let registry = FunctionRegistry::with_builtins();
    let mut env = MockEnvironment::default();
    let limits = Limits::default();
    let result = evaluate_formula_ast(
        &fixture.workbook,
        &registry,
        &mut env,
        &limits,
        &sheet,
        None,
        "=A1+6",
        parsed.expr(),
    )
    .expect("ast eval");
    assert_eq!(result.value, Value::Number(10.0));

    let expr = Expr::new(ExprKind::Number(8.0), Span::new(0, 1));
    let mut evaluator = Evaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    let result = evaluator
        .evaluate_ast(&sheet, None, "8", &expr)
        .expect("ast eval");
    assert_eq!(result.value, Value::Number(8.0));

    let direct = evaluate_formula(
        &fixture.workbook,
        &registry,
        &mut env,
        &limits,
        &sheet,
        "=A1*2",
    )
    .expect("direct");
    assert_eq!(direct.value, Value::Number(8.0));
}

#[test]
fn malformed_hand_built_ir_returns_values_or_errors_without_panicking() {
    let fixture = Fixture::new(&["Sheet1"]);
    let sheet_id = fixture.sheet_id("Sheet1");
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();

    let build = |root: BoundExpr| BoundFormula {
        raw: "=malformed".to_owned(),
        sheet_id: sheet_id.clone(),
        sheet_name: "Sheet1".to_owned(),
        anchor: Some(CellAddr::parse_a1("A1").expect("addr")),
        context: FormulaContext::DynamicArray,
        array_formula_range: None,
        spill_range: None,
        uses_implicit_intersection: false,
        uses_spill: false,
        root,
    };

    let ragged = build(BoundExpr::new(
        BoundExprKind::Array(BoundArray {
            rows: vec![
                vec![BoundExpr::new(BoundExprKind::Number(1.0), Span::new(0, 1))],
                vec![
                    BoundExpr::new(BoundExprKind::Number(2.0), Span::new(0, 1)),
                    BoundExpr::new(BoundExprKind::Number(3.0), Span::new(0, 1)),
                ],
            ],
        }),
        Span::new(0, 10),
    ));
    let empty_array = build(BoundExpr::new(
        BoundExprKind::Array(BoundArray { rows: Vec::new() }),
        Span::new(0, 1),
    ));
    let non_finite = build(BoundExpr::new(
        BoundExprKind::Number(f64::NAN),
        Span::new(0, 1),
    ));
    let unknown_local = build(BoundExpr::new(
        BoundExprKind::LocalRef(teburu_calc::ir::LocalRef {
            id: 999,
            name: "missing".to_owned(),
        }),
        Span::new(0, 1),
    ));
    let invalid_spill = build(BoundExpr::new(
        BoundExprKind::Spill {
            operand: Box::new(BoundExpr::new(BoundExprKind::Number(1.0), Span::new(0, 1))),
            anchor: None,
            valid: false,
            reason: Some("not a cell".to_owned()),
        },
        Span::new(0, 1),
    ));

    let mut evaluator = Evaluator::new(&fixture.workbook, &registry, &mut env, &limits);
    assert_eq!(
        evaluator.evaluate_bound(&ragged).expect("eval").value,
        Value::Error(ExcelError::Value)
    );
    assert_eq!(
        evaluator.evaluate_bound(&empty_array).expect("eval").value,
        Value::Error(ExcelError::Calc)
    );
    assert_eq!(
        evaluator.evaluate_bound(&non_finite).expect("eval").value,
        Value::Error(ExcelError::Num)
    );
    assert_eq!(
        evaluator
            .evaluate_bound(&unknown_local)
            .expect("eval")
            .value,
        Value::Error(ExcelError::Name)
    );
    assert_eq!(
        evaluator
            .evaluate_bound(&invalid_spill)
            .expect("eval")
            .value,
        Value::Error(ExcelError::Ref)
    );
}

#[test]
fn deterministic_pseudo_fuzz_evaluator_never_panics_and_respects_resource_limits() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.set_number("Sheet1", "A1", 2.0);
    fixture.set_number("Sheet1", "A2", 3.0);
    fixture.set_text("Sheet1", "A3", "text");
    fixture.set_formula("Sheet1", "B1", "=A1+A2");
    fixture.set_formula("Sheet2", "A1", "=Sheet1!B1*2");
    let registry = FunctionRegistry::with_builtins();
    let sheet = fixture.sheet_id("Sheet1");
    let limits = Limits::default()
        .with_max_eval_steps(500)
        .with_max_array_cells(64)
        .with_max_formula_depth(32);
    let mut environment = MockEnvironment::default().with_seed(0xDEAD_BEEF);

    let atoms = [
        "1",
        "2",
        "0",
        "-3",
        "1.5",
        "\"a\"",
        "\"2\"",
        "TRUE",
        "FALSE",
        "A1",
        "A2",
        "A3",
        "#DIV/0!",
        "#N/A",
        "{}",
        "{1,2}",
        "{1,2;3,4}",
        "B1",
        "Sheet2!A1",
        "MissingName",
    ];
    let functions = [
        "SUM",
        "PRODUCT",
        "ABS",
        "ROUND",
        "MOD",
        "IF",
        "AND",
        "OR",
        "NOT",
        "ISERROR",
        "TYPE",
        "LEFT",
        "LEN",
        "FIND",
        "DATE",
        "YEAR",
        "CHOOSE",
        "INDEX",
        "MATCH",
        "VLOOKUP",
        "LET",
        "LAMBDA",
        "MAP",
        "NO_SUCH_FN",
        "CONCAT",
        "VALUE",
    ];
    let operators = ["+", "-", "*", "/", "^", "&", "=", "<>", "<", ">="];
    let mut state: u64 = 0xC0FF_EE00_D15E_A5E5;
    let mut next = || {
        state = state
            .wrapping_mul(2_862_933_555_777_941_757)
            .wrapping_add(3_037_000_493);
        state >> 16
    };
    for case in 0..160 {
        let atom = atoms[(next() as usize) % atoms.len()];
        let formula = match case % 5 {
            0 => format!("={atom}+{}", (next() % 7) as i64 - 3),
            1 => format!(
                "={}({atom})",
                functions[(next() as usize) % functions.len()]
            ),
            2 => format!(
                "={atom}{}{atom}",
                operators[(next() as usize) % operators.len()]
            ),
            3 => format!(
                "={}({}, {atom})",
                functions[(next() as usize) % functions.len()],
                (next() % 5) as i64
            ),
            _ => format!("=IF({atom},SUM({atom}),{atom})"),
        };
        let result = evaluate_formula(
            &fixture.workbook,
            &registry,
            &mut environment,
            &limits,
            &sheet,
            &formula,
        );
        match case % 2 {
            0 => {
                let _ = result.expect("formula evaluation returns a result");
            }
            _ => match result {
                Ok(evaluation) => {
                    let _ = evaluation.value;
                }
                Err(error) => {
                    let _ = error.code();
                }
            },
        }
    }

    // A guaranteed fuel exhaustion under a tiny budget.
    let tiny = Limits::default().with_max_eval_steps(1);
    let mut env = MockEnvironment::default();
    let result = evaluate_formula(
        &fixture.workbook,
        &registry,
        &mut env,
        &tiny,
        &sheet,
        "=1+2",
    );
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::FuelExhausted { limit: 1 })
    ));
}

#[test]
fn library_registers_all_pilot_names_with_metadata_and_without_duplicates() {
    let registry = FunctionRegistry::with_builtins();
    let expected = [
        "IF",
        "IFERROR",
        "IFNA",
        "AND",
        "OR",
        "NOT",
        "XOR",
        "IFS",
        "SWITCH",
        "ISBLANK",
        "ISERROR",
        "ISERR",
        "ISNA",
        "ISNUMBER",
        "ISTEXT",
        "ISLOGICAL",
        "ISREF",
        "ISFORMULA",
        "TYPE",
        "ERROR.TYPE",
        "NA",
        "N",
        "TRUE",
        "FALSE",
        "SUM",
        "PRODUCT",
        "ABS",
        "SIGN",
        "INT",
        "TRUNC",
        "MOD",
        "ROUND",
        "ROUNDUP",
        "ROUNDDOWN",
        "MIN",
        "MAX",
        "SUMPRODUCT",
        "SUMIF",
        "SUMIFS",
        "ROW",
        "ROWS",
        "COLUMN",
        "COLUMNS",
        "PI",
        "LEN",
        "LEFT",
        "RIGHT",
        "MID",
        "FIND",
        "SEARCH",
        "SUBSTITUTE",
        "REPLACE",
        "TRIM",
        "LOWER",
        "UPPER",
        "PROPER",
        "CONCAT",
        "CONCATENATE",
        "TEXTJOIN",
        "VALUE",
        "EXACT",
        "DATE",
        "YEAR",
        "MONTH",
        "DAY",
        "TODAY",
        "NOW",
        "EDATE",
        "EOMONTH",
        "CHOOSE",
        "INDEX",
        "MATCH",
        "XLOOKUP",
        "VLOOKUP",
        "HLOOKUP",
        "LOOKUP",
        "ISOMITTED",
        "MAP",
        "REDUCE",
        "SCAN",
        "BYROW",
        "BYCOL",
        "MAKEARRAY",
    ];
    for name in expected {
        assert!(
            registry.contains(name),
            "pilot function {name} must be registered"
        );
        assert!(
            teburu_calc::is_known_builtin_function(name) || matches!(name, "CONCATENATE"),
            "binder should recognize {name}"
        );
    }
    // Registering the builtins twice into one registry must fail deterministically.
    let mut target = FunctionRegistry::new();
    register_builtin_functions(&mut target).expect("first register");
    let error = register_builtin_functions(&mut target).expect_err("second register");
    assert!(matches!(error, RegistryError::DuplicateFunction { .. }));
    // Workbook fixture smoke check to keep Sheet imports exercised.
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.workbook.sheets().len(), 1);
}

#[test]
fn installed_workbook_without_sheets_evaluates_safely_through_evaluator_construction() {
    let workbook = Workbook::new(WorkbookId::derive(&[b"empty-workbook"]));
    let registry = FunctionRegistry::with_builtins();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let evaluator = Evaluator::new(&workbook, &registry, &mut env, &limits);
    assert!(!format!("{evaluator:?}").is_empty());
    let sheet_id = SheetId::derive(&[b"missing"]);
    let mut evaluator = evaluator;
    let result = evaluator.evaluate_cell(&sheet_id, CellAddr::parse_a1("A1").expect("addr"));
    assert_eq!(result.expect("blank missing cell").value, Value::Empty);
}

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
    let registry = FunctionRegistry::with_builtins();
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
    let registry = FunctionRegistry::with_builtins();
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
    let registry = FunctionRegistry::with_builtins();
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
    let registry = FunctionRegistry::with_builtins();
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
    let registry = FunctionRegistry::with_builtins();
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
fn failed_index_builds_exhaust_only_the_index_budget() {
    let mut f = Fixture::new(&["S"]);
    f.set_number("S", "A1", 1.);
    f.set_value("S", "A32", CellValue::Error(ExcelError::Div0));
    f.set_number("S", "B1", 1.);
    for row in 1..=4 {
        f.set_formula("S", &format!("C{row}"), "=XMATCH(1,A1:A32)");
    }
    f.set_formula("S", "C5", "=XMATCH(1,B1:B32)");
    let registry = FunctionRegistry::with_builtins();
    // Four attempts each check 32 cells and read 32 keys before failing.
    for (steps, builds) in [(256, 0), (320, 1)] {
        let limits = Limits::default().with_max_eval_steps(steps);
        let mut env = MockEnvironment::default();
        let (result, p) = WorkbookEvaluator::new(&f.workbook, &registry, &mut env, &limits)
            .evaluate_profiled(&|| 0.)
            .unwrap();
        assert_eq!(p.lookup_builds, builds);
        for row in 1..=5 {
            assert_eq!(
                result.cell_value(&f.sheet_id("S"), CellAddr::new(row, 3).unwrap()),
                Some(&Value::Number(1.))
            );
        }
    }
}
