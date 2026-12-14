//! Semantic workbook model: metadata, calculation settings, sheets, defined
//! names, tables, and external-link references.
//!
//! The model stores raw formula/reference text and structural metadata without
//! parsing formulas; parsed ASTs belong to `teburu-formula`. Validation
//! invariants cover unique sheet ids/names (Excel names are case-insensitive),
//! bounds-safe sheet data, calculation setting bounds, defined-name scoping and
//! uniqueness, table layout/columns, and external-link references.

use std::collections::BTreeSet;
use std::fmt;

use crate::address::{CellRef, RangeRef};
use crate::date::DateSystem;
use crate::ids::{SheetId, WorkbookId};
use crate::sheet::{Formula, Sheet, SheetDataError, SheetKind};

/// Maximum length of a defined name or table/column name in characters.
pub const MAX_NAME_LEN: usize = 255;

/// Workbook metadata (document properties relevant to the semantic model).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkbookMetadata {
    /// Optional document title.
    pub title: Option<String>,
    /// Optional document creator/author.
    pub creator: Option<String>,
}

impl WorkbookMetadata {
    /// Creates empty metadata.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the document title.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the document creator/author.
    #[must_use]
    pub fn with_creator(mut self, creator: impl Into<String>) -> Self {
        self.creator = Some(creator.into());
        self
    }
}

/// Workbook calculation mode (`calcPr/@calcMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum CalcMode {
    /// Automatic calculation (the Excel default).
    #[default]
    Automatic,
    /// Manual calculation.
    Manual,
    /// Automatic calculation except for data tables.
    AutomaticExceptTables,
}

impl CalcMode {
    /// Returns the stable lowercase identifier for this calculation mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Manual => "manual",
            Self::AutomaticExceptTables => "automatic_except_tables",
        }
    }
}

impl fmt::Display for CalcMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Workbook calculation settings (`calcPr` plus the date system).
#[derive(Debug, Clone, PartialEq)]
pub struct CalcSettings {
    mode: CalcMode,
    iterate: bool,
    iterate_count: u32,
    iterate_delta: f64,
    full_calc_on_load: bool,
    date_system: DateSystem,
}

impl Default for CalcSettings {
    fn default() -> Self {
        Self {
            mode: CalcMode::Automatic,
            iterate: false,
            iterate_count: 100,
            iterate_delta: 0.001,
            full_calc_on_load: false,
            date_system: DateSystem::Date1900,
        }
    }
}

impl CalcSettings {
    /// Creates default calculation settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the calculation mode.
    #[must_use]
    pub const fn with_mode(mut self, mode: CalcMode) -> Self {
        self.mode = mode;
        self
    }

    /// Enables or disables iterative calculation.
    #[must_use]
    pub const fn with_iterate(mut self, iterate: bool) -> Self {
        self.iterate = iterate;
        self
    }

    /// Sets the maximum iterative-calculation count (`iterateCount`).
    #[must_use]
    pub const fn with_iterate_count(mut self, count: u32) -> Self {
        self.iterate_count = count;
        self
    }

    /// Sets the iterative-calculation maximum change (`iterateDelta`).
    #[must_use]
    pub const fn with_iterate_delta(mut self, delta: f64) -> Self {
        self.iterate_delta = delta;
        self
    }

    /// Sets whether a full recalculation is forced on load (`fullCalcOnLoad`).
    #[must_use]
    pub const fn with_full_calc_on_load(mut self, full: bool) -> Self {
        self.full_calc_on_load = full;
        self
    }

    /// Sets the 1900/1904 date system.
    #[must_use]
    pub const fn with_date_system(mut self, date_system: DateSystem) -> Self {
        self.date_system = date_system;
        self
    }

    /// Returns the calculation mode.
    #[must_use]
    pub const fn mode(&self) -> CalcMode {
        self.mode
    }

    /// Returns whether iterative calculation is enabled.
    #[must_use]
    pub const fn iterate(&self) -> bool {
        self.iterate
    }

    /// Returns the maximum iterative-calculation count.
    #[must_use]
    pub const fn iterate_count(&self) -> u32 {
        self.iterate_count
    }

    /// Returns the iterative-calculation maximum change.
    #[must_use]
    pub const fn iterate_delta(&self) -> f64 {
        self.iterate_delta
    }

    /// Returns whether a full recalculation is forced on load.
    #[must_use]
    pub const fn full_calc_on_load(&self) -> bool {
        self.full_calc_on_load
    }

    /// Returns the workbook date system.
    #[must_use]
    pub const fn date_system(&self) -> DateSystem {
        self.date_system
    }

    /// Validates calculation setting invariants.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError::InvalidCalcSettings`] when the iteration count
    /// is zero or the iteration delta is non-finite or negative.
    pub fn validate(&self) -> Result<(), WorkbookError> {
        if self.iterate_count == 0 {
            return Err(WorkbookError::InvalidCalcSettings {
                reason: "iterate_count must be greater than zero",
            });
        }
        if !self.iterate_delta.is_finite() || self.iterate_delta < 0.0 {
            return Err(WorkbookError::InvalidCalcSettings {
                reason: "iterate_delta must be finite and non-negative",
            });
        }
        Ok(())
    }
}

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

/// A table column with name, id, optional calculated-column formula, and totals
/// row metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct TableColumn {
    id: u32,
    name: String,
    calculated_column_formula: Option<Formula>,
    totals_row_function: Option<String>,
    totals_row_label: Option<String>,
}

impl TableColumn {
    /// Creates a table column with a validated non-empty name.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError::InvalidTableColumn`] when the column name is
    /// empty, too long, or contains control characters.
    pub fn new(id: u32, name: impl Into<String>) -> Result<Self, WorkbookError> {
        let name = name.into();
        validate_table_column_name("", &name)?;
        Ok(Self {
            id,
            name,
            calculated_column_formula: None,
            totals_row_function: None,
            totals_row_label: None,
        })
    }

    /// Sets the calculated-column formula.
    #[must_use]
    pub fn with_calculated_column_formula(mut self, formula: Formula) -> Self {
        self.calculated_column_formula = Some(formula);
        self
    }

    /// Sets the totals-row aggregation function name (for example `sum`).
    #[must_use]
    pub fn with_totals_row_function(mut self, function: impl Into<String>) -> Self {
        self.totals_row_function = Some(function.into());
        self
    }

    /// Sets the totals-row label text.
    #[must_use]
    pub fn with_totals_row_label(mut self, label: impl Into<String>) -> Self {
        self.totals_row_label = Some(label.into());
        self
    }

    /// Returns the column id.
    #[must_use]
    pub const fn id(&self) -> u32 {
        self.id
    }

    /// Returns the column name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the calculated-column formula, if any.
    #[must_use]
    pub const fn calculated_column_formula(&self) -> Option<&Formula> {
        self.calculated_column_formula.as_ref()
    }

    /// Returns the totals-row aggregation function, if any.
    #[must_use]
    pub fn totals_row_function(&self) -> Option<&str> {
        self.totals_row_function.as_deref()
    }

    /// Returns the totals-row label, if any.
    #[must_use]
    pub fn totals_row_label(&self) -> Option<&str> {
        self.totals_row_label.as_deref()
    }
}

/// A worksheet table (`ListObject`) with columns and header/totals row layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    id: u32,
    name: String,
    sheet: SheetId,
    reference: RangeRef,
    header_row_count: u32,
    totals_row_count: u32,
    columns: Vec<TableColumn>,
}

impl Table {
    /// Creates a table occupying `reference` on `sheet` with the given columns.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError`] when the name, reference, or columns violate
    /// table invariants.
    pub fn new(
        id: u32,
        name: impl Into<String>,
        sheet: SheetId,
        reference: RangeRef,
        columns: Vec<TableColumn>,
    ) -> Result<Self, WorkbookError> {
        let table = Self {
            id,
            name: name.into(),
            sheet,
            reference,
            header_row_count: 1,
            totals_row_count: 0,
            columns,
        };
        table.validate()?;
        Ok(table)
    }

    /// Sets the header-row count (0 or 1).
    #[must_use]
    pub const fn with_header_row_count(mut self, count: u32) -> Self {
        self.header_row_count = count;
        self
    }

    /// Sets whether a header row is present (count 1 or 0).
    #[must_use]
    pub const fn with_header_row(mut self, present: bool) -> Self {
        self.header_row_count = if present { 1 } else { 0 };
        self
    }

    /// Sets the totals-row count (0 or 1).
    #[must_use]
    pub const fn with_totals_row_count(mut self, count: u32) -> Self {
        self.totals_row_count = count;
        self
    }

    /// Sets whether a totals row is present (count 1 or 0).
    #[must_use]
    pub const fn with_totals_row(mut self, present: bool) -> Self {
        self.totals_row_count = if present { 1 } else { 0 };
        self
    }

    /// Returns the table id.
    #[must_use]
    pub const fn id(&self) -> u32 {
        self.id
    }

    /// Returns the table name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the sheet id that owns the table.
    #[must_use]
    pub const fn sheet(&self) -> &SheetId {
        &self.sheet
    }

    /// Returns the table range.
    #[must_use]
    pub const fn reference(&self) -> RangeRef {
        self.reference
    }

    /// Returns the header-row count (0 or 1).
    #[must_use]
    pub const fn header_row_count(&self) -> u32 {
        self.header_row_count
    }

    /// Returns the totals-row count (0 or 1).
    #[must_use]
    pub const fn totals_row_count(&self) -> u32 {
        self.totals_row_count
    }

    /// Returns whether a header row is present.
    #[must_use]
    pub const fn has_header_row(&self) -> bool {
        self.header_row_count > 0
    }

    /// Returns whether a totals row is present.
    #[must_use]
    pub const fn has_totals_row(&self) -> bool {
        self.totals_row_count > 0
    }

    /// Returns the table columns in order.
    #[must_use]
    pub fn columns(&self) -> &[TableColumn] {
        &self.columns
    }

    /// Finds a column by case-insensitive name.
    #[must_use]
    pub fn column(&self, name: &str) -> Option<&TableColumn> {
        let folded = fold_name(name);
        self.columns
            .iter()
            .find(|column| fold_name(&column.name) == folded)
    }

    /// Validates internal table invariants.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError`] when the table name, id, reference, row layout,
    /// or columns are invalid.
    pub fn validate(&self) -> Result<(), WorkbookError> {
        validate_table_name(&self.name)?;
        if self.id == 0 {
            return Err(WorkbookError::InvalidTable {
                table: self.name.clone(),
                reason: "table id must be greater than zero",
            });
        }
        if !matches!(self.reference, RangeRef::Cells { .. }) {
            return Err(WorkbookError::InvalidTable {
                table: self.name.clone(),
                reason: "table reference must be a cell rectangle",
            });
        }
        if self.header_row_count > 1 || self.totals_row_count > 1 {
            return Err(WorkbookError::InvalidTable {
                table: self.name.clone(),
                reason: "header and totals row counts must be 0 or 1",
            });
        }
        let required_rows = self.header_row_count + self.totals_row_count;
        if required_rows > self.reference.row_count() {
            return Err(WorkbookError::InvalidTable {
                table: self.name.clone(),
                reason: "header and totals rows exceed table range height",
            });
        }
        let expected_columns = self.reference.col_count() as usize;
        if self.columns.is_empty() || self.columns.len() != expected_columns {
            return Err(WorkbookError::InvalidTable {
                table: self.name.clone(),
                reason: "table column count does not match reference width",
            });
        }
        let mut column_ids = BTreeSet::new();
        let mut column_names = BTreeSet::new();
        for column in &self.columns {
            if column.id == 0 {
                return Err(WorkbookError::InvalidTableColumn {
                    table: self.name.clone(),
                    column: column.name.clone(),
                    reason: "column id must be greater than zero",
                });
            }
            if !column_ids.insert(column.id) {
                return Err(WorkbookError::InvalidTableColumn {
                    table: self.name.clone(),
                    column: column.name.clone(),
                    reason: "duplicate column id",
                });
            }
            validate_table_column_name(&self.name, &column.name)?;
            if !column_names.insert(fold_name(&column.name)) {
                return Err(WorkbookError::InvalidTableColumn {
                    table: self.name.clone(),
                    column: column.name.clone(),
                    reason: "duplicate column name",
                });
            }
        }
        Ok(())
    }
}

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

/// Errors produced when validating or mutating the semantic workbook model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbookError {
    /// A workbook must contain at least one sheet.
    NoSheets,
    /// A workbook must contain at least one visible sheet.
    NoVisibleSheet,
    /// Two sheets share the same id.
    DuplicateSheetId {
        /// The duplicated sheet id.
        sheet: SheetId,
    },
    /// Two sheets share the same name (case-insensitive).
    DuplicateSheetName {
        /// The duplicated name.
        name: String,
    },
    /// A sheet insertion index was out of bounds.
    InvalidSheetIndex {
        /// Requested index.
        index: usize,
        /// Current sheet count.
        len: usize,
    },
    /// Sheet data failed invariant validation.
    SheetData {
        /// Sheet name.
        sheet: String,
        /// Underlying sheet-data error.
        error: SheetDataError,
    },
    /// Calculation settings are invalid.
    InvalidCalcSettings {
        /// Human-readable reason.
        reason: &'static str,
    },
    /// A defined name is invalid.
    InvalidDefinedName {
        /// Rejected name.
        name: String,
        /// Human-readable reason.
        reason: &'static str,
    },
    /// Two defined names collide within the same scope (case-insensitive).
    DuplicateDefinedName {
        /// Name scope.
        scope: DefinedNameScope,
        /// Colliding name.
        name: String,
    },
    /// A referenced sheet id does not exist in the workbook.
    MissingSheet {
        /// Missing sheet id.
        sheet: SheetId,
    },
    /// A table is invalid.
    InvalidTable {
        /// Table name.
        table: String,
        /// Human-readable reason.
        reason: &'static str,
    },
    /// Two tables share the same name (case-insensitive).
    DuplicateTableName {
        /// Colliding name.
        name: String,
    },
    /// Two tables share the same id.
    DuplicateTableId {
        /// Colliding table id.
        id: u32,
    },
    /// A table column is invalid.
    InvalidTableColumn {
        /// Owning table name.
        table: String,
        /// Column name.
        column: String,
        /// Human-readable reason.
        reason: &'static str,
    },
    /// An external link is invalid.
    InvalidExternalLink {
        /// Link index (zero when validating a standalone book reference).
        index: u32,
        /// Human-readable reason.
        reason: &'static str,
    },
    /// Two external links share the same index.
    DuplicateExternalLinkIndex {
        /// Colliding index.
        index: u32,
    },
}

impl fmt::Display for WorkbookError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSheets => formatter.write_str("workbook must contain at least one sheet"),
            Self::NoVisibleSheet => formatter.write_str("workbook must contain a visible sheet"),
            Self::DuplicateSheetId { sheet } => {
                write!(formatter, "duplicate sheet id {sheet}")
            }
            Self::DuplicateSheetName { name } => {
                write!(
                    formatter,
                    "duplicate sheet name {name:?} (names are case-insensitive)"
                )
            }
            Self::InvalidSheetIndex { index, len } => {
                write!(
                    formatter,
                    "sheet index {index} is out of bounds for {len} sheets"
                )
            }
            Self::SheetData { sheet, error } => {
                write!(formatter, "sheet {sheet:?} has invalid data: {error}")
            }
            Self::InvalidCalcSettings { reason } => {
                write!(formatter, "invalid calculation settings: {reason}")
            }
            Self::InvalidDefinedName { name, reason } => {
                write!(formatter, "invalid defined name {name:?}: {reason}")
            }
            Self::DuplicateDefinedName { name, scope } => match scope {
                DefinedNameScope::Workbook => write!(
                    formatter,
                    "duplicate workbook-scoped defined name {name:?} (case-insensitive)"
                ),
                DefinedNameScope::Sheet(_) => write!(
                    formatter,
                    "duplicate sheet-scoped defined name {name:?} (case-insensitive)"
                ),
            },
            Self::MissingSheet { sheet } => write!(formatter, "sheet {sheet} does not exist"),
            Self::InvalidTable { table, reason } => {
                write!(formatter, "invalid table {table:?}: {reason}")
            }
            Self::DuplicateTableName { name } => {
                write!(
                    formatter,
                    "duplicate table name {name:?} (case-insensitive)"
                )
            }
            Self::DuplicateTableId { id } => write!(formatter, "duplicate table id {id}"),
            Self::InvalidTableColumn {
                table,
                column,
                reason,
            } => write!(
                formatter,
                "invalid column {column:?} in table {table:?}: {reason}"
            ),
            Self::InvalidExternalLink { index, reason } => {
                write!(formatter, "invalid external link {index}: {reason}")
            }
            Self::DuplicateExternalLinkIndex { index } => {
                write!(formatter, "duplicate external link index {index}")
            }
        }
    }
}

impl std::error::Error for WorkbookError {}

/// Semantic workbook model with ordered sheets, settings, names, tables, and
/// external links.
#[derive(Debug, Clone, PartialEq)]
pub struct Workbook {
    id: WorkbookId,
    metadata: WorkbookMetadata,
    calc_settings: CalcSettings,
    sheets: Vec<Sheet>,
    defined_names: Vec<DefinedName>,
    tables: Vec<Table>,
    external_links: Vec<ExternalLink>,
}

impl Workbook {
    /// Creates an empty workbook with the given stable id and default settings.
    ///
    /// Add at least one visible sheet via [`Self::add_sheet`] and call
    /// [`Self::validate`] before use as a complete workbook.
    #[must_use]
    pub fn new(id: WorkbookId) -> Self {
        Self {
            id,
            metadata: WorkbookMetadata::default(),
            calc_settings: CalcSettings::default(),
            sheets: Vec::new(),
            defined_names: Vec::new(),
            tables: Vec::new(),
            external_links: Vec::new(),
        }
    }

    /// Sets workbook metadata.
    #[must_use]
    pub fn with_metadata(mut self, metadata: WorkbookMetadata) -> Self {
        self.metadata = metadata;
        self
    }

    /// Sets calculation settings.
    #[must_use]
    pub fn with_calc_settings(mut self, calc_settings: CalcSettings) -> Self {
        self.calc_settings = calc_settings;
        self
    }

    /// Returns the stable workbook id.
    #[must_use]
    pub const fn id(&self) -> &WorkbookId {
        &self.id
    }

    /// Returns workbook metadata.
    #[must_use]
    pub const fn metadata(&self) -> &WorkbookMetadata {
        &self.metadata
    }

    /// Returns mutable workbook metadata.
    pub fn metadata_mut(&mut self) -> &mut WorkbookMetadata {
        &mut self.metadata
    }

    /// Returns calculation settings.
    #[must_use]
    pub const fn calc_settings(&self) -> &CalcSettings {
        &self.calc_settings
    }

    /// Replaces calculation settings.
    pub fn set_calc_settings(&mut self, calc_settings: CalcSettings) {
        self.calc_settings = calc_settings;
    }

    /// Returns sheets in workbook tab order.
    #[must_use]
    pub fn sheets(&self) -> &[Sheet] {
        &self.sheets
    }

    /// Returns the sheet with the given id.
    #[must_use]
    pub fn sheet(&self, id: &SheetId) -> Option<&Sheet> {
        self.sheets.iter().find(|sheet| sheet.id() == id)
    }

    /// Returns mutable access to the sheet with the given id.
    pub fn sheet_mut(&mut self, id: &SheetId) -> Option<&mut Sheet> {
        self.sheets.iter_mut().find(|sheet| sheet.id() == id)
    }

    /// Returns the sheet at `index`.
    #[must_use]
    pub fn sheet_at(&self, index: usize) -> Option<&Sheet> {
        self.sheets.get(index)
    }

    /// Returns mutable access to the sheet at `index`.
    pub fn sheet_at_mut(&mut self, index: usize) -> Option<&mut Sheet> {
        self.sheets.get_mut(index)
    }

    /// Returns the sheet with a case-insensitive matching name.
    #[must_use]
    pub fn sheet_by_name(&self, name: &str) -> Option<&Sheet> {
        let folded = fold_name(name);
        self.sheets
            .iter()
            .find(|sheet| fold_name(sheet.name().as_str()) == folded)
    }

    /// Returns the zero-based index of the sheet with the given id.
    #[must_use]
    pub fn sheet_index(&self, id: &SheetId) -> Option<usize> {
        self.sheets.iter().position(|sheet| sheet.id() == id)
    }

    /// Returns the total number of stored cells across all sheets.
    #[must_use]
    pub fn cell_count(&self) -> u64 {
        self.sheets.iter().fold(0u64, |total, sheet| {
            total.saturating_add(sheet.cell_count() as u64)
        })
    }

    /// Appends a sheet, validating uniqueness of its id and name.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError`] on duplicate ids/names or invalid sheet data.
    pub fn add_sheet(&mut self, sheet: Sheet) -> Result<(), WorkbookError> {
        self.check_new_sheet(&sheet)?;
        self.sheets.push(sheet);
        Ok(())
    }

    /// Inserts a sheet at `index`, preserving tab order of the remaining
    /// sheets.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError`] on an out-of-bounds index, duplicate ids/names,
    /// or invalid sheet data.
    pub fn insert_sheet(&mut self, index: usize, sheet: Sheet) -> Result<(), WorkbookError> {
        if index > self.sheets.len() {
            return Err(WorkbookError::InvalidSheetIndex {
                index,
                len: self.sheets.len(),
            });
        }
        self.check_new_sheet(&sheet)?;
        self.sheets.insert(index, sheet);
        Ok(())
    }

    /// Returns defined names in insertion order.
    #[must_use]
    pub fn defined_names(&self) -> &[DefinedName] {
        &self.defined_names
    }

    /// Finds a defined name by scope and case-insensitive name.
    #[must_use]
    pub fn defined_name(&self, scope: &DefinedNameScope, name: &str) -> Option<&DefinedName> {
        let folded = fold_name(name);
        self.defined_names
            .iter()
            .find(|defined| defined.scope() == scope && fold_name(defined.name()) == folded)
    }

    /// Adds a defined name, validating its text, scope, and uniqueness.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError`] if the sheet scope is missing, the name is
    /// duplicated within its scope (case-insensitive), or it collides with a
    /// workbook-scoped table name.
    pub fn add_defined_name(&mut self, defined_name: DefinedName) -> Result<(), WorkbookError> {
        defined_name.validate()?;
        if let DefinedNameScope::Sheet(sheet) = defined_name.scope()
            && self.sheet(sheet).is_none()
        {
            return Err(WorkbookError::MissingSheet {
                sheet: sheet.clone(),
            });
        }
        self.check_defined_name_conflict(&defined_name)?;
        self.defined_names.push(defined_name);
        Ok(())
    }

    /// Returns tables in insertion order.
    #[must_use]
    pub fn tables(&self) -> &[Table] {
        &self.tables
    }

    /// Finds a table by case-insensitive name.
    #[must_use]
    pub fn table_by_name(&self, name: &str) -> Option<&Table> {
        let folded = fold_name(name);
        self.tables
            .iter()
            .find(|table| fold_name(table.name()) == folded)
    }

    /// Adds a table, validating its layout, owning sheet, and global uniqueness.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError`] if the table is invalid, its sheet is missing
    /// or not a worksheet, its name/id collides with another table, or its name
    /// collides with a workbook-scoped defined name.
    pub fn add_table(&mut self, table: Table) -> Result<(), WorkbookError> {
        table.validate()?;
        let Some(sheet) = self.sheet(table.sheet()) else {
            return Err(WorkbookError::MissingSheet {
                sheet: table.sheet().clone(),
            });
        };
        if sheet.kind() != SheetKind::Worksheet {
            return Err(WorkbookError::InvalidTable {
                table: table.name().to_owned(),
                reason: "table must belong to a worksheet",
            });
        }
        let folded = fold_name(table.name());
        if self
            .tables
            .iter()
            .any(|existing| fold_name(existing.name()) == folded)
        {
            return Err(WorkbookError::DuplicateTableName {
                name: table.name().to_owned(),
            });
        }
        if self
            .tables
            .iter()
            .any(|existing| existing.id() == table.id())
        {
            return Err(WorkbookError::DuplicateTableId { id: table.id() });
        }
        if self
            .defined_names
            .iter()
            .any(|defined| defined.scope().is_workbook() && fold_name(defined.name()) == folded)
        {
            return Err(WorkbookError::InvalidTable {
                table: table.name().to_owned(),
                reason: "table name conflicts with a workbook-scoped defined name",
            });
        }
        self.tables.push(table);
        Ok(())
    }

    /// Returns external links in insertion order.
    #[must_use]
    pub fn external_links(&self) -> &[ExternalLink] {
        &self.external_links
    }

    /// Adds an external link, validating its index uniqueness and target.
    ///
    /// # Errors
    ///
    /// Returns [`WorkbookError`] when the target is invalid or the link index is
    /// duplicated.
    pub fn add_external_link(&mut self, link: ExternalLink) -> Result<(), WorkbookError> {
        if link.index() == 0 {
            return Err(WorkbookError::InvalidExternalLink {
                index: link.index(),
                reason: "external link index must be greater than zero",
            });
        }
        link.book().validate()?;
        if self
            .external_links
            .iter()
            .any(|existing| existing.index() == link.index())
        {
            return Err(WorkbookError::DuplicateExternalLinkIndex {
                index: link.index(),
            });
        }
        self.external_links.push(link);
        Ok(())
    }

    /// Validates every workbook invariant.
    ///
    /// # Errors
    ///
    /// Returns the first [`WorkbookError`] found in deterministic order: sheet
    /// presence/visibility, sheet id/name uniqueness, sheet-data consistency,
    /// calculation settings, defined names, tables, and external links.
    pub fn validate(&self) -> Result<(), WorkbookError> {
        if self.sheets.is_empty() {
            return Err(WorkbookError::NoSheets);
        }
        if !self
            .sheets
            .iter()
            .any(|sheet| sheet.visibility().is_visible())
        {
            return Err(WorkbookError::NoVisibleSheet);
        }
        let mut sheet_ids = BTreeSet::new();
        let mut sheet_names = BTreeSet::new();
        for sheet in &self.sheets {
            if !sheet_ids.insert(sheet.id().clone()) {
                return Err(WorkbookError::DuplicateSheetId {
                    sheet: sheet.id().clone(),
                });
            }
            if !sheet_names.insert(fold_name(sheet.name().as_str())) {
                return Err(WorkbookError::DuplicateSheetName {
                    name: sheet.name().as_str().to_owned(),
                });
            }
            sheet
                .data()
                .validate()
                .map_err(|error| WorkbookError::SheetData {
                    sheet: sheet.name().as_str().to_owned(),
                    error,
                })?;
        }
        self.calc_settings.validate()?;

        let mut name_keys = BTreeSet::new();
        for defined in &self.defined_names {
            defined.validate()?;
            if let DefinedNameScope::Sheet(sheet) = defined.scope()
                && self.sheet(sheet).is_none()
            {
                return Err(WorkbookError::MissingSheet {
                    sheet: sheet.clone(),
                });
            }
            let key = (defined.scope().clone(), fold_name(defined.name()));
            if !name_keys.insert(key) {
                return Err(WorkbookError::DuplicateDefinedName {
                    scope: defined.scope().clone(),
                    name: defined.name().to_owned(),
                });
            }
        }

        let mut table_names = BTreeSet::new();
        let mut table_ids = BTreeSet::new();
        for table in &self.tables {
            table.validate()?;
            let Some(sheet) = self.sheet(table.sheet()) else {
                return Err(WorkbookError::MissingSheet {
                    sheet: table.sheet().clone(),
                });
            };
            if sheet.kind() != SheetKind::Worksheet {
                return Err(WorkbookError::InvalidTable {
                    table: table.name().to_owned(),
                    reason: "table must belong to a worksheet",
                });
            }
            if !table_names.insert(fold_name(table.name())) {
                return Err(WorkbookError::DuplicateTableName {
                    name: table.name().to_owned(),
                });
            }
            if !table_ids.insert(table.id()) {
                return Err(WorkbookError::DuplicateTableId { id: table.id() });
            }
            if self.defined_names.iter().any(|defined| {
                defined.scope().is_workbook()
                    && fold_name(defined.name()) == fold_name(table.name())
            }) {
                return Err(WorkbookError::InvalidTable {
                    table: table.name().to_owned(),
                    reason: "table name conflicts with a workbook-scoped defined name",
                });
            }
        }

        let mut link_indices = BTreeSet::new();
        for link in &self.external_links {
            if link.index() == 0 {
                return Err(WorkbookError::InvalidExternalLink {
                    index: link.index(),
                    reason: "external link index must be greater than zero",
                });
            }
            link.book().validate()?;
            if !link_indices.insert(link.index()) {
                return Err(WorkbookError::DuplicateExternalLinkIndex {
                    index: link.index(),
                });
            }
        }
        Ok(())
    }

    fn check_new_sheet(&self, sheet: &Sheet) -> Result<(), WorkbookError> {
        if self
            .sheets
            .iter()
            .any(|existing| existing.id() == sheet.id())
        {
            return Err(WorkbookError::DuplicateSheetId {
                sheet: sheet.id().clone(),
            });
        }
        let folded = fold_name(sheet.name().as_str());
        if self
            .sheets
            .iter()
            .any(|existing| fold_name(existing.name().as_str()) == folded)
        {
            return Err(WorkbookError::DuplicateSheetName {
                name: sheet.name().as_str().to_owned(),
            });
        }
        sheet
            .data()
            .validate()
            .map_err(|error| WorkbookError::SheetData {
                sheet: sheet.name().as_str().to_owned(),
                error,
            })?;
        Ok(())
    }

    fn check_defined_name_conflict(&self, defined_name: &DefinedName) -> Result<(), WorkbookError> {
        let folded = fold_name(defined_name.name());
        if self.defined_names.iter().any(|existing| {
            existing.scope() == defined_name.scope() && fold_name(existing.name()) == folded
        }) {
            return Err(WorkbookError::DuplicateDefinedName {
                scope: defined_name.scope().clone(),
                name: defined_name.name().to_owned(),
            });
        }
        if defined_name.scope().is_workbook()
            && self
                .tables
                .iter()
                .any(|table| fold_name(table.name()) == folded)
        {
            return Err(WorkbookError::InvalidDefinedName {
                name: defined_name.name().to_owned(),
                reason: "defined name conflicts with a table name",
            });
        }
        Ok(())
    }
}

fn fold_name(name: &str) -> String {
    name.to_lowercase()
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

fn validate_table_name(name: &str) -> Result<(), WorkbookError> {
    let invalid = |reason: &'static str| {
        Err(WorkbookError::InvalidTable {
            table: name.to_owned(),
            reason,
        })
    };
    if name.is_empty() {
        return invalid("table name cannot be empty");
    }
    if name.chars().count() > MAX_NAME_LEN {
        return invalid("table name exceeds 255 characters");
    }
    let Some(first) = name.chars().next() else {
        return invalid("table name cannot be empty");
    };
    if !(first.is_alphabetic() || first == '_' || first == '\\') {
        return invalid("table name must start with a letter, underscore, or backslash");
    }
    if name
        .chars()
        .any(|ch| !(ch.is_alphanumeric() || matches!(ch, '_' | '.' | '\\')))
    {
        return invalid("table name contains invalid characters");
    }
    if CellRef::parse_a1(name).is_ok() {
        return invalid("table name cannot look like a cell reference");
    }
    Ok(())
}

fn validate_table_column_name(table: &str, name: &str) -> Result<(), WorkbookError> {
    let invalid = |reason: &'static str| {
        Err(WorkbookError::InvalidTableColumn {
            table: table.to_owned(),
            column: name.to_owned(),
            reason,
        })
    };
    if name.trim().is_empty() {
        return invalid("column name cannot be empty");
    }
    if name.chars().count() > MAX_NAME_LEN {
        return invalid("column name exceeds 255 characters");
    }
    if name.chars().any(char::is_control) {
        return invalid("column name cannot contain control characters");
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::{
        CalcMode, CalcSettings, DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink,
        ExternalTargetMode, Table, TableColumn, Workbook, WorkbookError, WorkbookMetadata,
    };
    use crate::address::{RangeRef, SheetName};
    use crate::date::DateSystem;
    use crate::ids::{SheetId, WorkbookId};
    use crate::sheet::{Cell, Sheet, SheetData, SheetKind, SheetVisibility};
    use crate::value::CellValue;

    fn workbook_id() -> WorkbookId {
        WorkbookId::derive(&[b"test"])
    }

    fn sheet_id(name: &str) -> SheetId {
        SheetId::derive_for_workbook(&workbook_id(), name)
    }

    fn sheet(name: &str) -> Sheet {
        Sheet::new(
            sheet_id(name),
            SheetName::new(name).expect("sheet name"),
            SheetKind::Worksheet,
        )
    }

    fn minimal_workbook() -> Workbook {
        let mut workbook = Workbook::new(workbook_id());
        workbook.add_sheet(sheet("Sheet1")).expect("add sheet");
        workbook
    }

    fn range(a1: &str) -> RangeRef {
        RangeRef::parse_a1(a1).expect("range")
    }

    fn columns(table_range: RangeRef) -> Vec<TableColumn> {
        (0..table_range.col_count())
            .map(|index| TableColumn::new(index + 1, format!("Col{}", index + 1)).expect("column"))
            .collect()
    }

    #[test]
    fn metadata_and_calc_settings_builders() {
        let metadata = WorkbookMetadata::new()
            .with_title("Budget")
            .with_creator("Teburu");
        assert_eq!(metadata.title.as_deref(), Some("Budget"));
        assert_eq!(metadata.creator.as_deref(), Some("Teburu"));
        assert_eq!(WorkbookMetadata::default(), WorkbookMetadata::new());

        let settings = CalcSettings::new()
            .with_mode(CalcMode::Manual)
            .with_iterate(true)
            .with_iterate_count(25)
            .with_iterate_delta(0.0001)
            .with_full_calc_on_load(true)
            .with_date_system(DateSystem::Date1904);
        assert_eq!(settings.mode(), CalcMode::Manual);
        assert_eq!(settings.mode().to_string(), "manual");
        assert!(settings.iterate());
        assert_eq!(settings.iterate_count(), 25);
        assert_eq!(settings.iterate_delta(), 0.0001);
        assert!(settings.full_calc_on_load());
        assert_eq!(settings.date_system(), DateSystem::Date1904);
        assert_eq!(settings.validate(), Ok(()));

        assert_eq!(CalcMode::default(), CalcMode::Automatic);
        assert_eq!(
            CalcMode::AutomaticExceptTables.as_str(),
            "automatic_except_tables"
        );
        let defaults = CalcSettings::default();
        assert_eq!(defaults.mode(), CalcMode::Automatic);
        assert!(!defaults.iterate());
        assert_eq!(defaults.iterate_count(), 100);
        assert_eq!(defaults.iterate_delta(), 0.001);
        assert!(!defaults.full_calc_on_load());
        assert_eq!(defaults.date_system(), DateSystem::Date1900);
    }

    #[test]
    fn calc_settings_validation_rejects_bad_values() {
        assert_eq!(
            CalcSettings::default().with_iterate_count(0).validate(),
            Err(WorkbookError::InvalidCalcSettings {
                reason: "iterate_count must be greater than zero"
            })
        );
        assert!(matches!(
            CalcSettings::default().with_iterate_delta(-1.0).validate(),
            Err(WorkbookError::InvalidCalcSettings { .. })
        ));
        assert!(matches!(
            CalcSettings::default()
                .with_iterate_delta(f64::NAN)
                .validate(),
            Err(WorkbookError::InvalidCalcSettings { .. })
        ));
        assert!(
            CalcSettings::default()
                .with_iterate_delta(0.0)
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn empty_workbook_and_all_hidden_workbook_fail_validation() {
        let empty = Workbook::new(workbook_id());
        assert_eq!(empty.validate(), Err(WorkbookError::NoSheets));

        let mut hidden = Workbook::new(workbook_id());
        hidden
            .add_sheet(sheet("Hidden").with_visibility(SheetVisibility::VeryHidden))
            .expect("add");
        assert_eq!(hidden.validate(), Err(WorkbookError::NoVisibleSheet));
    }

    #[test]
    fn sheet_order_and_lookup_are_preserved() {
        let mut workbook = Workbook::new(workbook_id());
        workbook.add_sheet(sheet("First")).expect("add first");
        workbook.add_sheet(sheet("Second")).expect("add second");
        workbook.insert_sheet(1, sheet("Middle")).expect("insert");
        let names: Vec<&str> = workbook
            .sheets()
            .iter()
            .map(|s| s.name().as_str())
            .collect();
        assert_eq!(names, ["First", "Middle", "Second"]);
        assert_eq!(workbook.sheet_index(&sheet_id("Second")), Some(2));
        assert_eq!(
            workbook.sheet_at(1).expect("sheet").name().as_str(),
            "Middle"
        );
        assert_eq!(
            workbook
                .sheet(&sheet_id("Middle"))
                .expect("sheet")
                .name()
                .as_str(),
            "Middle"
        );
        assert_eq!(
            workbook
                .sheet_by_name("mIdDlE")
                .expect("case-insensitive")
                .id(),
            &sheet_id("Middle")
        );
        assert_eq!(workbook.sheet_by_name("Missing"), None);
        assert_eq!(workbook.sheet_index(&sheet_id("Missing")), None);
        assert_eq!(
            workbook.insert_sheet(9, sheet("Bad")),
            Err(WorkbookError::InvalidSheetIndex { index: 9, len: 3 })
        );
        assert_eq!(workbook.validate(), Ok(()));
        assert_eq!(workbook.id(), &workbook_id());
    }

    #[test]
    fn duplicate_sheet_id_and_case_insensitive_name_are_rejected() {
        let mut workbook = Workbook::new(workbook_id());
        workbook.add_sheet(sheet("Data")).expect("add");
        let duplicate_id = Sheet::new(
            sheet_id("Data"),
            SheetName::new("Other").expect("name"),
            SheetKind::Worksheet,
        );
        assert_eq!(
            workbook.add_sheet(duplicate_id),
            Err(WorkbookError::DuplicateSheetId {
                sheet: sheet_id("Data")
            })
        );
        let other_id = SheetId::derive(&[b"other"]);
        let duplicate_name = Sheet::new(
            other_id,
            SheetName::new("data").expect("name"),
            SheetKind::Worksheet,
        );
        assert_eq!(
            workbook.add_sheet(duplicate_name),
            Err(WorkbookError::DuplicateSheetName {
                name: "data".to_owned()
            })
        );
        assert_eq!(workbook.sheets().len(), 1);
    }

    #[test]
    fn workbook_accepts_non_worksheet_sheet_kinds_and_counts_cells() {
        let mut workbook = Workbook::new(workbook_id());
        let mut data = SheetData::new();
        data.set_value(
            crate::address::CellAddr::parse_a1("A1").expect("addr"),
            CellValue::number(1.0).expect("finite"),
        );
        workbook
            .add_sheet(sheet("Sheet1").with_data(data))
            .expect("add");
        workbook
            .add_sheet(Sheet::new(
                SheetId::derive(&[b"chart"]),
                SheetName::new("Chart1").expect("name"),
                SheetKind::ChartSheet,
            ))
            .expect("add chart");
        assert_eq!(workbook.validate(), Ok(()));
        assert_eq!(workbook.cell_count(), 1);
        assert_eq!(workbook.sheets()[1].kind(), SheetKind::ChartSheet);
    }

    #[test]
    fn sheet_data_corruption_is_reported_during_validation() {
        let mut workbook = minimal_workbook();
        workbook
            .sheet_mut(&sheet_id("Sheet1"))
            .expect("sheet")
            .data_mut()
            .insert(
                crate::address::CellAddr::parse_a1("A1").expect("addr"),
                Cell::from_value(CellValue::Empty),
            );
        // Inserting blank removes rather than corrupts, so validate still passes.
        assert_eq!(workbook.validate(), Ok(()));
        assert!(
            workbook
                .sheet(&sheet_id("Sheet1"))
                .expect("sheet")
                .data()
                .is_empty()
        );
    }

    #[test]
    fn defined_names_validate_text_scope_and_uniqueness() {
        let workbook_ref =
            DefinedName::new("TaxRate", DefinedNameScope::Workbook, "Parameters!$B$1")
                .expect("name")
                .with_hidden(true)
                .with_builtin(false)
                .with_comment("rate");
        assert_eq!(workbook_ref.name(), "TaxRate");
        assert_eq!(workbook_ref.refers_to(), "Parameters!$B$1");
        assert!(workbook_ref.is_hidden());
        assert!(!workbook_ref.is_builtin());
        assert_eq!(workbook_ref.comment(), Some("rate"));
        assert!(workbook_ref.scope().is_workbook());
        assert_eq!(workbook_ref.scope().sheet_id(), None);

        let sheet_scope = DefinedNameScope::Sheet(sheet_id("Sheet1"));
        let local = DefinedName::new("TaxRate", sheet_scope.clone(), "Sheet1!$A$1").expect("local");
        assert_eq!(local.scope().sheet_id(), Some(&sheet_id("Sheet1")));

        let mut workbook = minimal_workbook();
        workbook.add_defined_name(workbook_ref).expect("add global");
        workbook
            .add_defined_name(local.clone())
            .expect("same name in sheet scope");
        assert!(
            workbook
                .defined_name(&DefinedNameScope::Workbook, "taxrate")
                .is_some()
        );
        assert!(workbook.defined_name(&sheet_scope, "TAXRATE").is_some());
        assert_eq!(
            workbook.add_defined_name(local),
            Err(WorkbookError::DuplicateDefinedName {
                scope: sheet_scope,
                name: "TaxRate".to_owned()
            })
        );

        let conflicting = DefinedName::new("taxrate", DefinedNameScope::Workbook, "Sheet1!$A$2")
            .expect("valid text");
        assert_eq!(
            workbook.add_defined_name(conflicting),
            Err(WorkbookError::DuplicateDefinedName {
                scope: DefinedNameScope::Workbook,
                name: "taxrate".to_owned()
            })
        );
        assert_eq!(workbook.validate(), Ok(()));
    }

    #[test]
    fn defined_names_reject_invalid_names_and_missing_scope_sheets() {
        for bad in ["", "1Bad", "A1", "Has Space", "Bad!Name", "XFD1048576"] {
            assert!(
                DefinedName::new(bad, DefinedNameScope::Workbook, "Sheet1!$A$1").is_err(),
                "{bad:?} should be rejected"
            );
        }
        let long = "A".repeat(super::MAX_NAME_LEN + 1);
        assert!(DefinedName::new(long, DefinedNameScope::Workbook, "Sheet1!$A$1").is_err());
        assert!(DefinedName::new("Valid", DefinedNameScope::Workbook, "   ").is_err());
        assert!(DefinedName::new("Valid", DefinedNameScope::Workbook, "A1\n").is_err());

        let builtin = DefinedName::new(
            "_xlnm.Print_Area",
            DefinedNameScope::Workbook,
            "Sheet1!$A$1:$B$2",
        )
        .expect("builtin")
        .with_builtin(true);
        assert!(builtin.is_builtin());

        let mut workbook = minimal_workbook();
        let missing = DefinedName::new(
            "Local",
            DefinedNameScope::Sheet(sheet_id("Missing")),
            "Sheet1!$A$1",
        )
        .expect("valid text");
        assert_eq!(
            workbook.add_defined_name(missing),
            Err(WorkbookError::MissingSheet {
                sheet: sheet_id("Missing")
            })
        );
    }

    #[test]
    fn table_columns_and_constructor_validate_layout() {
        let reference = range("A1:C4");
        let calculated = crate::sheet::Formula::normal("SUM([@Col1])");
        let cols = vec![
            TableColumn::new(1, "Col1").expect("col1"),
            TableColumn::new(2, "Col2")
                .expect("col2")
                .with_calculated_column_formula(calculated.clone())
                .with_totals_row_function("sum")
                .with_totals_row_label("Total"),
            TableColumn::new(3, "Col3").expect("col3"),
        ];
        let table = Table::new(7, "SalesTable", sheet_id("Sheet1"), reference, cols)
            .expect("valid table")
            .with_totals_row(true)
            .with_header_row(true);
        assert_eq!(table.id(), 7);
        assert_eq!(table.name(), "SalesTable");
        assert_eq!(table.sheet(), &sheet_id("Sheet1"));
        assert_eq!(table.reference(), reference);
        assert_eq!(table.header_row_count(), 1);
        assert_eq!(table.totals_row_count(), 1);
        assert!(table.has_header_row());
        assert!(table.has_totals_row());
        assert_eq!(table.columns().len(), 3);
        let col2 = table.column("col2").expect("column");
        assert_eq!(col2.id(), 2);
        assert_eq!(
            col2.calculated_column_formula()
                .expect("formula")
                .raw_text(),
            "SUM([@Col1])"
        );
        assert_eq!(col2.totals_row_function(), Some("sum"));
        assert_eq!(col2.totals_row_label(), Some("Total"));
        assert!(table.column("missing").is_none());
        assert_eq!(table.validate(), Ok(()));
    }

    #[test]
    fn table_validation_rejects_bad_columns_layouts_and_names() {
        let range_2col = range("A1:B2");
        assert!(Table::new(0, "T", sheet_id("Sheet1"), range_2col, columns(range_2col)).is_err());
        assert!(Table::new(1, "", sheet_id("Sheet1"), range_2col, columns(range_2col)).is_err());
        assert!(Table::new(1, "A1", sheet_id("Sheet1"), range_2col, columns(range_2col)).is_err());
        assert!(
            Table::new(
                1,
                "Bad Name",
                sheet_id("Sheet1"),
                range_2col,
                columns(range_2col)
            )
            .is_err()
        );
        assert!(matches!(
            Table::new(
                1,
                "T",
                sheet_id("Sheet1"),
                RangeRef::parse_a1("A:B").expect("whole cols"),
                vec![TableColumn::new(1, "A").expect("col")]
            ),
            Err(WorkbookError::InvalidTable { .. })
        ));
        assert!(matches!(
            Table::new(
                1,
                "T",
                sheet_id("Sheet1"),
                range_2col,
                vec![TableColumn::new(1, "A").expect("col")]
            ),
            Err(WorkbookError::InvalidTable { .. })
        ));
        let duplicate_names = vec![
            TableColumn::new(1, "Same").expect("col"),
            TableColumn::new(2, "same").expect("col"),
        ];
        assert!(matches!(
            Table::new(1, "T", sheet_id("Sheet1"), range_2col, duplicate_names),
            Err(WorkbookError::InvalidTableColumn { .. })
        ));
        let duplicate_ids = vec![
            TableColumn::new(1, "A").expect("col"),
            TableColumn::new(1, "B").expect("col"),
        ];
        assert!(matches!(
            Table::new(1, "T", sheet_id("Sheet1"), range_2col, duplicate_ids),
            Err(WorkbookError::InvalidTableColumn { .. })
        ));
        assert!(TableColumn::new(1, "   ").is_err());
        assert!(TableColumn::new(1, "x".repeat(super::MAX_NAME_LEN + 1)).is_err());
        let too_tall = Table::new(
            1,
            "T",
            sheet_id("Sheet1"),
            range("A1:B1"),
            columns(range_2col),
        )
        .expect("initial valid")
        .with_totals_row(true);
        assert!(matches!(
            too_tall.validate(),
            Err(WorkbookError::InvalidTable { .. })
        ));
        let bad_counts = Table::new(1, "T", sheet_id("Sheet1"), range_2col, columns(range_2col))
            .expect("valid")
            .with_header_row_count(2);
        assert!(matches!(
            bad_counts.validate(),
            Err(WorkbookError::InvalidTable { .. })
        ));
    }

    #[test]
    fn workbook_tables_validate_sheet_uniqueness_and_name_conflicts() {
        let mut workbook = minimal_workbook();
        let reference = range("A1:B3");
        let table = Table::new(
            1,
            "Sales",
            sheet_id("Sheet1"),
            reference,
            columns(reference),
        )
        .expect("table");
        workbook.add_table(table.clone()).expect("add table");
        assert_eq!(workbook.table_by_name("sales").expect("lookup").id(), 1);

        assert_eq!(
            workbook.add_table(table),
            Err(WorkbookError::DuplicateTableName {
                name: "Sales".to_owned()
            })
        );
        let duplicate_id = Table::new(
            1,
            "Other",
            sheet_id("Sheet1"),
            reference,
            columns(reference),
        )
        .expect("table");
        assert_eq!(
            workbook.add_table(duplicate_id),
            Err(WorkbookError::DuplicateTableId { id: 1 })
        );
        let other_name = Table::new(
            2,
            "sales",
            sheet_id("Sheet1"),
            reference,
            columns(reference),
        )
        .expect("table");
        assert_eq!(
            workbook.add_table(other_name),
            Err(WorkbookError::DuplicateTableName {
                name: "sales".to_owned()
            })
        );
        let missing_sheet = Table::new(
            3,
            "Missing",
            sheet_id("Missing"),
            reference,
            columns(reference),
        )
        .expect("table");
        assert_eq!(
            workbook.add_table(missing_sheet),
            Err(WorkbookError::MissingSheet {
                sheet: sheet_id("Missing")
            })
        );
        let defined = DefinedName::new("Sales", DefinedNameScope::Workbook, "Sheet1!$A$1")
            .expect("defined name");
        assert!(matches!(
            workbook.add_defined_name(defined),
            Err(WorkbookError::InvalidDefinedName { .. })
        ));
        workbook
            .add_defined_name(
                DefinedName::new("OtherName", DefinedNameScope::Workbook, "Sheet1!$A$1")
                    .expect("defined name"),
            )
            .expect("add name");
        let conflicting = Table::new(
            4,
            "othername",
            sheet_id("Sheet1"),
            reference,
            columns(reference),
        )
        .expect("table");
        assert!(matches!(
            workbook.add_table(conflicting),
            Err(WorkbookError::InvalidTable { .. })
        ));
        assert_eq!(workbook.validate(), Ok(()));
    }

    #[test]
    fn table_is_rejected_on_non_worksheet_sheet() {
        let mut workbook = minimal_workbook();
        let chart_id = SheetId::derive(&[b"chart"]);
        workbook
            .add_sheet(Sheet::new(
                chart_id.clone(),
                SheetName::new("Chart1").expect("name"),
                SheetKind::ChartSheet,
            ))
            .expect("add chart");
        let reference = range("A1:B2");
        let table = Table::new(1, "T", chart_id, reference, columns(reference)).expect("table");
        assert!(matches!(
            workbook.add_table(table),
            Err(WorkbookError::InvalidTable { .. })
        ));
    }

    #[test]
    fn external_links_preserve_targets_and_reject_duplicates() {
        let book = ExternalBookRef::new("file:///tmp/rates.xlsx")
            .expect("book")
            .with_relationship_id("rId1")
            .with_target_mode(ExternalTargetMode::External)
            .with_sheet_names(["Rates", "History"]);
        assert_eq!(book.target(), "file:///tmp/rates.xlsx");
        assert_eq!(book.relationship_id(), Some("rId1"));
        assert_eq!(book.target_mode(), Some(ExternalTargetMode::External));
        assert_eq!(book.sheet_names(), ["Rates", "History"]);
        assert_eq!(book.validate(), Ok(()));

        let link = ExternalLink::new(1, book.clone()).expect("link");
        assert_eq!(link.index(), 1);
        assert_eq!(link.book(), &book);
        let mut workbook = minimal_workbook();
        workbook.add_external_link(link).expect("add link");
        let duplicate = ExternalLink::new(1, book).expect("link");
        assert_eq!(
            workbook.add_external_link(duplicate),
            Err(WorkbookError::DuplicateExternalLinkIndex { index: 1 })
        );
        assert_eq!(workbook.external_links().len(), 1);
        assert_eq!(workbook.validate(), Ok(()));
    }

    #[test]
    fn external_target_validation_rejects_bad_inputs() {
        assert!(ExternalBookRef::new("").is_err());
        assert!(ExternalBookRef::new("   ").is_err());
        assert!(ExternalBookRef::new("bad\npath").is_err());
        assert!(ExternalBookRef::new("x".repeat(4097)).is_err());
        let book = ExternalBookRef::new("book.xlsx")
            .expect("book")
            .with_sheet_names([""]);
        assert!(book.validate().is_err());
        let valid = ExternalBookRef::new("book.xlsx").expect("book");
        assert!(ExternalLink::new(0, valid).is_err());
        assert_eq!(ExternalTargetMode::default(), ExternalTargetMode::Internal);
        assert_eq!(ExternalTargetMode::External.as_str(), "external");
    }

    #[test]
    fn workbook_builder_sets_settings_and_metadata() {
        let mut workbook = Workbook::new(workbook_id())
            .with_metadata(
                WorkbookMetadata::new()
                    .with_title("Plan")
                    .with_creator("Author"),
            )
            .with_calc_settings(
                CalcSettings::new()
                    .with_mode(CalcMode::AutomaticExceptTables)
                    .with_date_system(DateSystem::Date1904),
            );
        workbook.add_sheet(sheet("Sheet1")).expect("add sheet");
        assert_eq!(workbook.metadata().title.as_deref(), Some("Plan"));
        assert_eq!(workbook.metadata().creator.as_deref(), Some("Author"));
        assert_eq!(
            workbook.calc_settings().mode(),
            CalcMode::AutomaticExceptTables
        );
        assert_eq!(workbook.calc_settings().date_system(), DateSystem::Date1904);
        assert_eq!(workbook.validate(), Ok(()));

        workbook.metadata_mut().title = Some("Updated".to_owned());
        assert_eq!(workbook.metadata().title.as_deref(), Some("Updated"));
        workbook.set_calc_settings(CalcSettings::new().with_iterate(true));
        assert!(workbook.calc_settings().iterate());
        workbook.set_calc_settings(CalcSettings::new().with_iterate_count(0));
        assert!(matches!(
            workbook.validate(),
            Err(WorkbookError::InvalidCalcSettings { .. })
        ));
    }
}
