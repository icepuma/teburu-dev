//! Stress-campaign evidence checks (M12-06).
//!
//! Verifies that the checked-in stress report stays present and consistent
//! with the curated wild-corpus manifest and the reproducible campaign
//! harness, and that the documented residual-risk wording remains explicit.

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use serde_json::Value;

const STRESS_REPORT_PATH: &str = "docs/STRESS.md";
const WILD_MANIFEST_PATH: &str = "fixtures/wild/demo-set-1/manifest.json";
const STRESS_TEST_PATH: &str = "crates/teburu/tests/stress_campaign.rs";
const STRESS_SCRIPT_PATH: &str = "scripts/stress_campaign.sh";
const REQUIRED_HEADINGS: &[&str] = &[
    "## Campaign scope",
    "## Executed stress run",
    "## Findings and dispositions",
    "## Reproduce",
];

fn format_with_commas(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Checks the stress-campaign report, manifest consistency, and harness files.
pub(crate) fn check(root: &Path) -> ExitCode {
    let mut errors = Vec::new();

    let report = match fs::read_to_string(root.join(STRESS_REPORT_PATH)) {
        Ok(text) => Some(text),
        Err(error) => {
            errors.push(format!("{STRESS_REPORT_PATH}: cannot read: {error}"));
            None
        }
    };
    if let Some(text) = &report {
        for heading in REQUIRED_HEADINGS {
            if !text.contains(heading) {
                errors.push(format!("{STRESS_REPORT_PATH}: missing heading {heading:?}"));
            }
        }
        for needle in [
            STRESS_TEST_PATH,
            STRESS_SCRIPT_PATH,
            "parse-only",
            "No open P0/P1",
        ] {
            if !text.contains(needle) {
                errors.push(format!(
                    "{STRESS_REPORT_PATH}: missing expected evidence {needle:?}"
                ));
            }
        }
    }

    match fs::read_to_string(root.join(WILD_MANIFEST_PATH)) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(manifest) => {
                let Some(files) = manifest.get("files").and_then(Value::as_array) else {
                    errors.push(format!("{WILD_MANIFEST_PATH}: missing files array"));
                    return finish(&errors);
                };
                let mut total_bytes = 0u64;
                for file in files {
                    let Some(bytes) = file.get("bytes").and_then(Value::as_u64) else {
                        errors.push(format!(
                            "{WILD_MANIFEST_PATH}: file entry missing numeric bytes"
                        ));
                        continue;
                    };
                    total_bytes = total_bytes.saturating_add(bytes);
                }
                if let Some(text) = &report {
                    let files_needle = format!("{} files", files.len());
                    if !text.contains(&files_needle) {
                        errors.push(format!(
                            "{STRESS_REPORT_PATH}: missing wild file count {files_needle:?}"
                        ));
                    }
                    let bytes_needle = format!("{} bytes", format_with_commas(total_bytes));
                    if !text.contains(&bytes_needle) {
                        errors.push(format!(
                            "{STRESS_REPORT_PATH}: missing wild byte total {bytes_needle:?}"
                        ));
                    }
                }
            }
            Err(error) => errors.push(format!("{WILD_MANIFEST_PATH}: invalid JSON: {error}")),
        },
        Err(error) => errors.push(format!("{WILD_MANIFEST_PATH}: cannot read: {error}")),
    }

    match fs::read_to_string(root.join(STRESS_TEST_PATH)) {
        Ok(text) => {
            for needle in [
                "wild_corpus_stress_part_00",
                "run_wild_stress_part",
                "large_dense_synthetic_stress_import_graph_runtime_bundle_emit_reimport",
                "feature_rich_macro_project_stress_import_graph_vba_bundle_emit_reimport",
            ] {
                if !text.contains(needle) {
                    errors.push(format!(
                        "{STRESS_TEST_PATH}: missing expected stress test marker {needle:?}"
                    ));
                }
            }
        }
        Err(error) => errors.push(format!("{STRESS_TEST_PATH}: cannot read: {error}")),
    }

    check_no_ignored_tests(root, &mut errors);

    if !root.join(STRESS_SCRIPT_PATH).is_file() {
        errors.push(format!("{STRESS_SCRIPT_PATH}: missing campaign script"));
    }

    let readme = fs::read_to_string(root.join("README.md")).unwrap_or_default();
    if !readme.contains("docs/STRESS.md") {
        errors.push("README.md does not link docs/STRESS.md".to_owned());
    }

    finish(&errors)
}

fn check_no_ignored_tests(root: &Path, errors: &mut Vec<String>) {
    fn visit(root: &Path, dir: &Path, errors: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(root, &path, errors);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                if text
                    .lines()
                    .any(|line| line.trim_start().starts_with("#[ignore"))
                {
                    let relative = path
                        .strip_prefix(root)
                        .unwrap_or(&path)
                        .display()
                        .to_string();
                    errors.push(format!(
                        "{relative}: ignored/skipped tests are forbidden; run every test"
                    ));
                }
            }
        }
    }
    for directory in ["crates", "xtask/src"] {
        let path = root.join(directory);
        if path.is_dir() {
            visit(root, &path, errors);
        }
    }
}

fn finish(errors: &[String]) -> ExitCode {
    if errors.is_empty() {
        println!(
            "stress check: OK (wild corpus counts, stress harness, report, and README link verified)"
        );
        ExitCode::SUCCESS
    } else {
        for error in errors {
            eprintln!("error: {error}");
        }
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::format_with_commas;

    #[test]
    fn formats_counts_with_commas() {
        assert_eq!(format_with_commas(0), "0");
        assert_eq!(format_with_commas(93), "93");
        assert_eq!(format_with_commas(2_076_373), "2,076,373");
    }
}
