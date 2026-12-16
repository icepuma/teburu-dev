use super::{
    BTreeMap, JsonMap, JsonValue, WildCategory, WildCorpusError, WildDatasetSummary,
    WildExcludedSource, WildFetchPolicy, WildFile, WildInspection, WildRedistributionPolicy,
    WildSource, invalid_field, is_lowercase_sha256, parse_string_array, validate_relative_path,
};

pub(super) fn validate_source(source: &WildSource, context: &str) -> Result<(), WildCorpusError> {
    if source.repo.trim().is_empty() {
        return Err(invalid_field(context, "repo", "repo must not be empty"));
    }
    if source.commit.trim().is_empty() {
        return Err(invalid_field(context, "commit", "commit must not be empty"));
    }
    if source.license.trim().is_empty() {
        return Err(invalid_field(
            context,
            "license",
            "license must not be empty",
        ));
    }
    if source.license_files.is_empty() {
        return Err(invalid_field(
            context,
            "license_files",
            "license_files must contain at least one file",
        ));
    }
    for license_file in &source.license_files {
        if license_file.trim().is_empty() {
            return Err(invalid_field(
                context,
                "license_files",
                "license file names must not be empty",
            ));
        }
        validate_relative_path(license_file).map_err(|reason| {
            invalid_field(
                context,
                "license_files",
                format!("unsafe license file path {license_file:?}: {reason}"),
            )
        })?;
    }
    Ok(())
}

pub(super) fn parse_sources(
    value: &JsonValue,
) -> Result<BTreeMap<String, WildSource>, WildCorpusError> {
    let map = expect_object(value, "sources")?;
    if map.is_empty() {
        return Err(invalid_field(
            "sources",
            "sources",
            "sources must contain at least one source",
        ));
    }
    let mut sources = BTreeMap::new();
    for (source_id, source_value) in map {
        if source_id.trim().is_empty() {
            return Err(invalid_field(
                "sources",
                "sources",
                "source keys must not be empty",
            ));
        }
        let context = format!("sources.{source_id}");
        let object = expect_object(source_value, &context)?;
        let repo = required_string(object, &context, "repo")?;
        let commit = required_string(object, &context, "commit")?;
        let license = required_string(object, &context, "license")?;
        let license_files_value = required(object, &context, "license_files")?;
        let license_files = parse_string_array(license_files_value, &context, true)?;
        let source = WildSource {
            repo,
            commit,
            license,
            license_files,
        };
        validate_source(&source, &context)?;
        sources.insert(source_id.clone(), source);
    }
    Ok(sources)
}

pub(super) fn parse_excluded_sources(
    value: &JsonValue,
) -> Result<Vec<WildExcludedSource>, WildCorpusError> {
    let array = value_as_array(value, "excluded_sources")?;
    let mut excluded = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let context = format!("excluded_sources[{index}]");
        let object = expect_object(item, &context)?;
        let name = required_string(object, &context, "name")?;
        let reason = required_string(object, &context, "reason")?;
        excluded.push(WildExcludedSource { name, reason });
    }
    Ok(excluded)
}

pub(super) fn parse_file(
    value: &JsonValue,
    index: usize,
    sources: &BTreeMap<String, WildSource>,
) -> Result<WildFile, WildCorpusError> {
    let base_context = format!("files[{index}]");
    let object = expect_object(value, &base_context)?;
    let id = required_string(object, &base_context, "id")?;
    let context = format!("files.{id}");
    let source = required_string(object, &context, "source")?;
    let category_token = required_string(object, &context, "category")?;
    let category =
        WildCategory::parse(&category_token).map_err(|_| WildCorpusError::UnknownCategory {
            context: context.clone(),
            category: category_token,
        })?;
    let local_path = required_string(object, &context, "local_path")?;
    if let Err(reason) = validate_relative_path(&local_path) {
        return Err(WildCorpusError::UnsafePath {
            id,
            local_path,
            reason,
        });
    }
    let repo_path = required_string(object, &context, "repo_path")?;
    let url = required_string(object, &context, "url")?;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(invalid_field(
            &context,
            "url",
            "url must use http:// or https://",
        ));
    }
    let bytes = required_u64(object, &context, "bytes")?;
    let sha256 = required_string(object, &context, "sha256")?;
    if !is_lowercase_sha256(&sha256) {
        return Err(invalid_field(
            &context,
            "sha256",
            "must be exactly 64 lowercase hexadecimal characters",
        ));
    }
    let license = required_string(object, &context, "license")?;
    let commit = required_string(object, &context, "commit")?;
    let features_value = required(object, &context, "features")?;
    let features = parse_string_array(features_value, &context, true)?;
    let inspection_value = required(object, &context, "inspection")?;
    let inspection = parse_inspection(inspection_value, &context)?;

    if !sources.contains_key(&source) {
        return Err(WildCorpusError::UnknownSource { id, source });
    }

    let redistribution = match object.get("redistribution") {
        Some(value) => Some(parse_redistribution_policy(
            value,
            &format!("{context}.redistribution"),
        )?),
        None => None,
    };
    let fetch_policy = match object
        .get("fetch_policy")
        .or_else(|| object.get("fetchPolicy"))
    {
        Some(value) => Some(parse_fetch_policy(
            value,
            &format!("{context}.fetch_policy"),
        )?),
        None => None,
    };

    Ok(WildFile {
        id,
        source,
        category,
        local_path,
        repo_path,
        url,
        bytes,
        sha256,
        license,
        commit,
        features,
        inspection,
        redistribution,
        fetch_policy,
    })
}

fn parse_inspection(
    value: &JsonValue,
    file_context: &str,
) -> Result<WildInspection, WildCorpusError> {
    let context = format!("{file_context}.inspection");
    let object = expect_object(value, &context)?;
    let container = optional_string(object, &context, "container")?;
    let zip_entries = optional_u64(object, &context, "zip_entries")?;
    let zip_uncompressed_bytes = optional_u64(object, &context, "zip_uncompressed_bytes")?;
    let suspicious_names = match object.get("suspicious_names") {
        Some(value) => parse_string_array(value, &context, false)?,
        None => Vec::new(),
    };
    let has_vba_project = optional_bool(object, &context, "has_vba_project")?;
    let zip_error = optional_string(object, &context, "zip_error")?;
    let magic = optional_string(object, &context, "magic")?;
    let notes = optional_string(object, &context, "notes")?;
    Ok(WildInspection {
        container,
        zip_entries,
        zip_uncompressed_bytes,
        suspicious_names,
        has_vba_project,
        zip_error,
        magic,
        notes,
    })
}

pub(super) fn parse_summary(value: &JsonValue) -> Result<WildDatasetSummary, WildCorpusError> {
    let object = expect_object(value, "summary")?;
    let file_count_u64 = required_u64(object, "summary", "file_count")?;
    let file_count = usize::try_from(file_count_u64)
        .map_err(|_| invalid_field("summary", "file_count", "file_count does not fit in usize"))?;
    let total_bytes = required_u64(object, "summary", "total_bytes")?;
    let by_source_value = required(object, "summary", "by_source")?;
    let by_source_object = expect_object(by_source_value, "summary.by_source")?;
    let mut by_source = BTreeMap::new();
    for (source, count_value) in by_source_object {
        if source.trim().is_empty() {
            return Err(invalid_field(
                "summary.by_source",
                "by_source",
                "source keys must not be empty",
            ));
        }
        let count = json_usize(count_value, "summary.by_source", source)?;
        by_source.insert(source.clone(), count);
    }
    let by_category_value = required(object, "summary", "by_category")?;
    let by_category_object = expect_object(by_category_value, "summary.by_category")?;
    let mut by_category = BTreeMap::new();
    for (category_token, count_value) in by_category_object {
        let category =
            WildCategory::parse(category_token).map_err(|_| WildCorpusError::UnknownCategory {
                context: "summary.by_category".to_owned(),
                category: category_token.clone(),
            })?;
        let count = json_usize(count_value, "summary.by_category", category_token)?;
        if by_category.insert(category, count).is_some() {
            return Err(invalid_field(
                "summary.by_category",
                "by_category",
                "category keys must not normalize to duplicates",
            ));
        }
    }
    Ok(WildDatasetSummary {
        file_count,
        total_bytes,
        by_source,
        by_category,
    })
}

pub(super) fn parse_redistribution_policy(
    value: &JsonValue,
    context: &str,
) -> Result<WildRedistributionPolicy, WildCorpusError> {
    let token = policy_token(value, context)?;
    WildRedistributionPolicy::parse(&token).map_err(|err| match err {
        WildCorpusError::InvalidField { message, .. } => {
            invalid_field(context, "redistribution", message)
        }
        other => other,
    })
}

pub(super) fn parse_fetch_policy(
    value: &JsonValue,
    context: &str,
) -> Result<WildFetchPolicy, WildCorpusError> {
    let token = policy_token(value, context)?;
    WildFetchPolicy::parse(&token).map_err(|err| match err {
        WildCorpusError::InvalidField { message, .. } => {
            invalid_field(context, "fetch_policy", message)
        }
        other => other,
    })
}

fn policy_token(value: &JsonValue, context: &str) -> Result<String, WildCorpusError> {
    match value {
        JsonValue::String(text) => {
            if text.trim().is_empty() {
                return Err(invalid_field(
                    context,
                    "policy",
                    "policy token must not be empty",
                ));
            }
            Ok(text.clone())
        }
        JsonValue::Object(object) => {
            for key in ["policy", "status", "mode", "value"] {
                if let Some(token) = object.get(key) {
                    if let Some(text) = token.as_str() {
                        if text.trim().is_empty() {
                            return Err(invalid_field(
                                context,
                                key,
                                "policy token must not be empty",
                            ));
                        }
                        return Ok(text.to_owned());
                    }
                    return Err(invalid_field(context, key, "policy token must be a string"));
                }
            }
            Err(invalid_field(
                context,
                "policy",
                "object policy metadata requires one of policy/status/mode/value",
            ))
        }
        _ => Err(invalid_field(
            context,
            "policy",
            "expected a policy string or object",
        )),
    }
}

pub(super) fn required<'a>(
    object: &'a JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<&'a JsonValue, WildCorpusError> {
    object
        .get(field)
        .ok_or_else(|| WildCorpusError::MissingField {
            context: context.to_owned(),
            field: field.to_owned(),
        })
}

pub(super) fn expect_object<'a>(
    value: &'a JsonValue,
    context: &str,
) -> Result<&'a JsonMap<String, JsonValue>, WildCorpusError> {
    value
        .as_object()
        .ok_or_else(|| invalid_field(context, "value", "expected a JSON object"))
}

pub(super) fn value_as_array<'a>(
    value: &'a JsonValue,
    context: &str,
) -> Result<&'a [JsonValue], WildCorpusError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| invalid_field(context, "value", "expected a JSON array"))
}

pub(super) fn required_string(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<String, WildCorpusError> {
    let value = required(object, context, field)?;
    let Some(text) = value.as_str() else {
        return Err(invalid_field(context, field, "expected a string"));
    };
    if text.trim().is_empty() {
        return Err(invalid_field(context, field, "must not be empty"));
    }
    Ok(text.to_owned())
}

fn optional_string(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<Option<String>, WildCorpusError> {
    match object.get(field) {
        None => Ok(None),
        Some(value) => {
            let Some(text) = value.as_str() else {
                return Err(invalid_field(context, field, "expected a string"));
            };
            if text.trim().is_empty() {
                return Err(invalid_field(
                    context,
                    field,
                    "must not be empty when present",
                ));
            }
            Ok(Some(text.to_owned()))
        }
    }
}

fn optional_bool(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<Option<bool>, WildCorpusError> {
    match object.get(field) {
        None => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| invalid_field(context, field, "expected a boolean")),
    }
}

fn required_u64(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<u64, WildCorpusError> {
    let value = required(object, context, field)?;
    json_u64(value, context, field)
}

fn optional_u64(
    object: &JsonMap<String, JsonValue>,
    context: &str,
    field: &str,
) -> Result<Option<u64>, WildCorpusError> {
    match object.get(field) {
        None => Ok(None),
        Some(value) => json_u64(value, context, field).map(Some),
    }
}

fn json_u64(value: &JsonValue, context: &str, field: &str) -> Result<u64, WildCorpusError> {
    const MAX_EXACT_INTEGER: u64 = 9_007_199_254_740_992;
    const MAX_EXACT_INTEGER_F64: f64 = 9_007_199_254_740_992.0;
    let Some(number) = value.as_number() else {
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer",
        ));
    };
    if let Some(raw) = number.as_u64() {
        if raw <= MAX_EXACT_INTEGER {
            return Ok(raw);
        }
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer within exact JSON range",
        ));
    }
    if let Some(raw) = number.as_i64() {
        if let Ok(raw) = u64::try_from(raw)
            && raw <= MAX_EXACT_INTEGER
        {
            return Ok(raw);
        }
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer within exact JSON range",
        ));
    }
    let Some(raw) = number.as_f64() else {
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer",
        ));
    };
    if !raw.is_finite() || raw < 0.0 || raw.fract() != 0.0 || raw > MAX_EXACT_INTEGER_F64 {
        return Err(invalid_field(
            context,
            field,
            "expected a non-negative integer within exact JSON range",
        ));
    }
    Ok(raw as u64)
}

fn json_usize(value: &JsonValue, context: &str, field: &str) -> Result<usize, WildCorpusError> {
    let raw = json_u64(value, context, field)?;
    usize::try_from(raw).map_err(|_| invalid_field(context, field, "integer does not fit in usize"))
}
