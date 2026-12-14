//! Structured validation and runtime diagnostics.
//!
//! Diagnostics carry a stable string code, severity, category, human-readable
//! message, primary location, optional related locations, and optional notes.
//! They are deterministic data values (no ambient state, no formatting-time
//! locale) and are produced by static validation, calculation, graph analysis,
//! runtime bindings, VBA, and capability/limit enforcement. Wire DTOs live in
//! `teburu-wire` and are kept separate from these domain types.
//!
//! # Stable codes
//!
//! The `code` field is an opaque, stable identifier chosen by the emitting
//! subsystem (for example `"TB-LIMIT-001"` or `"formula.parse.unexpected-token"`).
//! Once emitted and documented, codes must not change meaning; tests and golden
//! snapshots should assert them. Core does not hard-code subsystem code catalogs
//! beyond documenting the convention.
//!
//! # Ordering
//!
//! [`Diagnostic`] implements [`Ord`] by `(code, severity, category, primary,
//! message, related, notes)` so sorting produces deterministic output regardless
//! of discovery/iteration order.
//!
//! # Examples
//!
//! ```
//! use teburu_core::address::{CellAddr, SheetName};
//! use teburu_core::diagnostic::{
//!     Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity,
//! };
//!
//! let sheet = SheetName::new("Sheet1").expect("valid sheet");
//! let cell = CellAddr::parse_a1("B2").expect("valid cell");
//! let diagnostic = Diagnostic::error(
//!     "TB-FORMULA-001",
//!     DiagnosticCategory::Formula,
//!     "unexpected token in formula",
//!     DiagnosticLocation::sheet_cell(sheet.as_str(), cell),
//! )
//! .with_note("token ended the expression early");
//! assert_eq!(diagnostic.severity, Severity::Error);
//! assert!(diagnostic.to_string().contains("TB-FORMULA-001"));
//! ```

use std::cmp::Ordering;
use std::fmt;

use crate::address::{CellAddr, RangeRef};

/// Severity level of a [`Diagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// A hard error that fails validation/execution or yields an invalid result.
    Error,
    /// A non-fatal issue or suspicious pattern worth surfacing.
    Warning,
    /// Informational observation.
    Info,
}

impl Severity {
    /// Returns the stable lowercase name (`"error"`, `"warning"`, `"info"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// High-level subsystem/category of a [`Diagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticCategory {
    /// Input/output binding manifest and target validation.
    Binding,
    /// Formula lexing, parsing, binding, or unsupported formula constructs.
    Formula,
    /// Property graph construction, traversal, or invariants.
    Graph,
    /// Calculation engine errors, cycles, spills, and dependencies.
    Calculation,
    /// Runtime session/input/output protocol and value conversion.
    Runtime,
    /// Host capability availability, sandboxing, or denied capability requests.
    Capability,
    /// VBA project parsing, compilation, execution, or sandbox policy.
    Vba,
    /// Exhausted resource limits.
    Limit,
    /// Filesystem/package I/O errors and malformed archives.
    Io,
    /// Input/output file-format errors (OPC/OOXML/bundle schema).
    Format,
    /// Static model validation and lint rules.
    Validation,
    /// Invalid configuration or manifest structure.
    Configuration,
    /// Anything that does not fit another category.
    Other,
}

impl DiagnosticCategory {
    /// Returns the stable lowercase name for this category.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Binding => "binding",
            Self::Formula => "formula",
            Self::Graph => "graph",
            Self::Calculation => "calculation",
            Self::Runtime => "runtime",
            Self::Capability => "capability",
            Self::Vba => "vba",
            Self::Limit => "limit",
            Self::Io => "io",
            Self::Format => "format",
            Self::Validation => "validation",
            Self::Configuration => "configuration",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for DiagnosticCategory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Location a [`Diagnostic`] refers to.
///
/// Sheet names are stored as plain `String`s here (not validated
/// [`crate::address::SheetName`]s) so diagnostics can still be produced for
/// malformed or out-of-workbook sheet references.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticLocation {
    /// Location inside an OPC/package part, optionally with a byte offset.
    Part {
        /// Part name (for example `xl/worksheets/sheet1.xml`).
        part: String,
        /// Optional byte offset within the part.
        offset: Option<u64>,
    },
    /// A sheet as a whole.
    Sheet {
        /// Sheet name.
        sheet: String,
    },
    /// A single cell, optionally qualified by sheet name.
    Cell {
        /// Sheet name, if known.
        sheet: Option<String>,
        /// Cell coordinate.
        cell: CellAddr,
    },
    /// A range, optionally qualified by sheet name.
    Range {
        /// Sheet name, if known.
        sheet: Option<String>,
        /// Range bounds.
        range: RangeRef,
    },
    /// A byte span inside formula text, optionally qualified by sheet/cell.
    FormulaSpan {
        /// Sheet name, if known.
        sheet: Option<String>,
        /// Formula cell, if known.
        cell: Option<CellAddr>,
        /// Start byte offset (inclusive) in the formula text.
        start: u32,
        /// End byte offset (exclusive) in the formula text.
        end: u32,
    },
    /// A named runtime/VBA input or input binding.
    Input {
        /// Input name.
        name: String,
    },
    /// A host capability (filesystem, network, clipboard, etc.).
    Capability {
        /// Capability name.
        name: String,
    },
    /// A location in VBA source code.
    Vba {
        /// Module name, if known.
        module: Option<String>,
        /// Procedure name, if known.
        procedure: Option<String>,
        /// One-based source line number, if known.
        line: Option<u32>,
    },
}

impl DiagnosticLocation {
    /// Creates a [`DiagnosticLocation::Part`] without an offset.
    #[must_use]
    pub fn part(part: impl Into<String>) -> Self {
        Self::Part {
            part: part.into(),
            offset: None,
        }
    }

    /// Creates a [`DiagnosticLocation::Part`] with a byte offset.
    #[must_use]
    pub fn part_with_offset(part: impl Into<String>, offset: u64) -> Self {
        Self::Part {
            part: part.into(),
            offset: Some(offset),
        }
    }

    /// Creates a [`DiagnosticLocation::Sheet`].
    #[must_use]
    pub fn sheet(sheet: impl Into<String>) -> Self {
        Self::Sheet {
            sheet: sheet.into(),
        }
    }

    /// Creates an unqualified [`DiagnosticLocation::Cell`].
    #[must_use]
    pub const fn cell(cell: CellAddr) -> Self {
        Self::Cell { sheet: None, cell }
    }

    /// Creates a sheet-qualified [`DiagnosticLocation::Cell`].
    #[must_use]
    pub fn sheet_cell(sheet: impl Into<String>, cell: CellAddr) -> Self {
        Self::Cell {
            sheet: Some(sheet.into()),
            cell,
        }
    }

    /// Creates an unqualified [`DiagnosticLocation::Range`].
    #[must_use]
    pub const fn range(range: RangeRef) -> Self {
        Self::Range { sheet: None, range }
    }

    /// Creates a sheet-qualified [`DiagnosticLocation::Range`].
    #[must_use]
    pub fn sheet_range(sheet: impl Into<String>, range: RangeRef) -> Self {
        Self::Range {
            sheet: Some(sheet.into()),
            range,
        }
    }

    /// Creates a [`DiagnosticLocation::FormulaSpan`].
    #[must_use]
    pub fn formula_span(
        sheet: Option<String>,
        cell: Option<CellAddr>,
        start: u32,
        end: u32,
    ) -> Self {
        Self::FormulaSpan {
            sheet,
            cell,
            start,
            end,
        }
    }

    /// Creates a [`DiagnosticLocation::Input`].
    #[must_use]
    pub fn input(name: impl Into<String>) -> Self {
        Self::Input { name: name.into() }
    }

    /// Creates a [`DiagnosticLocation::Capability`].
    #[must_use]
    pub fn capability(name: impl Into<String>) -> Self {
        Self::Capability { name: name.into() }
    }

    /// Creates a [`DiagnosticLocation::Vba`].
    #[must_use]
    pub fn vba(module: Option<String>, procedure: Option<String>, line: Option<u32>) -> Self {
        Self::Vba {
            module,
            procedure,
            line,
        }
    }
}

fn write_qualified<T: fmt::Display>(
    formatter: &mut fmt::Formatter<'_>,
    kind: &str,
    sheet: Option<&str>,
    value: &T,
) -> fmt::Result {
    match sheet {
        Some(sheet) => write!(formatter, "{sheet}!{value}"),
        None => write!(formatter, "{kind} {value}"),
    }
}

impl fmt::Display for DiagnosticLocation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Part { part, offset: None } => write!(formatter, "part {part}"),
            Self::Part {
                part,
                offset: Some(offset),
            } => write!(formatter, "part {part} (offset {offset})"),
            Self::Sheet { sheet } => write!(formatter, "sheet {sheet}"),
            Self::Cell { sheet, cell } => {
                write_qualified(formatter, "cell", sheet.as_deref(), cell)
            }
            Self::Range { sheet, range } => {
                write_qualified(formatter, "range", sheet.as_deref(), range)
            }
            Self::FormulaSpan {
                sheet,
                cell,
                start,
                end,
            } => match (sheet.as_deref(), *cell) {
                (Some(sheet), Some(cell)) => {
                    write!(formatter, "{sheet}!{cell}[{start}..{end}]")
                }
                (None, Some(cell)) => write!(formatter, "{cell}[{start}..{end}]"),
                (Some(sheet), None) => write!(formatter, "{sheet}[{start}..{end}]"),
                (None, None) => write!(formatter, "formula[{start}..{end}]"),
            },
            Self::Input { name } => write!(formatter, "input {name}"),
            Self::Capability { name } => write!(formatter, "capability {name}"),
            Self::Vba {
                module,
                procedure,
                line,
            } => {
                formatter.write_str("vba")?;
                if let Some(module) = module {
                    write!(formatter, " {module}")?;
                    if let Some(procedure) = procedure {
                        write!(formatter, ".{procedure}")?;
                    }
                } else if let Some(procedure) = procedure {
                    write!(formatter, " {procedure}")?;
                }
                if let Some(line) = line {
                    write!(formatter, ":{line}")?;
                }
                Ok(())
            }
        }
    }
}

/// A structured diagnostic with stable code, severity, category, message, and locations.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    /// Stable machine-readable diagnostic code (for example `"TB-LIMIT-001"`).
    pub code: String,
    /// Severity level.
    pub severity: Severity,
    /// Diagnostic category/subsystem.
    pub category: DiagnosticCategory,
    /// Human-readable message (locale-independent; callers may localize by `code`).
    pub message: String,
    /// Primary location of the issue.
    pub primary: DiagnosticLocation,
    /// Additional related locations (for example precedent or dependent cells).
    pub related: Vec<DiagnosticLocation>,
    /// Optional explanatory notes.
    pub notes: Vec<String>,
}

impl Diagnostic {
    /// Creates a diagnostic with the given fields and no related locations/notes.
    #[must_use]
    pub fn new(
        code: impl Into<String>,
        severity: Severity,
        category: DiagnosticCategory,
        message: impl Into<String>,
        primary: DiagnosticLocation,
    ) -> Self {
        Self {
            code: code.into(),
            severity,
            category,
            message: message.into(),
            primary,
            related: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Creates an error diagnostic (`Severity::Error`).
    #[must_use]
    pub fn error(
        code: impl Into<String>,
        category: DiagnosticCategory,
        message: impl Into<String>,
        primary: DiagnosticLocation,
    ) -> Self {
        Self::new(code, Severity::Error, category, message, primary)
    }

    /// Creates a warning diagnostic (`Severity::Warning`).
    #[must_use]
    pub fn warning(
        code: impl Into<String>,
        category: DiagnosticCategory,
        message: impl Into<String>,
        primary: DiagnosticLocation,
    ) -> Self {
        Self::new(code, Severity::Warning, category, message, primary)
    }

    /// Creates an info diagnostic (`Severity::Info`).
    #[must_use]
    pub fn info(
        code: impl Into<String>,
        category: DiagnosticCategory,
        message: impl Into<String>,
        primary: DiagnosticLocation,
    ) -> Self {
        Self::new(code, Severity::Info, category, message, primary)
    }

    /// Adds one related location.
    #[must_use]
    pub fn with_related(mut self, location: DiagnosticLocation) -> Self {
        self.related.push(location);
        self
    }

    /// Adds multiple related locations.
    #[must_use]
    pub fn with_related_locations(
        mut self,
        locations: impl IntoIterator<Item = DiagnosticLocation>,
    ) -> Self {
        self.related.extend(locations);
        self
    }

    /// Adds one explanatory note.
    #[must_use]
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Adds multiple explanatory notes.
    #[must_use]
    pub fn with_notes<I, S>(mut self, notes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.notes.extend(notes.into_iter().map(Into::into));
        self
    }

    /// Replaces the severity.
    #[must_use]
    pub const fn with_severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    /// Replaces the category.
    #[must_use]
    pub const fn with_category(mut self, category: DiagnosticCategory) -> Self {
        self.category = category;
        self
    }

    /// Returns whether this diagnostic has [`Severity::Error`].
    #[must_use]
    pub const fn is_error(&self) -> bool {
        matches!(self.severity, Severity::Error)
    }

    /// Returns whether this diagnostic has [`Severity::Warning`].
    #[must_use]
    pub const fn is_warning(&self) -> bool {
        matches!(self.severity, Severity::Warning)
    }

    /// Returns whether this diagnostic has [`Severity::Info`].
    #[must_use]
    pub const fn is_info(&self) -> bool {
        matches!(self.severity, Severity::Info)
    }
}

impl Ord for Diagnostic {
    fn cmp(&self, other: &Self) -> Ordering {
        self.code
            .cmp(&other.code)
            .then_with(|| self.severity.cmp(&other.severity))
            .then_with(|| self.category.cmp(&other.category))
            .then_with(|| self.primary.cmp(&other.primary))
            .then_with(|| self.message.cmp(&other.message))
            .then_with(|| self.related.cmp(&other.related))
            .then_with(|| self.notes.cmp(&other.notes))
    }
}

impl PartialOrd for Diagnostic {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}[{}] {} at {}: {}",
            self.severity, self.category, self.code, self.primary, self.message
        )?;
        for location in &self.related {
            write!(formatter, "; related: {location}")?;
        }
        for note in &self.notes {
            write!(formatter, "; note: {note}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
    use crate::address::{CellAddr, RangeRef};
    use std::collections::HashSet;

    fn addr(a1: &str) -> CellAddr {
        CellAddr::parse_a1(a1).expect("valid test cell")
    }

    fn range(a1: &str) -> RangeRef {
        RangeRef::parse_a1(a1).expect("valid test range")
    }

    #[test]
    fn severity_names_and_display() {
        assert_eq!(Severity::Error.as_str(), "error");
        assert_eq!(Severity::Warning.as_str(), "warning");
        assert_eq!(Severity::Info.as_str(), "info");
        assert_eq!(Severity::Error.to_string(), "error");
        assert_eq!(Severity::Warning.to_string(), "warning");
        assert_eq!(Severity::Info.to_string(), "info");
        assert!(Severity::Error < Severity::Warning);
        assert!(Severity::Warning < Severity::Info);
    }

    #[test]
    fn category_names_are_stable_and_unique() {
        let categories = [
            (DiagnosticCategory::Binding, "binding"),
            (DiagnosticCategory::Formula, "formula"),
            (DiagnosticCategory::Graph, "graph"),
            (DiagnosticCategory::Calculation, "calculation"),
            (DiagnosticCategory::Runtime, "runtime"),
            (DiagnosticCategory::Capability, "capability"),
            (DiagnosticCategory::Vba, "vba"),
            (DiagnosticCategory::Limit, "limit"),
            (DiagnosticCategory::Io, "io"),
            (DiagnosticCategory::Format, "format"),
            (DiagnosticCategory::Validation, "validation"),
            (DiagnosticCategory::Configuration, "configuration"),
            (DiagnosticCategory::Other, "other"),
        ];
        let mut names = HashSet::new();
        for (category, name) in categories {
            assert_eq!(category.as_str(), name);
            assert_eq!(category.to_string(), name);
            assert!(names.insert(name), "duplicate category name {name}");
        }
    }

    #[test]
    fn location_display_covers_every_variant() {
        assert_eq!(
            DiagnosticLocation::part("xl/worksheets/sheet1.xml").to_string(),
            "part xl/worksheets/sheet1.xml"
        );
        assert_eq!(
            DiagnosticLocation::part_with_offset("xl/workbook.xml", 42).to_string(),
            "part xl/workbook.xml (offset 42)"
        );
        assert_eq!(
            DiagnosticLocation::sheet("Sheet1").to_string(),
            "sheet Sheet1"
        );
        assert_eq!(DiagnosticLocation::cell(addr("A1")).to_string(), "cell A1");
        assert_eq!(
            DiagnosticLocation::sheet_cell("Sheet1", addr("B2")).to_string(),
            "Sheet1!B2"
        );
        assert_eq!(
            DiagnosticLocation::range(range("A1:B2")).to_string(),
            "range A1:B2"
        );
        assert_eq!(
            DiagnosticLocation::sheet_range("Data", range("A:C")).to_string(),
            "Data!A:C"
        );
        assert_eq!(
            DiagnosticLocation::formula_span(None, None, 3, 9).to_string(),
            "formula[3..9]"
        );
        assert_eq!(
            DiagnosticLocation::formula_span(Some(String::from("Sheet1")), Some(addr("C3")), 1, 4)
                .to_string(),
            "Sheet1!C3[1..4]"
        );
        assert_eq!(
            DiagnosticLocation::formula_span(None, Some(addr("A1")), 0, 5).to_string(),
            "A1[0..5]"
        );
        assert_eq!(
            DiagnosticLocation::formula_span(Some(String::from("Sheet1")), None, 2, 6).to_string(),
            "Sheet1[2..6]"
        );
        assert_eq!(
            DiagnosticLocation::input("quantity").to_string(),
            "input quantity"
        );
        assert_eq!(
            DiagnosticLocation::capability("http").to_string(),
            "capability http"
        );
        assert_eq!(DiagnosticLocation::vba(None, None, None).to_string(), "vba");
        assert_eq!(
            DiagnosticLocation::vba(
                Some(String::from("Module1")),
                Some(String::from("Main")),
                Some(12)
            )
            .to_string(),
            "vba Module1.Main:12"
        );
        assert_eq!(
            DiagnosticLocation::vba(Some(String::from("Module1")), None, Some(3)).to_string(),
            "vba Module1:3"
        );
        assert_eq!(
            DiagnosticLocation::vba(None, Some(String::from("Main")), None).to_string(),
            "vba Main"
        );
    }

    #[test]
    fn constructors_set_severity_and_defaults() {
        let location = DiagnosticLocation::sheet_cell("Sheet1", addr("A1"));

        let error = Diagnostic::error(
            "TB-FORMULA-001",
            DiagnosticCategory::Formula,
            "parse error",
            location.clone(),
        );
        assert_eq!(error.code, "TB-FORMULA-001");
        assert_eq!(error.severity, Severity::Error);
        assert_eq!(error.category, DiagnosticCategory::Formula);
        assert_eq!(error.message, "parse error");
        assert_eq!(error.primary, location);
        assert!(error.related.is_empty());
        assert!(error.notes.is_empty());
        assert!(error.is_error());
        assert!(!error.is_warning());
        assert!(!error.is_info());

        let warning = Diagnostic::warning(
            "TB-BINDING-002",
            DiagnosticCategory::Binding,
            "blank output binding",
            location.clone(),
        );
        assert_eq!(warning.severity, Severity::Warning);
        assert!(warning.is_warning());
        assert!(!warning.is_error());

        let info = Diagnostic::info(
            "TB-CALC-003",
            DiagnosticCategory::Calculation,
            "recalculated",
            location.clone(),
        );
        assert_eq!(info.severity, Severity::Info);
        assert!(info.is_info());

        let explicit = Diagnostic::new(
            "TB-LIMIT-001",
            Severity::Error,
            DiagnosticCategory::Limit,
            "max cells exceeded",
            location,
        );
        assert_eq!(explicit.severity, Severity::Error);
        assert_eq!(explicit.category, DiagnosticCategory::Limit);
    }

    #[test]
    fn builder_methods_accumulate_locations_notes_and_overrides() {
        let primary = DiagnosticLocation::input("total");
        let related_cell = DiagnosticLocation::sheet_cell("Sheet1", addr("B2"));
        let related_cap = DiagnosticLocation::capability("network");
        let diagnostic = Diagnostic::warning(
            "TB-RUNTIME-010",
            DiagnosticCategory::Runtime,
            "input missing",
            primary.clone(),
        )
        .with_related(related_cell.clone())
        .with_related_locations([related_cap.clone()])
        .with_note("first note")
        .with_notes([String::from("second note"), String::from("third note")])
        .with_severity(Severity::Error)
        .with_category(DiagnosticCategory::Capability);

        assert_eq!(diagnostic.severity, Severity::Error);
        assert_eq!(diagnostic.category, DiagnosticCategory::Capability);
        assert_eq!(diagnostic.primary, primary);
        assert_eq!(diagnostic.related, vec![related_cell, related_cap]);
        assert_eq!(
            diagnostic.notes,
            vec!["first note", "second note", "third note"]
        );
    }

    #[test]
    fn display_includes_code_category_location_and_details() {
        let diagnostic = Diagnostic::error(
            "TB-LIMIT-001",
            DiagnosticCategory::Limit,
            "max cells exceeded",
            DiagnosticLocation::sheet_cell("Sheet1", addr("A1")),
        )
        .with_related(DiagnosticLocation::input("batch"))
        .with_note("raise the limit or shrink the input");
        assert_eq!(
            diagnostic.to_string(),
            "error[limit] TB-LIMIT-001 at Sheet1!A1: max cells exceeded; related: input batch; note: raise the limit or shrink the input"
        );

        let simple = Diagnostic::info(
            "TB-INFO-1",
            DiagnosticCategory::Other,
            "done",
            DiagnosticLocation::sheet("Sheet1"),
        );
        assert_eq!(
            simple.to_string(),
            "info[other] TB-INFO-1 at sheet Sheet1: done"
        );
    }

    #[test]
    fn diagnostic_codes_are_preserved_verbatim() {
        // Snapshot-style check that code strings are not normalized or altered.
        let codes = [
            "TB-FORMULA-001",
            "TB-GRAPH-EDGE-002",
            "TB-LIMIT-001",
            "vba.sandbox.denied",
        ];
        for code in codes {
            let diagnostic = Diagnostic::error(
                code,
                DiagnosticCategory::Formula,
                "message",
                DiagnosticLocation::part("xl/workbook.xml"),
            );
            assert_eq!(diagnostic.code, code);
            assert!(diagnostic.to_string().contains(code));
            let cloned = diagnostic.clone();
            assert_eq!(cloned, diagnostic);
        }
    }

    #[test]
    fn ordering_is_deterministic_regardless_of_insertion_order() {
        let locations = [
            DiagnosticLocation::sheet_cell("Sheet1", addr("A1")),
            DiagnosticLocation::sheet_cell("Sheet1", addr("B2")),
            DiagnosticLocation::input("x"),
            DiagnosticLocation::part("xl/workbook.xml"),
        ];
        let mut diagnostics: Vec<Diagnostic> = locations
            .iter()
            .enumerate()
            .map(|(index, location)| {
                Diagnostic::error(
                    format!("TB-TEST-{:03}", 3 - index),
                    DiagnosticCategory::Validation,
                    format!("message {index}"),
                    location.clone(),
                )
            })
            .collect();
        // Add duplicate/same-code cases with different severities/notes.
        diagnostics.push(Diagnostic::error(
            "TB-TEST-001",
            DiagnosticCategory::Validation,
            "message",
            locations[0].clone(),
        ));
        diagnostics.push(Diagnostic::warning(
            "TB-TEST-001",
            DiagnosticCategory::Validation,
            "message",
            locations[0].clone(),
        ));
        diagnostics.push(
            Diagnostic::error(
                "TB-TEST-001",
                DiagnosticCategory::Validation,
                "message",
                locations[0].clone(),
            )
            .with_note("extra"),
        );

        let mut first = diagnostics.clone();
        first.sort();
        let mut reversed = diagnostics;
        reversed.reverse();
        reversed.sort();
        assert_eq!(first, reversed);

        let mut shuffled = first.clone();
        shuffled.swap(0, 2);
        shuffled.sort();
        assert_eq!(shuffled, first);

        // Codes sort lexicographically, then severity (Error < Warning < Info).
        assert_eq!(first[0].code, "TB-TEST-000");
        let same_code: Vec<&Diagnostic> = first
            .iter()
            .filter(|diagnostic| diagnostic.code == "TB-TEST-001")
            .collect();
        assert_eq!(same_code.len(), 4);
        assert_eq!(same_code[0].severity, Severity::Error);
        assert_eq!(same_code[1].severity, Severity::Error);
        assert_eq!(same_code[2].severity, Severity::Error);
        assert_eq!(same_code[3].severity, Severity::Warning);
        assert!(first.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn locations_and_diagnostics_work_in_sets() {
        let mut set = HashSet::new();
        let first = Diagnostic::error(
            "TB-TEST-001",
            DiagnosticCategory::Formula,
            "bad",
            DiagnosticLocation::sheet_cell("Sheet1", addr("A1")),
        );
        assert!(set.insert(first.clone()));
        assert!(!set.insert(first.clone()));
        let second = first.clone().with_note("different");
        assert!(set.insert(second));
        assert_eq!(set.len(), 2);
    }
}
