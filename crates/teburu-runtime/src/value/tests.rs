use super::*;

#[test]
fn matrix_constructors_validate_shape() {
    assert_eq!(
        Matrix::new(0, 1, Vec::<i32>::new()),
        Err(ConversionError::EmptyMatrix)
    );
    assert_eq!(
        Matrix::new(2, 2, vec![1, 2, 3]),
        Err(ConversionError::MatrixShape {
            rows: 2,
            cols: 2,
            values: 3
        })
    );
    assert_eq!(
        Matrix::from_rows(vec![vec![1, 2], vec![3]]),
        Err(ConversionError::RaggedMatrix {
            row: 2,
            expected: 2,
            actual: 1
        })
    );
    let matrix = Matrix::from_rows(vec![vec![1, 2], vec![3, 4]]).expect("matrix");
    assert_eq!(matrix.rows(), 2);
    assert_eq!(matrix.cols(), 2);
    assert_eq!(matrix.get(1, 0), Some(&3));
    assert_eq!(matrix.to_rows(), vec![vec![1, 2], vec![3, 4]]);
    assert_eq!(Matrix::single(7).values(), &[7]);
}

#[test]
fn input_constructors_and_kinds() {
    assert_eq!(
        InputValue::number(1.5).expect("finite"),
        InputValue::Number(1.5)
    );
    assert_eq!(
        InputValue::number(f64::NAN),
        Err(ConversionError::NonFiniteNumber)
    );
    assert_eq!(InputValue::from(3i64).kind_name(), "integer");
    assert_eq!(InputValue::from("hi").kind_name(), "text");
    assert_eq!(InputValue::from(true).kind_name(), "bool");
    assert_eq!(InputValue::empty().kind_name(), "empty");
    assert_eq!(
        InputValue::error(ExcelError::Na).as_error(),
        Some(ExcelError::Na)
    );
    let date = CivilDate::new(2024, 1, 2).expect("date");
    assert_eq!(InputValue::from(date).kind_name(), "date");
}

#[test]
fn input_size_estimate_covers_nested_values() {
    assert!(input_value_size_bytes(&InputValue::Text("hello".repeat(10))) > 50);
    let form = InputValue::Form(BTreeMap::from([(
        String::from("field"),
        InputValue::Blob(BlobValue::new("f.bin", vec![1, 2, 3, 4])),
    )]));
    assert!(input_value_size_bytes(&form) > 4);
}
