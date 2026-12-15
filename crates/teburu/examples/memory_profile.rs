//! External RSS profiling helper for 1M-cell sparse/dense workbook models.
//!
//! Run through `scripts/memory_profile.sh` so the OS reports peak RSS.

use teburu::teburu_core::{
    Cell, CellAddr, CellValue, Sheet, SheetId, SheetKind, SheetName, Workbook, WorkbookId,
};

fn build(kind: &str) -> Result<Workbook, String> {
    let workbook_id = WorkbookId::derive(&[b"teburu-memory-profile"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::new(
        sheet_id,
        SheetName::new("Sheet1").map_err(|error| error.to_string())?,
        SheetKind::Worksheet,
    );
    match kind {
        "dense" => {
            for row in 1..=1000u32 {
                for col in 1..=1000u32 {
                    let addr = CellAddr::new(row, col).map_err(|error| error.to_string())?;
                    sheet.data_mut().insert(
                        addr,
                        Cell::from_value(
                            CellValue::number(f64::from(row + col)).map_err(|e| e.to_string())?,
                        ),
                    );
                }
            }
        }
        "sparse" => {
            for a1 in ["A1", "XFD1048576"] {
                let addr = CellAddr::parse_a1(a1).map_err(|error| error.to_string())?;
                sheet.data_mut().insert(
                    addr,
                    Cell::from_value(CellValue::number(1.0).map_err(|error| error.to_string())?),
                );
            }
        }
        other => return Err(format!("unknown profile kind '{other}' (use dense|sparse)")),
    }
    let mut workbook = Workbook::new(workbook_id);
    workbook
        .add_sheet(sheet)
        .map_err(|error| error.to_string())?;
    Ok(workbook)
}

fn main() -> Result<(), String> {
    let kind = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "dense".to_owned());
    let workbook = build(&kind)?;
    let cells: usize = workbook
        .sheets()
        .iter()
        .map(|sheet| sheet.data().len())
        .sum();
    let proxy: usize = workbook
        .sheets()
        .iter()
        .map(|sheet| sheet.data().memory_estimate_bytes())
        .sum();
    println!("kind={kind} cells={cells} model_memory_proxy_bytes={proxy}");
    Ok(())
}
