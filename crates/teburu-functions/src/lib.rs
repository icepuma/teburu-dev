//! Built-in Excel worksheet functions for Teburu.
//!
//! Use `builtin_registry` to install the families selected by Cargo features.
//! Disable default features to select individual families.
//!
//! ```
//! let registry = teburu_functions::builtin_registry();
//! assert_eq!(registry.contains("SUM"), cfg!(feature = "math"));
//! ```

#![forbid(unsafe_code)]

pub mod builtins;
pub use builtins::{enabled_families, register_all as register_builtin_functions};
pub use teburu_calc;
use teburu_calc::FunctionRegistry;

/// Returns a registry pre-populated with every built-in function compiled into
/// this build.
///
/// # Panics
///
/// Never panics for the checked-in built-in table; duplicate metadata is
/// covered by unit tests.
#[must_use]
pub fn builtin_registry() -> FunctionRegistry {
    FunctionRegistry::from_builtins(register_builtin_functions).expect("unique built-in metadata")
}

/// Returns the sorted canonical names and aliases registered by the built-in
/// function families compiled into this build.
#[must_use]
pub fn builtin_function_names() -> Vec<String> {
    builtin_registry().function_names()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "family-all")]
    #[test]
    fn default_registry_exposes_pilot_and_wave_functions() {
        let registry = builtin_registry();
        for name in [
            "SUM",
            "XLOOKUP",
            "TEXT",
            "TEXTSPLIT",
            "SQRT",
            "DATEDIF",
            "TOCOL",
            "AVERAGE",
            "NORM.DIST",
            "LINEST",
            "CELL",
            "ACOT",
            "MDETERM",
            "GROUPBY",
            "FORECAST.ETS",
            "BAHTTEXT",
            "DETECTLANGUAGE",
            "TRANSLATE",
        ] {
            assert!(registry.contains(name), "missing {name}");
        }
        assert!(!registry.is_empty());
    }

    #[test]
    fn registry_matches_selected_families() {
        let registry = builtin_registry();
        let families = enabled_families();
        for (family, function) in [
            ("logical", "IF"),
            ("math", "SUM"),
            ("text", "TEXT"),
            ("date", "DATE"),
            ("lookup", "XLOOKUP"),
            ("array", "SEQUENCE"),
            ("lambda", "MAP"),
            ("statistical", "AVERAGE"),
            ("financial", "PMT"),
            ("engineering", "IMSUM"),
            ("database", "DSUM"),
            ("cube", "CUBEMEMBER"),
            ("web", "WEBSERVICE"),
        ] {
            assert_eq!(
                registry.contains(function),
                families.contains(&family),
                "{family}"
            );
        }
        assert_eq!(families.contains(&"format"), cfg!(feature = "format"));
    }

    #[test]
    fn registration_matches_builtin_registry() {
        let mut registry = FunctionRegistry::new();
        register_builtin_functions(&mut registry).expect("unique builtins");
        assert_eq!(
            registry.function_names(),
            builtin_registry().function_names()
        );
    }
}
