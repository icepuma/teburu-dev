//! Core domain primitives for Teburu: deterministic identifiers, Excel addresses,
//! cell values and errors, date serial conversions, shared limits, diagnostics,
//! and a self-contained SHA-256 implementation.
//!
//! `teburu-core` is target-agnostic (`std` only, zero external dependencies,
//! `unsafe` forbidden) and deterministic: it performs no ambient I/O, reads no
//! clock/RNG/locale, and exposes no randomized-map ordering. Higher-level crates
//! (`teburu-graph`, `teburu-formula`, `teburu-calc`, `teburu-runtime`,
//! `teburu-ooxml`, `teburu-wire`, `teburu-vba`) build on these primitives.
//!
//! # Modules
//!
//! - [`address`] — Excel grid limits, `CellAddr`, `CellRef`, ranges, sheet
//!   qualification/quoting, and 3D references with strict A1 parse/format.
//! - [`date`] — `DateSystem` (1900/1904), civil dates/times, Excel serial
//!   conversions including the 1900 leap-year bug and documented bounds policies.
//! - [`diagnostic`] — `Severity`, `DiagnosticCategory`, `DiagnosticLocation`, and
//!   `Diagnostic` with stable codes and deterministic ordering.
//! - [`ids`] — `WorkbookId`, `SheetId`, `NodeId`, `EdgeId` (domain-separated
//!   SHA-256 derived, prefixed lowercase hex) and `Revision`.
//! - [`limits`] — shared `Limits` defaults/builders/validation for package, model,
//!   calculation, runtime, capability, and VBA resource budgets.
//! - [`mod@sha256`] — dependency-free FIPS 180-4 SHA-256 hasher/helpers.
//! - [`value`] — `CellValue`/`ScalarValue` and exhaustive `ExcelError` literals.
//!
//! # Example
//!
//! ```
//! use teburu_core::{
//!     CellAddr, CellValue, Diagnostic, DiagnosticCategory, DiagnosticLocation,
//!     Revision, SheetId, WorkbookId,
//! };
//!
//! let workbook = WorkbookId::derive(&[b"example-workbook"]);
//! let sheet = SheetId::derive_for_workbook(&workbook, "Sheet1");
//! assert!(sheet.as_str().starts_with("sh_"));
//! assert_eq!(Revision::new(3).next(), Revision::new(4));
//!
//! let cell = CellAddr::parse_a1("B2").expect("valid address");
//! let value = CellValue::number(42.5).expect("finite number");
//! assert_eq!(value.as_number(), Some(42.5));
//!
//! let diagnostic = Diagnostic::warning(
//!     "TB-DEMO-001",
//!     DiagnosticCategory::Validation,
//!     "cell is blank",
//!     DiagnosticLocation::sheet_cell("Sheet1", cell),
//! );
//! assert_eq!(diagnostic.severity.as_str(), "warning");
//! ```

#![forbid(unsafe_code)]

pub mod address;
pub mod date;
pub mod diagnostic;
pub mod ids;
pub mod limits;
pub mod sha256;
pub mod value;

pub use address::{
    AddressError, CellAddr, CellRef, ColumnRef, MAX_COLS, MAX_ROWS, MAX_SHEET_NAME_LEN,
    QualifiedCellRef, QualifiedRangeRef, RangeRef, RowRef, SheetName, SheetNameError,
    SheetQualifier, column_from_letters, column_to_letters,
};
pub use date::{
    CivilDate, CivilTime, DATE_1904_OFFSET, DateError, DateResult, DateSystem,
    EXCEL_1900_LEAP_DAY_SERIAL, MAX_SERIAL_1900, MAX_SERIAL_1904, MAX_YEAR, MIN_YEAR,
    days_in_month, is_leap_year,
};
pub use diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
pub use ids::{
    EdgeId, ID_HEX_LEN, ID_SCHEME_VERSION, IdDomain, IdParseError, NodeId, Revision,
    RevisionParseError, SheetId, WorkbookId, derive_digest,
};
pub use limits::{LimitError, Limits, MIB};
pub use sha256::{DIGEST_LEN, Sha256, sha256, sha256_hex};
pub use value::{CellValue, ExcelError, ExcelErrorParseError, ScalarValue, ValueError};
