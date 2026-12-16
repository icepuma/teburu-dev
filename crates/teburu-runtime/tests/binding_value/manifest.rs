use super::*;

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
