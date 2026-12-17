//! UserForm designer metadata parsing and structured form input validation.
//!
//! Reads flat binary MS-OFORMS site records and synthetic text from the f stream.
//! The following example shows the text format.
//! ```text
//! VERSION 5.00
//! Begin {GUID} OrderForm
//!    Caption = "Order entry"
//!    Description = "Enter order details"
//!    SubmitLabel = "OK"
//!    CancelLabel = "Cancel"
//!    Begin {GUID} TextBox
//!       Name = "Quantity"
//!       Caption = "Quantity"
//!       Text = "1"
//!       Required = True
//!       ValueType = Integer
//!       MinValue = 1
//!       MaxValue = 100
//!       Events = Change
//!    End
//!    Begin {GUID} ComboBox
//!       Name = "Region"
//!       Options = North, South
//!    End
//! End
//! ```
//!
//! Unsupported or malformed designer streams are rejected with deterministic
//! [`FormDesignerError`] diagnostics. The host renders the structured
//! [`FormSpec`]; the library never renders UI. Form submission values enter
//! through the capability/input bridge and are validated atomically.

mod binary;

use std::collections::{BTreeMap, BTreeSet};

use crate::capability::{
    FormFieldSpec, FormFieldType, FormFieldValidation, FormResponse, FormSpec,
};

/// Maximum designer stream size accepted.
pub const MAX_DESIGNER_BYTES: usize = 256 * 1024;
/// Maximum controls per form.
pub const MAX_FORM_CONTROLS: usize = 512;
/// Maximum `Begin` nesting depth.
pub const MAX_FORM_NESTING: usize = 16;

/// Typed designer parse error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormDesignerError {
    /// Stable diagnostic code.
    pub code: &'static str,
    /// Line number (1-based) where the problem was detected, if applicable.
    pub line: Option<usize>,
    /// Human-readable explanation.
    pub message: String,
}

impl FormDesignerError {
    fn malformed(line: usize, message: impl Into<String>) -> Self {
        Self {
            code: "vba.forms.malformed_designer",
            line: Some(line),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for FormDesignerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            Some(line) => write!(formatter, "{} at line {line}: {}", self.code, self.message),
            None => write!(formatter, "{}: {}", self.code, self.message),
        }
    }
}

impl std::error::Error for FormDesignerError {}

/// Parsed control from the designer stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormControl {
    /// VB6 designer control type name (for example `TextBox`).
    pub control_type: String,
    /// Control name.
    pub name: String,
    /// Designer properties in source order.
    pub properties: BTreeMap<String, String>,
}

/// Parsed form definition from a designer stream.
#[derive(Debug, Clone, PartialEq)]
pub struct FormDefinition {
    /// Form/module name.
    pub name: String,
    /// Structured form spec exposed as an input request.
    pub spec: FormSpec,
    /// Raw controls (including labels/buttons/frames) parsed from the stream.
    pub controls: Vec<FormControl>,
}

impl FormDefinition {
    /// Returns a control by name (ASCII case-insensitive).
    #[must_use]
    pub fn control(&self, name: &str) -> Option<&FormControl> {
        self.controls
            .iter()
            .find(|control| control.name.eq_ignore_ascii_case(name))
    }
}

#[derive(Debug, Clone)]
struct RawControl {
    control_type: String,
    name: String,
    properties: BTreeMap<String, String>,
    children: Vec<RawControl>,
}

/// Parses a binary or synthetic textual designer stream for the form named `form_name`.
///
/// # Errors
///
/// Returns [`FormDesignerError`] for oversized streams, unsupported binary layouts,
/// missing or mismatched `Begin`/`End`, malformed property lines, duplicate
/// control names, excessive nesting/control counts, or unsupported values.
pub fn parse_form_designer(
    form_name: &str,
    bytes: &[u8],
) -> Result<FormDefinition, FormDesignerError> {
    if bytes.len() > MAX_DESIGNER_BYTES {
        return Err(FormDesignerError {
            code: "vba.forms.designer_too_large",
            line: None,
            message: format!(
                "designer stream is {} bytes, exceeding limit {MAX_DESIGNER_BYTES}",
                bytes.len()
            ),
        });
    }
    if bytes.starts_with(&[0, 4]) {
        return definition(form_name, &binary::parse(form_name, bytes)?, 1);
    }
    if bytes.contains(&0) {
        return Err(FormDesignerError {
            code: "vba.forms.binary_designer_unsupported",
            line: None,
            message:
                "unrecognized form stream. Expected a binary form header or UTF-8 designer text"
                    .to_string(),
        });
    }
    let text = std::str::from_utf8(bytes).map_err(|_| FormDesignerError {
        code: "vba.forms.binary_designer_unsupported",
        line: None,
        message: "designer stream is not valid UTF-8 text".to_string(),
    })?;
    let lines: Vec<(usize, &str)> = text
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| {
            !line.is_empty() && !line.starts_with('\'') && !line.starts_with("Attribute ")
        })
        .collect();
    let Some(&(first_line, first)) = lines.first() else {
        return Err(FormDesignerError::malformed(1, "empty designer stream"));
    };
    if !first.to_ascii_uppercase().starts_with("VERSION") {
        return Err(FormDesignerError::malformed(
            first_line,
            "designer stream must start with 'VERSION <x>'",
        ));
    }
    let mut cursor = 1usize;
    let Some(&(root_line, root_line_text)) = lines.get(cursor) else {
        return Err(FormDesignerError::malformed(
            first_line,
            "missing top-level Begin block",
        ));
    };
    let root_tokens = split_tokens(root_line_text);
    if root_tokens.len() < 2 || !root_tokens[0].eq_ignore_ascii_case("Begin") {
        return Err(FormDesignerError::malformed(
            root_line,
            "missing top-level Begin block",
        ));
    }
    cursor += 1;
    let root = parse_block(&lines, &mut cursor, root_line, root_line_text, 0)?;
    if cursor < lines.len() {
        return Err(FormDesignerError {
            code: "vba.forms.malformed_designer",
            line: None,
            message: "unexpected content after top-level End".to_string(),
        });
    }
    definition(form_name, &root, root_line)
}

fn definition(
    form_name: &str,
    root: &RawControl,
    root_line: usize,
) -> Result<FormDefinition, FormDesignerError> {
    let form_props = &root.properties;
    let title = form_props
        .get("caption")
        .cloned()
        .unwrap_or_else(|| form_name.to_string());
    let description = form_props.get("description").cloned().unwrap_or_default();
    let submit_label = form_props
        .get("submitlabel")
        .cloned()
        .unwrap_or_else(|| "OK".to_string());
    let cancel_label = form_props
        .get("cancellabel")
        .cloned()
        .unwrap_or_else(|| "Cancel".to_string());
    let max_response_bytes = match form_props.get("maxresponsebytes") {
        Some(value) => Some(value.parse::<u64>().map_err(|_| {
            FormDesignerError::malformed(root_line, "MaxResponseBytes must be an unsigned integer")
        })?),
        None => None,
    };
    let mut controls = Vec::new();
    let mut seen = BTreeSet::new();
    let mut field_names = BTreeSet::new();
    let mut fields = Vec::new();
    let mut control_count = 0usize;
    flatten_controls(&root.children, &mut |control| {
        control_count += 1;
        let lower_name = control.name.to_ascii_lowercase();
        if !seen.insert(lower_name) {
            return Err(FormDesignerError::malformed(
                root_line,
                format!("duplicate control name '{}'", control.name),
            ));
        }
        controls.push(FormControl {
            control_type: control.control_type.clone(),
            name: control.name.clone(),
            properties: control.properties.clone(),
        });
        if let Some(field) = control_to_field(control)? {
            let field_lower = field.name.to_ascii_lowercase();
            if field_names.insert(field_lower) {
                fields.push(field);
            }
        }
        Ok(())
    })?;
    if control_count > MAX_FORM_CONTROLS {
        return Err(FormDesignerError {
            code: "vba.forms.too_many_controls",
            line: None,
            message: format!(
                "form has {control_count} controls, exceeding limit {MAX_FORM_CONTROLS}"
            ),
        });
    }
    let spec = FormSpec {
        name: form_name.to_string(),
        title,
        description,
        fields,
        submit_label,
        cancel_label,
        max_response_bytes,
    };
    Ok(FormDefinition {
        name: form_name.to_string(),
        spec,
        controls,
    })
}

fn split_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in line.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            _ if ch.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn parse_block(
    lines: &[(usize, &str)],
    cursor: &mut usize,
    begin_line: usize,
    begin_text: &str,
    depth: usize,
) -> Result<RawControl, FormDesignerError> {
    if depth > MAX_FORM_NESTING {
        return Err(FormDesignerError {
            code: "vba.forms.designer_too_deep",
            line: Some(begin_line),
            message: format!("designer nesting exceeds {MAX_FORM_NESTING} levels"),
        });
    }
    let tokens = split_tokens(begin_text);
    if tokens.len() < 3 || !tokens[0].eq_ignore_ascii_case("Begin") {
        return Err(FormDesignerError::malformed(
            begin_line,
            "expected 'Begin {GUID} TypeName [ControlName]'",
        ));
    }
    // Accept `Begin {GUID} UserForm FormName`, `Begin {GUID} ControlType Name`,
    // and the VB6 form `Begin {GUID} ControlType` where `Name =` supplies the
    // control name.
    let (control_type, default_name) = if tokens.len() >= 4 {
        (tokens[2].clone(), tokens[3].clone())
    } else {
        (tokens[2].clone(), tokens[2].clone())
    };
    let mut properties = BTreeMap::new();
    let mut children = Vec::new();
    while *cursor < lines.len() {
        let (line_no, line) = lines[*cursor];
        *cursor += 1;
        let tokens = split_tokens(line);
        if tokens.is_empty() {
            continue;
        }
        if tokens[0].eq_ignore_ascii_case("End") {
            if tokens.len() != 1 {
                return Err(FormDesignerError::malformed(
                    line_no,
                    "unexpected tokens after End",
                ));
            }
            if line_no == begin_line {
                return Err(FormDesignerError::malformed(
                    line_no,
                    "unterminated Begin block",
                ));
            }
            let name = properties
                .get("name")
                .cloned()
                .unwrap_or_else(|| default_name.clone());
            if name.is_empty() || name.len() > 128 || !is_valid_control_name(&name) {
                return Err(FormDesignerError::malformed(
                    begin_line,
                    format!("invalid control name '{name}'"),
                ));
            }
            return Ok(RawControl {
                control_type,
                name,
                properties,
                children,
            });
        }
        if tokens[0].eq_ignore_ascii_case("Begin") {
            let child = parse_block(lines, cursor, line_no, line, depth + 1)?;
            children.push(child);
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            // Allow standalone continuation lines such as property arrays? Be strict.
            return Err(FormDesignerError::malformed(
                line_no,
                format!("expected 'Property = Value', found '{line}'"),
            ));
        };
        let key = key.trim();
        if key.is_empty()
            || key.len() > 64
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(FormDesignerError::malformed(
                line_no,
                format!("invalid property name '{key}'"),
            ));
        }
        let value = parse_property_value(value.trim(), line_no)?;
        properties.insert(key.to_ascii_lowercase(), value);
    }
    Err(FormDesignerError::malformed(
        begin_line,
        format!("unterminated Begin block for '{default_name}'"),
    ))
}

fn parse_property_value(raw: &str, line: usize) -> Result<String, FormDesignerError> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    if raw.starts_with('"') {
        if raw.len() < 2 || !raw.ends_with('"') {
            return Err(FormDesignerError::malformed(
                line,
                "unterminated string property value",
            ));
        }
        let inner = &raw[1..raw.len() - 1];
        if inner.contains('"') && !inner.contains("\"\"") {
            return Err(FormDesignerError::malformed(
                line,
                "unescaped quote in property value",
            ));
        }
        Ok(inner.replace("\"\"", "\""))
    } else {
        Ok(raw.to_string())
    }
}

fn is_valid_control_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn flatten_controls(
    controls: &[RawControl],
    visit: &mut impl FnMut(&RawControl) -> Result<(), FormDesignerError>,
) -> Result<(), FormDesignerError> {
    for control in controls {
        visit(control)?;
        flatten_controls(&control.children, visit)?;
    }
    Ok(())
}

fn control_to_field(control: &RawControl) -> Result<Option<FormFieldSpec>, FormDesignerError> {
    let control_type_lower = control.control_type.to_ascii_lowercase();
    let is_field = matches!(
        control_type_lower.as_str(),
        "textbox"
            | "combobox"
            | "listbox"
            | "checkbox"
            | "optionbutton"
            | "togglebutton"
            | "spinbutton"
            | "scrollbar"
            | "dtpicker"
            | "refedit"
            | "label"
    );
    if !is_field {
        return Ok(None);
    }
    if matches!(control_type_lower.as_str(), "label" | "frame") {
        return Ok(None);
    }
    let props = &control.properties;
    let explicit_type = props
        .get("valuetype")
        .map(|value| value.to_ascii_lowercase());
    let value_type = match explicit_type.as_deref() {
        Some("text") => FormFieldType::Text,
        Some("integer" | "long" | "int") => FormFieldType::Integer,
        Some("number" | "double" | "currency") => FormFieldType::Number,
        Some("bool" | "boolean") => FormFieldType::Bool,
        Some("date") => FormFieldType::Date,
        Some("choice") => FormFieldType::Choice,
        Some("textmultiline" | "multiline_text" | "multiline") => FormFieldType::MultilineText,
        Some(other) => {
            return Err(FormDesignerError {
                code: "vba.forms.invalid_field_type",
                line: None,
                message: format!(
                    "control '{}' has unsupported ValueType '{other}'",
                    control.name
                ),
            });
        }
        None => match control_type_lower.as_str() {
            "checkbox" | "optionbutton" | "togglebutton" => FormFieldType::Bool,
            "combobox" | "listbox" => FormFieldType::Choice,
            "spinbutton" | "scrollbar" => FormFieldType::Integer,
            "dtpicker" => FormFieldType::Date,
            "textbox" if props.get("multiline").is_some_and(|v| truthy(v)) => {
                FormFieldType::MultilineText
            }
            _ => FormFieldType::Text,
        },
    };
    let label = props
        .get("caption")
        .cloned()
        .or_else(|| props.get("label").cloned())
        .unwrap_or_else(|| control.name.clone());
    let default_value = props
        .get("defaultvalue")
        .or_else(|| props.get("text"))
        .or_else(|| props.get("value"))
        .cloned();
    let required = props.get("required").is_some_and(|value| truthy(value));
    let mut options = Vec::new();
    if let Some(list) = props.get("options").or_else(|| props.get("list")) {
        options = list
            .split(',')
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty())
            .collect();
    }
    for index in 0..32 {
        let key = format!("option{index}");
        if let Some(value) = props.get(&key) {
            options.push(value.clone());
        } else if index > 0 {
            break;
        }
    }
    let mut validation = FormFieldValidation {
        min: parse_optional_f64(props, "minvalue")?,
        max: parse_optional_f64(props, "maxvalue")?,
        min_length: parse_optional_usize(props, "minlength")?,
        max_length: parse_optional_usize(props, "maxlength")?,
        ..FormFieldValidation::default()
    };
    if let Some(list) = props.get("allowedvalues") {
        validation.allowed_values = list
            .split(',')
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty())
            .collect();
    }
    if validation.allowed_values.is_empty() && !options.is_empty() {
        validation.allowed_values = options.clone();
    }
    validation.required_prefix = props.get("requiredprefix").cloned();
    if let (Some(min), Some(max)) = (validation.min, validation.max)
        && min > max
    {
        return Err(FormDesignerError {
            code: "vba.forms.invalid_validation",
            line: None,
            message: format!("control '{}' has MinValue > MaxValue", control.name),
        });
    }
    if let (Some(min), Some(max)) = (validation.min_length, validation.max_length)
        && min > max
    {
        return Err(FormDesignerError {
            code: "vba.forms.invalid_validation",
            line: None,
            message: format!("control '{}' has MinLength > MaxLength", control.name),
        });
    }
    let mut events: Vec<String> = props
        .get("events")
        .map(|list| {
            list.split(',')
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if events.is_empty() {
        events = match control_type_lower.as_str() {
            "textbox" | "combobox" | "listbox" | "checkbox" | "optionbutton" | "togglebutton"
            | "dtpicker" | "refedit" => vec!["Change".to_string()],
            "commandbutton" => vec!["Click".to_string()],
            _ => Vec::new(),
        };
    }
    Ok(Some(FormFieldSpec {
        name: control.name.clone(),
        label,
        value_type,
        default_value,
        required,
        validation,
        options,
        events,
        control_type: control.control_type.clone(),
    }))
}

fn truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "-1"
    )
}

fn parse_optional_f64(
    props: &BTreeMap<String, String>,
    key: &str,
) -> Result<Option<f64>, FormDesignerError> {
    match props.get(key) {
        None => Ok(None),
        Some(value) => {
            let parsed: f64 = value.trim().parse().map_err(|_| FormDesignerError {
                code: "vba.forms.invalid_validation",
                line: None,
                message: format!("property '{key}' must be a number, found '{value}'"),
            })?;
            if !parsed.is_finite() {
                return Err(FormDesignerError {
                    code: "vba.forms.invalid_validation",
                    line: None,
                    message: format!("property '{key}' must be finite"),
                });
            }
            Ok(Some(parsed))
        }
    }
}

fn parse_optional_usize(
    props: &BTreeMap<String, String>,
    key: &str,
) -> Result<Option<usize>, FormDesignerError> {
    match props.get(key) {
        None => Ok(None),
        Some(value) => value
            .trim()
            .parse::<usize>()
            .map(Some)
            .map_err(|_| FormDesignerError {
                code: "vba.forms.invalid_validation",
                line: None,
                message: format!("property '{key}' must be an unsigned integer"),
            }),
    }
}

/// Validated form submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedFormSubmission {
    /// Normalized field values in field order.
    pub values: BTreeMap<String, String>,
    /// Names of fields whose value differs from the default (for `_Change`).
    pub changed_fields: Vec<String>,
}

/// Validates and normalizes a form response against its spec.
///
/// Unknown fields, type mismatches, missing required fields, out-of-range
/// numbers/lengths, invalid choices, and oversized responses are rejected
/// atomically with a deterministic diagnostic.
///
/// # Errors
///
/// Returns `(code, message)` for the first violation.
pub fn validate_form_response(
    spec: &FormSpec,
    response: &FormResponse,
) -> Result<ValidatedFormSubmission, (&'static str, String)> {
    if response.cancelled {
        return Ok(ValidatedFormSubmission {
            values: BTreeMap::new(),
            changed_fields: Vec::new(),
        });
    }
    if let Some(limit) = spec.max_response_bytes {
        let total: u64 = response
            .values
            .iter()
            .map(|(key, value)| (key.len() + value.len()) as u64)
            .sum();
        if total > limit {
            return Err((
                "vba.forms.response_too_large",
                format!("form response is {total} bytes, exceeding limit {limit}"),
            ));
        }
    }
    for key in response.values.keys() {
        if spec.field(key).is_none() {
            return Err((
                "vba.forms.unknown_field",
                format!(
                    "response field '{key}' is not defined by form '{}'",
                    spec.name
                ),
            ));
        }
    }
    let mut values = BTreeMap::new();
    let mut changed_fields = Vec::new();
    for field in &spec.fields {
        let supplied = response
            .values
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(&field.name))
            .map(|(_, value)| value.trim().to_string());
        let value = match supplied {
            Some(value) => value,
            None => {
                if let Some(default) = &field.default_value {
                    default.clone()
                } else {
                    if field.required {
                        return Err((
                            "vba.forms.required_field_missing",
                            format!("required field '{}' is missing", field.name),
                        ));
                    }
                    String::new()
                }
            }
        };
        if field.required && value.trim().is_empty() {
            return Err((
                "vba.forms.required_field_missing",
                format!("required field '{}' is empty", field.name),
            ));
        }
        if value.is_empty() && !field.required {
            let default_changed = field.default_value.as_deref().unwrap_or("") != value;
            if default_changed && !value.is_empty() {
                changed_fields.push(field.name.clone());
            }
            values.insert(field.name.clone(), value);
            continue;
        }
        match field.value_type {
            FormFieldType::Integer => {
                let parsed: i64 = value.trim().parse().map_err(|_| {
                    (
                        "vba.forms.invalid_field_value",
                        format!("field '{}' must be an integer, found '{value}'", field.name),
                    )
                })?;
                let as_f64 = parsed as f64;
                check_numeric_bounds(field, as_f64)?;
            }
            FormFieldType::Number => {
                let parsed: f64 = value.trim().parse().map_err(|_| {
                    (
                        "vba.forms.invalid_field_value",
                        format!("field '{}' must be a number, found '{value}'", field.name),
                    )
                })?;
                if !parsed.is_finite() {
                    return Err((
                        "vba.forms.invalid_field_value",
                        format!("field '{}' must be finite", field.name),
                    ));
                }
                check_numeric_bounds(field, parsed)?;
            }
            FormFieldType::Bool => {
                if !matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "true" | "false" | "1" | "0" | "yes" | "no"
                ) {
                    return Err((
                        "vba.forms.invalid_field_value",
                        format!("field '{}' must be a boolean, found '{value}'", field.name),
                    ));
                }
            }
            FormFieldType::Date => {
                if crate::datetime::parse_date_text(value.trim()).is_none()
                    && crate::datetime::parse_time_fraction(value.trim()).is_none()
                {
                    return Err((
                        "vba.forms.invalid_field_value",
                        format!("field '{}' is not a valid date/time: '{value}'", field.name),
                    ));
                }
            }
            FormFieldType::Choice => {
                if !field.options.is_empty() && !field.options.iter().any(|option| option == &value)
                {
                    return Err((
                        "vba.forms.invalid_choice",
                        format!(
                            "field '{}' value '{value}' is not one of {}",
                            field.name,
                            field.options.join(", ")
                        ),
                    ));
                }
            }
            FormFieldType::Text | FormFieldType::MultilineText => {}
        }
        let length = value.chars().count();
        if let Some(min_length) = field.validation.min_length
            && length < min_length
        {
            return Err((
                "vba.forms.invalid_field_value",
                format!(
                    "field '{}' length {length} is below minimum {min_length}",
                    field.name
                ),
            ));
        }
        if let Some(max_length) = field.validation.max_length
            && length > max_length
        {
            return Err((
                "vba.forms.invalid_field_value",
                format!(
                    "field '{}' length {length} exceeds maximum {max_length}",
                    field.name
                ),
            ));
        }
        if let Some(prefix) = &field.validation.required_prefix
            && !value.starts_with(prefix)
        {
            return Err((
                "vba.forms.invalid_field_value",
                format!("field '{}' must start with '{prefix}'", field.name),
            ));
        }
        if !field.validation.allowed_values.is_empty()
            && !field
                .validation
                .allowed_values
                .iter()
                .any(|allowed| allowed == &value)
        {
            return Err((
                "vba.forms.invalid_field_value",
                format!("field '{}' value '{value}' is not allowed", field.name),
            ));
        }
        if field.default_value.as_deref().unwrap_or("") != value {
            changed_fields.push(field.name.clone());
        }
        values.insert(field.name.clone(), value);
    }
    Ok(ValidatedFormSubmission {
        values,
        changed_fields,
    })
}

fn check_numeric_bounds(field: &FormFieldSpec, value: f64) -> Result<(), (&'static str, String)> {
    if let Some(min) = field.validation.min
        && value < min
    {
        return Err((
            "vba.forms.invalid_field_value",
            format!(
                "field '{}' value {value} is below minimum {min}",
                field.name
            ),
        ));
    }
    if let Some(max) = field.validation.max
        && value > max
    {
        return Err((
            "vba.forms.invalid_field_value",
            format!("field '{}' value {value} exceeds maximum {max}", field.name),
        ));
    }
    Ok(())
}

/// Extracts and parses designer streams for every form module in a parsed VBA
/// project.
///
/// The synthetic designer text lives in the form's `<FormName>/f` CFB stream
/// (also checked under `VBA/<FormName>/f`).
///
/// # Errors
///
/// Returns the first [`FormDesignerError`] for a malformed or binary designer
/// stream, or `vba.forms.missing_designer` when a form module has no designer
/// stream.
pub fn parse_project_forms(
    project: &crate::project::VbaProject,
) -> Result<Vec<FormDefinition>, FormDesignerError> {
    let mut forms = Vec::new();
    for module in project.modules() {
        if module.kind != crate::module::ModuleKind::Form {
            continue;
        }
        let stream = project
            .stream(&format!("{}/f", module.name))
            .or_else(|| project.stream(&format!("VBA/{}/f", module.name)))
            .ok_or_else(|| FormDesignerError {
                code: "vba.forms.missing_designer",
                line: None,
                message: format!("form module '{}' has no designer stream", module.name),
            })?;
        forms.push(parse_form_designer(&module.name, stream)?);
    }
    Ok(forms)
}
