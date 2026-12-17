//! Store only explicitly assigned format predicates. Use the same validators
//! and getters as Range.Font and Range.Interior for comparisons and writes.
use super::{
    BTreeMap, CellAddr, CellSnapshot, HostObject, MemoryWorkbook, ObjectError, ObjectModelState,
    ObjectRef, RangeRef, Value, formatting, host_error_vba, method_unsupported, value_to_string,
    vba_error,
};

#[derive(Clone, Default)]
pub(super) struct Style(BTreeMap<(&'static str, String), Value>);

pub(super) fn handle(state: &mut ObjectModelState, replace: bool, part: &'static str) -> Value {
    Value::Object(Some(ObjectRef::HostObject(
        state.alloc(HostObject::SearchFormat { replace, part }),
    )))
}

pub(super) fn get(
    state: &mut ObjectModelState,
    replace: bool,
    part: &str,
    name: &str,
) -> Result<Value, ObjectError> {
    match (part, name) {
        ("", "interior") => Ok(handle(state, replace, "interior")),
        ("", "font") => Ok(handle(state, replace, "font")),
        _ => Ok(state.formats[usize::from(replace)]
            .0
            .iter()
            .find(|((p, n), _)| *p == part && n == name)
            .map_or(Value::Empty, |(_, v)| v.clone())),
    }
}

fn read(
    state: &ObjectModelState,
    sheet: &str,
    area: RangeRef,
    part: &str,
    name: &str,
) -> Result<Value, ObjectError> {
    match (part, name) {
        ("interior", _) => formatting::get_interior_member(state, sheet, area, name),
        ("font", _) => formatting::get_font_member(state, sheet, area, name),
        ("", "numberformat") => Ok(Value::String(
            state
                .host
                .number_format(sheet, area)
                .map_err(host_error_vba)?,
        )),
        _ => Err(method_unsupported("CellFormat", name)),
    }
}

fn write(
    state: &mut ObjectModelState,
    sheet: &str,
    area: RangeRef,
    part: &str,
    name: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    match (part, name) {
        ("interior", _) => formatting::set_interior_member(state, sheet, area, name, value),
        ("font", _) => formatting::set_font_member(state, sheet, area, name, value),
        ("", "numberformat") => state
            .host
            .set_number_format(sheet, area, &value_to_string(value)?)
            .map_err(host_error_vba),
        _ => Err(method_unsupported("CellFormat", name)),
    }
}

impl Style {
    pub(super) fn set(
        &mut self,
        part: &'static str,
        name: &str,
        value: &Value,
    ) -> Result<(), ObjectError> {
        let mut sample = ObjectModelState::new(Box::new(MemoryWorkbook::default()));
        let cell = "A1"
            .parse()
            .map_err(|_| vba_error(5, "Invalid format anchor"))?;
        write(&mut sample, "Sheet1", cell, part, name, value)?;
        let normalized = read(&sample, "Sheet1", cell, part, name)?;
        self.0.insert((part, name.into()), normalized);
        Ok(())
    }
    pub(super) fn empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(super) fn matches(
        &self,
        state: &ObjectModelState,
        sheet: &str,
        addr: CellAddr,
    ) -> Result<bool, ObjectError> {
        let cell = RangeRef::single(teburu_core::CellRef::new(addr));
        for ((part, name), expected) in &self.0 {
            if read(state, sheet, cell, part, name)? != *expected {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(super) fn apply(
    state: &mut ObjectModelState,
    sheet: &str,
    changes: Vec<(CellAddr, CellSnapshot)>,
) -> Result<(), ObjectError> {
    let mut staged = ObjectModelState::new(state.host.clone_box());
    for (addr, _) in &changes {
        let cell = RangeRef::single(teburu_core::CellRef::new(*addr));
        for ((part, name), value) in &state.formats[1].0 {
            write(&mut staged, sheet, cell, part, name, value)?;
        }
    }
    staged
        .host
        .apply_replacements(sheet, changes)
        .map_err(host_error_vba)?;
    state.host = staged.host;
    Ok(())
}
