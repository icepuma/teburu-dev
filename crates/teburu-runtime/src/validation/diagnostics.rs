use super::{
    BTreeMap, BindingManifest, BoundWorkbook, CalcValue, CellAddr, CellContent, CellLocation,
    CellValue, Dependency, Diagnostic, DiagnosticCategory, DiagnosticLocation, FormulaKind,
    GraphValue, LintConfig, NodeId, NodeKind, ResolvedTarget, Severity, SheetId, Workbook,
    WorkbookEvaluation, WorkbookGraph, codes, extract_dependencies, run_lints,
};

pub(super) fn sheet_meta_map(
    workbook: &Workbook,
) -> (BTreeMap<SheetId, String>, BTreeMap<SheetId, usize>) {
    let mut names = BTreeMap::new();
    let mut tabs = BTreeMap::new();
    for (index, sheet) in workbook.sheets().iter().enumerate() {
        names.insert(sheet.id().clone(), sheet.name().as_str().to_owned());
        tabs.insert(sheet.id().clone(), index);
    }
    (names, tabs)
}

pub(super) fn effective_value(
    workbook: &Workbook,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    sheet_id: &SheetId,
    addr: CellAddr,
) -> CalcValue {
    let key = (sheet_id.clone(), addr);
    if let Some(value) = overlays.get(&key) {
        return value.clone();
    }
    if let Some(value) = evaluation.values.get(&key) {
        return value.clone();
    }
    match workbook
        .sheet(sheet_id)
        .and_then(|sheet| sheet.data().get_compact(addr))
        .as_deref()
        .map(teburu_core::Cell::content)
    {
        Some(CellContent::Value(value)) => CalcValue::from(value.clone()),
        Some(CellContent::Formula(formula)) => formula
            .cached_value()
            .cloned()
            .map_or(CalcValue::Empty, CalcValue::from),
        None => CalcValue::Empty,
    }
}

pub(super) fn cell_location(
    sheet_id: &SheetId,
    addr: CellAddr,
    sheet_names: &BTreeMap<SheetId, String>,
) -> Option<CellLocation> {
    let sheet_name = sheet_names.get(sheet_id)?.clone();
    Some(CellLocation::new(sheet_id.clone(), sheet_name, addr))
}

pub(super) fn graph_node_location(graph: &WorkbookGraph, node_id: &NodeId) -> Option<CellLocation> {
    let node = graph.node(node_id)?;
    if node.kind != NodeKind::Cell {
        return None;
    }
    let sheet_id = match node.property("sheet_id") {
        Some(GraphValue::String(value)) => SheetId::parse(value).ok()?,
        _ => return None,
    };
    let sheet_name = match node.property("sheet_name") {
        Some(GraphValue::String(value)) => value.to_string(),
        _ => return None,
    };
    let cell = match node.property("address") {
        Some(GraphValue::String(value)) => CellAddr::parse_a1(value).ok()?,
        _ => return None,
    };
    Some(CellLocation::new(sheet_id, sheet_name, cell))
}

pub(super) fn dependency_matches_location(
    dependency: &Dependency,
    location: &CellLocation,
) -> bool {
    match dependency {
        Dependency::Cell {
            sheet_id, address, ..
        } => sheet_id == &location.sheet_id && *address == location.cell,
        Dependency::Range {
            sheet_id, bounds, ..
        }
        | Dependency::Structured {
            sheet_id, bounds, ..
        } => sheet_id == &location.sheet_id && bounds.contains(location.cell),
        Dependency::ThreeD {
            sheet_ids, bounds, ..
        } => sheet_ids.contains(&location.sheet_id) && bounds.contains(location.cell),
        Dependency::WholeColumns {
            sheet_id,
            first_col,
            last_col,
            ..
        } => {
            sheet_id == &location.sheet_id
                && location.cell.col() >= *first_col
                && location.cell.col() <= *last_col
        }
        Dependency::WholeRows {
            sheet_id,
            first_row,
            last_row,
            ..
        } => {
            sheet_id == &location.sheet_id
                && location.cell.row() >= *first_row
                && location.cell.row() <= *last_row
        }
        Dependency::Name { .. }
        | Dependency::External { .. }
        | Dependency::Dynamic { .. }
        | Dependency::Volatile { .. }
        | Dependency::Capability { .. }
        | Dependency::Host { .. } => false,
    }
}

fn ranges_overlap(a: teburu_core::address::RangeRef, b: teburu_core::address::RangeRef) -> bool {
    if a.is_whole_columns() || a.is_whole_rows() || b.is_whole_columns() || b.is_whole_rows() {
        return true;
    }
    let a_top = a.top_left();
    let a_bottom = a.bottom_right();
    let b_top = b.top_left();
    let b_bottom = b.bottom_right();
    a_top.row() <= b_bottom.row()
        && b_top.row() <= a_bottom.row()
        && a_top.col() <= b_bottom.col()
        && b_top.col() <= a_bottom.col()
}

fn dependency_targets_range(dependency: &Dependency, target: &ResolvedTarget) -> bool {
    match dependency {
        Dependency::Cell {
            sheet_id, address, ..
        } => sheet_id == &target.sheet_id && target.contains(*address),
        Dependency::Range {
            sheet_id, bounds, ..
        }
        | Dependency::Structured {
            sheet_id, bounds, ..
        } => sheet_id == &target.sheet_id && ranges_overlap(*bounds, target.range),
        Dependency::ThreeD {
            sheet_ids, bounds, ..
        } => sheet_ids.contains(&target.sheet_id) && ranges_overlap(*bounds, target.range),
        Dependency::WholeColumns {
            sheet_id,
            first_col,
            last_col,
            ..
        } => {
            sheet_id == &target.sheet_id
                && target.top_left().col() <= *last_col
                && target.bottom_right().col() >= *first_col
        }
        Dependency::WholeRows {
            sheet_id,
            first_row,
            last_row,
            ..
        } => {
            sheet_id == &target.sheet_id
                && target.top_left().row() <= *last_row
                && target.bottom_right().row() >= *first_row
        }
        _ => false,
    }
}

/// Collects static validation diagnostics for a runtime session.
///
/// `manifest_diagnostics` should already include the runtime's construction
/// manifest diagnostics (warnings and any errors). `session_diagnostics` are
/// pending request or failure diagnostics from the workflow session.
#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
pub fn collect_static_diagnostics(
    workbook: &Workbook,
    bound: &BoundWorkbook,
    graph: &WorkbookGraph,
    graph_diagnostics: &[Diagnostic],
    manifest: &BindingManifest,
    manifest_diagnostics: &[Diagnostic],
    resolved_inputs: &BTreeMap<String, ResolvedTarget>,
    resolved_outputs: &BTreeMap<String, ResolvedTarget>,
    lint_config: &LintConfig,
    limits: &teburu_core::limits::Limits,
    session_diagnostics: &[Diagnostic],
) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    diagnostics.extend(manifest_diagnostics.iter().cloned());
    diagnostics.extend(bound.diagnostics.iter().cloned());
    diagnostics.extend(graph_diagnostics.iter().cloned());
    diagnostics.extend(session_diagnostics.iter().cloned());

    // Dependencies per bound formula cell.
    let mut all_deps: BTreeMap<(SheetId, CellAddr), Vec<Dependency>> = BTreeMap::new();
    for entry in &bound.formulas {
        let Some(bound_formula) = entry.result.bound.as_ref() else {
            continue;
        };
        let deps = extract_dependencies(bound_formula).dependencies;
        all_deps.insert((entry.sheet_id.clone(), entry.address), deps);
    }

    for entry in &bound.formulas {
        let key = (entry.sheet_id.clone(), entry.address);
        let location = DiagnosticLocation::sheet_cell(entry.sheet_name.clone(), entry.address);
        match entry.formula_kind {
            FormulaKind::Array { .. } => {
                diagnostics.push(
                    Diagnostic::warning(
                        codes::VAL_ARRAY_LIMITATION,
                        DiagnosticCategory::Validation,
                        format!(
                            "legacy array formula at {}!{} is evaluated as an array value but spill materialization is not implemented in this calc slice",
                            entry.sheet_name, entry.address
                        ),
                        location.clone(),
                    )
                    .with_note("outputs bound as matrices can still read array anchor values"),
                );
            }
            // Dynamic arrays are materialized by the calc engine; spill
            // obstructions are diagnosed below from declared ranges and
            // at runtime via `#SPILL!` error analysis.
            FormulaKind::DynamicArray { .. }
            | FormulaKind::DataTable { .. }
            | FormulaKind::Shared { .. }
            | FormulaKind::Normal => {}
        }

        // Potential spill obstruction via dynamic-array metadata/ranges.
        let spill_range = entry.formula_kind.range().or_else(|| {
            entry
                .result
                .bound
                .as_ref()
                .and_then(|formula| formula.spill_range)
        });
        if let Some(spill_range) = spill_range
            && !spill_range.is_whole_columns()
            && !spill_range.is_whole_rows()
            && let Some(sheet) = workbook.sheet(&entry.sheet_id)
        {
            for (addr, cell) in sheet.data().iter_range_compact(spill_range) {
                if addr == entry.address {
                    continue;
                }
                let obstructed = !matches!(cell.content(), CellContent::Value(CellValue::Empty));
                if obstructed {
                    diagnostics.push(
                        Diagnostic::warning(
                            codes::VAL_SPILL_CONFLICT,
                            DiagnosticCategory::Validation,
                            format!(
                                "potential spill conflict: {}!{} is non-empty inside the declared spill range {}",
                                entry.sheet_name, addr, spill_range
                            ),
                            location.clone(),
                        )
                        .with_related(DiagnosticLocation::sheet_cell(
                            entry.sheet_name.clone(),
                            addr,
                        )),
                    );
                    break;
                }
            }
        }

        if let Some(deps) = all_deps.get(&key) {
            for dependency in deps {
                match dependency {
                    Dependency::WholeColumns { .. } | Dependency::WholeRows { .. } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_HUGE_RANGE,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} references an unbounded whole-row/column range",
                                    entry.sheet_name, entry.address
                                ),
                                location.clone(),
                            )
                            .with_note("prefer bounded ranges to keep calculation and dependency memory predictable"),
                        );
                    }
                    Dependency::Range {
                        sheet_id,
                        sheet_name,
                        bounds,
                    } => {
                        if bounds.cell_count() > limits.max_array_cells {
                            diagnostics.push(
                                Diagnostic::warning(
                                    codes::VAL_HUGE_RANGE,
                                    DiagnosticCategory::Validation,
                                    format!(
                                        "formula at {}!{} references {} cells on {} (exceeds max_array_cells {})",
                                        entry.sheet_name,
                                        entry.address,
                                        bounds.cell_count(),
                                        sheet_name,
                                        limits.max_array_cells
                                    ),
                                    location.clone(),
                                )
                                .with_related(DiagnosticLocation::sheet_range(
                                    sheet_name.clone(),
                                    *bounds,
                                ))
                                .with_note(format!("sheet id {sheet_id}")),
                            );
                        }
                    }
                    Dependency::Dynamic { function, call } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_VOLATILE_DYNAMIC,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} uses dynamic reference function {function} ({call})",
                                    entry.sheet_name, entry.address
                                ),
                                location.clone(),
                            )
                            .with_note("dynamic references are not resolved to static dependency edges"),
                        );
                    }
                    Dependency::Volatile { function } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_VOLATILE_DYNAMIC,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} uses volatile function {function}",
                                    entry.sheet_name, entry.address
                                ),
                                location.clone(),
                            )
                            .with_note("volatile results depend on the injected environment and recalc policy"),
                        );
                    }
                    Dependency::Capability { function } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_CAPABILITY_FUNCTION,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} uses capability-gated function {function}",
                                    entry.sheet_name, entry.address
                                ),
                                location.clone(),
                            )
                            .with_note("results depend on host capabilities and may evaluate to an Excel error when unavailable"),
                        );
                    }
                    Dependency::External { target, sheets, .. } => {
                        diagnostics.push(
                            Diagnostic::warning(
                                codes::VAL_EXTERNAL_LINK,
                                DiagnosticCategory::Validation,
                                format!(
                                    "formula at {}!{} references external workbook {} ({}); external links are never followed",
                                    entry.sheet_name,
                                    entry.address,
                                    target.display_label(),
                                    sheets
                                ),
                                location.clone(),
                            ),
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    // Declared external links are never followed implicitly.
    for link in workbook.external_links() {
        diagnostics.push(Diagnostic::warning(
            codes::VAL_EXTERNAL_LINK,
            DiagnosticCategory::Validation,
            format!(
                "workbook declares external link {} ({}) which is never followed implicitly",
                link.index(),
                link.book().target()
            ),
            DiagnosticLocation::input(format!("external_link:{}", link.index())),
        ));
    }

    // Duplicate defined names / tables (defensive: core workbook validation
    // already rejects these, but static validation re-checks the model).
    let mut name_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for defined in workbook.defined_names() {
        let scope = match defined.scope() {
            teburu_core::DefinedNameScope::Workbook => "workbook".to_owned(),
            teburu_core::DefinedNameScope::Sheet(sheet) => sheet.to_string().to_owned(),
        };
        *name_counts
            .entry((scope, defined.name().to_lowercase()))
            .or_default() += 1;
    }
    for ((_scope, name), count) in &name_counts {
        if *count > 1 {
            diagnostics.push(Diagnostic::error(
                codes::VAL_DUPLICATE_NAME,
                DiagnosticCategory::Validation,
                format!("duplicate defined name {name:?} within the same scope"),
                DiagnosticLocation::input(name.clone()),
            ));
        }
    }
    let mut table_counts: BTreeMap<String, usize> = BTreeMap::new();
    for table in workbook.tables() {
        *table_counts.entry(table.name().to_lowercase()).or_default() += 1;
    }
    for (name, count) in &table_counts {
        if *count > 1 {
            diagnostics.push(Diagnostic::error(
                codes::VAL_DUPLICATE_NAME,
                DiagnosticCategory::Validation,
                format!("duplicate table name {name:?}"),
                DiagnosticLocation::input(name.clone()),
            ));
        }
    }

    // Graph cycles vs iterative calculation settings.
    let iterate = workbook.calc_settings().iterate();
    for component in graph.cycles() {
        let mut locations: Vec<CellLocation> = component
            .iter()
            .filter_map(|node_id| graph_node_location(graph, node_id))
            .collect();
        locations.sort();
        locations.dedup();
        let Some(first) = locations.first() else {
            continue;
        };
        let diagnostic = Diagnostic::new(
            codes::VAL_CYCLE,
            if iterate {
                Severity::Warning
            } else {
                Severity::Error
            },
            DiagnosticCategory::Validation,
            format!(
                "circular dependency involving {} cell(s): {}",
                locations.len(),
                locations
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            first.to_diagnostic_location(),
        )
        .with_related_locations(
            locations
                .iter()
                .skip(1)
                .map(CellLocation::to_diagnostic_location),
        )
        .with_note(if iterate {
            "iterative calculation is enabled in workbook settings; verify convergence settings and intended circular dependency"
        } else {
            "enable iterative calculation in workbook settings or break the cycle"
        });
        diagnostics.push(diagnostic);
    }

    // Unused input binding warnings.
    for input in &manifest.inputs {
        let Some(target) = resolved_inputs.get(&input.name) else {
            continue;
        };
        let mut used = resolved_outputs
            .values()
            .any(|output| output.overlaps(target));
        if !used {
            'search: for deps in all_deps.values() {
                for dependency in deps {
                    if dependency_targets_range(dependency, target) {
                        used = true;
                        break 'search;
                    }
                }
            }
        }
        if !used {
            diagnostics.push(Diagnostic::warning(
                codes::BIND_UNUSED,
                DiagnosticCategory::Binding,
                format!(
                    "input binding {:?} targets {}!{} but no formula or output depends on it",
                    input.name, target.sheet_name, target.range
                ),
                DiagnosticLocation::input(input.name.clone()),
            ));
        }
    }

    // Lints.
    diagnostics.extend(run_lints(
        workbook,
        bound,
        manifest,
        resolved_inputs,
        lint_config,
    ));

    diagnostics.sort();
    diagnostics.dedup();
    diagnostics
}
