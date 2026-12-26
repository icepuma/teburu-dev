use super::{
    CellAddr, CellContent, CellKey, CellRef, DIAG_CYCLE, DIAG_SPILL_LIMIT, DIAG_SPILL_OBSTRUCTED,
    DynamicReferenceTrace, EvalError, Evaluator, ExcelError, FormulaContext, MAX_COLS, MAX_ROWS,
    PrecedentTrace, RangeRef, Reference, Severity, SheetId, SpillInfo, SpillStatus, Value,
};

impl Evaluator<'_> {
    pub(super) fn finish_formula_value(
        &mut self,
        key: &CellKey,
        context: FormulaContext,
        sheet_name: &str,
        raw_result: Result<Value, EvalError>,
    ) -> Result<Value, EvalError> {
        let value = raw_result?;
        let value = self.deref_final(value)?;
        if self.spill_enabled && context == FormulaContext::DynamicArray {
            self.materialize_spill(key, sheet_name, value)
        } else {
            Ok(value)
        }
    }

    pub(super) fn current_trace_key(&self) -> Option<CellKey> {
        if let Some(key) = self.trace_stack.last() {
            return Some(key.clone());
        }
        self.current_anchor
            .map(|anchor| (self.current_sheet_id.clone(), anchor))
            // A defined name has no anchor. Its references belong to the cell.
            .or_else(|| self.cell_stack.last().cloned())
    }

    pub(super) fn trace_push_precedent(&mut self, precedent: PrecedentTrace) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(key) = self.current_trace_key() else {
            return;
        };
        let limit = self.max_trace_entries;
        if !self.trace_cells.contains_key(&key) && self.trace_cells.len() >= limit {
            self.trace_truncated = true;
            return;
        }
        let trace = self.trace_cells.entry(key).or_default();
        if trace.precedents.len() >= limit {
            trace.truncated = true;
            self.trace_truncated = true;
            return;
        }
        if !trace.precedents.contains(&precedent) {
            trace.precedents.push(precedent);
        }
    }

    pub(super) fn trace_push_dynamic(&mut self, reference: DynamicReferenceTrace) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(key) = self.current_trace_key() else {
            return;
        };
        let limit = self.max_trace_entries;
        if !self.trace_cells.contains_key(&key) && self.trace_cells.len() >= limit {
            self.trace_truncated = true;
            return;
        }
        let trace = self.trace_cells.entry(key).or_default();
        if trace.dynamic_references.len() >= limit {
            trace.truncated = true;
            self.trace_truncated = true;
            return;
        }
        if !trace.dynamic_references.contains(&reference) {
            trace.dynamic_references.push(reference);
        }
    }

    pub(super) fn trace_push_spill_reference(&mut self, anchor: CellKey) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(key) = self.current_trace_key() else {
            return;
        };
        let limit = self.max_trace_entries;
        if !self.trace_cells.contains_key(&key) && self.trace_cells.len() >= limit {
            self.trace_truncated = true;
            return;
        }
        let trace = self.trace_cells.entry(key).or_default();
        if trace.spill_references.len() >= limit {
            trace.truncated = true;
            self.trace_truncated = true;
            return;
        }
        if !trace.spill_references.contains(&anchor) {
            trace.spill_references.push(anchor);
        }
    }

    fn trace_set_spill_owner(&mut self, owner: CellKey) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(key) = self.current_trace_key() else {
            return;
        };
        if key == owner {
            return;
        }
        let limit = self.max_trace_entries;
        if !self.trace_cells.contains_key(&key) && self.trace_cells.len() >= limit {
            self.trace_truncated = true;
            return;
        }
        if let Some(trace) = self.trace_cells.get_mut(&key) {
            trace.spill_owner = Some(owner);
        }
    }

    pub(super) fn record_precedent_of_reference(&mut self, reference: &Reference) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        for area in reference.areas() {
            self.trace_push_precedent(PrecedentTrace {
                sheet_id: area.sheet_id.clone(),
                sheet_name: area.sheet_name.clone(),
                bounds: area.bounds,
            });
        }
    }

    fn record_precedent_cell(&mut self, sheet_id: &SheetId, addr: CellAddr) {
        if !self.trace_enabled || self.max_trace_entries == 0 {
            return;
        }
        let Some(caller) = self.trace_stack.last() else {
            return;
        };
        if let Some(trace) = self.trace_cells.get(caller) {
            if trace.precedents.len() >= self.max_trace_entries {
                self.trace_truncated = true;
                return;
            }
            if trace
                .precedents
                .iter()
                .any(|p| p.sheet_id == *sheet_id && p.bounds.contains(addr))
            {
                return;
            }
        }
        let key = (sheet_id.clone(), addr);
        if caller == &key {
            return;
        }
        let Some(sheet_name) = self
            .workbook
            .sheet(sheet_id)
            .map(|sheet| sheet.name().as_str().to_owned())
        else {
            return;
        };
        let bounds = RangeRef::single(CellRef::new(addr));
        self.trace_push_precedent(PrecedentTrace {
            sheet_id: sheet_id.clone(),
            sheet_name,
            bounds,
        });
    }

    pub(super) fn clear_spill_for_anchor(&mut self, anchor: &CellKey) {
        // Every spilled cell lies in the bounds stored for its anchor.
        let Some(info) = self.spill_anchors.remove(anchor) else {
            return;
        };
        if info.status != SpillStatus::Spilled {
            return;
        }
        let (start, end) = (info.bounds.top_left(), info.bounds.bottom_right());
        for row in start.row()..=end.row() {
            for col in start.col()..=end.col() {
                let Ok(addr) = CellAddr::new(row, col) else {
                    continue;
                };
                let child = (anchor.0.clone(), addr);
                if self.spill_child_owner.get(&child) == Some(anchor) {
                    self.spill_child_owner.remove(&child);
                    self.spill_child_values.remove(&child);
                }
            }
        }
    }

    fn spill_obstruction(&self, anchor: &CellKey, addr: CellAddr) -> Option<CellAddr> {
        let key = (anchor.0.clone(), addr);
        if self.overlays.contains_key(&key) {
            return Some(addr);
        }
        if self.spill_child_owner.contains_key(&key) {
            return Some(addr);
        }
        if let Some(sheet) = self.workbook.sheet(&anchor.0)
            && let Some(cell) = sheet.data().get_compact(addr)
        {
            match cell.content() {
                CellContent::Formula(_) => return Some(addr),
                CellContent::Value(value)
                    if !matches!(value, teburu_core::value::CellValue::Empty) =>
                {
                    let owns_cached_spill = anchor.1 != addr
                        && sheet
                            .data()
                            .get_compact(anchor.1)
                            .as_deref()
                            .and_then(|c| c.formula())
                            .is_some_and(|f| {
                                matches!(
                                    f.kind(),
                                    teburu_core::sheet::FormulaKind::DynamicArray {
                                        range: Some(imported)
                                    } if imported.contains(addr)
                                )
                            });
                    if !owns_cached_spill {
                        return Some(addr);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn materialize_spill(
        &mut self,
        key: &CellKey,
        sheet_name: &str,
        value: Value,
    ) -> Result<Value, EvalError> {
        let Value::Array(array) = value else {
            return Ok(value);
        };
        let anchor = key.1;
        let rows = u32::try_from(array.rows()).unwrap_or(u32::MAX);
        let cols = u32::try_from(array.cols()).unwrap_or(u32::MAX);
        let anchor_bounds = RangeRef::single(CellRef::new(anchor));
        let end_row_u64 = u64::from(anchor.row())
            .saturating_add(u64::from(rows))
            .saturating_sub(1);
        let end_col_u64 = u64::from(anchor.col())
            .saturating_add(u64::from(cols))
            .saturating_sub(1);
        if end_row_u64 > u64::from(MAX_ROWS) || end_col_u64 > u64::from(MAX_COLS) {
            let info = SpillInfo {
                sheet_id: key.0.clone(),
                sheet_name: sheet_name.to_owned(),
                anchor,
                bounds: anchor_bounds,
                rows,
                cols,
                status: SpillStatus::Obstructed,
                obstructed_by: None,
            };
            self.spill_anchors.insert(key.clone(), info);
            self.push_diag(
                DIAG_SPILL_OBSTRUCTED,
                Severity::Error,
                format!("spill range at {anchor} ({rows}x{cols}) extends beyond worksheet bounds"),
            );
            return Ok(Value::Error(ExcelError::Spill));
        }
        let end_row = u32::try_from(end_row_u64).unwrap_or(MAX_ROWS);
        let end_col = u32::try_from(end_col_u64).unwrap_or(MAX_COLS);
        let Some(end_addr) = CellAddr::new(end_row, end_col).ok() else {
            return Ok(Value::Error(ExcelError::Spill));
        };
        let bounds = if rows == 1 && cols == 1 {
            anchor_bounds
        } else {
            match RangeRef::from_addrs(anchor, end_addr) {
                Ok(bounds) => bounds,
                Err(_) => anchor_bounds,
            }
        };
        let mut obstruction: Option<CellAddr> = None;
        'outer: for row in anchor.row()..=end_row {
            for col in anchor.col()..=end_col {
                if row == anchor.row() && col == anchor.col() {
                    continue;
                }
                let Ok(addr) = CellAddr::new(row, col) else {
                    obstruction = Some(anchor);
                    break 'outer;
                };
                if let Some(obs) = self.spill_obstruction(key, addr) {
                    obstruction = Some(obs);
                    break 'outer;
                }
            }
        }
        if let Some(obstructed_by) = obstruction {
            let info = SpillInfo {
                sheet_id: key.0.clone(),
                sheet_name: sheet_name.to_owned(),
                anchor,
                bounds,
                rows,
                cols,
                status: SpillStatus::Obstructed,
                obstructed_by: Some(obstructed_by),
            };
            self.spill_anchors.insert(key.clone(), info);
            self.push_diag(
                DIAG_SPILL_OBSTRUCTED,
                Severity::Error,
                format!("spill range at {anchor} is obstructed by cell {obstructed_by}"),
            );
            return Ok(Value::Error(ExcelError::Spill));
        }
        let children = u64::from(rows)
            .saturating_mul(u64::from(cols))
            .saturating_sub(1);
        if (self.spill_child_owner.len() as u64).saturating_add(children) > self.spill_budget {
            let info = SpillInfo {
                sheet_id: key.0.clone(),
                sheet_name: sheet_name.to_owned(),
                anchor,
                bounds,
                rows,
                cols,
                status: SpillStatus::LimitExceeded,
                obstructed_by: None,
            };
            self.spill_anchors.insert(key.clone(), info);
            self.push_diag(
                DIAG_SPILL_LIMIT,
                Severity::Error,
                format!(
                    "spill at {anchor} requires {children} child cells beyond the configured spill budget"
                ),
            );
            return Ok(Value::Error(ExcelError::Spill));
        }
        let anchor_value = array.get(0, 0).cloned().unwrap_or(Value::Empty);
        for row in 0..array.rows() {
            for col in 0..array.cols() {
                if row == 0 && col == 0 {
                    continue;
                }
                let Ok(row_delta) = u32::try_from(row) else {
                    continue;
                };
                let Ok(col_delta) = u32::try_from(col) else {
                    continue;
                };
                let Some(child_row) = anchor.row().checked_add(row_delta) else {
                    continue;
                };
                let Some(child_col) = anchor.col().checked_add(col_delta) else {
                    continue;
                };
                let Ok(child_addr) = CellAddr::new(child_row, child_col) else {
                    continue;
                };
                let child_key = (key.0.clone(), child_addr);
                let child_value = array.get(row, col).cloned().unwrap_or(Value::Empty);
                self.cache_remove(&child_key);
                self.spill_child_owner
                    .insert(child_key.clone(), key.clone());
                self.spill_child_values.insert(child_key, child_value);
            }
        }
        self.spill_anchors.insert(
            key.clone(),
            SpillInfo {
                sheet_id: key.0.clone(),
                sheet_name: sheet_name.to_owned(),
                anchor,
                bounds,
                rows,
                cols,
                status: SpillStatus::Spilled,
                obstructed_by: None,
            },
        );
        Ok(anchor_value)
    }

    fn cache_remove(&mut self, key: &CellKey) {
        self.cell_cache.remove(key);
    }

    pub(super) fn eval_cell_inner(
        &mut self,
        sheet_id: &SheetId,
        addr: CellAddr,
    ) -> Result<Value, EvalError> {
        if self.overlays.is_empty()
            && self.cycle_overrides.is_empty()
            && self.spill_child_values.is_empty()
            && self.known_spill_owner.is_empty()
            && (!self.trace_enabled || self.max_trace_entries == 0)
        {
            let cell = self
                .workbook
                .sheet(sheet_id)
                .and_then(|sheet| sheet.data().get_compact(addr));
            match cell.as_deref().map(teburu_core::Cell::content) {
                None => {
                    self.fuel.consume(1)?;
                    return Ok(Value::Empty);
                }
                Some(CellContent::Value(value)) => {
                    self.fuel.consume(1)?;
                    return Ok(Value::from(value.clone()));
                }
                Some(CellContent::Formula(_)) => {}
            }
        }
        let key = (sheet_id.clone(), addr);
        if let Some(value) = self.overlays.get(&key) {
            return Ok(value.clone());
        }
        if let Some(value) = self.cycle_overrides.get(&key) {
            self.fuel.consume(1)?;
            return Ok(value.clone());
        }
        if let Some(value) = self.spill_child_values.get(&key).cloned() {
            self.fuel.consume(1)?;
            self.record_precedent_cell(sheet_id, addr);
            if let Some(owner) = self.spill_child_owner.get(&key).cloned() {
                self.trace_set_spill_owner(owner);
            }
            return Ok(value);
        }
        if let Some(value) = self
            .scheduled_value(&key)
            .or_else(|| self.cell_cache.get(&key))
            .cloned()
        {
            self.fuel.consume(1)?;
            if self.cycle_overrides.contains_key(&key) {
                return Ok(value);
            }
            self.record_precedent_cell(sheet_id, addr);
            return Ok(value);
        }
        if let Some(owner) = self.known_spill_owner.get(&key).cloned()
            && owner != key
            && !self.cell_stack_set.contains(&owner)
        {
            let _ = self.eval_cell_inner(&owner.0, owner.1)?;
            if let Some(value) = self.spill_child_values.get(&key).cloned() {
                self.fuel.consume(1)?;
                self.record_precedent_cell(sheet_id, addr);
                self.trace_set_spill_owner(owner);
                return Ok(value);
            }
            if let Some(value) = self.cell_cache.get(&key).cloned() {
                self.fuel.consume(1)?;
                self.record_precedent_cell(sheet_id, addr);
                return Ok(value);
            }
        }
        if self.cell_stack_set.contains(&key) {
            let message = format!(
                "circular reference detected at {} on sheet {}",
                addr,
                self.workbook
                    .sheet(sheet_id)
                    .map_or("<unknown>", |sheet| sheet.name().as_str())
            );
            self.push_diag(DIAG_CYCLE, Severity::Error, message);
            return Ok(Value::Error(ExcelError::Ref));
        }
        let limit = self.cell_depth_limit();
        if self.cell_stack.len() >= limit as usize {
            return Err(EvalError::RecursionLimitExceeded { limit });
        }
        self.fuel.consume(1)?;
        self.record_precedent_cell(sheet_id, addr);
        let cell = self
            .workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr));
        let value = match cell.as_deref().map(teburu_core::Cell::content) {
            None => Value::Empty,
            Some(CellContent::Value(value)) => Value::from(value.clone()),
            Some(CellContent::Formula(formula)) => {
                self.cell_stack.push(key.clone());
                self.cell_stack_set.insert(key.clone());
                let result = self.eval_formula_cell(sheet_id, addr, formula.raw_text());
                self.cell_stack.pop();
                self.cell_stack_set.remove(&key);
                result?
            }
        };
        if !self.cycle_overrides.contains_key(&key) {
            self.cell_cache.insert(key, value.clone());
        }
        Ok(value)
    }
}
