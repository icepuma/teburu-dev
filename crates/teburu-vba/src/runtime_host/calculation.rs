use std::sync::OnceLock;

use teburu_calc::{
    CellEdit as SessionEdit, EngineOptions, Evaluator, FunctionRegistry, MockEnvironment,
    WorkbookEvaluation, WorkbookEvaluator, WorkbookSessionBuilder,
};

use super::{
    CellAddr, CellValue, HostError, RuntimeWorkbookHost, SheetId, calc_value_to_cell_value,
    formula_literal,
};

/// Building the registry costs more than most single-cell calculations.
fn registry() -> &'static FunctionRegistry {
    static REGISTRY: OnceLock<FunctionRegistry> = OnceLock::new();
    REGISTRY.get_or_init(teburu_functions::builtin_registry)
}

impl RuntimeWorkbookHost {
    pub(super) fn maybe_auto_recalc(&mut self) -> Result<(), HostError> {
        if self.calculation_mode != "manual" {
            let _ = self.recalculate_internal()?;
        }
        Ok(())
    }

    pub(super) fn latest_evaluation(&self) -> Option<&WorkbookEvaluation> {
        self.session
            .as_ref()
            .map(|session| session.evaluation())
            .or(self.evaluation.as_ref())
    }

    /// Repeats committed document edits in the calculation session.
    pub(super) fn mirror_edits(&mut self, sheet_id: &SheetId, cells: &[CellAddr]) {
        let Some(session) = self.session.take() else {
            return;
        };
        let mut session = session.attach(Box::new(MockEnvironment::default()));
        let edits = cells.iter().map(|&addr| {
            let cell = self.document.cell(sheet_id, addr);
            if let Some(formula) = cell.and_then(|cell| cell.formula()) {
                SessionEdit::set_formula(sheet_id.clone(), addr, formula.raw_text())
            } else if let Some(value) = cell.and_then(|cell| cell.value()) {
                SessionEdit::set_value(sheet_id.clone(), addr, value.clone())
            } else {
                SessionEdit::clear(sheet_id.clone(), addr)
            }
        });
        if session.apply_edits(edits).is_ok() {
            self.session = Some(Box::new(session.detach()));
        } else {
            self.evaluation = Some(session.into_evaluation());
        }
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
            .is_ok_and(|profile| session.is_reusable(&profile))
        {
            self.evaluation = None;
            self.session = Some(Box::new(session.detach()));
            return true;
        }
        self.evaluation = Some(session.into_evaluation());
        false
    }

    fn calculate_all(&mut self) -> Result<(), HostError> {
        let workbook = self.document.workbook();
        let limits = self.document.limits();
        if workbook.calc_settings().iterate() {
            let mut environment = MockEnvironment::default();
            let mut evaluator =
                WorkbookEvaluator::new(workbook, registry(), &mut environment, limits);
            evaluator.set_overlays(self.overlays.clone());
            self.evaluation = Some(evaluator.evaluate_all().map_err(Self::calc_error)?);
            return Ok(());
        }
        // The environment has a fixed clock. Macros cannot read traces.
        let options = EngineOptions::default()
            .with_fixed_clock(true)
            .with_max_trace_entries(0);
        let builder = WorkbookSessionBuilder::new(workbook.clone(), registry().clone())
            .with_options(options)
            .with_limits(limits);
        let (session, profile) = if self.overlays.is_empty() {
            builder.build_profiled(&|| 0.0).map_err(Self::calc_error)?
        } else {
            let mut session = builder.build();
            session.set_overlays(self.overlays.clone());
            let profile = session
                .recalculate_profiled(&|| 0.0)
                .map_err(Self::calc_error)?;
            (session, profile)
        };
        if session.is_reusable(&profile) {
            self.evaluation = None;
            self.session = Some(Box::new(session.detach()));
        } else {
            self.evaluation = Some(session.into_evaluation());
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
