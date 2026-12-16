#![cfg(feature = "family-all")]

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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
    let registry = teburu_functions::builtin_registry();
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
        ("DETECTLANGUAGE", vec!["ai"], Some("_xlfn.")),
        ("TRANSLATE", vec!["transform"], None),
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
fn completion_wave_metadata_is_registered_with_documented_arity() {
    let registry = teburu_functions::builtin_registry();
    for (name, category, min, max) in [
        ("ACOT", FunctionCategory::Math, 1, Some(1)),
        ("ACOTH", FunctionCategory::Math, 1, Some(1)),
        ("COT", FunctionCategory::Math, 1, Some(1)),
        ("COTH", FunctionCategory::Math, 1, Some(1)),
        ("CSC", FunctionCategory::Math, 1, Some(1)),
        ("CSCH", FunctionCategory::Math, 1, Some(1)),
        ("SEC", FunctionCategory::Math, 1, Some(1)),
        ("SECH", FunctionCategory::Math, 1, Some(1)),
        ("MDETERM", FunctionCategory::Math, 1, Some(1)),
        ("MINVERSE", FunctionCategory::Math, 1, Some(1)),
        ("MMULT", FunctionCategory::Math, 2, Some(2)),
        ("MUNIT", FunctionCategory::Math, 1, Some(1)),
        ("SUMSQ", FunctionCategory::Math, 1, None),
        ("PERCENTOF", FunctionCategory::Math, 2, Some(2)),
        ("GROUPBY", FunctionCategory::Lookup, 3, Some(8)),
        ("PIVOTBY", FunctionCategory::Lookup, 4, Some(11)),
        ("TRIMRANGE", FunctionCategory::Lookup, 1, Some(3)),
        ("FORECAST.ETS", FunctionCategory::Statistical, 3, Some(6)),
        (
            "FORECAST.ETS.CONFINT",
            FunctionCategory::Statistical,
            3,
            Some(7),
        ),
        (
            "FORECAST.ETS.SEASONALITY",
            FunctionCategory::Statistical,
            2,
            Some(4),
        ),
        (
            "FORECAST.ETS.STAT",
            FunctionCategory::Statistical,
            3,
            Some(6),
        ),
        ("BAHTTEXT", FunctionCategory::Text, 1, Some(1)),
        ("PHONETIC", FunctionCategory::Text, 1, Some(1)),
        ("FORMATNUMBER", FunctionCategory::Text, 1, Some(2)),
        ("DETECTLANGUAGE", FunctionCategory::Text, 1, Some(1)),
        ("TRANSLATE", FunctionCategory::Text, 1, Some(3)),
    ] {
        let metadata = registry
            .metadata(name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(metadata.canonical_name, name);
        assert_eq!(metadata.category, category, "{name}");
        assert_eq!(metadata.min_args, min, "{name}");
        assert_eq!(metadata.max_args, max, "{name}");
    }
    for (name, prefix) in [
        ("PERCENTOF", Some("_xlfn.")),
        ("GROUPBY", Some("_xlfn.")),
        ("PIVOTBY", Some("_xlfn.")),
        ("TRIMRANGE", None),
        ("FORMATNUMBER", Some("_xlfn.")),
        ("DETECTLANGUAGE", Some("_xlfn.")),
        ("TRANSLATE", None),
    ] {
        assert_eq!(
            registry.metadata(name).expect("metadata").prefix.as_deref(),
            prefix,
            "{name}"
        );
    }
    for name in ["DETECTLANGUAGE", "TRANSLATE"] {
        assert_eq!(
            registry.metadata(name).expect("metadata").capabilities,
            match name {
                "DETECTLANGUAGE" => vec!["ai".to_owned()],
                _ => vec!["transform".to_owned()],
            }
        );
    }
}

#[test]
fn custom_capability_function_registration_and_diagnostics() {
    let fixture = Fixture::new(&["Sheet1"]);
    let mut registry = teburu_functions::builtin_registry();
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
        "=ACOT(0.5)",
        "=MDETERM({1,2;3,4})",
        "=MMULT({1,2;3,4},{2,0;0,3})",
        "=SUMSQ({1,2,3})",
        "=PERCENTOF({1,2},{1,2,3,4})",
        "=FORECAST.ETS(6,{2,4,6,8,10},{1,2,3,4,5},0)",
        "=BAHTTEXT(1234.56)",
        "=FORMATNUMBER(12.5,\"0.00\")",
        "=TRIMRANGE({1,2;3,4})",
        "=GROUPBY({\"A\";\"B\"},{1;2},SUM,0,0)",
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
