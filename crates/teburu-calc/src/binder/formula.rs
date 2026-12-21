//! Bind individual formulas and parsed expressions.

use super::{
    BinaryOp, BindFailure, BindOptions, BindResult, BindStatus, Binder, BoundExpr, BoundExprKind,
    BoundFormula, DIAG_FORMULA_OPAQUE, DIAG_FORMULA_PARSE, DIAG_SHEET_MISSING, Diagnostic,
    DiagnosticCategory, DiagnosticLocation, Expr, ExprKind, ModelIndex, SheetId, Workbook,
    opaque_result, parse_formula_with_limits, span_end_u32,
};

pub(crate) fn bind_formula_in_index(
    index: &ModelIndex<'_>,
    sheet_id: &SheetId,
    raw_formula: &str,
    options: &BindOptions,
) -> BindResult {
    bind_measured(index, sheet_id, raw_formula, options, None)
}

pub(super) fn bind_measured(
    index: &ModelIndex<'_>,
    sheet_id: &SheetId,
    raw_formula: &str,
    options: &BindOptions,
    profile: Option<&mut crate::workbook_eval::Profiler<'_>>,
) -> BindResult {
    let Some(sheet_meta) = index.sheet_meta_by_id(sheet_id).cloned() else {
        let diagnostic = Diagnostic::error(
            DIAG_SHEET_MISSING,
            DiagnosticCategory::Formula,
            format!("sheet id {sheet_id} is not present in the workbook"),
            DiagnosticLocation::formula_span(
                None,
                options.anchor,
                0,
                span_end_u32(raw_formula.len()),
            ),
        );
        return opaque_result(
            raw_formula.to_owned(),
            BindFailure::SheetNotFound {
                sheet_id: sheet_id.to_string().to_owned(),
            },
            vec![diagnostic],
        );
    };
    if raw_formula.trim().is_empty() {
        let diagnostic = Diagnostic::error(
            DIAG_FORMULA_OPAQUE,
            DiagnosticCategory::Formula,
            "formula text is empty",
            DiagnosticLocation::formula_span(
                Some(sheet_meta.name.clone()),
                options.anchor,
                0,
                span_end_u32(raw_formula.len()),
            ),
        );
        return opaque_result(
            raw_formula.to_owned(),
            BindFailure::EmptyFormula,
            vec![diagnostic],
        );
    }
    let start = profile.as_ref().map_or(0., |p| (p.now)());
    let parsed = parse_formula_with_limits(raw_formula, &options.limits);
    if let Some(p) = profile {
        p.data.parse_ms += (p.now)() - start;
    }
    let formula = match parsed {
        Ok(formula) => formula,
        Err(error) => {
            let diagnostic = Diagnostic::error(
                DIAG_FORMULA_PARSE,
                DiagnosticCategory::Formula,
                format!("formula could not be parsed: {}", error.message),
                DiagnosticLocation::formula_span(
                    Some(sheet_meta.name.clone()),
                    options.anchor,
                    span_end_u32(error.span.start),
                    span_end_u32(error.span.end),
                ),
            )
            .with_note(error.code());
            return opaque_result(
                raw_formula.to_owned(),
                BindFailure::Parse {
                    kind: error.kind,
                    span: error.span,
                    message: error.message,
                },
                vec![diagnostic],
            );
        }
    };
    let mut binder = Binder::new(index, sheet_meta, options);
    let root = binder.bind_expr(formula.expr());
    finish(binder, raw_formula, root)
}

fn finish(binder: Binder<'_>, raw_formula: &str, root: BoundExpr) -> BindResult {
    if let Some(span) = binder.too_deep {
        let message = format!("formula nesting exceeds limit {}", binder.max_depth);
        let kind = teburu_formula::ParseErrorKind::NestingLimitExceeded;
        let diagnostic = Diagnostic::error(
            DIAG_FORMULA_PARSE,
            DiagnosticCategory::Formula,
            format!("formula could not be parsed: {message}"),
            DiagnosticLocation::formula_span(
                Some(binder.current.name),
                binder.anchor,
                span_end_u32(span.start),
                span_end_u32(span.end),
            ),
        )
        .with_note(kind.code());
        return opaque_result(
            raw_formula.to_owned(),
            BindFailure::Parse {
                kind,
                span,
                message,
            },
            vec![diagnostic],
        );
    }
    let mut diagnostics = binder.diagnostics;
    diagnostics.sort();
    diagnostics.dedup();
    let bound = BoundFormula {
        raw: raw_formula.to_owned(),
        sheet_id: binder.current.id,
        sheet_name: binder.current.name,
        anchor: binder.anchor,
        context: binder.options.formula_context,
        array_formula_range: binder.options.array_formula_range,
        spill_range: binder.options.spill_range,
        uses_implicit_intersection: binder.uses_implicit_intersection,
        uses_spill: binder.uses_spill,
        root,
    };
    BindResult {
        raw_formula: raw_formula.to_owned(),
        status: BindStatus::Bound,
        bound: Some(bound),
        diagnostics,
        failure: None,
    }
}

impl Binder<'_> {
    // `A1+A2+...` nests once per operator on the left. Follow that side in a
    // loop so that a long chain does not use the stack.
    pub(super) fn bind_chain(&mut self, expr: &Expr) -> BoundExpr {
        let mut chain = Vec::with_capacity(8);
        let mut current = expr;
        let mut result = loop {
            match &current.kind {
                ExprKind::Binary { op, left, right } => {
                    if *op == BinaryOp::Range
                        && let Some(bound) = self.try_bind_simple_range(left, right, current.span)
                    {
                        break bound;
                    }
                    chain.push((Some((*op, right)), current.span));
                    current = left;
                }
                ExprKind::Percent(operand) => {
                    chain.push((None, current.span));
                    current = operand;
                }
                _ => break self.bind_expr(current),
            }
        };
        for (operator, span) in chain.into_iter().rev() {
            let left = Box::new(result);
            let kind = match operator {
                Some((op, right)) => BoundExprKind::Binary {
                    op,
                    left,
                    right: Box::new(self.bind_expr(right)),
                },
                None => BoundExprKind::Percent(left),
            };
            result = BoundExpr::new(kind, span);
        }
        result
    }
}

/// Binds one formula using the formula's sheet context and options.
///
/// Never panics on arbitrary input; parse failures produce an opaque result
/// with span-carrying diagnostics while unknown names/references/functions stay
/// in the bound IR as diagnosable unresolved nodes.
#[must_use]
pub fn bind_formula(
    workbook: &Workbook,
    sheet_id: &SheetId,
    raw_formula: &str,
    options: &BindOptions,
) -> BindResult {
    let index = ModelIndex::new(workbook);
    bind_formula_in_index(&index, sheet_id, raw_formula, options)
}

/// Binds a pre-parsed AST (handy for tests and fuzzing hand-built ASTs).
///
/// The raw text is retained in the result; spans in diagnostics come from the
/// supplied AST nodes.
#[must_use]
pub fn bind_formula_ast(
    workbook: &Workbook,
    sheet_id: &SheetId,
    raw_formula: &str,
    root: &Expr,
    options: &BindOptions,
) -> BindResult {
    let index = ModelIndex::new(workbook);
    let Some(sheet_meta) = index.sheet_meta_by_id(sheet_id).cloned() else {
        let diagnostic = Diagnostic::error(
            DIAG_SHEET_MISSING,
            DiagnosticCategory::Formula,
            format!("sheet id {sheet_id} is not present in the workbook"),
            DiagnosticLocation::formula_span(
                None,
                options.anchor,
                0,
                span_end_u32(raw_formula.len()),
            ),
        );
        return opaque_result(
            raw_formula.to_owned(),
            BindFailure::SheetNotFound {
                sheet_id: sheet_id.to_string().to_owned(),
            },
            vec![diagnostic],
        );
    };
    let mut binder = Binder::new(&index, sheet_meta, options);
    let bound_root = binder.bind_expr(root);
    finish(binder, raw_formula, bound_root)
}
