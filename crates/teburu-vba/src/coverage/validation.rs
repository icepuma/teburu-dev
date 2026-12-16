use super::{
    BTreeSet, CoverageAudit, CoverageAuditSample, CoverageCounts, CoverageError, CoverageStatus,
    CoverageSummary, InventoryDocument, InventoryEntry, LANGUAGE_SCHEMA, OBJECT_MODEL_JSON,
    OBJECT_MODEL_REQUIRED_CATEGORIES, OBJECT_MODEL_REQUIRED_ENTRIES, OBJECT_MODEL_SCHEMA,
    REPRESENTABILITY_MATRIX, RUNTIME_JSON, RUNTIME_SCHEMA, language_inventory,
    parse_inventory_json, validate_document,
};

/// Loads and validates the embedded runtime-library inventory.
///
/// # Errors
///
/// Returns [`CoverageError`] if embedded JSON or validation fails.
pub fn runtime_inventory() -> Result<InventoryDocument, CoverageError> {
    let document = parse_inventory_json(RUNTIME_JSON)?;
    validate_document(&document, RUNTIME_SCHEMA)?;
    Ok(document)
}

/// Loads and validates the embedded Excel object-model inventory.
///
/// # Errors
///
/// Returns [`CoverageError`] if embedded JSON, required scope, or matrix
/// validation fails.
pub fn object_model_inventory() -> Result<InventoryDocument, CoverageError> {
    let document = parse_inventory_json(OBJECT_MODEL_JSON)?;
    validate_document(&document, OBJECT_MODEL_SCHEMA)?;
    let categories: BTreeSet<&str> = document
        .entries
        .iter()
        .map(|entry| entry.category.as_str())
        .collect();
    for required in OBJECT_MODEL_REQUIRED_CATEGORIES {
        if !categories.contains(required) {
            return Err(CoverageError::MissingRequired((*required).to_string()));
        }
    }
    let names: BTreeSet<String> = document
        .entries
        .iter()
        .map(|entry| entry.name.to_lowercase())
        .collect();
    for required in OBJECT_MODEL_REQUIRED_ENTRIES {
        if !names.contains(&required.to_lowercase()) {
            return Err(CoverageError::MissingRequired((*required).to_string()));
        }
    }
    let matrix_rows: Vec<&InventoryEntry> = document
        .entries
        .iter()
        .filter(|entry| entry.kind == "matrix_row")
        .collect();
    if matrix_rows.len() != REPRESENTABILITY_MATRIX.len() {
        return Err(CoverageError::MissingRequired(format!(
            "representability matrix rows (expected {}, found {})",
            REPRESENTABILITY_MATRIX.len(),
            matrix_rows.len()
        )));
    }
    for row in &matrix_rows {
        if row.representation.trim().is_empty() || row.round_trip.trim().is_empty() {
            return Err(CoverageError::InvalidField {
                field: format!("{}.representation/round_trip", row.name),
                detail: "representability matrix entries require representation and round_trip"
                    .to_string(),
            });
        }
    }
    for entry in &document.entries {
        if matches!(
            entry.reason.as_str(),
            "os_sandbox" | "ui_automation" | "com_activex"
        ) && entry.status != CoverageStatus::SandboxBlockedByAdr
        {
            return Err(CoverageError::InvalidReason {
                name: entry.name.clone(),
                reason: entry.reason.clone(),
            });
        }
    }
    Ok(document)
}

/// Returns the canonical sorted runtime builtin function names handled by this crate.
#[must_use]
pub const fn runtime_builtin_names() -> &'static [&'static str] {
    crate::stdlib::builtin_function_names()
}

/// Validates runtime inventory entry/builtin consistency.
///
/// Every builtin handled by the runtime must have an inventory entry, and every
/// inventory function marked `supported` must be a known runtime builtin.
///
/// # Errors
///
/// Returns [`CoverageError`] on drift, duplicates, or invalid entries.
pub fn validate_runtime_inventory(
    document: &InventoryDocument,
    builtins: &[&str],
) -> Result<CoverageCounts, CoverageError> {
    let counts = validate_document(document, RUNTIME_SCHEMA)?;
    let mut normalized_builtins = BTreeSet::new();
    for builtin in builtins {
        if builtin.trim().is_empty() {
            return Err(CoverageError::InvalidField {
                field: "builtins".to_string(),
                detail: "empty builtin name".to_string(),
            });
        }
        let lower = builtin.to_lowercase();
        if !normalized_builtins.insert(lower.clone()) {
            return Err(CoverageError::DuplicateBuiltinName(builtin.to_string()));
        }
    }
    let inventory_names: BTreeSet<String> = document
        .entries
        .iter()
        .map(|entry| entry.name.to_lowercase())
        .collect();
    for builtin in &normalized_builtins {
        if !inventory_names.contains(builtin) {
            return Err(CoverageError::UnaccountedBuiltin(builtin.clone()));
        }
    }
    for entry in &document.entries {
        let lower = entry.name.to_lowercase();
        if entry.kind == "function"
            && entry.status == CoverageStatus::Supported
            && !normalized_builtins.contains(&lower)
        {
            return Err(CoverageError::UnknownSupportedBuiltin(entry.name.clone()));
        }
    }
    Ok(counts)
}

fn audit_sample(
    inventory: &'static str,
    entries: &[InventoryEntry],
    seed: &mut u64,
    count: usize,
) -> Vec<CoverageAuditSample> {
    let mut sample = Vec::new();
    if entries.is_empty() {
        return sample;
    }
    for _ in 0..count {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let index = usize::try_from(*seed % entries.len() as u64).unwrap_or(0);
        if let Some(entry) = entries.get(index) {
            sample.push(CoverageAuditSample {
                inventory,
                name: entry.name.clone(),
                status: entry.status,
                reason: entry.reason.clone(),
                capability: entry.capability.clone(),
                adr: entry.adr.clone(),
                source_url: entry.source_url.clone(),
                notes: entry.notes.clone(),
            });
        }
    }
    sample
}

/// Runs the deterministic M10-46 completeness audit over all embedded
/// inventories without touching the filesystem.
///
/// # Errors
///
/// Returns [`CoverageError`] if any embedded inventory is invalid, stale, or
/// contains an unexplained `not_started` entry.
pub fn audit_embedded_inventories() -> Result<CoverageAudit, CoverageError> {
    let summary = validate_embedded_inventories()?;
    let language = language_inventory()?;
    let runtime = runtime_inventory()?;
    let object_model = object_model_inventory()?;
    let not_started = summary.language.not_started
        + summary.runtime.not_started
        + summary.object_model.not_started;
    let mut sandbox_blocked_audited = 0usize;
    let mut capability_audited = 0usize;
    for (inventory, doc) in [
        ("language", &language),
        ("runtime-library", &runtime),
        ("object-model", &object_model),
    ] {
        for entry in &doc.entries {
            if entry.status == CoverageStatus::NotStarted {
                return Err(CoverageError::UnexplainedNotStarted {
                    inventory: inventory.to_owned(),
                    name: entry.name.clone(),
                });
            }
            if entry.notes.trim().is_empty() {
                return Err(CoverageError::InvalidField {
                    field: format!("{inventory}.{}.notes", entry.name),
                    detail: "audit requires non-empty notes/limitations".to_string(),
                });
            }
            if entry.status == CoverageStatus::SandboxBlockedByAdr {
                if !entry.adr.iter().any(|adr| adr == "ADR-0007") {
                    return Err(CoverageError::UnknownAdr {
                        name: entry.name.clone(),
                        adr: "missing ADR-0007 reference for sandbox_blocked_by_adr".to_string(),
                    });
                }
                sandbox_blocked_audited += 1;
            }
            if entry.status == CoverageStatus::InputOrCapabilityRequest
                && (entry.capability.trim().is_empty() || entry.notes.trim().is_empty())
            {
                return Err(CoverageError::InvalidField {
                    field: format!("{inventory}.{}.capability", entry.name),
                    detail: "capability entries require capability and note metadata".to_string(),
                });
            }
            if entry.status == CoverageStatus::InputOrCapabilityRequest {
                capability_audited += 1;
            }
        }
    }
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut sample = audit_sample("language", &language.entries, &mut seed, 6);
    sample.extend(audit_sample(
        "runtime-library",
        &runtime.entries,
        &mut seed,
        6,
    ));
    sample.extend(audit_sample(
        "object-model",
        &object_model.entries,
        &mut seed,
        8,
    ));
    let total_entries = summary.language.total + summary.runtime.total + summary.object_model.total;
    Ok(CoverageAudit {
        summary,
        total_entries,
        not_started,
        sandbox_blocked_audited,
        capability_audited,
        sample,
    })
}

fn check_no_embedded_not_started(
    inventory: &'static str,
    doc: &InventoryDocument,
) -> Result<(), CoverageError> {
    if let Some(entry) = doc
        .entries
        .iter()
        .find(|entry| entry.status == CoverageStatus::NotStarted)
    {
        return Err(CoverageError::UnexplainedNotStarted {
            inventory: inventory.to_owned(),
            name: entry.name.clone(),
        });
    }
    Ok(())
}

/// Validates all embedded inventories and runtime builtin consistency.
///
/// # Errors
///
/// Returns [`CoverageError`] on any inventory or consistency failure.
pub fn validate_embedded_inventories() -> Result<CoverageSummary, CoverageError> {
    let language_doc = language_inventory()?;
    check_no_embedded_not_started("language-inventory.json", &language_doc)?;
    let language = validate_document(&language_doc, LANGUAGE_SCHEMA)?;
    let runtime_doc = runtime_inventory()?;
    check_no_embedded_not_started("runtime-library-inventory.json", &runtime_doc)?;
    let runtime =
        validate_runtime_inventory(&runtime_doc, crate::stdlib::builtin_function_names())?;
    let object_doc = object_model_inventory()?;
    check_no_embedded_not_started("object-model-inventory.json", &object_doc)?;
    let object_model = validate_document(&object_doc, OBJECT_MODEL_SCHEMA)?;
    Ok(CoverageSummary {
        language,
        runtime,
        object_model,
    })
}

pub(super) fn md_cell(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
        .replace('|', "\\|")
        .trim()
        .to_string()
}
