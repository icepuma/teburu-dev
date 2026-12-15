//! Facade feature-pack forwarding tests (M5-23).
//!
//! The default facade build enables `full-functions`, `runtime`, and `vba`.
//! Per-family facade features forward additively to `teburu-calc` and
//! `teburu-functions`; trimmed builds are verified with the commands documented
//! in `docs/TESTKIT.md` / `docs/PERFORMANCE.md`:
//!
//! ```text
//! cargo check -p teburu --no-default-features --features logical
//! cargo check -p teburu --no-default-features --features "logical,math,text"
//! cargo check -p teburu --all-features
//! ```

use teburu::teburu_calc::FunctionRegistry;

#[test]
fn facade_default_full_registry_contains_representative_families() {
    let registry: FunctionRegistry = teburu::teburu_functions::builtin_registry();
    for name in [
        "IF",
        "SWITCH",
        "SUM",
        "ACOT",
        "MDETERM",
        "AVERAGE",
        "NORM.DIST",
        "FORECAST.ETS",
        "TEXT",
        "BAHTTEXT",
        "XLOOKUP",
        "SEQUENCE",
        "FILTER",
        "PMT",
        "IMSUM",
        "DSUM",
        "CUBEMEMBER",
        "WEBSERVICE",
    ] {
        assert!(registry.contains(name), "missing default built-in {name}");
    }
    assert_eq!(
        registry.function_names(),
        teburu::teburu_calc::FunctionRegistry::with_builtins().function_names()
    );
}

#[test]
fn facade_family_features_forward_to_calc() {
    let families = teburu::teburu_functions::enabled_families();
    let expected: &[(&str, &str)] = &[
        ("logical", "logical"),
        ("math", "math"),
        ("statistical", "statistical"),
        ("text", "text"),
        ("date", "date"),
        ("lookup", "lookup"),
        ("array", "array"),
        ("lambda", "lambda"),
        ("financial", "financial"),
        ("engineering", "engineering"),
        ("database", "database"),
        ("cube", "cube"),
        ("web", "web"),
        ("format", "format"),
    ];
    for (feature, family) in expected {
        let normalized = feature.replace('-', "_");
        let enabled_via_facade = cfg!(feature = "full-functions")
            || match normalized.as_str() {
                "logical" => cfg!(feature = "logical"),
                "math" => cfg!(feature = "math"),
                "statistical" => cfg!(feature = "statistical"),
                "text" => cfg!(feature = "text"),
                "date" => cfg!(feature = "date"),
                "lookup" => cfg!(feature = "lookup"),
                "array" => cfg!(feature = "array"),
                "lambda" => cfg!(feature = "lambda"),
                "financial" => cfg!(feature = "financial"),
                "engineering" => cfg!(feature = "engineering"),
                "database" => cfg!(feature = "database"),
                "cube" => cfg!(feature = "cube"),
                "web" => cfg!(feature = "web"),
                "format" => cfg!(feature = "format") || cfg!(feature = "text"),
                _ => false,
            };
        if enabled_via_facade {
            assert!(
                families.contains(family),
                "feature {feature} did not enable family {family}; enabled={families:?}"
            );
        }
    }
}
