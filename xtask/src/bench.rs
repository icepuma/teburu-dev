//! `xtask bench` command implementation: list, quick/full runs, JSON output,
//! noise-aware baseline checks, and baseline recording.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use teburu_bench::{
    BenchReport, RunMode, build_baseline, check_report_against_baseline, run_benchmarks,
    serialize_baseline, workload_catalog, write_report,
};

const DEFAULT_BASELINE: &str = "docs/benchmarks/baseline.json";

/// Entry point for `xtask bench ...`.
pub(crate) fn run(root: &Path, args: &[String]) -> ExitCode {
    match run_inner(root, args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(root: &Path, args: &[String]) -> Result<ExitCode, String> {
    let mut list = false;
    let mut check = false;
    let mut record_baseline = false;
    let mut mode: Option<RunMode> = None;
    let mut output: Option<PathBuf> = None;
    let mut filter: Option<String> = None;
    let mut baseline = PathBuf::from(DEFAULT_BASELINE);
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--list" => list = true,
            "--quick" => {
                if mode == Some(RunMode::Full) {
                    return Err("--quick and --full are mutually exclusive".to_owned());
                }
                mode = Some(RunMode::Quick);
            }
            "--full" => {
                if mode == Some(RunMode::Quick) {
                    return Err("--quick and --full are mutually exclusive".to_owned());
                }
                mode = Some(RunMode::Full);
            }
            "--check" => check = true,
            "--record-baseline" => record_baseline = true,
            "--output" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--output requires a path".to_owned())?;
                output = Some(PathBuf::from(value));
            }
            "--filter" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--filter requires a substring".to_owned())?;
                filter = Some(value.clone());
            }
            "--baseline" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--baseline requires a path".to_owned())?;
                baseline = PathBuf::from(value);
            }
            "--help" | "-h" => {
                print_bench_usage();
                return Ok(ExitCode::SUCCESS);
            }
            other => return Err(format!("unknown bench option {other:?}")),
        }
        index += 1;
    }

    if list {
        println!("{:<32} {:<8} {:<12} description", "id", "category", "unit");
        for info in workload_catalog() {
            println!(
                "{:<32} {:<8} {:<12} {}",
                info.id, info.category, info.unit, info.description
            );
        }
        return Ok(ExitCode::SUCCESS);
    }

    if record_baseline {
        if check {
            return Err("--record-baseline cannot be combined with --check".to_owned());
        }
        let quick =
            run_benchmarks(RunMode::Quick, filter.as_deref()).map_err(|error| error.to_string())?;
        let full =
            run_benchmarks(RunMode::Full, filter.as_deref()).map_err(|error| error.to_string())?;
        let generated_at = "2026-12-15; measured via `cargo run --locked --profile bench --package xtask -- bench --record-baseline` on the reference machine recorded below";
        let baseline_doc = build_baseline(
            generated_at,
            "Thresholds are noise-aware: quick max = max(baseline*15 + 100 ms, baseline + 1 ms); full max = max(baseline*6 + 50 ms, baseline + 1 ms). --check also verifies deterministic sanity digests. Timings are machine-specific reference measurements, not absolute CI gates.",
            &[(RunMode::Quick, &quick), (RunMode::Full, &full)],
        );
        let serialized = serialize_baseline(&baseline_doc).map_err(|error| error.to_string())?;
        let path = output.unwrap_or_else(|| root.join(DEFAULT_BASELINE));
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, format!("{serialized}\n"))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        println!("recorded baseline to {}", path.display());
        print_summary(&quick);
        print_summary(&full);
        return Ok(ExitCode::SUCCESS);
    }

    let mode = mode.unwrap_or(RunMode::Quick);
    let report = run_benchmarks(mode, filter.as_deref()).map_err(|error| error.to_string())?;
    print_summary(&report);
    if let Some(output) = output {
        write_report(&output, &report).map_err(|error| error.to_string())?;
        println!("wrote report to {}", output.display());
    }
    if check {
        let baseline_path = if baseline.is_absolute() {
            baseline
        } else {
            root.join(baseline)
        };
        let failures = check_report_against_baseline(&report, &baseline_path)
            .map_err(|error| error.to_string())?;
        if failures.is_empty() {
            println!(
                "bench check ({}): OK against {}",
                report.mode.as_str(),
                baseline_path.display()
            );
            Ok(ExitCode::SUCCESS)
        } else {
            for failure in &failures {
                eprintln!("bench check failure: {failure}");
            }
            Ok(ExitCode::FAILURE)
        }
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn print_summary(report: &BenchReport) {
    println!(
        "bench report: mode={} version={} os={} arch={} cpus={} profile={}",
        report.mode.as_str(),
        report.version,
        report.machine.os,
        report.machine.arch,
        report.machine.logical_cpus,
        report.machine.profile
    );
    println!(
        "{:<32} {:>6} {:>10} {:>10} {:>10} {:>12} {:>10}",
        "id", "samples", "median_ms", "min_ms", "p95_ms", "throughput", "sanity"
    );
    for result in &report.workloads {
        let throughput = if result.throughput_mib_s > 0.0 {
            format!("{:.2} MiB/s", result.throughput_mib_s)
        } else {
            "-".to_owned()
        };
        println!(
            "{:<32} {:>6} {:>10.4} {:>10.4} {:>10.4} {:>12} {:>10}",
            result.id,
            result.samples,
            result.median_ms,
            result.min_ms,
            result.p95_ms,
            throughput,
            result.sanity
        );
    }
}

fn print_bench_usage() {
    println!(
        "usage: cargo xtask bench [--list] [--quick|--full] [--filter <substr>] [--output <json>] [--check [--baseline <json>]] [--record-baseline]\n\
         \n\
         --quick            fast smoke workload sizes (default; CI smoke)\n\
         --full             larger calibration sizes\n\
         --list             list workload ids/categories without running\n\
         --filter <substr>  run only workloads whose id/category contains substring\n\
         --output <json>    write machine-readable BenchReport JSON\n\
         --check            compare sanity digests and noise-aware thresholds against docs/benchmarks/baseline.json\n\
         --record-baseline  run quick+full and rewrite the checked-in baseline JSON"
    );
}
