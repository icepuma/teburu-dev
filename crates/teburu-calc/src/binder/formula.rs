//! Bind individual formulas and parsed expressions.

use super::{
    BindFailure, BindOptions, BindResult, BindStatus, Binder, BoundFormula, DIAG_FORMULA_OPAQUE,
    DIAG_FORMULA_PARSE, DIAG_SHEET_MISSING, Diagnostic, DiagnosticCategory, DiagnosticLocation,
    Expr, ModelIndex, SheetId, Workbook, opaque_result, parse_formula_with_limits, span_end_u32,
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
    let uses_implicit_intersection = binder.uses_implicit_intersection;
    let uses_spill = binder.uses_spill;
    let mut diagnostics = binder.diagnostics;
    diagnostics.sort();
    diagnostics.dedup();
    let bound = BoundFormula {
        raw: raw_formula.to_owned(),
        sheet_id: binder.current.id,
        sheet_name: binder.current.name,
        anchor: binder.anchor,
        context: options.formula_context,
        array_formula_range: options.array_formula_range,
        spill_range: options.spill_range,
        uses_implicit_intersection,
        uses_spill,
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
    let uses_implicit_intersection = binder.uses_implicit_intersection;
    let uses_spill = binder.uses_spill;
    let mut diagnostics = binder.diagnostics;
    diagnostics.sort();
    diagnostics.dedup();
    let bound = BoundFormula {
        raw: raw_formula.to_owned(),
        sheet_id: binder.current.id,
        sheet_name: binder.current.name,
        anchor: binder.anchor,
        context: options.formula_context,
        array_formula_range: options.array_formula_range,
        spill_range: options.spill_range,
        uses_implicit_intersection,
        uses_spill,
        root: bound_root,
    };
    BindResult {
        raw_formula: raw_formula.to_owned(),
        status: BindStatus::Bound,
        bound: Some(bound),
        diagnostics,
        failure: None,
    }
}
