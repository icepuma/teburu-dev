use super::*;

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

    let registry = teburu_functions::builtin_registry();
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

    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
