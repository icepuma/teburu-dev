//! Shared resource limits for import, calculation, runtime, and VBA execution.
//!
//! [`Limits`] is a deterministic, target-agnostic configuration object with
//! conservative defaults and chainable builder methods. It caps archive/package
//! processing, XML nesting, sparse model size, formula complexity, evaluation and
//! VBA fuel, array sizing, inputs, network/file capability sizes, and export size.
//!
//! Every limit must be greater than zero; call [`Limits::validate`] (or
//! [`Limits::validated`]) before using a configured value in a runtime boundary.
//! Limits are injected into sessions/engines rather than read from ambient state;
//! see `docs/plan/README.md` §2.5, §2.8, and §2.9.
//!
//! # Examples
//!
//! ```
//! use teburu_core::limits::Limits;
//!
//! let limits = Limits::default()
//!     .with_max_cells(1_000)
//!     .with_max_eval_steps(50_000);
//! assert_eq!(limits.max_cells, 1_000);
//! assert!(limits.validate().is_ok());
//!
//! let invalid = Limits::default().with_max_xml_depth(0);
//! assert!(invalid.validate().is_err());
//! ```

use std::fmt;

/// One mebibyte in bytes.
pub const MIB: u64 = 1024 * 1024;

/// Resource limits shared across Teburu crates.
///
/// All byte sizes are in bytes; all counts/steps/depths are non-negative integers.
/// Defaults are intentionally generous for typical workbook workloads but bound
/// adversarial inputs (ZIP/XML bombs, huge arrays, runaway formulas, runaway VBA).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Limits {
    /// Maximum accepted archive (ZIP/OPC) input size in bytes.
    pub max_archive_bytes: u64,
    /// Maximum number of entries in an archive.
    pub max_archive_entries: u32,
    /// Maximum uncompressed size of any single archive entry/part in bytes.
    pub max_entry_bytes: u64,
    /// Maximum total uncompressed size across all archive entries in bytes.
    pub max_uncompressed_bytes: u64,
    /// Maximum XML element nesting depth while reading parts.
    pub max_xml_depth: u32,
    /// Maximum number of cells stored in a sparse workbook model.
    pub max_cells: u64,
    /// Maximum formula AST nesting/recursion depth.
    pub max_formula_depth: u32,
    /// Maximum number of AST nodes in a single parsed formula.
    pub max_formula_ast_nodes: u32,
    /// Maximum number of cells materialized by one array/spill result.
    pub max_array_cells: u64,
    /// Maximum evaluation steps per recalculation pass.
    pub max_eval_steps: u64,
    /// Maximum VBA interpreter steps per macro invocation.
    pub max_vba_steps: u64,
    /// Maximum number of named inputs accepted in one batch/manifest.
    pub max_inputs: u32,
    /// Maximum byte size of a single input payload/value.
    pub max_input_bytes: u64,
    /// Maximum number of network capability requests per execution.
    pub max_network_requests: u32,
    /// Maximum byte size of a single network request payload (URL, headers, body).
    pub max_network_request_bytes: u64,
    /// Maximum byte size of a single network response.
    pub max_network_response_bytes: u64,
    /// Maximum byte size of a single virtual file.
    pub max_file_bytes: u64,
    /// Maximum total byte size of all files in the virtual filesystem.
    pub max_vfs_total_bytes: u64,
    /// Maximum byte size of an exported bundle/JSON/NDJSON output.
    pub max_export_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_archive_bytes: 256 * MIB,
            max_archive_entries: 16_384,
            max_entry_bytes: 128 * MIB,
            max_uncompressed_bytes: 512 * MIB,
            max_xml_depth: 256,
            max_cells: 2_000_000,
            max_formula_depth: 256,
            max_formula_ast_nodes: 16_384,
            max_array_cells: 1_000_000,
            max_eval_steps: 10_000_000,
            max_vba_steps: 10_000_000,
            max_inputs: 10_000,
            max_input_bytes: 16 * MIB,
            max_network_requests: 100,
            max_network_request_bytes: MIB,
            max_network_response_bytes: 16 * MIB,
            max_file_bytes: 64 * MIB,
            max_vfs_total_bytes: 256 * MIB,
            max_export_bytes: 512 * MIB,
        }
    }
}

impl Limits {
    /// Returns the default limits (equivalent to [`Limits::default`]).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates that every limit is greater than zero.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError::Zero`] naming the first zero-valued field in a stable
    /// field order.
    pub fn validate(&self) -> Result<(), LimitError> {
        let checks: [(&'static str, u64); 19] = [
            ("max_archive_bytes", self.max_archive_bytes),
            ("max_archive_entries", u64::from(self.max_archive_entries)),
            ("max_entry_bytes", self.max_entry_bytes),
            ("max_uncompressed_bytes", self.max_uncompressed_bytes),
            ("max_xml_depth", u64::from(self.max_xml_depth)),
            ("max_cells", self.max_cells),
            ("max_formula_depth", u64::from(self.max_formula_depth)),
            (
                "max_formula_ast_nodes",
                u64::from(self.max_formula_ast_nodes),
            ),
            ("max_array_cells", self.max_array_cells),
            ("max_eval_steps", self.max_eval_steps),
            ("max_vba_steps", self.max_vba_steps),
            ("max_inputs", u64::from(self.max_inputs)),
            ("max_input_bytes", self.max_input_bytes),
            ("max_network_requests", u64::from(self.max_network_requests)),
            ("max_network_request_bytes", self.max_network_request_bytes),
            (
                "max_network_response_bytes",
                self.max_network_response_bytes,
            ),
            ("max_file_bytes", self.max_file_bytes),
            ("max_vfs_total_bytes", self.max_vfs_total_bytes),
            ("max_export_bytes", self.max_export_bytes),
        ];
        for (field, value) in checks {
            if value == 0 {
                return Err(LimitError::Zero { field });
            }
        }
        Ok(())
    }

    /// Consumes `self`, validates it, and returns it on success.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError::Zero`] if any limit is zero.
    pub fn validated(self) -> Result<Self, LimitError> {
        self.validate()?;
        Ok(self)
    }

    /// Sets [`Self::max_archive_bytes`].
    #[must_use]
    pub const fn with_max_archive_bytes(mut self, value: u64) -> Self {
        self.max_archive_bytes = value;
        self
    }

    /// Sets [`Self::max_archive_entries`].
    #[must_use]
    pub const fn with_max_archive_entries(mut self, value: u32) -> Self {
        self.max_archive_entries = value;
        self
    }

    /// Sets [`Self::max_entry_bytes`].
    #[must_use]
    pub const fn with_max_entry_bytes(mut self, value: u64) -> Self {
        self.max_entry_bytes = value;
        self
    }

    /// Sets [`Self::max_uncompressed_bytes`].
    #[must_use]
    pub const fn with_max_uncompressed_bytes(mut self, value: u64) -> Self {
        self.max_uncompressed_bytes = value;
        self
    }

    /// Sets [`Self::max_xml_depth`].
    #[must_use]
    pub const fn with_max_xml_depth(mut self, value: u32) -> Self {
        self.max_xml_depth = value;
        self
    }

    /// Sets [`Self::max_cells`].
    #[must_use]
    pub const fn with_max_cells(mut self, value: u64) -> Self {
        self.max_cells = value;
        self
    }

    /// Sets [`Self::max_formula_depth`].
    #[must_use]
    pub const fn with_max_formula_depth(mut self, value: u32) -> Self {
        self.max_formula_depth = value;
        self
    }

    /// Sets [`Self::max_formula_ast_nodes`].
    #[must_use]
    pub const fn with_max_formula_ast_nodes(mut self, value: u32) -> Self {
        self.max_formula_ast_nodes = value;
        self
    }

    /// Sets [`Self::max_array_cells`].
    #[must_use]
    pub const fn with_max_array_cells(mut self, value: u64) -> Self {
        self.max_array_cells = value;
        self
    }

    /// Sets [`Self::max_eval_steps`].
    #[must_use]
    pub const fn with_max_eval_steps(mut self, value: u64) -> Self {
        self.max_eval_steps = value;
        self
    }

    /// Sets [`Self::max_vba_steps`].
    #[must_use]
    pub const fn with_max_vba_steps(mut self, value: u64) -> Self {
        self.max_vba_steps = value;
        self
    }

    /// Sets [`Self::max_inputs`].
    #[must_use]
    pub const fn with_max_inputs(mut self, value: u32) -> Self {
        self.max_inputs = value;
        self
    }

    /// Sets [`Self::max_input_bytes`].
    #[must_use]
    pub const fn with_max_input_bytes(mut self, value: u64) -> Self {
        self.max_input_bytes = value;
        self
    }

    /// Sets [`Self::max_network_requests`].
    #[must_use]
    pub const fn with_max_network_requests(mut self, value: u32) -> Self {
        self.max_network_requests = value;
        self
    }

    /// Sets [`Self::max_network_request_bytes`].
    #[must_use]
    pub const fn with_max_network_request_bytes(mut self, value: u64) -> Self {
        self.max_network_request_bytes = value;
        self
    }

    /// Sets [`Self::max_network_response_bytes`].
    #[must_use]
    pub const fn with_max_network_response_bytes(mut self, value: u64) -> Self {
        self.max_network_response_bytes = value;
        self
    }

    /// Sets [`Self::max_file_bytes`].
    #[must_use]
    pub const fn with_max_file_bytes(mut self, value: u64) -> Self {
        self.max_file_bytes = value;
        self
    }

    /// Sets [`Self::max_vfs_total_bytes`].
    #[must_use]
    pub const fn with_max_vfs_total_bytes(mut self, value: u64) -> Self {
        self.max_vfs_total_bytes = value;
        self
    }

    /// Sets [`Self::max_export_bytes`].
    #[must_use]
    pub const fn with_max_export_bytes(mut self, value: u64) -> Self {
        self.max_export_bytes = value;
        self
    }
}

/// Validation errors for [`Limits`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LimitError {
    /// A limit field was set to zero.
    Zero {
        /// Stable name of the offending field.
        field: &'static str,
    },
}

impl fmt::Display for LimitError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Zero { field } => write!(formatter, "limit '{field}' must be greater than zero"),
        }
    }
}

impl std::error::Error for LimitError {}

#[cfg(test)]
mod tests {
    use super::{LimitError, Limits, MIB};

    #[test]
    fn defaults_are_documented_and_sensible() {
        let limits = Limits::default();
        assert_eq!(limits.max_archive_bytes, 256 * MIB);
        assert_eq!(limits.max_archive_entries, 16_384);
        assert_eq!(limits.max_entry_bytes, 128 * MIB);
        assert_eq!(limits.max_uncompressed_bytes, 512 * MIB);
        assert_eq!(limits.max_xml_depth, 256);
        assert_eq!(limits.max_cells, 2_000_000);
        assert_eq!(limits.max_formula_depth, 256);
        assert_eq!(limits.max_formula_ast_nodes, 16_384);
        assert_eq!(limits.max_array_cells, 1_000_000);
        assert_eq!(limits.max_eval_steps, 10_000_000);
        assert_eq!(limits.max_vba_steps, 10_000_000);
        assert_eq!(limits.max_inputs, 10_000);
        assert_eq!(limits.max_input_bytes, 16 * MIB);
        assert_eq!(limits.max_network_requests, 100);
        assert_eq!(limits.max_network_request_bytes, MIB);
        assert_eq!(limits.max_network_response_bytes, 16 * MIB);
        assert_eq!(limits.max_file_bytes, 64 * MIB);
        assert_eq!(limits.max_vfs_total_bytes, 256 * MIB);
        assert_eq!(limits.max_export_bytes, 512 * MIB);
        assert_eq!(limits.validate(), Ok(()));
        assert_eq!(Limits::new(), limits);
        assert_eq!(limits.clone(), limits);
        assert!(!format!("{limits:?}").is_empty());
    }

    #[test]
    fn defaults_have_ordering_sanity() {
        let limits = Limits::default();
        assert!(limits.max_entry_bytes <= limits.max_uncompressed_bytes);
        assert!(limits.max_archive_bytes <= limits.max_uncompressed_bytes);
        assert!(limits.max_network_request_bytes <= limits.max_network_response_bytes);
        assert!(limits.max_file_bytes <= limits.max_vfs_total_bytes);
        assert!(limits.max_formula_ast_nodes >= limits.max_formula_depth);
        assert!(limits.max_export_bytes >= limits.max_archive_bytes);
    }

    #[test]
    fn builders_override_every_field() {
        let limits = Limits::default()
            .with_max_archive_bytes(1)
            .with_max_archive_entries(2)
            .with_max_entry_bytes(3)
            .with_max_uncompressed_bytes(4)
            .with_max_xml_depth(5)
            .with_max_cells(6)
            .with_max_formula_depth(7)
            .with_max_formula_ast_nodes(8)
            .with_max_array_cells(9)
            .with_max_eval_steps(10)
            .with_max_vba_steps(11)
            .with_max_inputs(12)
            .with_max_input_bytes(13)
            .with_max_network_requests(14)
            .with_max_network_request_bytes(15)
            .with_max_network_response_bytes(16)
            .with_max_file_bytes(17)
            .with_max_vfs_total_bytes(18)
            .with_max_export_bytes(19);
        assert_eq!(limits.max_archive_bytes, 1);
        assert_eq!(limits.max_archive_entries, 2);
        assert_eq!(limits.max_entry_bytes, 3);
        assert_eq!(limits.max_uncompressed_bytes, 4);
        assert_eq!(limits.max_xml_depth, 5);
        assert_eq!(limits.max_cells, 6);
        assert_eq!(limits.max_formula_depth, 7);
        assert_eq!(limits.max_formula_ast_nodes, 8);
        assert_eq!(limits.max_array_cells, 9);
        assert_eq!(limits.max_eval_steps, 10);
        assert_eq!(limits.max_vba_steps, 11);
        assert_eq!(limits.max_inputs, 12);
        assert_eq!(limits.max_input_bytes, 13);
        assert_eq!(limits.max_network_requests, 14);
        assert_eq!(limits.max_network_request_bytes, 15);
        assert_eq!(limits.max_network_response_bytes, 16);
        assert_eq!(limits.max_file_bytes, 17);
        assert_eq!(limits.max_vfs_total_bytes, 18);
        assert_eq!(limits.max_export_bytes, 19);
        assert_eq!(limits.validate(), Ok(()));
        assert_eq!(limits.clone().validated(), Ok(limits.clone()));
    }

    #[test]
    fn validation_rejects_zero_for_each_field() {
        type MutationCase = (&'static str, fn(&mut Limits));
        let mutation_cases: [MutationCase; 19] = [
            ("max_archive_bytes", |l| l.max_archive_bytes = 0),
            ("max_archive_entries", |l| l.max_archive_entries = 0),
            ("max_entry_bytes", |l| l.max_entry_bytes = 0),
            ("max_uncompressed_bytes", |l| l.max_uncompressed_bytes = 0),
            ("max_xml_depth", |l| l.max_xml_depth = 0),
            ("max_cells", |l| l.max_cells = 0),
            ("max_formula_depth", |l| l.max_formula_depth = 0),
            ("max_formula_ast_nodes", |l| l.max_formula_ast_nodes = 0),
            ("max_array_cells", |l| l.max_array_cells = 0),
            ("max_eval_steps", |l| l.max_eval_steps = 0),
            ("max_vba_steps", |l| l.max_vba_steps = 0),
            ("max_inputs", |l| l.max_inputs = 0),
            ("max_input_bytes", |l| l.max_input_bytes = 0),
            ("max_network_requests", |l| l.max_network_requests = 0),
            ("max_network_request_bytes", |l| {
                l.max_network_request_bytes = 0;
            }),
            ("max_network_response_bytes", |l| {
                l.max_network_response_bytes = 0;
            }),
            ("max_file_bytes", |l| l.max_file_bytes = 0),
            ("max_vfs_total_bytes", |l| l.max_vfs_total_bytes = 0),
            ("max_export_bytes", |l| l.max_export_bytes = 0),
        ];
        for (field, mutate) in mutation_cases {
            let mut limits = Limits::default();
            mutate(&mut limits);
            assert_eq!(
                limits.validate(),
                Err(LimitError::Zero { field }),
                "{field}"
            );
            assert_eq!(
                limits.validated(),
                Err(LimitError::Zero { field }),
                "{field}"
            );
            assert!(LimitError::Zero { field }.to_string().contains(field));
        }
    }

    #[test]
    fn validation_reports_first_zero_in_stable_order() {
        let limits = Limits {
            max_archive_bytes: 0,
            max_xml_depth: 0,
            ..Limits::default()
        };
        assert_eq!(
            limits.validate(),
            Err(LimitError::Zero {
                field: "max_archive_bytes"
            })
        );
    }

    #[test]
    fn builder_zero_can_be_caught_by_validation() {
        let invalid = Limits::default().with_max_xml_depth(0);
        assert_eq!(
            invalid.validate(),
            Err(LimitError::Zero {
                field: "max_xml_depth"
            })
        );
        assert_eq!(
            Limits::default().with_max_eval_steps(0).validate(),
            Err(LimitError::Zero {
                field: "max_eval_steps"
            })
        );
    }
}
