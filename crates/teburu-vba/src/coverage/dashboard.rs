use super::{
    BTreeMap, CoverageCounts, CoverageError, CoverageStatus, InventoryDocument, InventoryEntry,
    LANGUAGE_DASHBOARD, OBJECT_MODEL_DASHBOARD, RUNTIME_DASHBOARD, language_inventory, md_cell,
    object_model_inventory, runtime_inventory, validate_document,
};

fn md_link(label: &str, url: &str) -> String {
    format!("[{label}]({url})")
}

/// Renders a deterministic Markdown dashboard for an inventory document.
///
/// # Errors
///
/// Returns [`CoverageError`] when the document is invalid.
pub fn render_dashboard(
    document: &InventoryDocument,
    title: &str,
    inventory_file: &str,
    detail_doc: &str,
) -> Result<String, CoverageError> {
    let counts = validate_document(document, &document.schema)?;
    let mut out = String::new();
    out.push_str(&format!("# {title}\n\n"));
    out.push_str(&format!(
        "> Generated deterministically from `crates/teburu-vba/data/{inventory_file}` (schema `{}`). Do not edit by hand; regenerate with `cargo run -p teburu-vba --bin vba-inventory -- render`.\n",
        document.schema
    ));
    let detail_url = format!("../../../docs/vba/{detail_doc}");
    out.push_str(&format!(
        "> Detailed coverage notes: [{detail_doc}]({detail_url}). JSON inventory: [{inventory_file}]({inventory_file}).\n\n",
    ));
    out.push_str("## Source baseline\n\n");
    out.push_str(&format!(
        "- **Title:** {}\n",
        md_cell(&document.source.title)
    ));
    out.push_str(&format!(
        "- **Retrieved:** {}\n",
        md_cell(&document.source.retrieved)
    ));
    out.push_str(&format!(
        "- **Baseline:** {}\n",
        md_cell(&document.source.baseline)
    ));
    out.push_str(&format!(
        "- **Source set SHA-256:** `{}`\n",
        document.source.source_set_sha256
    ));
    out.push_str("- **Source URLs:**\n");
    for url in &document.source.urls {
        out.push_str(&format!("  - <{url}>\n"));
    }
    out.push_str(&format!(
        "- **Retrieval notes:** {}\n\n",
        md_cell(&document.source.retrieval_notes)
    ));
    out.push_str("## Status totals\n\n");
    out.push_str("| Status | Count |\n|---|---:|\n");
    for status in [
        CoverageStatus::Supported,
        CoverageStatus::InputOrCapabilityRequest,
        CoverageStatus::SandboxBlockedByAdr,
        CoverageStatus::NotStarted,
        CoverageStatus::ConformancePending,
    ] {
        out.push_str(&format!(
            "| `{}` | {} |\n",
            status.as_str(),
            counts.get(status)
        ));
    }
    out.push_str(&format!("| **total** | **{}** |\n\n", counts.total));
    out.push_str("## Family / category counts\n\n");
    out.push_str("| Category | Total | supported | input_or_capability_request | sandbox_blocked_by_adr | not_started | conformance_pending | Detail |\n|---|---:|---:|---:|---:|---:|---:|---|\n");
    let mut by_category: BTreeMap<&str, Vec<&InventoryEntry>> = BTreeMap::new();
    for entry in &document.entries {
        by_category
            .entry(entry.category.as_str())
            .or_default()
            .push(entry);
    }
    for (category, entries) in &by_category {
        let category_counts = CoverageCounts::from_entries(
            &entries
                .iter()
                .map(|entry| (*entry).clone())
                .collect::<Vec<_>>(),
        );
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} | {} | {} |\n",
            md_cell(category),
            category_counts.total,
            category_counts.supported,
            category_counts.input_or_capability_request,
            category_counts.sandbox_blocked_by_adr,
            category_counts.not_started,
            category_counts.conformance_pending,
            md_link("detail", &detail_url),
        ));
    }
    out.push_str("\n## Entries by family\n\n");
    for (category, entries) in &by_category {
        out.push_str(&format!("### Family `{category}`\n\n"));
        out.push_str(&format!(
            "Entries: {} · [family detail notes]({detail_url}) · [JSON inventory]({inventory_file})\n\n",
            entries.len()
        ));
        out.push_str("| Entry | Kind | Status | Reason | Volatility / Host | Capability | ADR | Representation / Round-trip | Notes | Links |\n|---|---|---|---|---|---|---|---|---|---|\n");
        for entry in entries {
            let host = if entry.host_dependency.is_empty() || entry.host_dependency == "none" {
                md_cell(&entry.volatility)
            } else {
                format!(
                    "{} / {}",
                    md_cell(&entry.volatility),
                    md_cell(&entry.host_dependency)
                )
            };
            let adr = if entry.adr.is_empty() {
                "-".to_string()
            } else {
                md_cell(&entry.adr.join(", "))
            };
            let rep = if entry.representation.is_empty() && entry.round_trip.is_empty() {
                "-".to_string()
            } else {
                format!(
                    "{} / {}",
                    md_cell(&entry.representation),
                    md_cell(&entry.round_trip)
                )
            };
            let mut links = vec![
                md_link("json", inventory_file),
                md_link("detail", &detail_url),
            ];
            if !entry.source_url.is_empty() {
                links.push(md_link("source", &entry.source_url));
            }
            out.push_str(&format!(
                "| {} | {} | `{}` | {} | {} | {} | {} | {} | {} | {} |\n",
                md_cell(&entry.name),
                md_cell(&entry.kind),
                entry.status.as_str(),
                if entry.reason.is_empty() {
                    "-".to_string()
                } else {
                    md_cell(&entry.reason)
                },
                host,
                if entry.capability.is_empty() {
                    "-".to_string()
                } else {
                    md_cell(&entry.capability)
                },
                adr,
                rep,
                md_cell(&entry.notes),
                links.join(" "),
            ));
        }
        out.push('\n');
    }
    Ok(out)
}

/// Renders the expected language dashboard Markdown.
///
/// # Errors
///
/// Returns [`CoverageError`] if the embedded inventory is invalid.
pub fn expected_language_dashboard() -> Result<String, CoverageError> {
    let document = language_inventory()?;
    render_dashboard(
        &document,
        "VBA language coverage dashboard",
        "language-inventory.json",
        "language-coverage.md",
    )
}

/// Renders the expected runtime-library dashboard Markdown.
///
/// # Errors
///
/// Returns [`CoverageError`] if the embedded inventory is invalid.
pub fn expected_runtime_dashboard() -> Result<String, CoverageError> {
    let document = runtime_inventory()?;
    render_dashboard(
        &document,
        "VBA runtime-library coverage dashboard",
        "runtime-library-inventory.json",
        "runtime-library-coverage.md",
    )
}

/// Renders the expected object-model dashboard Markdown.
///
/// # Errors
///
/// Returns [`CoverageError`] if the embedded inventory is invalid.
pub fn expected_object_model_dashboard() -> Result<String, CoverageError> {
    let document = object_model_inventory()?;
    render_dashboard(
        &document,
        "VBA Excel object-model coverage dashboard",
        "object-model-inventory.json",
        "object-model-matrix.md",
    )
}

/// Checks that checked-in dashboards match deterministic render output.
///
/// # Errors
///
/// Returns [`CoverageError::DashboardDrift`] if a dashboard is stale.
pub fn check_checked_in_dashboards() -> Result<(), CoverageError> {
    if expected_language_dashboard()? != LANGUAGE_DASHBOARD {
        return Err(CoverageError::DashboardDrift(
            "language-dashboard.md".to_string(),
        ));
    }
    if expected_runtime_dashboard()? != RUNTIME_DASHBOARD {
        return Err(CoverageError::DashboardDrift(
            "runtime-library-dashboard.md".to_string(),
        ));
    }
    if expected_object_model_dashboard()? != OBJECT_MODEL_DASHBOARD {
        return Err(CoverageError::DashboardDrift(
            "object-model-dashboard.md".to_string(),
        ));
    }
    Ok(())
}
