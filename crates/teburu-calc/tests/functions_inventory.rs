//! Registry metadata consistency, capability metadata, custom function
//! registration, and cross-family deterministic smoke tests.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{
    DIAG_CAPABILITY_UNAVAILABLE, FunctionCategory, FunctionMetadata, FunctionRegistry, Limits,
    MockEnvironment, RegistryError,
};
use teburu_core::value::ExcelError;

#[test]
fn new_financial_database_engineering_metadata_is_registered() {
    let registry = FunctionRegistry::with_builtins();
    for (name, category, min, max) in [
        ("FV", FunctionCategory::Financial, 3, Some(5)),
        ("XIRR", FunctionCategory::Financial, 2, Some(3)),
        ("PRICE", FunctionCategory::Financial, 6, Some(7)),
        ("BESSELJ", FunctionCategory::Engineering, 2, Some(2)),
        ("CONVERT", FunctionCategory::Engineering, 3, Some(3)),
        ("IMSUM", FunctionCategory::Engineering, 1, None),
        ("DSUM", FunctionCategory::Database, 3, Some(3)),
        ("DVARP", FunctionCategory::Database, 3, Some(3)),
        ("ENCODEURL", FunctionCategory::Web, 1, Some(1)),
        ("FILTERXML", FunctionCategory::Web, 2, Some(2)),
        ("HYPERLINK", FunctionCategory::Lookup, 1, Some(2)),
    ] {
        let metadata = registry
            .metadata(name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(metadata.canonical_name, name);
        assert_eq!(metadata.category, category);
        assert_eq!(metadata.min_args, min);
        assert_eq!(metadata.max_args, max);
    }
}

#[test]
fn regex_and_byte_metadata_has_expected_prefixes_and_arity() {
    let registry = FunctionRegistry::with_builtins();
    for name in ["REGEXTEST", "REGEXEXTRACT", "REGEXREPLACE"] {
        let metadata = registry.metadata(name).expect("regex metadata");
        assert_eq!(metadata.prefix.as_deref(), Some("_xlfn."));
    }
    assert_eq!(registry.metadata("REGEXTEST").expect("meta").min_args, 2);
    assert_eq!(
        registry.metadata("REGEXEXTRACT").expect("meta").max_args,
        Some(4)
    );
    assert_eq!(registry.metadata("REGEXREPLACE").expect("meta").min_args, 3);
    assert_eq!(registry.metadata("LENB").expect("meta").max_args, Some(1));
    assert_eq!(registry.metadata("FINDB").expect("meta").min_args, 2);
}

#[test]
fn capability_gated_metadata_declares_capabilities_and_prefixes() {
    let registry = FunctionRegistry::with_builtins();
    for (name, expected_caps, prefix) in [
        ("WEBSERVICE", vec!["network"], None),
        ("CUBEVALUE", vec!["cube"], None),
        (
            "STOCKHISTORY",
            vec!["linked-data", "network"],
            Some("_xlfn."),
        ),
        ("IMAGE", vec!["image"], Some("_xlfn.")),
        ("RTD", vec!["rtd"], None),
        ("FIELDVALUE", vec!["linked-data"], None),
        ("ENTITY", vec!["linked-data"], None),
        ("GETPIVOTDATA", vec!["pivot"], None),
    ] {
        let metadata = registry.metadata(name).expect("capability metadata");
        let mut caps = metadata.capabilities.clone();
        caps.sort();
        let mut expected = expected_caps
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        expected.sort();
        assert_eq!(caps, expected, "{name}");
        assert_eq!(metadata.prefix.as_deref(), prefix, "{name}");
    }
}

#[test]
fn custom_capability_function_registration_and_diagnostics() {
    let fixture = Fixture::new(&["Sheet1"]);
    let mut registry = FunctionRegistry::with_builtins();
    let metadata = FunctionMetadata::new("MYCAP", 0, Some(0), FunctionCategory::UserDefined)
        .with_capability("demo");
    registry
        .register_closure(metadata, |ctx, _args| {
            if let Some(value) = ctx.capability("demo") {
                Ok(Value::Text(value))
            } else {
                ctx.record_capability_issue("MYCAP", "demo");
                Ok(Value::Error(ExcelError::Na))
            }
        })
        .expect("custom registration");
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let evaluation = fixture
        .eval_with("Sheet1", "=MYCAP()", &mut env, &limits, &registry)
        .expect("eval");
    assert_eq!(evaluation.value, Value::Error(ExcelError::Na));
    assert!(
        evaluation
            .diagnostics
            .iter()
            .any(|diag| diag.code == DIAG_CAPABILITY_UNAVAILABLE)
    );
    let mut mock_env = MockEnvironment::default().with_capability("demo", "ok");
    let evaluation = fixture
        .eval_with("Sheet1", "=MYCAP()", &mut mock_env, &limits, &registry)
        .expect("eval");
    assert_eq!(evaluation.value, Value::Text("ok".to_owned()));
}

#[test]
fn duplicate_registration_is_rejected_with_typed_error() {
    let mut registry = FunctionRegistry::new();
    let metadata = FunctionMetadata::new("MYFUNC", 0, Some(0), FunctionCategory::Other);
    registry
        .register_closure(metadata.clone(), |_ctx, _args| Ok(Value::Number(1.0)))
        .expect("first registration");
    let error = registry
        .register_closure(metadata, |_ctx, _args| Ok(Value::Number(2.0)))
        .expect_err("duplicate rejected");
    assert_eq!(
        error,
        RegistryError::DuplicateFunction {
            name: "MYFUNC".to_owned()
        }
    );
}

#[test]
fn cross_family_outputs_are_repeatable_and_never_non_finite() {
    let fixture = Fixture::new(&["Sheet1"]);
    for formula in [
        "=FV(0.05,10,-100,-500,1)",
        "=PRICE(DATE(2008,2,15),DATE(2017,11,15),0.0575,0.065,100,2,0)",
        "=BESSELJ(10,2)",
        "=CONVERT(1,\"m2\",\"cm2\")",
        "=REGEXREPLACE(\"a1b2\",\"\\d\",\"X\")",
        "=FILTERXML(\"<r><a>1</a></r>\",\"/r/a\")",
    ] {
        let first = fixture.eval("Sheet1", formula).value;
        let second = fixture.eval("Sheet1", formula).value;
        assert_eq!(first, second, "{formula}");
        match first {
            Value::Number(number) => assert!(number.is_finite(), "{formula}"),
            Value::Error(error) => panic!("unexpected error {error:?} for {formula}"),
            _ => {}
        }
    }
}
