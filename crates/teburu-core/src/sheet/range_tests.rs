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

#[test]
fn single_column_mixed_types_and_iter_formulas_match_full_scan() {
    let addr = |row, col| CellAddr::new(row, col).unwrap();
    let shared = SharedText::new(vec!["alpha".into(), "beta".into()]);
    let mut builder = SheetDataBuilder::new(shared.clone());
    let mut sparse = SheetData::new();
    for row in 1..=600 {
        for col in [1u32, 10, 40] {
            let a = addr(row, col);
            if col == 1 && row % 13 == 0 {
                let formula = Cell::from_formula(Formula::normal(format!("=J{row}+1")));
                assert!(builder.push(a, formula.clone(), None));
                sparse.insert(a, formula);
            } else if row % 5 == 0 {
                let id = (row / 5) % 2;
                assert!(builder.push_shared(a, id, None));
                sparse.set_value(a, CellValue::text(shared.get(id as usize).unwrap()));
            } else if row % 7 != 0 {
                let v = f64::from(row * 10 + col);
                assert!(builder.push_number(a, v, None));
                sparse.set_value(a, CellValue::Number(v));
            }
        }
    }
    let mut data = builder.finish();
    let mem_before = data.memory_estimate_bytes();
    // Failed set_phonetic on a packed numeric cell must not populate the numeric cache.
    assert!(!data.set_phonetic(addr(1, 1), Arc::from("guide")));
    assert_eq!(data.memory_estimate_bytes(), mem_before);

    let want_formulas: Vec<_> = sparse
        .iter()
        .filter(|(_, c)| c.formula().is_some())
        .collect();
    let got_formulas: Vec<_> = data.iter_formulas().collect();
    assert_eq!(got_formulas, want_formulas);

    for (first, last) in [
        ((1, 1), (600, 1)),
        ((64, 1), (65, 1)),
        ((250, 10), (320, 10)),
        ((1, 20), (600, 30)),
        ((1, 40), (600, 40)),
        ((10, 1), (590, 40)),
    ] {
        let range = RangeRef::from_addrs(addr(first.0, first.1), addr(last.0, last.1)).unwrap();
        let want: Vec<_> = sparse
            .iter_range(range)
            .map(|(a, c)| (a, c.clone()))
            .collect();
        let got: Vec<_> = data
            .iter_range_compact(range)
            .map(|(a, c)| (a, c.into_owned()))
            .collect();
        assert_eq!(got, want, "{range:?}");
    }
}
