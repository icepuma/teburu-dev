//! Limits range reads to the cells that can hold a value.
//!
//! Whole-column arguments are common in lookups and conditional aggregates.
//! The end of such a range is blank. Functions handle those blanks by count
//! instead of copying them, which would exceed the array limit.

use teburu_calc::registry::FunctionContext;
use teburu_calc::value::{Area, Reference};
use teburu_core::address::{CellAddr, RangeRef};
#[cfg(any(feature = "math", feature = "statistical"))]
use {
    teburu_calc::error::FunctionResult,
    teburu_calc::value::{Array, Value},
    teburu_core::value::ExcelError,
};

/// Returns how many leading rows and columns of `area` can hold a value,
/// at least one of each. Includes spilled cells and overlays.
pub(super) fn extent(ctx: &dyn FunctionContext, area: &Area) -> (u32, u32) {
    let (top, end) = (area.top_left(), area.bottom_right());
    let declared = (area.bounds.row_count(), area.bounds.col_count());
    let Some(sheet) = ctx.workbook().sheet(&area.sheet_id) else {
        return declared;
    };
    let (mut row, mut col) = sheet
        .data()
        .bounds()
        .map_or((0, 0), |used| (used.max_row(), used.max_col()));
    if end.row() <= row && end.col() <= col {
        return declared;
    }
    // Nothing is stored beyond these bounds. Only calculated cells are left to find.
    let below = CellAddr::new(top.row().max(row + 1), top.col());
    let right = CellAddr::new(top.row(), top.col().max(col + 1));
    for start in [below, right].into_iter().flatten() {
        if start.row() > end.row() || start.col() > end.col() {
            continue;
        }
        let Ok(bounds) = RangeRef::from_addrs(start, end) else {
            continue;
        };
        let rest = Reference::single(area.sheet_id.clone(), area.sheet_name.clone(), bounds);
        for (_, addr) in ctx.populated_cells_in_reference(&rest) {
            row = row.max(addr.row());
            col = col.max(addr.col());
        }
    }
    (
        (row.min(end.row()) + 1).saturating_sub(top.row()).max(1),
        (col.min(end.col()) + 1).saturating_sub(top.col()).max(1),
    )
}

/// Keeps the first `rows` and `cols` of `area`.
pub(super) fn clip(area: &Area, (rows, cols): (u32, u32)) -> Area {
    let top = area.top_left();
    if rows >= area.bounds.row_count() && cols >= area.bounds.col_count() {
        return area.clone();
    }
    CellAddr::new(top.row() + rows - 1, top.col() + cols - 1)
        .and_then(|end| RangeRef::from_addrs(top, end))
        .map_or_else(
            |_| area.clone(),
            |bounds| Area::new(area.sheet_id.clone(), area.sheet_name.clone(), bounds),
        )
}

/// Returns the extent that covers every value of equally shaped ranges.
#[cfg(any(feature = "math", feature = "statistical"))]
pub(super) fn common_extent<'a>(
    ctx: &dyn FunctionContext,
    areas: impl IntoIterator<Item = &'a Area>,
) -> (u32, u32) {
    areas.into_iter().fold((1, 1), |(rows, cols), area| {
        let (r, c) = extent(ctx, area);
        (rows.max(r), cols.max(c))
    })
}

#[cfg(any(feature = "math", feature = "statistical"))]
pub(super) fn reference_offset_addr(
    top: CellAddr,
    row: usize,
    col: usize,
) -> FunctionResult<CellAddr> {
    let row = u32::try_from(row)
        .ok()
        .and_then(|row| top.row().checked_add(row))
        .ok_or(ExcelError::Value)?;
    let col = u32::try_from(col)
        .ok()
        .and_then(|col| top.col().checked_add(col))
        .ok_or(ExcelError::Value)?;
    CellAddr::new(row, col).map_err(|_| ExcelError::Value.into())
}

/// Validates equal shapes across `values`. When every value is a single-area
/// reference, clips all areas to their shared populated extent and returns
/// `(clipped_areas, omitted_blanks)`.
#[cfg(any(feature = "math", feature = "statistical"))]
pub(super) fn aligned_reference_areas(
    ctx: &dyn FunctionContext,
    values: &[Value],
) -> FunctionResult<Option<(Vec<Area>, u64)>> {
    let mut shape = None;
    let mut all_refs = true;
    let mut areas = Vec::with_capacity(values.len());
    for value in values {
        let size = match value {
            Value::Reference(reference) => {
                let area = reference.single_area().ok_or(ExcelError::Value)?;
                areas.push(area);
                (
                    area.bounds.row_count() as usize,
                    area.bounds.col_count() as usize,
                )
            }
            Value::Array(array) => {
                all_refs = false;
                (array.rows(), array.cols())
            }
            Value::Error(error) => return Err((*error).into()),
            _ => {
                all_refs = false;
                (1, 1)
            }
        };
        if *shape.get_or_insert(size) != size {
            return Err(ExcelError::Value.into());
        }
    }
    if !all_refs {
        return Ok(None);
    }
    let Some(first) = areas.first() else {
        return Ok(None);
    };
    let size = common_extent(ctx, areas.iter().copied());
    let omitted = first.cell_count() - u64::from(size.0) * u64::from(size.1);
    let clipped = areas.into_iter().map(|area| clip(area, size)).collect();
    Ok(Some((clipped, omitted)))
}

/// Copies equally shaped arguments. Returns the arrays and the number of
/// omitted positions, which are blank in every argument.
///
/// # Errors
///
/// Returns `#VALUE!` for unequal shapes and references to several areas.
#[cfg(any(feature = "math", feature = "statistical"))]
pub(super) fn aligned_arrays(
    ctx: &mut dyn FunctionContext,
    values: Vec<Value>,
) -> FunctionResult<(Vec<Array>, u64)> {
    let mut shape = None;
    let mut areas = Vec::with_capacity(values.len());
    for value in &values {
        let size = match value {
            Value::Reference(reference) => {
                let area = reference.single_area().ok_or(ExcelError::Value)?;
                areas.push(area);
                (
                    area.bounds.row_count() as usize,
                    area.bounds.col_count() as usize,
                )
            }
            Value::Array(array) => (array.rows(), array.cols()),
            Value::Error(error) => return Err((*error).into()),
            _ => (1, 1),
        };
        if *shape.get_or_insert(size) != size {
            return Err(ExcelError::Value.into());
        }
    }
    let mut omitted = 0;
    let mut kept = None;
    if areas.len() == values.len()
        && let Some(area) = areas.first()
    {
        let size = common_extent(ctx, areas.iter().copied());
        omitted = area.cell_count() - u64::from(size.0) * u64::from(size.1);
        kept = Some(size);
    }
    let mut arrays = Vec::with_capacity(values.len());
    for value in values {
        let value = match (value, kept) {
            (Value::Reference(reference), Some(size)) => {
                let area = reference.single_area().ok_or(ExcelError::Value)?;
                Value::Reference(Reference::from_areas(vec![clip(area, size)]))
            }
            (value, _) => value,
        };
        arrays.push(teburu_calc::helpers::value_into_array(ctx, value)?);
    }
    Ok((arrays, omitted))
}
