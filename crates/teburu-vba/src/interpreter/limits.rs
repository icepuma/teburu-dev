//! Execution budgets and limit validation.

use super::{Limits, RuntimeError};

/// Execution resource limits for one interpreter instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionLimits {
    /// Maximum fuel/step ticks per [`super::Interpreter::run`] invocation.
    pub max_steps: u64,
    /// Maximum nested procedure call depth.
    pub max_call_depth: usize,
    /// Maximum array cells per array allocation.
    pub max_array_cells: usize,
    /// Maximum byte length of a produced string.
    pub max_string_bytes: usize,
    /// Maximum entries in a `Collection`.
    pub max_collection_items: usize,
    /// Maximum heap objects (classes + collections) per interpreter instance.
    pub max_objects: usize,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            max_steps: 10_000_000,
            max_call_depth: 256,
            max_array_cells: 1_000_000,
            max_string_bytes: 16 * 1024 * 1024,
            max_collection_items: 100_000,
            max_objects: 100_000,
        }
    }
}

impl From<&Limits> for ExecutionLimits {
    fn from(limits: &Limits) -> Self {
        let defaults = Self::default();
        Self {
            max_steps: limits.max_vba_steps,
            max_array_cells: usize::try_from(limits.max_array_cells).unwrap_or(usize::MAX),
            max_string_bytes: usize::try_from(limits.max_input_bytes).unwrap_or(usize::MAX),
            ..defaults
        }
    }
}

impl ExecutionLimits {
    /// Validates resource limits are non-zero.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::Unsupported`] with code
    /// `vba.runtime.invalid_limits` when a limit is zero.
    pub fn validate(&self) -> Result<(), RuntimeError> {
        for (field, value) in [
            ("max_steps", self.max_steps),
            ("max_call_depth", self.max_call_depth as u64),
            ("max_array_cells", self.max_array_cells as u64),
            ("max_string_bytes", self.max_string_bytes as u64),
            ("max_collection_items", self.max_collection_items as u64),
            ("max_objects", self.max_objects as u64),
        ] {
            if value == 0 {
                return Err(RuntimeError::Unsupported {
                    code: "vba.runtime.invalid_limits",
                    feature: field.to_string(),
                    detail: format!("execution limit '{field}' must be greater than zero"),
                });
            }
        }
        Ok(())
    }
}
