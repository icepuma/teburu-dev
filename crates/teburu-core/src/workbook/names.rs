use super::{CellRef, MAX_NAME_LEN, SheetId, WorkbookError};

/// Scope of a defined name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DefinedNameScope {
    /// Workbook-wide name.
    Workbook,
    /// Sheet-local name scoped to a specific sheet.
    Sheet(SheetId),
}

impl DefinedNameScope {
    /// Returns whether this scope is workbook-wide.
    #[must_use]
    pub const fn is_workbook(&self) -> bool {
        matches!(self, Self::Workbook)
    }

    /// Returns the scoped sheet id, if sheet-local.
    #[must_use]
    pub const fn sheet_id(&self) -> Option<&SheetId> {
        match self {
            Self::Workbook => None,
            Self::Sheet(sheet) => Some(sheet),
        }
    }
}

/// A defined name (workbook- or sheet-scoped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedName {
    name: String,
    scope: DefinedNameScope,
    hidden: bool,
    builtin: bool,
    refers_to: String,
    comment: Option<String>,
}

impl DefinedName {
    /// Creates a defined name with validated name text and non-empty raw
    /// `refers_to` formula/reference text.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError::InvalidDefinedName`] when the name or reference
    /// text violates naming rules.
    pub fn new(
        name: impl Into<String>,
        scope: DefinedNameScope,
        refers_to: impl Into<String>,
    ) -> Result<Self, WorkbookError> {
        let name = name.into();
        validate_defined_name_text(&name)?;
        let refers_to = refers_to.into();
        validate_defined_name_refers_to(&name, &refers_to)?;
        Ok(Self {
            name,
            scope,
            hidden: false,
            builtin: false,
            refers_to,
            comment: None,
        })
    }

    /// Sets the hidden flag.
    #[must_use]
    pub const fn with_hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Sets the built-in flag (for names such as `_xlnm.Print_Area`).
    #[must_use]
    pub const fn with_builtin(mut self, builtin: bool) -> Self {
        self.builtin = builtin;
        self
    }

    /// Sets an optional comment.
    #[must_use]
    pub fn with_comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = Some(comment.into());
        self
    }

    /// Returns the raw defined name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the name scope.
    #[must_use]
    pub const fn scope(&self) -> &DefinedNameScope {
        &self.scope
    }

    /// Returns whether the name is hidden.
    #[must_use]
    pub const fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Returns whether the name is a built-in name.
    #[must_use]
    pub const fn is_builtin(&self) -> bool {
        self.builtin
    }

    /// Returns the raw `refers_to` formula/reference text.
    #[must_use]
    pub fn refers_to(&self) -> &str {
        &self.refers_to
    }

    /// Returns the optional comment.
    #[must_use]
    pub fn comment(&self) -> Option<&str> {
        self.comment.as_deref()
    }

    /// Validates this defined name's text invariants.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError::InvalidDefinedName`] when the name or reference
    /// text is invalid.
    pub fn validate(&self) -> Result<(), WorkbookError> {
        validate_defined_name_text(&self.name)?;
        validate_defined_name_refers_to(&self.name, &self.refers_to)
    }
}

fn validate_defined_name_text(name: &str) -> Result<(), WorkbookError> {
    let invalid = |reason: &'static str| {
        Err(WorkbookError::InvalidDefinedName {
            name: name.to_owned(),
            reason,
        })
    };
    if name.is_empty() {
        return invalid("defined name cannot be empty");
    }
    if name.chars().count() > MAX_NAME_LEN {
        return invalid("defined name exceeds 255 characters");
    }
    let Some(first) = name.chars().next() else {
        return invalid("defined name cannot be empty");
    };
    if !(first.is_alphabetic() || first == '_' || first == '\\') {
        return invalid("defined name must start with a letter, underscore, or backslash");
    }
    if name
        .chars()
        .any(|ch| !(ch.is_alphanumeric() || matches!(ch, '_' | '.' | '\\')))
    {
        return invalid("defined name contains invalid characters");
    }
    if CellRef::parse_a1(name).is_ok() {
        return invalid("defined name cannot look like a cell reference");
    }
    Ok(())
}

fn validate_defined_name_refers_to(name: &str, refers_to: &str) -> Result<(), WorkbookError> {
    if refers_to.trim().is_empty() {
        return Err(WorkbookError::InvalidDefinedName {
            name: name.to_owned(),
            reason: "refers_to text cannot be empty",
        });
    }
    if refers_to.chars().any(char::is_control) {
        return Err(WorkbookError::InvalidDefinedName {
            name: name.to_owned(),
            reason: "refers_to text cannot contain control characters",
        });
    }
    Ok(())
}

impl super::Workbook {
    /// Changes only the formula of an existing name in the exact scope.
    ///
    /// # Errors
    /// Returns an error for an unknown name or invalid reference text.
    pub fn set_name_reference(
        &mut self,
        scope: &DefinedNameScope,
        name: &str,
        reference: &str,
    ) -> Result<usize, WorkbookError> {
        let folded = super::fold_name(name);
        let (index, entry) = self
            .defined_names
            .iter_mut()
            .enumerate()
            .find(|(_, entry)| entry.scope() == scope && super::fold_name(entry.name()) == folded)
            .ok_or_else(|| WorkbookError::InvalidDefinedName {
                name: name.to_owned(),
                reason: "unknown name in scope",
            })?;
        validate_defined_name_refers_to(name, reference)?;
        reference.clone_into(&mut entry.refers_to);
        Ok(index)
    }
}
