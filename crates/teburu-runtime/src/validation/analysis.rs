use super::{
    BTreeMap, BTreeSet, BindingManifest, BoundWorkbook, CalcValue, CellAddr, CellLocation,
    CellValue, ConversionError, DateSystem, Dependency, Diagnostic, DiagnosticCategory,
    DiagnosticLocation, ErrorAnalysis, ErrorCell, ErrorKind, ExcelError, MAX_AFFECTED_CELLS,
    MAX_EXPLAIN_DEPTH, MAX_EXPLAIN_ROOTS, OutputErrorState, OutputValue, ResolvedTarget, SheetId,
    Workbook, WorkbookEvaluation, WorkbookGraph, cell_location, codes, convert_output_value,
    dependency_matches_location, effective_value, extract_dependencies, graph_node_location,
    raw_output_from_calc, sheet_meta_map,
};

fn error_cells_within_target(
    error_locations: &[CellLocation],
    target: &ResolvedTarget,
) -> Vec<CellLocation> {
    error_locations
        .iter()
        .filter(|location| location.sheet_id == target.sheet_id && target.contains(location.cell))
        .cloned()
        .collect()
}

pub(crate) fn read_raw_output(
    workbook: &Workbook,
    resolved: &ResolvedTarget,
    shape: crate::binding::BindingShape,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
) -> Result<OutputValue, ConversionError> {
    if resolved.rows == 1 && resolved.cols == 1 {
        let anchor = resolved.top_left();
        if shape.is_matrix()
            && let Some(spill_range) = evaluation.spill_range(&resolved.sheet_id, anchor)
            && !(spill_range.row_count() == 1 && spill_range.col_count() == 1)
        {
            return read_raw_grid(
                workbook,
                evaluation,
                overlays,
                &resolved.sheet_id,
                spill_range,
            );
        }
        let value = effective_value(workbook, evaluation, overlays, &resolved.sheet_id, anchor);
        return raw_output_from_calc(&value);
    }
    read_raw_grid(
        workbook,
        evaluation,
        overlays,
        &resolved.sheet_id,
        resolved.range,
    )
}

fn read_raw_grid(
    workbook: &Workbook,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    sheet_id: &SheetId,
    range: teburu_core::address::RangeRef,
) -> Result<OutputValue, ConversionError> {
    let top = range.top_left();
    let bottom = range.bottom_right();
    let rows = usize::try_from(range.row_count()).unwrap_or(usize::MAX);
    let cols = usize::try_from(range.col_count()).unwrap_or(usize::MAX);
    let capacity = rows.checked_mul(cols).unwrap_or(0);
    if capacity > 1_000_000 {
        return Err(ConversionError::MatrixLimitExceeded {
            cells: capacity as u64,
            limit: 1_000_000,
        });
    }
    let mut values = Vec::with_capacity(capacity);
    for row in top.row()..=bottom.row() {
        for col in top.col()..=bottom.col() {
            let Some(addr) = CellAddr::new(row, col).ok() else {
                return Err(ConversionError::UnsupportedValue { kind: "cell" });
            };
            let value = effective_value(workbook, evaluation, overlays, sheet_id, addr);
            values.push(raw_output_from_calc(&value)?);
        }
    }
    let matrix = crate::value::Matrix::new(rows, cols, values)?;
    Ok(OutputValue::Matrix(matrix))
}

fn find_error_in_output(value: &OutputValue) -> Option<ExcelError> {
    match value {
        OutputValue::Error(error) => Some(*error),
        OutputValue::Matrix(matrix) => matrix.values().iter().find_map(find_error_in_output),
        _ => None,
    }
}

fn resolve_defined_name_ref(
    workbook: &Workbook,
    name: &str,
    scope: &teburu_core::workbook::DefinedNameScope,
    scope_sheet_name: Option<&str>,
) -> Option<(SheetId, teburu_core::address::RangeRef)> {
    let defined = workbook
        .defined_names()
        .iter()
        .find(|entry| entry.name().eq_ignore_ascii_case(name) && entry.scope() == scope)?;
    let raw = defined.refers_to().trim().trim_start_matches('=').trim();
    let (sheet_part, ref_part) = match raw.rsplit_once('!') {
        Some((sheet, target)) => {
            let unquoted = sheet
                .strip_prefix('\'')
                .and_then(|rest| rest.strip_suffix('\''))
                .map_or_else(|| sheet.to_owned(), |inner| inner.replace("''", "'"));
            (Some(unquoted), target.trim())
        }
        None => (scope_sheet_name.map(str::to_owned), raw),
    };
    let sheet_id = match sheet_part {
        Some(sheet_name) => workbook.sheet_by_name(&sheet_name)?.id().clone(),
        None => match scope {
            teburu_core::workbook::DefinedNameScope::Sheet(sheet_id) => {
                workbook.sheet(sheet_id)?.id().clone()
            }
            teburu_core::workbook::DefinedNameScope::Workbook => return None,
        },
    };
    let cleaned = ref_part.replace('$', "");
    let range = if let Ok(range) = teburu_core::address::RangeRef::parse_a1(&cleaned) {
        range
    } else if let Ok(cell) = CellAddr::parse_a1(&cleaned) {
        teburu_core::address::RangeRef::single(teburu_core::address::CellRef::from(cell))
    } else {
        return None;
    };
    Some((sheet_id, range))
}

/// Immutable base-workbook metadata precomputed once per committed document.
pub(crate) struct BaseAnalysisCache<'a> {
    pub(crate) base_error_cells: &'a BTreeMap<(SheetId, CellAddr), ExcelError>,
    pub(crate) sheet_names: &'a BTreeMap<SheetId, String>,
    pub(crate) tab_indices: &'a BTreeMap<SheetId, usize>,
    pub(crate) cycle_cells: &'a [CellLocation],
}

pub(crate) fn collect_base_error_cells(
    workbook: &Workbook,
) -> BTreeMap<(SheetId, CellAddr), ExcelError> {
    let mut error_map = BTreeMap::new();
    for sheet in workbook.sheets() {
        for (addr, cell) in sheet.data().iter_compact() {
            if let Some(CellValue::Error(error)) = cell.cached_value() {
                error_map.insert((sheet.id().clone(), addr), *error);
            }
        }
    }
    error_map
}

pub(crate) fn collect_cycle_cells(
    graph: &WorkbookGraph,
    tab_indices: &BTreeMap<SheetId, usize>,
) -> Vec<CellLocation> {
    let mut cycle_cells: Vec<CellLocation> = Vec::new();
    for component in graph.cycles() {
        for node_id in component {
            if let Some(location) = graph_node_location(graph, &node_id) {
                cycle_cells.push(location);
            }
        }
    }
    cycle_cells.sort_by_key(|location| {
        (
            tab_indices
                .get(&location.sheet_id)
                .copied()
                .unwrap_or(usize::MAX),
            location.cell,
        )
    });
    cycle_cells.dedup();
    cycle_cells
}

/// Fast path when no base, evaluated, or overlaid cell has an Excel error.
#[expect(
    clippy::too_many_arguments,
    reason = "internal helper mirrors analyze_errors inputs"
)]
pub(crate) fn analyze_errors_without_cell_errors(
    workbook: &Workbook,
    manifest: &BindingManifest,
    resolved_outputs: &BTreeMap<String, ResolvedTarget>,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    date_system: DateSystem,
    sheet_names: &BTreeMap<SheetId, String>,
    cycle_cells: &[CellLocation],
) -> ErrorAnalysis {
    let mut diagnostics = Vec::new();
    let (output_states, output_errors) = evaluate_output_error_states(
        workbook,
        manifest,
        resolved_outputs,
        evaluation,
        overlays,
        date_system,
        sheet_names,
        &[],
        &[],
        &mut diagnostics,
    );
    diagnostics.sort();
    diagnostics.dedup();
    ErrorAnalysis {
        error_cells: Vec::new(),
        output_errors,
        output_states,
        cycle_cells: cycle_cells.to_vec(),
        diagnostics,
    }
}

/// Performs post-calc error analysis over a fresh evaluation.
///
/// `bound` supplies static formula dependencies (used to resolve error
/// precedents even when a referenced cell is blank in the base model),
/// `graph` supplies SCC cycles and dependent traversal, and `overlays` are the
/// active runtime input overlays.
#[expect(
    clippy::too_many_arguments,
    reason = "signature mirrors the underlying API/protocol shape"
)]
pub fn analyze_errors(
    workbook: &Workbook,
    bound: &BoundWorkbook,
    graph: &WorkbookGraph,
    manifest: &BindingManifest,
    resolved_outputs: &BTreeMap<String, ResolvedTarget>,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    date_system: DateSystem,
) -> ErrorAnalysis {
    let (sheet_names, tab_indices) = sheet_meta_map(workbook);
    let base_error_cells = collect_base_error_cells(workbook);
    let cycle_cells = collect_cycle_cells(graph, &tab_indices);
    let cache = BaseAnalysisCache {
        base_error_cells: &base_error_cells,
        sheet_names: &sheet_names,
        tab_indices: &tab_indices,
        cycle_cells: &cycle_cells,
    };
    analyze_errors_cached(
        workbook,
        bound,
        graph,
        manifest,
        resolved_outputs,
        evaluation,
        overlays,
        date_system,
        &cache,
    )
    .0
}

/// Performs post-calc error analysis reusing precomputed immutable base-workbook
/// errors, sheet metadata, and graph SCC cycle cells, and reports whether
/// `evaluation.values` contained any Excel error value.
#[expect(
    clippy::too_many_arguments,
    reason = "internal helper mirrors analyze_errors inputs plus base cache"
)]
pub(crate) fn analyze_errors_cached(
    workbook: &Workbook,
    bound: &BoundWorkbook,
    graph: &WorkbookGraph,
    manifest: &BindingManifest,
    resolved_outputs: &BTreeMap<String, ResolvedTarget>,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    date_system: DateSystem,
    cache: &BaseAnalysisCache<'_>,
) -> (ErrorAnalysis, bool) {
    fn gather_roots(
        location: &CellLocation,
        direct_error_precedents: &BTreeMap<CellLocation, Vec<CellLocation>>,
        error_map_keys: &BTreeSet<(SheetId, CellAddr)>,
        cycle_set: &BTreeSet<CellLocation>,
        visited: &mut BTreeSet<CellLocation>,
        depth: usize,
        roots: &mut BTreeSet<CellLocation>,
    ) {
        if cycle_set.contains(location) {
            roots.insert(location.clone());
            return;
        }
        if roots.len() >= MAX_EXPLAIN_ROOTS {
            return;
        }
        if depth == 0 {
            roots.insert(location.clone());
            return;
        }
        let predecessors: Vec<CellLocation> = direct_error_precedents
            .get(location)
            .map(|list| {
                list.iter()
                    .filter(|candidate| {
                        error_map_keys.contains(&(candidate.sheet_id.clone(), candidate.cell))
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if predecessors.is_empty() {
            roots.insert(location.clone());
            return;
        }
        if !visited.insert(location.clone()) {
            return;
        }
        for predecessor in predecessors {
            gather_roots(
                &predecessor,
                direct_error_precedents,
                error_map_keys,
                cycle_set,
                visited,
                depth.saturating_sub(1),
                roots,
            );
        }
    }

    let sheet_names = cache.sheet_names;
    let tab_indices = cache.tab_indices;
    let mut error_map = cache.base_error_cells.clone();
    let mut eval_has_errors = false;
    // Apply the same precedence as effective_value without indexing every stored cell.
    for (key, value) in &evaluation.values {
        if let CalcValue::Error(error) = value {
            eval_has_errors = true;
            error_map.insert(key.clone(), *error);
        } else if !error_map.is_empty() {
            error_map.remove(key);
        }
    }
    for (key, value) in overlays {
        if let CalcValue::Error(error) = value {
            error_map.insert(key.clone(), *error);
        } else if !error_map.is_empty() {
            error_map.remove(key);
        }
    }

    if error_map.is_empty() {
        return (
            analyze_errors_without_cell_errors(
                workbook,
                manifest,
                resolved_outputs,
                evaluation,
                overlays,
                date_system,
                sheet_names,
                cache.cycle_cells,
            ),
            eval_has_errors,
        );
    }

    let mut error_locations: Vec<CellLocation> = error_map
        .keys()
        .filter_map(|(sheet_id, addr)| cell_location(sheet_id, *addr, sheet_names))
        .collect();
    error_locations.sort_by_key(|location| {
        (
            tab_indices
                .get(&location.sheet_id)
                .copied()
                .unwrap_or(usize::MAX),
            location.cell,
        )
    });

    // Static dependencies per formula cell. Only error cells need them.
    let mut formula_deps: BTreeMap<CellLocation, Vec<Dependency>> = BTreeMap::new();
    for entry in &bound.formulas {
        let Some(bound_formula) = entry.result.bound.as_ref() else {
            continue;
        };
        if let Some(location) = cell_location(&entry.sheet_id, entry.address, sheet_names) {
            let deps = extract_dependencies(bound_formula).dependencies;
            formula_deps.insert(location, deps);
        }
    }

    // Cycle cells from cached graph SCCs.
    let cycle_cells: Vec<CellLocation> = cache.cycle_cells.to_vec();
    let cycle_set: BTreeSet<CellLocation> = cycle_cells.iter().cloned().collect();

    // Direct error precedents keyed by cell location.
    let mut direct_error_precedents_sets: BTreeMap<CellLocation, BTreeSet<CellLocation>> =
        BTreeMap::new();
    let mut sorted_error_locations = error_locations.clone();
    sorted_error_locations.sort();
    for location in &sorted_error_locations {
        let Some(deps) = formula_deps.get(location) else {
            continue;
        };
        let mut precedents: BTreeSet<CellLocation> = BTreeSet::new();
        for dependency in deps {
            match dependency {
                Dependency::Cell {
                    sheet_id, address, ..
                } => {
                    if error_map.contains_key(&(sheet_id.clone(), *address))
                        && let Some(precedent) = cell_location(sheet_id, *address, sheet_names)
                    {
                        precedents.insert(precedent);
                    }
                }
                Dependency::Range {
                    sheet_id, bounds, ..
                }
                | Dependency::Structured {
                    sheet_id, bounds, ..
                } => {
                    for other in &error_locations {
                        if &other.sheet_id == sheet_id && bounds.contains(other.cell) {
                            precedents.insert(other.clone());
                        }
                    }
                }
                Dependency::ThreeD {
                    sheet_ids, bounds, ..
                } => {
                    for other in &error_locations {
                        if sheet_ids.contains(&other.sheet_id) && bounds.contains(other.cell) {
                            precedents.insert(other.clone());
                        }
                    }
                }
                Dependency::WholeColumns {
                    sheet_id,
                    first_col,
                    last_col,
                    ..
                } => {
                    for other in &error_locations {
                        if &other.sheet_id == sheet_id
                            && other.cell.col() >= *first_col
                            && other.cell.col() <= *last_col
                        {
                            precedents.insert(other.clone());
                        }
                    }
                }
                Dependency::WholeRows {
                    sheet_id,
                    first_row,
                    last_row,
                    ..
                } => {
                    for other in &error_locations {
                        if &other.sheet_id == sheet_id
                            && other.cell.row() >= *first_row
                            && other.cell.row() <= *last_row
                        {
                            precedents.insert(other.clone());
                        }
                    }
                }
                Dependency::Name {
                    name,
                    scope,
                    scope_sheet_name,
                } => {
                    if let Some((sheet_id, bounds)) =
                        resolve_defined_name_ref(workbook, name, scope, scope_sheet_name.as_deref())
                    {
                        for other in &error_locations {
                            if other.sheet_id == sheet_id && bounds.contains(other.cell) {
                                precedents.insert(other.clone());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        precedents.remove(location);
        if !precedents.is_empty() {
            direct_error_precedents_sets.insert(location.clone(), precedents);
        }
    }
    for edge in evaluation
        .dynamic_edges
        .iter()
        .filter(|_| !error_locations.is_empty())
    {
        if !error_map.contains_key(&edge.dependent) {
            continue;
        }
        let Some(dependent_loc) = cell_location(&edge.dependent.0, edge.dependent.1, sheet_names)
        else {
            continue;
        };
        let entry = direct_error_precedents_sets
            .entry(dependent_loc.clone())
            .or_default();
        for other in &error_locations {
            if other != &dependent_loc
                && other.sheet_id == edge.sheet_id
                && edge.bounds.contains(other.cell)
            {
                entry.insert(other.clone());
            }
        }
    }
    let direct_error_precedents: BTreeMap<CellLocation, Vec<CellLocation>> =
        direct_error_precedents_sets
            .into_iter()
            .map(|(location, set)| (location, set.into_iter().collect()))
            .collect();

    // Helper root-cause traversal bounded in depth and count.
    let error_map_keys: BTreeSet<(SheetId, CellAddr)> = error_map.keys().cloned().collect();

    // Dependents closure helper (graph + static deps + dynamic edges for blank cells).
    let dependent_cells = |location: &CellLocation| -> Vec<CellLocation> {
        let mut result: BTreeSet<CellLocation> = BTreeSet::new();
        let mut direct_formulas: Vec<CellLocation> = Vec::new();
        for (formula_location, deps) in &formula_deps {
            if formula_location == location {
                continue;
            }
            if deps.iter().any(|dependency| {
                dependency_matches_location(dependency, location)
                    || matches!(
                        dependency,
                        Dependency::Name {
                            name,
                            scope,
                            scope_sheet_name,
                        } if resolve_defined_name_ref(
                            workbook,
                            name,
                            scope,
                            scope_sheet_name.as_deref(),
                        )
                        .is_some_and(|(sheet_id, bounds)| {
                            sheet_id == location.sheet_id && bounds.contains(location.cell)
                        })
                    )
            }) {
                direct_formulas.push(formula_location.clone());
            }
        }
        for edge in &evaluation.dynamic_edges {
            if edge.sheet_id == location.sheet_id
                && edge.bounds.contains(location.cell)
                && let Some(dependent_loc) =
                    cell_location(&edge.dependent.0, edge.dependent.1, sheet_names)
                && &dependent_loc != location
            {
                direct_formulas.push(dependent_loc);
            }
        }
        if let Some(node_id) = graph.cell_node_id(&location.sheet_id, location.cell)
            && let Some(node) = graph.node(node_id)
        {
            for dependent_id in graph.transitive_dependents(&node.id) {
                if let Some(dependent) = graph_node_location(graph, &dependent_id) {
                    result.insert(dependent);
                }
            }
        }
        for formula_location in direct_formulas {
            result.insert(formula_location.clone());
            if let Some(node_id) =
                graph.cell_node_id(&formula_location.sheet_id, formula_location.cell)
                && let Some(node) = graph.node(node_id)
            {
                for dependent_id in graph.transitive_dependents(&node.id) {
                    if let Some(dependent) = graph_node_location(graph, &dependent_id) {
                        result.insert(dependent);
                    }
                }
            }
        }
        result.remove(location);
        result.into_iter().collect()
    };

    let affected_outputs_for =
        |dependents: &[CellLocation], location: &CellLocation| -> Vec<String> {
            let mut names = Vec::new();
            for output in &manifest.outputs {
                let Some(target) = resolved_outputs.get(&output.name) else {
                    continue;
                };
                let direct = target.sheet_id == location.sheet_id && target.contains(location.cell);
                let downstream = dependents.iter().any(|dependent| {
                    dependent.sheet_id == target.sheet_id && target.contains(dependent.cell)
                });
                if direct || downstream {
                    names.push(output.name.clone());
                }
            }
            names
        };

    let mut error_cells: Vec<ErrorCell> = Vec::new();
    for location in &error_locations {
        let key = (location.sheet_id.clone(), location.cell);
        let Some(&error) = error_map.get(&key) else {
            continue;
        };
        let in_cycle = cycle_set.contains(location);
        let kind = if in_cycle {
            ErrorKind::Cycle
        } else {
            ErrorKind::from_excel(error)
        };
        let direct_precedents: Vec<CellLocation> = direct_error_precedents
            .get(location)
            .cloned()
            .unwrap_or_default();
        let is_root_cause = in_cycle || direct_precedents.is_empty();
        let propagated_from = if is_root_cause {
            None
        } else {
            direct_precedents.first().cloned()
        };
        let mut roots_set: BTreeSet<CellLocation> = BTreeSet::new();
        if is_root_cause {
            roots_set.insert(location.clone());
        } else {
            let mut visited = BTreeSet::new();
            for predecessor in &direct_precedents {
                gather_roots(
                    predecessor,
                    &direct_error_precedents,
                    &error_map_keys,
                    &cycle_set,
                    &mut visited,
                    MAX_EXPLAIN_DEPTH.saturating_sub(1),
                    &mut roots_set,
                );
            }
            if roots_set.is_empty() {
                roots_set.insert(location.clone());
            }
        }
        let root_causes: Vec<CellLocation> =
            roots_set.into_iter().take(MAX_EXPLAIN_ROOTS).collect();
        let dependents = dependent_cells(location);
        let affected_outputs = affected_outputs_for(&dependents, location);
        error_cells.push(ErrorCell {
            location: location.clone(),
            error,
            kind,
            is_root_cause,
            in_cycle,
            formula: workbook
                .sheet(&location.sheet_id)
                .and_then(|sheet| sheet.data().get_compact(location.cell))
                .and_then(|cell| cell.formula().map(|formula| formula.raw_text().to_owned())),
            propagated_from,
            root_causes,
            affected_outputs,
            affected_cells: dependents.into_iter().take(MAX_AFFECTED_CELLS).collect(),
        });
    }

    // Diagnostics for error cells.
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for cell in &error_cells {
        let location = cell.location.to_diagnostic_location();
        if cell.in_cycle {
            diagnostics.push(
                Diagnostic::error(
                    codes::ERR_CYCLE,
                    DiagnosticCategory::Calculation,
                    format!("cycle error {} at {}", cell.error, cell.location),
                    location,
                )
                .with_note("cell participates in a circular dependency"),
            );
        } else if cell.is_root_cause {
            diagnostics.push(
                Diagnostic::error(
                    codes::ERR_ROOT_CAUSE,
                    DiagnosticCategory::Calculation,
                    format!("root-cause error {} at {}", cell.error, cell.location),
                    location,
                )
                .with_note(format!("error kind: {}", cell.kind)),
            );
        } else {
            let mut diagnostic = Diagnostic::warning(
                codes::ERR_PROPAGATED,
                DiagnosticCategory::Calculation,
                format!(
                    "error {} at {} propagated from {}",
                    cell.error,
                    cell.location,
                    cell.propagated_from
                        .as_ref()
                        .map_or_else(|| "a precedent".to_owned(), ToString::to_string)
                ),
                location,
            )
            .with_note(format!("error kind: {}", cell.kind));
            if let Some(origin) = &cell.propagated_from {
                diagnostic = diagnostic.with_related(origin.to_diagnostic_location());
            }
            diagnostics.push(diagnostic);
        }
    }

    // Per-output error state and diagnostics.
    let (output_states, output_errors) = evaluate_output_error_states(
        workbook,
        manifest,
        resolved_outputs,
        evaluation,
        overlays,
        date_system,
        sheet_names,
        &error_locations,
        &error_cells,
        &mut diagnostics,
    );

    diagnostics.sort();
    diagnostics.dedup();

    (
        ErrorAnalysis {
            error_cells,
            output_errors,
            output_states,
            cycle_cells,
            diagnostics,
        },
        eval_has_errors,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "shared output error evaluation helper"
)]
fn evaluate_output_error_states(
    workbook: &Workbook,
    manifest: &BindingManifest,
    resolved_outputs: &BTreeMap<String, ResolvedTarget>,
    evaluation: &WorkbookEvaluation,
    overlays: &BTreeMap<(SheetId, CellAddr), CalcValue>,
    date_system: DateSystem,
    sheet_names: &BTreeMap<SheetId, String>,
    error_locations: &[CellLocation],
    error_cells: &[ErrorCell],
    diagnostics: &mut Vec<Diagnostic>,
) -> (Vec<OutputErrorState>, Vec<OutputErrorState>) {
    let mut output_states: Vec<OutputErrorState> = Vec::new();
    let mut output_errors: Vec<OutputErrorState> = Vec::new();
    for output in &manifest.outputs {
        let Some(resolved) = resolved_outputs.get(&output.name) else {
            continue;
        };
        let cells_with_errors = error_cells_within_target(error_locations, resolved);
        let mut roots: BTreeSet<CellLocation> = BTreeSet::new();
        for location in &cells_with_errors {
            if let Some(entry) = error_cells
                .iter()
                .find(|candidate| &candidate.location == location)
            {
                for root in &entry.root_causes {
                    roots.insert(root.clone());
                }
            }
        }
        let raw = read_raw_output(workbook, resolved, output.shape, evaluation, overlays);
        let mut conversion_error: Option<String> = None;
        let mut excel_error: Option<ExcelError> = None;
        match raw {
            Ok(raw) => match convert_output_value(
                raw,
                &output.value_type,
                &output.shape,
                &output.constraints,
                resolved.rows,
                resolved.cols,
                date_system,
            ) {
                Ok(value) => {
                    excel_error = find_error_in_output(&value);
                }
                Err(error) => {
                    conversion_error = Some(error.to_string());
                }
            },
            Err(error) => {
                conversion_error = Some(error.to_string());
            }
        }
        if excel_error.is_none()
            && let Some(first) = cells_with_errors.first()
            && let Some(entry) = error_cells
                .iter()
                .find(|candidate| &candidate.location == first)
        {
            excel_error = Some(entry.error);
        }
        let state = OutputErrorState {
            output: output.name.clone(),
            fresh: true,
            excel_error,
            error_cells: cells_with_errors.clone(),
            root_causes: roots.into_iter().collect(),
            conversion_error,
        };
        if state.has_error() {
            let primary = if resolved.is_single_cell()
                && let Some(location) =
                    cell_location(&resolved.sheet_id, resolved.top_left(), sheet_names)
            {
                location.to_diagnostic_location()
            } else {
                DiagnosticLocation::sheet_range(resolved.sheet_name.clone(), resolved.range)
            };
            if let Some(error) = state.excel_error {
                let mut diagnostic = Diagnostic::error(
                    codes::ERR_OUTPUT,
                    DiagnosticCategory::Calculation,
                    format!("output {:?} resolves to Excel error {error}", output.name),
                    primary.clone(),
                )
                .with_note(format!("affected error cells: {}", state.error_cells.len()));
                if let Some(root) = state.root_causes.first() {
                    diagnostic = diagnostic.with_related(root.to_diagnostic_location());
                }
                diagnostics.push(diagnostic);
            }
            if let Some(conversion) = &state.conversion_error {
                diagnostics.push(Diagnostic::error(
                    codes::ERR_OUTPUT_CONVERSION,
                    DiagnosticCategory::Runtime,
                    format!(
                        "output {:?} failed typed conversion: {conversion}",
                        output.name
                    ),
                    primary,
                ));
            }
            output_errors.push(state.clone());
        }
        output_states.push(state);
    }
    (output_states, output_errors)
}
