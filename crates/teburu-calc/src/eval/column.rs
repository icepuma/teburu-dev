//! Evaluate a filled arithmetic column without retaining a graph and a copy
//! of the bound tree for every row. Prove independence before reading inputs.
use super::{
    BinaryOp, BoundExpr, BoundExprKind, CellAddr, CellRef, EvalError, Evaluator, RangeRef,
    ReferenceResolution, SheetTarget,
};
use crate::engine::EngineOptions;
use crate::workbook_eval::WorkbookEvaluation;
use teburu_core::sheet::FormulaKind;

// Only the first operand can vary. Every other operand is a numeric literal.
fn input(mut expr: &mut BoundExpr) -> Option<&mut BoundExpr> {
    while !matches!(expr.kind, BoundExprKind::Reference(_)) {
        expr = match &mut expr.kind {
            BoundExprKind::Binary {
                op: BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div,
                left,
                right,
            } => {
                if !matches!(right.kind, BoundExprKind::Number(_)) {
                    return None;
                }
                left
            }
            _ => return None,
        };
    }
    Some(expr)
}

impl Evaluator<'_> {
    pub(crate) fn independent_column(
        mut self,
        options: &EngineOptions,
    ) -> Option<Result<WorkbookEvaluation, EvalError>> {
        let [sheet] = self.workbook.sheets() else {
            return None;
        };
        if !self.workbook.tables().is_empty() || !self.workbook.defined_names().is_empty() {
            return None;
        }
        let mut formulas = sheet
            .data()
            .iter_compact()
            .filter(|(_, c)| c.formula().is_some());
        let (first, cell) = formulas.next()?;
        let text = cell.formula()?.raw_text();
        let result = self.bind_runtime(sheet.id(), text, Some(first));
        if !result.diagnostics.is_empty() {
            return None;
        }
        let mut bound = result.bound?;
        if !matches!(bound.root.kind, BoundExprKind::Binary { .. }) {
            return None;
        }
        let source = input(&mut bound.root)?;
        let BoundExprKind::Reference(reference) = &source.kind else {
            return None;
        };
        if !matches!(&reference.resolution, ReferenceResolution::Local(SheetTarget::Single { sheet_id, .. }) if sheet_id == sheet.id())
        {
            return None;
        }
        let addr = reference.bounds.top_left();
        if addr.row() != first.row()
            || addr.col() == first.col()
            || reference.bounds != RangeRef::single(CellRef::new(addr))
            || text.get(source.span.start..source.span.end)? != addr.to_a1()
        {
            return None;
        }
        let prefix = text
            .get(..source.span.end)?
            .trim_end_matches(|c: char| c.is_ascii_digit());
        let suffix = text.get(source.span.end..)?;
        let mut rows = Vec::new();
        // One output column, one distinct input column, no other formulas.
        // Changes to any byte except the row digits require normal binding.
        for (out, cell) in std::iter::once((first, cell.clone())).chain(formulas) {
            let formula = cell.formula()?;
            let raw = formula.raw_text();
            let digits = raw.strip_prefix(prefix)?.strip_suffix(suffix)?;
            if out.col() != first.col()
                || !matches!(formula.kind(), FormulaKind::Normal)
                || raw.len() > teburu_formula::Limits::default().max_formula_bytes
                || digits.starts_with('0')
                || digits.len() > 7
                || !digits.bytes().all(|b| b.is_ascii_digit())
                || digits.parse::<u32>().ok()? != out.row()
            {
                return None;
            }
            rows.push(out);
        }
        self.set_tracing(options.tracing(), options.max_trace_entries());
        self.current_context = bound.context;
        let mut evaluation = WorkbookEvaluation::default();
        for out in rows {
            let BoundExprKind::Reference(reference) = &mut input(&mut bound.root)?.kind else {
                return None;
            };
            reference.bounds =
                RangeRef::single(CellRef::new(CellAddr::new(out.row(), addr.col()).ok()?));
            self.current_anchor = Some(out);
            let value = match self.eval_bound_root(&bound) {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            };
            evaluation.values.insert((sheet.id().clone(), out), value);
        }
        evaluation.trace.cells = self.take_trace_cells();
        evaluation.trace.truncated = self.trace_truncated();
        evaluation.trace.passes = 1;
        if options.tracing() {
            evaluation.trace.max_entries = options.max_trace_entries();
        }
        evaluation.diagnostics = self.take_all_diagnostics();
        Some(Ok(evaluation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FunctionRegistry, MockEnvironment, WorkbookEvaluator};
    use teburu_core::{
        Cell, CellValue, Formula, Limits, Sheet, SheetId, SheetKind, Workbook, WorkbookId,
    };

    fn filled(last: &str) -> Workbook {
        let id = WorkbookId::derive(&[b"column"]);
        let mut sheet = Sheet::from_name(
            SheetId::derive_for_workbook(&id, "Data"),
            "Data",
            SheetKind::Worksheet,
        )
        .unwrap();
        for row in 1..=120 {
            let input = CellAddr::new(row, 1).unwrap();
            let output = CellAddr::new(row, 2).unwrap();
            let formula = if row == 120 {
                last.to_owned()
            } else {
                format!("=A{row}*2-3")
            };
            sheet
                .data_mut()
                .insert(input, Cell::from_value(CellValue::Number(f64::from(row))));
            sheet
                .data_mut()
                .insert(output, Cell::from_formula(Formula::normal(formula)));
        }
        let mut workbook = Workbook::new(id);
        workbook.add_sheet(sheet).unwrap();
        workbook
    }

    #[test]
    fn filled_column_matches_scheduled_evaluation_including_trace_and_fuel() {
        let workbook = filled("=A120*2-3");
        let registry = FunctionRegistry::new();
        for budget in [719, 720, 1000] {
            for options in [
                EngineOptions::default().with_max_trace_entries(5),
                EngineOptions::default().with_tracing(false),
            ] {
                let limits = Limits::default().with_max_eval_steps(budget);
                let mut env = MockEnvironment::default();
                let fast = Evaluator::new(&workbook, &registry, &mut env, &limits)
                    .independent_column(&options)
                    .unwrap();
                let general = WorkbookEvaluator::new(&workbook, &registry, &mut env, &limits)
                    .with_options(options)
                    .evaluate_profiled(&|| 0.)
                    .map(|pair| pair.0);
                assert_eq!(fast, general);
            }
        }
    }

    #[test]
    fn changed_input_or_expression_requires_the_scheduler() {
        for text in [
            "=A119*2-3",
            "=B120*2-3",
            "=A120*2-4",
            "=A120*2-B1",
            "=A120*2-",
        ] {
            let workbook = filled(text);
            let result = Evaluator::new(
                &workbook,
                &FunctionRegistry::new(),
                &mut MockEnvironment::default(),
                &Limits::default(),
            )
            .independent_column(&EngineOptions::default());
            assert!(result.is_none(), "{text}");
        }
    }
}
