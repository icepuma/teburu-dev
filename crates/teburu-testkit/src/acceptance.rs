//! Deferred Excel acceptance pack metadata (M3-30/M8-18).
//!
//! Real desktop Excel is not available in this environment, so the acceptance
//! pack is maintained as machine-readable JSON under
//! `crates/teburu-testkit/testdata/excel_acceptance_pack.json` and is always
//! marked **unexecuted** and **not Excel-validated**. A future Office.js or
//! desktop COM harness can consume this manifest to record evidence against
//! the checklist items.
//!
//! No fixture content is opened, extracted, or executed by this module; it
//! only parses checked-in JSON metadata using `teburu-wire`'s strict JSON
//! parser.

use std::fmt;

use teburu_wire::json::{JsonLimits, JsonValue, parse_bytes};

/// Schema identifier of the deferred Excel acceptance pack.
pub const EXCEL_ACCEPTANCE_PACK_SCHEMA: &str = "teburu.excel-acceptance-pack.v1";

/// Checked-in deferred Excel acceptance pack JSON.
pub const EXCEL_ACCEPTANCE_PACK_JSON: &str = include_str!("../testdata/excel_acceptance_pack.json");

/// Whether real Excel acceptance has been executed in this environment.
///
/// Always `false`: desktop Excel acceptance remains deferred.
pub const EXCEL_ACCEPTANCE_EXECUTED: bool = false;

/// Whether results may be labeled "Excel-validated".
///
/// Always `false`; only real Excel execution of the pack can change this.
pub const EXCEL_VALIDATED: bool = false;

/// Typed error returned when parsing the acceptance pack manifest fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptancePackError {
    /// The checked-in JSON failed strict JSON parsing.
    Json(String),
    /// The schema identifier was not [`EXCEL_ACCEPTANCE_PACK_SCHEMA`].
    Schema {
        /// Actual schema value.
        actual: String,
    },
    /// A required field was missing or had the wrong type.
    InvalidField {
        /// Context path inside the JSON document.
        context: String,
        /// Human explanation.
        message: String,
    },
    /// A case was marked executed or the pack claimed Excel validation.
    InvalidAcceptanceState {
        /// Human explanation.
        message: String,
    },
}

impl fmt::Display for AcceptancePackError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(message) => write!(formatter, "invalid acceptance-pack JSON: {message}"),
            Self::Schema { actual } => write!(
                formatter,
                "unsupported acceptance-pack schema {actual:?}; expected {EXCEL_ACCEPTANCE_PACK_SCHEMA:?}"
            ),
            Self::InvalidField { context, message } => {
                write!(formatter, "{context}: {message}")
            }
            Self::InvalidAcceptanceState { message } => {
                write!(formatter, "invalid acceptance state: {message}")
            }
        }
    }
}

impl std::error::Error for AcceptancePackError {}

/// One deferred Excel acceptance case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceCase {
    /// Stable case identifier (for example `ea-001`).
    pub id: String,
    /// Human-readable title.
    pub title: String,
    /// `synthetic` or `wild`.
    pub fixture_kind: String,
    /// Synthetic builder/test reference or wild corpus-relative path.
    pub fixture_ref: String,
    /// Wild-corpus manifest fixture id, when the case is a wild fixture.
    pub manifest_id: Option<String>,
    /// Feature tags exercised by the case.
    pub features: Vec<String>,
    /// Checklist check identifiers to execute.
    pub checks: Vec<String>,
    /// Whether the check has been executed in real Excel (must be `false`).
    pub executed: bool,
}

/// Parsed deferred Excel acceptance pack manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcelAcceptancePack {
    /// Schema identifier.
    pub schema: String,
    /// Overall status token (must be `unexecuted`).
    pub status: String,
    /// Whether results are Excel-validated (must be `false`).
    pub excel_validated: bool,
    /// Policy statements.
    pub policy: Vec<String>,
    /// Checklist descriptions keyed by check id.
    pub checks: Vec<(String, String)>,
    /// Optional harness descriptions/scripts (all unexecuted).
    pub harnesses: Vec<String>,
    /// Acceptance cases.
    pub cases: Vec<AcceptanceCase>,
}

impl ExcelAcceptancePack {
    /// Parses the checked-in deferred acceptance pack.
    ///
    /// # Errors
    ///
    /// Returns [`AcceptancePackError`] if the checked-in JSON is malformed or
    /// inconsistent with the unexecuted/not-Excel-validated policy.
    pub fn builtin() -> Result<Self, AcceptancePackError> {
        Self::parse_str(EXCEL_ACCEPTANCE_PACK_JSON)
    }

    /// Parses an acceptance pack from UTF-8 JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`AcceptancePackError`] if JSON parsing or schema/state
    /// validation fails.
    pub fn parse_str(input: &str) -> Result<Self, AcceptancePackError> {
        Self::parse_bytes(input.as_bytes())
    }

    /// Parses an acceptance pack from raw JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns [`AcceptancePackError`] if JSON parsing or schema/state
    /// validation fails.
    pub fn parse_bytes(input: &[u8]) -> Result<Self, AcceptancePackError> {
        let value = parse_bytes(input, &JsonLimits::DEFAULT)
            .map_err(|error| AcceptancePackError::Json(error.to_string()))?;
        let root = value
            .as_object()
            .ok_or_else(|| AcceptancePackError::InvalidField {
                context: "root".to_owned(),
                message: "expected a JSON object".to_owned(),
            })?;
        let schema = required_string(root, "schema", "root")?;
        if schema != EXCEL_ACCEPTANCE_PACK_SCHEMA {
            return Err(AcceptancePackError::Schema { actual: schema });
        }
        let status = required_string(root, "status", "root")?;
        let excel_validated = required_bool(root, "excel_validated", "root")?;
        if status != "unexecuted" {
            return Err(AcceptancePackError::InvalidAcceptanceState {
                message: format!("acceptance pack status must be 'unexecuted', got {status:?}"),
            });
        }
        if excel_validated {
            return Err(AcceptancePackError::InvalidAcceptanceState {
                message: "acceptance pack must not claim Excel validation".to_owned(),
            });
        }
        let policy = string_array(root.get("policy"), "root.policy")?;
        let checks_value = root
            .get("checks")
            .and_then(JsonValue::as_object)
            .ok_or_else(|| AcceptancePackError::InvalidField {
                context: "root.checks".to_owned(),
                message: "expected an object of check id to description".to_owned(),
            })?;
        let mut checks = Vec::new();
        for (id, description) in checks_value {
            let description =
                description
                    .as_str()
                    .ok_or_else(|| AcceptancePackError::InvalidField {
                        context: format!("checks.{id}"),
                        message: "check description must be a string".to_owned(),
                    })?;
            checks.push((id.clone(), description.to_owned()));
        }
        let harnesses_array = root
            .get("harness_options")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| AcceptancePackError::InvalidField {
                context: "root.harness_options".to_owned(),
                message: "expected an array".to_owned(),
            })?;
        let mut harnesses = Vec::new();
        for (index, harness) in harnesses_array.iter().enumerate() {
            let context = format!("harness_options[{index}]");
            let object = harness
                .as_object()
                .ok_or_else(|| AcceptancePackError::InvalidField {
                    context: context.clone(),
                    message: "expected an object".to_owned(),
                })?;
            let id = required_string(object, "id", &context)?;
            let description = required_string(object, "description", &context)?;
            let _script = required_string(object, "script", &context)?;
            let executed = object
                .get("executed")
                .and_then(JsonValue::as_bool)
                .ok_or_else(|| AcceptancePackError::InvalidField {
                    context: format!("{context}.executed"),
                    message: "expected a boolean".to_owned(),
                })?;
            if executed {
                return Err(AcceptancePackError::InvalidAcceptanceState {
                    message: format!("harness {id:?} must be marked unexecuted"),
                });
            }
            harnesses.push(format!("{id}: {description}"));
        }
        let cases_array = root
            .get("cases")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| AcceptancePackError::InvalidField {
                context: "root.cases".to_owned(),
                message: "expected an array".to_owned(),
            })?;
        if cases_array.is_empty() {
            return Err(AcceptancePackError::InvalidField {
                context: "root.cases".to_owned(),
                message: "acceptance pack must contain at least one case".to_owned(),
            });
        }
        let mut cases = Vec::with_capacity(cases_array.len());
        for (index, case_value) in cases_array.iter().enumerate() {
            let context = format!("cases[{index}]");
            let object =
                case_value
                    .as_object()
                    .ok_or_else(|| AcceptancePackError::InvalidField {
                        context: context.clone(),
                        message: "expected an object".to_owned(),
                    })?;
            let id = required_string(object, "id", &context)?;
            let title = required_string(object, "title", &context)?;
            let fixture_kind = required_string(object, "fixture_kind", &context)?;
            if fixture_kind != "synthetic" && fixture_kind != "wild" {
                return Err(AcceptancePackError::InvalidField {
                    context: format!("{context}.fixture_kind"),
                    message: format!("expected 'synthetic' or 'wild', got {fixture_kind:?}"),
                });
            }
            let fixture_ref = required_string(object, "fixture_ref", &context)?;
            let manifest_id = match object.get("manifest_id") {
                Some(value) => Some(
                    value
                        .as_str()
                        .ok_or_else(|| AcceptancePackError::InvalidField {
                            context: format!("{context}.manifest_id"),
                            message: "expected a string".to_owned(),
                        })?
                        .to_owned(),
                ),
                None => None,
            };
            if fixture_kind == "wild" && manifest_id.is_none() {
                return Err(AcceptancePackError::InvalidField {
                    context: format!("{context}.manifest_id"),
                    message: "wild cases require manifest_id".to_owned(),
                });
            }
            let features = string_array(object.get("features"), &format!("{context}.features"))?;
            let checks = string_array(object.get("checks"), &format!("{context}.checks"))?;
            for check in &checks {
                if !checks_value.contains_key(check) {
                    return Err(AcceptancePackError::InvalidField {
                        context: format!("{context}.checks"),
                        message: format!("unknown check id {check:?}"),
                    });
                }
            }
            let executed = object
                .get("executed")
                .and_then(JsonValue::as_bool)
                .ok_or_else(|| AcceptancePackError::InvalidField {
                    context: format!("{context}.executed"),
                    message: "expected a boolean".to_owned(),
                })?;
            if executed {
                return Err(AcceptancePackError::InvalidAcceptanceState {
                    message: format!("case {id:?} must be marked unexecuted"),
                });
            }
            cases.push(AcceptanceCase {
                id,
                title,
                fixture_kind,
                fixture_ref,
                manifest_id,
                features,
                checks,
                executed,
            });
        }
        Ok(Self {
            schema: EXCEL_ACCEPTANCE_PACK_SCHEMA.to_owned(),
            status,
            excel_validated,
            policy,
            checks,
            harnesses,
            cases,
        })
    }

    /// Returns case ids marked `synthetic`.
    #[must_use]
    pub fn synthetic_cases(&self) -> Vec<&AcceptanceCase> {
        self.cases
            .iter()
            .filter(|case| case.fixture_kind == "synthetic")
            .collect()
    }

    /// Returns case ids marked `wild`.
    #[must_use]
    pub fn wild_cases(&self) -> Vec<&AcceptanceCase> {
        self.cases
            .iter()
            .filter(|case| case.fixture_kind == "wild")
            .collect()
    }

    /// Returns whether any case or harness is marked executed (always `false`
    /// for the checked-in pack policy).
    #[must_use]
    pub fn any_executed(&self) -> bool {
        self.cases.iter().any(|case| case.executed)
    }
}

fn required_string(
    object: &teburu_wire::json::JsonMap<String, JsonValue>,
    field: &str,
    context: &str,
) -> Result<String, AcceptancePackError> {
    object
        .get(field)
        .and_then(JsonValue::as_str)
        .map(str::to_owned)
        .ok_or_else(|| AcceptancePackError::InvalidField {
            context: format!("{context}.{field}"),
            message: "expected a non-empty string".to_owned(),
        })
}

fn required_bool(
    object: &teburu_wire::json::JsonMap<String, JsonValue>,
    field: &str,
    context: &str,
) -> Result<bool, AcceptancePackError> {
    object
        .get(field)
        .and_then(JsonValue::as_bool)
        .ok_or_else(|| AcceptancePackError::InvalidField {
            context: format!("{context}.{field}"),
            message: "expected a boolean".to_owned(),
        })
}

fn string_array(
    value: Option<&JsonValue>,
    context: &str,
) -> Result<Vec<String>, AcceptancePackError> {
    let array =
        value
            .and_then(JsonValue::as_array)
            .ok_or_else(|| AcceptancePackError::InvalidField {
                context: context.to_owned(),
                message: "expected an array of strings".to_owned(),
            })?;
    let mut result = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let text = item
            .as_str()
            .ok_or_else(|| AcceptancePackError::InvalidField {
                context: format!("{context}[{index}]"),
                message: "expected a string".to_owned(),
            })?;
        if text.trim().is_empty() {
            return Err(AcceptancePackError::InvalidField {
                context: format!("{context}[{index}]"),
                message: "string must not be empty".to_owned(),
            });
        }
        result.push(text.to_owned());
    }
    Ok(result)
}

const _: () = assert!(!EXCEL_VALIDATED);
const _: () = assert!(!EXCEL_ACCEPTANCE_EXECUTED);

#[cfg(test)]
mod tests {
    use super::{
        AcceptancePackError, EXCEL_ACCEPTANCE_PACK_JSON, EXCEL_ACCEPTANCE_PACK_SCHEMA,
        ExcelAcceptancePack,
    };

    #[test]
    fn builtin_acceptance_pack_parses_and_is_unexecuted() {
        let pack = ExcelAcceptancePack::builtin().expect("builtin pack parses");
        assert_eq!(pack.schema, EXCEL_ACCEPTANCE_PACK_SCHEMA);
        assert_eq!(pack.status, "unexecuted");
        assert!(!pack.excel_validated);
        assert!(!pack.any_executed());
        assert!(!pack.policy.is_empty());
        assert!(!pack.checks.is_empty());
        assert!(!pack.harnesses.is_empty());
        assert!(pack.cases.len() >= 10);
        assert!(!pack.synthetic_cases().is_empty());
        assert!(!pack.wild_cases().is_empty());
        assert!(!EXCEL_ACCEPTANCE_PACK_JSON.contains("\"excel_validated\": true"));
        assert!(!EXCEL_ACCEPTANCE_PACK_JSON.contains("\"status\": \"validated\""));
        for case in &pack.cases {
            assert!(!case.executed, "{}", case.id);
            assert!(!case.features.is_empty(), "{}", case.id);
            assert!(!case.checks.is_empty(), "{}", case.id);
            assert!(
                case.checks
                    .iter()
                    .any(|check| check == "open_without_repair"),
                "{} should include open_without_repair",
                case.id
            );
        }
        let mut ids = std::collections::BTreeSet::new();
        for case in &pack.cases {
            assert!(ids.insert(case.id.clone()), "duplicate case id {}", case.id);
        }
    }

    #[test]
    fn acceptance_pack_parser_rejects_claiming_validation_or_execution() {
        let executed = EXCEL_ACCEPTANCE_PACK_JSON
            .replace("\"excel_validated\": false", "\"excel_validated\": true");
        assert!(matches!(
            ExcelAcceptancePack::parse_str(&executed),
            Err(AcceptancePackError::InvalidAcceptanceState { .. })
        ));
        let status = EXCEL_ACCEPTANCE_PACK_JSON
            .replace("\"status\": \"unexecuted\"", "\"status\": \"complete\"");
        assert!(matches!(
            ExcelAcceptancePack::parse_str(&status),
            Err(AcceptancePackError::InvalidAcceptanceState { .. })
        ));
        let executed_case =
            EXCEL_ACCEPTANCE_PACK_JSON.replacen("\"executed\": false", "\"executed\": true", 1);
        assert!(matches!(
            ExcelAcceptancePack::parse_str(&executed_case),
            Err(AcceptancePackError::InvalidAcceptanceState { .. })
        ));
        let wrong_schema =
            EXCEL_ACCEPTANCE_PACK_JSON.replace(EXCEL_ACCEPTANCE_PACK_SCHEMA, "bogus.v1");
        assert!(matches!(
            ExcelAcceptancePack::parse_str(&wrong_schema),
            Err(AcceptancePackError::Schema { .. })
        ));
        assert!(matches!(
            ExcelAcceptancePack::parse_str("{not json"),
            Err(AcceptancePackError::Json(_))
        ));
        assert!(matches!(
            ExcelAcceptancePack::parse_str("[]"),
            Err(AcceptancePackError::InvalidField { .. })
        ));
    }
}
