//! Deterministic VBA coverage inventory validation and dashboard renderer.
//!
//! Usage:
//! - `vba-inventory check` validates embedded inventories and compares
//!   `crates/teburu-vba/data/*dashboard.md` against deterministic render output.
//! - `vba-inventory render [data_dir]` writes the Markdown dashboards
//!   (default `crates/teburu-vba/data`).
//! - `vba-inventory summary` prints JSON status totals.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use teburu_vba::coverage::{
    check_checked_in_dashboards, expected_language_dashboard, expected_object_model_dashboard,
    expected_runtime_dashboard, validate_embedded_inventories,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check") | None => match run_check() {
            Ok(()) => {
                println!("VBA coverage inventories and dashboards are valid and fresh.");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("VBA coverage check failed: {error}");
                ExitCode::FAILURE
            }
        },
        Some("render") => {
            let dir = args
                .get(1)
                .map_or_else(|| PathBuf::from("crates/teburu-vba/data"), PathBuf::from);
            match run_render(&dir) {
                Ok(()) => {
                    println!("Wrote VBA dashboards to {}", dir.display());
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("VBA dashboard render failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("summary") => match validate_embedded_inventories() {
            Ok(summary) => {
                println!(
                    "{{\"language\":{{\"total\":{},\"supported\":{},\"input_or_capability_request\":{},\"sandbox_blocked_by_adr\":{},\"not_started\":{},\"conformance_pending\":{}}},\"runtime\":{{\"total\":{},\"supported\":{},\"input_or_capability_request\":{},\"sandbox_blocked_by_adr\":{},\"not_started\":{},\"conformance_pending\":{}}},\"object_model\":{{\"total\":{},\"supported\":{},\"input_or_capability_request\":{},\"sandbox_blocked_by_adr\":{},\"not_started\":{},\"conformance_pending\":{}}}}}",
                    summary.language.total,
                    summary.language.supported,
                    summary.language.input_or_capability_request,
                    summary.language.sandbox_blocked_by_adr,
                    summary.language.not_started,
                    summary.language.conformance_pending,
                    summary.runtime.total,
                    summary.runtime.supported,
                    summary.runtime.input_or_capability_request,
                    summary.runtime.sandbox_blocked_by_adr,
                    summary.runtime.not_started,
                    summary.runtime.conformance_pending,
                    summary.object_model.total,
                    summary.object_model.supported,
                    summary.object_model.input_or_capability_request,
                    summary.object_model.sandbox_blocked_by_adr,
                    summary.object_model.not_started,
                    summary.object_model.conformance_pending,
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("VBA coverage summary failed: {error}");
                ExitCode::FAILURE
            }
        },
        Some(other) => {
            eprintln!("unknown command '{other}'; expected check | render [docs_dir] | summary");
            ExitCode::FAILURE
        }
    }
}

fn run_check() -> Result<(), String> {
    validate_embedded_inventories().map_err(|error| error.to_string())?;
    check_checked_in_dashboards().map_err(|error| error.to_string())
}

fn run_render(dir: &PathBuf) -> Result<(), String> {
    validate_embedded_inventories().map_err(|error| error.to_string())?;
    fs::create_dir_all(dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    let dashboards = [
        ("language-dashboard.md", expected_language_dashboard()),
        ("runtime-library-dashboard.md", expected_runtime_dashboard()),
        (
            "object-model-dashboard.md",
            expected_object_model_dashboard(),
        ),
    ];
    for (name, content) in dashboards {
        let content = content.map_err(|error| error.to_string())?;
        let path = dir.join(name);
        fs::write(&path, content).map_err(|error| format!("write {}: {error}", path.display()))?;
    }
    Ok(())
}
