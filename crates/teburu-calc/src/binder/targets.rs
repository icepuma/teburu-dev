//! Resolve workbook, sheet and range targets.

use super::{
    BoundReference, ExternalLink, ExternalTarget, ModelIndex, RangeRef, ReferenceForm,
    ReferenceQualifier, ReferenceResolution, SheetMeta, SheetRange, SheetTarget,
    UnresolvedReference, Workbook,
};

fn basename_folded(text: &str) -> String {
    text.rsplit(['/', '\\'])
        .next()
        .unwrap_or(text)
        .to_lowercase()
}

pub(super) fn resolve_external_target(workbook: &Workbook, qualifier: &str) -> ExternalTarget {
    let trimmed = qualifier.trim();
    if let Ok(index) = trimmed.parse::<u32>()
        && let Some(link) = workbook
            .external_links()
            .iter()
            .find(|link| link.index() == index)
    {
        return declared_external_target(link);
    }
    let folded = qualifier.to_lowercase();
    let base = basename_folded(qualifier);
    for link in workbook.external_links() {
        let target = link.book().target();
        let target_folded = target.to_lowercase();
        let target_base = basename_folded(target);
        if target_folded == folded || target_base == folded || target_base == base {
            return declared_external_target(link);
        }
    }
    ExternalTarget {
        declared: false,
        link_index: None,
        target: folded,
        sheet_names: Vec::new(),
    }
}

fn declared_external_target(link: &ExternalLink) -> ExternalTarget {
    ExternalTarget {
        declared: true,
        link_index: Some(link.index()),
        target: link.book().target().to_owned(),
        sheet_names: link.book().sheet_names().to_vec(),
    }
}

pub(super) fn sheet_range_text(sheets: &SheetRange) -> String {
    match sheets {
        SheetRange::Single(sheet) => sheet.clone(),
        SheetRange::Range { first, last } => format!("{first}:{last}"),
    }
}

pub(super) fn form_for_bounds(bounds: RangeRef, three_d: bool, external: bool) -> ReferenceForm {
    if external {
        return ReferenceForm::External;
    }
    if three_d {
        return ReferenceForm::ThreeD;
    }
    match bounds {
        RangeRef::WholeColumns { .. } => ReferenceForm::WholeColumns,
        RangeRef::WholeRows { .. } => ReferenceForm::WholeRows,
        RangeRef::Cells { start, end } => {
            if start.addr() == end.addr() {
                ReferenceForm::Cell
            } else {
                ReferenceForm::Range
            }
        }
    }
}

pub(super) fn resolve_bound_reference(
    index: &ModelIndex<'_>,
    current: &SheetMeta,
    qualifier: Option<&ReferenceQualifier>,
    bounds: RangeRef,
) -> BoundReference {
    match qualifier {
        None => BoundReference {
            form: form_for_bounds(bounds, false, false),
            bounds,
            resolution: ReferenceResolution::Local(SheetTarget::Single {
                sheet_id: current.id.clone(),
                sheet_name: current.name.clone(),
            }),
        },
        Some(qualifier) => {
            if let Some(workbook_name) = qualifier.workbook.as_ref() {
                let target = resolve_external_target(index.workbook, workbook_name);
                return BoundReference {
                    form: ReferenceForm::External,
                    bounds,
                    resolution: ReferenceResolution::External {
                        target,
                        sheets: sheet_range_text(&qualifier.sheets),
                    },
                };
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    if let Some(meta) = index.sheet_meta_by_name(sheet_name) {
                        BoundReference {
                            form: form_for_bounds(bounds, false, false),
                            bounds,
                            resolution: ReferenceResolution::Local(SheetTarget::Single {
                                sheet_id: meta.id.clone(),
                                sheet_name: meta.name.clone(),
                            }),
                        }
                    } else {
                        BoundReference {
                            form: form_for_bounds(bounds, false, false),
                            bounds,
                            resolution: ReferenceResolution::Unresolved(UnresolvedReference {
                                reason: format!("sheet '{sheet_name}' does not exist"),
                                sheet: Some(sheet_name.to_lowercase()),
                                start_sheet: None,
                                end_sheet: None,
                            }),
                        }
                    }
                }
                SheetRange::Range { first, last } => {
                    let start = index.sheet_meta_by_name(first);
                    let end = index.sheet_meta_by_name(last);
                    match (start, end) {
                        (Some(start), Some(end)) if start.tab_index <= end.tab_index => {
                            let sheet_metas = index
                                .sheets
                                .get(start.tab_index..=end.tab_index)
                                .unwrap_or(&[]);
                            let sheet_ids =
                                sheet_metas.iter().map(|meta| meta.id.clone()).collect();
                            let sheet_names =
                                sheet_metas.iter().map(|meta| meta.name.clone()).collect();
                            BoundReference {
                                form: ReferenceForm::ThreeD,
                                bounds,
                                resolution: ReferenceResolution::Local(SheetTarget::ThreeD {
                                    start_sheet_id: start.id.clone(),
                                    start_sheet_name: start.name.clone(),
                                    end_sheet_id: end.id.clone(),
                                    end_sheet_name: end.name.clone(),
                                    sheet_ids,
                                    sheet_names,
                                }),
                            }
                        }
                        (Some(_), Some(_)) => BoundReference {
                            form: ReferenceForm::ThreeD,
                            bounds,
                            resolution: ReferenceResolution::Unresolved(UnresolvedReference {
                                reason: "3D sheet range is reversed in workbook tab order"
                                    .to_owned(),
                                sheet: None,
                                start_sheet: Some(first.to_lowercase()),
                                end_sheet: Some(last.to_lowercase()),
                            }),
                        },
                        (start_meta, end_meta) => {
                            let reason = match (start_meta.is_some(), end_meta.is_some()) {
                                (false, false) => format!(
                                    "3D sheet range start '{first}' and end '{last}' do not exist"
                                ),
                                (false, true) => {
                                    format!("3D sheet range start '{first}' does not exist")
                                }
                                (true, false) => {
                                    format!("3D sheet range end '{last}' does not exist")
                                }
                                (true, true) => "invalid 3D sheet range".to_owned(),
                            };
                            BoundReference {
                                form: ReferenceForm::ThreeD,
                                bounds,
                                resolution: ReferenceResolution::Unresolved(UnresolvedReference {
                                    reason,
                                    sheet: None,
                                    start_sheet: Some(first.to_lowercase()),
                                    end_sheet: Some(last.to_lowercase()),
                                }),
                            }
                        }
                    }
                }
            }
        }
    }
}
