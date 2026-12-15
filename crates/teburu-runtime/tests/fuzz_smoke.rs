//! Deterministic fuzz-style smoke tests: arbitrary values, matrices, and
//! operation sequences must never panic and must be deterministic.

mod common;

use common::{TestWorkbook, addr, quote_manifest, quote_workbook, runtime, runtime_with};
use teburu_core::date::{CivilDate, DateSystem};
use teburu_core::limits::Limits;
use teburu_runtime::{
    BindingConstraints, BindingManifest, BindingShape, BindingTarget, BindingType, InputBinding,
    InputValue, LintConfig, Matrix, OutputBinding, OutputValue, RuntimeOptions, ValidationOptions,
    convert_input_to_cells, convert_output_value, validate_input_value, validate_manifest,
};

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state >> 16
}

#[test]
fn deterministic_runtime_operation_sequence_never_panics_and_repeats() {
    let run_sequence = || {
        let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
        let mut seed: u64 = 0x5eed_1234_abcd_f00d;
        let mut log: Vec<String> = Vec::new();
        for _ in 0..250 {
            let op = lcg(&mut seed) % 11;
            match op {
                0 => {
                    let value = match lcg(&mut seed) % 4 {
                        0 => InputValue::number((lcg(&mut seed) % 50) as f64).expect("finite"),
                        1 => InputValue::integer(-5),
                        2 => InputValue::text("oops"),
                        _ => InputValue::Number(f64::NAN),
                    };
                    let result = rt.set_input("quantity", value);
                    log.push(format!("{result:?}"));
                }
                1 => {
                    let value = match lcg(&mut seed) % 3 {
                        0 => InputValue::number(0.0).expect("finite"),
                        1 => InputValue::empty(),
                        _ => InputValue::boolean(true),
                    };
                    let result = rt.set_input("price", value);
                    log.push(format!("{result:?}"));
                }
                2 => {
                    let result = rt.set_inputs([
                        ("quantity", InputValue::number(7.0).expect("finite")),
                        (
                            if lcg(&mut seed).is_multiple_of(2) {
                                "price"
                            } else {
                                "missing"
                            },
                            InputValue::integer(2),
                        ),
                    ]);
                    log.push(format!("{result:?}"));
                }
                3 => {
                    let result = if lcg(&mut seed).is_multiple_of(4) {
                        rt.recalculate_with_limits(&Limits::default().with_max_eval_steps(2))
                    } else {
                        rt.recalculate()
                    };
                    log.push(format!(
                        "{:?}",
                        result.map(|summary| (
                            summary.evaluated,
                            summary.changed,
                            summary.error_cells
                        ))
                    ));
                }
                4 => {
                    let name = if lcg(&mut seed).is_multiple_of(2) {
                        "total"
                    } else {
                        "unknown"
                    };
                    log.push(format!("{:?}", rt.read_output(name)));
                    log.push(format!("{:?}", rt.output_metadata(name)));
                }
                5 => {
                    log.push(format!("{:?}", rt.read_outputs()));
                }
                6 => {
                    let report = rt.validate_with(
                        ValidationOptions::static_only().with_lints(LintConfig::recommended()),
                    );
                    log.push(format!(
                        "{:?}",
                        report.map(|report| (report.ok, report.exit_code, report.summary))
                    ));
                }
                7 => {
                    let snapshot = rt.snapshot();
                    let result = rt.set_input(
                        "quantity",
                        InputValue::number((lcg(&mut seed) % 10) as f64).expect("finite"),
                    );
                    log.push(format!("{result:?}"));
                    if lcg(&mut seed).is_multiple_of(2) {
                        let restored = rt.restore(snapshot);
                        log.push(format!("{restored:?}"));
                    }
                }
                8 => {
                    rt.reset();
                    log.push("reset".to_owned());
                }
                9 => {
                    let result = rt.set_cell_input(
                        "Sheet1",
                        addr("A1"),
                        InputValue::number((lcg(&mut seed) % 20) as f64).expect("finite"),
                    );
                    log.push(format!("{result:?}"));
                }
                _ => {
                    let _ = rt.revert_input("quantity");
                    log.push(format!("{}", rt.revision()));
                }
            }
        }
        log
    };
    let first = run_sequence();
    let second = run_sequence();
    assert_eq!(first, second);
}

#[test]
fn arbitrary_matrices_values_and_outputs_never_panic() {
    let system = DateSystem::Date1900;
    let shapes = [
        BindingShape::Scalar,
        BindingShape::matrix(),
        BindingShape::matrix_of(2, 2),
        BindingShape::matrix_of(1, 1),
    ];
    let types = [
        BindingType::Number,
        BindingType::Integer,
        BindingType::Bool,
        BindingType::Text,
        BindingType::Date,
        BindingType::Any,
        BindingType::matrix(BindingType::Number),
        BindingType::matrix(BindingType::Text),
    ];
    let constraints = [
        BindingConstraints::new(),
        BindingConstraints::new().with_min(0.0).with_max(100.0),
        BindingConstraints::new()
            .with_min_length(1)
            .with_max_length(3),
        BindingConstraints::new().with_allowed_values(["a", "b"]),
    ];
    let mut seed: u64 = 0xfeed_beef_0bad_cafe;
    let scalar_values = [
        InputValue::Empty,
        InputValue::Number(f64::NAN),
        InputValue::Number(f64::INFINITY),
        InputValue::Number(-3.5),
        InputValue::Integer(i64::MAX),
        InputValue::Integer(2),
        InputValue::Bool(true),
        InputValue::Text(String::new()),
        InputValue::Text("ab".to_owned()),
        InputValue::Date(CivilDate::new(2024, 2, 29).expect("date")),
        InputValue::Error(teburu_core::ExcelError::Spill),
    ];
    for iteration in 0..400 {
        let shape = shapes[(lcg(&mut seed) as usize) % shapes.len()];
        let ty = &types[(lcg(&mut seed) as usize) % types.len()];
        let constraint = &constraints[(lcg(&mut seed) as usize) % constraints.len()];
        let value = if lcg(&mut seed).is_multiple_of(3) {
            let rows = (lcg(&mut seed) % 4) as usize;
            let cols = (lcg(&mut seed) % 4) as usize;
            let count = rows.saturating_mul(cols);
            let mut elements = Vec::new();
            for _ in 0..count {
                elements
                    .push(scalar_values[(lcg(&mut seed) as usize) % scalar_values.len()].clone());
            }
            Matrix::new(rows, cols, elements)
                .map(InputValue::Matrix)
                .unwrap_or(InputValue::Empty)
        } else {
            scalar_values[(lcg(&mut seed) as usize) % scalar_values.len()].clone()
        };
        let result = convert_input_to_cells(
            &value,
            ty,
            &shape,
            constraint,
            1 + (lcg(&mut seed) % 3) as u32,
            1 + (lcg(&mut seed) % 3) as u32,
            system,
            1000,
        );
        let validated = validate_input_value(&value, ty, &shape, constraint, system);
        if validated.is_err() {
            assert!(result.is_err(), "iteration {iteration}");
        }
        if result.is_ok() {
            assert!(validated.is_ok(), "iteration {iteration}");
        }
        let output_raw = match &value {
            InputValue::Matrix(matrix) => OutputValue::Matrix(
                Matrix::new(
                    matrix.rows(),
                    matrix.cols(),
                    matrix
                        .values()
                        .iter()
                        .map(|element| match element {
                            InputValue::Number(number) => OutputValue::Number(*number),
                            InputValue::Integer(integer) => OutputValue::Integer(*integer),
                            InputValue::Text(text) => OutputValue::Text(text.clone()),
                            InputValue::Bool(boolean) => OutputValue::Bool(*boolean),
                            InputValue::Error(error) => OutputValue::Error(*error),
                            InputValue::Empty => OutputValue::Empty,
                            _ => OutputValue::Empty,
                        })
                        .collect(),
                )
                .expect("matrix"),
            ),
            InputValue::Number(number) => OutputValue::Number(*number),
            InputValue::Integer(integer) => OutputValue::Integer(*integer),
            InputValue::Text(text) => OutputValue::Text(text.clone()),
            InputValue::Bool(boolean) => OutputValue::Bool(*boolean),
            InputValue::Error(error) => OutputValue::Error(*error),
            InputValue::Empty => OutputValue::Empty,
            _ => OutputValue::Empty,
        };
        let _ = convert_output_value(
            output_raw,
            ty,
            &shape,
            constraint,
            1 + (lcg(&mut seed) % 3) as u32,
            1 + (lcg(&mut seed) % 3) as u32,
            system,
        );
    }
}

#[test]
fn hostile_or_malformed_manifests_validate_deterministically_without_panics() {
    let workbook = TestWorkbook::new("hostile")
        .add_sheet("Data")
        .build_document()
        .workbook()
        .clone();
    let mut manifest = BindingManifest::new();
    for index in 0..30 {
        let sheet = match index % 5 {
            0 => "Sheet1".to_owned(),
            1 => "data".to_owned(),
            2 => "Missing".to_owned(),
            3 => String::new(),
            _ => "Sheet1 ".to_owned(),
        };
        let target = match index % 4 {
            0 => BindingTarget::Cell {
                sheet,
                cell: addr("A1"),
            },
            1 => BindingTarget::Range {
                sheet,
                range: teburu_core::address::RangeRef::parse_a1("A1:B2").expect("range"),
            },
            2 => BindingTarget::defined_name(format!("Name{index}")),
            _ => BindingTarget::table_region(
                format!("T{index}"),
                teburu_runtime::TableRegionKind::Data,
            ),
        };
        let name = match index % 4 {
            0 => format!("binding_{index}"),
            1 => format!("Binding_{}", index - 1),
            2 => format!("teburu.reserved{index}"),
            _ => String::new(),
        };
        let input = InputBinding::new(name, target, BindingType::matrix(BindingType::Number))
            .with_shape(BindingShape::matrix_of(1, 2))
            .with_constraints(BindingConstraints::new().with_min(5.0).with_max(1.0))
            .with_default(InputValue::text("wrong"));
        manifest.add_input(input);
        if let Some(output) = manifest.outputs.last_mut() {
            output.shape = BindingShape::Scalar;
        }
    }
    let manifest = manifest.with_output(OutputBinding::new(
        "out",
        BindingTarget::cell("Sheet1", "Z1").expect("target"),
        BindingType::Number,
    ));
    let first = validate_manifest(&manifest, &workbook);
    let second = validate_manifest(&manifest, &workbook);
    assert_eq!(first, second);
    assert!(!first.is_empty());
    assert!(first.windows(2).all(|pair| pair[0] <= pair[1]));

    // Construction rejects malformed manifests with typed errors, repeatedly.
    let doc = TestWorkbook::new("hostile-rt").build_document();
    let first_err = teburu_runtime::WorkbookRuntime::new(
        doc.clone(),
        manifest.clone(),
        RuntimeOptions::default(),
    )
    .expect_err("invalid");
    let second_err = teburu_runtime::WorkbookRuntime::new(doc, manifest, RuntimeOptions::default())
        .expect_err("invalid");
    assert_eq!(format!("{first_err:?}"), format!("{second_err:?}"));
}

#[test]
fn array_limit_errors_are_typed_api_errors() {
    let doc = TestWorkbook::new("array-limit")
        .formula("Sheet1", "A1", "=SEQUENCE(10,10)")
        .build_document();
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "grid",
        BindingTarget::cell("Sheet1", "A1").expect("target"),
        BindingType::matrix(BindingType::Number),
    ));
    let mut rt = runtime_with(doc, manifest, RuntimeOptions::default());
    let error = rt
        .recalculate_with_limits(&Limits::default().with_max_array_cells(10))
        .expect_err("array limit");
    assert!(matches!(error, teburu_runtime::RuntimeError::Eval(_)));
    assert!(rt.is_dirty());
    let summary = rt.recalculate().expect("normal limits succeed");
    assert!(summary.error_cells == 0);
    let OutputValue::Matrix(matrix) = rt.read_output("grid").expect("grid") else {
        panic!("expected matrix");
    };
    assert_eq!((matrix.rows(), matrix.cols()), (10, 10));
    let _ = runtime;
}
