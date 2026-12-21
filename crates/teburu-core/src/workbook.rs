//! Semantic workbook model: metadata, calculation settings, sheets, defined
//! names, tables, and external-link references.
//!
//! The model stores raw formula/reference text and structural metadata without
//! parsing formulas; parsed ASTs belong to `teburu-formula`. Validation
//! invariants cover unique sheet ids/names (Excel names are case-insensitive),
//! bounds-safe sheet data, calculation setting bounds, defined-name scoping and
//! uniqueness, table layout/columns, and external-link references.

mod external;
mod index;
mod names;
mod tables;

pub use external::{ExternalBookRef, ExternalLink, ExternalTargetMode};
pub use names::{DefinedName, DefinedNameScope};
pub use tables::{Table, TableColumn};

use std::collections::{BTreeMap, BTreeSet};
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
    keys: index::KeyIndex,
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
            keys: index::KeyIndex::default(),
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
        self.keys.invalidate();
        self.sheets.iter_mut().find(|sheet| sheet.id() == id)
    }

    /// Returns the sheet at `index`.
    #[must_use]
    pub fn sheet_at(&self, index: usize) -> Option<&Sheet> {
        self.sheets.get(index)
    }

    /// Returns mutable access to the sheet at `index`.
    pub fn sheet_at_mut(&mut self, index: usize) -> Option<&mut Sheet> {
        self.keys.invalidate();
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
        self.keys.update(|keys| {
            keys.sheets.insert(sheet.id().clone(), sheet.kind());
            keys.sheet_names.insert(fold_name(sheet.name().as_str()));
        });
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
        self.keys.update(|keys| {
            keys.sheets.insert(sheet.id().clone(), sheet.kind());
            keys.sheet_names.insert(fold_name(sheet.name().as_str()));
        });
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
            && !self.keys.get(self).sheets.contains_key(sheet)
        {
            return Err(WorkbookError::MissingSheet {
                sheet: sheet.clone(),
            });
        }
        let folded = fold_name(defined_name.name());
        self.check_defined_name_conflict(&defined_name, &folded)?;
        self.keys.update(|keys| {
            keys.defined.insert((defined_name.scope().clone(), folded));
        });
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
        let keys = self.keys.get(self);
        let Some(kind) = keys.sheets.get(table.sheet()) else {
            return Err(WorkbookError::MissingSheet {
                sheet: table.sheet().clone(),
            });
        };
        if *kind != SheetKind::Worksheet {
            return Err(WorkbookError::InvalidTable {
                table: table.name().to_owned(),
                reason: "table must belong to a worksheet",
            });
        }
        let folded = fold_name(table.name());
        if keys.tables.contains(&folded) {
            return Err(WorkbookError::DuplicateTableName {
                name: table.name().to_owned(),
            });
        }
        if keys.table_ids.contains(&table.id()) {
            return Err(WorkbookError::DuplicateTableId { id: table.id() });
        }
        let key = (DefinedNameScope::Workbook, folded);
        if keys.defined.contains(&key) {
            return Err(WorkbookError::InvalidTable {
                table: table.name().to_owned(),
                reason: "table name conflicts with a workbook-scoped defined name",
            });
        }
        self.keys.update(|keys| {
            keys.tables.insert(key.1);
            keys.table_ids.insert(table.id());
        });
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
        let mut sheet_kinds = BTreeMap::new();
        let mut sheet_names = BTreeSet::new();
        for sheet in &self.sheets {
            if sheet_kinds.insert(sheet.id(), sheet.kind()).is_some() {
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
                && !sheet_kinds.contains_key(sheet)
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
            let Some(kind) = sheet_kinds.get(table.sheet()) else {
                return Err(WorkbookError::MissingSheet {
                    sheet: table.sheet().clone(),
                });
            };
            if *kind != SheetKind::Worksheet {
                return Err(WorkbookError::InvalidTable {
                    table: table.name().to_owned(),
                    reason: "table must belong to a worksheet",
                });
            }
            let folded = fold_name(table.name());
            if !table_names.insert(folded.clone()) {
                return Err(WorkbookError::DuplicateTableName {
                    name: table.name().to_owned(),
                });
            }
            if !table_ids.insert(table.id()) {
                return Err(WorkbookError::DuplicateTableId { id: table.id() });
            }
            if name_keys.contains(&(DefinedNameScope::Workbook, folded)) {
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
        let keys = self.keys.get(self);
        if keys.sheets.contains_key(sheet.id()) {
            return Err(WorkbookError::DuplicateSheetId {
                sheet: sheet.id().clone(),
            });
        }
        if keys.sheet_names.contains(&fold_name(sheet.name().as_str())) {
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

    fn check_defined_name_conflict(
        &self,
        defined_name: &DefinedName,
        folded: &str,
    ) -> Result<(), WorkbookError> {
        let keys = self.keys.get(self);
        if keys
            .defined
            .contains(&(defined_name.scope().clone(), folded.to_owned()))
        {
            return Err(WorkbookError::DuplicateDefinedName {
                scope: defined_name.scope().clone(),
                name: defined_name.name().to_owned(),
            });
        }
        if defined_name.scope().is_workbook() && keys.tables.contains(folded) {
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

#[cfg(test)]
mod tests;
