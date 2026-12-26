use super::{
    BTreeMap, BTreeSet, BindingConstraints, BindingShape, BindingType, CellAddr, CellInput,
    InputBatchOutcome, InputBinding, InputRollback, InputValue, RecalcMode, ResolvedTarget,
    Revision, RuntimeError, SheetId, SheetKind, WorkbookRuntime, convert_input_to_cells,
    input_value_size_bytes,
};

type DirectInputMap = BTreeMap<(SheetId, CellAddr), InputValue>;

impl WorkbookRuntime {
    pub(super) fn validate_named_input(
        &self,
        binding: &InputBinding,
        target: &ResolvedTarget,
        value: &InputValue,
    ) -> Result<(), RuntimeError> {
        let size = input_value_size_bytes(value);
        if size > self.options.limits.max_input_bytes {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_input_bytes",
                actual: size,
                maximum: self.options.limits.max_input_bytes,
            });
        }
        if !binding.overwrite.allows_formula_overwrite()
            && let Some(sheet) = self.base.workbook().sheet(&target.sheet_id)
        {
            for (addr, cell) in sheet.data().iter_range_compact(target.range) {
                if cell.formula().is_some() {
                    return Err(RuntimeError::FormulaProtected {
                        input: binding.name.clone(),
                        sheet: target.sheet_name.clone(),
                        cell: addr,
                    });
                }
            }
        }
        convert_input_to_cells(
            value,
            &binding.value_type,
            &binding.shape,
            &binding.constraints,
            target.rows,
            target.cols,
            self.date_system(),
            self.options.limits.max_array_cells,
        )
        .map_err(|error| RuntimeError::InputConversion {
            input: binding.name.clone(),
            error,
        })?;
        Ok(())
    }

    pub(super) fn validate_non_workbook_input(
        &self,
        binding: &InputBinding,
        value: &InputValue,
    ) -> Result<(), RuntimeError> {
        let size = input_value_size_bytes(value);
        if size > self.options.limits.max_input_bytes {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_input_bytes",
                actual: size,
                maximum: self.options.limits.max_input_bytes,
            });
        }
        if let crate::binding::BindingTarget::FileInput {
            media_types,
            max_bytes,
            ..
        } = &binding.target
        {
            let InputValue::Blob(blob) = value else {
                return Err(RuntimeError::InputConversion {
                    input: binding.name.clone(),
                    error: crate::errors::ConversionError::TypeMismatch {
                        expected: "blob".to_owned(),
                        actual: value.kind_name(),
                    },
                });
            };
            let blob_size = u64::try_from(blob.data.len()).unwrap_or(u64::MAX);
            if let Some(limit) = max_bytes
                && blob_size > *limit
            {
                return Err(RuntimeError::InputConversion {
                    input: binding.name.clone(),
                    error: crate::errors::ConversionError::BlobTooLarge {
                        size: blob_size,
                        limit: *limit,
                    },
                });
            }
            if !media_types.is_empty() {
                let accepted = blob.media_type.as_ref().is_some_and(|media| {
                    media_types
                        .iter()
                        .any(|allowed| allowed.eq_ignore_ascii_case(media))
                });
                if !accepted {
                    return Err(RuntimeError::InputConversion {
                        input: binding.name.clone(),
                        error: crate::errors::ConversionError::constraint(
                            "media_type",
                            format!(
                                "blob media type {:?} is not one of {media_types:?}",
                                blob.media_type
                            ),
                        ),
                    });
                }
            }
            return Ok(());
        }
        crate::value::validate_input_value(
            value,
            &binding.value_type,
            &binding.shape,
            &binding.constraints,
            self.date_system(),
        )
        .map_err(|error| RuntimeError::InputConversion {
            input: binding.name.clone(),
            error,
        })
    }

    pub(super) fn validate_direct_inputs(
        &self,
        workbook: &teburu_core::workbook::Workbook,
        direct_inputs: &BTreeMap<(SheetId, CellAddr), InputValue>,
        unknown_sheet_context: &str,
    ) -> Result<(), RuntimeError> {
        let system = workbook.calc_settings().date_system();
        for ((sheet_id, addr), value) in direct_inputs {
            let sheet = workbook
                .sheet(sheet_id)
                .ok_or_else(|| RuntimeError::InvalidState {
                    reason: format!("{unknown_sheet_context} {sheet_id}"),
                })?;
            if sheet.kind() != SheetKind::Worksheet {
                return Err(RuntimeError::InvalidState {
                    reason: format!(
                        "sheet {:?} is not a worksheet for direct cell input",
                        sheet.name().as_str()
                    ),
                });
            }
            if let Some(cell) = sheet.data().get_compact(*addr)
                && cell.formula().is_some()
                && !self.options.allow_direct_formula_overwrite
            {
                return Err(RuntimeError::FormulaProtected {
                    input: String::new(),
                    sheet: sheet.name().as_str().to_owned(),
                    cell: *addr,
                });
            }
            let size = input_value_size_bytes(value);
            if size > self.options.limits.max_input_bytes {
                return Err(RuntimeError::LimitExceeded {
                    limit: "max_input_bytes",
                    actual: size,
                    maximum: self.options.limits.max_input_bytes,
                });
            }
            convert_input_to_cells(
                value,
                &BindingType::Any,
                &BindingShape::Scalar,
                &BindingConstraints::default(),
                1,
                1,
                system,
                self.options.limits.max_array_cells,
            )
            .map_err(|error| RuntimeError::InvalidCellInput {
                sheet: sheet.name().as_str().to_owned(),
                cell: *addr,
                error,
            })?;
        }
        Ok(())
    }

    pub(super) fn build_overlays(
        &self,
        workbook: &teburu_core::workbook::Workbook,
        resolved_inputs: &BTreeMap<String, ResolvedTarget>,
        inputs: &BTreeMap<String, InputValue>,
        direct_inputs: &BTreeMap<(SheetId, CellAddr), InputValue>,
    ) -> Result<BTreeMap<(SheetId, CellAddr), teburu_calc::Value>, RuntimeError> {
        let mut overlays: BTreeMap<(SheetId, CellAddr), teburu_calc::Value> = BTreeMap::new();
        let system = workbook.calc_settings().date_system();
        let max_array_cells = self.options.limits.max_array_cells;
        for binding in &self.manifest.inputs {
            let Some(value) = inputs.get(&binding.name) else {
                continue;
            };
            let Some(target) = resolved_inputs.get(&binding.name) else {
                continue;
            };
            let cells = convert_input_to_cells(
                value,
                &binding.value_type,
                &binding.shape,
                &binding.constraints,
                target.rows,
                target.cols,
                system,
                max_array_cells,
            )
            .map_err(|error| RuntimeError::InputConversion {
                input: binding.name.clone(),
                error,
            })?;
            let top = target.top_left();
            let cols = target.cols;
            for (index, cell_value) in cells.into_iter().enumerate() {
                let index_u32 = u32::try_from(index).map_err(|_| RuntimeError::InvalidState {
                    reason: "input cell index overflow".to_owned(),
                })?;
                let row_offset = index_u32 / cols;
                let col_offset = index_u32 % cols;
                let row = top.row().checked_add(row_offset).ok_or_else(|| {
                    RuntimeError::InvalidState {
                        reason: "input row coordinate overflow".to_owned(),
                    }
                })?;
                let col = top.col().checked_add(col_offset).ok_or_else(|| {
                    RuntimeError::InvalidState {
                        reason: "input column coordinate overflow".to_owned(),
                    }
                })?;
                let addr = CellAddr::new(row, col).map_err(|_| RuntimeError::InvalidState {
                    reason: "input coordinate outside worksheet bounds".to_owned(),
                })?;
                overlays.insert(
                    (target.sheet_id.clone(), addr),
                    teburu_calc::Value::from(cell_value),
                );
            }
        }
        for ((sheet_id, addr), value) in direct_inputs {
            let sheet_name = workbook
                .sheet(sheet_id)
                .map(|sheet| sheet.name().as_str().to_owned())
                .unwrap_or_default();
            let cells = convert_input_to_cells(
                value,
                &BindingType::Any,
                &BindingShape::Scalar,
                &BindingConstraints::default(),
                1,
                1,
                system,
                max_array_cells,
            )
            .map_err(|error| RuntimeError::InvalidCellInput {
                sheet: sheet_name.clone(),
                cell: *addr,
                error,
            })?;
            if let Some(cell_value) = cells.into_iter().next() {
                overlays.insert(
                    (sheet_id.clone(), *addr),
                    teburu_calc::Value::from(cell_value),
                );
            }
        }
        Ok(overlays)
    }

    fn commit_input_maps(
        &mut self,
        new_inputs: BTreeMap<String, InputValue>,
        new_direct: BTreeMap<(SheetId, CellAddr), InputValue>,
    ) -> Result<(), RuntimeError> {
        let new_overlays = self.build_overlays(
            self.base.workbook(),
            &self.resolved_inputs,
            &new_inputs,
            &new_direct,
        )?;
        let next_revision = self.next_working_revision()?;
        if self.options.recalc_mode == RecalcMode::Manual {
            self.inputs = new_inputs;
            self.direct_inputs = new_direct;
            self.overlays = new_overlays;
            self.working_revision = next_revision;
            self.dirty = true;
            return Ok(());
        }
        let rollback = InputRollback {
            inputs: std::mem::replace(&mut self.inputs, new_inputs),
            direct_inputs: std::mem::replace(&mut self.direct_inputs, new_direct),
            overlays: std::mem::replace(&mut self.overlays, new_overlays),
            dirty: self.dirty,
            working_revision: self.working_revision,
        };
        self.working_revision = next_revision;
        self.dirty = true;
        if let Err(error) = self.recalculate() {
            self.restore_input_rollback(rollback);
            return Err(error);
        }
        Ok(())
    }

    fn restore_input_rollback(&mut self, rollback: InputRollback) {
        self.inputs = rollback.inputs;
        self.direct_inputs = rollback.direct_inputs;
        self.overlays = rollback.overlays;
        self.dirty = rollback.dirty;
        self.working_revision = rollback.working_revision;
        if self.evaluation.is_none()
            && let Some(session) = self.calc_session.as_ref()
            && session.epoch() > 0
        {
            self.evaluation = Some(session.evaluation().clone());
        }
        self.release_calc_session();
    }

    fn plan_named_inputs(
        &self,
        entries: Vec<(String, InputValue)>,
    ) -> Result<(BTreeMap<String, InputValue>, usize, usize), RuntimeError> {
        let batch_len = entries.len() as u64;
        if batch_len > u64::from(self.options.limits.max_inputs) {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_inputs",
                actual: batch_len,
                maximum: u64::from(self.options.limits.max_inputs),
            });
        }
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for (name, _) in &entries {
            if !seen.insert(name.clone()) {
                return Err(RuntimeError::DuplicateInput { name: name.clone() });
            }
        }
        for (name, value) in &entries {
            let binding = self
                .manifest
                .input(name)
                .ok_or_else(|| RuntimeError::UnknownInput { name: name.clone() })?;
            if binding.target.is_workbook_target() {
                let target = self
                    .resolved_inputs
                    .get(name)
                    .ok_or_else(|| RuntimeError::UnknownInput { name: name.clone() })?;
                self.validate_named_input(binding, target, value)?;
            } else {
                self.validate_non_workbook_input(binding, value)?;
            }
        }
        let mut new_inputs = self.inputs.clone();
        let mut applied = 0usize;
        let mut unchanged = 0usize;
        for (name, value) in entries {
            match new_inputs.get(&name) {
                Some(existing) if existing == &value => unchanged += 1,
                _ => {
                    applied += 1;
                    new_inputs.insert(name, value);
                }
            }
        }
        Ok((new_inputs, applied, unchanged))
    }

    fn plan_cell_inputs(
        &self,
        entries: Vec<CellInput>,
    ) -> Result<(DirectInputMap, usize, usize), RuntimeError> {
        let batch_len = entries.len() as u64;
        if batch_len > u64::from(self.options.limits.max_inputs) {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_inputs",
                actual: batch_len,
                maximum: u64::from(self.options.limits.max_inputs),
            });
        }
        let system = self.date_system();
        let max_array_cells = self.options.limits.max_array_cells;
        let mut planned: Vec<((SheetId, CellAddr), InputValue)> = Vec::new();
        let mut seen_cells: BTreeSet<(SheetId, CellAddr)> = BTreeSet::new();
        for input in entries {
            let sheet_obj = self
                .base
                .workbook()
                .sheet_by_name(&input.sheet)
                .ok_or_else(|| RuntimeError::InvalidState {
                    reason: format!("unknown sheet {:?} for direct cell input", input.sheet),
                })?;
            if sheet_obj.kind() != SheetKind::Worksheet {
                return Err(RuntimeError::InvalidState {
                    reason: format!(
                        "sheet {:?} is not a worksheet for direct cell input",
                        input.sheet
                    ),
                });
            }
            let sheet_id = sheet_obj.id().clone();
            let sheet_name = sheet_obj.name().as_str().to_owned();
            let key = (sheet_id, input.cell);
            if !seen_cells.insert(key.clone()) {
                return Err(RuntimeError::DuplicateInput {
                    name: format!("{sheet_name}!{}", input.cell),
                });
            }
            if let Some(cell) = sheet_obj.data().get_compact(input.cell)
                && cell.formula().is_some()
                && !self.options.allow_direct_formula_overwrite
            {
                return Err(RuntimeError::FormulaProtected {
                    input: String::new(),
                    sheet: sheet_name,
                    cell: input.cell,
                });
            }
            let size = input_value_size_bytes(&input.value);
            if size > self.options.limits.max_input_bytes {
                return Err(RuntimeError::LimitExceeded {
                    limit: "max_input_bytes",
                    actual: size,
                    maximum: self.options.limits.max_input_bytes,
                });
            }
            convert_input_to_cells(
                &input.value,
                &BindingType::Any,
                &BindingShape::Scalar,
                &BindingConstraints::default(),
                1,
                1,
                system,
                max_array_cells,
            )
            .map_err(|error| RuntimeError::InvalidCellInput {
                sheet: sheet_name,
                cell: input.cell,
                error,
            })?;
            planned.push((key, input.value));
        }
        let mut new_direct = self.direct_inputs.clone();
        let mut applied = 0usize;
        let mut unchanged = 0usize;
        for (key, value) in planned {
            match new_direct.get(&key) {
                Some(existing) if existing == &value => unchanged += 1,
                _ => {
                    applied += 1;
                    new_direct.insert(key, value);
                }
            }
        }
        Ok((new_direct, applied, unchanged))
    }

    fn next_working_revision(&self) -> Result<Revision, RuntimeError> {
        self.working_revision
            .checked_next()
            .ok_or_else(|| RuntimeError::InvalidState {
                reason: "session working revision overflowed".to_owned(),
            })
    }

    /// Sets one named input value through the binding's typed schema.
    ///
    /// # Errors
    ///
    /// Returns validation, shape/constraint, formula-protection, or limit
    /// errors. The previous state is left unchanged on error.
    pub fn set_input(
        &mut self,
        name: impl Into<String>,
        value: InputValue,
    ) -> Result<InputBatchOutcome, RuntimeError> {
        self.set_inputs(std::iter::once((name.into(), value)))
    }

    /// Sets a batch of named inputs atomically.
    ///
    /// All names and values are validated before any state changes. Duplicate
    /// names in one batch are rejected. Setting an unchanged value counts as
    /// unchanged and does not bump the working revision. In
    /// [`RecalcMode::Auto`] the batch triggers at most one recalculation and
    /// rolls back completely if recalculation fails.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownInput`], [`RuntimeError::DuplicateInput`],
    /// conversion/protection errors, or limit errors; state is unchanged on
    /// error.
    pub fn set_inputs<I, N>(&mut self, inputs: I) -> Result<InputBatchOutcome, RuntimeError>
    where
        I: IntoIterator<Item = (N, InputValue)>,
        N: Into<String>,
    {
        let entries: Vec<(String, InputValue)> = inputs
            .into_iter()
            .map(|(name, value)| (name.into(), value))
            .collect();
        if entries.is_empty() {
            return Ok(InputBatchOutcome {
                applied: 0,
                unchanged: 0,
                working_revision: self.working_revision,
            });
        }
        let (new_inputs, applied, unchanged) = self.plan_named_inputs(entries)?;
        if applied == 0 {
            return Ok(InputBatchOutcome {
                applied,
                unchanged,
                working_revision: self.working_revision,
            });
        }
        let direct = self.direct_inputs.clone();
        self.commit_input_maps(new_inputs, direct)?;
        Ok(InputBatchOutcome {
            applied,
            unchanged,
            working_revision: self.working_revision,
        })
    }

    /// Reverts one named input to its base workbook value (removes its
    /// overlay). Returns `Ok(false)` if the input was not set.
    ///
    /// # Errors
    ///
    /// Returns [`RuntimeError::UnknownInput`] for unknown binding names or an
    /// error if automatic recalculation fails (state is rolled back).
    pub fn revert_input(&mut self, name: &str) -> Result<bool, RuntimeError> {
        if self.manifest.input(name).is_none() {
            return Err(RuntimeError::UnknownInput {
                name: name.to_owned(),
            });
        }
        if !self.inputs.contains_key(name) {
            return Ok(false);
        }
        let mut new_inputs = self.inputs.clone();
        new_inputs.remove(name);
        let direct = self.direct_inputs.clone();
        self.commit_input_maps(new_inputs, direct)?;
        Ok(true)
    }

    /// Applies direct cell overlay inputs atomically (not associated with named
    /// bindings).
    ///
    /// Formula cells are rejected unless
    /// [`super::RuntimeOptions::allow_direct_formula_overwrite`] is enabled.
    ///
    /// # Errors
    ///
    /// Returns unknown-sheet, formula-protection, conversion, or limit errors;
    /// state is unchanged on error.
    pub fn set_cell_inputs<I>(&mut self, inputs: I) -> Result<InputBatchOutcome, RuntimeError>
    where
        I: IntoIterator<Item = CellInput>,
    {
        let entries: Vec<CellInput> = inputs.into_iter().collect();
        if entries.is_empty() {
            return Ok(InputBatchOutcome {
                applied: 0,
                unchanged: 0,
                working_revision: self.working_revision,
            });
        }
        let (new_direct, applied, unchanged) = self.plan_cell_inputs(entries)?;
        if applied == 0 {
            return Ok(InputBatchOutcome {
                applied,
                unchanged,
                working_revision: self.working_revision,
            });
        }
        let named = self.inputs.clone();
        self.commit_input_maps(named, new_direct)?;
        Ok(InputBatchOutcome {
            applied,
            unchanged,
            working_revision: self.working_revision,
        })
    }

    /// Applies one direct cell overlay input.
    ///
    /// # Errors
    ///
    /// See [`Self::set_cell_inputs`].
    pub fn set_cell_input(
        &mut self,
        sheet: impl Into<String>,
        cell: CellAddr,
        value: InputValue,
    ) -> Result<InputBatchOutcome, RuntimeError> {
        self.set_cell_inputs(std::iter::once(CellInput::new(sheet, cell, value)))
    }

    /// Applies named and direct cell inputs atomically, rolling back all
    /// calculation state on any error without cancelling an active workflow.
    ///
    /// Both batches are validated together (including combined `max_inputs`)
    /// before any mutation. In [`RecalcMode::Auto`] at most one recalculation
    /// runs for the combined batch and rolls back cleanly on failure.
    ///
    /// # Errors
    ///
    /// Returns any error produced by [`Self::set_inputs`] or
    /// [`Self::set_cell_inputs`], leaving calculation state unchanged.
    pub fn set_inputs_and_cell_inputs<N, C>(
        &mut self,
        named: N,
        cells: C,
    ) -> Result<(), RuntimeError>
    where
        N: IntoIterator<Item = (String, InputValue)>,
        C: IntoIterator<Item = CellInput>,
    {
        let named: Vec<(String, InputValue)> = named.into_iter().collect();
        let cells: Vec<CellInput> = cells.into_iter().collect();
        if named.is_empty() && cells.is_empty() {
            return Ok(());
        }
        let combined_len = (named.len() as u64).saturating_add(cells.len() as u64);
        if combined_len > u64::from(self.options.limits.max_inputs) {
            return Err(RuntimeError::LimitExceeded {
                limit: "max_inputs",
                actual: combined_len,
                maximum: u64::from(self.options.limits.max_inputs),
            });
        }
        let (new_inputs, named_applied, _) = if named.is_empty() {
            (self.inputs.clone(), 0, 0)
        } else {
            self.plan_named_inputs(named)?
        };
        let (new_direct, cells_applied, _) = if cells.is_empty() {
            (self.direct_inputs.clone(), 0, 0)
        } else {
            self.plan_cell_inputs(cells)?
        };
        if named_applied == 0 && cells_applied == 0 {
            return Ok(());
        }
        self.commit_input_maps(new_inputs, new_direct)
    }

    /// Applies manifest input defaults for all inputs with a default value.
    ///
    /// # Errors
    ///
    /// See [`Self::set_inputs`].
    pub fn apply_input_defaults(&mut self) -> Result<InputBatchOutcome, RuntimeError> {
        let defaults: Vec<(String, InputValue)> = self
            .manifest
            .inputs
            .iter()
            .filter_map(|input| {
                input
                    .default
                    .as_ref()
                    .map(|default| (input.name.clone(), default.clone()))
            })
            .collect();
        self.set_inputs(defaults)
    }
}
