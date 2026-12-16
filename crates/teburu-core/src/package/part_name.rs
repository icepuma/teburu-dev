//! Validate and normalize OPC part names.

use super::{FromStr, fmt};

/// Errors produced when validating or normalizing an OPC part name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PartNameError {
    /// The input was empty (or only a leading slash).
    Empty,
    /// More than one leading slash was supplied.
    MultipleLeadingSlashes,
    /// The name ended with `/`.
    TrailingSlash,
    /// An empty path segment (`//`) was present.
    EmptySegment,
    /// A `.` or `..` traversal segment (including percent-encoded variants) was present.
    Traversal,
    /// A backslash was present; part names use `/` separators only.
    Backslash,
    /// A colon was present; absolute filesystem paths and URIs are not part names.
    Colon,
    /// A character that is not allowed in a package part name was present.
    ForbiddenCharacter(char),
}

impl fmt::Display for PartNameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("package part name is empty"),
            Self::MultipleLeadingSlashes => {
                formatter.write_str("package part name has multiple leading slashes")
            }
            Self::TrailingSlash => formatter.write_str("package part name ends with '/'"),
            Self::EmptySegment => formatter.write_str("package part name has an empty segment"),
            Self::Traversal => {
                formatter.write_str("package part name contains a traversal segment")
            }
            Self::Backslash => formatter.write_str("package part name contains a backslash"),
            Self::Colon => {
                formatter.write_str("package part name contains ':' (absolute path or URI)")
            }
            Self::ForbiddenCharacter(ch) => {
                write!(
                    formatter,
                    "package part name contains forbidden character {ch:?}"
                )
            }
        }
    }
}

impl std::error::Error for PartNameError {}

/// A validated and normalized OPC package part name.
///
/// # Normalization and validation
///
/// - A single leading `/` (OPC root-relative form) is accepted and stripped;
///   the canonical stored form has **no** leading slash, matching ordinary ZIP
///   entry names (`xl/workbook.xml`). [`Self::opc_name`] formats the leading-slash
///   OPC form.
/// - Empty input, a bare `/`, multiple leading slashes, empty segments (`a//b`),
///   trailing `/`, backslashes, colons (Windows drives, `file:` URIs), `?`, `#`,
///   whitespace, control characters, and `.`/`..` segments (including
///   percent-encoded `%2e`/`%2e%2e`) are rejected.
/// - The name is always package-relative and can never escape a package root.
///
/// # Examples
///
/// ```
/// use teburu_core::package::PartName;
///
/// let name = PartName::new("/xl/workbook.xml").expect("valid part");
/// assert_eq!(name.as_str(), "xl/workbook.xml");
/// assert_eq!(name.opc_name(), "/xl/workbook.xml");
/// assert!(PartName::new("../escape.xml").is_err());
/// assert!(PartName::new("C:/absolute.xml").is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PartName(String);

impl PartName {
    /// Validates and normalizes a package part name.
    ///
    /// # Errors
    ///
    /// Returns [`PartNameError`] if the name is empty, contains traversal or
    /// absolute-path markers, or contains forbidden characters.
    pub fn new(name: impl Into<String>) -> Result<Self, PartNameError> {
        let name = name.into();
        let normalized = normalize_part_name(&name)?;
        Ok(Self(normalized))
    }

    /// Alias for [`Self::new`].
    ///
    /// # Errors
    ///
    /// Returns [`PartNameError`] if the name is invalid.
    pub fn parse(name: &str) -> Result<Self, PartNameError> {
        Self::new(name)
    }

    /// Returns the canonical package-relative name without a leading slash.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consumes the name and returns the canonical string.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }

    /// Returns the OPC-style name with a single leading slash.
    #[must_use]
    pub fn opc_name(&self) -> String {
        let mut out = String::with_capacity(self.0.len() + 1);
        out.push('/');
        out.push_str(&self.0);
        out
    }
}

impl AsRef<str> for PartName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PartName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl FromStr for PartName {
    type Err = PartNameError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::new(input)
    }
}

impl TryFrom<&str> for PartName {
    type Error = PartNameError;

    fn try_from(input: &str) -> Result<Self, Self::Error> {
        Self::new(input)
    }
}

impl TryFrom<String> for PartName {
    type Error = PartNameError;

    fn try_from(input: String) -> Result<Self, Self::Error> {
        Self::new(input)
    }
}

fn normalize_part_name(input: &str) -> Result<String, PartNameError> {
    if input.is_empty() {
        return Err(PartNameError::Empty);
    }
    let stripped = input.strip_prefix('/').unwrap_or(input);
    if stripped.is_empty() {
        return Err(PartNameError::Empty);
    }
    if stripped.starts_with('/') {
        return Err(PartNameError::MultipleLeadingSlashes);
    }
    if stripped.ends_with('/') {
        return Err(PartNameError::TrailingSlash);
    }
    for ch in stripped.chars() {
        match ch {
            '\\' => return Err(PartNameError::Backslash),
            ':' => return Err(PartNameError::Colon),
            '?' | '#' => return Err(PartNameError::ForbiddenCharacter(ch)),
            _ if ch.is_control() || ch.is_whitespace() => {
                return Err(PartNameError::ForbiddenCharacter(ch));
            }
            _ => {}
        }
    }
    for segment in stripped.split('/') {
        if segment.is_empty() {
            return Err(PartNameError::EmptySegment);
        }
        let folded = segment.to_ascii_lowercase();
        if segment == "."
            || segment == ".."
            || folded.contains("%2e")
            || folded.contains("%2f")
            || folded.contains("%5c")
        {
            return Err(PartNameError::Traversal);
        }
    }
    Ok(stripped.to_owned())
}
