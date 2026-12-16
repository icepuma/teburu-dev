use super::{
    CellValue, Evaluator, FunctionRegistry, HostError, MockEnvironment, RuntimeWorkbookHost,
    WorkbookEvaluator, calc_value_to_cell_value, formula_literal,
};

impl RuntimeWorkbookHost {
    pub(super) fn maybe_auto_recalc(&mut self) -> Result<(), HostError> {
        if self.calculation_mode != "manual" {
            let _ = self.recalculate_internal()?;
        }
        Ok(())
    }

    pub(super) fn recalculate_internal(&mut self) -> Result<u64, HostError> {
        let registry = FunctionRegistry::with_builtins();
        let mut environment = MockEnvironment::default();
        let limits = self.document.limits().clone();
        let evaluation = {
            let mut evaluator = WorkbookEvaluator::new(
                self.document.workbook(),
                &registry,
                &mut environment,
                &limits,
            );
            evaluator.set_overlays(self.overlays.clone());
            evaluator.evaluate_all().map_err(Self::calc_error)?
        };
        self.evaluation = Some(evaluation);
        self.cached_values.clear();
        self.recalc_generation = self.recalc_generation.saturating_add(1);
        self.revision = self.revision.saturating_add(1);
        Ok(self.recalc_generation)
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
        let registry = FunctionRegistry::with_builtins();
        let mut environment = MockEnvironment::default();
        let limits = self.document.limits().clone();
        let mut evaluator = Evaluator::new(
            self.document.workbook(),
            &registry,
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
        if !FunctionRegistry::with_builtins().contains(&upper) {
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
