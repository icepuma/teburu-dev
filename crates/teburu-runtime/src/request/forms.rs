use super::{
    BTreeMap, BindingConstraints, BindingShape, BindingType, ConversionError, InputValue,
    validate_input_value,
};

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

    pub(super) fn validate_value(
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
