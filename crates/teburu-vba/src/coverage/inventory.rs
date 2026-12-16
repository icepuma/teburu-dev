use super::{
    ALLOWED_ADRS, ALLOWED_REASONS, ALLOWED_STATUSES, BTreeMap, BTreeSet, CoverageCounts,
    CoverageError, CoverageStatus, InventoryDocument, InventoryEntry, InventorySource, JsonParser,
    JsonValue, LANGUAGE_JSON, LANGUAGE_SCHEMA, MAX_INVENTORY_JSON_BYTES, OBJECT_MODEL_SCHEMA,
    RUNTIME_SCHEMA,
};

fn parse_json(input: &str) -> Result<JsonValue, CoverageError> {
    if input.len() > MAX_INVENTORY_JSON_BYTES {
        return Err(CoverageError::InvalidJson(format!(
            "inventory JSON exceeds {MAX_INVENTORY_JSON_BYTES} bytes"
        )));
    }
    JsonParser::new(input).parse_root()
}

fn require_field<'a>(
    object: &'a BTreeMap<String, JsonValue>,
    key: &str,
    context: &str,
) -> Result<&'a JsonValue, CoverageError> {
    object.get(key).ok_or_else(|| CoverageError::InvalidField {
        field: format!("{context}.{key}"),
        detail: "required field is missing".to_string(),
    })
}

fn field_string(
    object: &BTreeMap<String, JsonValue>,
    key: &str,
    context: &str,
) -> Result<String, CoverageError> {
    match require_field(object, key, context)? {
        JsonValue::String(text) => Ok(text.clone()),
        _ => Err(CoverageError::InvalidField {
            field: format!("{context}.{key}"),
            detail: "expected a string".to_string(),
        }),
    }
}

fn optional_string(
    object: &BTreeMap<String, JsonValue>,
    key: &str,
    context: &str,
) -> Result<String, CoverageError> {
    match object.get(key) {
        None | Some(JsonValue::Null) => Ok(String::new()),
        Some(JsonValue::String(text)) => Ok(text.clone()),
        Some(_) => Err(CoverageError::InvalidField {
            field: format!("{context}.{key}"),
            detail: "expected a string".to_string(),
        }),
    }
}

fn string_array(
    object: &BTreeMap<String, JsonValue>,
    key: &str,
    context: &str,
) -> Result<Vec<String>, CoverageError> {
    match require_field(object, key, context)? {
        JsonValue::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (index, item) in items.iter().enumerate() {
                match item {
                    JsonValue::String(text) => out.push(text.clone()),
                    _ => {
                        return Err(CoverageError::InvalidField {
                            field: format!("{context}.{key}[{index}]"),
                            detail: "expected a string".to_string(),
                        });
                    }
                }
            }
            Ok(out)
        }
        _ => Err(CoverageError::InvalidField {
            field: format!("{context}.{key}"),
            detail: "expected an array".to_string(),
        }),
    }
}

fn parse_source(value: &JsonValue) -> Result<InventorySource, CoverageError> {
    let JsonValue::Object(object) = value else {
        return Err(CoverageError::InvalidField {
            field: "source".to_string(),
            detail: "expected an object".to_string(),
        });
    };
    let source = InventorySource {
        title: field_string(object, "title", "source")?,
        urls: string_array(object, "urls", "source")?,
        retrieved: field_string(object, "retrieved", "source")?,
        baseline: field_string(object, "baseline", "source")?,
        retrieval_notes: field_string(object, "retrieval_notes", "source")?,
        source_set_sha256: field_string(object, "source_set_sha256", "source")?,
    };
    if source.title.trim().is_empty() {
        return Err(CoverageError::InvalidSource(
            "title must be non-empty".to_string(),
        ));
    }
    if source.urls.is_empty() {
        return Err(CoverageError::InvalidSource(
            "at least one source URL is required".to_string(),
        ));
    }
    for url in &source.urls {
        if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() > 2048 {
            return Err(CoverageError::InvalidSource(format!(
                "invalid source URL '{url}'"
            )));
        }
    }
    if source.retrieved.trim().is_empty() || source.retrieved.len() != 10 {
        return Err(CoverageError::InvalidSource(
            "retrieved date must be ISO YYYY-MM-DD".to_string(),
        ));
    }
    if source.baseline.trim().is_empty() {
        return Err(CoverageError::InvalidSource(
            "baseline/version description is required".to_string(),
        ));
    }
    if source.retrieval_notes.trim().is_empty() {
        return Err(CoverageError::InvalidSource(
            "retrieval notes/limitations are required".to_string(),
        ));
    }
    if source.source_set_sha256.len() != 64
        || !source
            .source_set_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(CoverageError::InvalidSource(
            "source_set_sha256 must be 64 lowercase hex characters".to_string(),
        ));
    }
    Ok(source)
}

fn parse_entry(value: &JsonValue, index: usize) -> Result<InventoryEntry, CoverageError> {
    let JsonValue::Object(object) = value else {
        return Err(CoverageError::InvalidField {
            field: format!("entries[{index}]"),
            detail: "expected an object".to_string(),
        });
    };
    let context = format!("entries[{index}]");
    let status_text = field_string(object, "status", &context)?;
    let status = CoverageStatus::parse(&status_text)
        .ok_or_else(|| CoverageError::UnknownStatus(status_text.clone()))?;
    Ok(InventoryEntry {
        name: field_string(object, "name", &context)?,
        kind: field_string(object, "kind", &context)?,
        category: field_string(object, "category", &context)?,
        status,
        volatility: optional_string(object, "volatility", &context)?,
        host_dependency: optional_string(object, "host_dependency", &context)?,
        capability: optional_string(object, "capability", &context)?,
        adr: match object.get("adr") {
            None | Some(JsonValue::Null) => Vec::new(),
            Some(_) => string_array(object, "adr", &context)?,
        },
        reason: optional_string(object, "reason", &context)?,
        notes: optional_string(object, "notes", &context)?,
        source_url: optional_string(object, "source_url", &context)?,
        representation: optional_string(object, "representation", &context)?,
        round_trip: optional_string(object, "round_trip", &context)?,
    })
}

/// Parses an inventory JSON document with deterministic structural validation.
///
/// # Errors
///
/// Returns [`CoverageError`] for malformed JSON, invalid/missing fields,
/// unknown statuses/reasons/ADRs, or duplicate entry names.
pub fn parse_inventory_json(json: &str) -> Result<InventoryDocument, CoverageError> {
    let root = parse_json(json)?;
    let JsonValue::Object(object) = root else {
        return Err(CoverageError::InvalidField {
            field: "$".to_string(),
            detail: "inventory root must be an object".to_string(),
        });
    };
    let schema = field_string(&object, "schema", "$")?;
    let source = parse_source(require_field(&object, "source", "$")?)?;
    let allowed_statuses = match object.get("allowed_statuses") {
        None => ALLOWED_STATUSES.iter().map(|s| (*s).to_string()).collect(),
        Some(_) => string_array(&object, "allowed_statuses", "$")?,
    };
    let allowed_reasons = match object.get("allowed_reasons") {
        None => ALLOWED_REASONS.iter().map(|s| (*s).to_string()).collect(),
        Some(_) => string_array(&object, "allowed_reasons", "$")?,
    };
    let allowed_adrs = match object.get("allowed_adrs") {
        None => ALLOWED_ADRS.iter().map(|s| (*s).to_string()).collect(),
        Some(_) => string_array(&object, "allowed_adrs", "$")?,
    };
    let entries_value = require_field(&object, "entries", "$")?;
    let JsonValue::Array(items) = entries_value else {
        return Err(CoverageError::InvalidField {
            field: "$.entries".to_string(),
            detail: "expected an array".to_string(),
        });
    };
    let mut entries = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        entries.push(parse_entry(item, index)?);
    }
    let document = InventoryDocument {
        schema,
        source,
        allowed_statuses,
        allowed_reasons,
        allowed_adrs,
        entries,
    };
    validate_document(&document, &document.schema)?;
    Ok(document)
}

fn is_valid_adr(text: &str) -> bool {
    ALLOWED_ADRS.contains(&text)
}

/// Validates an already-parsed inventory document and returns status counts.
///
/// # Errors
///
/// Returns [`CoverageError`] when schema/source/entries violate invariants or
/// contain unknown statuses/reasons/ADRs.
pub fn validate_document(
    document: &InventoryDocument,
    expected_schema: &str,
) -> Result<CoverageCounts, CoverageError> {
    if document.schema != expected_schema
        || !matches!(
            expected_schema,
            LANGUAGE_SCHEMA | RUNTIME_SCHEMA | OBJECT_MODEL_SCHEMA
        )
    {
        return Err(CoverageError::SchemaMismatch {
            expected: expected_schema.to_string(),
            found: document.schema.clone(),
        });
    }
    if document.source.title.trim().is_empty()
        || document.source.urls.is_empty()
        || document.source.retrieved.len() != 10
        || document.source.baseline.trim().is_empty()
        || document.source.retrieval_notes.trim().is_empty()
        || document.source.source_set_sha256.len() != 64
    {
        return Err(CoverageError::InvalidSource(
            "source metadata is incomplete".to_string(),
        ));
    }
    if document.entries.is_empty() {
        return Err(CoverageError::InvalidField {
            field: "entries".to_string(),
            detail: "inventory must contain at least one entry".to_string(),
        });
    }
    // Validate allowed metadata lists themselves (if present in document).
    for status in &document.allowed_statuses {
        if CoverageStatus::parse(status).is_none() {
            return Err(CoverageError::UnknownStatus(status.clone()));
        }
    }
    for reason in &document.allowed_reasons {
        if !ALLOWED_REASONS.contains(&reason.as_str()) {
            return Err(CoverageError::InvalidReason {
                name: "<allowed_reasons>".to_string(),
                reason: reason.clone(),
            });
        }
    }
    for adr in &document.allowed_adrs {
        if !is_valid_adr(adr) {
            return Err(CoverageError::UnknownAdr {
                name: "<allowed_adrs>".to_string(),
                adr: adr.clone(),
            });
        }
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for entry in &document.entries {
        let name = entry.name.trim();
        if name.is_empty() || name.len() > 512 {
            return Err(CoverageError::InvalidField {
                field: "entries[].name".to_string(),
                detail: "entry name must be 1..=512 non-blank characters".to_string(),
            });
        }
        if entry.kind.trim().is_empty() || entry.category.trim().is_empty() {
            return Err(CoverageError::InvalidField {
                field: format!("{}.{}.kind/category", document.schema, name),
                detail: "kind and category must be non-empty".to_string(),
            });
        }
        if entry.notes.trim().is_empty() {
            return Err(CoverageError::InvalidField {
                field: format!("{}.{}.notes", document.schema, name),
                detail: "notes must be non-empty".to_string(),
            });
        }
        let key = name.to_lowercase();
        if !seen.insert(key) {
            return Err(CoverageError::DuplicateName {
                inventory: document.schema.clone(),
                name: entry.name.clone(),
            });
        }
        match entry.status {
            CoverageStatus::Supported => {
                if !entry.reason.is_empty() {
                    return Err(CoverageError::InvalidReason {
                        name: entry.name.clone(),
                        reason: entry.reason.clone(),
                    });
                }
            }
            _ => {
                if !ALLOWED_REASONS.contains(&entry.reason.as_str()) {
                    return Err(CoverageError::InvalidReason {
                        name: entry.name.clone(),
                        reason: entry.reason.clone(),
                    });
                }
            }
        }
        for adr in &entry.adr {
            if !is_valid_adr(adr) {
                return Err(CoverageError::UnknownAdr {
                    name: entry.name.clone(),
                    adr: adr.clone(),
                });
            }
        }
        if entry.status == CoverageStatus::SandboxBlockedByAdr
            && !entry.adr.iter().any(|adr| adr == "ADR-0007")
        {
            return Err(CoverageError::UnknownAdr {
                name: entry.name.clone(),
                adr: "missing ADR-0007 reference for sandbox_blocked_by_adr".to_string(),
            });
        }
        if entry.status == CoverageStatus::InputOrCapabilityRequest
            && entry.capability.trim().is_empty()
            && entry.host_dependency.trim().is_empty()
        {
            return Err(CoverageError::InvalidField {
                field: format!("{}.{}.capability", document.schema, name),
                detail: "input_or_capability_request entries require capability/host notes"
                    .to_string(),
            });
        }
        if let Some(ch) = entry
            .notes
            .chars()
            .find(|ch| ch.is_control() && *ch != '\n' && *ch != '\t')
        {
            return Err(CoverageError::InvalidField {
                field: format!("{}.{}.notes", document.schema, name),
                detail: format!("notes contain control character U+{:04X}", ch as u32),
            });
        }
    }
    Ok(CoverageCounts::from_entries(&document.entries))
}

/// Loads and validates the embedded language inventory.
///
/// # Errors
///
/// Returns [`CoverageError`] if embedded JSON or validation fails.
pub fn language_inventory() -> Result<InventoryDocument, CoverageError> {
    let document = parse_inventory_json(LANGUAGE_JSON)?;
    validate_document(&document, LANGUAGE_SCHEMA)?;
    for category in ["statements", "operators", "types", "errors", "options"] {
        let has_category = document.entries.iter().any(|entry| {
            entry.category == category
                || (category == "errors" && entry.kind == "feature" && entry.name.contains("Error"))
        });
        if !has_category {
            return Err(CoverageError::MissingRequired(format!(
                "language category '{category}'"
            )));
        }
    }
    Ok(document)
}
