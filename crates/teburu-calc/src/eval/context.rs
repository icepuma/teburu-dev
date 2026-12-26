use super::{
    Array, ArrayError, BTreeSet, CalcEnvironment, CallArg, CellAddr, CellContent, DateSystem,
    Diagnostic, DiagnosticCategory, DiagnosticLocation, DynamicReferenceTrace, EvalError,
    Evaluator, ExcelError, FunctionContext, Locale, RangeRef, Reference, Severity, SheetId, Value,
    Workbook, normalize_range,
};

impl FunctionContext for Evaluator<'_> {
    fn evaluate(&mut self, arg: &CallArg<'_>) -> Result<Value, EvalError> {
        match arg {
            CallArg::Missing => Ok(Value::Missing),
            CallArg::Value(value) => Ok(value.clone()),
            CallArg::Lazy(expr) => self.eval_expr(expr),
        }
    }

    fn evaluate_value(&mut self, arg: &CallArg<'_>) -> Result<Value, EvalError> {
        let value = self.evaluate(arg)?;
        self.deref_final(value)
    }

    fn consume_fuel(&mut self, steps: u64) -> Result<(), EvalError> {
        self.fuel.consume(steps)
    }

    fn locale(&self) -> &Locale {
        self.environment.locale()
    }

    fn date_system(&self) -> DateSystem {
        self.workbook.calc_settings().date_system()
    }

    fn workbook(&self) -> &Workbook {
        self.workbook
    }

    fn current_sheet_id(&self) -> &SheetId {
        &self.current_sheet_id
    }

    fn current_sheet_name(&self) -> &str {
        &self.current_sheet_name
    }

    fn current_address(&self) -> Option<CellAddr> {
        self.current_anchor
    }

    fn cell_value(&mut self, sheet_id: &SheetId, addr: CellAddr) -> Result<Value, EvalError> {
        self.eval_cell_inner(sheet_id, addr)
    }

    fn is_formula_cell(&self, sheet_id: &SheetId, addr: CellAddr) -> bool {
        self.workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr))
            .as_deref()
            .and_then(|cell| cell.formula())
            .is_some()
    }

    fn cell_formula_mentions(
        &self,
        sheet_id: &SheetId,
        addr: CellAddr,
        function_names: &[&str],
    ) -> bool {
        self.workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr))
            .as_deref()
            .and_then(|cell| cell.formula())
            .is_some_and(|formula| {
                teburu_formula::lexer::formula_mentions_function(formula.raw_text(), function_names)
            })
    }

    fn formula_text(&self, sheet_id: &SheetId, addr: CellAddr) -> Option<String> {
        self.workbook
            .sheet(sheet_id)
            .and_then(|sheet| sheet.data().get_compact(addr))
            .as_deref()
            .and_then(|cell| cell.formula())
            .map(|formula| formula.raw_text().to_owned())
    }

    fn reference_to_array(&mut self, reference: &Reference) -> Result<Array, EvalError> {
        self.reference_to_array_inner(reference)
    }

    fn make_array(&self, rows: usize, cols: usize, values: Vec<Value>) -> Result<Array, EvalError> {
        match Array::new_bounded(rows, cols, values, self.limits.max_array_cells) {
            Ok(array) => Ok(array),
            Err(ArrayError::LimitExceeded { cells, limit }) => {
                Err(EvalError::ArrayLimitExceeded { cells, limit })
            }
            Err(_) => Ok(Array::single(Value::Error(ExcelError::Value))),
        }
    }

    fn call_lambda(&mut self, callable: &Value, args: Vec<Value>) -> Result<Value, EvalError> {
        self.invoke_lambda(callable, &args)
    }

    fn environment(&self) -> &dyn CalcEnvironment {
        self.environment
    }

    fn environment_mut(&mut self) -> &mut dyn CalcEnvironment {
        self.environment
    }

    fn capability(&self, name: &str) -> Option<String> {
        self.environment.capability(name)
    }

    fn record_capability_issue(&mut self, function: &str, capability: &str) {
        let location = match self.current_anchor {
            Some(addr) => DiagnosticLocation::sheet_cell(self.current_sheet_name.clone(), addr),
            None => DiagnosticLocation::sheet(self.current_sheet_name.clone()),
        };
        self.diagnostics.push(Diagnostic::new(
            crate::error::DIAG_CAPABILITY_UNAVAILABLE,
            Severity::Warning,
            DiagnosticCategory::Capability,
            format!(
                "function {function} needs host capability '{capability}', which is unavailable or denied"
            ),
            location,
        ));
    }

    fn max_array_cells(&self) -> u64 {
        self.limits.max_array_cells
    }

    fn record_dynamic_reference(&mut self, function: &str, reference: &Reference) {
        let function_name = function.to_ascii_uppercase();
        let Some(key) = self.current_trace_key() else {
            return;
        };
        for area in reference.areas() {
            let trace = DynamicReferenceTrace {
                function: function_name.clone(),
                sheet_id: area.sheet_id.clone(),
                sheet_name: area.sheet_name.clone(),
                bounds: normalize_range(area.bounds),
            };
            let entry = self.dynamic_references.entry(key.clone()).or_default();
            if !entry.contains(&trace) {
                if self.dynamic_edge_count >= self.max_dynamic_edges {
                    self.dynamic_truncated = true;
                } else {
                    entry.insert(trace.clone());
                    self.dynamic_edge_count += 1;
                }
            }
            self.trace_push_dynamic(trace);
        }
    }

    fn wants_reference(&self) -> bool {
        self.wants_reference
    }

    fn resolve_reference_text(&mut self, text: &str) -> Result<Value, EvalError> {
        self.resolve_reference_text_inner(text)
    }

    fn indexed_position(
        &mut self,
        area: &crate::value::Area,
        horizontal: bool,
        key: &Value,
        approximate: bool,
        table_read: bool,
    ) -> Option<usize> {
        self.find_key(area, horizontal, key, approximate, table_read)
    }

    fn indexed_sum_if(
        &mut self,
        criteria_area: &crate::value::Area,
        sum_area: &crate::value::Area,
        key: &Value,
    ) -> Option<f64> {
        self.sum_if_indexed(criteria_area, sum_area, key)
    }

    fn eval_criteria_aggregate(
        &mut self,
        op: crate::registry::CriteriaAggregateOp,
        target: Option<&crate::value::Area>,
        pairs: &[(&crate::value::Area, &crate::criteria::Criteria)],
        omitted_blanks: u64,
    ) -> Result<Option<Value>, EvalError> {
        self.eval_criteria_aggregate_inner(op, target, pairs, omitted_blanks)
    }

    fn stored_dot_product(&mut self, left: &Reference, right: &Reference) -> Option<f64> {
        let (a, b) = (left.single_area()?, right.single_area()?);
        let n = a.bounds.cell_count();
        if a.bounds.row_count() != b.bounds.row_count()
            || a.bounds.col_count() != b.bounds.col_count()
            || n > self.limits.max_array_cells
            || n * 3 > self.remaining_fuel()
            || !self.is_stable(a)
            || !self.is_stable(b)
        {
            return None;
        }
        let left = self
            .workbook
            .sheet(&a.sheet_id)?
            .data()
            .iter_range_compact(a.bounds);
        let right = self
            .workbook
            .sheet(&b.sheet_id)?
            .data()
            .iter_range_compact(b.bounds);
        let mut total = 0.;
        let mut count = 0;
        for ((_, x), (_, y)) in left.zip(right) {
            let (
                CellContent::Value(teburu_core::CellValue::Number(x)),
                CellContent::Value(teburu_core::CellValue::Number(y)),
            ) = (x.content(), y.content())
            else {
                return None;
            };
            total += x * y;
            count += 1;
        }
        // Sparse iterators omit gaps. Only dense ranges have matching positions.
        if count != n {
            return None;
        }
        // Charge both arrays and the multiplication loop even without allocating.
        self.fuel.consume(3 * n).ok()?;
        Some(total)
    }

    fn stored_sum(&mut self, reference: &Reference) -> Result<Option<f64>, EvalError> {
        // Adding negative zero does not change any number.
        const SKIPPED: f64 = -0.0;
        let Some(area) = reference.single_area() else {
            return Ok(None);
        };
        if !self.is_stable(area) {
            return Ok(None);
        }
        let Some(sheet) = self.workbook.sheet(&area.sheet_id) else {
            return Ok(None);
        };
        if !self.trace_covers(area) {
            return Ok(None);
        }
        let mut bounds = area.bounds;
        let mut sum = -0.0;
        let mut count = 0u64;
        // Only append complete rows. This preserves the order of floating point additions.
        // Keep independent ordered prefixes for interleaved subtotal columns.
        let slot = self.sums.iter().position(|(old, _, _)| {
            old.sheet_id == area.sheet_id
                && old.bounds.top_left() == bounds.top_left()
                && old.bounds.bottom_right().col() == bounds.bottom_right().col()
        });
        if let Some((old, total, cells)) = slot.and_then(|i| self.sums.get(i))
            && old.bounds.bottom_right().row() <= bounds.bottom_right().row()
        {
            if let Some((_, p)) = &mut self.profile {
                p.sum_hits += 1;
            }
            if old.bounds == bounds {
                self.fuel.consume(2 * cells)?;
                return Ok(Some(*total));
            }
            sum = *total;
            count = *cells;
            let Ok(tail) =
                CellAddr::new(old.bounds.bottom_right().row() + 1, bounds.top_left().col())
                    .and_then(|start| RangeRef::from_addrs(start, bounds.bottom_right()))
            else {
                return Ok(None);
            };
            bounds = tail;
        }
        for (addr, cell) in sheet.data().iter_range_compact(bounds) {
            // SUM skips text, Boolean values and blanks in a range. An error needs
            // the ordinary read. So does a pending formula. Never read a file cache.
            sum += match cell.content() {
                CellContent::Value(teburu_core::CellValue::Number(n)) => *n,
                CellContent::Value(teburu_core::CellValue::Error(_)) => return Ok(None),
                CellContent::Value(_) => SKIPPED,
                CellContent::Formula(_) => {
                    match self.scheduled_value(&(area.sheet_id.clone(), addr)) {
                        Some(Value::Number(n)) => *n,
                        Some(Value::Text(_) | Value::Bool(_) | Value::Empty) => SKIPPED,
                        _ => return Ok(None),
                    }
                }
            };
            count += 1;
        }
        // The slow path charges once for each populated coordinate and once for its value.
        self.fuel.consume(2 * count)?;
        if let Some(i) = slot {
            self.sums[i] = (area.clone(), sum, count);
        } else {
            if self.sums.len() == 32 {
                self.sums.remove(0);
            }
            self.sums.push((area.clone(), sum, count));
        }
        Ok(Some(sum))
    }

    fn populated_cells_in_reference(&self, reference: &Reference) -> Vec<(SheetId, CellAddr)> {
        if self.spill_child_values.is_empty()
            && self.known_spill_owner.is_empty()
            && self.overlays.is_empty()
            && self.cycle_overrides.is_empty()
            && let Some(area) = reference.single_area()
        {
            let Some(sheet) = self.workbook.sheet(&area.sheet_id) else {
                return Vec::new();
            };
            return sheet
                .data()
                .keys_range(area.bounds)
                .map(|addr| (area.sheet_id.clone(), addr))
                .collect();
        }
        let mut targets = BTreeSet::new();
        for area in reference.areas() {
            if let Some(sheet) = self.workbook.sheet(&area.sheet_id) {
                for addr in sheet.data().keys_range(area.bounds) {
                    targets.insert((area.sheet_id.clone(), addr));
                }
            }
            let (start, end) = (area.top_left(), area.bottom_right());
            if start > end {
                continue;
            }
            let rows = (area.sheet_id.clone(), start)..=(area.sheet_id.clone(), end);
            for cells in [
                &self.spill_child_values,
                &self.overlays,
                &self.cycle_overrides,
            ] {
                targets.extend(
                    cells
                        .range(rows.clone())
                        .filter(|(key, _)| area.bounds.contains(key.1))
                        .map(|(key, _)| key.clone()),
                );
            }
            // A spill of the previous pass can still be pending in this one.
            targets.extend(
                self.known_spill_owner
                    .range(rows)
                    .filter(|(key, _)| area.bounds.contains(key.1))
                    .map(|(key, _)| key.clone()),
            );
        }
        targets.into_iter().collect()
    }
}
