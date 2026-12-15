//! Sandboxed environment, clipboard, and file-picker capability helpers.
//!
//! Nothing here reads the host process environment or clipboard. Values are
//! supplied explicitly by the embedder through bounded maps/stores.

use std::collections::BTreeMap;

/// Bounds for [`EnvironmentMap`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentPolicy {
    /// Whether lookup is enabled at all. Disabled returns `None` and the
    /// interpreter maps it to a typed capability denial.
    pub enabled: bool,
    /// If non-empty, only listed variable names (ASCII case-insensitive) are
    /// visible.
    pub allowlist: Vec<String>,
    /// Maximum variable name bytes.
    pub max_name_bytes: usize,
    /// Maximum value bytes.
    pub max_value_bytes: usize,
    /// Maximum stored entries.
    pub max_entries: usize,
}

impl Default for EnvironmentPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            allowlist: Vec::new(),
            max_name_bytes: 256,
            max_value_bytes: 64 * 1024,
            max_entries: 1024,
        }
    }
}

/// Bounded host-supplied environment map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvironmentMap {
    policy: EnvironmentPolicy,
    vars: BTreeMap<String, String>,
}

impl EnvironmentMap {
    /// Creates an empty enabled map with default bounds.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a disabled map (all lookups denied).
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            policy: EnvironmentPolicy {
                enabled: false,
                ..EnvironmentPolicy::default()
            },
            vars: BTreeMap::new(),
        }
    }

    /// Creates a map with explicit policy.
    #[must_use]
    pub fn with_policy(policy: EnvironmentPolicy) -> Self {
        Self {
            policy,
            vars: BTreeMap::new(),
        }
    }

    /// Adds/overwrites a variable if it satisfies the policy bounds.
    ///
    /// # Errors
    ///
    /// Returns an error message when disabled, over limits, or not allowlisted.
    pub fn insert(
        &mut self,
        name: impl Into<String>,
        value: impl Into<String>,
    ) -> Result<(), String> {
        if !self.policy.enabled {
            return Err("environment capability is disabled".to_string());
        }
        let name = name.into();
        let value = value.into();
        if name.is_empty() || name.len() > self.policy.max_name_bytes {
            return Err(format!(
                "environment variable name length {} is outside 1..={}",
                name.len(),
                self.policy.max_name_bytes
            ));
        }
        if name.contains('=') || name.contains('\0') {
            return Err("environment variable name cannot contain '=' or NUL".to_string());
        }
        if value.len() > self.policy.max_value_bytes {
            return Err(format!(
                "environment value length {} exceeds limit {}",
                value.len(),
                self.policy.max_value_bytes
            ));
        }
        let key = name.to_ascii_uppercase();
        if !self.vars.contains_key(&key) && self.vars.len() >= self.policy.max_entries {
            return Err(format!(
                "environment entry limit {} exceeded",
                self.policy.max_entries
            ));
        }
        self.vars.insert(key, value);
        Ok(())
    }

    /// Looks up a variable (ASCII case-insensitive name).
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        if !self.policy.enabled || name.len() > self.policy.max_name_bytes {
            return None;
        }
        let key = name.to_ascii_uppercase();
        if !self.policy.allowlist.is_empty()
            && !self
                .policy
                .allowlist
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(&key))
        {
            return None;
        }
        self.vars.get(&key).map(String::as_str)
    }

    /// Returns whether the capability is enabled.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.policy.enabled
    }

    /// Returns entries in deterministic `NAME=VALUE` form (sorted by name).
    #[must_use]
    pub fn entries(&self) -> Vec<(String, String)> {
        if !self.policy.enabled {
            return Vec::new();
        }
        self.vars
            .iter()
            .filter(|(key, _)| {
                self.policy.allowlist.is_empty()
                    || self
                        .policy
                        .allowlist
                        .iter()
                        .any(|allowed| allowed.eq_ignore_ascii_case(key))
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }
}

/// Clipboard bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardLimits {
    /// Maximum text length in UTF-8 bytes.
    pub max_text_bytes: usize,
    /// Maximum binary payload bytes.
    pub max_bytes: usize,
}

impl Default for ClipboardLimits {
    fn default() -> Self {
        Self {
            max_text_bytes: 256 * 1024,
            max_bytes: 1024 * 1024,
        }
    }
}

/// Bounded in-memory clipboard provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardStore {
    limits: ClipboardLimits,
    text: Option<String>,
    bytes: Option<Vec<u8>>,
    operations: usize,
}

impl ClipboardStore {
    /// Creates an empty clipboard store with default limits.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a clipboard store with explicit limits.
    #[must_use]
    pub fn with_limits(limits: ClipboardLimits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// Returns clipboard text.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// Returns clipboard bytes.
    #[must_use]
    pub fn bytes(&self) -> Option<&[u8]> {
        self.bytes.as_deref()
    }

    /// Sets clipboard text, enforcing the text bound.
    ///
    /// # Errors
    ///
    /// Returns an error when the text exceeds [`ClipboardLimits::max_text_bytes`].
    pub fn set_text(&mut self, text: impl Into<String>) -> Result<(), String> {
        let text = text.into();
        if text.len() > self.limits.max_text_bytes {
            return Err(format!(
                "clipboard text {} bytes exceeds limit {}",
                text.len(),
                self.limits.max_text_bytes
            ));
        }
        self.text = Some(text);
        self.bytes = None;
        self.operations += 1;
        Ok(())
    }

    /// Sets clipboard bytes, enforcing the byte bound.
    ///
    /// # Errors
    ///
    /// Returns an error when the payload exceeds [`ClipboardLimits::max_bytes`].
    pub fn set_bytes(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        if bytes.len() > self.limits.max_bytes {
            return Err(format!(
                "clipboard payload {} bytes exceeds limit {}",
                bytes.len(),
                self.limits.max_bytes
            ));
        }
        self.bytes = Some(bytes);
        self.text = None;
        self.operations += 1;
        Ok(())
    }

    /// Clears the clipboard.
    pub fn clear(&mut self) {
        self.text = None;
        self.bytes = None;
    }

    /// Number of write operations applied.
    #[must_use]
    pub const fn operations(&self) -> usize {
        self.operations
    }
}

/// File picker policy bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePickerPolicy {
    /// Whether pickers are allowed.
    pub enabled: bool,
    /// Allowed media types/extensions (empty = all).
    pub media_types: Vec<String>,
    /// Maximum selected entries.
    pub max_selections: usize,
    /// Maximum selected size in bytes.
    pub max_bytes: Option<u64>,
}

impl Default for FilePickerPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            media_types: Vec::new(),
            max_selections: 16,
            max_bytes: Some(8 * 1024 * 1024),
        }
    }
}
