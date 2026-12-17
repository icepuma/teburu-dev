//! Private range clipboard. Copy takes a snapshot. Cut clears the source
//! only after the destination and source revision have been checked.
use super::{
    CallArg, HostObject, MemoryWorkbook, ObjectError, ObjectModelState, ObjectRef, Value,
    bind_args, local, vba_error,
};
use crate::object_model::{
    CellAddr, CellSnapshot, RangeObject, RangeRef, host_error_vba, ranges, set_chart_source,
    value_truthy,
};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(in crate::object_model::memory) struct Clipboard {
    source: RangeObject,
    cut: bool,
    snapshot: Arc<MemoryWorkbook>,
}

fn destination(state: &ObjectModelState, v: &Value) -> Result<RangeObject, ObjectError> {
    if let Value::Object(Some(ObjectRef::HostObject(id))) = v
        && let Some(HostObject::Range(r)) = state.object(*id)
        && r.areas.len() == 1
    {
        return Ok(r.clone());
    }
    Err(vba_error(13, "Expected one destination area"))
}

pub(super) fn copy(
    state: &mut ObjectModelState,
    source: &RangeObject,
    cut: bool,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let params = bind_args("Transfer", &["Destination"], 0, args)?;
    let dest = params[0]
        .as_ref()
        .map(|v| destination(state, v))
        .transpose()?;
    let wb = local(state)?;
    let [area] = source.areas.as_slice() else {
        return Err(vba_error(1004, "Expected one source area"));
    };
    wb.check_range(&source.sheet, *area)
        .map_err(host_error_vba)?;
    let mut source = source.clone();
    source.sheet = wb.canonical_sheet(&source.sheet).map_err(host_error_vba)?;
    validate(wb, &source.sheet, *area, cut)?;
    let mut snapshot = wb.clone();
    snapshot.clipboard = None;
    let clip = Clipboard {
        source,
        cut,
        snapshot: Arc::new(snapshot),
    };
    if let Some(dest) = dest {
        apply(wb, &clip, &dest)?;
    } else {
        wb.clipboard = Some(clip);
    }
    Ok(Value::Empty)
}

pub(super) fn paste(
    state: &mut ObjectModelState,
    sheet: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let params = bind_args("Paste", &["Destination", "Link"], 0, args)?;
    if params[1]
        .as_ref()
        .map(value_truthy)
        .transpose()?
        .unwrap_or(false)
    {
        return Err(vba_error(1004, "Linked paste unavailable"));
    }
    let target = if let Some(value) = &params[0] {
        destination(state, value)?
    } else {
        let windows = state.host.windows().map_err(host_error_vba)?;
        let addr = windows
            .first()
            .ok_or_else(|| vba_error(1004, "No active window"))?
            .active_cell
            .parse::<RangeRef>()
            .map_err(|_| vba_error(1004, "Invalid active cell"))?;
        RangeObject::new(sheet, addr)
    };
    if !target.sheet.eq_ignore_ascii_case(sheet) {
        return Err(vba_error(1004, "Destination is on another sheet"));
    }
    let wb = local(state)?;
    let clip = wb
        .clipboard
        .clone()
        .ok_or_else(|| vba_error(1004, "Empty range clipboard"))?;
    apply(wb, &clip, &target)?;
    Ok(Value::Empty)
}

pub(super) fn chart(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    bind_args("Chart.Paste", &[], 0, args)?;
    let wb = local(state)?;
    let clip = wb
        .clipboard
        .as_ref()
        .ok_or_else(|| vba_error(1004, "Empty range clipboard"))?;
    if clip.cut || clip.snapshot.revision != wb.revision {
        return Err(vba_error(1004, "Chart requires an unchanged copied range"));
    }
    let source = clip.source.clone();
    let value = Value::Object(Some(state.alloc_range(&source.sheet, source.primary())));
    set_chart_source(state, sheet, name, &[CallArg::positional(value)])
}

pub(super) fn overlap(a: RangeRef, b: RangeRef) -> bool {
    a.top_left().row() <= b.bottom_right().row()
        && b.top_left().row() <= a.bottom_right().row()
        && a.top_left().col() <= b.bottom_right().col()
        && b.top_left().col() <= a.bottom_right().col()
}

fn validate(
    wb: &MemoryWorkbook,
    sheet: &str,
    area: RangeRef,
    write: bool,
) -> Result<(), ObjectError> {
    let ws = wb.memory_sheet(sheet).map_err(host_error_vba)?;
    if write && wb.sheet_protections.get(sheet).is_some_and(|p| p.protected) {
        return Err(vba_error(1004, "Protected sheet"));
    }
    if ws.merges.values().any(|r| overlap(*r, area))
        || wb
            .validations
            .keys()
            .chain(wb.format_conditions.keys())
            .any(|(s, r)| s == sheet && overlap(*r, area))
        || wb
            .tables
            .iter()
            .any(|t| t.sheet == sheet && overlap(t.range, area))
    {
        return Err(vba_error(1004, "Transfer crosses a merge, rule or table"));
    }
    Ok(())
}

pub(super) fn rectangle(start: CellAddr, rows: u32, cols: u32) -> Result<RangeRef, ObjectError> {
    let end = CellAddr::new(start.row() + rows - 1, start.col() + cols - 1)
        .map_err(|_| vba_error(1004, "Outside worksheet"))?;
    RangeRef::from_addrs(start, end).map_err(|_| vba_error(1004, "Invalid rectangle"))
}

fn apply(wb: &mut MemoryWorkbook, clip: &Clipboard, dest: &RangeObject) -> Result<(), ObjectError> {
    if clip.cut && clip.snapshot.revision != wb.revision {
        return Err(vba_error(1004, "Cut source changed"));
    }
    let src = clip.source.primary();
    let area = rectangle(dest.primary().top_left(), src.row_count(), src.col_count())?;
    if dest.primary().cell_count() != 1
        && (dest.primary().row_count() != src.row_count()
            || dest.primary().col_count() != src.col_count())
    {
        return Err(vba_error(1004, "Destination dimensions differ"));
    }
    let target = wb.canonical_sheet(&dest.sheet).map_err(host_error_vba)?;
    validate(wb, &target, area, true)?;
    let mut next = wb.clone();
    if clip.cut {
        next.clipboard = None;
        for key in ranges::coordinates(src) {
            next.clear_slot(&clip.source.sheet, key)?;
        }
    }
    for (from, to) in ranges::coordinates(src).zip(ranges::coordinates(area)) {
        next.clear_slot(&target, to)?;
        next.write_slot(
            &clip.snapshot,
            &clip.source.sheet,
            from,
            &target,
            to,
            !clip.cut,
        )?;
    }
    if clip.cut {
        next.redirect_references(&clip.source.sheet, src, &target, area)?;
    }
    next.revision += 1;
    next.record_effect(
        if clip.cut { "range.cut" } else { "range.copy" },
        MemoryWorkbook::sheet_target(&target, area),
        MemoryWorkbook::sheet_target(&clip.source.sheet, src),
    );
    *wb = next;
    Ok(())
}

impl MemoryWorkbook {
    pub(super) fn clear_slot(&mut self, sheet: &str, key: (u32, u32)) -> Result<(), ObjectError> {
        let p = (sheet.to_string(), key.0, key.1);
        self.interiors.remove(&p);
        self.fonts.remove(&p);
        self.number_formats.remove(&p);
        for edge in 5..=12 {
            self.borders.remove(&(sheet.into(), key.0, key.1, edge));
        }
        let ws = self.memory_sheet_mut(sheet).map_err(host_error_vba)?;
        ws.cells.remove(&key);
        ws.protection.remove(&key);
        ws.notes.remove(&address(key)?);
        Ok(())
    }

    pub(super) fn write_slot(
        &mut self,
        src: &Self,
        from: &str,
        a: (u32, u32),
        to: &str,
        b: (u32, u32),
        shift: bool,
    ) -> Result<(), ObjectError> {
        let p = (from.to_string(), a.0, a.1);
        let q = (to.to_string(), b.0, b.1);
        if let Some(v) = src.interiors.get(&p) {
            self.interiors.insert(q.clone(), v.clone());
        }
        if let Some(v) = src.fonts.get(&p) {
            self.fonts.insert(q.clone(), v.clone());
        }
        if let Some(v) = src.number_formats.get(&p) {
            self.number_formats.insert(q, v.clone());
        }
        for e in 5..=12 {
            if let Some(v) = src.borders.get(&(from.into(), a.0, a.1, e)) {
                self.borders.insert((to.into(), b.0, b.1, e), v.clone());
            }
        }
        let source = src.memory_sheet(from).map_err(host_error_vba)?;
        let target = self.memory_sheet_mut(to).map_err(host_error_vba)?;
        if let Some(v) = source.protection.get(&a) {
            target.protection.insert(b, *v);
        }
        if let Some(note) = source.notes.get(&address(a)?) {
            let mut note = note.clone();
            note.shape.name = format!("Comment {}", address(b)?);
            target.notes.insert(address(b)?, note);
        }
        if let Some(v) = source.cells.get(&a) {
            let mut cell: CellSnapshot = v.clone();
            if shift && let Some(f) = &mut cell.formula {
                *f = teburu_calc::translate_formula(
                    f,
                    i64::from(b.0) - i64::from(a.0),
                    i64::from(b.1) - i64::from(a.1),
                )
                .translated
                .ok_or_else(|| vba_error(1004, "Cannot translate formula"))?
                .with_equals;
                cell.value = teburu_core::CellValue::Empty;
            }
            target.cells.insert(b, cell);
        }
        Ok(())
    }
}

pub(super) fn address((r, c): (u32, u32)) -> Result<CellAddr, ObjectError> {
    CellAddr::new(r, c).map_err(|_| vba_error(1004, "Invalid cell address"))
}
