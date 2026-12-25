//! Local edits operate only on opt-in memory workbooks. A failed edit leaves
//! both the sheet data and the live object handles intact.
mod references;
mod sheets;
mod transfer;
pub(super) use transfer::Clipboard;
mod tables;

use super::{MemorySheet, MemoryWorkbook};
use crate::object_model::{
    CallArg, CollectionKind, HostObject, ObjectError, ObjectModelState, ObjectRef, Value,
    bind_args, value_to_i64, vba_error,
};
use teburu_core::SheetName;

fn local(state: &mut ObjectModelState) -> Result<&mut MemoryWorkbook, ObjectError> {
    state
        .host
        .local_edits()
        .ok_or_else(|| vba_error(1004, "Local editing is disabled"))
}

pub(in crate::object_model) fn call(
    state: &mut ObjectModelState,
    object: &mut HostObject,
    method: &str,
    args: &[CallArg],
) -> Option<Result<Value, ObjectError>> {
    state.host.local_edits()?;
    match (object, method.to_ascii_lowercase().as_str()) {
        (
            HostObject::Collection {
                kind: CollectionKind::Workbooks,
                ..
            },
            "add",
        ) => Some(crate::object_model::books::add(state, args)),
        (
            HostObject::Collection {
                kind: CollectionKind::Sheets | CollectionKind::Worksheets,
                ..
            },
            op @ ("copy" | "delete" | "move"),
        ) => {
            let names = state.host.sheet_names();
            Some(batch(state, &names, op, args))
        }
        (HostObject::SelectedSheets(names), op @ ("copy" | "delete" | "move")) => {
            Some(batch(state, names, op, args))
        }
        (
            HostObject::Collection {
                kind: CollectionKind::Sheets | CollectionKind::Worksheets,
                ..
            },
            "add",
        ) => Some(add(state, args)),
        (HostObject::Worksheet { name }, op @ ("copy" | "delete" | "move")) => {
            Some(change(state, name, op, args))
        }
        (
            HostObject::Collection {
                kind: kind @ (CollectionKind::ListRows | CollectionKind::ListColumns),
                table: Some(name),
                ..
            },
            "add",
        ) => Some(tables::insert(
            state,
            name,
            *kind == CollectionKind::ListColumns,
            args,
        )),
        (HostObject::Range(source), op @ ("copy" | "cut")) => {
            Some(transfer::copy(state, source, op == "cut", args))
        }
        (HostObject::Worksheet { name }, "paste") => Some(transfer::paste(state, name, args)),
        (HostObject::Chart { sheet, name }, "paste") => {
            Some(transfer::chart(state, sheet, name, args))
        }
        _ => None,
    }
}

fn placement(state: &ObjectModelState, args: &[Option<Value>]) -> Result<usize, ObjectError> {
    if args[0].is_some() && args[1].is_some() {
        return Err(vba_error(1004, "Specify Before or After"));
    }
    let anchor = match args[0].as_ref().or(args[1].as_ref()) {
        Some(Value::Object(Some(ObjectRef::HostObject(id)))) => match state.object(*id) {
            Some(HostObject::Worksheet { name }) => name.clone(),
            _ => return Err(vba_error(13, "Expected a worksheet")),
        },
        None => state.host.active_sheet(),
        _ => return Err(vba_error(13, "Expected a worksheet")),
    };
    state
        .host
        .sheet_names()
        .iter()
        .position(|n| n.eq_ignore_ascii_case(&anchor))
        .map(|i| i + usize::from(args[1].is_some()))
        .ok_or_else(|| vba_error(9, "Unknown sheet"))
}

fn editable(state: &mut ObjectModelState) -> Result<&mut MemoryWorkbook, ObjectError> {
    let wb = local(state)?;
    if wb.workbook_protection.structure {
        return Err(vba_error(1004, "Workbook structure is protected"));
    }
    Ok(wb)
}

fn add(state: &mut ObjectModelState, args: &[CallArg]) -> Result<Value, ObjectError> {
    let params = bind_args("Sheets.Add", &["Before", "After", "Count", "Type"], 0, args)?;
    let index = placement(state, &params)?;
    let count = params[2]
        .as_ref()
        .map(value_to_i64)
        .transpose()?
        .unwrap_or(1);
    if !(1..=255).contains(&count)
        || params[3]
            .as_ref()
            .map(value_to_i64)
            .transpose()?
            .is_some_and(|t| t != -4167)
    {
        return Err(vba_error(1004, "Expected 1 to 255 worksheets"));
    }
    let wb = editable(state)?;
    if wb.sheets.len() + count as usize > 1024 {
        return Err(vba_error(7, "Local worksheet limit exceeded"));
    }
    let mut next = 1;
    for offset in 0..count as usize {
        while wb.sheet_index(&format!("Sheet{next}")).is_some() {
            next += 1;
        }
        wb.sheets.insert(
            index + offset,
            MemorySheet {
                name: format!("Sheet{next}"),
                visibility: "visible".into(),
                ..MemorySheet::default()
            },
        );
        next += 1;
    }
    let name = wb.sheets[index].name.clone();
    wb.activate_local(&name);
    wb.revision += 1;
    wb.record_effect("sheet.add", &name, count.to_string());
    Ok(Value::Object(Some(state.alloc_worksheet(&name))))
}

fn change(
    state: &mut ObjectModelState,
    name: &mut String,
    op: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let moved_away = op == "delete" || op == "move" && args.is_empty();
    let result = batch(state, std::slice::from_ref(name), op, args)?;
    if moved_away {
        name.clear();
    }
    Ok(result)
}

fn batch(
    state: &mut ObjectModelState,
    names: &[String],
    op: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let pos = if op == "delete" {
        bind_args("Delete", &[], 0, args)?;
        None
    } else {
        let bound = bind_args(op, &["Before", "After"], 0, args)?;
        if bound.iter().all(Option::is_none) {
            None
        } else {
            Some(placement(state, &bound)?)
        }
    };
    let mut next = editable(state)?.clone();
    let indices = names
        .iter()
        .map(|name| {
            next.sheet_index(name)
                .ok_or_else(|| vba_error(9, "Missing sheet"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if indices.is_empty() {
        return Err(vba_error(9, "No sheets selected"));
    }
    if let Some(pos) = pos {
        if op == "move" {
            let target = pos - indices.iter().filter(|i| **i < pos).count();
            let moved = indices
                .iter()
                .map(|i| next.sheets[*i].clone())
                .collect::<Vec<_>>();
            next.sheets
                .retain(|s| !names.iter().any(|name| s.name.eq_ignore_ascii_case(name)));
            next.sheets.splice(target..target, moved);
            next.activate_local(&names[0]);
        } else {
            for (offset, name) in names.iter().enumerate() {
                let i = next
                    .sheet_index(name)
                    .ok_or_else(|| vba_error(9, "Missing sheet"))?;
                next.duplicate_sheet(i, pos + offset)?;
            }
        }
    } else {
        let mut book = if op == "delete" {
            None
        } else {
            Some(next.clone())
        };
        if let Some(wb) = &mut book {
            if !indices
                .iter()
                .any(|i| wb.sheets[*i].visibility == "visible")
            {
                return Err(vba_error(1004, "No visible sheet"));
            }
            for i in (0..wb.sheets.len()).rev() {
                if !indices.contains(&i) {
                    wb.remove_sheet(i)?;
                }
            }
        }
        if op != "copy" {
            for name in names {
                let i = next
                    .sheet_index(name)
                    .ok_or_else(|| vba_error(9, "Missing sheet"))?;
                next.remove_sheet(i)?;
            }
        }
        if let Some(wb) = book {
            crate::object_model::books::register(state, wb)?;
        }
        if op != "copy" {
            for name in names {
                redirect(state, name, "");
            }
        }
    }
    next.revision += 1;
    next.record_effect(&format!("sheet.{op}"), names.join(","), format!("{pos:?}"));
    *local(state)? = next;
    Ok(if op == "delete" {
        Value::Bool(true)
    } else {
        Value::Empty
    })
}

pub(in crate::object_model) fn rename(
    state: &mut ObjectModelState,
    old: &str,
    new: &str,
) -> Result<(), ObjectError> {
    let valid = SheetName::new(new).map_err(|e| vba_error(1004, e.to_string()))?;
    let wb = editable(state)?;
    let index = wb
        .sheet_index(old)
        .ok_or_else(|| vba_error(9, "Missing sheet"))?;
    if wb.sheet_index(new).is_some_and(|i| i != index) {
        return Err(vba_error(1004, "Duplicate worksheet name"));
    }
    let mut next = wb.clone();
    next.rewrite_sheet(old, &valid)?;
    next.sheets[index].name = new.into();
    next.revision += 1;
    next.record_effect("sheet.rename", old, new);
    *wb = next;
    redirect(state, old, new);
    Ok(())
}

fn redirect(state: &mut ObjectModelState, old: &str, new: &str) {
    use HostObject as H;
    let update = |s: &mut String| {
        if s.eq_ignore_ascii_case(old) {
            *s = new.into();
        }
    };
    for obj in state.objects.iter_mut().flatten() {
        match obj {
            H::Worksheet { name } => update(name),
            H::SelectedSheets(names) => {
                for name in names {
                    update(name);
                }
            }
            H::Range(r) => update(&mut r.sheet),
            H::Collection {
                sheet, area_sheet, ..
            } => {
                for s in sheet.iter_mut().chain(area_sheet) {
                    update(s);
                }
            }
            H::Name { scope: Some(s), .. } => update(s),
            H::ShapePaint(p) => update(&mut p.sheet),
            H::Interior { sheet, .. }
            | H::Font { sheet, .. }
            | H::Borders { sheet, .. }
            | H::Border { sheet, .. }
            | H::Validation { sheet, .. }
            | H::FormatConditions { sheet, .. }
            | H::FormatCondition { sheet, .. }
            | H::FormatConditionInterior { sheet, .. }
            | H::FormatConditionFont { sheet, .. }
            | H::Comment { sheet, .. }
            | H::Filter { sheet, .. }
            | H::Sort { sheet, .. }
            | H::SortFields { sheet, .. }
            | H::SortField { sheet, .. }
            | H::AutoFilter { sheet, .. }
            | H::Nodes { sheet, .. }
            | H::Shapes { sheet, .. }
            | H::ShapeRange { sheet, .. }
            | H::Shape { sheet, .. }
            | H::Hyperlink { sheet, .. }
            | H::ShapeTextFrame { sheet, .. }
            | H::ChartObjects { sheet, .. }
            | H::ChartObject { sheet, .. }
            | H::Chart { sheet, .. }
            | H::ChartTitle { sheet, .. } => update(sheet),
            _ => {}
        }
    }
    state.sorts.clear();
}
