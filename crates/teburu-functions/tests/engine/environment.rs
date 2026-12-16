use super::*;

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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let mut registry = teburu_functions::builtin_registry();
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
