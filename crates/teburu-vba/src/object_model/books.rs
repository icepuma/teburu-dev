//! Separate object arenas keep child-workbook handles from resolving against
//! the original workbook. Only references from the same arena can cross a call.
use super::{
    CallArg, HostObject, MemoryWorkbook, ObjectError, ObjectModelState, ObjectRef, Value,
    WorkbookHost, bind_args, value_to_i64, vba_error,
};

#[derive(Default, Clone)]
pub(super) struct Books {
    pub(super) others: Vec<ObjectModelState>,
    pub(super) active: Option<usize>,
    nested: bool,
}

impl Books {
    pub(super) fn deep_clone_with(&self, clone_value: &mut impl FnMut(&Value) -> Value) -> Self {
        Self {
            others: self
                .others
                .iter()
                .map(|book| book.deep_clone_with(clone_value))
                .collect(),
            active: self.active,
            nested: self.nested,
        }
    }
}

fn handle(state: &mut ObjectModelState, object: HostObject) -> Value {
    Value::Object(Some(ObjectRef::HostObject(state.alloc(object))))
}

impl ObjectModelState {
    pub(crate) fn active_book(&mut self) -> Value {
        let obj = self
            .books
            .active
            .map_or(HostObject::Workbook, |book| HostObject::OtherBook {
                book,
                slot: 0,
            });
        handle(self, obj)
    }

    /// Access an added in-memory workbook by its one-based Workbooks index.
    #[must_use]
    pub fn workbook_at(&self, index: usize) -> Option<&dyn WorkbookHost> {
        if index == 1 {
            return Some(self.host());
        }
        Some(self.books.others.get(index.checked_sub(2)?)?.host())
    }
}

pub(super) fn item(state: &mut ObjectModelState, index: &Value) -> Result<Value, ObjectError> {
    let i = match index {
        Value::String(name) => (1..=state.books.others.len() + 1)
            .find(|i| {
                state
                    .workbook_at(*i)
                    .is_some_and(|b| b.workbook_name().eq_ignore_ascii_case(name))
            })
            .unwrap_or(0),
        _ => value_to_i64(index)? as usize,
    };
    if i == 1 {
        return Ok(handle(state, HostObject::Workbook));
    }
    if state.workbook_at(i).is_none() {
        return Err(vba_error(9, "Unknown workbook"));
    }
    Ok(handle(
        state,
        HostObject::OtherBook {
            book: i - 2,
            slot: 0,
        },
    ))
}

pub(super) fn add(state: &mut ObjectModelState, args: &[CallArg]) -> Result<Value, ObjectError> {
    let params = bind_args("Workbooks.Add", &["Template"], 0, args)?;
    if params[0]
        .as_ref()
        .map(value_to_i64)
        .transpose()?
        .is_some_and(|t| t != -4167)
    {
        return Err(vba_error(1004, "Only blank worksheets are supported"));
    }
    register(state, MemoryWorkbook::new("Book").with_local_edits())
}

pub(super) fn register(
    state: &mut ObjectModelState,
    mut wb: MemoryWorkbook,
) -> Result<Value, ObjectError> {
    if state.books.nested || state.books.others.len() >= 16 {
        return Err(vba_error(7, "Local workbook limit reached"));
    }
    let mut i = 1;
    while (1..=state.books.others.len() + 1).any(|j| {
        state
            .workbook_at(j)
            .is_some_and(|b| b.workbook_name().eq_ignore_ascii_case(&format!("Book{i}")))
    }) {
        i += 1;
    }
    wb.reset_identity(format!("Book{i}"));
    let mut child = ObjectModelState::new(Box::new(wb));
    child.books.nested = true;
    child.alloc(HostObject::Workbook);
    state.books.active = Some(state.books.others.len());
    state.books.others.push(child);
    Ok(state.active_book())
}

fn unwrap_arg(state: &ObjectModelState, book: usize, v: &mut Value) -> Result<(), ObjectError> {
    if let Value::Object(Some(ObjectRef::HostObject(id))) = v {
        match state.object(*id) {
            Some(HostObject::OtherBook { book: b, slot }) if *b == book => *id = *slot,
            _ => return Err(vba_error(1004, "Cross-workbook reference")),
        }
    }
    Ok(())
}

fn wrap(state: &mut ObjectModelState, book: usize, v: Value) -> Value {
    if let Value::Object(Some(ObjectRef::HostObject(slot))) = v {
        handle(state, HostObject::OtherBook { book, slot })
    } else {
        v
    }
}

fn target(
    state: &mut ObjectModelState,
    book: usize,
    slot: usize,
) -> Result<(&mut ObjectModelState, HostObject), ObjectError> {
    let child = state
        .books
        .others
        .get_mut(book)
        .ok_or_else(|| vba_error(9, "Unknown workbook"))?;
    let object = child
        .take_object(slot)
        .ok_or_else(|| vba_error(9, "Missing workbook object"))?;
    Ok((child, object))
}

pub(super) fn get(
    state: &mut ObjectModelState,
    book: usize,
    slot: usize,
    member: &str,
) -> Result<Value, ObjectError> {
    let (child, object) = target(state, book, slot)?;
    let prev = child.enter_dict_slot(slot);
    let result = super::get_member(child, &object, member);
    child.leave_dict_slot(prev);
    child.put_object(slot, object);
    let v = result?;
    Ok(wrap(state, book, v))
}

pub(super) fn set(
    state: &mut ObjectModelState,
    book: usize,
    slot: usize,
    member: &str,
    mut value: Value,
) -> Result<(), ObjectError> {
    unwrap_arg(state, book, &mut value)?;
    let (child, mut object) = target(state, book, slot)?;
    let prev = child.enter_dict_slot(slot);
    let result = super::set_member(child, &mut object, member, value);
    child.leave_dict_slot(prev);
    child.put_object(slot, object);
    result
}

pub(super) fn call(
    state: &mut ObjectModelState,
    book: usize,
    slot: usize,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let mut args = args.to_vec();
    for arg in &mut args {
        if let Some(v) = &mut arg.value {
            unwrap_arg(state, book, v)?;
        }
    }
    let (child, mut object) = target(state, book, slot)?;
    let prev = child.enter_dict_slot(slot);
    let result = super::call_method(child, &mut object, name, &args);
    child.leave_dict_slot(prev);
    child.put_object(slot, object);
    let v = result?;
    if slot == 0 && name.is_some_and(|s| s.eq_ignore_ascii_case("activate")) {
        state.books.active = Some(book);
    }
    Ok(wrap(state, book, v))
}

pub(super) fn items(
    state: &mut ObjectModelState,
    book: usize,
    slot: usize,
) -> Result<Vec<Value>, ObjectError> {
    let (child, object) = target(state, book, slot)?;
    let prev = child.enter_dict_slot(slot);
    let result = super::collect_items(child, &object);
    child.leave_dict_slot(prev);
    child.put_object(slot, object);
    let items = result?;
    Ok(items.into_iter().map(|v| wrap(state, book, v)).collect())
}
