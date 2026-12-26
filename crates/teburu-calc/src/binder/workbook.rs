use super::{
    BTreeMap, BindFailure, BindOptions, BindResult, BoundCellFormula, BoundExpr, BoundExprKind,
    BoundWorkbook, CellAddr, DIAG_DATA_TABLE_OPAQUE, DIAG_SHARED_MASTER_MISSING,
    DIAG_SHARED_TRANSLATION, Diagnostic, DiagnosticCategory, DiagnosticLocation, FormulaContext,
    FormulaKind, ModelIndex, RangeRef, ReferenceForm, ReferenceResolution, SharedMasters,
    SheetTarget, Workbook, WorkbookDocument, bind_formula_in_index, bind_measured, form_for_bounds,
    opaque_result, span_end_u32,
};

/// Binds every formula cell in `workbook` in deterministic sheet tab order and
/// row-major cell order.
///
/// Shared-formula members with empty raw text are expanded from their master
/// formula using [`crate::translate::translate_formula_with_limits`]; missing
/// masters or translation failures become opaque results with diagnostics.
/// Data-table formulas are classified opaque.
#[must_use]
pub fn bind_workbook(workbook: &Workbook, options: &BindOptions) -> BoundWorkbook {
    bind_measured_workbook(workbook, options, None)
}

// Reuse the bound instructions of a neighbouring formula only when every
// changed byte belongs to a verified A1 coordinate. Equal widths preserve
// source spans. Sheet qualifiers, absolute flags and all other tokens must match.
fn instantiate(previous: &BoundCellFormula, raw: &str, address: CellAddr) -> Option<BindResult> {
    let old = &previous.effective_formula;
    if !matches!(
        previous.formula_kind,
        FormulaKind::Normal | FormulaKind::Shared { .. }
    ) || !previous.result.diagnostics.is_empty()
        || previous.result.bound.is_none()
        || old.len() != raw.len()
    {
        return None;
    }
    let mut result = previous.result.clone();
    let bound = result.bound.as_mut()?;
    if old != raw {
        let mut cursor = 0;
        patch_refs(&mut bound.root, old, raw, &mut cursor)?;
        if old.get(cursor..)? != raw.get(cursor..)? {
            return None;
        }
        raw.clone_into(&mut result.raw_formula);
        raw.clone_into(&mut bound.raw);
    }
    bound.anchor = Some(address);
    Some(result)
}

fn patch_refs(expr: &mut BoundExpr, old: &str, raw: &str, cursor: &mut usize) -> Option<()> {
    // Long operator chains nest on the left: follow that side in a loop.
    let mut rights = Vec::new();
    let mut expr = expr;
    while matches!(
        expr.kind,
        BoundExprKind::Binary { .. } | BoundExprKind::Percent(_)
    ) {
        expr = match &mut expr.kind {
            BoundExprKind::Binary { left, right, .. } => {
                rights.push(right);
                left
            }
            BoundExprKind::Percent(operand) => operand,
            _ => return None,
        };
    }
    patch_operand(expr, old, raw, cursor)?;
    for right in rights.into_iter().rev() {
        patch_refs(right, old, raw, cursor)?;
    }
    Some(())
}

fn patch_operand(expr: &mut BoundExpr, old: &str, raw: &str, cursor: &mut usize) -> Option<()> {
    match &mut expr.kind {
        BoundExprKind::Reference(reference) => {
            let span = expr.span.start..expr.span.end;
            let source = old.get(span.clone())?;
            if source == raw.get(span.clone())? {
                return Some(());
            }
            let start = span.start + source.rfind('!').map_or(0, |i| i + 1);
            let before = old.get(start..span.end)?;
            let after = raw.get(start..span.end)?;
            if old.get(*cursor..start)? != raw.get(*cursor..start)?
                || !matches!(
                    reference.resolution,
                    ReferenceResolution::Local(SheetTarget::Single { .. })
                )
                || !matches!(reference.form, ReferenceForm::Cell | ReferenceForm::Range)
                || !before
                    .bytes()
                    .zip(after.bytes())
                    .all(|(a, b)| a == b
                        || (a.is_ascii_digit() && b.is_ascii_digit())
                        || (a.is_ascii_alphabetic() && b.is_ascii_alphabetic()))
                // RC1 is a valid core address, but the formula lexer treats
                // it as unsupported R1C1 syntax. Check both ends of a range.
                || after.split(':').any(|cell| cell.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("RC")))
                || RangeRef::parse_a1(before).ok()? != reference.bounds
            {
                return None;
            }
            reference.bounds = RangeRef::parse_a1(after).ok()?;
            reference.form = form_for_bounds(reference.bounds, false, false);
            *cursor = span.end;
        }
        BoundExprKind::Unary { operand, .. } => patch_refs(operand, old, raw, cursor)?,
        BoundExprKind::Call {
            callee: None, args, ..
        } => {
            for arg in args {
                patch_refs(arg, old, raw, cursor)?;
            }
        }
        BoundExprKind::Number(_)
        | BoundExprKind::Boolean(_)
        | BoundExprKind::Text(_)
        | BoundExprKind::Missing => {}
        _ => return None,
    }
    Some(())
}

pub(crate) fn bind_measured_workbook(
    workbook: &Workbook,
    options: &BindOptions,
    profile: Option<&mut crate::workbook_eval::Profiler<'_>>,
) -> BoundWorkbook {
    let mut formulas = Vec::new();
    let diagnostics = stream_bind_workbook(workbook, options, profile, |entry| {
        formulas.push(entry.clone());
    });
    BoundWorkbook {
        formulas,
        diagnostics,
    }
}

/// Binds every formula cell in `workbook` in deterministic tab/row-major order,
/// invoking `on_formula` immediately while keeping only neighbouring templates
/// in memory (`O(columns)` instead of `O(formulas)`).
pub(crate) fn stream_bind_workbook(
    workbook: &Workbook,
    options: &BindOptions,
    mut profile: Option<&mut crate::workbook_eval::Profiler<'_>>,
    mut on_formula: impl FnMut(&BoundCellFormula),
) -> Vec<Diagnostic> {
    let index = ModelIndex::new(workbook);
    let mut all_diagnostics = Vec::new();
    let mut cell_options = options.clone();
    for sheet in workbook.sheets() {
        let sheet_id = sheet.id().clone();
        let sheet_name = sheet.name().as_str().to_owned();
        let mut masters = SharedMasters::default();
        let mut columns = BTreeMap::<u32, BoundCellFormula>::new();
        let mut left: Option<BoundCellFormula> = None;
        for (address, cell) in sheet.data().iter_compact() {
            let Some(formula) = cell.formula() else {
                continue;
            };
            let raw_formula = formula.raw_text().to_owned();
            let formula_kind = formula.kind();
            cell_options.anchor = Some(address);
            cell_options.formula_context = options.formula_context;
            cell_options.array_formula_range = options.array_formula_range;
            cell_options.spill_range = options.spill_range;
            let mut bind_member = |text: &str, cell_options: &BindOptions| {
                // A table's current row and diagnostic locations depend on the anchor.
                // Never reuse them, or skip a host resolver invocation.
                let above = columns
                    .get(&address.col())
                    .or_else(|| left.as_ref().filter(|f| f.address.col() == address.col()));
                let prev_left = left
                    .as_ref()
                    .filter(|f| f.sheet_id == sheet_id && f.address.row() == address.row());
                // Members of a horizontal group usually differ only in column letters.
                let candidates = if matches!((formula_kind, prev_left.map(|f| f.formula_kind)),
                    (FormulaKind::Shared {index: a, ..}, Some(FormulaKind::Shared {index: b, ..})) if a == b)
                {
                    [prev_left, above]
                } else {
                    [above, prev_left]
                };
                if options.function_resolver.is_none()
                    && index.table_by_folded.is_empty()
                    && !text.contains('[')
                    && let Some(copy) = candidates
                        .into_iter()
                        .flatten()
                        .find_map(|prev| instantiate(prev, text, address))
                {
                    if let Some(p) = profile.as_mut() {
                        p.data.template_hits += 1;
                    }
                    copy
                } else {
                    bind_measured(
                        &index,
                        &sheet_id,
                        text,
                        cell_options,
                        profile.as_deref_mut(),
                    )
                }
            };
            let (effective_formula, result) = match formula_kind {
                FormulaKind::DataTable { .. } => {
                    let diagnostic = Diagnostic::error(
                        DIAG_DATA_TABLE_OPAQUE,
                        DiagnosticCategory::Formula,
                        "data-table formulas are unsupported by the formula binder",
                        DiagnosticLocation::formula_span(
                            Some(sheet_name.clone()),
                            Some(address),
                            0,
                            span_end_u32(raw_formula.len()),
                        ),
                    );
                    let result = opaque_result(
                        raw_formula.clone(),
                        BindFailure::DataTableUnsupported,
                        vec![diagnostic],
                    );
                    (raw_formula.clone(), result)
                }
                FormulaKind::Shared {
                    index: shared_index,
                    master,
                    ..
                } => {
                    if !formula.is_empty_text() {
                        let result =
                            bind_formula_in_index(&index, &sheet_id, &raw_formula, &cell_options);
                        (raw_formula.clone(), result)
                    } else if let Some((master_addr, master_raw)) =
                        masters.find(sheet, shared_index, master)
                    {
                        match masters.translate(master_addr, &master_raw, address, &options.limits)
                        {
                            Ok(canonical) => {
                                let result = bind_member(&canonical, &cell_options);
                                (canonical, result)
                            }
                            Err(mut diagnostics) => {
                                diagnostics.push(Diagnostic::error(
                                DIAG_SHARED_TRANSLATION,
                                DiagnosticCategory::Formula,
                                "shared formula master could not be translated to the member cell",
                                DiagnosticLocation::formula_span(
                                    Some(sheet_name.clone()),
                                    Some(address),
                                    0,
                                    span_end_u32(master_raw.len()),
                                ),
                            ));
                                let result = opaque_result(
                                    String::new(),
                                    BindFailure::SharedFormulaTranslation {
                                        message: "shared formula translation failed".to_owned(),
                                    },
                                    diagnostics,
                                );
                                (String::new(), result)
                            }
                        }
                    } else {
                        let diagnostic = Diagnostic::error(
                            DIAG_SHARED_MASTER_MISSING,
                            DiagnosticCategory::Formula,
                            format!(
                                "shared formula member has no master formula for shared index {shared_index}"
                            ),
                            DiagnosticLocation::formula_span(
                                Some(sheet_name.clone()),
                                Some(address),
                                0,
                                0,
                            ),
                        );
                        let result = opaque_result(
                            String::new(),
                            BindFailure::SharedFormulaMasterMissing {
                                shared_index: Some(shared_index),
                            },
                            vec![diagnostic],
                        );
                        (String::new(), result)
                    }
                }
                FormulaKind::Array { range } => {
                    cell_options.formula_context = FormulaContext::Legacy;
                    if let Some(range) = range {
                        cell_options.array_formula_range = Some(range);
                    }
                    let result =
                        bind_formula_in_index(&index, &sheet_id, &raw_formula, &cell_options);
                    (raw_formula.clone(), result)
                }
                FormulaKind::DynamicArray { range } => {
                    cell_options.formula_context = FormulaContext::DynamicArray;
                    if let Some(range) = range {
                        cell_options.spill_range = Some(range);
                    }
                    let result =
                        bind_formula_in_index(&index, &sheet_id, &raw_formula, &cell_options);
                    (raw_formula.clone(), result)
                }
                FormulaKind::Normal => {
                    let result = bind_member(&raw_formula, &cell_options);
                    (raw_formula.clone(), result)
                }
            };
            all_diagnostics.extend(result.diagnostics.iter().cloned());
            let entry = BoundCellFormula {
                sheet_id: sheet_id.clone(),
                sheet_name: sheet_name.clone(),
                address,
                formula_kind,
                raw_formula,
                effective_formula,
                result,
            };
            on_formula(&entry);
            if let Some(old_left) = left.replace(entry) {
                columns.insert(old_left.address.col(), old_left);
            }
        }
    }
    all_diagnostics.sort();
    all_diagnostics.dedup();
    all_diagnostics
}

/// Binds every formula in a [`WorkbookDocument`]'s semantic workbook.
#[must_use]
pub fn bind_document(document: &WorkbookDocument, options: &BindOptions) -> BoundWorkbook {
    bind_workbook(document.workbook(), options)
}
