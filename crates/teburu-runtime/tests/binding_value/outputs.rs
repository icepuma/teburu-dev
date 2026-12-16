use super::*;

#[test]
fn output_value_preserves_excel_errors_as_data() {
    let system = DateSystem::Date1900;
    let constraints = BindingConstraints::new();
    let out = convert_cell_to_output_scalar(
        &CellValue::Error(ExcelError::Div0),
        &BindingType::Number,
        &constraints,
        system,
    )
    .expect("error is data, not API failure");
    assert_eq!(out, OutputValue::Error(ExcelError::Div0));
    assert!(out.is_error());
    assert_eq!(out.as_error(), Some(ExcelError::Div0));

    let raw = OutputValue::Matrix(
        Matrix::from_rows(vec![
            vec![OutputValue::Number(1.0), OutputValue::Error(ExcelError::Na)],
            vec![OutputValue::Number(3.0), OutputValue::Number(4.0)],
        ])
        .expect("matrix"),
    );
    let converted = convert_output_value(
        raw,
        &BindingType::matrix(BindingType::Number),
        &BindingShape::matrix_of(2, 2),
        &constraints,
        2,
        2,
        system,
    )
    .expect("matrix output");
    let OutputValue::Matrix(matrix) = converted else {
        panic!("expected matrix");
    };
    assert_eq!(matrix.get(0, 1), Some(&OutputValue::Error(ExcelError::Na)));
}

#[test]
fn output_conversion_type_and_shape_errors() {
    let system = DateSystem::Date1900;
    let constraints = BindingConstraints::new();
    assert!(matches!(
        convert_cell_to_output_scalar(
            &CellValue::Text("hello".to_owned()),
            &BindingType::Number,
            &constraints,
            system,
        ),
        Err(ConversionError::TypeMismatch { .. })
    ));
    let scalar_shape = BindingShape::Scalar;
    assert!(matches!(
        convert_output_value(
            OutputValue::Matrix(Matrix::single(OutputValue::Number(1.0))),
            &BindingType::Number,
            &scalar_shape,
            &constraints,
            1,
            1,
            system,
        ),
        Err(ConversionError::ShapeMismatch { .. })
    ));
    let matrix_shape = BindingShape::matrix();
    assert_eq!(
        convert_output_value(
            OutputValue::Number(5.0),
            &BindingType::Number,
            &matrix_shape,
            &constraints,
            1,
            1,
            system,
        )
        .expect("single cell matrix wraps scalar"),
        OutputValue::Matrix(Matrix::single(OutputValue::Number(5.0)))
    );
    assert!(matches!(
        convert_output_value(
            OutputValue::Number(5.0),
            &BindingType::Number,
            &matrix_shape,
            &constraints,
            2,
            1,
            system,
        ),
        Err(ConversionError::ShapeMismatch { .. })
    ));
    let constraints_max = BindingConstraints::new().with_max(3.0);
    assert!(matches!(
        convert_cell_to_output_scalar(
            &CellValue::Number(4.0),
            &BindingType::Number,
            &constraints_max,
            system,
        ),
        Err(ConversionError::ConstraintViolation { rule: "max", .. })
    ));
}

#[test]
fn input_form_and_blob_rejected_for_cell_targets() {
    let system = DateSystem::Date1900;
    let shape = BindingShape::Scalar;
    let constraints = BindingConstraints::new();
    let form = InputValue::Form(BTreeMap::from([(
        "name".to_owned(),
        InputValue::Text("Ada".to_owned()),
    )]));
    assert!(matches!(
        input_cells(&form, &BindingType::Any, &shape, &constraints, 1, 1, system),
        Err(ConversionError::ShapeMismatch { .. })
    ));
    let blob = InputValue::Blob(
        BlobValue::new("a.bin", vec![1, 2, 3]).with_media_type("application/octet-stream"),
    );
    assert!(matches!(
        input_cells(&blob, &BindingType::Any, &shape, &constraints, 1, 1, system),
        Err(ConversionError::ShapeMismatch { .. })
    ));
    assert_eq!(blob.kind_name(), "blob");
}

#[test]
fn constraints_validation_and_allowed_values() {
    assert!(
        BindingConstraints::new()
            .with_min(2.0)
            .with_max(1.0)
            .validate()
            .is_err()
    );
    assert!(
        BindingConstraints::new()
            .with_min_length(5)
            .with_max_length(2)
            .validate()
            .is_err()
    );
    assert!(
        BindingConstraints::new()
            .with_allowed_values([""])
            .validate()
            .is_err()
    );
    let constraints = BindingConstraints::new()
        .with_min_length(2)
        .with_max_length(5)
        .with_allowed_values(["red", "blue"]);
    let system = DateSystem::Date1900;
    let shape = BindingShape::Scalar;
    assert!(
        validate_input_value(
            &InputValue::text("red"),
            &BindingType::Text,
            &shape,
            &constraints,
            system,
        )
        .is_ok()
    );
    assert!(
        validate_input_value(
            &InputValue::text("r"),
            &BindingType::Text,
            &shape,
            &constraints,
            system,
        )
        .is_err()
    );
    assert!(
        validate_input_value(
            &InputValue::text("green"),
            &BindingType::Text,
            &shape,
            &constraints,
            system,
        )
        .is_err()
    );
}

#[test]
fn resolve_target_whole_columns_and_worksheet_kind_rejected() {
    let workbook = TestWorkbook::new("unbounded")
        .build_document()
        .workbook()
        .clone();
    let error = resolve_target(
        &workbook,
        &BindingTarget::range("Sheet1", "A:B").expect("range"),
    )
    .expect_err("unbounded");
    assert!(matches!(
        error,
        TargetResolutionError::UnboundedRange { .. }
    ));
    let manifest = BindingManifest::new().with_input(InputBinding::new(
        "sheet_range",
        BindingTarget::range("Sheet1", "A:B").expect("range"),
        BindingType::matrix(BindingType::Number),
    ));
    let diagnostics = validate_manifest(&manifest, &workbook);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == codes::BIND_INVALID_SHAPE)
    );
}

#[test]
fn manifest_version_validation_and_workbook_date_system_validation() {
    let workbook = TestWorkbook::new("version")
        .date_system(DateSystem::Date1904)
        .defined_name("Rate", "=Sheet1!$A$1")
        .build_document()
        .workbook()
        .clone();
    let mut manifest = BindingManifest::new().with_input(
        InputBinding::new(
            "RateInput",
            BindingTarget::defined_name("Rate"),
            BindingType::Date,
        )
        .with_default(InputValue::Date(date(1904, 1, 1))),
    );
    assert!(validate_manifest(&manifest, &workbook).is_empty());
    manifest.version = 999;
    let diagnostics = validate_manifest(&manifest, &workbook);
    assert!(diagnostics.iter().any(|d| d.code == codes::BIND_VERSION));
    let _ = addr("A1");
}
