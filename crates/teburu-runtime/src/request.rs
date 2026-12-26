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

mod capability;
mod forms;

pub(crate) use capability::validate_http_url;
pub use capability::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, ClipboardOperation,
    HttpMethod, HttpRequestSpec, HttpResponse, VfsOperation, VfsResult,
};
pub use forms::{FormFieldSpec, FormSpec};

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

#[cfg(test)]
mod tests;
