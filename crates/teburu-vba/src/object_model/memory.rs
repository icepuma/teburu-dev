//! In-memory workbook and worksheet storage.

pub(super) mod edits;
mod groups;
mod host;
mod ordering;
mod ranges_write;
mod tables;

use super::{
    AutoFilterInfo, BTreeMap, BorderFormat, CellAddr, CellSnapshot, CellValue, ChartInfo,
    CommentInfo, ConditionalFormatRule, FontFormat, HostError, InteriorFormat,
    MAX_BRIDGE_RANGE_CELLS, NameInfo, ObjectEffect, ProtectionFlag, RangeRef, ShapeInfo,
    SheetProtection, SortKeySpec, TableColumnInfo, TableInfo, ValidationRule, WindowInfo,
    WorkbookHost, WorkbookProtection, check_size, compare_cell_values, ranges, simple_evaluate,
    simple_worksheet_function, validate_chart, validate_shape,
};

/// Deterministic in-memory workbook bridge for tests and headless scenarios.
#[derive(Debug, Clone)]
pub struct MemoryWorkbook {
    local_edits: bool,
    clipboard: Option<edits::Clipboard>,
    name: String,
    sheets: Vec<MemorySheet>,
    active_sheet: String,
    names: Vec<NameInfo>,
    tables: Vec<TableInfo>,
    revision: u64,
    enable_events: bool,
    calculation_mode: String,
    evaluate_results: BTreeMap<String, CellValue>,
    function_results: BTreeMap<String, CellValue>,
    interiors: BTreeMap<(String, u32, u32), InteriorFormat>,
    fonts: BTreeMap<(String, u32, u32), FontFormat>,
    borders: BTreeMap<(String, u32, u32, i32), BorderFormat>,
    number_formats: BTreeMap<(String, u32, u32), String>,
    validations: BTreeMap<(String, RangeRef), ValidationRule>,
    format_conditions: BTreeMap<(String, RangeRef), Vec<ConditionalFormatRule>>,
    sheet_protections: BTreeMap<String, SheetProtection>,
    workbook_protection: WorkbookProtection,
    document_properties: BTreeMap<String, String>,
    auto_filters: BTreeMap<String, AutoFilterInfo>,
    charts: BTreeMap<String, Vec<ChartInfo>>,
    windows: Vec<WindowInfo>,
    effects: Vec<ObjectEffect>,
}

#[derive(Debug, Clone)]
struct MemoryNote {
    author: String,
    shape: ShapeInfo,
}

#[derive(Debug, Clone, Default)]
struct MemorySheet {
    groups: BTreeMap<String, Vec<String>>,
    filtered_rows: std::collections::BTreeSet<u32>,
    notes: BTreeMap<CellAddr, MemoryNote>,
    shapes: Vec<ShapeInfo>,
    name: String,
    visibility: String,
    cells: BTreeMap<(u32, u32), CellSnapshot>,
    merges: BTreeMap<(u32, u32), RangeRef>,
    protection: BTreeMap<(u32, u32), u8>,
    tab_color: Option<i32>,
    right_to_left: bool,
}

impl MemorySheet {
    fn all_shapes(&self) -> impl Iterator<Item = &ShapeInfo> {
        self.shapes
            .iter()
            .chain(self.notes.values().map(|note| &note.shape))
    }
}

impl MemoryWorkbook {
    /// Creates a workbook with one visible sheet named `Sheet1`.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        let mut document_properties = BTreeMap::new();
        for key in [
            "Title",
            "Subject",
            "Author",
            "Keywords",
            "Comments",
            "Category",
            "Manager",
            "Company",
            "LastAuthor",
            "RevisionNumber",
        ] {
            document_properties.insert(key.to_string(), String::new());
        }
        let window = WindowInfo {
            caption: name.clone(),
            active_sheet: "Sheet1".to_string(),
            ..WindowInfo::default()
        };
        Self {
            local_edits: false,
            clipboard: None,
            name,
            sheets: vec![MemorySheet {
                name: "Sheet1".to_string(),
                visibility: "visible".into(),
                ..MemorySheet::default()
            }],
            active_sheet: "Sheet1".to_string(),
            names: Vec::new(),
            tables: Vec::new(),
            revision: 0,
            enable_events: true,
            calculation_mode: "automatic".to_string(),
            evaluate_results: BTreeMap::new(),
            function_results: BTreeMap::new(),
            interiors: BTreeMap::new(),
            fonts: BTreeMap::new(),
            borders: BTreeMap::new(),
            number_formats: BTreeMap::new(),
            validations: BTreeMap::new(),
            format_conditions: BTreeMap::new(),
            sheet_protections: BTreeMap::new(),
            workbook_protection: WorkbookProtection::default(),
            document_properties,
            auto_filters: BTreeMap::new(),
            charts: BTreeMap::new(),
            windows: vec![window],
            effects: Vec::new(),
        }
    }

    /// Allow macros to edit this in-memory workbook structure and use a
    /// private range clipboard. This never grants access to a file or OS clipboard.
    #[must_use]
    pub fn with_local_edits(mut self) -> Self {
        self.local_edits = true;
        self
    }

    /// Adds a worksheet.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::InvalidArgument`] for duplicate names.
    pub fn with_sheet(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        if !self.sheets.iter().any(|sheet| sheet.name == name) {
            self.sheets.push(MemorySheet {
                name: name.clone(),
                visibility: "visible".into(),
                ..MemorySheet::default()
            });
            if self.sheets.len() == 1 {
                self.active_sheet = name;
            }
        }
        self
    }

    /// Sets sheet visibility metadata.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::UnknownSheet`] for an unknown sheet.
    pub fn set_sheet_visibility(&mut self, sheet: &str, visibility: &str) -> Result<(), HostError> {
        let target = self
            .sheets
            .iter_mut()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(sheet))
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        target.visibility = match visibility {
            "hidden" => "hidden".to_string(),
            "very_hidden" => "very_hidden".to_string(),
            _ => "visible".to_string(),
        };
        Ok(())
    }

    /// Sets a single cell value (test helper).
    ///
    /// # Errors
    ///
    /// Returns [`HostError`] for unknown sheets or invalid addresses.
    pub fn set_cell(&mut self, sheet: &str, a1: &str, value: CellValue) -> Result<(), HostError> {
        let addr =
            CellAddr::parse_a1(a1).map_err(|err| HostError::InvalidReference(err.to_string()))?;
        self.set_range_values(sheet, addr, &[vec![value]])
    }

    /// Sets a single cell formula (test helper).
    ///
    /// # Errors
    ///
    /// Returns [`HostError`] for unknown sheets or invalid addresses.
    pub fn set_formula(&mut self, sheet: &str, a1: &str, formula: &str) -> Result<(), HostError> {
        let addr =
            CellAddr::parse_a1(a1).map_err(|err| HostError::InvalidReference(err.to_string()))?;
        self.set_range_formulas(sheet, addr, &[vec![formula.to_string()]])
    }

    /// Installs a deterministic `Evaluate` result.
    pub fn set_evaluate_result(&mut self, expression: &str, result: CellValue) {
        self.evaluate_results.insert(expression.to_string(), result);
    }

    /// Installs a deterministic worksheet-function result keyed by
    /// `UPPERNAME/argcount`.
    pub fn set_function_result(&mut self, name: &str, arg_count: usize, result: CellValue) {
        self.function_results.insert(
            format!("{}/{}", name.to_ascii_uppercase(), arg_count),
            result,
        );
    }

    /// Adds a defined name (test helper).
    pub fn add_name(&mut self, name: impl Into<String>, refers_to: impl Into<String>) {
        let name = name.into();
        self.names.retain(|existing| !existing.matches(&name, None));
        self.names.push(NameInfo {
            name,
            refers_to: refers_to.into(),
            scope_sheet: None,
            hidden: false,
        });
    }

    /// Adds a table definition (test helper); cells are not auto-populated.
    pub fn add_table(&mut self, info: TableInfo) {
        self.tables
            .retain(|existing| !existing.name.eq_ignore_ascii_case(&info.name));
        self.tables.push(info);
    }

    /// Returns the underlying workbook revision.
    #[must_use]
    pub const fn revision_value(&self) -> u64 {
        self.revision
    }

    /// Returns recorded deterministic metadata mutation effects.
    #[must_use]
    pub fn effect_log(&self) -> &[ObjectEffect] {
        &self.effects
    }

    fn record_effect(&mut self, kind: &str, target: impl Into<String>, detail: impl Into<String>) {
        self.effects.push(ObjectEffect {
            kind: kind.to_string(),
            target: target.into(),
            detail: detail.into(),
        });
    }

    fn check_range(&self, sheet: &str, range: RangeRef) -> Result<(), HostError> {
        if self.sheet_index(sheet).is_none() {
            return Err(HostError::UnknownSheet(sheet.to_string()));
        }
        check_size(range.cell_count())
    }

    fn sheet_target(sheet: &str, range: RangeRef) -> String {
        let start = range.top_left();
        let end = range.bottom_right();
        if start == end {
            format!("{sheet}!R{}C{}", start.row(), start.col())
        } else {
            format!(
                "{sheet}!R{}C{}:R{}C{}",
                start.row(),
                start.col(),
                end.row(),
                end.col()
            )
        }
    }

    fn sheet_index(&self, sheet: &str) -> Option<usize> {
        self.sheets
            .iter()
            .position(|candidate| candidate.name == sheet)
            .or_else(|| {
                self.sheets
                    .iter()
                    .position(|candidate| candidate.name.eq_ignore_ascii_case(sheet))
            })
    }

    fn memory_sheet(&self, sheet: &str) -> Result<&MemorySheet, HostError> {
        self.sheet_index(sheet)
            .map(|i| &self.sheets[i])
            .ok_or_else(|| HostError::UnknownSheet(sheet.into()))
    }

    fn memory_sheet_mut(&mut self, sheet: &str) -> Result<&mut MemorySheet, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.into()))?;
        Ok(&mut self.sheets[index])
    }

    fn select_rules(
        &self,
        sheet: &str,
        validation: bool,
        same: bool,
    ) -> Result<Vec<RangeRef>, HostError> {
        fn select<T: PartialEq>(
            rules: &BTreeMap<(String, RangeRef), T>,
            sheet: &str,
            active: Option<CellAddr>,
        ) -> Vec<RangeRef> {
            let on_sheet = rules.iter().filter(|((name, _), _)| name == sheet);
            let target = active.and_then(|addr| {
                on_sheet
                    .clone()
                    .find(|((_, area), _)| area.contains(addr))
                    .map(|(_, rule)| rule)
            });
            on_sheet
                .filter(|(_, rule)| active.is_none() || Some(*rule) == target)
                .map(|((_, area), _)| *area)
                .collect()
        }
        let name = self.canonical_sheet(sheet)?;
        let active = if same {
            let windows = self.windows()?;
            let window = windows
                .first()
                .ok_or_else(|| HostError::InvalidArgument("No active window".into()))?;
            Some(
                CellAddr::parse_a1(&window.active_cell)
                    .map_err(|e| HostError::InvalidReference(e.to_string()))?,
            )
        } else {
            None
        };
        Ok(if validation {
            select(&self.validations, &name, active)
        } else {
            select(&self.format_conditions, &name, active)
        })
    }

    fn canonical_sheet(&self, sheet: &str) -> Result<String, HostError> {
        self.sheet_index(sheet)
            .map(|index| self.sheets[index].name.clone())
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))
    }
}

impl Default for MemoryWorkbook {
    fn default() -> Self {
        Self::new("Book1")
    }
}

impl MemoryWorkbook {
    pub(super) fn active_sheet_name(&self) -> Option<String> {
        Some(self.active_sheet.clone())
    }
}

impl MemorySheet {
    fn check_write(&self, addr: CellAddr) -> Result<(), HostError> {
        if self
            .merges
            .get(&(addr.row(), addr.col()))
            .is_some_and(|area| area.top_left() != addr)
        {
            return Err(HostError::InvalidArgument(
                "Cannot write to a covered cell".into(),
            ));
        }
        Ok(())
    }

    fn check_matrix<T>(&self, start: CellAddr, rows: &[Vec<T>]) -> Result<(), HostError> {
        if self.merges.is_empty() {
            return Ok(());
        }
        for (r, row) in rows.iter().enumerate() {
            for c in 0..row.len() {
                let addr = CellAddr::new(
                    start.row().saturating_add(r as u32),
                    start.col().saturating_add(c as u32),
                )
                .map_err(|e| HostError::InvalidReference(e.to_string()))?;
                self.check_write(addr)?;
            }
        }
        Ok(())
    }

    fn set_merge(&mut self, mut area: RangeRef, across: Option<bool>) -> Result<(), HostError> {
        check_size(area.cell_count())?;
        let start = area.top_left();
        if across.is_none() && area.cell_count() == 1 {
            area = self
                .merges
                .get(&(start.row(), start.col()))
                .copied()
                .unwrap_or(area);
        }
        let start = area.top_left();
        // Validate every row before changing any of them. There is no confirmation dialog.
        for key in ranges::coordinates(area) {
            if let Some(old) = self.merges.get(&key)
                && (!area.contains(old.top_left()) || !area.contains(old.bottom_right()))
            {
                return Err(HostError::InvalidArgument(
                    "Cannot change part of a merged area".into(),
                ));
            }
            if across.is_some()
                && (key.1 != start.col() || (across == Some(false) && key.0 != start.row()))
                && self.cells.get(&key).is_some_and(|cell| {
                    cell.formula.is_some() || !matches!(cell.value, CellValue::Empty)
                })
            {
                return Err(HostError::InvalidArgument(
                    "Merge would discard cell data".into(),
                ));
            }
        }
        for row in area.top_left().row()..=area.bottom_right().row() {
            let target = if across == Some(true) {
                let cell = |col| {
                    CellAddr::new(row, col).map_err(|e| HostError::InvalidReference(e.to_string()))
                };
                RangeRef::from_addrs(cell(start.col())?, cell(area.bottom_right().col())?)
                    .map_err(|e| HostError::InvalidReference(e.to_string()))?
            } else {
                area
            };
            for col in start.col()..=area.bottom_right().col() {
                if across.is_some() && target.cell_count() > 1 {
                    self.merges.insert((row, col), target);
                } else {
                    self.merges.remove(&(row, col));
                }
            }
        }
        Ok(())
    }
}

impl MemoryWorkbook {
    pub(super) fn reset_identity(&mut self, name: String) {
        for window in &mut self.windows {
            window.caption.clone_from(&name);
        }
        self.name = name;
        self.clipboard = None;
        self.effects.clear();
        self.revision = 0;
    }
}

impl MemoryWorkbook {
    pub(super) fn metadata_for(base: &dyn WorkbookHost) -> Self {
        let mut wb = Self::new(base.workbook_name());
        wb.sheets.clear();
        for sheet in base.sheet_names() {
            let visibility = base.sheet_visibility(&sheet);
            wb = wb.with_sheet(sheet);
            if let (Ok(state), Some(slot)) = (visibility, wb.sheets.last_mut()) {
                slot.visibility = state;
            }
        }
        wb.active_sheet = base.active_sheet();
        wb.windows[0].active_sheet = base.active_sheet();
        wb
    }
    /// Distinct cells with staged direct formatting.
    pub fn formatted_cells(&self) -> std::collections::BTreeSet<(&str, u32, u32)> {
        self.interiors
            .keys()
            .chain(self.fonts.keys())
            .chain(self.number_formats.keys())
            .map(|(s, r, c)| (s.as_str(), *r, *c))
            .chain(self.borders.keys().map(|(s, r, c, _)| (s.as_str(), *r, *c)))
            .chain(
                self.sheets
                    .iter()
                    .flat_map(|s| s.protection.keys().map(|(r, c)| (s.name.as_str(), *r, *c))),
            )
            .collect()
    }
    /// Only explicitly staged components, without host display defaults.
    #[must_use]
    pub fn staged_font(&self, sheet: &str, a: CellAddr) -> Option<&FontFormat> {
        self.fonts.get(&(sheet.to_owned(), a.row(), a.col()))
    }
    /// Direct number format, if set.
    #[must_use]
    pub fn staged_number(&self, sheet: &str, a: CellAddr) -> Option<&str> {
        self.number_formats
            .get(&(sheet.to_owned(), a.row(), a.col()))
            .map(String::as_str)
    }
    /// Direct borders indexed by Excel edge constant.
    #[must_use]
    pub fn staged_edge(&self, sheet: &str, a: CellAddr, edge: i32) -> Option<&BorderFormat> {
        self.borders
            .get(&(sheet.to_owned(), a.row(), a.col(), edge))
    }
    /// Validation rules indexed by worksheet and range.
    pub fn validation_entries(
        &self,
    ) -> impl Iterator<Item = (&(String, RangeRef), &ValidationRule)> {
        self.validations.iter()
    }
    /// Conditional rules indexed by worksheet and range.
    pub fn conditional_entries(
        &self,
    ) -> impl Iterator<Item = (&(String, RangeRef), &Vec<ConditionalFormatRule>)> {
        self.format_conditions.iter()
    }
    /// Drawing shapes, excluding note callouts.
    pub fn drawing_shapes(&self) -> impl Iterator<Item = (&str, &ShapeInfo)> {
        self.sheets
            .iter()
            .flat_map(|s| s.shapes.iter().map(|shape| (s.name.as_str(), shape)))
    }
}
