//! Worksheet sort settings persist across calls. Only Apply writes to the host.
use super::{
    CallArg, HostObject, ObjectError, ObjectModelState, ObjectRef, RangeRef, SortKeySpec, Value,
    bind_args, collection_positive_index, host_error_vba, method_unsupported, value_to_i64,
    value_truthy, vba_error,
};

#[derive(Clone, Debug, Default)]
pub(super) struct Settings {
    range: Option<RangeRef>,
    header: bool,
    match_case: bool,
    fields: Vec<Field>,
}

#[derive(Clone, Debug)]
struct Field {
    id: usize,
    key: RangeRef,
    ascending: bool,
}

impl Settings {
    pub(super) fn items(&self) -> Vec<Value> {
        self.fields.iter().map(|f| object(f.id)).collect()
    }

    pub(super) fn field_ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.fields.iter().map(|f| f.id)
    }

    fn position(&self, id: usize) -> Result<usize, ObjectError> {
        self.fields
            .iter()
            .position(|f| f.id == id)
            .ok_or_else(|| vba_error(1004, "Sort field was removed"))
    }

    fn keys(&self, range: RangeRef) -> Result<Vec<SortKeySpec>, ObjectError> {
        if self.fields.is_empty() {
            return Err(vba_error(1004, "Sort requires a field"));
        }
        self.fields
            .iter()
            .map(|field| {
                let start = field.key.top_left();
                if !range.contains(start) || !range.contains(field.key.bottom_right()) {
                    return Err(vba_error(1004, "Sort key is outside the sort range"));
                }
                Ok(SortKeySpec {
                    column_offset: start.col() - range.top_left().col(),
                    ascending: field.ascending,
                    match_case: self.match_case,
                })
            })
            .collect()
    }
}

fn object(id: usize) -> Value {
    Value::Object(Some(ObjectRef::HostObject(id)))
}

fn range_arg(
    state: &ObjectModelState,
    sheet: &str,
    value: Option<&Value>,
) -> Result<RangeRef, ObjectError> {
    let Some(Value::Object(Some(ObjectRef::HostObject(id)))) = value else {
        return Err(vba_error(13, "Expected a range"));
    };
    let Some(HostObject::Range(range)) = state.object(*id) else {
        return Err(vba_error(13, "Expected a range"));
    };
    if !range.sheet.eq_ignore_ascii_case(sheet) || range.areas.len() != 1 {
        return Err(vba_error(1004, "Expected one range on the sort worksheet"));
    }
    Ok(range.primary())
}

fn key_arg(
    state: &ObjectModelState,
    sheet: &str,
    value: Option<&Value>,
) -> Result<RangeRef, ObjectError> {
    let key = range_arg(state, sheet, value)?;
    if key.col_count() != 1 {
        return Err(vba_error(1004, "Expected one sort column"));
    }
    Ok(key)
}

fn first_option(value: &Value) -> Result<bool, ObjectError> {
    match value_to_i64(value)? {
        1 => Ok(true),
        2 => Ok(false),
        _ => Err(vba_error(5, "Expected 1 or 2")),
    }
}

pub(super) fn set(
    state: &mut ObjectModelState,
    receiver: &HostObject,
    name: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    match receiver {
        HostObject::Sort { sheet } => {
            let sort = state.sorts.entry(sheet.clone()).or_default();
            match name {
                "header" => sort.header = first_option(value)?,
                "matchcase" => sort.match_case = value_truthy(value)?,
                "orientation" | "sortmethod" if value_to_i64(value)? == 1 => (),
                "orientation" | "sortmethod" => return Err(vba_error(5, "Unsupported sort mode")),
                _ => return Err(method_unsupported("Sort", name)),
            }
        }
        HostObject::SortField { sheet, id } => {
            let sort = state.sorts.entry(sheet.clone()).or_default();
            let index = sort.position(*id)?;
            match name {
                "order" => sort.fields[index].ascending = first_option(value)?,
                "priority" => {
                    let target =
                        collection_positive_index(value_to_i64(value)?, sort.fields.len())? - 1;
                    let field = sort.fields.remove(index);
                    sort.fields.insert(target, field);
                }
                "sorton" | "dataoption" if value_to_i64(value)? == 0 => (),
                "sorton" | "dataoption" => return Err(vba_error(5, "Unsupported sort mode")),
                _ => return Err(method_unsupported("SortField", name)),
            }
        }
        _ => return Err(method_unsupported("SortFields", name)),
    }
    Ok(())
}

pub(super) fn call(
    state: &mut ObjectModelState,
    receiver: &HostObject,
    name: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match receiver {
        HostObject::Sort { sheet } => {
            if name == "sortfields" {
                if args.is_empty() {
                    return Ok(object(state.alloc(HostObject::SortFields {
                        sheet: sheet.clone(),
                    })));
                }
                return fields(state, sheet, "item", args);
            }
            if name == "setrange" {
                let bound = bind_args(name, &["Rng"], 1, args)?;
                let range = range_arg(state, sheet, bound[0].as_ref())?;
                check_tables(state, sheet, range)?;
                state.sorts.entry(sheet.clone()).or_default().range = Some(range);
                return Ok(Value::Empty);
            }
            bind_args(name, &[], 0, args)?;
            let sort = state.sorts.entry(sheet.clone()).or_default();
            match name {
                "header" => Ok(Value::Long(if sort.header { 1 } else { 2 })),
                "matchcase" => Ok(Value::Bool(sort.match_case)),
                "orientation" | "sortmethod" => Ok(Value::Long(1)),
                "apply" => {
                    let range = sort
                        .range
                        .ok_or_else(|| vba_error(1004, "Call SetRange before Apply"))?;
                    let keys = sort.keys(range)?;
                    let header = sort.header;
                    check_tables(state, sheet, range)?;
                    state
                        .host
                        .sort_range(sheet, range, &keys, header)
                        .map_err(host_error_vba)?;
                    Ok(Value::Empty)
                }
                _ => Err(method_unsupported("Sort", name)),
            }
        }
        HostObject::SortFields { sheet } => fields(state, sheet, name, args),
        HostObject::SortField { sheet, id } => {
            let key = if name == "modifykey" {
                let bound = bind_args(name, &["Key"], 1, args)?;
                Some(key_arg(state, sheet, bound[0].as_ref())?)
            } else {
                bind_args(name, &[], 0, args)?;
                None
            };
            let sort = state.sorts.entry(sheet.clone()).or_default();
            let index = sort.position(*id)?;
            let field = &mut sort.fields[index];
            if let Some(key) = key {
                field.key = key;
                return Ok(Value::Empty);
            }
            match name {
                "key" => {
                    let range = field.key;
                    Ok(Value::Object(Some(state.alloc_range(sheet, range))))
                }
                "order" => Ok(Value::Long(if field.ascending { 1 } else { 2 })),
                "priority" => Ok(Value::Long(index as i32 + 1)),
                "sorton" | "dataoption" => Ok(Value::Long(0)),
                "delete" => {
                    sort.fields.remove(index);
                    Ok(Value::Empty)
                }
                _ => Err(method_unsupported("SortField", name)),
            }
        }
        _ => Err(method_unsupported("Sort", name)),
    }
}

fn check_tables(state: &ObjectModelState, sheet: &str, range: RangeRef) -> Result<(), ObjectError> {
    if state.host.tables().iter().any(|t| {
        t.sheet.eq_ignore_ascii_case(sheet)
            && t.range.top_left().row() <= range.bottom_right().row()
            && range.top_left().row() <= t.range.bottom_right().row()
            && t.range.top_left().col() <= range.bottom_right().col()
            && range.top_left().col() <= t.range.bottom_right().col()
    }) {
        return Err(vba_error(1004, "Worksheet sort cannot overlap a table"));
    }
    Ok(())
}

fn fields(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let sort = state.sorts.entry(sheet.to_owned()).or_default();
    match name {
        "clear" | "count" => {
            bind_args(name, &[], 0, args)?;
            if name == "count" {
                return Ok(Value::Long(sort.fields.len() as i32));
            }
            sort.fields.clear();
            Ok(Value::Empty)
        }
        "item" => {
            let bound = bind_args(name, &["Index"], 1, args)?;
            let value = bound[0]
                .as_ref()
                .ok_or_else(|| vba_error(449, "Missing index"))?;
            let index = collection_positive_index(value_to_i64(value)?, sort.fields.len())?;
            Ok(object(sort.fields[index - 1].id))
        }
        "add" | "add2" => {
            let params = [
                "Key",
                "SortOn",
                "Order",
                "CustomOrder",
                "DataOption",
                "SubField",
            ];
            let count = if name == "add" { 5 } else { 6 };
            let bound = bind_args(name, &params[..count], 1, args)?;
            if bound[3].is_some()
                || bound.get(5).is_some_and(Option::is_some)
                || value_to_i64(bound[1].as_ref().unwrap_or(&Value::Long(0)))? != 0
                || value_to_i64(bound[4].as_ref().unwrap_or(&Value::Long(0)))? != 0
            {
                return Err(vba_error(5, "Only normal value sorts are supported"));
            }
            if sort.fields.len() >= 64 {
                return Err(vba_error(1004, "Too many sort fields"));
            }
            let ascending = bound[2]
                .as_ref()
                .map(first_option)
                .transpose()?
                .unwrap_or(true);
            let key = key_arg(state, sheet, bound[0].as_ref())?;
            // Object slots are append-only. A cleared field cannot alias a later key.
            let id = state.alloc(HostObject::SortField {
                sheet: sheet.to_owned(),
                id: 0,
            });
            if let Some(HostObject::SortField { id: field_id, .. }) = state.object_mut(id) {
                *field_id = id;
            }
            state
                .sorts
                .entry(sheet.to_owned())
                .or_default()
                .fields
                .push(Field { id, key, ascending });
            Ok(object(id))
        }
        _ => Err(method_unsupported("SortFields", name)),
    }
}
