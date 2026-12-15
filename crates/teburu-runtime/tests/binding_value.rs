//! Binding manifest and typed boundary value tests.

mod common;

use common::{TestWorkbook, addr, date, time};
use std::collections::BTreeMap;
use teburu_core::date::{DateError, DateSystem};
use teburu_core::value::{CellValue, ExcelError};
use teburu_runtime::{
    BINDING_MANIFEST_VERSION, BindingConstraints, BindingManifest, BindingShape, BindingTarget,
    BindingType, BlobValue, ConversionError, InputBinding, InputValue, Matrix, OutputBinding,
    OutputValue, OverwritePolicy, RuntimeError, RuntimeOptions, TableRegionKind,
    TargetResolutionError, WorkbookRuntime, codes, convert_cell_to_output_scalar,
    convert_input_to_cells, convert_output_value, resolve_target, validate_input_value,
    validate_manifest,
};

#[test]
fn manifest_builders_and_default_shapes() {
    let manifest = BindingManifest::new();
    assert_eq!(manifest.version, BINDING_MANIFEST_VERSION);
    assert!(manifest.inputs.is_empty());

    let scalar = InputBinding::new(
        "quantity",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::Number,
    )
    .with_description("order quantity");
    assert_eq!(scalar.shape, BindingShape::Scalar);
    assert_eq!(scalar.overwrite, OverwritePolicy::RejectFormulas);
    assert_eq!(scalar.description, "order quantity");

    let matrix = OutputBinding::new(
        "grid",
        BindingTarget::range("Sheet1", "B1:C2").expect("target"),
        BindingType::matrix(BindingType::Number),
    );
    assert!(matrix.shape.is_matrix());
    assert!(matrix.value_type.is_matrix());
    assert_eq!(matrix.value_type.element_type(), &BindingType::Number);

    let manifest = manifest.with_input(scalar).with_output(matrix);
    assert_eq!(manifest.input_names(), vec!["quantity"]);
    assert_eq!(manifest.output_names(), vec!["grid"]);
    assert!(manifest.input("quantity").is_some());
    assert!(manifest.output("grid").is_some());
    assert_eq!(BindingShape::matrix_of(2, 3).fixed_dims(), Some((2, 3)));
    assert_eq!(
        OverwritePolicy::AllowFormulaOverwrite.as_str(),
        "allow_formula_overwrite"
    );
}

#[test]
fn manifest_duplicate_names_and_invalid_reserved_names() {
    let workbook = TestWorkbook::new("names")
        .build_document()
        .workbook()
        .clone();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "Quantity",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "teburu.internal",
            BindingTarget::cell("Sheet1", "A3").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "bad name!",
            BindingTarget::cell("Sheet1", "A4").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "quantity",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ));
    let diagnostics = validate_manifest(&manifest, &workbook);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == codes::BIND_DUPLICATE_NAME && d.is_error())
    );
    assert!(
        diagnostics
            .iter()
            .filter(|d| d.code == codes::BIND_INVALID_NAME && d.is_error())
            .count()
            >= 2
    );
}

#[test]
fn manifest_target_resolution_errors_and_ambiguous_defined_name() {
    let workbook = TestWorkbook::new("targets")
        .add_sheet("Sheet2")
        .defined_name_on("Sheet1", "LocalRate", "=Sheet1!$A$1")
        .defined_name_on("Sheet2", "LocalRate", "=Sheet2!$A$1")
        .build_document()
        .workbook()
        .clone();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "missing_sheet",
            BindingTarget::cell("NoSuchSheet", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "missing_name",
            BindingTarget::defined_name("NoSuchName"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "ambiguous",
            BindingTarget::defined_name("LocalRate"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "missing_table",
            BindingTarget::table_region("NoTable", TableRegionKind::All),
            BindingType::Any,
        ));
    let diagnostics = validate_manifest(&manifest, &workbook);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == codes::BIND_UNRESOLVED_TARGET)
    );
    assert!(diagnostics.iter().any(|d| d.code == codes::BIND_AMBIGUOUS));
    let err = resolve_target(&workbook, &BindingTarget::defined_name("LocalRate"))
        .expect_err("ambiguous");
    assert!(matches!(
        err,
        TargetResolutionError::AmbiguousDefinedName { count: 2, .. }
    ));
}

#[test]
fn defined_name_and_table_regions_resolve_to_rectangles() {
    let workbook = TestWorkbook::new("resolve")
        .add_sheet("Data")
        .defined_name("Rate", "=Sheet1!$B$2:$C$3")
        .defined_name_on("Data", "LocalCell", "=Data!$A$1")
        .table("Sales", "Data", "A1:B4", &["Item", "Amount"], true, true)
        .build_document()
        .workbook()
        .clone();

    let rate = resolve_target(&workbook, &BindingTarget::defined_name("Rate")).expect("name");
    assert_eq!(rate.sheet_name, "Sheet1");
    assert_eq!(rate.range.to_string(), "B2:C3");
    assert_eq!((rate.rows, rate.cols), (2, 2));

    let local = resolve_target(
        &workbook,
        &BindingTarget::defined_name_on("Data", "LocalCell").clone_target(),
    )
    .expect("local");
    assert_eq!(local.sheet_name, "Data");
    assert_eq!(local.range.to_string(), "A1");

    let all = resolve_target(
        &workbook,
        &BindingTarget::table_region("Sales", TableRegionKind::All),
    )
    .expect("all");
    assert_eq!(all.range.to_string(), "A1:B4");
    let data = resolve_target(
        &workbook,
        &BindingTarget::table_region("Sales", TableRegionKind::Data),
    )
    .expect("data");
    assert_eq!(data.range.to_string(), "A2:B3");
    let headers = resolve_target(
        &workbook,
        &BindingTarget::table_region("Sales", TableRegionKind::Headers),
    )
    .expect("headers");
    assert_eq!(headers.range.to_string(), "A1:B1");
    let totals = resolve_target(
        &workbook,
        &BindingTarget::table_region("Sales", TableRegionKind::Totals),
    )
    .expect("totals");
    assert_eq!(totals.range.to_string(), "A4:B4");
}

trait CloneTarget {
    fn clone_target(self) -> Self;
}

impl CloneTarget for BindingTarget {
    fn clone_target(self) -> Self {
        self
    }
}

#[test]
fn manifest_shape_geometry_validation() {
    let workbook = TestWorkbook::new("shape")
        .number("Sheet1", "A1", 1.0)
        .formula("Sheet1", "B1", "=A1")
        .build_document()
        .workbook()
        .clone();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "scalar_on_range",
            BindingTarget::range("Sheet1", "A1:B1").expect("range"),
            BindingType::Number,
        ))
        .with_input(
            InputBinding::new(
                "fixed_mismatch",
                BindingTarget::range("Sheet1", "A1:B1").expect("range"),
                BindingType::matrix(BindingType::Number),
            )
            .with_shape(BindingShape::matrix_of(2, 2)),
        )
        .with_input(
            InputBinding::new(
                "matrix_type_scalar_shape",
                BindingTarget::cell("Sheet1", "A1").expect("target"),
                BindingType::matrix(BindingType::Number),
            )
            .with_shape(BindingShape::Scalar),
        )
        .with_input(InputBinding::new(
            "unbounded",
            BindingTarget::range("Sheet1", "A:B").expect("range"),
            BindingType::matrix(BindingType::Number),
        ))
        .with_input(InputBinding::new(
            "nested",
            BindingTarget::range("Sheet1", "A1:B1").expect("range"),
            BindingType::matrix(BindingType::matrix(BindingType::Number)),
        ));
    let diagnostics = validate_manifest(&manifest, &workbook);
    let shape_errors: Vec<_> = diagnostics
        .iter()
        .filter(|d| d.code == codes::BIND_INVALID_SHAPE)
        .collect();
    assert!(shape_errors.len() >= 5, "got {shape_errors:?}");
}

#[test]
fn formula_protected_input_rejected_unless_overwrite_allowed() {
    let workbook = TestWorkbook::new("protection")
        .number("Sheet1", "A1", 1.0)
        .formula("Sheet1", "B1", "=A1+1")
        .build_document()
        .workbook()
        .clone();
    let protected = BindingManifest::new().with_input(InputBinding::new(
        "override",
        BindingTarget::cell("Sheet1", "B1").expect("target"),
        BindingType::Number,
    ));
    let diagnostics = validate_manifest(&protected, &workbook);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == codes::BIND_FORMULA_PROTECTED)
    );

    let allowed = BindingManifest::new().with_input(
        InputBinding::new(
            "override",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        )
        .with_overwrite_policy(OverwritePolicy::AllowFormulaOverwrite),
    );
    let diagnostics = validate_manifest(&allowed, &workbook);
    assert!(!diagnostics.iter().any(teburu_core::Diagnostic::is_error));
}

#[test]
fn overlap_and_blank_output_warnings() {
    let workbook = TestWorkbook::new("warnings")
        .number("Sheet1", "A1", 1.0)
        .build_document()
        .workbook()
        .clone();
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "a",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_input(InputBinding::new(
            "b",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "blank",
            BindingTarget::cell("Sheet1", "Z9").expect("target"),
            BindingType::Number,
        ));
    let diagnostics = validate_manifest(&manifest, &workbook);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == codes::BIND_OVERLAP && d.is_warning())
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == codes::BIND_OUTPUT_SANITY && d.is_warning())
    );
    assert!(!diagnostics.iter().any(teburu_core::Diagnostic::is_error));
}

#[test]
fn invalid_default_and_constraints_diagnostics() {
    let workbook = TestWorkbook::new("defaults")
        .build_document()
        .workbook()
        .clone();
    let manifest = BindingManifest::new()
        .with_input(
            InputBinding::new(
                "bad_default",
                BindingTarget::cell("Sheet1", "A1").expect("target"),
                BindingType::Number,
            )
            .with_default(InputValue::text("not a number")),
        )
        .with_input(
            InputBinding::new(
                "bad_constraints",
                BindingTarget::cell("Sheet1", "A2").expect("target"),
                BindingType::Number,
            )
            .with_constraints(BindingConstraints::new().with_min(10.0).with_max(1.0)),
        )
        .with_input(
            InputBinding::new(
                "good_default",
                BindingTarget::cell("Sheet1", "A3").expect("target"),
                BindingType::Integer,
            )
            .with_constraints(BindingConstraints::new().with_min(1.0).with_max(5.0))
            .with_default(InputValue::Integer(3)),
        );
    let diagnostics = validate_manifest(&manifest, &workbook);
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == codes::BIND_INVALID_DEFAULT)
    );
    assert!(
        diagnostics
            .iter()
            .any(|d| d.code == codes::BIND_INVALID_CONSTRAINTS)
    );
}

#[test]
fn runtime_construction_returns_invalid_manifest_error() {
    let document = TestWorkbook::new("bad-runtime").build_document();
    let manifest = BindingManifest::new().with_input(InputBinding::new(
        "missing",
        BindingTarget::cell("NoSheet", "A1").expect("target"),
        BindingType::Number,
    ));
    let error = WorkbookRuntime::new(document, manifest, RuntimeOptions::default())
        .expect_err("invalid manifest");
    match error {
        RuntimeError::InvalidManifest { diagnostics } => {
            assert!(
                diagnostics
                    .iter()
                    .any(|d| d.code == codes::BIND_UNRESOLVED_TARGET)
            );
        }
        other => panic!("unexpected error: {other}"),
    }
}

fn input_cells(
    value: &InputValue,
    ty: &BindingType,
    shape: &BindingShape,
    constraints: &BindingConstraints,
    rows: u32,
    cols: u32,
    system: DateSystem,
) -> Result<Vec<CellValue>, ConversionError> {
    convert_input_to_cells(value, ty, shape, constraints, rows, cols, system, 1_000_000)
}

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
