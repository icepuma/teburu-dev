use super::WorkbookError;

/// Target-mode of an external relationship (`TargetMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ExternalTargetMode {
    /// Target path is resolved within/beside the package.
    #[default]
    Internal,
    /// Target is external to the package (for example a file URI).
    External,
}

impl ExternalTargetMode {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "internal",
            Self::External => "external",
        }
    }
}

/// Reference to an external workbook (`externalBook`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalBookRef {
    target: String,
    relationship_id: Option<String>,
    target_mode: Option<ExternalTargetMode>,
    sheet_names: Vec<String>,
}

impl ExternalBookRef {
    /// Creates an external workbook reference with a validated non-empty target.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError::InvalidExternalLink`] when `target` is empty,
    /// too long, or contains control characters.
    pub fn new(target: impl Into<String>) -> Result<Self, WorkbookError> {
        let target = target.into();
        validate_external_target(&target)?;
        Ok(Self {
            target,
            relationship_id: None,
            target_mode: None,
            sheet_names: Vec::new(),
        })
    }

    /// Sets the relationship id (`r:id`) used to resolve the target part.
    #[must_use]
    pub fn with_relationship_id(mut self, relationship_id: impl Into<String>) -> Self {
        self.relationship_id = Some(relationship_id.into());
        self
    }

    /// Sets the explicit target mode.
    #[must_use]
    pub const fn with_target_mode(mut self, mode: ExternalTargetMode) -> Self {
        self.target_mode = Some(mode);
        self
    }

    /// Sets the cached external sheet names.
    #[must_use]
    pub fn with_sheet_names<I, S>(mut self, sheet_names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.sheet_names = sheet_names.into_iter().map(Into::into).collect();
        self
    }

    /// Returns the raw target URI/path text.
    #[must_use]
    pub fn target(&self) -> &str {
        &self.target
    }

    /// Returns the relationship id, if any.
    #[must_use]
    pub fn relationship_id(&self) -> Option<&str> {
        self.relationship_id.as_deref()
    }

    /// Returns the explicit target mode, if present.
    #[must_use]
    pub const fn target_mode(&self) -> Option<ExternalTargetMode> {
        self.target_mode
    }

    /// Returns the cached external sheet names.
    #[must_use]
    pub fn sheet_names(&self) -> &[String] {
        &self.sheet_names
    }

    /// Validates this external book reference.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError::InvalidExternalLink`] when the target or cached
    /// sheet names are invalid.
    pub fn validate(&self) -> Result<(), WorkbookError> {
        validate_external_target(&self.target)?;
        for name in &self.sheet_names {
            if name.trim().is_empty() || name.chars().any(char::is_control) {
                return Err(WorkbookError::InvalidExternalLink {
                    index: 0,
                    reason: "external sheet name must be non-empty without control characters",
                });
            }
        }
        Ok(())
    }
}

/// One external workbook link in a workbook (`externalReferences` entry).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalLink {
    index: u32,
    book: ExternalBookRef,
}

impl ExternalLink {
    /// Creates an external link with a 1-based index.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError`] when `index` is zero or the book reference is
    /// invalid.
    pub fn new(index: u32, book: ExternalBookRef) -> Result<Self, WorkbookError> {
        if index == 0 {
            return Err(WorkbookError::InvalidExternalLink {
                index,
                reason: "external link index must be greater than zero",
            });
        }
        book.validate()?;
        Ok(Self { index, book })
    }

    /// Returns the 1-based external link index.
    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// Returns the external workbook reference.
    #[must_use]
    pub const fn book(&self) -> &ExternalBookRef {
        &self.book
    }
}

fn validate_external_target(target: &str) -> Result<(), WorkbookError> {
    if target.trim().is_empty() {
        return Err(WorkbookError::InvalidExternalLink {
            index: 0,
            reason: "external target cannot be empty",
        });
    }
    if target.len() > 4096 {
        return Err(WorkbookError::InvalidExternalLink {
            index: 0,
            reason: "external target exceeds 4096 bytes",
        });
    }
    if target.chars().any(char::is_control) {
        return Err(WorkbookError::InvalidExternalLink {
            index: 0,
            reason: "external target cannot contain control characters",
        });
    }
    Ok(())
}
