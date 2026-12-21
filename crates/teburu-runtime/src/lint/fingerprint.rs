use super::{
    BoundExpr, BoundExprKind, CallTarget, CellAddr, Dependency, Diagnostic, DiagnosticLocation,
    FormulaInfo, LintRule, LintRuleSetting, NameResolution, RangeRef, ResolvedTarget, SheetId,
    Workbook, cell_in_ranges, cell_in_table, cell_is_empty, diagnostic_with_confidence,
    fingerprint_reference, range_overlaps, range_overlaps_any_input, range_overlaps_any_table,
};

pub(super) fn fingerprint_expr(expr: &BoundExpr, anchor: Option<CellAddr>) -> String {
    match &expr.kind {
        BoundExprKind::Number(value) => format!("n({:016x})", value.to_bits()),
        BoundExprKind::Text(text) => format!("t({text:?})"),
        BoundExprKind::Boolean(value) => format!("b({value})"),
        BoundExprKind::Error(literal) => format!("e({literal:?})"),
        BoundExprKind::Reference(reference) => fingerprint_reference(reference, anchor),
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined {
                name: canonical,
                scope,
                ..
            } => format!("name({canonical}:{scope:?})").to_lowercase(),
            NameResolution::External { name, .. } => format!("xname({name})").to_lowercase(),
            NameResolution::Unresolved { .. } => format!("uname({})", name.raw).to_lowercase(),
        },
        BoundExprKind::StructuredReference(reference) => {
            format!("struct({})", reference.reference)
        }
        BoundExprKind::LocalRef(local) => format!("local({})", local.name.to_lowercase()),
        BoundExprKind::Unary { op, operand } => {
            format!("unary({op:?},{})", fingerprint_expr(operand, anchor))
        }
        BoundExprKind::Binary { .. } | BoundExprKind::Percent(_) => fingerprint_chain(expr, anchor),
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            let target_text = match target {
                CallTarget::Function(symbol) => symbol.canonical_name.clone(),
                CallTarget::Local(local) => local.name.to_lowercase(),
                CallTarget::Expression => "expr".to_owned(),
            };
            let callee_text = callee
                .as_ref()
                .map(|expr| fingerprint_expr(expr, anchor))
                .unwrap_or_default();
            let args_text = args
                .iter()
                .map(|arg| fingerprint_expr(arg, anchor))
                .collect::<Vec<_>>()
                .join(",");
            format!("call({target_text},{callee_text},{args_text})")
        }
        BoundExprKind::Array(array) => {
            let rows = array
                .rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|element| fingerprint_expr(element, anchor))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .collect::<Vec<_>>()
                .join(";");
            format!("array({rows})")
        }
        BoundExprKind::Missing => "missing".to_owned(),
        BoundExprKind::Spill { operand, valid, .. } => {
            format!("spill({valid},{})", fingerprint_expr(operand, anchor))
        }
        BoundExprKind::ImplicitIntersection(operand) => {
            format!("at({})", fingerprint_expr(operand, anchor))
        }
        BoundExprKind::Let { bindings, body } => {
            let bindings_text = bindings
                .iter()
                .map(|binding| {
                    format!(
                        "{}={}",
                        binding.normalized_name,
                        fingerprint_expr(&binding.value, anchor)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("let({bindings_text},{})", fingerprint_expr(body, anchor))
        }
        BoundExprKind::Lambda { params, body } => {
            let params_text = params
                .iter()
                .map(|param| param.normalized_name.clone())
                .collect::<Vec<_>>()
                .join(",");
            format!("lambda({params_text},{})", fingerprint_expr(body, anchor))
        }
    }
}

/// Long operator chains nest on the left. Follow that side in a loop.
fn fingerprint_chain(expr: &BoundExpr, anchor: Option<CellAddr>) -> String {
    let mut text = String::new();
    let mut operands = Vec::new();
    let mut current = expr;
    loop {
        match &current.kind {
            BoundExprKind::Binary { op, left, right } => {
                text.push_str(&format!("bin({op:?},"));
                operands.push(Some(&**right));
                current = left;
            }
            BoundExprKind::Percent(operand) => {
                text.push_str("pct(");
                operands.push(None);
                current = operand;
            }
            _ => break,
        }
    }
    text.push_str(&fingerprint_expr(current, anchor));
    for right in operands.into_iter().rev() {
        if let Some(right) = right {
            text.push(',');
            text.push_str(&fingerprint_expr(right, anchor));
        }
        text.push(')');
    }
    text
}

pub(super) fn dependency_touches_cell(
    dependency: &Dependency,
    sheet_id: &SheetId,
    addr: CellAddr,
) -> bool {
    match dependency {
        Dependency::Cell {
            sheet_id: dep_sheet,
            address,
            ..
        } => dep_sheet == sheet_id && *address == addr,
        Dependency::Range {
            sheet_id: dep_sheet,
            bounds,
            ..
        }
        | Dependency::Structured {
            sheet_id: dep_sheet,
            bounds,
            ..
        } => dep_sheet == sheet_id && bounds.contains(addr),
        Dependency::ThreeD {
            sheet_ids, bounds, ..
        } => sheet_ids.iter().any(|id| id == sheet_id) && bounds.contains(addr),
        _ => false,
    }
}

pub(super) fn run_empty_cell_lint(
    workbook: &Workbook,
    formulas: &[FormulaInfo<'_>],
    inputs: &[&ResolvedTarget],
    tables: &[(SheetId, RangeRef)],
    setting: LintRuleSetting,
    out: &mut Vec<Diagnostic>,
) {
    for formula in formulas {
        if formula.bound.is_none() {
            continue;
        }
        for dependency in &formula.deps {
            let Dependency::Cell {
                sheet_id,
                sheet_name,
                address,
            } = dependency
            else {
                continue;
            };
            if sheet_id == &formula.sheet_id && *address == formula.addr {
                continue;
            }
            if cell_in_ranges(inputs, sheet_id, *address)
                || cell_in_table(tables, sheet_id, *address)
            {
                continue;
            }
            if !cell_is_empty(workbook, sheet_id, *address) {
                continue;
            }
            out.push(diagnostic_with_confidence(
                LintRule::EmptyCellReference,
                setting.severity,
                format!(
                    "formula at {}!{} references empty cell {}!{}",
                    formula.sheet_name, formula.addr, sheet_name, address
                ),
                DiagnosticLocation::sheet_cell(formula.sheet_name.clone(), formula.addr),
                vec![DiagnosticLocation::sheet_cell(sheet_name.clone(), *address)],
            ));
        }
    }
}

pub(super) fn run_outside_used_range_lint(
    workbook: &Workbook,
    formulas: &[FormulaInfo<'_>],
    inputs: &[&ResolvedTarget],
    tables: &[(SheetId, RangeRef)],
    setting: LintRuleSetting,
    out: &mut Vec<Diagnostic>,
) {
    for formula in formulas {
        if formula.bound.is_none() {
            continue;
        }
        for dependency in &formula.deps {
            match dependency {
                Dependency::Cell {
                    sheet_id,
                    sheet_name,
                    address,
                } => {
                    let Some(sheet) = workbook.sheet(sheet_id) else {
                        continue;
                    };
                    let Some(used) = sheet.data().used_range() else {
                        continue;
                    };
                    if used.contains(*address)
                        || cell_in_ranges(inputs, sheet_id, *address)
                        || cell_in_table(tables, sheet_id, *address)
                    {
                        continue;
                    }
                    out.push(diagnostic_with_confidence(
                        LintRule::OutsideUsedRange,
                        setting.severity,
                        format!(
                            "formula at {}!{} references {}!{} outside the sheet used range {}",
                            formula.sheet_name, formula.addr, sheet_name, address, used
                        ),
                        DiagnosticLocation::sheet_cell(formula.sheet_name.clone(), formula.addr),
                        vec![DiagnosticLocation::sheet_cell(sheet_name.clone(), *address)],
                    ));
                }
                Dependency::Range {
                    sheet_id,
                    sheet_name,
                    bounds,
                } => {
                    if bounds.is_whole_columns() || bounds.is_whole_rows() {
                        continue;
                    }
                    let Some(sheet) = workbook.sheet(sheet_id) else {
                        continue;
                    };
                    let Some(used) = sheet.data().used_range() else {
                        continue;
                    };
                    if range_overlaps(*bounds, used)
                        || range_overlaps_any_input(inputs, sheet_id, *bounds)
                        || range_overlaps_any_table(tables, sheet_id, *bounds)
                    {
                        continue;
                    }
                    out.push(diagnostic_with_confidence(
                        LintRule::OutsideUsedRange,
                        setting.severity,
                        format!(
                            "formula at {}!{} references range {}!{} outside the sheet used range {}",
                            formula.sheet_name, formula.addr, sheet_name, bounds, used
                        ),
                        DiagnosticLocation::sheet_cell(
                            formula.sheet_name.clone(),
                            formula.addr,
                        ),
                        vec![DiagnosticLocation::sheet_range(
                            sheet_name.clone(),
                            *bounds,
                        )],
                    ));
                }
                _ => {}
            }
        }
    }
}
