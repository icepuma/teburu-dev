use std::sync::OnceLock;

use teburu_calc::{
    CellEdit as SessionEdit, EngineOptions, Evaluator, FunctionRegistry, MockEnvironment,
    WorkbookEvaluation, WorkbookEvaluator, WorkbookSessionBuilder,
};

use super::{
    CellAddr, CellValue, HostError, RuntimeWorkbookHost, SheetId, WorkbookDocument,
    calc_value_to_cell_value, formula_literal,
};

/// Building the registry costs more than most single-cell calculations.
fn registry() -> &'static FunctionRegistry {
    static REGISTRY: OnceLock<FunctionRegistry> = OnceLock::new();
    REGISTRY.get_or_init(teburu_functions::builtin_registry)
}

// Copies are snapshots or take few edits. They keep the results and build a
// session again when they need one.
impl Clone for RuntimeWorkbookHost {
    fn clone(&self) -> Self {
        Self {
            document: self.document.clone(),
            active_sheet: self.active_sheet.clone(),
            enable_events: self.enable_events,
            calculation_mode: self.calculation_mode.clone(),
            revision: self.revision,
            recalc_generation: self.recalc_generation,
            effects: self.effects.clone(),
            overlays: self.overlays.clone(),
            cached_values: self.cached_values.clone(),
            edited_cells: self.edited_cells.clone(),
            uncalculated: self.uncalculated.clone(),
            session: None,
            evaluation: self.latest_evaluation().cloned(),
            calculate_fully: self.calculate_fully,
            snapshots: self.snapshots.clone(),
        }
    }
}

impl RuntimeWorkbookHost {
    pub(super) fn latest_evaluation(&self) -> Option<&WorkbookEvaluation> {
        self.session
            .as_ref()
            .map(|session| session.evaluation())
            .or(self.evaluation.as_ref())
    }

    fn build_session_edits<'a>(
        document: &'a WorkbookDocument,
        sheet_id: &'a SheetId,
        cells: &'a [CellAddr],
    ) -> impl Iterator<Item = SessionEdit> + 'a {
        cells.iter().map(move |&addr| {
            let cell = document.cell(sheet_id, addr);
            if let Some(formula) = cell.and_then(|cell| cell.formula()) {
                SessionEdit::set_formula(sheet_id.clone(), addr, formula.raw_text())
            } else if let Some(value) = cell.and_then(|cell| cell.value()) {
                SessionEdit::set_value(sheet_id.clone(), addr, value.clone())
            } else {
                SessionEdit::clear(sheet_id.clone(), addr)
            }
        })
    }

    /// Repeats committed document edits in the calculation session.
    pub(super) fn mirror_edits(&mut self, sheet_id: &SheetId, cells: &[CellAddr]) {
        let Some(session) = self.session.take() else {
            return;
        };
        let mut session = session.attach(Box::new(MockEnvironment::default()));
        let edits = Self::build_session_edits(&self.document, sheet_id, cells);
        if session.apply_edits(edits).is_ok() {
            self.session = Some(Box::new(session.detach()));
        } else {
            self.evaluation = Some(session.into_evaluation());
        }
    }

    /// Mirrors committed edits into the active calculation session and
    /// recalculates in a single attach/detach cycle.
    pub(super) fn mirror_and_recalculate(
        &mut self,
        sheet_id: &SheetId,
        cells: &[CellAddr],
    ) -> Result<u64, HostError> {
        let reused = if let Some(session) = self.session.take() {
            let mut session = session.attach(Box::new(MockEnvironment::default()));
            let edits = Self::build_session_edits(&self.document, sheet_id, cells);
            if session.apply_edits(edits).is_ok() {
                session.set_overlays(self.overlays.clone());
                if session
                    .recalculate_profiled(&|| 0.0)
                    .is_ok_and(|profile| profile.is_reusable(session.evaluation()))
                {
                    self.evaluation = None;
                    self.session = Some(Box::new(session.detach()));
                    true
                } else {
                    self.evaluation = Some(session.into_evaluation());
                    self.calculate_fully = true;
                    false
                }
            } else {
                self.evaluation = Some(session.into_evaluation());
                false
            }
        } else {
            false
        };
        if !reused {
            self.calculate_all()?;
        }
        self.cached_values.clear();
        self.uncalculated.clear();
        self.recalc_generation = self.recalc_generation.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
        Ok(self.recalc_generation)
    }

    /// Calculates the formulas entered in `cells`, as Excel does in manual
    /// mode. They read the results that other formulas show now.
    pub(super) fn calculate_entered(
        &mut self,
        sheet_id: &SheetId,
        cells: &[CellAddr],
    ) -> Result<(), HostError> {
        let is_formula = |document: &WorkbookDocument, sheet: &SheetId, addr| {
            document
                .cell(sheet, addr)
                .is_some_and(|cell| cell.formula().is_some())
        };
        let key = |addr| (sheet_id.clone(), addr);
        let entered: Vec<CellAddr> = cells
            .iter()
            .copied()
            .filter(|&addr| is_formula(&self.document, sheet_id, addr))
            .collect();
        // The session has to bind again after a formula change. Keep its results.
        if let Some(session) = self.session.take_if(|session| {
            let values = &session.evaluation().values;
            !entered.is_empty() || cells.iter().any(|&addr| values.contains_key(&key(addr)))
        }) {
            let session = session.attach(Box::new(MockEnvironment::default()));
            self.evaluation = Some(session.into_evaluation());
        }
        if let Some(evaluation) = &mut self.evaluation {
            for &addr in cells {
                evaluation.values.remove(&key(addr));
            }
        }
        if entered.is_empty() {
            return Ok(());
        }
        let evaluation = self.evaluation.get_or_insert_with(|| {
            let mut evaluation = WorkbookEvaluation::default();
            for (key, value) in &self.cached_values {
                // Only a spill gives a result to a cell without a formula.
                if !is_formula(&self.document, &key.0, key.1) {
                    evaluation.spill_owners.insert(key.clone(), key.clone());
                }
                evaluation.values.insert(key.clone(), value.clone().into());
            }
            evaluation
        });
        // Range functions find spilled values only in overlays.
        let mut overlays = self.overlays.clone();
        for child in evaluation.spill_owners.keys() {
            if let Some(value) = evaluation.values.get(child) {
                overlays
                    .entry(child.clone())
                    .or_insert_with(|| value.clone());
            }
        }
        for addr in entered {
            let Some(formula) = self
                .document
                .cell(sheet_id, addr)
                .and_then(|cell| cell.formula())
            else {
                continue;
            };
            let mut environment = MockEnvironment::default();
            let mut evaluator = Evaluator::new(
                self.document.workbook(),
                registry(),
                &mut environment,
                self.document.limits(),
            )
            .with_results(&evaluation.values);
            evaluator.set_overlays(overlays.clone());
            let Ok(result) =
                evaluator.evaluate_formula_at(sheet_id, Some(addr), formula.raw_text())
            else {
                // A long chain of new formulas needs the calculation order.
                return self.recalculate_internal().map(|_| ());
            };
            let value = calc_value_to_cell_value(&result.value);
            evaluation.values.insert(key(addr), value.into());
        }
        Ok(())
    }

    pub(super) fn recalculate_internal(&mut self) -> Result<u64, HostError> {
        if !self.recalculate_session() {
            self.calculate_all()?;
        }
        self.cached_values.clear();
        self.uncalculated.clear();
        self.recalc_generation = self.recalc_generation.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
        Ok(self.recalc_generation)
    }

    /// Recalculates only what the edits changed. Returns `false` when the
    /// workbook needs a complete calculation.
    fn recalculate_session(&mut self) -> bool {
        let Some(session) = self.session.take() else {
            return false;
        };
        let mut session = session.attach(Box::new(MockEnvironment::default()));
        session.set_overlays(self.overlays.clone());
        if session
            .recalculate_profiled(&|| 0.0)
            .is_ok_and(|profile| profile.is_reusable(session.evaluation()))
        {
            self.evaluation = None;
            self.session = Some(Box::new(session.detach()));
            return true;
        }
        self.evaluation = Some(session.into_evaluation());
        self.calculate_fully = true;
        false
    }

    fn calculate_all(&mut self) -> Result<(), HostError> {
        let workbook = self.document.workbook();
        let limits = self.document.limits();
        // The environment has a fixed clock. Macros cannot read traces.
        let options = EngineOptions::default()
            .with_fixed_clock(true)
            .with_max_trace_entries(0);
        let iterate = workbook.calc_settings().iterate();
        if iterate || self.calculate_fully {
            let mut environment = MockEnvironment::default();
            let mut evaluator =
                WorkbookEvaluator::new(workbook, registry(), &mut environment, limits)
                    .with_options(options);
            evaluator.set_overlays(self.overlays.clone());
            let (evaluation, profile) = evaluator
                .evaluate_profiled(&|| 0.0)
                .map_err(Self::calc_error)?;
            self.calculate_fully = !profile.is_reusable(&evaluation);
            self.evaluation = Some(evaluation);
            return Ok(());
        }
        let (session, profile) = WorkbookSessionBuilder::new(workbook.clone(), registry().clone())
            .with_options(options)
            .with_limits(limits)
            .with_overlays(self.overlays.clone())
            .build_profiled(&|| 0.0)
            .map_err(Self::calc_error)?;
        if profile.is_reusable(session.evaluation()) {
            self.evaluation = None;
            self.session = Some(Box::new(session.detach()));
        } else {
            self.evaluation = Some(session.into_evaluation());
            self.calculate_fully = true;
        }
        Ok(())
    }

    pub(super) fn evaluate_expression(&mut self, expression: &str) -> Result<CellValue, HostError> {
        let (sheet_id, _) = self.sheet_id_and_name(&self.active_sheet.clone())?;
        let trimmed = expression.trim();
        if trimmed.is_empty() {
            return Err(HostError::InvalidArgument(
                "Evaluate requires a non-empty expression".to_string(),
            ));
        }
        let raw = if trimmed.starts_with('=') {
            trimmed.to_string()
        } else {
            format!("={trimmed}")
        };
        let mut environment = MockEnvironment::default();
        let limits = self.document.limits().clone();
        let mut evaluator = Evaluator::new(
            self.document.workbook(),
            registry(),
            &mut environment,
            &limits,
        );
        evaluator.set_overlays(self.overlays.clone());
        let evaluation = evaluator
            .evaluate_formula(&sheet_id, &raw)
            .map_err(Self::calc_error)?;
        Ok(calc_value_to_cell_value(&evaluation.value))
    }

    pub(super) fn call_function(
        &mut self,
        name: &str,
        args: &[CellValue],
    ) -> Result<CellValue, HostError> {
        let trimmed = name.trim();
        if trimmed.is_empty()
            || !trimmed
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')
            || !trimmed
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic())
        {
            return Err(HostError::InvalidArgument(format!(
                "invalid worksheet function name '{name}'"
            )));
        }
        let upper = trimmed.to_ascii_uppercase();
        if !registry().contains(&upper) {
            return Err(HostError::Unsupported(format!(
                "worksheet function '{name}' is not available in the deterministic bridge"
            )));
        }
        for arg in args {
            if let CellValue::Error(error) = arg {
                return Ok(CellValue::Error(*error));
            }
        }
        let mut formula = format!("={upper}(");
        for (index, arg) in args.iter().enumerate() {
            if index > 0 {
                formula.push(',');
            }
            formula.push_str(&formula_literal(arg)?);
        }
        formula.push(')');
        self.evaluate_expression(&formula)
    }
}
