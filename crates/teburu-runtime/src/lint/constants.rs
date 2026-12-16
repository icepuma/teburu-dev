//! Detect hard-coded values in repeated formula runs.

use super::{
    BTreeMap, BTreeSet, CellAddr, CellContent, CellValue, Diagnostic, DiagnosticLocation,
    FormulaInfo, LintRule, LintRuleSetting, RangeRef, ResolvedTarget, SheetId, Workbook,
    cell_in_ranges, dependency_touches_cell, diagnostic_with_confidence,
};

fn numeric_constant(sheet: &teburu_core::Sheet, addr: CellAddr) -> bool {
    matches!(
        sheet
            .data()
            .get_compact(addr)
            .as_deref()
            .map(teburu_core::Cell::content),
        Some(CellContent::Value(CellValue::Number(_)))
    )
}

fn formula_run_references_any(
    formulas: &[&FormulaInfo<'_>],
    sheet_id: &SheetId,
    constants: &[CellAddr],
) -> bool {
    for info in formulas {
        for dependency in &info.deps {
            for addr in constants {
                if dependency_touches_cell(dependency, sheet_id, *addr) {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn run_hard_coded_constant_lint(
    workbook: &Workbook,
    formulas: &[FormulaInfo<'_>],
    inputs: &[&ResolvedTarget],
    setting: LintRuleSetting,
    out: &mut Vec<Diagnostic>,
) {
    let formula_map: BTreeMap<(SheetId, CellAddr), &FormulaInfo<'_>> = formulas
        .iter()
        .filter(|info| info.bound.is_some())
        .map(|info| ((info.sheet_id.clone(), info.addr), info))
        .collect();
    let mut emitted: BTreeSet<(SheetId, u32, u32, u32, u32)> = BTreeSet::new();

    for sheet in workbook.sheets() {
        let sheet_id = sheet.id();
        // Vertical formula runs: group formula cells by column.
        let mut formulas_by_col: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for (addr, cell) in sheet.data().iter_compact() {
            if cell.formula().is_some()
                && let Some(_) = formula_map.get(&(sheet_id.clone(), addr))
            {
                formulas_by_col
                    .entry(addr.col())
                    .or_default()
                    .insert(addr.row());
            }
        }
        for (col, rows) in &formulas_by_col {
            let sorted: Vec<u32> = rows.iter().copied().collect();
            let mut start = 0usize;
            while start < sorted.len() {
                let mut end = start + 1;
                while end < sorted.len() && sorted[end] == sorted[end - 1].saturating_add(1) {
                    end += 1;
                }
                let run_rows = &sorted[start..end];
                if run_rows.len() >= 2 {
                    let run_formulas: Vec<&FormulaInfo<'_>> = run_rows
                        .iter()
                        .filter_map(|row| {
                            CellAddr::new(*row, *col).ok().and_then(|addr| {
                                formula_map.get(&(sheet_id.clone(), addr)).copied()
                            })
                        })
                        .collect();
                    if run_formulas.len() == run_rows.len() {
                        for neighbor_col in [col.checked_sub(1), col.checked_add(1)]
                            .into_iter()
                            .flatten()
                        {
                            if neighbor_col == 0 {
                                continue;
                            }
                            let mut constant_addrs = Vec::new();
                            for row in run_rows {
                                let Ok(addr) = CellAddr::new(*row, neighbor_col) else {
                                    continue;
                                };
                                if cell_in_ranges(inputs, sheet_id, addr) {
                                    continue;
                                }
                                if numeric_constant(sheet, addr) {
                                    constant_addrs.push(addr);
                                }
                            }
                            if constant_addrs.len() < 2 {
                                continue;
                            }
                            if formula_run_references_any(&run_formulas, sheet_id, &constant_addrs)
                            {
                                continue;
                            }
                            let first_row = run_rows.first().copied().unwrap_or(1);
                            let last_row = run_rows.last().copied().unwrap_or(first_row);
                            let first_col = (*col).min(neighbor_col);
                            let last_col = (*col).max(neighbor_col);
                            let key = (sheet_id.clone(), first_row, first_col, last_row, last_col);
                            if !emitted.insert(key) {
                                continue;
                            }
                            let Ok(top_left) = CellAddr::new(first_row, *col) else {
                                continue;
                            };
                            let Ok(bottom_right) = CellAddr::new(last_row, *col) else {
                                continue;
                            };
                            let formula_range = RangeRef::from_addrs(top_left, bottom_right).ok();
                            let primary = match formula_range {
                                Some(range) => {
                                    DiagnosticLocation::sheet_range(sheet.name().as_str(), range)
                                }
                                None => {
                                    DiagnosticLocation::sheet_cell(sheet.name().as_str(), top_left)
                                }
                            };
                            let related: Vec<DiagnosticLocation> = constant_addrs
                                .iter()
                                .take(4)
                                .map(|addr| {
                                    DiagnosticLocation::sheet_cell(sheet.name().as_str(), *addr)
                                })
                                .collect();
                            out.push(diagnostic_with_confidence(
                                LintRule::HardCodedConstant,
                                setting.severity,
                                format!(
                                    "{} numeric constant(s) sit next to formula range {}!{}:{} in column {}",
                                    constant_addrs.len(),
                                    sheet.name().as_str(),
                                    top_left,
                                    bottom_right,
                                    col
                                ),
                                primary,
                                related,
                            ));
                        }
                    }
                }
                start = end;
            }
        }

        // Horizontal formula runs: group formula cells by row.
        let mut formulas_by_row: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for (addr, cell) in sheet.data().iter_compact() {
            if cell.formula().is_some() && formula_map.contains_key(&(sheet_id.clone(), addr)) {
                formulas_by_row
                    .entry(addr.row())
                    .or_default()
                    .insert(addr.col());
            }
        }
        for (row, cols) in &formulas_by_row {
            let sorted: Vec<u32> = cols.iter().copied().collect();
            let mut start = 0usize;
            while start < sorted.len() {
                let mut end = start + 1;
                while end < sorted.len() && sorted[end] == sorted[end - 1].saturating_add(1) {
                    end += 1;
                }
                let run_cols = &sorted[start..end];
                if run_cols.len() >= 2 {
                    let run_formulas: Vec<&FormulaInfo<'_>> = run_cols
                        .iter()
                        .filter_map(|col| {
                            CellAddr::new(*row, *col).ok().and_then(|addr| {
                                formula_map.get(&(sheet_id.clone(), addr)).copied()
                            })
                        })
                        .collect();
                    if run_formulas.len() == run_cols.len() {
                        for neighbor_row in [row.checked_sub(1), row.checked_add(1)]
                            .into_iter()
                            .flatten()
                        {
                            if neighbor_row == 0 {
                                continue;
                            }
                            let mut constant_addrs = Vec::new();
                            for col in run_cols {
                                let Ok(addr) = CellAddr::new(neighbor_row, *col) else {
                                    continue;
                                };
                                if cell_in_ranges(inputs, sheet_id, addr) {
                                    continue;
                                }
                                if numeric_constant(sheet, addr) {
                                    constant_addrs.push(addr);
                                }
                            }
                            if constant_addrs.len() < 2 {
                                continue;
                            }
                            if formula_run_references_any(&run_formulas, sheet_id, &constant_addrs)
                            {
                                continue;
                            }
                            let first_col = run_cols.first().copied().unwrap_or(1);
                            let last_col = run_cols.last().copied().unwrap_or(first_col);
                            let first_row = (*row).min(neighbor_row);
                            let last_row = (*row).max(neighbor_row);
                            let key = (sheet_id.clone(), first_row, first_col, last_row, last_col);
                            if !emitted.insert(key) {
                                continue;
                            }
                            let Ok(top_left) = CellAddr::new(*row, first_col) else {
                                continue;
                            };
                            let Ok(bottom_right) = CellAddr::new(*row, last_col) else {
                                continue;
                            };
                            let formula_range = RangeRef::from_addrs(top_left, bottom_right).ok();
                            let primary = match formula_range {
                                Some(range) => {
                                    DiagnosticLocation::sheet_range(sheet.name().as_str(), range)
                                }
                                None => {
                                    DiagnosticLocation::sheet_cell(sheet.name().as_str(), top_left)
                                }
                            };
                            let related: Vec<DiagnosticLocation> = constant_addrs
                                .iter()
                                .take(4)
                                .map(|addr| {
                                    DiagnosticLocation::sheet_cell(sheet.name().as_str(), *addr)
                                })
                                .collect();
                            out.push(diagnostic_with_confidence(
                                LintRule::HardCodedConstant,
                                setting.severity,
                                format!(
                                    "{} numeric constant(s) sit next to formula range {}!{}:{} in row {}",
                                    constant_addrs.len(),
                                    sheet.name().as_str(),
                                    top_left,
                                    bottom_right,
                                    row
                                ),
                                primary,
                                related,
                            ));
                        }
                    }
                }
                start = end;
            }
        }
    }
}
