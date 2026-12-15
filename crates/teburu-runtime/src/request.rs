//! Generalized input and capability request protocol (suspend/resume).
//!
//! The runtime never blocks on modal prompts or OS access. Every interaction is
//! represented as a typed, serializable-by-value request (see ADR-0009 and
//! ADR-0014):
//!
//! - [`InputSpec`] declares an input's name, kind, type/shape schema,
//!   constraints, default, and description.
//! - [`InputRequest`] is a concrete runtime request with a [`RequestId`] and an
//!   [`InputSpec`]. Kinds cover typed values, prompts, message-button
//!   responses, structured forms/form fields, and file/blob handles.
//! - [`InputResponse`] supplies a validated value for a pending request.
//! - [`CapabilityRequest`] carries a [`CapabilityKind`] and
//!   [`CapabilityPolicy`] (allowlist, consent, byte/timeout bounds) for VFS
//!   operations, HTTP(S) requests, environment lookups, clipboard access,
//!   host-object factories, external data, and custom capabilities.
//! - [`CapabilityResult`] is the host's resolved response (data, denial,
//!   failure, or simulated timeout).
//! - [`MessageEvent`], [`FormSpec`], and [`FormFieldSpec`] are ordered,
//!   bounded host-rendered outputs/definitions. The library never renders UI.
//!
//! Validation is explicit and deterministic: [`InputSpec::validate_response`]
//! checks type/shape/constraints/kind-specific rules; capability validation
//! checks response kind compatibility and configured byte limits. Both return
//! typed [`ConversionError`]/reason strings so runtime response handling can be
//! atomic.

use std::collections::BTreeMap;
use std::fmt;

use teburu_core::limits::Limits;

use crate::binding::{BindingConstraints, BindingShape, BindingType};
use crate::errors::ConversionError;
use crate::value::{InputValue, input_value_size_bytes, validate_input_value};

/// Protocol version for input/capability request types.
pub const REQUEST_PROTOCOL_VERSION: u32 = 1;

/// Stable identifier of a pending input or capability request.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId(String);

impl RequestId {
    /// Creates a request id from text.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Returns the id text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for RequestId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for RequestId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Button on a [`MessageEvent`] or message-button [`InputSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageButton {
    /// Stable button id returned in the input response.
    pub id: String,
    /// Host-rendered button label.
    pub label: String,
}

impl MessageButton {
    /// Creates a message button.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// Icon hint for a message output or message-button input request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MessageIcon {
    /// No icon.
    #[default]
    None,
    /// Informational icon.
    Information,
    /// Warning icon.
    Warning,
    /// Error icon.
    Error,
    /// Question icon.
    Question,
}

impl MessageIcon {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Information => "information",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Question => "question",
        }
    }
}

impl fmt::Display for MessageIcon {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Host-rendered message/notification output event.
///
/// The library never displays UI; hosts render the text/title/buttons/icon and
/// resolve any button choice through an [`InputRequest`] of kind
/// [`InputKind::MessageButton`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageEvent {
    /// Optional short title.
    pub title: Option<String>,
    /// Message body text.
    pub text: String,
    /// Buttons offered to the host (empty for plain notifications).
    pub buttons: Vec<MessageButton>,
    /// Icon hint.
    pub icon: MessageIcon,
    /// Severity hint (`error`/`warning`/`info`).
    pub severity: teburu_core::Severity,
    /// Optional host-rendering guidance.
    pub render_hint: Option<String>,
}

impl MessageEvent {
    /// Creates an informational message event.
    #[must_use]
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            title: None,
            text: text.into(),
            buttons: Vec::new(),
            icon: MessageIcon::Information,
            severity: teburu_core::Severity::Info,
            render_hint: None,
        }
    }

    /// Creates a warning message event.
    #[must_use]
    pub fn warning(text: impl Into<String>) -> Self {
        Self {
            title: None,
            text: text.into(),
            buttons: Vec::new(),
            icon: MessageIcon::Warning,
            severity: teburu_core::Severity::Warning,
            render_hint: None,
        }
    }

    /// Creates an error message event.
    #[must_use]
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            title: None,
            text: text.into(),
            buttons: Vec::new(),
            icon: MessageIcon::Error,
            severity: teburu_core::Severity::Error,
            render_hint: None,
        }
    }

    /// Sets the title.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the buttons.
    #[must_use]
    pub fn with_buttons<I>(mut self, buttons: I) -> Self
    where
        I: IntoIterator<Item = MessageButton>,
    {
        self.buttons = buttons.into_iter().collect();
        self
    }

    /// Sets the icon.
    #[must_use]
    pub const fn with_icon(mut self, icon: MessageIcon) -> Self {
        self.icon = icon;
        self
    }

    /// Sets host-rendering guidance (for example `"modal"` or `"toast"`).
    #[must_use]
    pub fn with_render_hint(mut self, hint: impl Into<String>) -> Self {
        self.render_hint = Some(hint.into());
        self
    }

    /// Translates this message into a message-button input spec using `name`
    /// for the response request.
    #[must_use]
    pub fn to_button_input_spec(&self, name: impl Into<String>) -> InputSpec {
        let buttons = if self.buttons.is_empty() {
            vec![MessageButton::new("ok", "OK")]
        } else {
            self.buttons.clone()
        };
        InputSpec {
            name: name.into(),
            kind: InputKind::MessageButton {
                message: self.text.clone(),
                title: self.title.clone(),
                buttons,
                icon: self.icon,
                default_button: None,
            },
            value_type: BindingType::Any,
            shape: BindingShape::Scalar,
            constraints: BindingConstraints::default(),
            default: None,
            required: true,
            description: String::new(),
        }
    }
}

/// Structured form field specification.
#[derive(Debug, Clone, PartialEq)]
pub struct FormFieldSpec {
    /// Field key used in the [`InputValue::Form`] response map.
    pub name: String,
    /// Host-rendered label.
    pub label: String,
    /// Expected value type.
    pub value_type: BindingType,
    /// Expected scalar/matrix shape.
    pub shape: BindingShape,
    /// Constraints applied to the field value.
    pub constraints: BindingConstraints,
    /// Whether the field must be present in the response.
    pub required: bool,
    /// Optional default value.
    pub default: Option<InputValue>,
    /// Choice options for select-style controls (empty for free-form fields).
    pub options: Vec<String>,
    /// Whether a text field should render as multiline.
    pub multiline: bool,
    /// Optional help/description text.
    pub description: String,
}

impl FormFieldSpec {
    /// Creates a required form field with shape inferred from `value_type`.
    #[must_use]
    pub fn new(name: impl Into<String>, label: impl Into<String>, value_type: BindingType) -> Self {
        let shape = BindingShape::inferred_for_type(&value_type);
        Self {
            name: name.into(),
            label: label.into(),
            value_type,
            shape,
            constraints: BindingConstraints::default(),
            required: true,
            default: None,
            options: Vec::new(),
            multiline: false,
            description: String::new(),
        }
    }

    /// Sets the shape.
    #[must_use]
    pub const fn with_shape(mut self, shape: BindingShape) -> Self {
        self.shape = shape;
        self
    }

    /// Sets constraints.
    #[must_use]
    pub fn with_constraints(mut self, constraints: BindingConstraints) -> Self {
        self.constraints = constraints;
        self
    }

    /// Marks the field optional.
    #[must_use]
    pub const fn optional(mut self) -> Self {
        self.required = false;
        self
    }

    /// Sets a default value.
    #[must_use]
    pub fn with_default(mut self, default: InputValue) -> Self {
        self.default = Some(default);
        self
    }

    /// Sets choice options.
    #[must_use]
    pub fn with_options<I, S>(mut self, options: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.options = options.into_iter().map(Into::into).collect();
        self
    }

    /// Marks the field as multiline text.
    #[must_use]
    pub const fn multiline(mut self) -> Self {
        self.multiline = true;
        self
    }

    /// Sets the field description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    fn validate_value(
        &self,
        value: &InputValue,
        system: teburu_core::DateSystem,
    ) -> Result<(), ConversionError> {
        validate_input_value(
            value,
            &self.value_type,
            &self.shape,
            &self.constraints,
            system,
        )?;
        if !self.options.is_empty() {
            let text = match value {
                InputValue::Text(text) => Some(text.as_str()),
                _ => None,
            };
            let Some(text) = text else {
                return Err(ConversionError::TypeMismatch {
                    expected: "choice option text".to_owned(),
                    actual: value.kind_name(),
                });
            };
            if !self.options.iter().any(|option| option == text) {
                return Err(ConversionError::constraint(
                    "allowed_values",
                    format!("value {text:?} is not one of the declared options"),
                ));
            }
        }
        Ok(())
    }
}

/// Structured form definition exposed to the host for rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct FormSpec {
    /// Form title.
    pub title: String,
    /// Optional form description/instructions.
    pub description: String,
    /// Ordered form fields.
    pub fields: Vec<FormFieldSpec>,
    /// Host-rendered submit label.
    pub submit_label: String,
    /// Host-rendered cancel label.
    pub cancel_label: String,
}

impl FormSpec {
    /// Creates an empty form with `title`.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: String::new(),
            fields: Vec::new(),
            submit_label: "Submit".to_owned(),
            cancel_label: "Cancel".to_owned(),
        }
    }

    /// Appends a field.
    #[must_use]
    pub fn with_field(mut self, field: FormFieldSpec) -> Self {
        self.fields.push(field);
        self
    }

    /// Sets the description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the submit/cancel labels.
    #[must_use]
    pub fn with_labels(
        mut self,
        submit_label: impl Into<String>,
        cancel_label: impl Into<String>,
    ) -> Self {
        self.submit_label = submit_label.into();
        self.cancel_label = cancel_label.into();
        self
    }

    /// Validates field names, constraints, and defaults.
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError`] for duplicate/empty field names or invalid
    /// field definitions.
    pub fn validate_definition(
        &self,
        system: teburu_core::DateSystem,
    ) -> Result<(), ConversionError> {
        let mut seen = std::collections::BTreeSet::new();
        for field in &self.fields {
            if field.name.is_empty() {
                return Err(ConversionError::InvalidConstraintDefinition {
                    reason: "form field name cannot be empty".to_owned(),
                });
            }
            if !seen.insert(field.name.clone()) {
                return Err(ConversionError::InvalidConstraintDefinition {
                    reason: format!("duplicate form field name {:?}", field.name),
                });
            }
            field.constraints.validate()?;
            if let BindingType::Matrix(inner) = &field.value_type
                && matches!(inner.as_ref(), BindingType::Matrix(_))
            {
                return Err(ConversionError::InvalidConstraintDefinition {
                    reason: "nested matrix field types are not supported".to_owned(),
                });
            }
            if field.value_type.is_matrix() && field.shape.is_scalar() {
                return Err(ConversionError::InvalidConstraintDefinition {
                    reason: format!(
                        "form field {:?} has matrix type but scalar shape",
                        field.name
                    ),
                });
            }
            if let Some(default) = &field.default {
                field.validate_value(default, system).map_err(|error| {
                    ConversionError::FormFieldInvalid {
                        field: field.name.clone(),
                        error: Box::new(error),
                    }
                })?;
            }
        }
        Ok(())
    }

    /// Validates a structured form response map against all fields.
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError`] for missing/unknown/invalid fields.
    pub fn validate_response(
        &self,
        values: &BTreeMap<String, InputValue>,
        system: teburu_core::DateSystem,
    ) -> Result<(), ConversionError> {
        for field in &self.fields {
            match values.get(&field.name) {
                Some(value) => field.validate_value(value, system).map_err(|error| {
                    ConversionError::FormFieldInvalid {
                        field: field.name.clone(),
                        error: Box::new(error),
                    }
                })?,
                None => {
                    if field.required {
                        return Err(ConversionError::FormFieldMissing {
                            field: field.name.clone(),
                        });
                    }
                }
            }
        }
        for name in values.keys() {
            if !self.fields.iter().any(|field| &field.name == name) {
                return Err(ConversionError::FormFieldUnexpected {
                    field: name.clone(),
                });
            }
        }
        Ok(())
    }
}

/// Kind-specific payload of an [`InputSpec`].
#[derive(Debug, Clone, PartialEq)]
pub enum InputKind {
    /// Arbitrary typed value defined by the spec schema.
    TypedValue,
    /// Prompt resembling an `InputBox` (message + optional title).
    Prompt {
        /// Optional prompt title.
        title: Option<String>,
        /// Prompt message shown to the host/user.
        message: String,
    },
    /// Message-button choice (for example a `MsgBox` response). The response
    /// is either the chosen button id as text or its 1-based index as integer.
    MessageButton {
        /// Message text.
        message: String,
        /// Optional title.
        title: Option<String>,
        /// Offered buttons (ids and labels).
        buttons: Vec<MessageButton>,
        /// Icon hint.
        icon: MessageIcon,
        /// Optional default button id hint.
        default_button: Option<String>,
    },
    /// Structured form with multiple fields. The response is
    /// [`InputValue::Form`] keyed by field name.
    Form {
        /// Form definition.
        form: FormSpec,
    },
    /// A single form-field response.
    FormField {
        /// Field definition.
        field: FormFieldSpec,
    },
    /// File/blob handle input.
    FileBlob {
        /// Accepted media types (empty means any).
        media_types: Vec<String>,
        /// Optional maximum blob size in bytes.
        max_bytes: Option<u64>,
    },
}

/// Typed input schema for prompts, forms, message buttons, files, and values.
#[derive(Debug, Clone, PartialEq)]
pub struct InputSpec {
    /// Logical input name.
    pub name: String,
    /// Request kind/payload.
    pub kind: InputKind,
    /// Expected value type for typed/prompt/form-field values.
    pub value_type: BindingType,
    /// Expected shape.
    pub shape: BindingShape,
    /// Value constraints.
    pub constraints: BindingConstraints,
    /// Optional default value.
    pub default: Option<InputValue>,
    /// Whether the response must be supplied (defaults to `true`).
    pub required: bool,
    /// Human-readable description.
    pub description: String,
}

impl InputSpec {
    fn base(name: impl Into<String>, kind: InputKind, value_type: BindingType) -> Self {
        let shape = BindingShape::inferred_for_type(&value_type);
        Self {
            name: name.into(),
            kind,
            value_type,
            shape,
            constraints: BindingConstraints::default(),
            default: None,
            required: true,
            description: String::new(),
        }
    }

    /// Creates a typed-value input spec.
    #[must_use]
    pub fn value(name: impl Into<String>, value_type: BindingType) -> Self {
        Self::base(name, InputKind::TypedValue, value_type)
    }

    /// Creates a prompt input spec with text value type and no title.
    #[must_use]
    pub fn prompt(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self::base(
            name,
            InputKind::Prompt {
                title: None,
                message: message.into(),
            },
            BindingType::Text,
        )
    }

    /// Creates a titled prompt input spec.
    #[must_use]
    pub fn prompt_titled(
        name: impl Into<String>,
        title: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::base(
            name,
            InputKind::Prompt {
                title: Some(title.into()),
                message: message.into(),
            },
            BindingType::Text,
        )
    }

    /// Creates a message-button input spec.
    #[must_use]
    pub fn message_button(
        name: impl Into<String>,
        message: impl Into<String>,
        buttons: Vec<MessageButton>,
    ) -> Self {
        Self::base(
            name,
            InputKind::MessageButton {
                message: message.into(),
                title: None,
                buttons,
                icon: MessageIcon::None,
                default_button: None,
            },
            BindingType::Any,
        )
    }

    /// Creates a structured form input spec.
    #[must_use]
    pub fn form(name: impl Into<String>, form: FormSpec) -> Self {
        Self::base(name, InputKind::Form { form }, BindingType::Any)
    }

    /// Creates a single form-field input spec.
    #[must_use]
    pub fn form_field(name: impl Into<String>, field: FormFieldSpec) -> Self {
        Self::base(name, InputKind::FormField { field }, BindingType::Any)
    }

    /// Creates a file/blob input spec.
    #[must_use]
    pub fn file_blob(
        name: impl Into<String>,
        media_types: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self::base(
            name,
            InputKind::FileBlob {
                media_types: media_types.into_iter().map(Into::into).collect(),
                max_bytes: None,
            },
            BindingType::Any,
        )
    }

    /// Sets the expected shape.
    #[must_use]
    pub const fn with_shape(mut self, shape: BindingShape) -> Self {
        self.shape = shape;
        self
    }

    /// Sets constraints.
    #[must_use]
    pub fn with_constraints(mut self, constraints: BindingConstraints) -> Self {
        self.constraints = constraints;
        self
    }

    /// Sets the default value.
    #[must_use]
    pub fn with_default(mut self, default: InputValue) -> Self {
        self.default = Some(default);
        self
    }

    /// Marks the input optional.
    #[must_use]
    pub const fn optional(mut self) -> Self {
        self.required = false;
        self
    }

    /// Sets the description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Overrides the value type (useful for prompts/message buttons/forms
    /// whose payload kind does not dictate the response type).
    #[must_use]
    pub fn with_value_type(mut self, value_type: BindingType) -> Self {
        self.value_type = value_type;
        self
    }

    /// Sets the icon of a message-button spec (no-op for other kinds).
    #[must_use]
    pub fn with_icon(mut self, icon: MessageIcon) -> Self {
        if let InputKind::MessageButton { icon: slot, .. } = &mut self.kind {
            *slot = icon;
        }
        self
    }

    /// Sets the default button id of a message-button spec (no-op for other
    /// kinds).
    #[must_use]
    pub fn with_default_button(mut self, button_id: impl Into<String>) -> Self {
        if let InputKind::MessageButton { default_button, .. } = &mut self.kind {
            *default_button = Some(button_id.into());
        }
        self
    }

    /// Sets the maximum blob size for a file-blob spec (no-op for other kinds).
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        if let InputKind::FileBlob {
            max_bytes: slot, ..
        } = &mut self.kind
        {
            *slot = Some(max_bytes);
        }
        self
    }

    /// Validates the spec definition itself (constraints, shape/type, default).
    ///
    /// # Errors
    ///
    /// Returns [`ConversionError`] for invalid definitions.
    pub fn validate_definition(
        &self,
        system: teburu_core::DateSystem,
    ) -> Result<(), ConversionError> {
        if self.name.is_empty() {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "input spec name cannot be empty".to_owned(),
            });
        }
        self.constraints.validate()?;
        if let BindingType::Matrix(inner) = &self.value_type
            && matches!(inner.as_ref(), BindingType::Matrix(_))
        {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "nested matrix input types are not supported".to_owned(),
            });
        }
        if self.value_type.is_matrix() && self.shape.is_scalar() {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "matrix input type requires a matrix shape".to_owned(),
            });
        }
        if let BindingShape::Matrix { rows, cols } = self.shape
            && (rows == Some(0) || cols == Some(0))
        {
            return Err(ConversionError::InvalidConstraintDefinition {
                reason: "matrix dimensions must be greater than zero".to_owned(),
            });
        }
        match &self.kind {
            InputKind::MessageButton {
                buttons,
                default_button,
                ..
            } => {
                if buttons.is_empty() {
                    return Err(ConversionError::InvalidConstraintDefinition {
                        reason: "message-button input requires at least one button".to_owned(),
                    });
                }
                for button in buttons {
                    if button.id.is_empty() {
                        return Err(ConversionError::InvalidConstraintDefinition {
                            reason: "message button id cannot be empty".to_owned(),
                        });
                    }
                }
                let mut ids = std::collections::BTreeSet::new();
                for button in buttons {
                    if !ids.insert(button.id.as_str()) {
                        return Err(ConversionError::InvalidConstraintDefinition {
                            reason: format!("duplicate message button id {:?}", button.id),
                        });
                    }
                }
                if let Some(default_button) = default_button
                    && !ids.contains(default_button.as_str())
                {
                    return Err(ConversionError::InvalidConstraintDefinition {
                        reason: format!(
                            "default button {default_button:?} is not one of the declared buttons"
                        ),
                    });
                }
            }
            InputKind::Form { form } => form.validate_definition(system)?,
            InputKind::FormField { field } => {
                if field.name.is_empty() {
                    return Err(ConversionError::InvalidConstraintDefinition {
                        reason: "form field name cannot be empty".to_owned(),
                    });
                }
                FormSpec::new("field")
                    .with_field(field.clone())
                    .validate_definition(system)?;
            }
            InputKind::FileBlob { max_bytes, .. } => {
                if *max_bytes == Some(0) {
                    return Err(ConversionError::InvalidConstraintDefinition {
                        reason: "file blob max_bytes must be greater than zero".to_owned(),
                    });
                }
            }
            InputKind::TypedValue | InputKind::Prompt { .. } => {}
        }
        if let Some(default) = &self.default {
            self.validate_response_value(default, system)?;
        }
        Ok(())
    }

    fn validate_response_value(
        &self,
        value: &InputValue,
        system: teburu_core::DateSystem,
    ) -> Result<(), ConversionError> {
        match &self.kind {
            InputKind::MessageButton { buttons, .. } => {
                if !value.is_scalar() {
                    return Err(ConversionError::ShapeMismatch {
                        expected: "message button response".to_owned(),
                        actual: value.kind_name().to_owned(),
                    });
                }
                match value {
                    InputValue::Text(id) => {
                        if buttons.iter().any(|button| &button.id == id) {
                            Ok(())
                        } else {
                            Err(ConversionError::InvalidMessageButton {
                                value: format!("{id:?}"),
                            })
                        }
                    }
                    InputValue::Integer(index) => {
                        if *index >= 1 && (*index as u128) <= buttons.len() as u128 {
                            Ok(())
                        } else {
                            Err(ConversionError::InvalidMessageButton {
                                value: index.to_string(),
                            })
                        }
                    }
                    other => Err(ConversionError::TypeMismatch {
                        expected: "message button id or 1-based index".to_owned(),
                        actual: other.kind_name(),
                    }),
                }
            }
            InputKind::Form { form } => match value {
                InputValue::Form(fields) => form.validate_response(fields, system),
                other => Err(ConversionError::TypeMismatch {
                    expected: "form response".to_owned(),
                    actual: other.kind_name(),
                }),
            },
            InputKind::FormField { field } => match value {
                InputValue::Form(_) | InputValue::Blob(_) => Err(ConversionError::TypeMismatch {
                    expected: field.value_type.describe(),
                    actual: value.kind_name(),
                }),
                _ => field.validate_value(value, system),
            },
            InputKind::FileBlob {
                media_types,
                max_bytes,
            } => match value {
                InputValue::Blob(blob) => {
                    if let Some(max_bytes) = max_bytes {
                        let size = u64::try_from(blob.data.len()).unwrap_or(u64::MAX);
                        if size > *max_bytes {
                            return Err(ConversionError::BlobTooLarge {
                                size,
                                limit: *max_bytes,
                            });
                        }
                    }
                    if !media_types.is_empty() {
                        let accepted = blob.media_type.as_ref().is_some_and(|media| {
                            media_types
                                .iter()
                                .any(|allowed| allowed.eq_ignore_ascii_case(media))
                        });
                        if !accepted {
                            return Err(ConversionError::constraint(
                                "media_type",
                                format!(
                                    "blob media type {:?} is not one of {media_types:?}",
                                    blob.media_type
                                ),
                            ));
                        }
                    }
                    Ok(())
                }
                other => Err(ConversionError::TypeMismatch {
                    expected: "blob".to_owned(),
                    actual: other.kind_name(),
                }),
            },
            InputKind::TypedValue | InputKind::Prompt { .. } => validate_input_value(
                value,
                &self.value_type,
                &self.shape,
                &self.constraints,
                system,
            ),
        }
    }

    /// Validates a response value against this spec's kind, schema, and
    /// constraints.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ConversionError`] for invalid responses.
    pub fn validate_response(
        &self,
        value: &InputValue,
        system: teburu_core::DateSystem,
    ) -> Result<(), ConversionError> {
        self.validate_response_value(value, system)
    }
}

/// A concrete runtime input request.
#[derive(Debug, Clone, PartialEq)]
pub struct InputRequest {
    /// Unique request id within the active workflow run.
    pub id: RequestId,
    /// Input schema and kind.
    pub spec: InputSpec,
    /// Optional workflow/origin label for diagnostics.
    pub origin: Option<String>,
}

impl InputRequest {
    /// Creates a request with `id` and `spec`.
    #[must_use]
    pub fn new(id: impl Into<RequestId>, spec: InputSpec) -> Self {
        Self {
            id: id.into(),
            spec,
            origin: None,
        }
    }

    /// Creates a request and sets its origin label.
    #[must_use]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }

    /// Returns the request's logical input name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.spec.name
    }

    /// Validates a response value and wraps it as an [`InputResponse`].
    ///
    /// # Errors
    ///
    /// Returns a typed [`ConversionError`] when validation fails.
    pub fn validate_response(
        &self,
        value: InputValue,
        system: teburu_core::DateSystem,
    ) -> Result<InputResponse, ConversionError> {
        self.spec.validate_response(&value, system)?;
        Ok(InputResponse {
            id: self.id.clone(),
            value,
        })
    }
}

/// Host response to a pending input request.
#[derive(Debug, Clone, PartialEq)]
pub struct InputResponse {
    /// Corresponding request id.
    pub id: RequestId,
    /// Validated response value.
    pub value: InputValue,
}

impl InputResponse {
    /// Creates a response.
    #[must_use]
    pub fn new(id: impl Into<RequestId>, value: InputValue) -> Self {
        Self {
            id: id.into(),
            value,
        }
    }
}

/// HTTP method for a network capability request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum HttpMethod {
    /// `GET`
    #[default]
    Get,
    /// `POST`
    Post,
    /// `PUT`
    Put,
    /// `DELETE`
    Delete,
    /// `PATCH`
    Patch,
    /// `HEAD`
    Head,
}

impl HttpMethod {
    /// Returns the uppercase HTTP verb.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
            Self::Patch => "PATCH",
            Self::Head => "HEAD",
        }
    }
}

impl fmt::Display for HttpMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Host-mediated HTTP(S) request specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequestSpec {
    /// HTTP method.
    pub method: HttpMethod,
    /// Absolute `http://` or `https://` URL.
    pub url: String,
    /// Request headers.
    pub headers: BTreeMap<String, String>,
    /// Optional request body bytes.
    pub body: Option<Vec<u8>>,
    /// Caller-declared deterministic timeout bound in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether redirects may be followed by the host transport.
    pub follow_redirects: bool,
}

impl HttpRequestSpec {
    /// Creates a GET request for `url`.
    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: HttpMethod::Get,
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            follow_redirects: false,
        }
    }

    /// Creates a request with the given method and URL.
    #[must_use]
    pub fn new(method: HttpMethod, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            follow_redirects: false,
        }
    }

    /// Sets a header.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Sets the body.
    #[must_use]
    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Sets the timeout bound.
    #[must_use]
    pub const fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    /// Sets whether redirects are allowed.
    #[must_use]
    pub const fn with_follow_redirects(mut self, follow: bool) -> Self {
        self.follow_redirects = follow;
        self
    }

    /// Returns the host/domain portion of the URL (text before the first path
    /// separator or query) for allowlist matching.
    #[must_use]
    pub fn host(&self) -> &str {
        let rest = self
            .url
            .split_once("://")
            .map(|(_, rest)| rest)
            .unwrap_or(&self.url);
        rest.split(['/', '?', '#']).next().unwrap_or(rest)
    }
}

/// Virtual filesystem operation requested through the capability protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VfsOperation {
    /// Read file bytes.
    Read {
        /// Normalized sandbox path.
        path: String,
    },
    /// Write/create file bytes.
    Write {
        /// Normalized sandbox path.
        path: String,
        /// Bytes to write.
        data: Vec<u8>,
    },
    /// Check whether a file exists.
    Exists {
        /// Normalized sandbox path.
        path: String,
    },
    /// List directory entries.
    List {
        /// Normalized sandbox path.
        path: String,
    },
    /// Create a directory.
    CreateDir {
        /// Normalized sandbox path.
        path: String,
    },
    /// Remove a file.
    Remove {
        /// Normalized sandbox path.
        path: String,
    },
}

impl VfsOperation {
    /// Returns the path being operated on.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::Read { path }
            | Self::Write { path, .. }
            | Self::Exists { path }
            | Self::List { path }
            | Self::CreateDir { path }
            | Self::Remove { path } => path,
        }
    }
}

/// Clipboard capability operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardOperation {
    /// Read clipboard text.
    ReadText,
    /// Write clipboard text.
    WriteText {
        /// Text to write.
        text: String,
    },
    /// Read clipboard bytes.
    ReadBytes,
    /// Write clipboard bytes.
    WriteBytes {
        /// Bytes to write.
        data: Vec<u8>,
    },
}

/// Capability requested from the host through the suspend/resume protocol.
#[derive(Debug, Clone, PartialEq)]
pub enum CapabilityKind {
    /// Virtual filesystem operation.
    Vfs(VfsOperation),
    /// Host-mediated HTTP(S) request.
    Http(HttpRequestSpec),
    /// Environment variable lookup.
    EnvironmentLookup {
        /// Variable name.
        name: String,
    },
    /// Clipboard access.
    Clipboard(ClipboardOperation),
    /// Host-object factory resolution (allowlisted, sandbox-safe).
    HostObject {
        /// Registered factory class/prog-id.
        class: String,
        /// Arguments passed to the factory.
        arguments: Vec<InputValue>,
    },
    /// External-data/linked-data request.
    ExternalData {
        /// Source identifier.
        source: String,
        /// Optional query expression.
        query: Option<String>,
    },
    /// Custom host capability identified by `name`.
    Custom {
        /// Capability name.
        name: String,
        /// String parameters.
        parameters: BTreeMap<String, String>,
    },
}

impl CapabilityKind {
    /// Returns the stable capability name (`vfs`, `http`, `environment`,
    /// `clipboard`, `host_object`, `external_data`, or `custom:<name>`).
    #[must_use]
    pub fn capability_name(&self) -> String {
        match self {
            Self::Vfs(_) => "vfs".to_owned(),
            Self::Http(_) => "http".to_owned(),
            Self::EnvironmentLookup { .. } => "environment".to_owned(),
            Self::Clipboard(_) => "clipboard".to_owned(),
            Self::HostObject { .. } => "host_object".to_owned(),
            Self::ExternalData { .. } => "external_data".to_owned(),
            Self::Custom { name, .. } => format!("custom:{name}"),
        }
    }

    /// Returns the request payload size in bytes for limit enforcement.
    #[must_use]
    pub fn request_size_bytes(&self) -> u64 {
        let len_u64 = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
        let base: u64 = 8;
        let extra = match self {
            Self::Vfs(operation) => match operation {
                VfsOperation::Read { path }
                | VfsOperation::Exists { path }
                | VfsOperation::List { path }
                | VfsOperation::CreateDir { path }
                | VfsOperation::Remove { path } => len_u64(path.len()),
                VfsOperation::Write { path, data } => {
                    len_u64(path.len()).saturating_add(len_u64(data.len()))
                }
            },
            Self::Http(request) => {
                let headers: u64 = request.headers.iter().fold(0u64, |total, (name, value)| {
                    total
                        .saturating_add(len_u64(name.len()))
                        .saturating_add(len_u64(value.len()))
                });
                len_u64(request.url.len())
                    .saturating_add(headers)
                    .saturating_add(request.body.as_ref().map_or(0, |body| len_u64(body.len())))
            }
            Self::EnvironmentLookup { name } => len_u64(name.len()),
            Self::Clipboard(operation) => match operation {
                ClipboardOperation::ReadText | ClipboardOperation::ReadBytes => 0,
                ClipboardOperation::WriteText { text } => len_u64(text.len()),
                ClipboardOperation::WriteBytes { data } => len_u64(data.len()),
            },
            Self::HostObject { class, arguments } => arguments
                .iter()
                .fold(len_u64(class.len()), |total, argument| {
                    total.saturating_add(input_value_size_bytes(argument))
                }),
            Self::ExternalData { source, query } => len_u64(source.len())
                .saturating_add(query.as_ref().map_or(0, |query| len_u64(query.len()))),
            Self::Custom { name, parameters } => {
                parameters
                    .iter()
                    .fold(len_u64(name.len()), |total, (key, value)| {
                        total
                            .saturating_add(len_u64(key.len()))
                            .saturating_add(len_u64(value.len()))
                    })
            }
        };
        base.saturating_add(extra)
    }
}

/// Allowlist and consent metadata attached to a capability request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityPolicy {
    /// Allowed targets (HTTP hosts, VFS mount roots, environment names,
    /// host-object classes, etc.). Empty means deny by default.
    pub allowlist: Vec<String>,
    /// Whether the host must obtain user/app consent before resolving.
    pub require_consent: bool,
    /// Optional maximum response payload size requested by the engine.
    pub max_bytes: Option<u64>,
    /// Optional deterministic timeout bound in milliseconds.
    pub timeout_ms: Option<u64>,
    /// Whether HTTP redirects may be followed.
    pub allow_redirects: bool,
}

impl Default for CapabilityPolicy {
    fn default() -> Self {
        Self {
            allowlist: Vec::new(),
            require_consent: true,
            max_bytes: None,
            timeout_ms: None,
            allow_redirects: false,
        }
    }
}

impl CapabilityPolicy {
    /// Creates a deny-by-default policy.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the allowlist entries.
    #[must_use]
    pub fn with_allowlist<I, S>(mut self, entries: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowlist = entries.into_iter().map(Into::into).collect();
        self
    }

    /// Sets consent requirement metadata.
    #[must_use]
    pub const fn with_require_consent(mut self, require_consent: bool) -> Self {
        self.require_consent = require_consent;
        self
    }

    /// Sets the response byte bound request.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }

    /// Sets the timeout bound metadata.
    #[must_use]
    pub const fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    /// Sets whether redirects are allowed.
    #[must_use]
    pub const fn with_allow_redirects(mut self, allow: bool) -> Self {
        self.allow_redirects = allow;
        self
    }

    /// Returns whether `subject` matches the allowlist (case-insensitive exact
    /// match, or a host suffix match for `*.example.com` style entries). An
    /// empty allowlist denies everything.
    #[must_use]
    pub fn permits(&self, subject: &str) -> bool {
        let subject_folded = subject.to_lowercase();
        self.allowlist.iter().any(|entry| {
            let entry_folded = entry.to_lowercase();
            if let Some(suffix) = entry_folded.strip_prefix("*.") {
                subject_folded == suffix || subject_folded.ends_with(&format!(".{suffix}"))
            } else {
                entry_folded == subject_folded
            }
        })
    }

    /// Validates policy metadata.
    ///
    /// # Errors
    ///
    /// Returns a reason string for zero bounds or empty allowlist entries.
    pub fn validate(&self) -> Result<(), String> {
        if self.max_bytes == Some(0) {
            return Err("capability max_bytes must be greater than zero".to_owned());
        }
        if self.timeout_ms == Some(0) {
            return Err("capability timeout_ms must be greater than zero".to_owned());
        }
        if self.allowlist.iter().any(|entry| entry.trim().is_empty()) {
            return Err("capability allowlist entries cannot be empty".to_owned());
        }
        Ok(())
    }
}

/// A concrete capability request sent to the host while execution is suspended.
#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityRequest {
    /// Unique request id within the active run.
    pub id: RequestId,
    /// Capability operation/request payload.
    pub kind: CapabilityKind,
    /// Allowlist/consent/limit metadata.
    pub policy: CapabilityPolicy,
    /// Human-readable description.
    pub description: String,
    /// Optional origin label.
    pub origin: Option<String>,
}

impl CapabilityRequest {
    /// Creates a capability request with deny-by-default policy metadata.
    #[must_use]
    pub fn new(id: impl Into<RequestId>, kind: CapabilityKind) -> Self {
        Self {
            id: id.into(),
            kind,
            policy: CapabilityPolicy::default(),
            description: String::new(),
            origin: None,
        }
    }

    /// Sets the policy metadata.
    #[must_use]
    pub fn with_policy(mut self, policy: CapabilityPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Sets the description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the origin label.
    #[must_use]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }

    /// Returns the stable capability name.
    #[must_use]
    pub fn capability_name(&self) -> String {
        self.kind.capability_name()
    }

    /// Validates request definition and limits.
    ///
    /// # Errors
    ///
    /// Returns a human-readable reason string when invalid.
    pub fn validate_definition(&self, limits: &Limits) -> Result<(), String> {
        if self.id.as_str().is_empty() {
            return Err("capability request id cannot be empty".to_owned());
        }
        self.policy.validate()?;
        if let CapabilityKind::Http(request) = &self.kind {
            if !(request.url.starts_with("http://") || request.url.starts_with("https://")) {
                return Err("HTTP capability URL must use http:// or https://".to_owned());
            }
            if request.url.len() as u64 > limits.max_network_request_bytes {
                return Err(format!(
                    "HTTP request URL exceeds max_network_request_bytes ({})",
                    limits.max_network_request_bytes
                ));
            }
            if let Some(timeout) = request.timeout_ms
                && timeout == 0
            {
                return Err("HTTP timeout_ms must be greater than zero".to_owned());
            }
        }
        if let CapabilityKind::Vfs(operation) = &self.kind
            && operation.path().trim().is_empty()
        {
            return Err("VFS operation path cannot be empty".to_owned());
        }
        if self.kind.request_size_bytes() > limits.max_network_request_bytes {
            return Err(format!(
                "capability request payload exceeds max_network_request_bytes ({})",
                limits.max_network_request_bytes
            ));
        }
        Ok(())
    }
}

/// Successful VFS operation result variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VfsResult {
    /// File contents read.
    Data(Vec<u8>),
    /// Existence check result.
    Exists(bool),
    /// Directory listing entries.
    Listing(Vec<String>),
    /// Bytes written.
    Written {
        /// Number of bytes written.
        bytes: u64,
    },
    /// Directory created.
    Created,
    /// File removed.
    Removed,
    /// Operation acknowledged without extra data.
    Ok,
}

/// Host HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers.
    pub headers: BTreeMap<String, String>,
    /// Response body bytes.
    pub body: Vec<u8>,
    /// Final URL after redirects, if any.
    pub final_url: Option<String>,
}

impl HttpResponse {
    /// Creates a response with `status` and `body`.
    #[must_use]
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: BTreeMap::new(),
            body: body.into(),
            final_url: None,
        }
    }

    /// Sets a response header.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Sets the final URL after redirects.
    #[must_use]
    pub fn with_final_url(mut self, final_url: impl Into<String>) -> Self {
        self.final_url = Some(final_url.into());
        self
    }
}

/// Host capability response payload.
#[derive(Debug, Clone, PartialEq)]
pub enum CapabilityResult {
    /// VFS operation result.
    Vfs(VfsResult),
    /// HTTP response.
    Http(HttpResponse),
    /// Environment variable lookup result.
    EnvironmentLookup {
        /// Variable value, if present.
        value: Option<String>,
    },
    /// Clipboard read/write result.
    Clipboard {
        /// Clipboard text payload, if any.
        text: Option<String>,
        /// Clipboard binary payload, if any.
        bytes: Option<Vec<u8>>,
    },
    /// Host-object resolution result.
    HostObject {
        /// Opaque sandbox-safe handle id.
        handle: String,
        /// Optional string properties/facade descriptors.
        properties: BTreeMap<String, String>,
    },
    /// External data payload.
    ExternalData {
        /// Raw external data payload.
        payload: Vec<u8>,
    },
    /// Custom capability result.
    Custom {
        /// Typed result value.
        value: InputValue,
    },
    /// Host denied the capability (policy/consent/allowlist).
    Denied {
        /// Denial reason.
        reason: String,
    },
    /// Host capability failed.
    Failed {
        /// Failure message.
        message: String,
    },
    /// Host capability timed out deterministically.
    Timeout {
        /// Timeout message.
        message: String,
    },
}

impl CapabilityResult {
    /// Returns whether this is a valid response payload for `kind` and within
    /// configured limits.
    ///
    /// # Errors
    ///
    /// Returns a reason string when the result kind mismatches the request or
    /// exceeds a limit.
    pub fn validate_for(&self, request: &CapabilityRequest, limits: &Limits) -> Result<(), String> {
        match self {
            Self::Denied { .. } | Self::Failed { .. } | Self::Timeout { .. } => return Ok(()),
            _ => {}
        }
        match (&request.kind, self) {
            (CapabilityKind::Vfs(operation), Self::Vfs(result)) => {
                let matches = matches!(
                    (operation, result),
                    (VfsOperation::Read { .. }, VfsResult::Data(_))
                        | (
                            VfsOperation::Write { .. },
                            VfsResult::Written { .. } | VfsResult::Ok
                        )
                        | (VfsOperation::Exists { .. }, VfsResult::Exists(_))
                        | (VfsOperation::List { .. }, VfsResult::Listing(_))
                        | (
                            VfsOperation::CreateDir { .. },
                            VfsResult::Created | VfsResult::Ok
                        )
                        | (
                            VfsOperation::Remove { .. },
                            VfsResult::Removed | VfsResult::Ok
                        )
                );
                if !matches {
                    return Err(format!(
                        "VFS result does not match requested operation {}",
                        operation.path()
                    ));
                }
                match result {
                    VfsResult::Data(data) => {
                        let size = data.len() as u64;
                        if size > limits.max_file_bytes {
                            return Err(format!(
                                "VFS read payload {size} bytes exceeds max_file_bytes ({})",
                                limits.max_file_bytes
                            ));
                        }
                        if let Some(max_bytes) = request.policy.max_bytes
                            && size > max_bytes
                        {
                            return Err(format!(
                                "VFS read payload {size} bytes exceeds request max_bytes ({max_bytes})"
                            ));
                        }
                    }
                    VfsResult::Written { bytes } => {
                        if *bytes > limits.max_file_bytes {
                            return Err(format!(
                                "VFS written bytes {bytes} exceeds max_file_bytes ({})",
                                limits.max_file_bytes
                            ));
                        }
                    }
                    VfsResult::Listing(entries) => {
                        let total: u64 = entries.iter().fold(0u64, |total, entry| {
                            total.saturating_add(entry.len() as u64)
                        });
                        if total > limits.max_file_bytes {
                            return Err(format!(
                                "VFS listing exceeds max_file_bytes ({})",
                                limits.max_file_bytes
                            ));
                        }
                    }
                    VfsResult::Exists(_)
                    | VfsResult::Created
                    | VfsResult::Removed
                    | VfsResult::Ok => {}
                }
                Ok(())
            }
            (CapabilityKind::Http(request_spec), Self::Http(response)) => {
                if !(100..=599).contains(&response.status) {
                    return Err(format!(
                        "HTTP status {} is outside 100..=599",
                        response.status
                    ));
                }
                let size = response.body.len() as u64;
                if size > limits.max_network_response_bytes {
                    return Err(format!(
                        "HTTP response body {size} bytes exceeds max_network_response_bytes ({})",
                        limits.max_network_response_bytes
                    ));
                }
                if let Some(max_bytes) = request_spec_response_limit(request_spec, &request.policy)
                    && size > max_bytes
                {
                    return Err(format!(
                        "HTTP response body {size} bytes exceeds request max_bytes ({max_bytes})"
                    ));
                }
                if let Some(final_url) = &response.final_url
                    && final_url != &request_spec.url
                    && !request.policy.allow_redirects
                {
                    return Err(
                        "HTTP redirect response received but redirects are not allowed by policy"
                            .to_owned(),
                    );
                }
                Ok(())
            }
            (CapabilityKind::EnvironmentLookup { .. }, Self::EnvironmentLookup { .. }) => {
                if let Self::EnvironmentLookup { value: Some(value) } = self
                    && value.len() as u64 > limits.max_input_bytes
                {
                    return Err("environment value exceeds max_input_bytes".to_owned());
                }
                Ok(())
            }
            (CapabilityKind::Clipboard(_), Self::Clipboard { text, bytes }) => {
                let size = text.as_ref().map_or(0u64, |text| text.len() as u64)
                    + bytes.as_ref().map_or(0u64, |bytes| bytes.len() as u64);
                if size > limits.max_input_bytes {
                    return Err(format!(
                        "clipboard payload {size} bytes exceeds max_input_bytes ({})",
                        limits.max_input_bytes
                    ));
                }
                Ok(())
            }
            (CapabilityKind::HostObject { .. }, Self::HostObject { .. }) => Ok(()),
            (CapabilityKind::ExternalData { .. }, Self::ExternalData { payload }) => {
                let size = payload.len() as u64;
                if size > limits.max_network_response_bytes {
                    return Err(format!(
                        "external data payload {size} bytes exceeds max_network_response_bytes ({})",
                        limits.max_network_response_bytes
                    ));
                }
                Ok(())
            }
            (CapabilityKind::Custom { .. }, Self::Custom { value }) => {
                let size = input_value_size_bytes(value);
                if size > limits.max_input_bytes {
                    return Err(format!(
                        "custom capability payload {size} bytes exceeds max_input_bytes ({})",
                        limits.max_input_bytes
                    ));
                }
                Ok(())
            }
            _ => Err(format!(
                "capability result kind does not match requested capability {}",
                request.capability_name()
            )),
        }
    }
}

fn request_spec_response_limit(spec: &HttpRequestSpec, policy: &CapabilityPolicy) -> Option<u64> {
    let _ = spec;
    policy.max_bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use teburu_core::date::DateSystem;

    #[test]
    fn typed_input_spec_validates_responses() {
        let spec = InputSpec::value("count", BindingType::Integer)
            .with_constraints(BindingConstraints::new().with_min(1.0).with_max(10.0));
        assert_eq!(
            spec.validate_response(&InputValue::Integer(5), DateSystem::Date1900),
            Ok(())
        );
        assert!(
            spec.validate_response(&InputValue::Integer(11), DateSystem::Date1900)
                .is_err()
        );
        assert!(
            spec.validate_response(&InputValue::Text("5".to_owned()), DateSystem::Date1900)
                .is_err()
        );
    }

    #[test]
    fn message_button_and_form_specs_validate() {
        let button_spec = InputSpec::message_button(
            "choice",
            "Proceed?",
            vec![
                MessageButton::new("yes", "Yes"),
                MessageButton::new("no", "No"),
            ],
        );
        assert!(
            button_spec
                .validate_response(&InputValue::Text("yes".to_owned()), DateSystem::Date1900)
                .is_ok()
        );
        assert!(
            button_spec
                .validate_response(&InputValue::Integer(2), DateSystem::Date1900)
                .is_ok()
        );
        assert!(
            button_spec
                .validate_response(&InputValue::Integer(3), DateSystem::Date1900)
                .is_err()
        );

        let form = FormSpec::new("Details")
            .with_field(FormFieldSpec::new("name", "Name", BindingType::Text))
            .with_field(FormFieldSpec::new("age", "Age", BindingType::Integer).optional());
        let form_spec = InputSpec::form("details", form.clone());
        let mut responses = BTreeMap::new();
        responses.insert("name".to_owned(), InputValue::Text("Ada".to_owned()));
        assert!(
            form_spec
                .validate_response(&InputValue::Form(responses.clone()), DateSystem::Date1900)
                .is_ok()
        );
        responses.insert("extra".to_owned(), InputValue::Bool(true));
        assert!(
            form_spec
                .validate_response(&InputValue::Form(responses), DateSystem::Date1900)
                .is_err()
        );
    }

    #[test]
    fn capability_policy_allowlist_and_result_validation() {
        assert!(!CapabilityPolicy::new().permits("example.com"));
        let policy = CapabilityPolicy::new()
            .with_allowlist(["example.com", "*.data.test"])
            .with_require_consent(false);
        assert!(policy.permits("EXAMPLE.com"));
        assert!(policy.permits("api.data.test"));
        assert!(!policy.permits("evil.test"));

        let request = CapabilityRequest::new(
            "fetch",
            CapabilityKind::Http(HttpRequestSpec::get("https://example.com/data")),
        )
        .with_policy(policy);
        let limits = Limits::default();
        assert_eq!(
            CapabilityResult::Http(HttpResponse::new(200, b"ok".to_vec()))
                .validate_for(&request, &limits),
            Ok(())
        );
        assert!(
            CapabilityResult::EnvironmentLookup { value: None }
                .validate_for(&request, &limits)
                .is_err()
        );
        assert_eq!(
            CapabilityResult::Denied {
                reason: "allowlist".to_owned()
            }
            .validate_for(&request, &limits),
            Ok(())
        );
    }
}
