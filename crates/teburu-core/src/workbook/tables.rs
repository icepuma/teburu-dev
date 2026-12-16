use super::{
    BTreeSet, CellRef, Formula, MAX_NAME_LEN, RangeRef, SheetId, WorkbookError, fold_name,
};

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
