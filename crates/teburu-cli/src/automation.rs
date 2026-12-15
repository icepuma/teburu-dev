//! CLI response/prefill automation plan parser.
//!
//! The plan JSON schema is `teburu.cli.responses.v1`. Values use the same
//! typed DTOs as `teburu-wire::runtime`, so dates, matrices, blobs, forms, and
//! all capability result kinds are representable without ambiguous coercion.

use std::collections::{BTreeMap, BTreeSet};

use teburu::teburu_runtime::{CapabilityResult, InputValue};
use teburu::wire::json::{JsonLimits, JsonValue, parse_bytes};
use teburu::wire::runtime::{
    CapabilityResultDto, InputValueDto, RuntimeWireError, RuntimeWireLimits,
};

use crate::CliError;

const PLAN_SCHEMA: &str = "teburu.cli.responses.v1";
const PLAN_SCHEMA_VERSION: u64 = 1;
const ALLOWED_KEYS: &[&str] = &[
    "schema",
    "schema_version",
    "inputs",
    "capabilities",
    "declined_inputs",
    "declined_capabilities",
];

#[derive(Debug, Default)]
pub(crate) struct AutomationPlan {
    pub(crate) inputs: BTreeMap<String, InputValue>,
    pub(crate) capabilities: BTreeMap<String, CapabilityResult>,
    pub(crate) declined_inputs: BTreeSet<String>,
    pub(crate) declined_capabilities: BTreeSet<String>,
}

impl AutomationPlan {
    pub(crate) fn from_file(path: &std::path::Path) -> Result<Self, CliError> {
        let bytes = std::fs::read(path).map_err(|error| {
            CliError::new(
                "io",
                format!("cannot read automation plan {}: {error}", path.display()),
            )
        })?;
        Self::from_bytes(&bytes)
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, CliError> {
        let value = parse_bytes(bytes, &JsonLimits::DEFAULT).map_err(|error| {
            CliError::new(
                "automation",
                format!("invalid automation plan JSON: {error}"),
            )
        })?;
        let Some(object) = value.as_object() else {
            return Err(CliError::new(
                "automation",
                "automation plan must be a JSON object",
            ));
        };
        for key in object.keys() {
            if !ALLOWED_KEYS.contains(&key.as_str()) {
                return Err(CliError::new(
                    "automation",
                    format!("unknown automation plan field {key:?}"),
                ));
            }
        }
        let schema = object
            .get("schema")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| CliError::new("automation", "plan is missing string schema"))?;
        if schema != PLAN_SCHEMA {
            return Err(CliError::new(
                "automation",
                format!("unsupported automation plan schema {schema:?} (expected {PLAN_SCHEMA:?})"),
            ));
        }
        let version = object
            .get("schema_version")
            .and_then(JsonValue::as_u64)
            .ok_or_else(|| CliError::new("automation", "plan is missing integer schema_version"))?;
        if version != PLAN_SCHEMA_VERSION {
            return Err(CliError::new(
                "automation",
                format!(
                    "unsupported automation plan schema_version {version} (expected {PLAN_SCHEMA_VERSION})"
                ),
            ));
        }

        let mut plan = Self::default();
        if let Some(inputs) = object.get("inputs") {
            for (key, value) in parse_object(inputs, "inputs")? {
                let dto: InputValueDto =
                    serde_json::from_value(value.clone()).map_err(|error| {
                        CliError::new(
                            "automation",
                            format!("invalid input response {key:?}: {error}"),
                        )
                    })?;
                let domain = dto
                    .to_input_value_with_limits(&RuntimeWireLimits::DEFAULT)
                    .map_err(|error| wire_error("automation", &error))?;
                plan.inputs.insert(key.to_owned(), domain);
            }
        }
        if let Some(capabilities) = object.get("capabilities") {
            for (key, value) in parse_object(capabilities, "capabilities")? {
                let dto: CapabilityResultDto =
                    serde_json::from_value(value.clone()).map_err(|error| {
                        CliError::new(
                            "automation",
                            format!("invalid capability response {key:?}: {error}"),
                        )
                    })?;
                let domain = dto
                    .to_result()
                    .map_err(|error| wire_error("automation", &error))?;
                plan.capabilities.insert(key.to_owned(), domain);
            }
        }
        if let Some(declined) = object.get("declined_inputs") {
            plan.declined_inputs = parse_string_set(declined, "declined_inputs")?;
        }
        if let Some(declined) = object.get("declined_capabilities") {
            plan.declined_capabilities = parse_string_set(declined, "declined_capabilities")?;
        }
        Ok(plan)
    }

    pub(crate) fn input_for(&self, id: &str, name: &str) -> Option<&InputValue> {
        self.inputs.get(id).or_else(|| self.inputs.get(name))
    }

    pub(crate) fn input_declined(&self, id: &str, name: &str) -> bool {
        self.declined_inputs.contains(id) || self.declined_inputs.contains(name)
    }

    pub(crate) fn capability_for(&self, id: &str) -> Option<&CapabilityResult> {
        self.capabilities.get(id)
    }

    pub(crate) fn capability_declined(&self, id: &str) -> bool {
        self.declined_capabilities.contains(id)
    }
}

fn wire_error(category: &'static str, error: &RuntimeWireError) -> CliError {
    CliError::new(category, error.to_string())
}

fn parse_object<'a>(
    value: &'a JsonValue,
    field: &'static str,
) -> Result<&'a serde_json::Map<String, JsonValue>, CliError> {
    value
        .as_object()
        .ok_or_else(|| CliError::new("automation", format!("{field} must be a JSON object")))
}

fn parse_string_set(value: &JsonValue, field: &'static str) -> Result<BTreeSet<String>, CliError> {
    let Some(array) = value.as_array() else {
        return Err(CliError::new(
            "automation",
            format!("{field} must be a JSON array of strings"),
        ));
    };
    let mut set = BTreeSet::new();
    for item in array {
        let Some(text) = item.as_str() else {
            return Err(CliError::new(
                "automation",
                format!("{field} entries must be strings"),
            ));
        };
        if text.trim().is_empty() {
            return Err(CliError::new(
                "automation",
                format!("{field} entries cannot be empty"),
            ));
        }
        set.insert(text.to_owned());
    }
    Ok(set)
}
