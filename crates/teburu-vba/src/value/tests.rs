use super::*;

#[test]
fn bankers_rounding_expressions() {
    assert_eq!(Value::Double(2.5).to_rounded_i64(0, 10).expect("round"), 2);
    assert_eq!(Value::Double(3.5).to_rounded_i64(0, 10).expect("round"), 4);
    assert_eq!(
        Value::Double(-2.5).to_rounded_i64(-10, 10).expect("round"),
        -2
    );
    assert!(matches!(
        Value::Double(32767.6).coerce_to(&VbaType::Integer),
        Err(ValueError { number: 6, .. })
    ));
    assert_eq!(
        Value::Double(2.5)
            .coerce_to(&VbaType::Integer)
            .expect("coerce"),
        Value::Integer(2)
    );
    assert_eq!(
        Value::Bool(true).coerce_to(&VbaType::Long).expect("coerce"),
        Value::Long(-1)
    );
}

#[test]
fn decimal_parse_and_format() {
    assert_eq!(
        Decimal::parse("12.3400").expect("parse").to_plain_string(),
        "12.34"
    );
    assert_eq!(
        Decimal::parse("-0.005").expect("parse").to_plain_string(),
        "-0.005"
    );
    assert_eq!(
        Decimal::parse("1.5e2").expect("parse").to_plain_string(),
        "150"
    );
    assert_eq!(Decimal::new(1234, 2).to_f64(), 12.34);
}

#[test]
fn array_redim_preserve_2d_last_dimension() {
    let mut array = VbaArray::new(
        vec![
            ArrayDim { lower: 0, upper: 1 },
            ArrayDim { lower: 0, upper: 1 },
        ],
        VbaType::Long,
    )
    .expect("array");
    array.set(&[1, 1], Value::Long(42)).expect("set element");
    array
        .redim(
            vec![
                ArrayDim { lower: 0, upper: 1 },
                ArrayDim { lower: 0, upper: 3 },
            ],
            true,
            false,
        )
        .expect("redim preserve");
    assert_eq!(array.get(&[1, 1]).expect("get"), Value::Long(42));
    assert_eq!(array.get(&[1, 3]).expect("get"), Value::Long(0));
    assert!(
        array
            .redim(
                vec![
                    ArrayDim { lower: 0, upper: 2 },
                    ArrayDim { lower: 0, upper: 3 },
                ],
                true,
                false,
            )
            .is_err()
    );
}

#[test]
fn like_wildcards_and_option_compare() {
    let matched = Value::String("Hello42".to_string())
        .binary(
            &BinaryOp::Like,
            &Value::String("H?llo##".to_string()),
            OptionCompare::Binary,
        )
        .expect("like");
    assert_eq!(matched, Value::Bool(true));
    let class = Value::String("abc".to_string())
        .binary(
            &BinaryOp::Like,
            &Value::String("[a-c][a-c][!x-z]".to_string()),
            OptionCompare::Binary,
        )
        .expect("class");
    assert_eq!(class, Value::Bool(true));
    let text = Value::String("ABC".to_string())
        .binary(
            &BinaryOp::Like,
            &Value::String("abc".to_string()),
            OptionCompare::Text,
        )
        .expect("text like");
    assert_eq!(text, Value::Bool(true));
    let invalid = Value::String("a".to_string()).binary(
        &BinaryOp::Like,
        &Value::String("[a".to_string()),
        OptionCompare::Binary,
    );
    assert!(matches!(invalid, Err(ValueError { number: 93, .. })));
}

#[test]
fn null_three_valued_logic_and_arithmetic() {
    let truth = Value::Null
        .binary(&BinaryOp::Or, &Value::Bool(true), OptionCompare::Binary)
        .expect("or");
    assert_eq!(truth, Value::Bool(true));
    let and = Value::Null
        .binary(&BinaryOp::And, &Value::Bool(false), OptionCompare::Binary)
        .expect("and");
    assert_eq!(and, Value::Bool(false));
    let arith = Value::Null
        .binary(&BinaryOp::Add, &Value::Long(1), OptionCompare::Binary)
        .expect("add");
    assert_eq!(arith, Value::Null);
    let concat = Value::String("a".to_string())
        .binary(&BinaryOp::Concat, &Value::Null, OptionCompare::Binary)
        .expect("concat");
    assert_eq!(concat, Value::String("a".to_string()));
}

#[test]
fn integer_overflow_and_division_semantics() {
    let overflow =
        Value::Integer(32767).binary(&BinaryOp::Add, &Value::Integer(1), OptionCompare::Binary);
    assert!(matches!(overflow, Err(ValueError { number: 6, .. })));
    let div = Value::Long(7)
        .binary(&BinaryOp::IntDiv, &Value::Long(2), OptionCompare::Binary)
        .expect("intdiv");
    assert_eq!(div, Value::Long(3));
    let modulo = Value::Long(-7)
        .binary(&BinaryOp::Mod, &Value::Long(2), OptionCompare::Binary)
        .expect("mod");
    assert_eq!(modulo, Value::Long(-1));
    let zero = Value::Long(1).binary(&BinaryOp::Div, &Value::Long(0), OptionCompare::Binary);
    assert!(matches!(zero, Err(ValueError { number: 11, .. })));
}
