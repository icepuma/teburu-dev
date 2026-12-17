//! Opt-in presentation transaction. Keep the original hosts fail-closed.
//! Export the staged features and cell changes together through the facade.
use super::{
    AutoFilterInfo, BTreeMap, BorderFormat, CellAddr, CellSnapshot, CellValue, ChartInfo,
    CommentInfo, ConditionalFormatRule, CoreWorkbookHost, DocumentWorkbookHost, FontFormat,
    HostError, InteriorFormat, MemoryWorkbook, NameInfo, ObjectEffect, ProtectionFlag, RangeRef,
    ShapeInfo, SheetProtection, SortKeySpec, TableInfo, ValidationRule, WindowInfo, WorkbookHost,
    WorkbookProtection,
};

/// An isolated staging area for native file export. The base host owns cell
/// values and formulas. No file is written until the caller requests export.
#[derive(Debug)]
pub struct PresentationHost {
    base: Box<dyn WorkbookHost>,
    staged: MemoryWorkbook,
}

impl DocumentWorkbookHost {
    /// Start a presentation transaction.
    ///
    /// # Errors
    /// Returns an error if document edits are blocked.
    pub fn stage_presentation(self) -> Result<PresentationHost, HostError> {
        if self.document().edits_blocked() {
            return Err(HostError::EditBlocked("protected document".into()));
        }
        Ok(PresentationHost::new(Box::new(self)))
    }
}

impl CoreWorkbookHost {
    /// Start a presentation transaction on the core model.
    #[must_use]
    pub fn stage_presentation(self) -> PresentationHost {
        PresentationHost::new(Box::new(self))
    }
}

impl PresentationHost {
    fn new(base: Box<dyn WorkbookHost>) -> Self {
        let staged = MemoryWorkbook::metadata_for(base.as_ref());
        Self { base, staged }
    }

    fn load_range(&mut self, sheet: &str, range: RangeRef) -> Result<(), HostError> {
        let values = self.base.range_values(sheet, range)?;
        self.staged
            .set_range_values(sheet, range.top_left(), &values)
    }
}

impl WorkbookHost for PresentationHost {
    fn presentation(&self) -> Option<(&dyn WorkbookHost, &MemoryWorkbook)> {
        Some((self.base.as_ref(), &self.staged))
    }
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(Self {
            base: self.base.clone_box(),
            staged: self.staged.clone(),
        })
    }
    fn revision(&self) -> u64 {
        self.base.revision().saturating_add(self.staged.revision())
    }
    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError> {
        self.base.set_active_sheet(sheet)?;
        self.staged.set_active_sheet(sheet)
    }
    fn sort_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        keys: &[SortKeySpec],
        has_header: bool,
    ) -> Result<(), HostError> {
        if self
            .base
            .range_formulas(sheet, range)?
            .iter()
            .flatten()
            .any(Option::is_some)
        {
            return Err(HostError::Unrepresentable("cannot reorder formulas".into()));
        }
        let mut next = self.base.clone_box();
        let mut staged = self.staged.clone();
        let values = self.base.range_values(sheet, range)?;
        staged.set_range_values(sheet, range.top_left(), &values)?;
        staged.sort_range(sheet, range, keys, has_header)?;
        next.set_range_values(sheet, range.top_left(), &staged.range_values(sheet, range)?)?;
        self.staged = staged;
        self.base = next;
        Ok(())
    }
    fn workbook_name(&self) -> String {
        self.base.workbook_name()
    }
    fn sheet_names(&self) -> Vec<String> {
        self.base.sheet_names()
    }
    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        WorkbookHost::sheet_visibility(&self.staged, sheet)
    }
    fn active_sheet(&self) -> String {
        self.base.active_sheet()
    }
    fn cell_visible(&self, _sheet: &str, _addr: CellAddr) -> Result<bool, HostError> {
        self.base.cell_visible(_sheet, _addr)
    }
    fn rule_ranges(
        &self,
        _sheet: &str,
        _validation: bool,
        _same: bool,
    ) -> Result<Vec<RangeRef>, HostError> {
        WorkbookHost::rule_ranges(&self.staged, _sheet, _validation, _same)
    }
    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError> {
        self.base.cell(sheet, addr)
    }
    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        self.base.set_range_values(sheet, start, values)
    }
    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        self.base.set_range_formulas(sheet, start, formulas)
    }
    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        self.base.clear_range(sheet, range, clear_formats)
    }
    fn names(&self) -> Vec<NameInfo> {
        self.base.names()
    }
    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        self.base.define_name(name, refers_to)
    }
    fn delete_name(&mut self, name: &str) -> Result<(), HostError> {
        self.base.delete_name(name)
    }
    fn delete_name_full(&mut self, name: &str, scope: Option<&str>) -> Result<(), HostError> {
        self.base.delete_name_full(name, scope)
    }
    fn tables(&self) -> Vec<TableInfo> {
        WorkbookHost::tables(&self.staged)
    }
    fn evaluate(&mut self, expression: &str) -> Result<CellValue, HostError> {
        self.base.evaluate(expression)
    }
    fn worksheet_function(
        &mut self,
        name: &str,
        args: &[CellValue],
    ) -> Result<CellValue, HostError> {
        self.base.worksheet_function(name, args)
    }
    fn recalculate(&mut self) -> Result<u64, HostError> {
        self.base.recalculate()
    }
    fn enable_events(&self) -> bool {
        self.base.enable_events()
    }
    fn set_enable_events(&mut self, enabled: bool) {
        self.base.set_enable_events(enabled);
    }
    fn calculation_mode(&self) -> String {
        self.base.calculation_mode()
    }
    fn set_calculation_mode(&mut self, mode: &str) -> Result<(), HostError> {
        self.base.set_calculation_mode(mode)
    }
    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        self.base.used_bounds(sheet)
    }
    fn effects(&self) -> Vec<ObjectEffect> {
        WorkbookHost::effects(&self.staged)
    }
    fn protection_flag(
        &self,
        _sheet: &str,
        _range: RangeRef,
        _flag: ProtectionFlag,
    ) -> Result<Option<bool>, HostError> {
        WorkbookHost::protection_flag(&self.staged, _sheet, _range, _flag)
    }
    fn set_protection_flag(
        &mut self,
        _sheet: &str,
        _range: RangeRef,
        _flag: ProtectionFlag,
        _value: bool,
    ) -> Result<(), HostError> {
        WorkbookHost::set_protection_flag(&mut self.staged, _sheet, _range, _flag, _value)
    }
    fn interior(&self, sheet: &str, range: RangeRef) -> Result<InteriorFormat, HostError> {
        WorkbookHost::interior(&self.staged, sheet, range)
    }
    fn set_interior(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &InteriorFormat,
    ) -> Result<(), HostError> {
        WorkbookHost::set_interior(&mut self.staged, sheet, range, format)
    }
    fn font(&self, sheet: &str, range: RangeRef) -> Result<FontFormat, HostError> {
        WorkbookHost::font(&self.staged, sheet, range)
    }
    fn set_font(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &FontFormat,
    ) -> Result<(), HostError> {
        WorkbookHost::set_font(&mut self.staged, sheet, range, format)
    }
    fn border(&self, sheet: &str, range: RangeRef, edge: i32) -> Result<BorderFormat, HostError> {
        WorkbookHost::border(&self.staged, sheet, range, edge)
    }
    fn set_border(
        &mut self,
        sheet: &str,
        range: RangeRef,
        edge: i32,
        format: &BorderFormat,
    ) -> Result<(), HostError> {
        WorkbookHost::set_border(&mut self.staged, sheet, range, edge, format)
    }
    fn number_format(&self, sheet: &str, range: RangeRef) -> Result<String, HostError> {
        WorkbookHost::number_format(&self.staged, sheet, range)
    }
    fn set_number_format(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &str,
    ) -> Result<(), HostError> {
        WorkbookHost::set_number_format(&mut self.staged, sheet, range, format)
    }
    fn validation(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Option<ValidationRule>, HostError> {
        WorkbookHost::validation(&self.staged, sheet, range)
    }
    fn set_validation(
        &mut self,
        sheet: &str,
        range: RangeRef,
        rule: &ValidationRule,
    ) -> Result<(), HostError> {
        WorkbookHost::set_validation(&mut self.staged, sheet, range, rule)
    }
    fn delete_validation(&mut self, sheet: &str, range: RangeRef) -> Result<(), HostError> {
        WorkbookHost::delete_validation(&mut self.staged, sheet, range)
    }
    fn format_conditions(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Vec<ConditionalFormatRule>, HostError> {
        WorkbookHost::format_conditions(&self.staged, sheet, range)
    }
    fn set_format_conditions(
        &mut self,
        sheet: &str,
        range: RangeRef,
        rules: &[ConditionalFormatRule],
    ) -> Result<(), HostError> {
        WorkbookHost::set_format_conditions(&mut self.staged, sheet, range, rules)
    }
    fn comment_cells(&self, _sheet: &str) -> Result<Vec<CellAddr>, HostError> {
        WorkbookHost::comment_cells(&self.staged, _sheet)
    }
    fn comment(&self, sheet: &str, addr: CellAddr) -> Result<Option<CommentInfo>, HostError> {
        WorkbookHost::comment(&self.staged, sheet, addr)
    }
    fn comment_shape_name(
        &self,
        _sheet: &str,
        _addr: CellAddr,
    ) -> Result<Option<String>, HostError> {
        WorkbookHost::comment_shape_name(&self.staged, _sheet, _addr)
    }
    fn set_comment(
        &mut self,
        sheet: &str,
        addr: CellAddr,
        comment: &CommentInfo,
    ) -> Result<(), HostError> {
        WorkbookHost::set_comment(&mut self.staged, sheet, addr, comment)
    }
    fn delete_comment(&mut self, sheet: &str, addr: CellAddr) -> Result<(), HostError> {
        WorkbookHost::delete_comment(&mut self.staged, sheet, addr)
    }
    fn sheet_protection(&self, sheet: &str) -> Result<SheetProtection, HostError> {
        WorkbookHost::sheet_protection(&self.staged, sheet)
    }
    fn set_sheet_protection(
        &mut self,
        sheet: &str,
        protection: &SheetProtection,
    ) -> Result<(), HostError> {
        WorkbookHost::set_sheet_protection(&mut self.staged, sheet, protection)
    }
    fn workbook_protection(&self) -> Result<WorkbookProtection, HostError> {
        WorkbookHost::workbook_protection(&self.staged)
    }
    fn set_workbook_protection(
        &mut self,
        protection: &WorkbookProtection,
    ) -> Result<(), HostError> {
        WorkbookHost::set_workbook_protection(&mut self.staged, protection)
    }
    fn document_properties(&self) -> Result<BTreeMap<String, String>, HostError> {
        WorkbookHost::document_properties(&self.staged)
    }
    fn set_document_property(&mut self, name: &str, value: &str) -> Result<(), HostError> {
        WorkbookHost::set_document_property(&mut self.staged, name, value)
    }
    fn set_sheet_visibility(&mut self, sheet: &str, visibility: &str) -> Result<(), HostError> {
        WorkbookHost::set_sheet_visibility(&mut self.staged, sheet, visibility)
    }
    fn sheet_tab_color(&self, sheet: &str) -> Result<Option<i32>, HostError> {
        WorkbookHost::sheet_tab_color(&self.staged, sheet)
    }
    fn set_sheet_tab_color(&mut self, sheet: &str, color: Option<i32>) -> Result<(), HostError> {
        WorkbookHost::set_sheet_tab_color(&mut self.staged, sheet, color)
    }
    fn sheet_right_to_left(&self, sheet: &str) -> Result<bool, HostError> {
        WorkbookHost::sheet_right_to_left(&self.staged, sheet)
    }
    fn set_sheet_right_to_left(&mut self, sheet: &str, flag: bool) -> Result<(), HostError> {
        WorkbookHost::set_sheet_right_to_left(&mut self.staged, sheet, flag)
    }
    fn windows(&self) -> Result<Vec<WindowInfo>, HostError> {
        WorkbookHost::windows(&self.staged)
    }
    fn set_window(&mut self, index: usize, window: &WindowInfo) -> Result<(), HostError> {
        WorkbookHost::set_window(&mut self.staged, index, window)
    }
    fn group_shapes(&mut self, _sheet: &str, _names: &[String]) -> Result<String, HostError> {
        WorkbookHost::group_shapes(&mut self.staged, _sheet, _names)
    }
    fn group_items(
        &mut self,
        _sheet: &str,
        _name: &str,
        _ungroup: bool,
    ) -> Result<Vec<String>, HostError> {
        WorkbookHost::group_items(&mut self.staged, _sheet, _name, _ungroup)
    }
    fn shapes(&self, sheet: &str) -> Result<Vec<ShapeInfo>, HostError> {
        WorkbookHost::shapes(&self.staged, sheet)
    }
    fn shape(&self, sheet: &str, name: &str) -> Result<Option<ShapeInfo>, HostError> {
        WorkbookHost::shape(&self.staged, sheet, name)
    }
    fn add_shape(&mut self, sheet: &str, shape: &ShapeInfo) -> Result<(), HostError> {
        WorkbookHost::add_shape(&mut self.staged, sheet, shape)
    }
    fn update_shape(&mut self, sheet: &str, shape: &ShapeInfo) -> Result<(), HostError> {
        WorkbookHost::update_shape(&mut self.staged, sheet, shape)
    }
    fn delete_shape(&mut self, sheet: &str, name: &str) -> Result<(), HostError> {
        WorkbookHost::delete_shape(&mut self.staged, sheet, name)
    }
    fn charts(&self, sheet: &str) -> Result<Vec<ChartInfo>, HostError> {
        WorkbookHost::charts(&self.staged, sheet)
    }
    fn add_chart(&mut self, sheet: &str, chart: &ChartInfo) -> Result<(), HostError> {
        WorkbookHost::add_chart(&mut self.staged, sheet, chart)
    }
    fn update_chart(&mut self, sheet: &str, chart: &ChartInfo) -> Result<(), HostError> {
        WorkbookHost::update_chart(&mut self.staged, sheet, chart)
    }
    fn delete_chart(&mut self, sheet: &str, name: &str) -> Result<(), HostError> {
        WorkbookHost::delete_chart(&mut self.staged, sheet, name)
    }
    fn auto_filter(&self, sheet: &str) -> Result<Option<AutoFilterInfo>, HostError> {
        WorkbookHost::auto_filter(&self.staged, sheet)
    }
    fn set_auto_filter(
        &mut self,
        sheet: &str,
        filter: Option<&AutoFilterInfo>,
    ) -> Result<(), HostError> {
        if let Some(spec) = filter {
            self.load_range(sheet, spec.range)?;
        }
        WorkbookHost::set_auto_filter(&mut self.staged, sheet, filter)
    }
    fn add_table(
        &mut self,
        sheet: &str,
        name: &str,
        range: RangeRef,
        has_header: bool,
    ) -> Result<TableInfo, HostError> {
        self.load_range(sheet, range)?;
        WorkbookHost::add_table(&mut self.staged, sheet, name, range, has_header)
    }
    fn update_table(&mut self, table: &TableInfo) -> Result<(), HostError> {
        WorkbookHost::update_table(&mut self.staged, table)
    }
    fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<(), HostError> {
        WorkbookHost::rename_table(&mut self.staged, old_name, new_name)
    }
    fn delete_table(&mut self, name: &str) -> Result<(), HostError> {
        WorkbookHost::delete_table(&mut self.staged, name)
    }
    fn define_name_full(
        &mut self,
        name: &str,
        refers_to: &str,
        scope_sheet: Option<&str>,
        hidden: bool,
    ) -> Result<(), HostError> {
        self.base
            .define_name_full(name, refers_to, scope_sheet, hidden)
    }
}
