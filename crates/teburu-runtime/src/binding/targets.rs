use super::{
    AddressError, CellAddr, DefinedNameScope, QualifiedRangeRef, RangeRef, SheetId, SheetKind,
    SheetQualifier, Workbook, fmt,
};

/// Table region selector for [`BindingTarget::TableRegion`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TableRegionKind {
    /// Entire table range including headers and totals.
    All,
    /// Data rows only (excluding header and totals rows).
    Data,
    /// Header row only.
    Headers,
    /// Totals row only.
    Totals,
}

impl TableRegionKind {
    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Data => "data",
            Self::Headers => "headers",
            Self::Totals => "totals",
        }
    }
}

impl fmt::Display for TableRegionKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Target of an input or output binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindingTarget {
    /// A single cell on a worksheet.
    Cell {
        /// Sheet name (case-insensitive lookup at validation).
        sheet: String,
        /// Cell address.
        cell: CellAddr,
    },
    /// A rectangular cell range on a worksheet.
    Range {
        /// Sheet name (case-insensitive lookup at validation).
        sheet: String,
        /// Range bounds (must be a cell rectangle).
        range: RangeRef,
    },
    /// A workbook- or sheet-scoped defined name whose `refers_to` is a cell
    /// rectangle.
    DefinedName {
        /// Defined name text.
        name: String,
        /// Optional sheet context for sheet-scoped names.
        sheet: Option<String>,
    },
    /// A table region.
    TableRegion {
        /// Table name (case-insensitive lookup at validation).
        table: String,
        /// Region selector.
        region: TableRegionKind,
    },
    /// A dynamic-array spill target anchored at a worksheet cell. Outputs read
    /// the spilled matrix when the anchor spills; inputs reject spill targets.
    Spill {
        /// Sheet name (case-insensitive lookup at validation).
        sheet: String,
        /// Spill anchor cell address.
        anchor: CellAddr,
    },
    /// A workflow argument input target (declared input supplied via the API
    /// and consumed by a workflow run rather than a workbook cell).
    WorkflowArgument {
        /// Workflow name.
        workflow: String,
        /// Parameter/argument name.
        parameter: String,
        /// Optional zero-based positional index.
        position: Option<u32>,
    },
    /// A VBA procedure/macro argument input target.
    ProcedureArgument {
        /// Procedure name (`Proc` or `Module.Proc`).
        procedure: String,
        /// Parameter/argument name.
        parameter: String,
        /// Optional zero-based positional index.
        position: Option<u32>,
    },
    /// A declared prompt (`InputBox`/API prompt) response field.
    PromptField {
        /// Prompt/input name.
        name: String,
        /// Optional prompt title.
        title: Option<String>,
        /// Optional prompt message.
        message: Option<String>,
    },
    /// A declared structured form field.
    FormField {
        /// Form name.
        form: String,
        /// Field name within the form.
        field: String,
    },
    /// A declared message-button response input.
    MessageResponse {
        /// Message/input name.
        name: String,
        /// Optional message title.
        title: Option<String>,
    },
    /// A declared host-capability/host-provided input value.
    HostInput {
        /// Input/value name.
        name: String,
        /// Optional capability identifier (`vfs`, `http`, `environment`, ...).
        capability: Option<String>,
    },
    /// A declared file/blob picker input.
    FileInput {
        /// Input name.
        name: String,
        /// Accepted media types (empty means any).
        media_types: Vec<String>,
        /// Optional maximum blob size in bytes.
        max_bytes: Option<u64>,
    },
    /// A workflow return-value output target.
    WorkflowReturn {
        /// Workflow name.
        workflow: String,
    },
    /// A VBA procedure/macro return-value output target.
    ProcedureReturn {
        /// Procedure name.
        procedure: String,
    },
    /// A message-event output target matched by event title/name.
    MessageEvent {
        /// Event/message name.
        name: String,
    },
}

impl BindingTarget {
    /// Parses a sheet-qualified A1 cell target.
    ///
    /// # Errors
    ///
    /// Returns [`AddressError`] for an invalid or out-of-bounds cell address.
    pub fn cell(sheet: impl Into<String>, a1: &str) -> Result<Self, AddressError> {
        Ok(Self::Cell {
            sheet: sheet.into(),
            cell: CellAddr::parse_a1(a1)?,
        })
    }

    /// Creates a cell target from an already validated address.
    #[must_use]
    pub fn cell_addr(sheet: impl Into<String>, cell: CellAddr) -> Self {
        Self::Cell {
            sheet: sheet.into(),
            cell,
        }
    }

    /// Parses a sheet-qualified A1 range target.
    ///
    /// # Errors
    ///
    /// Returns [`AddressError`] for an invalid or out-of-bounds range.
    pub fn range(sheet: impl Into<String>, a1: &str) -> Result<Self, AddressError> {
        Ok(Self::Range {
            sheet: sheet.into(),
            range: RangeRef::parse_a1(a1)?,
        })
    }

    /// Creates a range target from an already built range.
    #[must_use]
    pub fn range_ref(sheet: impl Into<String>, range: RangeRef) -> Self {
        Self::Range {
            sheet: sheet.into(),
            range,
        }
    }

    /// Creates a workbook-scoped defined-name target.
    #[must_use]
    pub fn defined_name(name: impl Into<String>) -> Self {
        Self::DefinedName {
            name: name.into(),
            sheet: None,
        }
    }

    /// Creates a defined-name target with a sheet context.
    #[must_use]
    pub fn defined_name_on(sheet: impl Into<String>, name: impl Into<String>) -> Self {
        Self::DefinedName {
            name: name.into(),
            sheet: Some(sheet.into()),
        }
    }

    /// Creates a table-region target.
    #[must_use]
    pub fn table_region(table: impl Into<String>, region: TableRegionKind) -> Self {
        Self::TableRegion {
            table: table.into(),
            region,
        }
    }

    /// Parses and creates a spill target anchored at `anchor_a1` on `sheet`.
    ///
    /// # Errors
    ///
    /// Returns [`AddressError`] for an invalid or out-of-bounds anchor.
    pub fn spill(sheet: impl Into<String>, anchor_a1: &str) -> Result<Self, AddressError> {
        Ok(Self::Spill {
            sheet: sheet.into(),
            anchor: CellAddr::parse_a1(anchor_a1)?,
        })
    }

    /// Creates a spill target from a validated anchor address.
    #[must_use]
    pub fn spill_addr(sheet: impl Into<String>, anchor: CellAddr) -> Self {
        Self::Spill {
            sheet: sheet.into(),
            anchor,
        }
    }

    /// Creates a workflow argument target.
    #[must_use]
    pub fn workflow_argument(workflow: impl Into<String>, parameter: impl Into<String>) -> Self {
        Self::WorkflowArgument {
            workflow: workflow.into(),
            parameter: parameter.into(),
            position: None,
        }
    }

    /// Creates a positional workflow argument target.
    #[must_use]
    pub fn workflow_argument_at(
        workflow: impl Into<String>,
        parameter: impl Into<String>,
        position: u32,
    ) -> Self {
        Self::WorkflowArgument {
            workflow: workflow.into(),
            parameter: parameter.into(),
            position: Some(position),
        }
    }

    /// Creates a VBA procedure argument target.
    #[must_use]
    pub fn procedure_argument(procedure: impl Into<String>, parameter: impl Into<String>) -> Self {
        Self::ProcedureArgument {
            procedure: procedure.into(),
            parameter: parameter.into(),
            position: None,
        }
    }

    /// Creates a declared prompt response target.
    #[must_use]
    pub fn prompt_field(name: impl Into<String>) -> Self {
        Self::PromptField {
            name: name.into(),
            title: None,
            message: None,
        }
    }

    /// Creates a declared structured form field target.
    #[must_use]
    pub fn form_field(form: impl Into<String>, field: impl Into<String>) -> Self {
        Self::FormField {
            form: form.into(),
            field: field.into(),
        }
    }

    /// Creates a declared message-button response target.
    #[must_use]
    pub fn message_response(name: impl Into<String>) -> Self {
        Self::MessageResponse {
            name: name.into(),
            title: None,
        }
    }

    /// Creates a host-provided input value target.
    #[must_use]
    pub fn host_input(name: impl Into<String>, capability: Option<&str>) -> Self {
        Self::HostInput {
            name: name.into(),
            capability: capability.map(ToOwned::to_owned),
        }
    }

    /// Creates a file/blob input target.
    #[must_use]
    pub fn file_input(name: impl Into<String>) -> Self {
        Self::FileInput {
            name: name.into(),
            media_types: Vec::new(),
            max_bytes: None,
        }
    }

    /// Creates a workflow return-value output target.
    #[must_use]
    pub fn workflow_return(workflow: impl Into<String>) -> Self {
        Self::WorkflowReturn {
            workflow: workflow.into(),
        }
    }

    /// Creates a VBA procedure return-value output target.
    #[must_use]
    pub fn procedure_return(procedure: impl Into<String>) -> Self {
        Self::ProcedureReturn {
            procedure: procedure.into(),
        }
    }

    /// Creates a message-event output target.
    #[must_use]
    pub fn message_event(name: impl Into<String>) -> Self {
        Self::MessageEvent { name: name.into() }
    }

    /// Returns whether this target resolves to workbook cells/ranges.
    #[must_use]
    pub const fn is_workbook_target(&self) -> bool {
        matches!(
            self,
            Self::Cell { .. }
                | Self::Range { .. }
                | Self::DefinedName { .. }
                | Self::TableRegion { .. }
                | Self::Spill { .. }
        )
    }

    /// Returns whether this is a dynamic-array spill target.
    #[must_use]
    pub const fn is_spill(&self) -> bool {
        matches!(self, Self::Spill { .. })
    }

    /// Returns whether this target kind is valid for an input binding.
    #[must_use]
    pub const fn is_input_allowed(&self) -> bool {
        !matches!(
            self,
            Self::Spill { .. }
                | Self::WorkflowReturn { .. }
                | Self::ProcedureReturn { .. }
                | Self::MessageEvent { .. }
        )
    }

    /// Returns whether this target kind is valid for an output binding.
    #[must_use]
    pub const fn is_output_allowed(&self) -> bool {
        matches!(
            self,
            Self::Cell { .. }
                | Self::Range { .. }
                | Self::DefinedName { .. }
                | Self::TableRegion { .. }
                | Self::Spill { .. }
                | Self::WorkflowReturn { .. }
                | Self::ProcedureReturn { .. }
                | Self::MessageEvent { .. }
        )
    }

    /// Returns the stable target kind tag used in diagnostics.
    #[must_use]
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::Cell { .. } => "cell",
            Self::Range { .. } => "range",
            Self::DefinedName { .. } => "defined_name",
            Self::TableRegion { .. } => "table_region",
            Self::Spill { .. } => "spill",
            Self::WorkflowArgument { .. } => "workflow_argument",
            Self::ProcedureArgument { .. } => "procedure_argument",
            Self::PromptField { .. } => "prompt_field",
            Self::FormField { .. } => "form_field",
            Self::MessageResponse { .. } => "message_response",
            Self::HostInput { .. } => "host_input",
            Self::FileInput { .. } => "file_input",
            Self::WorkflowReturn { .. } => "workflow_return",
            Self::ProcedureReturn { .. } => "procedure_return",
            Self::MessageEvent { .. } => "message_event",
        }
    }
}

impl fmt::Display for BindingTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cell { sheet, cell } => write!(formatter, "{sheet}!{cell}"),
            Self::Range { sheet, range } => write!(formatter, "{sheet}!{range}"),
            Self::DefinedName { name, sheet } => match sheet {
                Some(sheet) => write!(formatter, "name {sheet}!{name}"),
                None => write!(formatter, "name {name}"),
            },
            Self::TableRegion { table, region } => write!(formatter, "table {table}[{region}]"),
            Self::Spill { sheet, anchor } => write!(formatter, "spill {sheet}!{anchor}"),
            Self::WorkflowArgument {
                workflow,
                parameter,
                position,
            } => match position {
                Some(index) => write!(
                    formatter,
                    "workflow {workflow} argument #{index} {parameter}"
                ),
                None => write!(formatter, "workflow {workflow} argument {parameter}"),
            },
            Self::ProcedureArgument {
                procedure,
                parameter,
                position,
            } => match position {
                Some(index) => write!(
                    formatter,
                    "procedure {procedure} argument #{index} {parameter}"
                ),
                None => write!(formatter, "procedure {procedure} argument {parameter}"),
            },
            Self::PromptField { name, .. } => write!(formatter, "prompt field {name}"),
            Self::FormField { form, field } => write!(formatter, "form {form} field {field}"),
            Self::MessageResponse { name, .. } => write!(formatter, "message response {name}"),
            Self::HostInput { name, capability } => match capability {
                Some(capability) => write!(formatter, "host input {name} ({capability})"),
                None => write!(formatter, "host input {name}"),
            },
            Self::FileInput { name, .. } => write!(formatter, "file input {name}"),
            Self::WorkflowReturn { workflow } => write!(formatter, "workflow {workflow} return"),
            Self::ProcedureReturn { procedure } => {
                write!(formatter, "procedure {procedure} return")
            }
            Self::MessageEvent { name } => write!(formatter, "message event {name}"),
        }
    }
}

/// Error resolving a [`BindingTarget`] against a workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetResolutionError {
    /// Sheet name does not exist in the workbook.
    UnknownSheet {
        /// Missing sheet name.
        sheet: String,
    },
    /// Sheet exists but is not a worksheet.
    NonWorksheetSheet {
        /// Sheet name.
        sheet: String,
        /// Sheet kind.
        kind: SheetKind,
    },
    /// Defined name was not found.
    UnknownDefinedName {
        /// Name text.
        name: String,
    },
    /// Defined name exists in multiple sheet scopes with no workbook-scoped
    /// match and no sheet context.
    AmbiguousDefinedName {
        /// Name text.
        name: String,
        /// Number of matching sheet-scoped names.
        count: usize,
    },
    /// Defined name did not refer to a simple sheet-qualified cell rectangle.
    InvalidDefinedNameTarget {
        /// Name text.
        name: String,
        /// Raw `refers_to` text.
        refers_to: String,
    },
    /// Table name was not found.
    UnknownTable {
        /// Missing table name.
        table: String,
    },
    /// Requested table region does not exist (for example totals row absent).
    InvalidTableRegion {
        /// Table name.
        table: String,
        /// Region selector.
        region: TableRegionKind,
        /// Reason.
        reason: String,
    },
    /// Target range is a whole-row/whole-column range or otherwise unbounded.
    UnboundedRange {
        /// Range text.
        range: String,
    },
    /// Address error while constructing the target.
    Address(AddressError),
    /// Target does not resolve to workbook cells (workflow/input/output kind).
    NonWorkbookTarget {
        /// Target kind tag.
        kind: &'static str,
    },
}

impl fmt::Display for TargetResolutionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSheet { sheet } => write!(formatter, "sheet {sheet:?} does not exist"),
            Self::NonWorksheetSheet { sheet, kind } => {
                write!(formatter, "sheet {sheet:?} is a {kind}, not a worksheet")
            }
            Self::UnknownDefinedName { name } => {
                write!(formatter, "defined name {name:?} does not exist")
            }
            Self::AmbiguousDefinedName { name, count } => write!(
                formatter,
                "defined name {name:?} is ambiguous across {count} sheet scopes"
            ),
            Self::InvalidDefinedNameTarget { name, refers_to } => write!(
                formatter,
                "defined name {name:?} refers to {refers_to:?}, which is not a cell rectangle"
            ),
            Self::UnknownTable { table } => write!(formatter, "table {table:?} does not exist"),
            Self::InvalidTableRegion {
                table,
                region,
                reason,
            } => write!(formatter, "table {table:?} region {region}: {reason}"),
            Self::UnboundedRange { range } => {
                write!(formatter, "range {range:?} is not a bounded cell rectangle")
            }
            Self::Address(error) => write!(formatter, "invalid address: {error}"),
            Self::NonWorkbookTarget { kind } => {
                write!(
                    formatter,
                    "target kind {kind} does not reference workbook cells"
                )
            }
        }
    }
}

impl std::error::Error for TargetResolutionError {}

/// A binding target resolved to concrete sheet id, range geometry, and
/// dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTarget {
    /// Owning sheet id.
    pub sheet_id: SheetId,
    /// Canonical sheet name.
    pub sheet_name: String,
    /// Resolved rectangular range (always `RangeRef::Cells`).
    pub range: RangeRef,
    /// Number of rows in the target rectangle.
    pub rows: u32,
    /// Number of columns in the target rectangle.
    pub cols: u32,
}

impl ResolvedTarget {
    /// Returns the number of cells covered by the target.
    #[must_use]
    pub fn cell_count(&self) -> u64 {
        u64::from(self.rows).saturating_mul(u64::from(self.cols))
    }

    /// Returns whether the target covers exactly one cell.
    #[must_use]
    pub fn is_single_cell(&self) -> bool {
        self.rows == 1 && self.cols == 1
    }

    /// Returns the top-left address.
    #[must_use]
    pub fn top_left(&self) -> CellAddr {
        self.range.top_left()
    }

    /// Returns the bottom-right address.
    #[must_use]
    pub fn bottom_right(&self) -> CellAddr {
        self.range.bottom_right()
    }

    /// Returns whether the target contains `addr`.
    #[must_use]
    pub fn contains(&self, addr: CellAddr) -> bool {
        self.range.contains(addr)
    }

    /// Returns whether two resolved targets overlap geometrically.
    #[must_use]
    pub fn overlaps(&self, other: &Self) -> bool {
        if self.sheet_id != other.sheet_id {
            return false;
        }
        let a_top = self.top_left();
        let a_bottom = self.bottom_right();
        let b_top = other.top_left();
        let b_bottom = other.bottom_right();
        a_top.row() <= b_bottom.row()
            && b_top.row() <= a_bottom.row()
            && a_top.col() <= b_bottom.col()
            && b_top.col() <= a_bottom.col()
    }
}

fn resolve_defined_name_target(
    workbook: &Workbook,
    name: &str,
    sheet: Option<&str>,
) -> Result<ResolvedTarget, TargetResolutionError> {
    let folded = name.to_lowercase();
    let mut chosen = None;
    if let Some(sheet_name) = sheet {
        let sheet_obj = workbook.sheet_by_name(sheet_name).ok_or_else(|| {
            TargetResolutionError::UnknownSheet {
                sheet: sheet_name.to_owned(),
            }
        })?;
        if sheet_obj.kind() != SheetKind::Worksheet {
            return Err(TargetResolutionError::NonWorksheetSheet {
                sheet: sheet_obj.name().as_str().to_owned(),
                kind: sheet_obj.kind(),
            });
        }
        if let Some(found) =
            workbook.defined_name(&DefinedNameScope::Sheet(sheet_obj.id().clone()), name)
        {
            chosen = Some(found);
        }
    }
    if chosen.is_none() {
        if let Some(found) = workbook.defined_name(&DefinedNameScope::Workbook, name) {
            chosen = Some(found);
        } else if sheet.is_none() {
            let scoped: Vec<_> = workbook
                .defined_names()
                .iter()
                .filter(|defined| {
                    defined.scope().sheet_id().is_some() && defined.name().to_lowercase() == folded
                })
                .collect();
            match scoped.as_slice() {
                [] => {}
                [only] => chosen = Some(*only),
                many => {
                    return Err(TargetResolutionError::AmbiguousDefinedName {
                        name: name.to_owned(),
                        count: many.len(),
                    });
                }
            }
        }
    }
    let Some(defined) = chosen else {
        return Err(TargetResolutionError::UnknownDefinedName {
            name: name.to_owned(),
        });
    };
    let refers_to = defined.refers_to().trim();
    let body = refers_to.strip_prefix('=').unwrap_or(refers_to).trim();
    let invalid = || TargetResolutionError::InvalidDefinedNameTarget {
        name: defined.name().to_owned(),
        refers_to: defined.refers_to().to_owned(),
    };
    let (target_sheet_name, range) = if body.contains('!') {
        let qualified = QualifiedRangeRef::parse(body).map_err(|_| invalid())?;
        let qualifier = qualified.sheet();
        if qualifier.is_3d() {
            return Err(invalid());
        }
        let SheetQualifier::Single(sheet_name) = qualifier else {
            return Err(invalid());
        };
        (sheet_name.as_str().to_owned(), qualified.range())
    } else {
        let range = RangeRef::parse_a1(body).map_err(|_| invalid())?;
        let context_sheet = match defined.scope() {
            DefinedNameScope::Sheet(sheet_id) => workbook
                .sheet(sheet_id)
                .ok_or_else(|| TargetResolutionError::UnknownSheet {
                    sheet: sheet_id.to_string().to_owned(),
                })?
                .name()
                .as_str()
                .to_owned(),
            DefinedNameScope::Workbook => {
                if let Some(sheet_name) = sheet {
                    sheet_name.to_owned()
                } else if let Some(sheet_obj) = workbook.sheets().first() {
                    sheet_obj.name().as_str().to_owned()
                } else {
                    return Err(invalid());
                }
            }
        };
        (context_sheet, range)
    };
    if range.is_whole_columns() || range.is_whole_rows() {
        return Err(TargetResolutionError::UnboundedRange {
            range: range.to_string(),
        });
    }
    let sheet_obj =
        workbook
            .sheet_by_name(&target_sheet_name)
            .ok_or(TargetResolutionError::UnknownSheet {
                sheet: target_sheet_name,
            })?;
    if sheet_obj.kind() != SheetKind::Worksheet {
        return Err(TargetResolutionError::NonWorksheetSheet {
            sheet: sheet_obj.name().as_str().to_owned(),
            kind: sheet_obj.kind(),
        });
    }
    let range = RangeRef::from_addrs(range.top_left(), range.bottom_right())
        .map_err(TargetResolutionError::Address)?;
    Ok(ResolvedTarget {
        sheet_id: sheet_obj.id().clone(),
        sheet_name: sheet_obj.name().as_str().to_owned(),
        range,
        rows: range.row_count(),
        cols: range.col_count(),
    })
}

fn resolve_table_region(
    workbook: &Workbook,
    table_name: &str,
    region: TableRegionKind,
) -> Result<ResolvedTarget, TargetResolutionError> {
    let table =
        workbook
            .table_by_name(table_name)
            .ok_or_else(|| TargetResolutionError::UnknownTable {
                table: table_name.to_owned(),
            })?;
    let RangeRef::Cells { start, end } = table.reference() else {
        return Err(TargetResolutionError::InvalidTableRegion {
            table: table.name().to_owned(),
            region,
            reason: "table reference is not a cell rectangle".to_owned(),
        });
    };
    let top = start.addr().row();
    let bottom = end.addr().row();
    let left = start.addr().col();
    let right = end.addr().col();
    let (row_start, row_end) = match region {
        TableRegionKind::All => (top, bottom),
        TableRegionKind::Data => {
            let start_row = top.checked_add(table.header_row_count()).ok_or_else(|| {
                TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "row range overflow".to_owned(),
                }
            })?;
            let end_row = bottom
                .checked_sub(table.totals_row_count())
                .ok_or_else(|| TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "row range underflow".to_owned(),
                })?;
            if start_row > end_row {
                return Err(TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "table has no data rows".to_owned(),
                });
            }
            (start_row, end_row)
        }
        TableRegionKind::Headers => {
            if !table.has_header_row() {
                return Err(TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "table has no header row".to_owned(),
                });
            }
            (top, top)
        }
        TableRegionKind::Totals => {
            if !table.has_totals_row() {
                return Err(TargetResolutionError::InvalidTableRegion {
                    table: table.name().to_owned(),
                    region,
                    reason: "table has no totals row".to_owned(),
                });
            }
            (bottom, bottom)
        }
    };
    let top_left = CellAddr::new(row_start, left).map_err(TargetResolutionError::Address)?;
    let bottom_right = CellAddr::new(row_end, right).map_err(TargetResolutionError::Address)?;
    let range =
        RangeRef::from_addrs(top_left, bottom_right).map_err(TargetResolutionError::Address)?;
    let sheet_obj =
        workbook
            .sheet(table.sheet())
            .ok_or_else(|| TargetResolutionError::UnknownSheet {
                sheet: table.sheet().to_string().to_owned(),
            })?;
    Ok(ResolvedTarget {
        sheet_id: sheet_obj.id().clone(),
        sheet_name: sheet_obj.name().as_str().to_owned(),
        range,
        rows: range.row_count(),
        cols: range.col_count(),
    })
}

/// Resolves a binding target against a workbook.
///
/// # Errors
///
/// Returns [`TargetResolutionError`] when the sheet/name/table is missing or
/// ambiguous, the target is not a worksheet cell rectangle, or the range is
/// unbounded.
pub fn resolve_target(
    workbook: &Workbook,
    target: &BindingTarget,
) -> Result<ResolvedTarget, TargetResolutionError> {
    match target {
        BindingTarget::Cell { sheet, cell } => {
            let sheet_obj = workbook.sheet_by_name(sheet).ok_or_else(|| {
                TargetResolutionError::UnknownSheet {
                    sheet: sheet.clone(),
                }
            })?;
            if sheet_obj.kind() != SheetKind::Worksheet {
                return Err(TargetResolutionError::NonWorksheetSheet {
                    sheet: sheet_obj.name().as_str().to_owned(),
                    kind: sheet_obj.kind(),
                });
            }
            Ok(ResolvedTarget {
                sheet_id: sheet_obj.id().clone(),
                sheet_name: sheet_obj.name().as_str().to_owned(),
                range: RangeRef::single(teburu_core::address::CellRef::new(*cell)),
                rows: 1,
                cols: 1,
            })
        }
        BindingTarget::Range { sheet, range } => {
            if range.is_whole_columns() || range.is_whole_rows() {
                return Err(TargetResolutionError::UnboundedRange {
                    range: range.to_string(),
                });
            }
            let sheet_obj = workbook.sheet_by_name(sheet).ok_or_else(|| {
                TargetResolutionError::UnknownSheet {
                    sheet: sheet.clone(),
                }
            })?;
            if sheet_obj.kind() != SheetKind::Worksheet {
                return Err(TargetResolutionError::NonWorksheetSheet {
                    sheet: sheet_obj.name().as_str().to_owned(),
                    kind: sheet_obj.kind(),
                });
            }
            let normalized = RangeRef::from_addrs(range.top_left(), range.bottom_right())
                .map_err(TargetResolutionError::Address)?;
            Ok(ResolvedTarget {
                sheet_id: sheet_obj.id().clone(),
                sheet_name: sheet_obj.name().as_str().to_owned(),
                range: normalized,
                rows: normalized.row_count(),
                cols: normalized.col_count(),
            })
        }
        BindingTarget::DefinedName { name, sheet } => {
            resolve_defined_name_target(workbook, name, sheet.as_deref())
        }
        BindingTarget::TableRegion { table, region } => {
            resolve_table_region(workbook, table, *region)
        }
        BindingTarget::Spill { sheet, anchor } => {
            let sheet_obj = workbook.sheet_by_name(sheet).ok_or_else(|| {
                TargetResolutionError::UnknownSheet {
                    sheet: sheet.clone(),
                }
            })?;
            if sheet_obj.kind() != SheetKind::Worksheet {
                return Err(TargetResolutionError::NonWorksheetSheet {
                    sheet: sheet_obj.name().as_str().to_owned(),
                    kind: sheet_obj.kind(),
                });
            }
            Ok(ResolvedTarget {
                sheet_id: sheet_obj.id().clone(),
                sheet_name: sheet_obj.name().as_str().to_owned(),
                range: RangeRef::single(teburu_core::address::CellRef::new(*anchor)),
                rows: 1,
                cols: 1,
            })
        }
        other => Err(TargetResolutionError::NonWorkbookTarget {
            kind: other.kind_str(),
        }),
    }
}
