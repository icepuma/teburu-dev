use super::{
    BTreeMap, GraphValue, ModelIndex, RangeBounds, RangeForm, RangeKey, RangeSheetScope, RangeSpec,
    ReferenceQualifier, ResolutionStatus, ResolvedRange, SheetId, SheetMeta, SheetRange,
    put_bounds_properties, put_str, put_text, sheet_range_text,
};
use crate::Text;

pub(super) fn single_sheet_range_spec(
    sheet_key_name: &str,
    sheet: Option<(SheetId, Text)>,
    bounds: RangeBounds,
    resolution: ResolutionStatus,
) -> RangeSpec {
    let form = bounds.canonical_form();
    let key = RangeKey::new(
        form,
        RangeSheetScope::Single(sheet_key_name.to_owned()),
        Some(bounds),
        None,
    );
    let display = if bounds.is_single_cell() {
        Text::from_sheet_cell(sheet_key_name, &Text::from_cell_addr(bounds.top_left()))
    } else {
        Text::from_display(format_args!("{sheet_key_name}!{bounds}"))
    };
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "sheet", sheet_key_name);
    let sheet_id = sheet.map(|(id, text)| {
        put_text(&mut properties, "sheet_id", text);
        id
    });
    put_bounds_properties(&mut properties, bounds);
    let resolved = if resolution == ResolutionStatus::Resolved {
        sheet_id.map(|id| ResolvedRange {
            sheet_ids: vec![id],
            bounds,
        })
    } else {
        None
    };
    RangeSpec::new(key, display, resolution, properties).with_resolved(resolved)
}

fn three_d_range_spec(
    index: &ModelIndex,
    first: &str,
    last: &str,
    bounds: RangeBounds,
) -> RangeSpec {
    let start_meta = index.sheet_meta_by_folded(first);
    let end_meta = index.sheet_meta_by_folded(last);
    let (start_key, start_display) = match start_meta {
        Some(meta) => (meta.name.to_string(), meta.name.to_string()),
        None => (first.to_lowercase(), first.to_lowercase()),
    };
    let (end_key, end_display) = match end_meta {
        Some(meta) => (meta.name.to_string(), meta.name.to_string()),
        None => (last.to_lowercase(), last.to_lowercase()),
    };
    let resolved_ids: Option<Vec<SheetId>> = match (start_meta, end_meta) {
        (Some(start), Some(end)) if start.tab_index <= end.tab_index => Some(
            index.sheets[start.tab_index..=end.tab_index]
                .iter()
                .map(|meta| meta.id.clone())
                .collect(),
        ),
        _ => None,
    };
    let resolution = if resolved_ids.is_some() {
        ResolutionStatus::Resolved
    } else {
        ResolutionStatus::Unresolved
    };
    let key = RangeKey::new(
        RangeForm::ThreeD,
        RangeSheetScope::ThreeD {
            start: start_key.clone(),
            end: end_key.clone(),
        },
        Some(bounds),
        None,
    );
    let display = format!("{start_display}:{end_display}!{}", bounds.to_a1());
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "start_sheet", &start_key);
    put_str(&mut properties, "end_sheet", &end_key);
    if let Some(ids) = &resolved_ids {
        if let Some(first_id) = ids.first() {
            put_str(
                &mut properties,
                "start_sheet_id",
                first_id.to_text().as_str(),
            );
        }
        if let Some(last_id) = ids.last() {
            put_str(&mut properties, "end_sheet_id", last_id.to_text().as_str());
        }
        properties.insert(
            Text::from_static("sheet_ids"),
            GraphValue::array(
                ids.iter()
                    .map(|id| GraphValue::String(id.to_string().into())),
            ),
        );
    }
    put_bounds_properties(&mut properties, bounds);
    let resolved = resolved_ids.map(|sheet_ids| ResolvedRange { sheet_ids, bounds });
    RangeSpec::new(key, display, resolution, properties).with_resolved(resolved)
}

pub(super) fn external_range_spec(
    workbook: &str,
    sheets: &str,
    bounds: Option<RangeBounds>,
    name: Option<&str>,
) -> RangeSpec {
    let normalized_name = name.map(str::to_lowercase);
    let detail = normalized_name.as_ref().map(|name| format!("name:{name}"));
    let key = RangeKey::new(
        RangeForm::External,
        RangeSheetScope::External {
            workbook: workbook.to_owned(),
            sheets: sheets.to_owned(),
        },
        bounds,
        detail,
    );
    let body = match (&normalized_name, bounds) {
        (Some(name), _) => name.clone(),
        (None, Some(bounds)) => bounds.to_a1(),
        (None, None) => String::new(),
    };
    let display = format!("[{workbook}]{sheets}!{body}");
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "workbook", workbook);
    put_str(&mut properties, "sheets", sheets);
    if let Some(bounds) = bounds {
        put_bounds_properties(&mut properties, bounds);
    }
    if let Some(name) = &normalized_name {
        put_str(&mut properties, "name", name);
    }
    RangeSpec::new(key, display, ResolutionStatus::External, properties)
        .with_external_target(Some(workbook.to_owned()))
}

pub(super) fn build_ref_range_spec(
    index: &ModelIndex,
    current: &SheetMeta,
    qualifier: Option<&ReferenceQualifier>,
    bounds: RangeBounds,
) -> RangeSpec {
    match qualifier {
        Some(qualifier) => {
            if let Some(workbook) = qualifier.workbook.as_ref() {
                return external_range_spec(
                    workbook,
                    &sheet_range_text(&qualifier.sheets),
                    Some(bounds),
                    None,
                );
            }
            match &qualifier.sheets {
                SheetRange::Single(sheet_name) => {
                    if let Some(meta) = index.sheet_meta_by_folded(sheet_name) {
                        single_sheet_range_spec(
                            &meta.name,
                            Some(meta.id_pair()),
                            bounds,
                            ResolutionStatus::Resolved,
                        )
                    } else {
                        single_sheet_range_spec(
                            &sheet_name.to_lowercase(),
                            None,
                            bounds,
                            ResolutionStatus::Unresolved,
                        )
                    }
                }
                SheetRange::Range { first, last } => three_d_range_spec(index, first, last, bounds),
            }
        }
        None => single_sheet_range_spec(
            &current.name,
            Some(current.id_pair()),
            bounds,
            ResolutionStatus::Resolved,
        ),
    }
}

pub(super) fn unresolved_name_spec(
    index: &ModelIndex,
    qualifier: Option<&ReferenceQualifier>,
    current: &SheetMeta,
    name: &str,
) -> RangeSpec {
    let folded = name.to_lowercase();
    match qualifier {
        Some(qualifier) if qualifier.workbook.is_some() => external_range_spec(
            qualifier.workbook.as_deref().unwrap_or_default(),
            &sheet_range_text(&qualifier.sheets),
            None,
            Some(&folded),
        ),
        Some(qualifier) => match &qualifier.sheets {
            SheetRange::Single(sheet_name) => {
                let scope_name = index
                    .sheet_meta_by_folded(sheet_name)
                    .map_or_else(|| sheet_name.to_lowercase(), |meta| meta.name.to_string());
                let key = RangeKey::new(
                    RangeForm::UnresolvedName,
                    RangeSheetScope::Single(scope_name.clone()),
                    None,
                    Some(folded.clone()),
                );
                let display = format!("{scope_name}!{folded}");
                let mut properties = BTreeMap::new();
                put_str(&mut properties, "sheet", &scope_name);
                put_str(&mut properties, "name", &folded);
                RangeSpec::new(key, display, ResolutionStatus::Unresolved, properties)
            }
            SheetRange::Range { first, last } => {
                let start_name = index
                    .sheet_meta_by_folded(first)
                    .map_or_else(|| first.to_lowercase(), |meta| meta.name.to_string());
                let end_name = index
                    .sheet_meta_by_folded(last)
                    .map_or_else(|| last.to_lowercase(), |meta| meta.name.to_string());
                let key = RangeKey::new(
                    RangeForm::UnresolvedName,
                    RangeSheetScope::ThreeD {
                        start: start_name.clone(),
                        end: end_name.clone(),
                    },
                    None,
                    Some(folded.clone()),
                );
                let display = format!("{start_name}:{end_name}!{folded}");
                let mut properties = BTreeMap::new();
                put_str(&mut properties, "start_sheet", &start_name);
                put_str(&mut properties, "end_sheet", &end_name);
                put_str(&mut properties, "name", &folded);
                RangeSpec::new(key, display, ResolutionStatus::Unresolved, properties)
            }
        },
        None => {
            let key = RangeKey::new(
                RangeForm::UnresolvedName,
                RangeSheetScope::Single(current.name.to_string()),
                None,
                Some(folded.clone()),
            );
            let display = format!("{}!{folded}", current.name);
            let mut properties = BTreeMap::new();
            put_str(&mut properties, "sheet", &current.name);
            put_str(&mut properties, "name", &folded);
            RangeSpec::new(key, display, ResolutionStatus::Unresolved, properties)
        }
    }
}

pub(super) fn dynamic_spec(function: &str, call: &str) -> RangeSpec {
    let key = RangeKey::new(
        RangeForm::Dynamic,
        RangeSheetScope::None,
        None,
        Some(call.to_owned()),
    );
    let mut properties = BTreeMap::new();
    put_str(&mut properties, "dynamic_function", function);
    put_str(&mut properties, "call", call);
    let display = call.to_owned();
    RangeSpec::new(key, display, ResolutionStatus::Dynamic, properties)
}
