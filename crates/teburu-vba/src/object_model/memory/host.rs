//! Workbook host operations for in-memory workbooks.

use super::{
    AutoFilterInfo, BTreeMap, BorderFormat, CellAddr, CellSnapshot, CellValue, ChartInfo,
    CommentInfo, ConditionalFormatRule, FontFormat, HostError, InteriorFormat, MemoryNote,
    MemoryWorkbook, NameInfo, ObjectEffect, ProtectionFlag, RangeRef, ShapeInfo, SheetProtection,
    SortKeySpec, TableInfo, ValidationRule, WindowInfo, WorkbookHost, WorkbookProtection,
    check_size, ranges, simple_evaluate, simple_worksheet_function, validate_chart, validate_shape,
};

impl WorkbookHost for MemoryWorkbook {
    fn clone_box(&self) -> Box<dyn WorkbookHost> {
        Box::new(self.clone())
    }

    fn local_edits(&mut self) -> Option<&mut MemoryWorkbook> {
        self.local_edits.then_some(self)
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

    fn cell_visible(&self, sheet: &str, addr: CellAddr) -> Result<bool, HostError> {
        Ok(!self
            .memory_sheet(sheet)?
            .filtered_rows
            .contains(&addr.row()))
    }
    fn filter_rows(&mut self, sheet: &str, rows: &[u32]) -> Result<(), HostError> {
        self.memory_sheet_mut(sheet)?.filtered_rows = rows.iter().copied().collect();
        self.revision += 1;
        self.record_effect(
            "advanced_filter.set",
            sheet.to_string(),
            format!("hidden={}", rows.len()),
        );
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
        self.replace_cells(sheet, changes)
    }

    fn set_range_values(
        &mut self,
        sheet: &str,
        start: CellAddr,
        values: &[Vec<CellValue>],
    ) -> Result<(), HostError> {
        self.write_values(sheet, start, values)
    }

    fn set_range_formulas(
        &mut self,
        sheet: &str,
        start: CellAddr,
        formulas: &[Vec<String>],
    ) -> Result<(), HostError> {
        self.write_formulas(sheet, start, formulas)
    }

    fn clear_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        clear_formats: bool,
    ) -> Result<(), HostError> {
        self.erase_range(sheet, range, clear_formats)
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

    fn rule_ranges(
        &self,
        sheet: &str,
        validation: bool,
        same: bool,
    ) -> Result<Vec<RangeRef>, HostError> {
        self.select_rules(sheet, validation, same)
    }
    fn validation(
        &self,
        sheet: &str,
        range: RangeRef,
    ) -> Result<Option<ValidationRule>, HostError> {
        let name = self.canonical_sheet(sheet)?;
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
        let name = self.canonical_sheet(sheet)?;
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
        let name = self.canonical_sheet(sheet)?;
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
        let name = self.canonical_sheet(sheet)?;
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
        let name = self.canonical_sheet(sheet)?;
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
        let ws = self.memory_sheet(sheet)?;
        let grouped = ws.grouped_names();
        Ok(ws
            .all_shapes()
            .filter(|s| !grouped.contains(s.name.as_str()))
            .cloned()
            .collect())
    }
    fn group_shapes(&mut self, sheet: &str, names: &[String]) -> Result<String, HostError> {
        self.join_shapes(sheet, names)
    }
    fn group_items(
        &mut self,
        sheet: &str,
        name: &str,
        ungroup: bool,
    ) -> Result<Vec<String>, HostError> {
        self.members(sheet, name, ungroup)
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
        ws.remove_drawing(i)?;
        self.revision += 1;
        self.record_effect("shape.delete", format!("{sheet_name}!{name}"), "");
        Ok(())
    }

    fn charts(&self, sheet: &str) -> Result<Vec<ChartInfo>, HostError> {
        let name = self.canonical_sheet(sheet)?;
        Ok(self.charts.get(&name).cloned().unwrap_or_default())
    }

    fn add_chart(&mut self, sheet: &str, chart: &ChartInfo) -> Result<(), HostError> {
        let name = self.canonical_sheet(sheet)?;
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
        let name = self.canonical_sheet(sheet)?;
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
        let name = self.canonical_sheet(sheet)?;
        Ok(self.auto_filters.get(&name).cloned())
    }

    fn set_auto_filter(
        &mut self,
        sheet: &str,
        filter: Option<&AutoFilterInfo>,
    ) -> Result<(), HostError> {
        self.apply_filter(sheet, filter)
    }

    fn sort_range(
        &mut self,
        sheet: &str,
        range: RangeRef,
        keys: &[SortKeySpec],
        has_header: bool,
    ) -> Result<(), HostError> {
        self.sort_rows(sheet, range, keys, has_header)
    }

    fn add_table(
        &mut self,
        sheet: &str,
        name: &str,
        range: RangeRef,
        has_header: bool,
    ) -> Result<TableInfo, HostError> {
        self.create_table(sheet, name, range, has_header)
    }

    fn update_table(&mut self, table: &TableInfo) -> Result<(), HostError> {
        self.replace_table(table)
    }

    fn rename_table(&mut self, old_name: &str, new_name: &str) -> Result<(), HostError> {
        self.change_table_name(old_name, new_name)
    }

    fn delete_table(&mut self, name: &str) -> Result<(), HostError> {
        self.remove_table(name)
    }

    fn define_name_full(
        &mut self,
        name: &str,
        refers_to: &str,
        scope_sheet: Option<&str>,
        hidden: bool,
    ) -> Result<(), HostError> {
        self.store_defined_name(name, refers_to, scope_sheet, hidden)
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
