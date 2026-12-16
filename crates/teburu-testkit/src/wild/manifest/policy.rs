//! Wild fixture categories, redistribution and fetch policies.

use super::{FromStr, WildCorpusError, fmt, invalid_field};

/// The manifest schema supports four fixture categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WildCategory {
    /// Ordinary demo/robustness workbook fixture.
    Demo,
    /// Macro-enabled or VBA-bearing fixture; parse/preserve-only. Never auto-run macros.
    Vba,
    /// Quarantined malformed/hostile fixture; parse-only under strict limits.
    Adversarial,
    /// Raw non-package fixture such as a standalone `vbaProject.bin`.
    Raw,
}

impl WildCategory {
    /// All categories in deterministic order.
    pub const ALL: [Self; 4] = [Self::Demo, Self::Vba, Self::Adversarial, Self::Raw];

    /// Returns the canonical lowercase manifest spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Demo => "demo",
            Self::Vba => "vba",
            Self::Adversarial => "adversarial",
            Self::Raw => "raw",
        }
    }

    /// Parses a category token, rejecting unknown values.
    ///
    /// # Errors
    ///
    /// Returns [`WildCategoryParseError`] when `value` is not one of `demo`, `vba`,
    /// `adversarial`, or `raw`.
    pub fn parse(value: &str) -> Result<Self, WildCategoryParseError> {
        match value {
            "demo" => Ok(Self::Demo),
            "vba" => Ok(Self::Vba),
            "adversarial" => Ok(Self::Adversarial),
            "raw" => Ok(Self::Raw),
            _ => Err(WildCategoryParseError {
                value: value.to_owned(),
            }),
        }
    }

    /// Returns `true` for [`WildCategory::Demo`].
    #[must_use]
    pub const fn is_demo(self) -> bool {
        matches!(self, Self::Demo)
    }

    /// Returns `true` for [`WildCategory::Vba`].
    #[must_use]
    pub const fn is_vba(self) -> bool {
        matches!(self, Self::Vba)
    }

    /// Returns `true` for [`WildCategory::Adversarial`].
    #[must_use]
    pub const fn is_adversarial(self) -> bool {
        matches!(self, Self::Adversarial)
    }

    /// Returns `true` for [`WildCategory::Raw`].
    #[must_use]
    pub const fn is_raw(self) -> bool {
        matches!(self, Self::Raw)
    }

    /// Returns `true` when fixtures in this category are quarantined parse-only inputs.
    #[must_use]
    pub const fn is_quarantined(self) -> bool {
        matches!(self, Self::Adversarial)
    }

    /// Returns `true` for categories that may contain or be VBA material.
    #[must_use]
    pub const fn is_macro_related(self) -> bool {
        matches!(self, Self::Vba | Self::Raw)
    }

    /// Returns `true` if automatic macro execution is permitted for this category.
    ///
    /// This is always `false`: Teburu never auto-runs wild macros.
    #[must_use]
    pub const fn automatic_macro_execution_allowed(self) -> bool {
        false
    }
}

impl fmt::Display for WildCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for WildCategory {
    type Err = WildCategoryParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

/// Error returned when a wild-corpus category token is not recognized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildCategoryParseError {
    value: String,
}

impl WildCategoryParseError {
    /// Returns the rejected category token.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

impl fmt::Display for WildCategoryParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "unknown wild-corpus category {:?}; expected one of demo, vba, adversarial, raw",
            self.value
        )
    }
}

impl std::error::Error for WildCategoryParseError {}

/// Redistribution policy metadata for a wild fixture, when recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WildRedistributionPolicy {
    /// The fixture may be redistributed with its upstream license notices.
    Redistributable,
    /// The fixture is kept as a hash-pinned external fixture fetched on demand.
    External,
    /// The fixture is local-only and must not be committed.
    LocalOnly,
    /// Any other explicit policy token recorded by a newer manifest.
    Other(String),
}

impl WildRedistributionPolicy {
    /// Parses a policy token from a manifest string.
    ///
    /// Unknown non-empty tokens are preserved in [`WildRedistributionPolicy::Other`].
    ///
    /// # Errors
    ///
    /// Returns [`WildCorpusError`] if the token is empty.
    pub fn parse(value: &str) -> Result<Self, WildCorpusError> {
        let token = value.trim();
        if token.is_empty() {
            return Err(invalid_field(
                "redistribution",
                "redistribution",
                "policy token must not be empty",
            ));
        }
        let normalized = token.to_ascii_lowercase().replace([' ', '_'], "-");
        Ok(match normalized.as_str() {
            "redistributable" | "allowed" | "committed" | "permitted" => Self::Redistributable,
            "external" | "external-fetch" | "on-demand" => Self::External,
            "local-only" | "localonly" | "restricted" => Self::LocalOnly,
            _ => Self::Other(token.to_owned()),
        })
    }

    /// Returns the canonical token for this policy.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Redistributable => "redistributable",
            Self::External => "external",
            Self::LocalOnly => "local-only",
            Self::Other(value) => value,
        }
    }

    /// Returns `true` only for [`WildRedistributionPolicy::Redistributable`].
    #[must_use]
    pub const fn is_redistributable(&self) -> bool {
        matches!(self, Self::Redistributable)
    }
}

impl fmt::Display for WildRedistributionPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Fetch policy metadata for a wild fixture, when recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WildFetchPolicy {
    /// The fixture bytes are committed to the repository corpus.
    Committed,
    /// The fixture is hash-pinned and fetched on demand by a fetch script.
    OnDemand,
    /// The fixture is supplied only from a local corpus and never fetched/committed.
    LocalOnly,
    /// Any other explicit policy token recorded by a newer manifest.
    Other(String),
}

impl WildFetchPolicy {
    /// Parses a fetch policy token from a manifest string.
    ///
    /// Unknown non-empty tokens are preserved in [`WildFetchPolicy::Other`].
    ///
    /// # Errors
    ///
    /// Returns [`WildCorpusError`] if the token is empty.
    pub fn parse(value: &str) -> Result<Self, WildCorpusError> {
        let token = value.trim();
        if token.is_empty() {
            return Err(invalid_field(
                "fetch_policy",
                "fetch_policy",
                "policy token must not be empty",
            ));
        }
        let normalized = token.to_ascii_lowercase().replace([' ', '_'], "-");
        Ok(match normalized.as_str() {
            "committed" | "bundled" | "in-repo" | "in-repository" => Self::Committed,
            "on-demand" | "ondemand" | "external" | "fetch" => Self::OnDemand,
            "local-only" | "localonly" | "restricted" => Self::LocalOnly,
            _ => Self::Other(token.to_owned()),
        })
    }

    /// Returns the canonical token for this policy.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Committed => "committed",
            Self::OnDemand => "on-demand",
            Self::LocalOnly => "local-only",
            Self::Other(value) => value,
        }
    }
}

impl fmt::Display for WildFetchPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}
