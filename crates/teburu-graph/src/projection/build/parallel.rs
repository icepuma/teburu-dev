//! Native projections of large, single-sheet arithmetic models. Each row
//! belongs to one worker. Only referenced point ranges can be shared.
use super::{CellAddr, Cells, GraphAssembler, ModelIndex, RangeRef, Sheet, SheetMeta};
use std::thread;

const MAX_BATCHES: usize = 8;
const MIN_CELLS: usize = 8192;

pub(in crate::projection) fn batches<T: Send>(
    sheet: &Sheet,
    project_range: impl Fn(RangeRef) -> T + Sync,
) -> Option<Vec<T>> {
    let project_range = &project_range;
    let count = (sheet.cell_count() / MIN_CELLS).min(MAX_BATCHES);
    let used = sheet.data().used_range()?;
    if count < 2 || used.row_count() < 2 {
        return None;
    }
    let height = used.row_count().div_ceil(count as u32);
    let ranges = (used.top_left().row()..=used.bottom_right().row())
        .step_by(height as usize)
        .map(|row| {
            let end = (row + height - 1).min(used.bottom_right().row());
            RangeRef::from_addrs(
                CellAddr::new(row, used.top_left().col())?,
                CellAddr::new(end, used.bottom_right().col())?,
            )
        })
        .collect::<Result<Vec<_>, _>>();
    let Ok(ranges) = ranges else {
        return None;
    };
    // Finish all workers before mutating the output. If a thread cannot
    // start, use the same serial path as a small workbook.
    thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut ranges = ranges.into_iter();
        let first = ranges.next()?;
        for range in ranges {
            handles.push(
                thread::Builder::new()
                    .spawn_scoped(scope, move || project_range(range))
                    .ok()?,
            );
        }
        let mut batches = vec![project_range(first)];
        for handle in handles {
            batches.push(handle.join().ok()?);
        }
        Some(batches)
    })
}

pub(super) fn project(
    assembler: &mut GraphAssembler,
    output: &mut Cells,
    sheet: &Sheet,
    meta: &SheetMeta,
    index: &ModelIndex,
) -> bool {
    let project_range = |range| {
        let mut local = GraphAssembler::new(index.workbook_id.clone());
        let capacity = sheet.cell_count().div_ceil(MAX_BATCHES);
        let mut records = Cells::new(capacity);
        let mut addresses = Vec::with_capacity(capacity);
        records.project(&mut local, sheet, meta, index, range, &mut addresses);
        (records, local, addresses)
    };
    let batches = batches(sheet, project_range);
    let Some(batches) = batches else {
        return false;
    };
    let mut addresses = Vec::with_capacity(sheet.cell_count());
    for (records, local, cells) in batches {
        output.nodes.extend(records.nodes);
        output.edges.extend(records.edges);
        addresses.extend(cells);
        assembler.diagnostics.extend(local.diagnostics);
        for (id, node) in local.nodes {
            assembler.nodes.entry(id).or_insert(node);
        }
        assembler.edges.extend(local.edges);
        assembler.range_keys.extend(local.range_keys);
        assembler.range_membership.extend(local.range_membership);
    }
    assembler
        .cells_by_sheet_addr
        .insert(sheet.id().clone(), addresses.into_iter().collect());
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use teburu_core::{
        Cell, CellValue, Formula, Revision, SheetId, SheetKind, SheetName, Workbook, WorkbookId,
    };

    #[test]
    fn serial_and_parallel_records_match_across_row_boundaries() {
        let id = WorkbookId::derive(&[b"row-batches"]);
        let sid = SheetId::derive_for_workbook(&id, "Data");
        let mut sheet = Sheet::new(sid, SheetName::new("Data").unwrap(), SheetKind::Worksheet);
        for row in 1..=16_384 {
            sheet.data_mut().set_value(
                CellAddr::new(row, 1).unwrap(),
                CellValue::Number(f64::from(row)),
            );
        }
        // Both workers reference the same present cell and the same blank.
        for row in [1, 8192, 8193, 16_384] {
            sheet.data_mut().insert(
                CellAddr::new(row, 2).unwrap(),
                Cell::from_formula(Formula::normal("=A1+A1+C99+A16384")),
            );
        }
        let mut workbook = Workbook::new(id);
        workbook.add_sheet(sheet).unwrap();
        let (serial, diagnostics) = super::super::expand(&workbook, Revision::ZERO, false);
        let graph = crate::WorkbookGraph::from_workbook(&workbook);
        assert_eq!(graph.diagnostics, diagnostics);
        assert_eq!(graph.graph.nodes(), serial.nodes.as_slice());
        assert_eq!(graph.graph.edges(), serial.edges.as_slice());
        assert_eq!(
            graph.graph.records().range_membership,
            serial.range_membership
        );
        assert_eq!(
            graph.graph.records().cells_by_sheet_addr,
            serial.cells_by_sheet_addr
        );
        let serial = crate::WorkbookGraph::expanded(serial);
        assert_eq!(
            graph.graph.indexes().cell_dependency_precedents,
            serial.indexes().cell_dependency_precedents
        );
        assert_eq!(
            graph.graph.indexes().cell_dependency_dependents,
            serial.indexes().cell_dependency_dependents
        );
    }
}
