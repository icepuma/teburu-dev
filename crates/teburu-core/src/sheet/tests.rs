use super::{
    Cell, CellBounds, CellContent, Formula, FormulaKind, Sheet, SheetData, SheetDataError,
    SheetKind, SheetVisibility,
};
use crate::address::{AddressError, CellAddr, RangeRef, SheetName};
use crate::ids::SheetId;
use crate::value::CellValue;

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid test address")
}

#[test]
fn empty_sheet_data_has_no_bounds_and_is_empty() {
    let data = SheetData::new();
    assert!(data.is_empty());
    assert_eq!(data.len(), 0);
    assert_eq!(data.bounds(), None);
    assert_eq!(data.used_range(), None);
    assert_eq!(data.iter().count(), 0);
    assert_eq!(data.validate(), Ok(()));
    assert!(data.memory_estimate_bytes() >= size_of::<SheetData>());
}

#[test]
fn insert_get_remove_and_len_behave() {
    let mut data = SheetData::new();
    let cell = Cell::from_value(CellValue::number(42.0).expect("finite"));
    assert!(data.insert(addr("B2"), cell.clone()).is_none());
    assert_eq!(data.len(), 1);
    assert_eq!(data.get(addr("B2")), Some(&cell));
    assert!(data.contains_key(addr("B2")));

    let replacement = Cell::from_value(CellValue::text("new"));
    let old = data.insert(addr("B2"), replacement.clone());
    assert_eq!(old, Some(cell));
    assert_eq!(data.get(addr("B2")), Some(&replacement));

    let removed = data.remove(addr("B2"));
    assert_eq!(removed, Some(replacement));
    assert!(data.is_empty());
    assert_eq!(data.bounds(), None);
    assert_eq!(data.validate(), Ok(()));
}

#[test]
fn inserting_blank_cell_removes_entry() {
    let mut data = SheetData::new();
    data.insert(addr("A1"), Cell::from_value(CellValue::text("x")));
    let old = data.insert(addr("A1"), Cell::from_value(CellValue::Empty));
    assert_eq!(old, Some(Cell::from_value(CellValue::text("x"))));
    assert!(data.is_empty());
}

#[test]
fn styled_blank_cell_is_retained() {
    let mut data = SheetData::new();
    let styled = Cell::from_value(CellValue::Empty).with_style_index(7);
    data.insert(addr("C3"), styled.clone());
    assert_eq!(data.len(), 1);
    assert_eq!(data.get(addr("C3")), Some(&styled));
    assert_eq!(data.validate(), Ok(()));
}

#[test]
fn set_value_empty_clears_cell() {
    let mut data = SheetData::new();
    data.set_value(addr("A1"), CellValue::boolean(true));
    assert_eq!(data.len(), 1);
    let old = data.set_value(addr("A1"), CellValue::Empty);
    assert!(old.is_some());
    assert!(data.is_empty());
}

#[test]
fn iteration_is_row_major_independent_of_insertion_order() {
    let mut data = SheetData::new();
    for a1 in ["C3", "A2", "B1", "A1", "B2"] {
        data.set_value(addr(a1), CellValue::text(a1));
    }
    let order: Vec<String> = data.iter().map(|(a, _)| a.to_a1()).collect();
    assert_eq!(order, ["A1", "B1", "A2", "B2", "C3"]);
    let keys: Vec<String> = data.keys().map(CellAddr::to_a1).collect();
    assert_eq!(keys, order);
    assert_eq!(data.values().count(), 5);
}

#[test]
fn bounds_track_widest_and_tallest_cells() {
    let mut data = SheetData::new();
    data.set_value(addr("C5"), CellValue::text("c5"));
    data.set_value(addr("A10"), CellValue::text("a10"));
    data.set_value(addr("J2"), CellValue::text("j2"));
    let bounds = data.bounds().expect("bounds");
    assert_eq!(bounds.min_row(), 2);
    assert_eq!(bounds.max_row(), 10);
    assert_eq!(bounds.min_col(), 1);
    assert_eq!(bounds.max_col(), 10);
    assert_eq!(bounds.top_left(), addr("A2"));
    assert_eq!(bounds.bottom_right(), addr("J10"));
    assert_eq!(bounds.row_count(), 9);
    assert_eq!(bounds.col_count(), 10);
    assert_eq!(bounds.cell_count(), 90);
    assert!(bounds.contains(addr("E6")));
    assert!(!bounds.contains(addr("K2")));
    let range = data.used_range().expect("used range");
    assert_eq!(range.to_string(), "A2:J10");
    assert_eq!(data.validate(), Ok(()));
}

#[test]
fn remove_boundary_recomputes_bounds() {
    let mut data = SheetData::new();
    data.set_value(addr("B2"), CellValue::text("b2"));
    data.set_value(addr("D4"), CellValue::text("d4"));
    data.set_value(addr("C3"), CellValue::text("c3"));
    data.remove(addr("D4"));
    let bounds = data.bounds().expect("bounds");
    assert_eq!(bounds.top_left(), addr("B2"));
    assert_eq!(bounds.bottom_right(), addr("C3"));
    data.remove(addr("B2"));
    let bounds = data.bounds().expect("bounds");
    assert_eq!(bounds.top_left(), addr("C3"));
    assert_eq!(bounds.bottom_right(), addr("C3"));
    data.remove(addr("C3"));
    assert_eq!(data.bounds(), None);
    assert_eq!(data.validate(), Ok(()));
}

#[test]
fn huge_sparse_dimensions_stay_compact() {
    let mut data = SheetData::new();
    data.set_value(addr("XFD1048576"), CellValue::text("bottom-right"));
    data.set_value(addr("A1"), CellValue::text("top-left"));
    assert_eq!(data.len(), 2);
    let bounds = data.bounds().expect("bounds");
    assert_eq!(
        bounds.cell_count(),
        u64::from(crate::address::MAX_ROWS) * u64::from(crate::address::MAX_COLS)
    );
    let range = data.used_range().expect("used range");
    assert_eq!(range.to_string(), "A1:XFD1048576");
    assert!(data.memory_estimate_bytes() < 4096);
    assert_eq!(data.validate(), Ok(()));
}

#[test]
fn range_iteration_filters_rows_and_columns() {
    let mut data = SheetData::new();
    for a1 in ["A1", "B2", "C2", "B3", "D4"] {
        data.set_value(addr(a1), CellValue::text(a1));
    }
    let range = RangeRef::parse_a1("B2:C3").expect("range");
    let inside: Vec<String> = data.iter_range(range).map(|(a, _)| a.to_a1()).collect();
    assert_eq!(inside, ["B2", "C2", "B3"]);
}

#[test]
fn memory_estimate_counts_text_payloads() {
    let mut data = SheetData::new();
    let empty_estimate = data.memory_estimate_bytes();
    data.set_value(addr("A1"), CellValue::text("x".repeat(100)));
    let after = data.memory_estimate_bytes();
    assert!(after >= empty_estimate + 100);
    let shared = Formula::new("SUM(A1:A2)", FormulaKind::shared(1, None, None));
    data.insert(addr("B1"), Cell::from_formula(shared));
    assert!(data.memory_estimate_bytes() > after);
}

#[test]
fn clear_removes_everything_and_resets_bounds() {
    let mut data = SheetData::new();
    data.set_value(addr("A1"), CellValue::text("a"));
    data.set_value(addr("Z9"), CellValue::text("z"));
    data.clear();
    assert!(data.is_empty());
    assert_eq!(data.bounds(), None);
    assert_eq!(data.validate(), Ok(()));
}

#[test]
fn formula_preserves_raw_text_kind_and_cached_value() {
    let cached = CellValue::number(3.5).expect("finite");
    let formula = Formula::normal("=A1+1").with_cached_value(cached.clone());
    assert_eq!(formula.raw_text(), "=A1+1");
    assert_eq!(formula.formula_body(), "A1+1");
    assert_eq!(formula.kind(), FormulaKind::Normal);
    assert_eq!(formula.cached_value(), Some(&cached));
    assert!(!formula.is_empty_text());

    let mut formula = Formula::new("", FormulaKind::Normal);
    assert!(formula.is_empty_text());
    formula.set_cached_value(Some(CellValue::text("cached")));
    assert_eq!(formula.cached_value(), Some(&CellValue::text("cached")));
    formula.set_cached_value(None);
    assert_eq!(formula.cached_value(), None);
    assert_eq!(Formula::normal("A1").formula_body(), "A1");
}

#[test]
fn shared_array_data_table_and_dynamic_kinds_preserve_metadata() {
    let master = addr("A1");
    let range = RangeRef::parse_a1("A1:A3").expect("range");
    let shared = FormulaKind::shared(4, Some(master), Some(range));
    assert_eq!(shared.name(), "shared");
    assert!(shared.is_shared());
    assert!(shared.is_complex());
    assert_eq!(shared.range(), Some(range));
    assert_eq!(
        shared,
        FormulaKind::Shared {
            index: 4,
            master: Some(master),
            range: Some(range)
        }
    );

    let array = FormulaKind::array(Some(RangeRef::parse_a1("B1:C2").expect("range")));
    assert!(array.is_array());
    assert_eq!(array.name(), "array");

    let data_table = FormulaKind::data_table(Some(range), true, true);
    assert!(data_table.is_data_table());
    assert_eq!(data_table.name(), "data_table");
    assert_eq!(
        data_table,
        FormulaKind::DataTable {
            range: Some(range),
            two_dimensional: true,
            row_input: true
        }
    );

    let dynamic = FormulaKind::dynamic_array(Some(RangeRef::parse_a1("D1:D5").expect("range")));
    assert!(dynamic.is_dynamic_array());
    assert_eq!(dynamic.name(), "dynamic_array");
    assert!(FormulaKind::Normal.is_normal());
    assert!(!FormulaKind::Normal.is_complex());
    assert_eq!(FormulaKind::Normal.name(), "normal");
    assert_eq!(FormulaKind::Normal.range(), None);
}

#[test]
fn cell_index_storage_fits_in_sixteen_bytes_beyond_content() {
    assert!(size_of::<Cell>() <= size_of::<CellContent>() + 16);
}

#[test]
fn optional_indexes_preserve_zero_maximum_and_absence_independently() {
    for style in [None, Some(0), Some(u32::MAX)] {
        for cm in [None, Some(0), Some(u32::MAX)] {
            for vm in [None, Some(0), Some(u32::MAX)] {
                let mut cell = Cell::from_value(CellValue::Empty);
                if let Some(value) = style {
                    cell = cell.with_style_index(value);
                }
                if let Some(value) = cm {
                    cell = cell.with_metadata_cm(value);
                }
                if let Some(value) = vm {
                    cell = cell.with_metadata_vm(value);
                }
                assert_eq!(
                    (cell.style_index(), cell.metadata_cm(), cell.metadata_vm()),
                    (style, cm, vm)
                );
                assert_eq!(
                    cell.is_blank_storage(),
                    style.is_none() && cm.is_none() && vm.is_none()
                );
            }
        }
    }
}

#[test]
fn cell_content_accessors_and_metadata_flags() {
    let value_cell = Cell::from_value(CellValue::number(1.0).expect("finite")).with_style_index(2);
    assert!(value_cell.content().is_value());
    assert!(!value_cell.content().is_formula());
    assert_eq!(
        value_cell.value(),
        Some(&CellValue::number(1.0).expect("finite"))
    );
    assert_eq!(value_cell.formula(), None);
    assert_eq!(value_cell.style_index(), Some(2));
    assert_eq!(value_cell.metadata_cm(), None);
    assert_eq!(value_cell.metadata_vm(), None);

    let formula =
        Formula::normal("SUM(1,2)").with_cached_value(CellValue::number(3.0).expect("finite"));
    let mut formula_cell = Cell::from_formula(formula)
        .with_style_index(5)
        .with_metadata_cm(6)
        .with_metadata_vm(7);
    assert!(formula_cell.content().is_formula());
    assert_eq!(formula_cell.value(), None);
    assert!(formula_cell.formula().is_some());
    assert_eq!(
        formula_cell.cached_value(),
        Some(&CellValue::number(3.0).expect("finite"))
    );
    assert_eq!(formula_cell.style_index(), Some(5));
    assert_eq!(formula_cell.metadata_cm(), Some(6));
    assert_eq!(formula_cell.metadata_vm(), Some(7));
    assert!(!formula_cell.is_blank_storage());

    formula_cell
        .formula_mut()
        .expect("formula cell")
        .set_cached_value(Some(CellValue::number(9.0).expect("finite")));
    assert_eq!(
        formula_cell.cached_value(),
        Some(&CellValue::number(9.0).expect("finite"))
    );

    let content = CellContent::Value(CellValue::boolean(true));
    assert_eq!(content.cached_value(), Some(&CellValue::boolean(true)));
    let cell = Cell::new(CellContent::Value(CellValue::Empty));
    assert!(cell.is_blank_storage());
    assert!(cell.into_content().is_value());
}

#[test]
fn cell_bounds_validation_and_conversion() {
    let bounds = CellBounds::new(addr("B2"), addr("D5")).expect("bounds");
    assert_eq!(bounds.min_row(), 2);
    assert_eq!(bounds.max_row(), 5);
    assert_eq!(bounds.min_col(), 2);
    assert_eq!(bounds.max_col(), 4);
    assert_eq!(bounds.to_range_ref().to_string(), "B2:D5");
    assert_eq!(
        CellBounds::new(addr("D5"), addr("B2")),
        Err(AddressError::InvertedRange)
    );
}

#[test]
fn sheet_constructors_and_builders() {
    let id = SheetId::derive(&[b"sheet"]);
    let name = SheetName::new("Data").expect("name");
    let mut sheet = Sheet::new(id.clone(), name, SheetKind::Worksheet);
    assert_eq!(sheet.id(), &id);
    assert_eq!(sheet.name().as_str(), "Data");
    assert_eq!(sheet.kind(), SheetKind::Worksheet);
    assert_eq!(sheet.visibility(), SheetVisibility::Visible);
    assert_eq!(sheet.cell_count(), 0);

    sheet.set_visibility(SheetVisibility::VeryHidden);
    assert_eq!(sheet.visibility(), SheetVisibility::VeryHidden);
    assert_eq!(sheet.visibility().as_str(), "very_hidden");
    assert!(!sheet.visibility().is_visible());

    let chart = Sheet::from_name(id.clone(), "Chart1", SheetKind::ChartSheet)
        .expect("chart sheet")
        .with_visibility(SheetVisibility::Hidden)
        .with_data(SheetData::new());
    assert_eq!(chart.kind(), SheetKind::ChartSheet);
    assert_eq!(chart.kind().as_str(), "chart_sheet");
    assert_eq!(chart.visibility(), SheetVisibility::Hidden);
    assert_eq!(SheetKind::DialogSheet.as_str(), "dialog_sheet");
    assert_eq!(SheetKind::MacroSheet.as_str(), "macro_sheet");

    assert!(Sheet::from_name(id, "Bad/Name", SheetKind::Worksheet).is_err());
}

#[test]
fn sheet_kind_and_visibility_display_stable_strings() {
    assert_eq!(SheetKind::default(), SheetKind::Worksheet);
    assert_eq!(SheetKind::Worksheet.to_string(), "worksheet");
    assert_eq!(SheetVisibility::default(), SheetVisibility::Visible);
    assert!(SheetVisibility::Visible.is_visible());
    assert_eq!(SheetVisibility::Hidden.to_string(), "hidden");
    assert!(!SheetVisibility::VeryHidden.is_visible());
}

#[test]
fn sheet_data_validate_rejects_manual_blank_corruption() {
    let mut data = SheetData::new();
    data.set_value(addr("A1"), CellValue::text("x"));
    data.cells
        .insert(addr("B2"), Cell::from_value(CellValue::Empty));
    assert_eq!(
        data.validate(),
        Err(SheetDataError::BlankCellStored { addr: addr("B2") })
    );
    assert!(
        SheetDataError::BoundsMismatch
            .to_string()
            .contains("bounds")
    );
}
