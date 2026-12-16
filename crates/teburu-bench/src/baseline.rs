use super::{
    BASELINE_SCHEMA, BENCH_VERSION, BTreeMap, BaselineDocument, BaselineProfile, BenchError,
    BenchReport, Duration, Instant, MachineInfo, Path, REPORT_SCHEMA, RunMode, WorkloadResult,
    WorkloadThreshold, fs,
};

/// Loads a checked-in baseline document.
///
/// # Errors
///
/// Returns [`BenchError`] on read/parse/schema failure.
pub fn load_baseline(path: &Path) -> Result<BaselineDocument, BenchError> {
    let text = fs::read_to_string(path)
        .map_err(|error| BenchError::new(format!("cannot read {}: {error}", path.display())))?;
    let baseline: BaselineDocument = serde_json::from_str(&text)
        .map_err(|error| BenchError::new(format!("cannot parse {}: {error}", path.display())))?;
    if baseline.schema != BASELINE_SCHEMA {
        return Err(BenchError::new(format!(
            "unsupported baseline schema {:?}; expected {BASELINE_SCHEMA:?}",
            baseline.schema
        )));
    }
    Ok(baseline)
}

/// Compares a report against the checked-in baseline thresholds for its mode.
///
/// Checks workload-set completeness, deterministic sanity digests, and the
/// generous noise-aware median/p95 thresholds. Returns human-readable failures
/// (empty means the check passed).
///
/// # Errors
///
/// Returns [`BenchError`] only when the baseline file cannot be loaded or does
/// not contain a profile for the report mode.
pub fn check_report_against_baseline(
    report: &BenchReport,
    baseline_path: &Path,
) -> Result<Vec<String>, BenchError> {
    let baseline = load_baseline(baseline_path)?;
    let profile = baseline.profiles.get(report.mode.as_str()).ok_or_else(|| {
        BenchError::new(format!(
            "baseline {} has no profile for mode {}",
            baseline_path.display(),
            report.mode.as_str()
        ))
    })?;
    let baseline_by_id: BTreeMap<&str, &WorkloadResult> = profile
        .workloads
        .iter()
        .map(|workload| (workload.id.as_str(), workload))
        .collect();
    let mut failures = Vec::new();
    for result in &report.workloads {
        let Some(expected) = baseline_by_id.get(result.id.as_str()) else {
            failures.push(format!("{}: workload not present in baseline", result.id));
            continue;
        };
        if result.sanity != expected.sanity {
            failures.push(format!(
                "{}: sanity digest {} != baseline {}",
                result.id, result.sanity, expected.sanity
            ));
        }
        let Some(threshold) = profile.thresholds.get(&result.id) else {
            failures.push(format!("{}: missing baseline threshold", result.id));
            continue;
        };
        if !result.median_ms.is_finite() || result.median_ms > threshold.max_median_ms {
            failures.push(format!(
                "{}: median {:.3} ms exceeds threshold {:.3} ms (baseline {:.3} ms)",
                result.id, result.median_ms, threshold.max_median_ms, expected.median_ms
            ));
        }
        if !result.p95_ms.is_finite() || result.p95_ms > threshold.max_p95_ms {
            failures.push(format!(
                "{}: p95 {:.3} ms exceeds threshold {:.3} ms (baseline {:.3} ms)",
                result.id, result.p95_ms, threshold.max_p95_ms, expected.p95_ms
            ));
        }
    }
    Ok(failures)
}

/// Computes generous noise-aware thresholds for one profile.
///
/// Formula: `max(baseline * factor + margin_ms, baseline + 1.0)` where
/// `quick` uses factor 15 + 100 ms and `full` uses factor 6 + 50 ms. This
/// tolerates debug-profile CI runs versus optimized baselines and normal noise
/// while catching catastrophic regressions; deterministic sanity digests carry
/// the correctness check.
#[must_use]
pub fn default_threshold(baseline: &WorkloadResult, mode: RunMode) -> WorkloadThreshold {
    let (factor, margin) = match mode {
        RunMode::Quick => (15.0, 100.0),
        RunMode::Full => (6.0, 50.0),
    };
    WorkloadThreshold {
        max_median_ms: (baseline.median_ms * factor + margin).max(baseline.median_ms + 1.0),
        max_p95_ms: (baseline.p95_ms * factor + margin).max(baseline.p95_ms + 1.0),
    }
}

/// Builds a baseline document from quick and/or full reports, computing
/// default noise-aware thresholds for each profile.
#[must_use]
pub fn build_baseline(
    generated_at: impl Into<String>,
    policy: impl Into<String>,
    reports: &[(RunMode, &BenchReport)],
) -> BaselineDocument {
    let mut profiles = BTreeMap::new();
    let mut machine = MachineInfo::current();
    let mut version = BENCH_VERSION.to_owned();
    for (mode, report) in reports {
        let thresholds = report
            .workloads
            .iter()
            .map(|workload| (workload.id.clone(), default_threshold(workload, *mode)))
            .collect();
        profiles.insert(
            mode.as_str().to_owned(),
            BaselineProfile {
                workloads: report.workloads.clone(),
                thresholds,
            },
        );
        machine = report.machine.clone();
        version = report.version.clone();
    }
    BaselineDocument {
        schema: BASELINE_SCHEMA.to_owned(),
        generated_at: generated_at.into(),
        version,
        machine,
        policy: policy.into(),
        profiles,
    }
}

/// Serializes a baseline document to pretty JSON.
///
/// # Errors
///
/// Returns [`BenchError`] on serialization failure.
pub fn serialize_baseline(baseline: &BaselineDocument) -> Result<String, BenchError> {
    serde_json::to_string_pretty(baseline)
        .map_err(|error| BenchError::new(format!("cannot serialize baseline: {error}")))
}

/// Parses a benchmark report from JSON text.
///
/// # Errors
///
/// Returns [`BenchError`] on parse/schema failure.
pub fn parse_report(input: &str) -> Result<BenchReport, BenchError> {
    let report: BenchReport = serde_json::from_str(input)
        .map_err(|error| BenchError::new(format!("cannot parse report: {error}")))?;
    if report.schema != REPORT_SCHEMA {
        return Err(BenchError::new(format!(
            "unsupported report schema {:?}",
            report.schema
        )));
    }
    Ok(report)
}

/// Convenience helper used by Criterion benches to measure a closure once with
/// the std timer (kept public for ad-hoc local profiling).
///
/// # Errors
///
/// Returns [`BenchError`] if the closure returns an error.
pub fn time_once(
    label: &str,
    mut closure: impl FnMut() -> Result<(), String>,
) -> Result<(f64, Duration), BenchError> {
    let start = Instant::now();
    closure().map_err(|message| BenchError::new(format!("{label}: {message}")))?;
    let elapsed = start.elapsed();
    Ok((elapsed.as_secs_f64() * 1000.0, elapsed))
}

/// Writes a report to `path` as pretty JSON (creating parent directories).
///
/// # Errors
///
/// Returns [`BenchError`] on serialization or filesystem failure.
pub fn write_report(path: &Path, report: &BenchReport) -> Result<(), BenchError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|error| {
            BenchError::new(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    let json = serde_json::to_string_pretty(report)
        .map_err(|error| BenchError::new(format!("cannot serialize report: {error}")))?;
    fs::write(path, format!("{json}\n"))
        .map_err(|error| BenchError::new(format!("cannot write {}: {error}", path.display())))
}
