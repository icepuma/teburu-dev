use super::{
    AutoFilterInfo, BTreeMap, BorderFormat, CellAddr, CellSnapshot, CellValue, ChartInfo,
    CommentInfo, ConditionalFormatRule, FontFormat, HostError, InteriorFormat, NameInfo,
    ObjectEffect, ProtectionFlag, RangeRef, ShapeInfo, SheetId, SheetProtection, SortKeySpec,
    TableInfo, ValidationRule, WindowInfo, WorkbookDocument, WorkbookProtection, fmt,
};

/// Maximum cells read or written through the object bridge in one operation.
pub const MAX_BRIDGE_RANGE_CELLS: u64 = 500_000;

/// Workbook host bridge consumed by the VBA object model and event dispatcher.
///
/// Implementations own all workbook state; the interpreter itself never edits
/// `vbaProject.bin` or anything outside this trait. `clone_box` provides the
/// deterministic snapshot used by resumable execution replay.
pub trait WorkbookHost: fmt::Debug {
    /// Deep-clones the bridge state for snapshot/replay.
    fn clone_box(&self) -> Box<dyn WorkbookHost>;
    /// Explicit opt-in for local edits. Persistent hosts must leave this disabled.
    fn local_edits(&mut self) -> Option<&mut super::MemoryWorkbook> {
        None
    }
    /// Base workbook and staged presentation for an explicit file export.
    fn presentation(&self) -> Option<(&dyn WorkbookHost, &super::MemoryWorkbook)> {
        None
    }
    /// Workbook display name.
    fn workbook_name(&self) -> String;
    /// Worksheet names in tab order.
    fn sheet_names(&self) -> Vec<String>;
    /// Visibility string: `visible`, `hidden`, or `very_hidden`.
    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        let _ = sheet;
        Ok("visible".to_string())
    }
    /// Active worksheet name.
    fn active_sheet(&self) -> String;
    /// Sets the active worksheet.
    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError>;
    /// Returns visibility for a cell. Hosts with no hidden cells can return true.
    fn cell_visible(&self, _sheet: &str, _addr: CellAddr) -> Result<bool, HostError> {
        Err(HostError::Unrepresentable(
            "Cell visibility unavailable".into(),
        ))
    }
    /// Ranges with validation or conditional formatting, optionally matching
    /// the rule at the active cell.
    fn rule_ranges(
        &self,
        _sheet: &str,
        _validation: bool,
        _same: bool,
    ) -> Result<Vec<RangeRef>, HostError> {
        Err(HostError::Unrepresentable(
            "Rule selection unavailable".into(),
        ))
    }
    /// Replace the rows hidden by an in-place advanced filter.
    fn filter_rows(&mut self, _sheet: &str, _rows: &[u32]) -> Result<(), HostError> {
        Err(HostError::Unrepresentable(
            "Advanced row filtering unavailable".into(),
        ))
    }
    /// Reads one cell.
    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError>;
    /// Reads a rectangular range as row-major values.
    fn range_values(&self, sheet: &str, range: RangeRef) -> Result<Vec<Vec<CellValue>>, HostError> {
        let cells = range.cell_count();
        if cells > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells,
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let mut rows = Vec::new();
        for row in range.top_left().row()..=range.bottom_right().row() {
            let mut values = Vec::new();
            for col in range.top_left().col()..=range.bottom_right().col() {
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                values.push(
                    self.cell(sheet, addr)?
                        .map_or(CellValue::Empty, |cell| cell.value),
                );
            }
            rows.push(values);
        }
        Ok(rows)
    }
    /// Reads a rectangular range as row-major formula text (or `None`).
    fn range_formulas(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Vec<Vec<Option<String>>>, HostError> {
        let cells = range.cell_count();
        if cells > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells,
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let mut rows = Vec::new();
        for row in range.top_left().row()..=range.bottom_right().row() {
            let mut values = Vec::new();
            for col in range.top_left().col()..=range.bottom_right().col() {
                let addr = CellAddr::new(row, col)
                    .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                values.push(self.cell(sheet, addr)?.and_then(|cell| cell.formula));
            }
            rows.push(values);
        }
        Ok(rows)
    }
    /// Applies a set of replacement cells in one operation.
    ///
    /// # Errors
    /// Hosts must reject the entire batch if any edit is unavailable.
    fn apply_replacements(
        &mut self,
        _sheet: &str,
        _changes: Vec<(CellAddr, CellSnapshot)>,
    ) -> Result<(), HostError> {
        Err(HostError::Unrepresentable(
            "Atomic replacement unavailable".into(),
        ))
    }
    /// Writes values starting at `start` (row-major matrix).
    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError>;
    /// Writes formulas starting at `start` (row-major matrix; entries empty
    /// mean clear).
    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError>;
    /// Clears cells (values/formulas; `clear_formats` reserved for hosts that
    /// model formatting metadata).
    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError>;
    /// Defined names.
    fn names(&self) -> Vec<NameInfo> {
        Vec::new()
    }
    /// Adds a workbook-scoped defined name.
    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        let _ = (name, refers_to);
        Err(HostError::Unsupported(
            "defined-name mutation is not supported by this bridge".to_string(),
        ))
    }
    /// Deletes a workbook-scoped defined name.
    fn delete_name(&mut self, name: &str) -> Result<(), HostError> {
        let _ = name;
        Err(HostError::Unsupported(
            "defined-name deletion is not supported by this bridge".to_string(),
        ))
    }
    /// Deletes exactly one name. Hosts without local names must reject local deletion.
    fn delete_name_full(&mut self, name: &str, scope: Option<&str>) -> Result<(), HostError> {
        if scope.is_some() {
            return Err(HostError::Unrepresentable(
                "Cannot delete worksheet names".into(),
            ));
        }
        self.delete_name(name)
    }
    /// Tables in the workbook.
    fn tables(&self) -> Vec<TableInfo> {
        Vec::new()
    }
    /// Evaluates an Excel expression (`Evaluate` hook).
    fn evaluate(&mut self, expression: &str) -> Result<CellValue, HostError> {
        let _ = expression;
        Err(HostError::Unsupported(
            "Evaluate requires a calculation bridge".to_string(),
        ))
    }
    /// Calls a worksheet function (`WorksheetFunction.*` hook).
    fn worksheet_function(
        &mut self,
        name: &str,
        args: &[CellValue],
    ) -> Result<CellValue, HostError> {
        let _ = (name, args);
        Err(HostError::Unsupported(
            "worksheet-function bridge is not configured".to_string(),
        ))
    }
    /// Requests recalculation; returns the recalculation revision/generation.
    fn recalculate(&mut self) -> Result<u64, HostError> {
        Ok(self.revision())
    }
    /// Monotonic edit revision.
    fn revision(&self) -> u64;
    /// Whether events are enabled (Application.EnableEvents).
    fn enable_events(&self) -> bool {
        true
    }
    /// Sets events enabled.
    fn set_enable_events(&mut self, enabled: bool) {
        let _ = enabled;
    }
    /// Calculation mode (`automatic`, `manual`, `automatic_except_tables`).
    fn calculation_mode(&self) -> String {
        "automatic".to_string()
    }
    /// Sets the calculation mode.
    fn set_calculation_mode(&mut self, mode: &str) -> Result<(), HostError> {
        let _ = mode;
        Err(HostError::Unsupported(
            "calculation mode mutation is not supported by this bridge".to_string(),
        ))
    }
    /// Used-range bounds for `End`/`CurrentRegion` optimization (inclusive).
    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        let _ = sheet;
        Ok(None)
    }
    /// Deterministic in-memory effect log for mutations handled by this host.
    fn effects(&self) -> Vec<ObjectEffect> {
        Vec::new()
    }
    /// Returns the merged rectangle containing this cell, if any.
    fn merged_area(&self, _sheet: &str, _addr: CellAddr) -> Result<Option<RangeRef>, HostError> {
        Err(HostError::Unrepresentable(
            "Merged areas are unavailable on this host".into(),
        ))
    }
    /// Merge as a block (Some(false)), merge each row (Some(true)), or unmerge (None).
    fn set_merge(
        &mut self,
        _sheet: &str,
        _range: RangeRef,
        _across: Option<bool>,
    ) -> Result<(), HostError> {
        Err(HostError::Unrepresentable(
            "Merged areas are unavailable on this host".into(),
        ))
    }
    /// Reads a cell protection flag. A mixed range returns None.
    fn protection_flag(
        &self,
        _sheet: &str,
        _range: RangeRef,
        _flag: ProtectionFlag,
    ) -> Result<Option<bool>, HostError> {
        Err(HostError::Unrepresentable(
            "Cell protection is unavailable on this host".into(),
        ))
    }
    /// Sets a protection flag without changing the worksheet protection mode.
    fn set_protection_flag(
        &mut self,
        _sheet: &str,
        _range: RangeRef,
        _flag: ProtectionFlag,
        _value: bool,
    ) -> Result<(), HostError> {
        Err(HostError::Unrepresentable(
            "Cell protection is unavailable on this host".into(),
        ))
    }

    /// Reads interior formatting (top-left cell for multi-cell ranges).
    fn interior(&self, sheet: &str, range: RangeRef) -> Result<InteriorFormat, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "interior formatting is not persisted by this host".to_string(),
        ))
    }
    /// Applies interior formatting to a range.
    fn set_interior(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &InteriorFormat,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, format);
        Err(HostError::Unrepresentable(
            "interior formatting is not persisted by this host".to_string(),
        ))
    }
    /// Reads font formatting (top-left cell for multi-cell ranges).
    fn font(&self, sheet: &str, range: RangeRef) -> Result<FontFormat, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "font formatting is not persisted by this host".to_string(),
        ))
    }
    /// Applies font formatting to a range.
    fn set_font(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &FontFormat,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, format);
        Err(HostError::Unrepresentable(
            "font formatting is not persisted by this host".to_string(),
        ))
    }
    /// Reads border formatting for an edge (top-left cell for ranges).
    fn border(&self, sheet: &str, range: RangeRef, edge: i32) -> Result<BorderFormat, HostError> {
        let _ = (sheet, range, edge);
        Err(HostError::Unrepresentable(
            "border formatting is not persisted by this host".to_string(),
        ))
    }
    /// Applies border formatting for an edge to a range.
    fn set_border(
        &mut self,
        sheet: &str,
        range: RangeRef,
        edge: i32,
        format: &BorderFormat,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, edge, format);
        Err(HostError::Unrepresentable(
            "border formatting is not persisted by this host".to_string(),
        ))
    }
    /// Reads a number format (top-left cell for ranges).
    fn number_format(&self, sheet: &str, range: RangeRef) -> Result<String, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "number formats are not persisted by this host".to_string(),
        ))
    }
    /// Applies a number format to a range.
    fn set_number_format(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &str,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, format);
        Err(HostError::Unrepresentable(
            "number formats are not persisted by this host".to_string(),
        ))
    }
    /// Reads the validation rule for a range.
    fn validation(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Option<ValidationRule>, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "validation rules are not persisted by this host".to_string(),
        ))
    }
    /// Sets/replaces the validation rule for a range.
    fn set_validation(
        &mut self,
        sheet: &str,
        range: RangeRef,
        rule: &ValidationRule,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, rule);
        Err(HostError::Unrepresentable(
            "validation rules are not persisted by this host".to_string(),
        ))
    }
    /// Deletes validation for a range.
    fn delete_validation(&mut self, sheet: &str, range: RangeRef) -> Result<(), HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "validation rules are not persisted by this host".to_string(),
        ))
    }
    /// Reads conditional-formatting rules for a range.
    fn format_conditions(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Vec<ConditionalFormatRule>, HostError> {
        let _ = (sheet, range);
        Err(HostError::Unrepresentable(
            "conditional formatting is not persisted by this host".to_string(),
        ))
    }
    /// Replaces conditional-formatting rules for a range.
    fn set_format_conditions(
        &mut self,
        sheet: &str,
        range: RangeRef,
        rules: &[ConditionalFormatRule],
    ) -> Result<(), HostError> {
        let _ = (sheet, range, rules);
        Err(HostError::Unrepresentable(
            "conditional formatting is not persisted by this host".to_string(),
        ))
    }
    /// Lists cells with notes in row-major order.
    ///
    /// # Errors
    /// Returns an error when the host cannot enumerate notes.
    fn comment_cells(&self, _sheet: &str) -> Result<Vec<CellAddr>, HostError> {
        Err(HostError::Unrepresentable(
            "Comment enumeration is unavailable".into(),
        ))
    }
    /// Reads a comment/note at a cell.
    fn comment(&self, sheet: &str, addr: CellAddr) -> Result<Option<CommentInfo>, HostError> {
        let _ = (sheet, addr);
        Err(HostError::Unrepresentable(
            "comments/notes are not persisted by this host".to_string(),
        ))
    }
    /// Returns the shape name for a cell note, if present.
    fn comment_shape_name(
        &self,
        _sheet: &str,
        _addr: CellAddr,
    ) -> Result<Option<String>, HostError> {
        Err(HostError::Unrepresentable(
            "Comment shapes are unavailable on this host".into(),
        ))
    }
    /// Sets or replaces a comment/note at a cell.
    fn set_comment(
        &mut self,
        sheet: &str,
        addr: CellAddr,
        comment: &CommentInfo,
    ) -> Result<(), HostError> {
        let _ = (sheet, addr, comment);
        Err(HostError::Unrepresentable(
            "comments/notes are not persisted by this host".to_string(),
        ))
    }
    /// Deletes a comment/note at a cell.
    fn delete_comment(&mut self, sheet: &str, addr: CellAddr) -> Result<(), HostError> {
        let _ = (sheet, addr);
        Err(HostError::Unrepresentable(
            "comments/notes are not persisted by this host".to_string(),
        ))
    }
    /// Reads worksheet protection metadata.
    fn sheet_protection(&self, sheet: &str) -> Result<SheetProtection, HostError> {
        let _ = sheet;
        Err(HostError::Unrepresentable(
            "worksheet protection is not persisted by this host".to_string(),
        ))
    }
    /// Sets worksheet protection metadata.
    fn set_sheet_protection(
        &mut self,
        sheet: &str,
        protection: &SheetProtection,
    ) -> Result<(), HostError> {
        let _ = (sheet, protection);
        Err(HostError::Unrepresentable(
            "worksheet protection is not persisted by this host".to_string(),
        ))
    }
    /// Reads workbook protection metadata.
    fn workbook_protection(&self) -> Result<WorkbookProtection, HostError> {
        Err(HostError::Unrepresentable(
            "workbook protection is not persisted by this host".to_string(),
        ))
    }
    /// Sets workbook protection metadata.
    fn set_workbook_protection(
        &mut self,
        protection: &WorkbookProtection,
    ) -> Result<(), HostError> {
        let _ = protection;
        Err(HostError::Unrepresentable(
            "workbook protection is not persisted by this host".to_string(),
        ))
    }
    /// Reads built-in document properties.
    fn document_properties(&self) -> Result<BTreeMap<String, String>, HostError> {
        Err(HostError::Unrepresentable(
            "workbook document properties are not persisted by this host".to_string(),
        ))
    }
    /// Sets one built-in document property.
    fn set_document_property(&mut self, name: &str, value: &str) -> Result<(), HostError> {
        let _ = (name, value);
        Err(HostError::Unrepresentable(
            "workbook document properties are not persisted by this host".to_string(),
        ))
    }
    /// Sets worksheet visibility (`visible`, `hidden`, `very_hidden`).
    fn set_sheet_visibility(&mut self, sheet: &str, visibility: &str) -> Result<(), HostError> {
        let _ = (sheet, visibility);
        Err(HostError::Unrepresentable(
            "worksheet visibility mutation is not persisted by this host".to_string(),
        ))
    }
    /// Reads worksheet tab color (`None` = default).
    fn sheet_tab_color(&self, sheet: &str) -> Result<Option<i32>, HostError> {
        let _ = sheet;
        Err(HostError::Unrepresentable(
            "worksheet tab colors are not persisted by this host".to_string(),
        ))
    }
    /// Sets worksheet tab color (`None` clears).
    fn set_sheet_tab_color(&mut self, sheet: &str, color: Option<i32>) -> Result<(), HostError> {
        let _ = (sheet, color);
        Err(HostError::Unrepresentable(
            "worksheet tab colors are not persisted by this host".to_string(),
        ))
    }
    /// Reads worksheet right-to-left display flag.
    fn sheet_right_to_left(&self, sheet: &str) -> Result<bool, HostError> {
        let _ = sheet;
        Err(HostError::Unrepresentable(
            "worksheet view flags are not persisted by this host".to_string(),
        ))
    }
    /// Sets worksheet right-to-left display flag.
    fn set_sheet_right_to_left(&mut self, sheet: &str, flag: bool) -> Result<(), HostError> {
        let _ = (sheet, flag);
        Err(HostError::Unrepresentable(
            "worksheet view flags are not persisted by this host".to_string(),
        ))
    }
    /// Reads workbook windows metadata.
    fn windows(&self) -> Result<Vec<WindowInfo>, HostError> {
        Err(HostError::Unrepresentable(
            "window metadata is not persisted by this host".to_string(),
        ))
    }
    /// Updates a window metadata record.
    fn set_window(&mut self, index: usize, window: &WindowInfo) -> Result<(), HostError> {
        let _ = (index, window);
        Err(HostError::Unrepresentable(
            "window metadata is not persisted by this host".to_string(),
        ))
    }
    /// Combine top-level shapes and return the name of the group.
    fn group_shapes(&mut self, _sheet: &str, _names: &[String]) -> Result<String, HostError> {
        Err(HostError::Unrepresentable(
            "Shape grouping unavailable".into(),
        ))
    }
    /// Return the group members in drawing order and optionally ungroup them.
    fn group_items(
        &mut self,
        _sheet: &str,
        _name: &str,
        _ungroup: bool,
    ) -> Result<Vec<String>, HostError> {
        Err(HostError::Unrepresentable(
            "Shape grouping unavailable".into(),
        ))
    }
    /// Reads shape/drawing metadata for a sheet.
    fn shapes(&self, sheet: &str) -> Result<Vec<ShapeInfo>, HostError> {
        let _ = sheet;
        Err(HostError::Unrepresentable(
            "shape metadata is not persisted by this host".to_string(),
        ))
    }
    /// Reads one shape. Hosts can avoid copying the entire drawing collection.
    fn shape(&self, sheet: &str, name: &str) -> Result<Option<ShapeInfo>, HostError> {
        Ok(self
            .shapes(sheet)?
            .into_iter()
            .find(|shape| shape.name.eq_ignore_ascii_case(name)))
    }
    /// Adds a shape metadata record.
    fn add_shape(&mut self, sheet: &str, shape: &ShapeInfo) -> Result<(), HostError> {
        let _ = (sheet, shape);
        Err(HostError::Unrepresentable(
            "shape metadata is not persisted by this host".to_string(),
        ))
    }
    /// Updates a shape metadata record by name.
    fn update_shape(&mut self, sheet: &str, shape: &ShapeInfo) -> Result<(), HostError> {
        let _ = (sheet, shape);
        Err(HostError::Unrepresentable(
            "shape metadata is not persisted by this host".to_string(),
        ))
    }
    /// Deletes a shape metadata record by name.
    fn delete_shape(&mut self, sheet: &str, name: &str) -> Result<(), HostError> {
        let _ = (sheet, name);
        Err(HostError::Unrepresentable(
            "shape metadata is not persisted by this host".to_string(),
        ))
    }
    /// Reads chart metadata for a sheet.
    fn charts(&self, sheet: &str) -> Result<Vec<ChartInfo>, HostError> {
        let _ = sheet;
        Err(HostError::Unrepresentable(
            "chart metadata is not persisted by this host".to_string(),
        ))
    }
    /// Adds a chart metadata record.
    fn add_chart(&mut self, sheet: &str, chart: &ChartInfo) -> Result<(), HostError> {
        let _ = (sheet, chart);
        Err(HostError::Unrepresentable(
            "chart metadata is not persisted by this host".to_string(),
        ))
    }
    /// Updates a chart metadata record by name.
    fn update_chart(&mut self, sheet: &str, chart: &ChartInfo) -> Result<(), HostError> {
        let _ = (sheet, chart);
        Err(HostError::Unrepresentable(
            "chart metadata is not persisted by this host".to_string(),
        ))
    }
    /// Deletes a chart metadata record by name.
    fn delete_chart(&mut self, sheet: &str, name: &str) -> Result<(), HostError> {
        let _ = (sheet, name);
        Err(HostError::Unrepresentable(
            "chart metadata is not persisted by this host".to_string(),
        ))
    }
    /// Reads the AutoFilter state for a sheet.
    fn auto_filter(&self, sheet: &str) -> Result<Option<AutoFilterInfo>, HostError> {
        let _ = sheet;
        Err(HostError::Unrepresentable(
            "AutoFilter metadata is not persisted by this host".to_string(),
        ))
    }
    /// Sets or clears the AutoFilter state for a sheet.
    fn set_auto_filter(
        &mut self,
        sheet: &str,
        filter: Option<&AutoFilterInfo>,
    ) -> Result<(), HostError> {
        let _ = (sheet, filter);
        Err(HostError::Unrepresentable(
            "AutoFilter metadata is not persisted by this host".to_string(),
        ))
    }
    /// Sorts a range in place using deterministic keys.
    fn sort_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        keys: &[SortKeySpec],
        has_header: bool,
    ) -> Result<(), HostError> {
        let _ = (sheet, range, keys, has_header);
        Err(HostError::Unrepresentable(
            "range sorting is not persisted by this host".to_string(),
        ))
    }
    /// Adds a table metadata record.
    fn add_table(
        &mut self,
        sheet: &str,
        name: &str,
        range: RangeRef,
        has_header: bool,
    ) -> Result<TableInfo, HostError> {
        let _ = (sheet, name, range, has_header);
        Err(HostError::Unrepresentable(
            "table creation is not persisted by this host".to_string(),
        ))
    }
    /// Updates table metadata by name.
    fn update_table(&mut self, table: &TableInfo) -> Result<(), HostError> {
        let _ = table;
        Err(HostError::Unrepresentable(
            "table mutation is not persisted by this host".to_string(),
        ))
    }
    /// Renames a table metadata record.
    fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<(), HostError> {
        let _ = (old_name, new_name);
        Err(HostError::Unrepresentable(
            "table rename is not persisted by this host".to_string(),
        ))
    }
    /// Deletes a table by name.
    fn delete_table(&mut self, name: &str) -> Result<(), HostError> {
        let _ = name;
        Err(HostError::Unrepresentable(
            "table deletion is not persisted by this host".to_string(),
        ))
    }
    /// Adds/updates a defined name with optional sheet scope and hidden flag.
    fn define_name_full(
        &mut self,
        name: &str,
        refers_to: &str,
        scope_sheet: Option<&str>,
        hidden: bool,
    ) -> Result<(), HostError> {
        if scope_sheet.is_none() && !hidden {
            self.define_name(name, refers_to)
        } else {
            let _ = (name, refers_to, scope_sheet, hidden);
            Err(HostError::Unrepresentable(
                "scoped/hidden defined names are not persisted by this host".to_string(),
            ))
        }
    }

    /// Transaction checkpoint hook (host/calc integration).
    fn checkpoint(&self) -> Result<u64, HostError> {
        Ok(self.revision())
    }
    /// Rollback hint to a checkpoint (host/calc integration). Default is
    /// unsupported.
    fn rollback(&mut self, checkpoint: u64) -> Result<(), HostError> {
        let _ = checkpoint;
        Err(HostError::Unsupported(
            "rollback is not supported by this bridge".to_string(),
        ))
    }
    /// Returns a snapshot of the host's backing document when this bridge is
    /// document-backed. Hosts without a lossless document return `None`.
    ///
    /// Used by the runtime/facade integration to commit macro cell edits
    /// through the normal lossless document path.
    fn document_snapshot(&self) -> Option<WorkbookDocument> {
        None
    }
    /// Reloads the host's backing document from a committed snapshot,
    /// discarding uncommitted working edits. Default is unsupported.
    fn reload_document(&mut self, document: WorkbookDocument) -> Result<(), HostError> {
        let _ = document;
        Err(HostError::Unsupported(
            "reloading a document snapshot is not supported by this bridge".to_string(),
        ))
    }
    /// Replaces runtime input overlays visible to macro reads/recalculation.
    /// Hosts without a calculation bridge ignore this hint.
    fn set_overlays(
        &mut self,
        overlays: std::collections::BTreeMap<(SheetId, CellAddr), teburu_calc::Value>,
    ) {
        let _ = overlays;
    }
    /// Installs runtime-evaluated cell values (formula results/spills) visible
    /// to macro reads before the host performs its own recalculation.
    /// Hosts without a calculation bridge ignore this hint.
    fn set_cached_values(
        &mut self,
        values: std::collections::BTreeMap<(SheetId, CellAddr), CellValue>,
    ) {
        let _ = values;
    }
}

impl WindowInfo {
    pub(super) fn coords_ok(&self) -> bool {
        self.scroll_row >= 1 && self.scroll_column >= 1
    }
}

impl NameInfo {
    pub(super) fn matches(&self, name: &str, scope: Option<&str>) -> bool {
        self.name.eq_ignore_ascii_case(name)
            && match (self.scope_sheet.as_deref(), scope) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                (None, None) => true,
                _ => false,
            }
    }
}
