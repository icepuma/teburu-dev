//! Screening checklist and quarantine metadata for wild-corpus fixtures.
//!
//! Wild fixtures are curated public workbooks used for robustness, fidelity,
//! and performance testing. They are never a semantic oracle and macros are
//! never auto-executed. This module exposes the malware/PII/archive-bomb review
//! checklist and deterministic quarantine views over an already-validated
//! [`WildManifest`](super::WildManifest); it never opens or extracts fixture
//! bytes.

use super::manifest::{WildFile, WildManifest};

/// One mandatory screening checklist item for newly curated wild fixtures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreeningChecklistItem {
    /// Stable checklist identifier (for example `SC-01`).
    pub id: &'static str,
    /// Human-readable screening requirement.
    pub requirement: &'static str,
    /// Whether the record must be present in the manifest before commit.
    pub required_before_commit: bool,
}

/// The wild-corpus screening checklist (license/terms, malware/PII,
/// archive/XML-bomb, provenance/hash, and quarantine policy).
pub const SCREENING_CHECKLIST: &[ScreeningChecklistItem] = &[
    ScreeningChecklistItem {
        id: "SC-01",
        requirement: "Upstream license/terms reviewed; redistribution decision recorded (committed vs external fetch).",
        required_before_commit: true,
    },
    ScreeningChecklistItem {
        id: "SC-02",
        requirement: "Provenance recorded: upstream repository URL, pinned commit/URL, fetch date, and per-file license.",
        required_before_commit: true,
    },
    ScreeningChecklistItem {
        id: "SC-03",
        requirement: "Byte size and lowercase SHA-256 recorded and verified against the fetched payload.",
        required_before_commit: true,
    },
    ScreeningChecklistItem {
        id: "SC-04",
        requirement: "PII/secret review performed; sensitive content excluded or redacted before commit.",
        required_before_commit: true,
    },
    ScreeningChecklistItem {
        id: "SC-05",
        requirement: "Malware/macro review performed; VBA-bearing files are parse/preserve-only and never auto-run.",
        required_before_commit: true,
    },
    ScreeningChecklistItem {
        id: "SC-06",
        requirement: "Archive/XML bomb screening: entry count, uncompressed size, compression ratio, suspicious paths, DTD/XXE probes recorded.",
        required_before_commit: true,
    },
    ScreeningChecklistItem {
        id: "SC-07",
        requirement: "Adversarial/malformed fixtures placed in the quarantined parse-only set and never opened in desktop apps.",
        required_before_commit: true,
    },
    ScreeningChecklistItem {
        id: "SC-08",
        requirement: "Inspection notes/features recorded and manifest summary counts validated by the loader and xtask fixtures verify.",
        required_before_commit: true,
    },
];

/// Quarantine policy statements that apply to every wild corpus dataset.
pub const QUARANTINE_POLICY: &[&str] = &[
    "Adversarial-category fixtures are quarantined parse-only inputs under strict limits.",
    "Files under an adversarial path segment are quarantined even when categorized otherwise.",
    "VBA/macro-bearing files are parse/preserve-only; automatic macro execution is always forbidden.",
    "Quarantined fixtures are never opened in desktop Excel and never treated as semantic oracles.",
    "Fetch/reproduction scripts must be deterministic and verify hashes without network access during CI.",
];

/// Quarantine metadata for one fixture selected by the policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantineEntry {
    /// Fixture identifier.
    pub id: String,
    /// Corpus-relative path.
    pub local_path: String,
    /// Category token (`adversarial`, `vba`, etc.).
    pub category: &'static str,
    /// Human-readable reasons this fixture is quarantined/parse-only.
    pub reasons: Vec<String>,
    /// Always `true`: quarantined fixtures are parse-only.
    pub parse_only: bool,
}

/// Aggregate screening/quarantine counts for a validated manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreeningSummary {
    /// Total fixture count.
    pub total_files: usize,
    /// Number of fixtures selected for the quarantine/parse-only view.
    pub quarantined_files: usize,
    /// Number of adversarial-category/path fixtures.
    pub adversarial_files: usize,
    /// Number of VBA/macro-bearing fixtures (parse/preserve-only).
    pub macro_files: usize,
    /// Number of fixtures whose inspection recorded suspicious archive names.
    pub suspicious_name_files: usize,
    /// Whether every mandatory checklist item is present in the static
    /// checklist (sanity check for tooling).
    pub checklist_complete: bool,
}

/// Returns the static screening checklist.
#[must_use]
pub const fn screening_checklist() -> &'static [ScreeningChecklistItem] {
    SCREENING_CHECKLIST
}

/// Returns the quarantine policy statements.
#[must_use]
pub const fn quarantine_policy() -> &'static [&'static str] {
    QUARANTINE_POLICY
}

/// Returns deterministic quarantine/parse-only metadata for every fixture that
/// is adversarial, macro-bearing, or has suspicious archive entry names.
#[must_use]
pub fn quarantine_entries(manifest: &WildManifest) -> Vec<QuarantineEntry> {
    let mut entries = Vec::new();
    for file in &manifest.files {
        let mut reasons = Vec::new();
        if file.is_adversarial() {
            reasons.push("adversarial category/path (parse-only under strict limits)".to_owned());
        }
        if file.may_contain_macros() {
            reasons.push(
                "may contain VBA/macro content (parse/preserve-only, never auto-run)".to_owned(),
            );
        }
        if file.inspection.has_suspicious_names() {
            reasons.push(format!(
                "inspection recorded suspicious archive names: {}",
                file.inspection.suspicious_names.join(", ")
            ));
        }
        if !reasons.is_empty() {
            entries.push(quarantine_entry(file, reasons));
        }
    }
    entries
}

/// Returns quarantine metadata for a single fixture if it qualifies.
#[must_use]
pub fn quarantine_entry_for(file: &WildFile) -> Option<QuarantineEntry> {
    let mut reasons = Vec::new();
    if file.is_adversarial() {
        reasons.push("adversarial category/path (parse-only under strict limits)".to_owned());
    }
    if file.may_contain_macros() {
        reasons
            .push("may contain VBA/macro content (parse/preserve-only, never auto-run)".to_owned());
    }
    if file.inspection.has_suspicious_names() {
        reasons.push(format!(
            "inspection recorded suspicious archive names: {}",
            file.inspection.suspicious_names.join(", ")
        ));
    }
    if reasons.is_empty() {
        None
    } else {
        Some(quarantine_entry(file, reasons))
    }
}

/// Computes aggregate screening/quarantine counts for a manifest.
#[must_use]
pub fn screening_summary(manifest: &WildManifest) -> ScreeningSummary {
    let quarantined_files = quarantine_entries(manifest).len();
    let mut adversarial_files = 0usize;
    let mut macro_files = 0usize;
    let mut suspicious_name_files = 0usize;
    for file in &manifest.files {
        if file.is_adversarial() {
            adversarial_files += 1;
        }
        if file.may_contain_macros() {
            macro_files += 1;
        }
        if file.inspection.has_suspicious_names() {
            suspicious_name_files += 1;
        }
    }
    ScreeningSummary {
        total_files: manifest.files.len(),
        quarantined_files,
        adversarial_files,
        macro_files,
        suspicious_name_files,
        checklist_complete: SCREENING_CHECKLIST
            .iter()
            .all(|item| !item.id.is_empty() && !item.requirement.is_empty()),
    }
}

fn quarantine_entry(file: &WildFile, reasons: Vec<String>) -> QuarantineEntry {
    QuarantineEntry {
        id: file.id.clone(),
        local_path: file.local_path.clone(),
        category: file.category.as_str(),
        reasons,
        parse_only: true,
    }
}
