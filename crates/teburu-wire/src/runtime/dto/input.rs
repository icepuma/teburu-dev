//! Runtime messages, forms and input requests.

use super::{
    BindingConstraintsDto, BindingShapeDto, BindingTypeDto, Deserialize, InputValueDto, Serialize,
};

/// Wire form of a message button.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageButtonDto {
    /// Stable button id.
    pub id: String,
    /// Host-rendered label.
    pub label: String,
}

/// Wire form of [`teburu_runtime::MessageIcon`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageIconDto {
    /// No icon.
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

/// Wire form of [`teburu_core::Severity`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeverityDto {
    /// Error severity.
    Error,
    /// Warning severity.
    Warning,
    /// Informational severity.
    Info,
}

/// Wire form of a message/notification output event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageEventDto {
    /// Optional short title.
    pub title: Option<String>,
    /// Message body text.
    pub text: String,
    /// Offered buttons.
    pub buttons: Vec<MessageButtonDto>,
    /// Icon hint.
    pub icon: MessageIconDto,
    /// Severity hint.
    pub severity: SeverityDto,
    /// Optional host-rendering guidance.
    pub render_hint: Option<String>,
}

/// Wire form of a structured form field spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormFieldSpecDto {
    /// Field key.
    pub name: String,
    /// Host-rendered label.
    pub label: String,
    /// Expected value type.
    pub value_type: BindingTypeDto,
    /// Expected shape.
    pub shape: BindingShapeDto,
    /// Constraints.
    pub constraints: BindingConstraintsDto,
    /// Whether the field is required.
    pub required: bool,
    /// Optional default value.
    pub default: Option<InputValueDto>,
    /// Choice options.
    pub options: Vec<String>,
    /// Whether a text field is multiline.
    pub multiline: bool,
    /// Help/description text.
    pub description: String,
}

/// Wire form of a structured form specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormSpecDto {
    /// Form title.
    pub title: String,
    /// Description/instructions.
    pub description: String,
    /// Ordered fields.
    pub fields: Vec<FormFieldSpecDto>,
    /// Submit button label.
    pub submit_label: String,
    /// Cancel button label.
    pub cancel_label: String,
}

/// Wire form of [`teburu_runtime::InputKind`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputKindDto {
    /// Arbitrary typed value.
    TypedValue,
    /// Prompt resembling `InputBox`.
    Prompt {
        /// Optional prompt title.
        title: Option<String>,
        /// Prompt message.
        message: String,
    },
    /// Message-button response.
    MessageButton {
        /// Message text.
        message: String,
        /// Optional title.
        title: Option<String>,
        /// Offered buttons.
        buttons: Vec<MessageButtonDto>,
        /// Icon hint.
        icon: MessageIconDto,
        /// Optional default button id.
        default_button: Option<String>,
    },
    /// Structured form.
    Form {
        /// Form definition.
        form: FormSpecDto,
    },
    /// Single form field.
    FormField {
        /// Field definition.
        field: FormFieldSpecDto,
    },
    /// File/blob handle.
    FileBlob {
        /// Accepted media types.
        media_types: Vec<String>,
        /// Optional maximum blob size.
        max_bytes: Option<u64>,
    },
}

/// Wire form of [`teburu_runtime::InputSpec`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSpecDto {
    /// Logical input name.
    pub name: String,
    /// Request kind/payload.
    pub kind: InputKindDto,
    /// Expected value type.
    pub value_type: BindingTypeDto,
    /// Expected shape.
    pub shape: BindingShapeDto,
    /// Value constraints.
    pub constraints: BindingConstraintsDto,
    /// Optional default.
    pub default: Option<InputValueDto>,
    /// Whether the response is required.
    pub required: bool,
    /// Human-readable description.
    pub description: String,
}

/// Wire form of [`teburu_runtime::InputRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputRequestDto {
    /// Unique request id.
    pub id: String,
    /// Input schema and kind.
    pub spec: InputSpecDto,
    /// Optional origin label.
    pub origin: Option<String>,
}

/// Wire form of [`teburu_runtime::InputResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputResponseDto {
    /// Matching request id.
    pub id: String,
    /// Response value.
    pub value: InputValueDto,
}
