use super::{
    BTreeMap, BindFailure, BindOptions, BindResult, CellAddr, DIAG_SHARED_MASTER_MISSING,
    DIAG_SHARED_TRANSLATION, DIAG_SHEET_MISSING, Diagnostic, DiagnosticCategory,
    DiagnosticLocation, FormulaKind, ModelIndex, SharedMasters, Sheet, SheetId, Workbook,
    bind_formula_in_index, opaque_result, parse_formula_with_limits, span_end_u32,
};

impl SharedMasters {
    pub(super) fn find(
        &mut self,
        sheet: &Sheet,
        index: u32,
        hint: Option<CellAddr>,
    ) -> Option<(CellAddr, String)> {
        let master = |addr| {
            let cell = sheet.data().get_compact(addr)?;
            let formula = cell.formula()?;
            (!formula.is_empty_text()
                && matches!(formula.kind(),FormulaKind::Shared{index:i,..} if i == index))
            .then(|| (addr, formula.raw_text().to_owned()))
        };
        if let Some(found) = hint.and_then(master) {
            return Some(found);
        }
        let addresses = self.addresses.get_or_insert_with(|| {
            let mut first = BTreeMap::new();
            for (addr, cell) in sheet.data().iter_compact() {
                if let Some(f) = cell.formula()
                    && !f.is_empty_text()
                    && let FormulaKind::Shared { index, .. } = f.kind()
                {
                    first.entry(index).or_insert(addr);
                }
            }
            first
        });
        addresses.get(&index).copied().and_then(master)
    }

    pub(super) fn translate(
        &mut self,
        master: CellAddr,
        raw: &str,
        address: CellAddr,
        limits: &teburu_formula::Limits,
    ) -> Result<String, Vec<Diagnostic>> {
        let rows = i64::from(address.row()) - i64::from(master.row());
        let cols = i64::from(address.col()) - i64::from(master.col());
        if let std::collections::btree_map::Entry::Vacant(slot) = self.parsed.entry(master)
            && let Ok(parsed) = parse_formula_with_limits(raw, limits)
        {
            slot.insert(parsed.expr().clone());
        }
        if let Some(expr) = self.parsed.get(&master)
            && let Ok(shifted) = teburu_formula::translate_ast(expr, rows, cols)
        {
            return Ok(teburu_formula::print_expr(&shifted));
        }
        // Keep the original error spans and diagnostic codes for invalid input.
        Err(crate::translate::translate_formula_with_limits(raw, rows, cols, limits).diagnostics)
    }
}

/// Expands and binds a shared-formula member using explicit master text and
/// addresses.
///
/// The master formula is translated by the member-minus-master offset, then
/// bound with `options` updated to use the member cell anchor. Failure to
/// translate (out-of-bounds/parse error) returns an opaque result with
/// diagnostics instead of panicking.
#[must_use]
pub fn bind_shared_formula_member(
    workbook: &Workbook,
    sheet_id: &SheetId,
    member_addr: CellAddr,
    master_addr: CellAddr,
    master_raw: &str,
    options: &BindOptions,
) -> BindResult {
    let index = ModelIndex::new(workbook);
    let Some(sheet_meta) = index.sheet_meta_by_id(sheet_id).cloned() else {
        let diagnostic = Diagnostic::error(
            DIAG_SHEET_MISSING,
            DiagnosticCategory::Formula,
            format!("sheet id {sheet_id} is not present in the workbook"),
            DiagnosticLocation::formula_span(None, Some(member_addr), 0, 0),
        );
        return opaque_result(
            master_raw.to_owned(),
            BindFailure::SheetNotFound {
                sheet_id: sheet_id.to_string().to_owned(),
            },
            vec![diagnostic],
        );
    };
    if master_raw.trim().is_empty() {
        let diagnostic = Diagnostic::error(
            DIAG_SHARED_MASTER_MISSING,
            DiagnosticCategory::Formula,
            "shared formula master has no formula text",
            DiagnosticLocation::formula_span(
                Some(sheet_meta.name.clone()),
                Some(member_addr),
                0,
                0,
            ),
        );
        return opaque_result(
            String::new(),
            BindFailure::SharedFormulaMasterMissing { shared_index: None },
            vec![diagnostic],
        );
    }
    let row_delta = i64::from(member_addr.row()) - i64::from(master_addr.row());
    let col_delta = i64::from(member_addr.col()) - i64::from(master_addr.col());
    let translated = crate::translate::translate_formula_with_limits(
        master_raw,
        row_delta,
        col_delta,
        &options.limits,
    );
    let translated_diagnostics = translated.diagnostics.clone();
    if let Some(translated) = translated.translated {
        let mut member_options = options.clone();
        member_options.anchor = Some(member_addr);
        let mut result =
            bind_formula_in_index(&index, sheet_id, &translated.canonical, &member_options);
        if !translated_diagnostics.is_empty() {
            result.diagnostics.extend(translated_diagnostics);
            result.diagnostics.sort();
            result.diagnostics.dedup();
        }
        result
    } else {
        let mut diagnostics = translated.diagnostics;
        diagnostics.push(Diagnostic::error(
            DIAG_SHARED_TRANSLATION,
            DiagnosticCategory::Formula,
            "shared formula master could not be translated to the member cell",
            DiagnosticLocation::formula_span(
                Some(sheet_meta.name.clone()),
                Some(member_addr),
                0,
                span_end_u32(master_raw.len()),
            ),
        ));
        opaque_result(
            master_raw.to_owned(),
            BindFailure::SharedFormulaTranslation {
                message: "shared formula translation failed".to_owned(),
            },
            diagnostics,
        )
    }
}
