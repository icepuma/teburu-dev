//! Advanced filter evaluates a snapshot before changing visibility or output.
use std::collections::{BTreeMap, BTreeSet};

use teburu_calc::{Locale, Value as Scalar, criteria::Criteria};

use super::{
    CallArg, CellValue, HostObject, ObjectError, ObjectModelState, ObjectRef, RangeObject, Value,
    bind_args, host_error_vba, range_properties::current_region, ranges::check_size, value_to_i64,
    value_truthy, vba_error,
};

fn argument<'a>(
    state: &'a ObjectModelState,
    value: &Value,
) -> Result<&'a RangeObject, ObjectError> {
    if let Value::Object(Some(ObjectRef::HostObject(id))) = value
        && let Some(HostObject::Range(range)) = state.object(*id)
        && range.areas.len() == 1
    {
        return Ok(range);
    }
    Err(vba_error(13, "Expected one rectangular range"))
}

fn fields(
    headers: &[CellValue],
    source: &BTreeMap<String, usize>,
) -> Result<Vec<usize>, ObjectError> {
    headers
        .iter()
        .map(|value| {
            source
                .get(&value.to_string().to_lowercase())
                .copied()
                .ok_or_else(|| vba_error(1004, "Unknown field name"))
        })
        .collect()
}

fn key(row: &[CellValue]) -> Vec<(u8, String)> {
    row.iter()
        .map(|v| match v {
            CellValue::Text(s) => (1, s.to_lowercase()),
            CellValue::Number(n) => (2, if *n == 0.0 { "0".into() } else { n.to_string() }),
            CellValue::Bool(b) => (3, b.to_string()),
            CellValue::Empty => (4, String::new()),
            CellValue::Error(e) => (5, e.to_string()),
        })
        .collect()
}

pub(super) fn apply(
    state: &mut ObjectModelState,
    range: &RangeObject,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let bound = bind_args(
        "AdvancedFilter",
        &["Action", "CriteriaRange", "CopyToRange", "Unique"],
        1,
        args,
    )?;
    let action = value_to_i64(
        bound[0]
            .as_ref()
            .ok_or_else(|| vba_error(449, "Missing Action"))?,
    )?;
    if !matches!(action, 1 | 2) || range.areas.len() != 1 {
        return Err(vba_error(1004, "Invalid action or list range"));
    }
    let unique = bound[3]
        .as_ref()
        .map(value_truthy)
        .transpose()?
        .unwrap_or(false);
    let mut area = range.primary();
    if area.cell_count() == 1 {
        area = current_region(state, &range.sheet, area)?;
    }
    let data = state
        .host
        .range_values(&range.sheet, area)
        .map_err(host_error_vba)?;
    let Some((header, rows)) = data.split_first() else {
        return Err(vba_error(1004, "Missing field names"));
    };
    let mut source = BTreeMap::new();
    for (i, name) in header.iter().enumerate() {
        let name = name.to_string().to_lowercase();
        if name.is_empty() || source.insert(name, i).is_some() {
            return Err(vba_error(1004, "Expected distinct field names"));
        }
    }
    let locale = Locale::default();
    let mut alternatives = Vec::new();
    if let Some(value) = &bound[1] {
        let criteria = argument(state, value)?;
        let area = criteria.primary();
        check_size(area.cell_count().saturating_mul(rows.len() as u64)).map_err(host_error_vba)?;
        let table = state
            .host
            .range_values(&criteria.sheet, area)
            .map_err(host_error_vba)?;
        let Some((names, tests)) = table.split_first() else {
            return Err(vba_error(1004, "Missing criteria fields"));
        };
        let indices = fields(names, &source)?;
        for test in tests {
            let mut conditions = Vec::new();
            for (&index, cell) in indices.iter().zip(test) {
                if matches!(cell, CellValue::Empty) {
                    continue;
                }
                let criterion = match cell {
                    CellValue::Text(t) if !t.starts_with(['=', '<', '>']) => {
                        Scalar::Text(format!("{t}*"))
                    }
                    _ => Scalar::from(cell),
                };
                conditions.push((
                    index,
                    Criteria::from_value(&criterion, &locale)
                        .map_err(|_| vba_error(1004, "Invalid criterion"))?,
                ));
            }
            alternatives.push(conditions);
        }
    }
    let mut seen = BTreeSet::new();
    let mut included = vec![header];
    let mut hidden = Vec::new();
    for (offset, row) in rows.iter().enumerate() {
        let matches = alternatives.is_empty()
            || alternatives.iter().any(|set| {
                set.iter().all(|(index, c)| {
                    row.get(*index)
                        .is_some_and(|v| c.matches(&Scalar::from(v), &locale))
                })
            });
        if matches && (!unique || seen.insert(key(row))) {
            included.push(row);
        } else {
            hidden.push(area.top_left().row() + 1 + offset as u32);
        }
    }
    if action == 1 {
        state
            .host
            .filter_rows(&range.sheet, &hidden)
            .map_err(host_error_vba)?;
    } else {
        let destination = argument(
            state,
            bound[2]
                .as_ref()
                .ok_or_else(|| vba_error(1004, "Missing copy destination"))?,
        )?;
        let sheet = destination.sheet.clone();
        let target = destination.primary();
        let mut output = Vec::new();
        if target.cell_count() == 1 {
            output.extend(included.into_iter().cloned());
        } else {
            let headings = state
                .host
                .range_values(&sheet, target)
                .map_err(host_error_vba)?;
            let indices = fields(
                headings
                    .first()
                    .ok_or_else(|| vba_error(1004, "Missing output fields"))?,
                &source,
            )?;
            check_size((indices.len() as u64).saturating_mul(included.len() as u64))
                .map_err(host_error_vba)?;
            for row in included {
                output.push(
                    indices
                        .iter()
                        .map(|&i| {
                            row.get(i)
                                .cloned()
                                .ok_or_else(|| vba_error(1004, "Incomplete row"))
                        })
                        .collect::<Result<_, _>>()?,
                );
            }
        }
        state
            .host
            .set_range_values(&sheet, target.top_left(), &output)
            .map_err(host_error_vba)?;
    }
    Ok(Value::Empty)
}
