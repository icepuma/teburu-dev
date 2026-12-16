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

#[derive(Debug, Clone)]
struct MemorySheet {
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
            name,
            sheets: vec![MemorySheet {
                name: "Sheet1".to_string(),
                visibility: "visible".to_string(),
                cells: BTreeMap::new(),
                notes: BTreeMap::new(),
                shapes: Vec::new(),
                merges: BTreeMap::new(),
                protection: BTreeMap::new(),
                tab_color: None,
                right_to_left: false,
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
                visibility: "visible".to_string(),
                cells: BTreeMap::new(),
                notes: BTreeMap::new(),
                shapes: Vec::new(),
                merges: BTreeMap::new(),
                protection: BTreeMap::new(),
                tab_color: None,
                right_to_left: false,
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

impl WorkbookHost for MemoryWorkbook {
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(self.clone())
    }

    fn workbook_name(&self) -> String {
        self.name.clone()
    }

    fn sheet_names(&self) -> Vec<String> {
        self.sheets.iter().map(|sheet| sheet.name.clone()).collect()
    }

    fn sheet_visibility(&self, sheet: &str) -> Result<String, HostError> {
        self.sheet_index(sheet)
            .map(|index| self.sheets[index].visibility.clone())
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))
    }

    fn active_sheet(&self) -> String {
        self.active_sheet.clone()
    }

    fn set_active_sheet(&mut self, sheet: &str) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.active_sheet = self.sheets[index].name.clone();
        Ok(())
    }

    fn cell(&self, sheet: &str, addr: CellAddr) -> Result<Option<CellSnapshot>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok(self.sheets[index]
            .cells
            .get(&(addr.row(), addr.col()))
            .cloned())
    }

    fn apply_replacements(
        &mut self,
        sheet: &str,
        changes: Vec<(CellAddr, CellSnapshot)>,
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.into()))?;
        check_size(changes.len() as u64)?;
        for (addr, _) in &changes {
            self.sheets[index].check_write(*addr)?;
        }
        let count = changes.len();
        let cells = &mut self.sheets[index].cells;
        for (addr, cell) in changes {
            let key = (addr.row(), addr.col());
            if cell.formula.is_none() && matches!(cell.value, CellValue::Empty) {
                cells.remove(&key);
            } else {
                cells.insert(key, cell);
            }
        }
        if count > 0 {
            self.revision += 1;
            self.record_effect("range.replace", sheet.to_owned(), count.to_string());
        }
        Ok(())
    }

    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.sheets[index].check_matrix(start, values)?;
        for (row_offset, row) in values.iter().enumerate() {
            for (col_offset, value) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let key = (addr.row(), addr.col());
                if matches!(value, CellValue::Empty) {
                    self.sheets[index].cells.remove(&key);
                } else {
                    self.sheets[index].cells.insert(
                        key,
                        CellSnapshot {
                            value: value.clone(),
                            formula: None,
                        },
                    );
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.sheets[index].check_matrix(start, formulas)?;
        for (row_offset, row) in formulas.iter().enumerate() {
            for (col_offset, formula) in row.iter().enumerate() {
                let addr = CellAddr::new(
                    start.row() + row_offset as u32,
                    start.col() + col_offset as u32,
                )
                .map_err(|err| HostError::InvalidReference(err.to_string()))?;
                let key = (addr.row(), addr.col());
                if formula.trim().is_empty() {
                    self.sheets[index].cells.remove(&key);
                } else {
                    let text = if formula.trim_start().starts_with('=') {
                        formula.trim().to_string()
                    } else {
                        format!("={}", formula.trim())
                    };
                    self.sheets[index].cells.insert(
                        key,
                        CellSnapshot {
                            value: CellValue::Empty,
                            formula: Some(text),
                        },
                    );
                }
            }
        }
        self.revision += 1;
        Ok(())
    }

    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        if range.cell_count() > MAX_BRIDGE_RANGE_CELLS {
            return Err(HostError::RangeTooLarge {
                cells: range.cell_count(),
                limit: MAX_BRIDGE_RANGE_CELLS,
            });
        }
        let sheet_name = self.sheets[index].name.clone();
        for row in range.top_left().row()..=range.bottom_right().row() {
            for col in range.top_left().col()..=range.bottom_right().col() {
                self.sheets[index].cells.remove(&(row, col));
                if clear_formats {
                    self.sheets[index].protection.remove(&(row, col));
                    self.interiors.remove(&(sheet_name.clone(), row, col));
                    self.fonts.remove(&(sheet_name.clone(), row, col));
                    self.number_formats.remove(&(sheet_name.clone(), row, col));
                }
            }
        }
        if clear_formats {
            self.borders.retain(|(sheet, row, col, _), _| {
                sheet != &sheet_name
                    || *row < range.top_left().row()
                    || *row > range.bottom_right().row()
                    || *col < range.top_left().col()
                    || *col > range.bottom_right().col()
            });
        }
        self.revision += 1;
        Ok(())
    }

    fn names(&self) -> Vec<NameInfo> {
        self.names.clone()
    }

    fn define_name(&mut self, name: &str, refers_to: &str) -> Result<(), HostError> {
        if name.is_empty() || refers_to.is_empty() {
            return Err(HostError::InvalidArgument(
                "name and RefersTo must be non-empty".to_string(),
            ));
        }
        self.add_name(name, refers_to);
        self.revision += 1;
        Ok(())
    }

    fn delete_name(&mut self, name: &str) -> Result<(), HostError> {
        self.delete_name_full(name, None)
    }

    fn delete_name_full(&mut self, name: &str, scope: Option<&str>) -> Result<(), HostError> {
        let before = self.names.len();
        self.names.retain(|existing| !existing.matches(name, scope));
        if self.names.len() == before {
            return Err(HostError::InvalidArgument(format!(
                "defined name '{name}' not found"
            )));
        }
        self.revision += 1;
        Ok(())
    }

    fn tables(&self) -> Vec<TableInfo> {
        self.tables.clone()
    }

    fn evaluate(&mut self, expression: &str) -> Result<CellValue, HostError> {
        let trimmed = expression.trim();
        if let Some(result) = self.evaluate_results.get(trimmed) {
            return Ok(result.clone());
        }
        let body = trimmed.strip_prefix('=').unwrap_or(trimmed).trim();
        if let Some(result) = self.evaluate_results.get(body) {
            return Ok(result.clone());
        }
        Ok(simple_evaluate(self, body))
    }

    fn worksheet_function(
        &mut self,
        name: &str,
        args: &[CellValue],
    ) -> Result<CellValue, HostError> {
        let upper = name.to_ascii_uppercase();
        if let Some(result) = self
            .function_results
            .get(&format!("{upper}/{}", args.len()))
        {
            return Ok(result.clone());
        }
        simple_worksheet_function(&upper, args)
    }

    fn recalculate(&mut self) -> Result<u64, HostError> {
        self.revision += 1;
        Ok(self.revision)
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn enable_events(&self) -> bool {
        self.enable_events
    }

    fn set_enable_events(&mut self, enabled: bool) {
        self.enable_events = enabled;
    }

    fn calculation_mode(&self) -> String {
        self.calculation_mode.clone()
    }

    fn set_calculation_mode(&mut self, mode: &str) -> Result<(), HostError> {
        let lower = mode.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "automatic" | "manual" | "automatic_except_tables"
        ) {
            return Err(HostError::InvalidArgument(
                "calculation mode must be -4105 (automatic), -4135 (manual), or 2".to_string(),
            ));
        }
        self.calculation_mode = lower;
        Ok(())
    }

    fn effects(&self) -> Vec<ObjectEffect> {
        self.effects.clone()
    }

    fn merged_area(&self, sheet: &str, addr: CellAddr) -> Result<Option<RangeRef>, HostError> {
        Ok(self
            .memory_sheet(sheet)?
            .merges
            .get(&(addr.row(), addr.col()))
            .copied())
    }

    fn set_merge(
        &mut self,
        sheet: &str,
        range: RangeRef,
        across: Option<bool>,
    ) -> Result<(), HostError> {
        self.memory_sheet_mut(sheet)?.set_merge(range, across)?;
        self.revision += 1;
        self.record_effect(
            if across.is_some() {
                "range.merge"
            } else {
                "range.unmerge"
            },
            Self::sheet_target(sheet, range),
            format!("across={across:?}"),
        );
        Ok(())
    }

    fn protection_flag(
        &self,
        sheet: &str,
        range: RangeRef,
        flag: ProtectionFlag,
    ) -> Result<Option<bool>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.into()))?;
        check_size(range.cell_count())?;
        let flags = &self.sheets[index].protection;
        let mut values = ranges::coordinates(range)
            .map(|key| flags.get(&key).copied().unwrap_or(1) & flag as u8 != 0);
        let first = values.next();
        Ok(first.filter(|v| values.all(|next| next == *v)))
    }

    fn set_protection_flag(
        &mut self,
        sheet: &str,
        range: RangeRef,
        flag: ProtectionFlag,
        value: bool,
    ) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.into()))?;
        check_size(range.cell_count())?;
        let flags = &mut self.sheets[index].protection;
        for key in ranges::coordinates(range) {
            let bits = flags.entry(key).or_insert(1);
            if value {
                *bits |= flag as u8;
            } else {
                *bits &= !(flag as u8);
            }
            if *bits == 1 {
                flags.remove(&key);
            }
        }
        self.revision += 1;
        self.record_effect(
            "protection.set",
            format!("{sheet}!{range}"),
            format!("{flag:?}={value}"),
        );
        Ok(())
    }

    fn interior(&self, sheet: &str, range: RangeRef) -> Result<InteriorFormat, HostError> {
        self.check_range(sheet, range)?;
        let canonical = self.canonical_sheet(sheet)?;
        let (row, col) = (range.top_left().row(), range.top_left().col());
        Ok(self
            .interiors
            .get(&(canonical, row, col))
            .cloned()
            .unwrap_or_default())
    }

    fn set_interior(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &InteriorFormat,
    ) -> Result<(), HostError> {
        self.check_range(sheet, range)?;
        let canonical = self.canonical_sheet(sheet)?;
        for (row, col) in ranges::coordinates(range) {
            self.interiors
                .insert((canonical.clone(), row, col), format.clone());
        }
        self.revision += 1;
        self.record_effect(
            "interior.set",
            Self::sheet_target(&canonical, range),
            format!("{format:?}"),
        );
        Ok(())
    }

    fn font(&self, sheet: &str, range: RangeRef) -> Result<FontFormat, HostError> {
        self.check_range(sheet, range)?;
        let canonical = self.canonical_sheet(sheet)?;
        let (row, col) = (range.top_left().row(), range.top_left().col());
        Ok(self
            .fonts
            .get(&(canonical, row, col))
            .cloned()
            .unwrap_or_else(FontFormat::default_style))
    }

    fn set_font(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &FontFormat,
    ) -> Result<(), HostError> {
        self.check_range(sheet, range)?;
        let canonical = self.canonical_sheet(sheet)?;
        for (row, col) in ranges::coordinates(range) {
            self.fonts
                .insert((canonical.clone(), row, col), format.clone());
        }
        self.revision += 1;
        self.record_effect(
            "font.set",
            Self::sheet_target(&canonical, range),
            format!("{format:?}"),
        );
        Ok(())
    }

    fn border(&self, sheet: &str, range: RangeRef, edge: i32) -> Result<BorderFormat, HostError> {
        self.check_range(sheet, range)?;
        let canonical = self.canonical_sheet(sheet)?;
        let (row, col) = (range.top_left().row(), range.top_left().col());
        Ok(self
            .borders
            .get(&(canonical, row, col, edge))
            .cloned()
            .unwrap_or(BorderFormat {
                line_style: Some(-4142),
                weight: Some(2),
                color: Some(0),
                color_index: Some(-4105),
            }))
    }

    fn set_border(
        &mut self,
        sheet: &str,
        range: RangeRef,
        edge: i32,
        format: &BorderFormat,
    ) -> Result<(), HostError> {
        self.check_range(sheet, range)?;
        let canonical = self.canonical_sheet(sheet)?;
        for (row, col) in ranges::coordinates(range) {
            self.borders
                .insert((canonical.clone(), row, col, edge), format.clone());
        }
        self.revision += 1;
        self.record_effect(
            "border.set",
            Self::sheet_target(&canonical, range),
            format!("edge={edge} {format:?}"),
        );
        Ok(())
    }

    fn number_format(&self, sheet: &str, range: RangeRef) -> Result<String, HostError> {
        self.check_range(sheet, range)?;
        let canonical = self.canonical_sheet(sheet)?;
        let (row, col) = (range.top_left().row(), range.top_left().col());
        Ok(self
            .number_formats
            .get(&(canonical, row, col))
            .cloned()
            .unwrap_or_else(|| "General".to_string()))
    }

    fn set_number_format(
        &mut self,
        sheet: &str,
        range: RangeRef,
        format: &str,
    ) -> Result<(), HostError> {
        if format.is_empty() || format.len() > 255 || format.contains('\0') {
            return Err(HostError::InvalidArgument(
                "number format must be 1..=255 characters without NUL".to_string(),
            ));
        }
        self.check_range(sheet, range)?;
        let canonical = self.canonical_sheet(sheet)?;
        for (row, col) in ranges::coordinates(range) {
            self.number_formats
                .insert((canonical.clone(), row, col), format.to_string());
        }
        self.revision += 1;
        self.record_effect(
            "number_format.set",
            Self::sheet_target(&canonical, range),
            format.to_string(),
        );
        Ok(())
    }

    fn validation(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Option<ValidationRule>, HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        Ok(self.validations.get(&(name, range)).cloned())
    }

    fn set_validation(
        &mut self,
        sheet: &str,
        range: RangeRef,
        rule: &ValidationRule,
    ) -> Result<(), HostError> {
        self.check_range(sheet, range)?;
        let name = self.sheets[self.sheet_index(sheet).unwrap()].name.clone();
        self.validations.insert((name.clone(), range), rule.clone());
        self.revision += 1;
        self.record_effect(
            "validation.set",
            format!("{name}!{range}"),
            format!("{rule:?}"),
        );
        Ok(())
    }

    fn delete_validation(&mut self, sheet: &str, range: RangeRef) -> Result<(), HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        self.validations.remove(&(name.clone(), range));
        self.revision += 1;
        self.record_effect("validation.delete", format!("{name}!{range}"), "");
        Ok(())
    }

    fn format_conditions(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Vec<ConditionalFormatRule>, HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        Ok(self
            .format_conditions
            .get(&(name, range))
            .cloned()
            .unwrap_or_default())
    }

    fn set_format_conditions(
        &mut self,
        sheet: &str,
        range: RangeRef,
        rules: &[ConditionalFormatRule],
    ) -> Result<(), HostError> {
        self.check_range(sheet, range)?;
        let name = self.sheets[self.sheet_index(sheet).unwrap()].name.clone();
        if rules.is_empty() {
            self.format_conditions.remove(&(name.clone(), range));
        } else {
            self.format_conditions
                .insert((name.clone(), range), rules.to_vec());
        }
        self.revision += 1;
        self.record_effect(
            "format_conditions.set",
            format!("{name}!{range}"),
            format!("rules={}", rules.len()),
        );
        Ok(())
    }

    fn comment_cells(&self, sheet: &str) -> Result<Vec<CellAddr>, HostError> {
        Ok(self.memory_sheet(sheet)?.notes.keys().copied().collect())
    }

    fn comment_shape_name(&self, sheet: &str, addr: CellAddr) -> Result<Option<String>, HostError> {
        Ok(self
            .memory_sheet(sheet)?
            .notes
            .get(&addr)
            .map(|note| note.shape.name.clone()))
    }

    fn comment(&self, sheet: &str, addr: CellAddr) -> Result<Option<CommentInfo>, HostError> {
        Ok(self
            .memory_sheet(sheet)?
            .notes
            .get(&addr)
            .map(|note| CommentInfo {
                author: note.author.clone(),
                text: note.shape.text.clone(),
                visible: note.shape.visible,
            }))
    }

    fn set_comment(
        &mut self,
        sheet: &str,
        addr: CellAddr,
        comment: &CommentInfo,
    ) -> Result<(), HostError> {
        if comment.text.len() > 32767 || comment.text.contains('\0') {
            return Err(HostError::InvalidArgument("Invalid comment text".into()));
        }
        let revision = self.revision;
        let ws = self.memory_sheet_mut(sheet)?;
        let name = ws.name.clone();
        let note = match ws.notes.entry(addr) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let id = format!("Comment {}", revision + 1);
                if ws.shapes.iter().any(|s| s.name.eq_ignore_ascii_case(&id)) {
                    return Err(HostError::InvalidArgument(
                        "Comment shape name already exists".into(),
                    ));
                }
                entry.insert(MemoryNote {
                    author: String::new(),
                    shape: ShapeInfo::new(id, 4),
                })
            }
        };
        note.author.clone_from(&comment.author);
        note.shape.text.clone_from(&comment.text);
        note.shape.visible = comment.visible;
        self.revision += 1;
        self.record_effect(
            "comment.set",
            format!("{name}!R{}C{}", addr.row(), addr.col()),
            format!("author={} text={}", comment.author, comment.text),
        );
        Ok(())
    }

    fn delete_comment(&mut self, sheet: &str, addr: CellAddr) -> Result<(), HostError> {
        let ws = self.memory_sheet_mut(sheet)?;
        let name = ws.name.clone();
        ws.notes.remove(&addr);
        self.revision += 1;
        self.record_effect(
            "comment.delete",
            format!("{name}!R{}C{}", addr.row(), addr.col()),
            "",
        );
        Ok(())
    }

    fn sheet_protection(&self, sheet: &str) -> Result<SheetProtection, HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        Ok(self
            .sheet_protections
            .get(&name)
            .cloned()
            .unwrap_or_default())
    }

    fn set_sheet_protection(
        &mut self,
        sheet: &str,
        protection: &SheetProtection,
    ) -> Result<(), HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        self.sheet_protections
            .insert(name.clone(), protection.clone());
        self.revision += 1;
        self.record_effect(
            "protection.sheet",
            name,
            format!(
                "protected={} contents={}",
                protection.protected, protection.contents
            ),
        );
        Ok(())
    }

    fn workbook_protection(&self) -> Result<WorkbookProtection, HostError> {
        Ok(self.workbook_protection.clone())
    }

    fn set_workbook_protection(
        &mut self,
        protection: &WorkbookProtection,
    ) -> Result<(), HostError> {
        self.workbook_protection = protection.clone();
        self.revision += 1;
        self.record_effect(
            "protection.workbook",
            self.name.clone(),
            format!(
                "structure={} windows={}",
                protection.structure, protection.windows
            ),
        );
        Ok(())
    }

    fn document_properties(&self) -> Result<BTreeMap<String, String>, HostError> {
        Ok(self.document_properties.clone())
    }

    fn set_document_property(&mut self, name: &str, value: &str) -> Result<(), HostError> {
        let canonical = self
            .document_properties
            .keys()
            .find(|key| key.eq_ignore_ascii_case(name))
            .cloned()
            .unwrap_or_else(|| name.to_string());
        if canonical.is_empty() || canonical.len() > 255 || canonical.contains('\0') {
            return Err(HostError::InvalidArgument(
                "invalid document property name".to_string(),
            ));
        }
        self.document_properties
            .insert(canonical.clone(), value.to_string());
        self.revision += 1;
        self.record_effect("document_property.set", canonical, value.to_string());
        Ok(())
    }

    fn set_sheet_visibility(&mut self, sheet: &str, visibility: &str) -> Result<(), HostError> {
        let normalized = match visibility {
            "visible" => "visible",
            "hidden" => "hidden",
            "very_hidden" => "very_hidden",
            _ => {
                return Err(HostError::InvalidArgument(format!(
                    "invalid worksheet visibility '{visibility}'"
                )));
            }
        };
        let target = self
            .sheets
            .iter_mut()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(sheet))
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        target.visibility = normalized.to_string();
        let target_name = target.name.clone();
        self.revision += 1;
        self.record_effect("sheet.visibility", target_name, normalized);
        Ok(())
    }

    fn sheet_tab_color(&self, sheet: &str) -> Result<Option<i32>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok(self.sheets[index].tab_color)
    }

    fn set_sheet_tab_color(&mut self, sheet: &str, color: Option<i32>) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.sheets[index].tab_color = color;
        let name = self.sheets[index].name.clone();
        self.revision += 1;
        self.record_effect(
            "sheet.tab_color",
            name,
            color.map_or_else(|| "none".to_string(), |value| value.to_string()),
        );
        Ok(())
    }

    fn sheet_right_to_left(&self, sheet: &str) -> Result<bool, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        Ok(self.sheets[index].right_to_left)
    }

    fn set_sheet_right_to_left(&mut self, sheet: &str, flag: bool) -> Result<(), HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        self.sheets[index].right_to_left = flag;
        let name = self.sheets[index].name.clone();
        self.revision += 1;
        self.record_effect("sheet.right_to_left", name, flag.to_string());
        Ok(())
    }

    fn windows(&self) -> Result<Vec<WindowInfo>, HostError> {
        Ok(self.windows.clone())
    }

    fn set_window(&mut self, index: usize, window: &WindowInfo) -> Result<(), HostError> {
        if index >= self.windows.len() {
            return Err(HostError::InvalidArgument(format!(
                "window index {index} out of range"
            )));
        }
        if !(10..=400).contains(&window.zoom) || !window.coords_ok() {
            return Err(HostError::InvalidArgument(
                "invalid window state/zoom/scroll values".to_string(),
            ));
        }
        self.windows[index] = window.clone();
        self.revision += 1;
        self.record_effect(
            "window.set",
            window.caption.clone(),
            format!(
                "freeze={} split={} zoom={}",
                window.freeze_panes, window.split, window.zoom
            ),
        );
        Ok(())
    }

    fn shapes(&self, sheet: &str) -> Result<Vec<ShapeInfo>, HostError> {
        Ok(self.memory_sheet(sheet)?.all_shapes().cloned().collect())
    }

    fn shape(&self, sheet: &str, name: &str) -> Result<Option<ShapeInfo>, HostError> {
        Ok(self
            .memory_sheet(sheet)?
            .all_shapes()
            .find(|s| s.name.eq_ignore_ascii_case(name))
            .cloned())
    }

    fn add_shape(&mut self, sheet: &str, shape: &ShapeInfo) -> Result<(), HostError> {
        validate_shape(shape).map_err(HostError::InvalidArgument)?;
        let ws = self.memory_sheet_mut(sheet)?;
        if ws
            .all_shapes()
            .any(|s| s.name.eq_ignore_ascii_case(&shape.name))
        {
            return Err(HostError::InvalidArgument(format!(
                "shape '{}' already exists",
                shape.name
            )));
        }
        let name = ws.name.clone();
        ws.shapes.push(shape.clone());
        self.revision += 1;
        self.record_effect(
            "shape.add",
            format!("{name}!{}", shape.name),
            format!(
                "type={} {:.1}x{:.1}",
                shape.shape_type, shape.width, shape.height
            ),
        );
        Ok(())
    }

    fn update_shape(&mut self, sheet: &str, shape: &ShapeInfo) -> Result<(), HostError> {
        validate_shape(shape).map_err(HostError::InvalidArgument)?;
        let ws = self.memory_sheet_mut(sheet)?;
        let name = ws.name.clone();
        let existing = ws
            .shapes
            .iter_mut()
            .chain(ws.notes.values_mut().map(|n| &mut n.shape))
            .find(|s| s.name.eq_ignore_ascii_case(&shape.name))
            .ok_or_else(|| {
                HostError::InvalidArgument(format!("shape '{}' not found", shape.name))
            })?;
        if existing.shape_type == 4
            && (shape.shape_type != 4 || shape.text.len() > 32767 || shape.text.contains('\0'))
        {
            return Err(HostError::InvalidArgument("Invalid comment shape".into()));
        }
        existing.clone_from(shape);
        self.revision += 1;
        self.record_effect(
            "shape.update",
            format!("{name}!{}", shape.name),
            format!("visible={} title={}", shape.visible, shape.title),
        );
        Ok(())
    }

    fn delete_shape(&mut self, sheet: &str, name: &str) -> Result<(), HostError> {
        let ws = self.memory_sheet_mut(sheet)?;
        let sheet_name = ws.name.clone();
        if let Some((&addr, _)) = ws
            .notes
            .iter()
            .find(|(_, n)| n.shape.name.eq_ignore_ascii_case(name))
        {
            return self.delete_comment(sheet, addr);
        }
        let i = ws
            .shapes
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| HostError::InvalidArgument(format!("shape '{name}' not found")))?;
        ws.shapes.remove(i);
        self.revision += 1;
        self.record_effect("shape.delete", format!("{sheet_name}!{name}"), "");
        Ok(())
    }

    fn charts(&self, sheet: &str) -> Result<Vec<ChartInfo>, HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        Ok(self.charts.get(&name).cloned().unwrap_or_default())
    }

    fn add_chart(&mut self, sheet: &str, chart: &ChartInfo) -> Result<(), HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        validate_chart(chart).map_err(HostError::InvalidArgument)?;
        let list = self.charts.entry(name.clone()).or_default();
        if list
            .iter()
            .any(|existing| existing.name.eq_ignore_ascii_case(&chart.name))
        {
            return Err(HostError::InvalidArgument(format!(
                "chart object '{}' already exists",
                chart.name
            )));
        }
        list.push(chart.clone());
        self.revision += 1;
        self.record_effect(
            "chart.add",
            format!("{name}!{}", chart.name),
            format!(
                "type={} {:.1}x{:.1}",
                chart.chart_type, chart.width, chart.height
            ),
        );
        Ok(())
    }

    fn update_chart(&mut self, sheet: &str, chart: &ChartInfo) -> Result<(), HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        validate_chart(chart).map_err(HostError::InvalidArgument)?;
        let list = self.charts.entry(name.clone()).or_default();
        let Some(existing) = list
            .iter_mut()
            .find(|existing| existing.name.eq_ignore_ascii_case(&chart.name))
        else {
            return Err(HostError::InvalidArgument(format!(
                "chart object '{}' not found",
                chart.name
            )));
        };
        *existing = chart.clone();
        self.revision += 1;
        self.record_effect(
            "chart.update",
            format!("{name}!{}", chart.name),
            format!("type={} has_title={}", chart.chart_type, chart.has_title),
        );
        Ok(())
    }

    fn delete_chart(&mut self, sheet: &str, name: &str) -> Result<(), HostError> {
        let sheet_name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        let list = self.charts.entry(sheet_name.clone()).or_default();
        let before = list.len();
        list.retain(|chart| !chart.name.eq_ignore_ascii_case(name));
        if list.len() == before {
            return Err(HostError::InvalidArgument(format!(
                "chart object '{name}' not found"
            )));
        }
        self.revision += 1;
        self.record_effect("chart.delete", format!("{sheet_name}!{name}"), "");
        Ok(())
    }

    fn auto_filter(&self, sheet: &str) -> Result<Option<AutoFilterInfo>, HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        Ok(self.auto_filters.get(&name).cloned())
    }

    fn set_auto_filter(
        &mut self,
        sheet: &str,
        filter: Option<&AutoFilterInfo>,
    ) -> Result<(), HostError> {
        let name = self.sheets[self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
        .name
        .clone();
        if let Some(info) = filter {
            self.check_range(sheet, info.range)?;
            for criterion in &info.criteria {
                if criterion.field < 1 {
                    return Err(HostError::InvalidArgument(
                        "AutoFilter field must be >= 1".to_string(),
                    ));
                }
            }
            self.auto_filters.insert(name.clone(), info.clone());
            self.revision += 1;
            self.record_effect(
                "autofilter.set",
                format!("{name}!{}", info.range),
                format!("criteria={}", info.criteria.len()),
            );
        } else {
            self.auto_filters.remove(&name);
            self.revision += 1;
            self.record_effect("autofilter.clear", name, "");
        }
        Ok(())
    }

    fn sort_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        keys: &[SortKeySpec],
        has_header: bool,
    ) -> Result<(), HostError> {
        self.check_range(sheet, range)?;
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        let merges = &self.sheets[index].merges;
        if !merges.is_empty() && ranges::coordinates(range).any(|key| merges.contains_key(&key)) {
            return Err(HostError::InvalidArgument(
                "Cannot sort merged cells".into(),
            ));
        }
        let sheet_name = self.sheets[index].name.clone();
        let rows = range.row_count() as usize;
        let cols = range.col_count() as usize;
        if keys.is_empty() {
            return Err(HostError::InvalidArgument(
                "sort requires at least one key".to_string(),
            ));
        }
        for key in keys {
            if key.column_offset as usize >= cols {
                return Err(HostError::InvalidArgument(format!(
                    "sort key column offset {} outside range width {cols}",
                    key.column_offset
                )));
            }
        }
        let start_row = range.top_left().row();
        let start_col = range.top_left().col();
        let header_rows = usize::from(has_header);
        if header_rows >= rows && rows > 0 && has_header {
            return Err(HostError::InvalidArgument(
                "sort range has no data rows below header".to_string(),
            ));
        }
        let mut matrix: Vec<Vec<CellSnapshot>> = Vec::with_capacity(rows);
        for row_offset in 0..rows {
            let mut row_cells = Vec::with_capacity(cols);
            for col_offset in 0..cols {
                let row = start_row + row_offset as u32;
                let col = start_col + col_offset as u32;
                let snapshot = self.sheets[index]
                    .cells
                    .remove(&(row, col))
                    .unwrap_or_else(|| CellSnapshot::value(CellValue::Empty));
                row_cells.push(snapshot);
            }
            matrix.push(row_cells);
        }
        let body = &mut matrix[header_rows..];
        body.sort_by(|left, right| {
            for key in keys {
                let col = key.column_offset as usize;
                let ordering =
                    compare_cell_values(&left[col].value, &right[col].value, key.match_case);
                let ordering = if key.ascending {
                    ordering
                } else {
                    ordering.reverse()
                };
                if ordering != std::cmp::Ordering::Equal {
                    return ordering;
                }
            }
            std::cmp::Ordering::Equal
        });
        for (row_offset, row_cells) in matrix.into_iter().enumerate() {
            for (col_offset, snapshot) in row_cells.into_iter().enumerate() {
                let row = start_row + row_offset as u32;
                let col = start_col + col_offset as u32;
                let key = (row, col);
                if !matches!(snapshot.value, CellValue::Empty) || snapshot.formula.is_some() {
                    self.sheets[index].cells.insert(key, snapshot);
                }
            }
        }
        self.revision += 1;
        self.record_effect(
            "range.sort",
            format!("{sheet_name}!{range}"),
            format!("keys={} header={has_header}", keys.len()),
        );
        Ok(())
    }

    fn add_table(
        &mut self,
        sheet: &str,
        name: &str,
        range: RangeRef,
        has_header: bool,
    ) -> Result<TableInfo, HostError> {
        self.check_range(sheet, range)?;
        let sheet_name = self.sheets[self.sheet_index(sheet).unwrap()].name.clone();
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.len() > 255 || trimmed.contains('\0') {
            return Err(HostError::InvalidArgument(
                "table name must be 1..=255 characters".to_string(),
            ));
        }
        if self
            .tables
            .iter()
            .any(|table| table.name.eq_ignore_ascii_case(trimmed))
        {
            return Err(HostError::InvalidArgument(format!(
                "table '{trimmed}' already exists"
            )));
        }
        let mut columns = Vec::new();
        let top = range.top_left();
        let cols = range.col_count();
        for offset in 0..cols {
            let column_name = if has_header {
                self.sheets[self.sheet_index(sheet).unwrap()]
                    .cells
                    .get(&(top.row(), top.col() + offset))
                    .map(|cell| match &cell.value {
                        CellValue::Text(text) => text.clone(),
                        CellValue::Number(number) => format!("{number}"),
                        CellValue::Bool(flag) => flag.to_string(),
                        _ => String::new(),
                    })
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| format!("Column{}", offset + 1))
            } else {
                format!("Column{}", offset + 1)
            };
            columns.push(TableColumnInfo {
                name: column_name,
                index: offset as usize + 1,
                calculated_formula: None,
                totals_function: None,
            });
        }
        let info = TableInfo {
            name: trimmed.to_string(),
            sheet: sheet_name.clone(),
            range,
            has_header,
            has_totals: false,
            columns,
        };
        self.tables.push(info.clone());
        self.revision += 1;
        self.record_effect(
            "table.add",
            trimmed.to_string(),
            format!("{sheet_name}!{range} header={has_header}"),
        );
        Ok(info)
    }

    fn update_table(&mut self, table: &TableInfo) -> Result<(), HostError> {
        let Some(existing) = self
            .tables
            .iter_mut()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(&table.name))
        else {
            return Err(HostError::InvalidArgument(format!(
                "table '{}' not found",
                table.name
            )));
        };
        *existing = table.clone();
        self.revision += 1;
        self.record_effect(
            "table.update",
            table.name.clone(),
            format!("header={} totals={}", table.has_header, table.has_totals),
        );
        Ok(())
    }

    fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<(), HostError> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() || trimmed.len() > 255 || trimmed.contains('\0') {
            return Err(HostError::InvalidArgument(
                "table name must be 1..=255 characters".to_string(),
            ));
        }
        if self.tables.iter().any(|table| {
            table.name.eq_ignore_ascii_case(trimmed) && !table.name.eq_ignore_ascii_case(old_name)
        }) {
            return Err(HostError::InvalidArgument(format!(
                "table '{trimmed}' already exists"
            )));
        }
        let Some(table) = self
            .tables
            .iter_mut()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(old_name))
        else {
            return Err(HostError::InvalidArgument(format!(
                "table '{old_name}' not found"
            )));
        };
        table.name = trimmed.to_string();
        self.revision += 1;
        self.record_effect(
            "table.update",
            trimmed.to_string(),
            format!("renamed_from={old_name}"),
        );
        Ok(())
    }

    fn delete_table(&mut self, name: &str) -> Result<(), HostError> {
        let before = self.tables.len();
        self.tables
            .retain(|table| !table.name.eq_ignore_ascii_case(name));
        if self.tables.len() == before {
            return Err(HostError::InvalidArgument(format!(
                "table '{name}' not found"
            )));
        }
        self.revision += 1;
        self.record_effect("table.delete", name.to_string(), "");
        Ok(())
    }

    fn define_name_full(
        &mut self,
        name: &str,
        refers_to: &str,
        scope_sheet: Option<&str>,
        hidden: bool,
    ) -> Result<(), HostError> {
        if name.trim().is_empty() || refers_to.trim().is_empty() {
            return Err(HostError::InvalidArgument(
                "name and RefersTo must be non-empty".to_string(),
            ));
        }
        let scope = match scope_sheet {
            Some(sheet) => Some(
                self.sheets[self
                    .sheet_index(sheet)
                    .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?]
                .name
                .clone(),
            ),
            None => None,
        };
        if let Some(record) = self
            .names
            .iter_mut()
            .find(|item| item.matches(name, scope.as_deref()))
        {
            record.refers_to = refers_to.to_owned();
            record.hidden = hidden;
        } else {
            self.names.push(NameInfo {
                name: name.to_string(),
                refers_to: refers_to.to_string(),
                scope_sheet: scope.clone(),
                hidden,
            });
        }
        self.revision += 1;
        self.record_effect(
            "name.define",
            name.to_string(),
            format!(
                "scope={} hidden={hidden} refers_to={refers_to}",
                scope.unwrap_or_default()
            ),
        );
        Ok(())
    }

    fn used_bounds(&self, sheet: &str) -> Result<Option<(CellAddr, CellAddr)>, HostError> {
        let index = self
            .sheet_index(sheet)
            .ok_or_else(|| HostError::UnknownSheet(sheet.to_string()))?;
        let Some((&(r1, c1), _)) = self.sheets[index].cells.iter().next() else {
            return Ok(None);
        };
        let mut min_row = r1;
        let mut min_col = c1;
        let mut max_row = r1;
        let mut max_col = c1;
        for &(row, col) in self.sheets[index].cells.keys() {
            min_row = min_row.min(row);
            min_col = min_col.min(col);
            max_row = max_row.max(row);
            max_col = max_col.max(col);
        }
        let top_left = CellAddr::new(min_row, min_col)
            .map_err(|err| HostError::InvalidReference(err.to_string()))?;
        let bottom_right = CellAddr::new(max_row, max_col)
            .map_err(|err| HostError::InvalidReference(err.to_string()))?;
        Ok(Some((top_left, bottom_right)))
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
