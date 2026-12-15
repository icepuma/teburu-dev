//! Built-in Excel worksheet functions for Teburu.
//!
//! This crate is the composition layer for the built-in function registry. The
//! implementations currently live in `teburu-calc::builtins` (the M5/M6
//! migration keeps `teburu-calc` free of a dependency on this crate); this
//! crate re-exports the registry composition helpers and forwards additive
//! function-family Cargo features so hosts can depend on `teburu-functions`
//! for function registration without changing `FunctionRegistry::with_builtins`.
//!
//! ```
//! use teburu_functions::builtin_registry;
//!
//! let registry = builtin_registry();
//! assert!(registry.contains("SUM"));
//! assert!(registry.contains("XLOOKUP"));
//! ```
//!
//! Additive family features (`logical`, `math`, `statistical`, `text`, `date`,
//! `lookup`, `array`, `lambda`, `financial`, `engineering`, `database`, `cube`,
//! `web`, `format`, and the `family-all` umbrella) forward to `teburu-calc`
//! features. With default features all implemented families are registered.
//! Because the workspace dependency inherits `teburu-calc` default features,
//! truly trimmed builds currently require depending on `teburu-calc` directly
//! (or adding a facade/functions dependency mapping outside this crate's
//! manifest); see `docs/functions/README.md` M5-23 status.

#![forbid(unsafe_code)]

use teburu_calc::{FunctionRegistry, RegistryError};

pub use teburu_calc;

/// Registers every built-in function family compiled into this build.
///
/// # Errors
///
/// Returns [`RegistryError`] if the built-in metadata table contains a
/// duplicate name or alias collision (covered by unit tests).
pub fn register_builtin_functions(registry: &mut FunctionRegistry) -> Result<(), RegistryError> {
    teburu_calc::register_builtin_functions(registry)
}

/// Returns a registry pre-populated with every built-in function compiled into
/// this build.
///
/// # Panics
///
/// Never panics for the checked-in built-in table; duplicate metadata is
/// covered by unit tests.
#[must_use]
pub fn builtin_registry() -> FunctionRegistry {
    FunctionRegistry::with_builtins()
}

/// Returns the sorted canonical names and aliases registered by the built-in
/// function families compiled into this build.
#[must_use]
pub fn builtin_function_names() -> Vec<String> {
    builtin_registry().function_names()
}

/// Returns the additive function-family features compiled into this build.
#[must_use]
pub fn enabled_families() -> Vec<&'static str> {
    teburu_calc::builtins::enabled_families()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn enabled_families_are_deterministic() {
        assert_eq!(enabled_families(), enabled_families());
        assert!(enabled_families().contains(&"text"));
        assert!(enabled_families().contains(&"math"));
        assert!(enabled_families().contains(&"statistical"));
    }

    #[test]
    fn forwarding_registration_matches_with_builtins() {
        let mut registry = FunctionRegistry::new();
        register_builtin_functions(&mut registry).expect("unique builtins");
        assert_eq!(
            registry.function_names(),
            builtin_registry().function_names()
        );
    }
}
