//! Synthetic conformance campaign checks (M12-05).
//!
//! Cross-checks the function/VBA coverage inventories against the unverified
//! parity register, ensures every `conformance_pending` function is explicitly
//! documented in the register, confirms VBA inventories have zero
//! `not_started` entries, and verifies the checked-in conformance report and
//! owner risk-acceptance record stay present.

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use serde_json::Value;

const PARITY_REGISTER_PATH: &str = "docs/UNVERIFIED-PARITY.md";
const CONFORMANCE_REPORT_PATH: &str = "docs/CONFORMANCE.md";
const FUNCTION_INVENTORY_PATH: &str = "docs/functions/inventory.json";
const VBA_INVENTORIES: &[(&str, &str)] = &[
    ("language", "crates/teburu-vba/data/language-inventory.json"),
    (
        "runtime library",
        "crates/teburu-vba/data/runtime-library-inventory.json",
    ),
    (
        "object model",
        "crates/teburu-vba/data/object-model-inventory.json",
    ),
];
const REQUIRED_VBA_AREAS: &[&str] = &[
    "VBA-001", "VBA-002", "VBA-003", "VBA-004", "VBA-005", "VBA-006", "VBA-007", "VBA-008",
    "VBA-009", "VBA-010", "VBA-011", "VBA-012", "VBA-013", "VBA-014", "VBA-015",
];
const REQUIRED_CONFORMANCE_HEADINGS: &[&str] = &[
    "## Campaign scope",
    "## Executed suites",
    "## VBA inventory coverage",
    "## Residual risk acceptance",
];

fn fail(message: impl AsRef<str>) -> ExitCode {
    eprintln!("error: {}", message.as_ref());
    ExitCode::FAILURE
}

fn read(root: &Path, relative: &str) -> Result<String, String> {
    fs::read_to_string(root.join(relative))
        .map_err(|error| format!("{relative}: cannot read: {error}"))
}

fn read_json(root: &Path, relative: &str) -> Result<Value, String> {
    let text = read(root, relative)?;
    serde_json::from_str(&text).map_err(|error| format!("{relative}: invalid JSON: {error}"))
}

fn contains_token(haystack: &str, token: &str) -> bool {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.';
    haystack.match_indices(token).any(|(start, _)| {
        let before = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_word(ch));
        let end = start + token.len();
        let after = haystack[end..].chars().next().is_none_or(|ch| !is_word(ch));
        before && after
    })
}

struct FunctionStats {
    total: usize,
    pending: usize,
    not_started: usize,
}

fn check_functions(root: &Path, register: &str, errors: &mut Vec<String>) -> FunctionStats {
    let mut stats = FunctionStats {
        total: 0,
        pending: 0,
        not_started: 0,
    };
    let document = match read_json(root, FUNCTION_INVENTORY_PATH) {
        Ok(document) => document,
        Err(error) => {
            errors.push(error);
            return stats;
        }
    };
    let Some(functions) = document.get("functions").and_then(Value::as_array) else {
        errors.push(format!(
            "{FUNCTION_INVENTORY_PATH}: missing functions array"
        ));
        return stats;
    };
    stats.total = functions.len();
    for function in functions {
        let Some(name) = function.get("name").and_then(Value::as_str) else {
            errors.push(format!(
                "{FUNCTION_INVENTORY_PATH}: entry missing string name"
            ));
            continue;
        };
        let Some(state) = function.get("state").and_then(Value::as_str) else {
            errors.push(format!(
                "{FUNCTION_INVENTORY_PATH}: {name} missing string state"
            ));
            continue;
        };
        match state {
            "conformance_pending" => {
                stats.pending += 1;
                if !contains_token(register, name) {
                    errors.push(format!(
                        "function {name}: conformance_pending entry is missing from {PARITY_REGISTER_PATH}"
                    ));
                }
            }
            "not_started" => stats.not_started += 1,
            _ => {}
        }
    }
    if stats.not_started != 0 {
        errors.push(format!(
            "function inventory still has {} not_started entries",
            stats.not_started
        ));
    }
    stats
}

struct VbaStats {
    label: &'static str,
    total: usize,
    pending: usize,
    not_started: usize,
}

fn check_vba_inventories(root: &Path, register: &str, errors: &mut Vec<String>) -> Vec<VbaStats> {
    let mut all_stats = Vec::new();
    for (label, relative) in VBA_INVENTORIES {
        let document = match read_json(root, relative) {
            Ok(document) => document,
            Err(error) => {
                errors.push(error);
                continue;
            }
        };
        let Some(entries) = document.get("entries").and_then(Value::as_array) else {
            errors.push(format!("{relative}: missing entries array"));
            continue;
        };
        let mut stats = VbaStats {
            label,
            total: entries.len(),
            pending: 0,
            not_started: 0,
        };
        if entries.is_empty() {
            errors.push(format!("{relative}: inventory has no entries"));
        }
        for entry in entries {
            match entry.get("status").and_then(Value::as_str) {
                Some("conformance_pending") => stats.pending += 1,
                Some("not_started") => stats.not_started += 1,
                Some(_) => {}
                None => errors.push(format!("{relative}: entry missing string status")),
            }
        }
        if stats.not_started != 0 {
            errors.push(format!(
                "{relative}: inventory has {} not_started entries",
                stats.not_started
            ));
        }
        all_stats.push(stats);
    }
    for area in REQUIRED_VBA_AREAS {
        if !contains_token(register, area) {
            errors.push(format!("parity register missing required VBA area {area}"));
        }
    }
    all_stats
}

fn check_risk_acceptance(register: &str, errors: &mut Vec<String>) {
    // These local contracts still need separate Excel evidence. Keep the
    // register mandatory even when no implementation rows remain open.
    for member in [
        "AMORDEGRC",
        "FORECAST.ETS",
        "FORECAST.ETS.CONFINT",
        "FORECAST.ETS.SEASONALITY",
        "FORECAST.ETS.STAT",
        "GROUPBY",
        "LAPLACE.DIST",
        "LOGISTIC.DIST",
        "ODDFPRICE",
        "ODDFYIELD",
        "ODDLPRICE",
        "ODDLYIELD",
        "PIVOTBY",
        "UNIFORM.DIST",
        "VDB",
        "Application.OnTime",
        "Application.OnTime Now + TimeValue",
        "Application.EnableCancelKey",
        "Application.Checksum",
    ] {
        if !contains_token(register, member) {
            errors.push(format!(
                "{PARITY_REGISTER_PATH}: missing comparison scope for {member}"
            ));
        }
    }
    for needle in [
        "## Owner risk acceptance (1.0)",
        "**Owner:** `@icepuma`",
        "**Scope:**",
        "**Date:**",
    ] {
        if !register.contains(needle) {
            errors.push(format!(
                "{PARITY_REGISTER_PATH}: missing owner risk-acceptance record {needle:?}"
            ));
        }
    }
}

fn check_report(root: &Path, errors: &mut Vec<String>) {
    match read(root, CONFORMANCE_REPORT_PATH) {
        Ok(report) => {
            for heading in REQUIRED_CONFORMANCE_HEADINGS {
                if !report.contains(heading) {
                    errors.push(format!(
                        "{CONFORMANCE_REPORT_PATH}: missing heading {heading:?}"
                    ));
                }
            }
            if !report.contains("UNVERIFIED-PARITY.md") {
                errors.push(format!(
                    "{CONFORMANCE_REPORT_PATH}: does not link the parity register"
                ));
            }
        }
        Err(error) => errors.push(error),
    }
    match read(root, "README.md") {
        Ok(readme) => {
            if !readme.contains("docs/CONFORMANCE.md") {
                errors.push("README.md does not link docs/CONFORMANCE.md".to_owned());
            }
        }
        Err(error) => errors.push(error),
    }
}

/// Runs the synthetic conformance campaign documentation/inventory checks.
pub(crate) fn check(root: &Path) -> ExitCode {
    let register = match read(root, PARITY_REGISTER_PATH) {
        Ok(register) => register,
        Err(error) => return fail(error),
    };
    let mut errors = Vec::new();
    let functions = check_functions(root, &register, &mut errors);
    let vba = check_vba_inventories(root, &register, &mut errors);
    check_risk_acceptance(&register, &mut errors);
    check_report(root, &mut errors);
    if errors.is_empty() {
        let vba_total: usize = vba.iter().map(|stats| stats.total).sum();
        let vba_pending: usize = vba.iter().map(|stats| stats.pending).sum();
        let breakdown = vba
            .iter()
            .map(|stats| format!("{}={}", stats.label, stats.total))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "conformance check: OK (functions: {} entries, {} conformance_pending documented, 0 not_started; VBA: {} entries [{breakdown}], {} conformance_pending, 0 not_started; owner risk acceptance present)",
            functions.total, functions.pending, vba_total, vba_pending
        );
        ExitCode::SUCCESS
    } else {
        for error in &errors {
            eprintln!("error: {error}");
        }
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_token_requires_exact_function_name() {
        let text = "`FORECAST.ETS`/`FORECAST.ETS.STAT` and `AGGREGATE`";
        assert!(contains_token(text, "FORECAST.ETS"));
        assert!(contains_token(text, "FORECAST.ETS.STAT"));
        assert!(contains_token(text, "AGGREGATE"));
        assert!(!contains_token("`FORECAST.ETS.STAT`", "FORECAST.ETS"));
        assert!(!contains_token("`GROUPBY`", "GROUP"));
        assert!(!contains_token("`VBA-0010`", "VBA-001"));
    }

    #[test]
    fn checked_in_conformance_evidence_is_consistent() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask lives inside the workspace");
        let register = read(root, PARITY_REGISTER_PATH).expect("parity register");
        let mut errors = Vec::new();
        let functions = check_functions(root, &register, &mut errors);
        let vba = check_vba_inventories(root, &register, &mut errors);
        check_risk_acceptance(&register, &mut errors);
        check_report(root, &mut errors);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(functions.pending, 0);
        assert!(vba.iter().all(|stats| stats.pending == 0));
        assert_eq!(functions.not_started, 0);
        assert_eq!(vba.len(), 3);
        assert!(vba.iter().all(|stats| stats.not_started == 0));
    }
}
