use super::*;

#[test]
fn input_scalar_conversions_and_constraints() {
    let system = DateSystem::Date1900;
    let scalar = BindingShape::Scalar;
    let none = BindingConstraints::new();
    assert_eq!(
        input_cells(
            &InputValue::number(1.5).expect("finite"),
            &BindingType::Number,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Ok(vec![CellValue::Number(1.5)])
    );
    assert_eq!(
        input_cells(
            &InputValue::Integer(7),
            &BindingType::Number,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Ok(vec![CellValue::Number(7.0)])
    );
    assert_eq!(
        input_cells(
            &InputValue::boolean(true),
            &BindingType::Bool,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Ok(vec![CellValue::Bool(true)])
    );
    assert_eq!(
        input_cells(
            &InputValue::text("abc"),
            &BindingType::Text,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Ok(vec![CellValue::Text("abc".to_owned())])
    );
    assert_eq!(
        input_cells(
            &InputValue::empty(),
            &BindingType::Number,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Ok(vec![CellValue::Empty])
    );
    assert!(matches!(
        input_cells(
            &InputValue::text("1"),
            &BindingType::Number,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Err(ConversionError::TypeMismatch { .. })
    ));
    assert!(matches!(
        input_cells(
            &InputValue::Number(f64::NAN),
            &BindingType::Number,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Err(ConversionError::NonFiniteNumber)
    ));
    assert!(matches!(
        input_cells(
            &InputValue::error(ExcelError::Na),
            &BindingType::Number,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Err(ConversionError::TypeMismatch { .. })
    ));
    assert_eq!(
        input_cells(
            &InputValue::error(ExcelError::Na),
            &BindingType::Any,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Ok(vec![CellValue::Error(ExcelError::Na)])
    );

    let constraints = BindingConstraints::new().with_min(1.0).with_max(10.0);
    assert!(matches!(
        input_cells(
            &InputValue::number(0.5).expect("finite"),
            &BindingType::Number,
            &scalar,
            &constraints,
            1,
            1,
            system
        ),
        Err(ConversionError::ConstraintViolation { rule: "min", .. })
    ));
    assert!(matches!(
        input_cells(
            &InputValue::number(11.0).expect("finite"),
            &BindingType::Number,
            &scalar,
            &constraints,
            1,
            1,
            system
        ),
        Err(ConversionError::ConstraintViolation { rule: "max", .. })
    ));
    assert!(matches!(
        input_cells(
            &InputValue::number(1.5).expect("finite"),
            &BindingType::Integer,
            &scalar,
            &none,
            1,
            1,
            system
        ),
        Err(ConversionError::NotAnInteger { .. })
    ));
}

#[test]
fn integer_conversion_strictness() {
    let system = DateSystem::Date1900;
    let shape = BindingShape::Scalar;
    let constraints = BindingConstraints::new();
    assert_eq!(
        input_cells(
            &InputValue::number(42.0).expect("finite"),
            &BindingType::Integer,
            &shape,
            &constraints,
            1,
            1,
            system
        ),
        Ok(vec![CellValue::Number(42.0)])
    );
    assert!(matches!(
        input_cells(
            &InputValue::number(42.5).expect("finite"),
            &BindingType::Integer,
            &shape,
            &constraints,
            1,
            1,
            system
        ),
        Err(ConversionError::NotAnInteger { .. })
    ));
    assert!(matches!(
        input_cells(
            &InputValue::Integer(i64::MAX),
            &BindingType::Integer,
            &shape,
            &constraints,
            1,
            1,
            system
        ),
        Err(ConversionError::IntegerOutOfRange { .. })
    ));
    let out = convert_cell_to_output_scalar(
        &CellValue::Number(42.0),
        &BindingType::Integer,
        &constraints,
        system,
    )
    .expect("integer output");
    assert_eq!(out, OutputValue::Integer(42));
    assert!(matches!(
        convert_cell_to_output_scalar(
            &CellValue::Number(42.5),
            &BindingType::Integer,
            &constraints,
            system,
        ),
        Err(ConversionError::NotAnInteger { .. })
    ));
}

#[test]
fn date_conversions_1900_and_1904_systems() {
    let shape = BindingShape::Scalar;
    let constraints = BindingConstraints::new();
    let d = date(2000, 1, 1);
    let serial_1900 = input_cells(
        &InputValue::Date(d),
        &BindingType::Date,
        &shape,
        &constraints,
        1,
        1,
        DateSystem::Date1900,
    )
    .expect("1900 serial");
    assert_eq!(serial_1900, vec![CellValue::Number(36_526.0)]);
    let serial_1904 = input_cells(
        &InputValue::Date(d),
        &BindingType::Date,
        &shape,
        &constraints,
        1,
        1,
        DateSystem::Date1904,
    )
    .expect("1904 serial");
    assert_eq!(serial_1904, vec![CellValue::Number(35_064.0)]);

    let decoded_1900 = convert_cell_to_output_scalar(
        &CellValue::Number(36_526.0),
        &BindingType::Date,
        &constraints,
        DateSystem::Date1900,
    )
    .expect("1900 date");
    assert_eq!(decoded_1900, OutputValue::Date(d));
    let decoded_1904 = convert_cell_to_output_scalar(
        &CellValue::Number(35_064.0),
        &BindingType::Date,
        &constraints,
        DateSystem::Date1904,
    )
    .expect("1904 date");
    assert_eq!(decoded_1904, OutputValue::Date(d));

    let dt = InputValue::DateTime(d, time(12, 30, 0));
    let serial_dt = input_cells(
        &dt,
        &BindingType::Date,
        &shape,
        &constraints,
        1,
        1,
        DateSystem::Date1900,
    )
    .expect("date time serial");
    let CellValue::Number(serial) = serial_dt[0] else {
        panic!("expected numeric serial");
    };
    assert!((serial.fract() - (12.5 / 24.0)).abs() < 1e-6);
    let decoded_dt = convert_cell_to_output_scalar(
        &CellValue::Number(serial),
        &BindingType::Date,
        &constraints,
        DateSystem::Date1900,
    )
    .expect("date time output");
    assert!(matches!(decoded_dt, OutputValue::DateTime(..)));
}

#[test]
fn date_serial_60_leap_day_and_before_epoch_errors() {
    let shape = BindingShape::Scalar;
    let constraints = BindingConstraints::new();
    let error = convert_cell_to_output_scalar(
        &CellValue::Number(60.0),
        &BindingType::Date,
        &constraints,
        DateSystem::Date1900,
    )
    .expect_err("serial 60 is fake leap day");
    assert_eq!(error, ConversionError::Date(DateError::Excel1900LeapDay));

    let before_epoch_1904 = input_cells(
        &InputValue::Date(date(1903, 12, 31)),
        &BindingType::Date,
        &shape,
        &constraints,
        1,
        1,
        DateSystem::Date1904,
    )
    .expect_err("before 1904 epoch");
    assert_eq!(
        before_epoch_1904,
        ConversionError::Date(DateError::BeforeEpoch)
    );
    // 1904-02-29 is serial 59 in the 1904 system (a real leap day).
    let serial = input_cells(
        &InputValue::Date(date(1904, 2, 29)),
        &BindingType::Date,
        &shape,
        &constraints,
        1,
        1,
        DateSystem::Date1904,
    )
    .expect("1904 leap day");
    assert_eq!(serial, vec![CellValue::Number(59.0)]);
}

#[test]
fn matrix_shape_and_nested_matrix_errors() {
    let system = DateSystem::Date1900;
    let shape = BindingShape::matrix();
    let constraints = BindingConstraints::new();
    let matrix = InputValue::matrix(
        2,
        2,
        vec![
            InputValue::Number(1.0),
            InputValue::Number(2.0),
            InputValue::Number(3.0),
            InputValue::Number(4.0),
        ],
    )
    .expect("matrix");
    let cells = input_cells(
        &matrix,
        &BindingType::matrix(BindingType::Number),
        &shape,
        &constraints,
        2,
        2,
        system,
    )
    .expect("matrix cells");
    assert_eq!(
        cells,
        vec![
            CellValue::Number(1.0),
            CellValue::Number(2.0),
            CellValue::Number(3.0),
            CellValue::Number(4.0),
        ]
    );
    assert!(matches!(
        input_cells(
            &matrix,
            &BindingType::matrix(BindingType::Number),
            &shape,
            &constraints,
            1,
            4,
            system,
        ),
        Err(ConversionError::ShapeMismatch { .. })
    ));
    assert!(matches!(
        input_cells(
            &InputValue::Integer(1),
            &BindingType::matrix(BindingType::Number),
            &shape,
            &constraints,
            1,
            1,
            system,
        ),
        Err(ConversionError::ShapeMismatch { .. })
    ));
    assert_eq!(
        Matrix::from_rows(vec![vec![1, 2], vec![3]]),
        Err(ConversionError::RaggedMatrix {
            row: 2,
            expected: 2,
            actual: 1
        })
    );
    assert_eq!(
        BindingShape::matrix_of(2, 2),
        BindingShape::Matrix {
            rows: Some(2),
            cols: Some(2)
        }
    );
}
