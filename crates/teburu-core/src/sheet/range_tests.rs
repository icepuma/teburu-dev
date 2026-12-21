//! Checks range scans against a filter over every stored cell.

use super::*;

#[test]
fn narrow_ranges_skip_wide_rows_and_keep_row_major_order() {
    const WIDTH: u32 = 200;
    let addr = |row, col| CellAddr::new(row, col).unwrap();
    let mut stored = SheetData::new();
    let mut builder = SheetDataBuilder::new(SharedText::default());
    for row in 1..=300 {
        for col in (1..=WIDTH).filter(|col| (row * 7 + col) % 11 != 0) {
            let value = f64::from(row * 1000 + col);
            stored.set_value(addr(row, col), CellValue::Number(value));
            assert!(builder.push_number(addr(row, col), value, None));
        }
    }
    // Edits move cells of an imported sheet to the other store.
    let mut mixed = builder.finish();
    for row in (3..=300).step_by(5) {
        mixed.set_value(addr(row, 90), CellValue::Number(-1.0));
        stored.set_value(addr(row, 90), CellValue::Number(-1.0));
    }
    for (first, last) in [
        ((1, 1), (300, 1)),
        ((2, 89), (290, 91)),
        ((1, WIDTH), (300, WIDTH)),
        ((1, 10), (300, 150)),
        ((5, 250), (9, 260)),
    ] {
        let range = RangeRef::from_addrs(addr(first.0, first.1), addr(last.0, last.1)).unwrap();
        let want: Vec<_> = stored
            .iter()
            .filter(|(a, _)| range.contains(*a))
            .map(|(a, c)| (a, c.clone()))
            .collect();
        for data in [&stored, &mixed] {
            let got: Vec<_> = data
                .iter_range_compact(range)
                .map(|(a, c)| (a, c.into_owned()))
                .collect();
            assert_eq!(got, want, "{range:?}");
        }
    }

    let range = RangeRef::from_addrs(addr(1, 100), addr(300, 100)).unwrap();
    let visited = std::cell::Cell::new(0);
    let cells = &stored.cells;
    let found = in_columns(range, addr(300, 100), |start| {
        cells
            .range(start, addr(300, 100))
            .inspect(|_| visited.set(visited.get() + 1))
    })
    .count();
    assert!(found > 250);
    assert!(visited.get() < 300 * 10, "{} entries", visited.get());
}
