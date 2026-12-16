//! Generate deterministic calculation workloads or measure full native recalculation.
use std::{error::Error, fs, path::Path, time::Instant};
use teburu::{
    teburu_calc::Value,
    teburu_core::CellValue,
    workbook::{ImportedWorkbook, evaluate_document},
};
use teburu_testkit::ooxml::{NamespaceFlavor, OoxmlWorkbookKind, WorkbookFixtureBuilder};

// Match the reported dimensions only. No private workbook data or formulas are used.
fn mixed() -> Result<Vec<u8>, Box<dyn Error>> {
    let mut book =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    for sheet in 1..=8 {
        let id = book.add_worksheet(format!("Input{sheet}"));
        let data = book.sheet_mut(id).ok_or("missing input")?;
        for row in 1..=3500 {
            data.set_value(
                &format!("A{row}"),
                CellValue::number(f64::from(row + sheet))?,
            )?;
        }
    }
    let output = book.sheet_mut(0).ok_or("missing sheet")?;
    for row in 1..=3918 {
        let sheet = (row - 1) % 8 + 1;
        let formula = if row <= 800 {
            format!("INDIRECT(\"Input{sheet}!A{row}\")")
        } else {
            format!("SUM(Input{sheet}!A{}:A{})", row - 799, row - 790)
        };
        output.set_formula(&format!("C{row}"), formula)?;
    }
    Ok(book.build()?)
}

fn generate(dir: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join("mixed.xlsx"), mixed()?)?;
    for (name, n) in [
        ("dynamic", 800),
        ("chain", 10000),
        ("repeat", 10000),
        ("shared", 5000),
        ("prefix", 2500),
        ("triangle", 1000),
        ("reverse-triangle", 1000),
        ("lookup", 1500),
        ("cross", 10000),
    ] {
        let mut book =
            WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
        if name == "cross" {
            book.add_worksheet("Source");
        }
        let input = book
            .sheet_mut(usize::from(name == "cross"))
            .ok_or("missing input")?;
        for i in 1..=n {
            input.set_value(&format!("A{i}"), CellValue::number(f64::from(i))?)?;
            if name == "lookup" {
                input.set_value(&format!("B{i}"), CellValue::number(f64::from(i * 2))?)?;
            }
        }
        let sheet = book.sheet_mut(0).ok_or("missing sheet")?;
        for i in 1..=n {
            let addr = format!("C{i}");
            let formula = match name {
                "dynamic" => format!("INDIRECT(\"A{i}\")"),
                "chain" if i == 1 => "A1".to_string(),
                "chain" => format!("C{}+1", i - 1),
                "repeat" => "SUM($A$1:$A$10)+1".to_string(),
                "prefix" => format!("SUM(A1:A{i})"),
                "triangle" => {
                    sheet.set_formula(&format!("B{i}"), format!("A{i}*2"))?;
                    format!("SUM(B$1:B{i})")
                }
                "reverse-triangle" => {
                    sheet.set_formula(&format!("D{i}"), format!("A{i}*2"))?;
                    format!("SUM(D$1:D{i})")
                }
                "lookup" => format!("VLOOKUP(A{i},$A$1:$B${n},2,FALSE)"),
                "shared" => {
                    if i == 1 {
                        sheet.set_shared_formula_master("C1", 1, &format!("C1:C{n}"), "A1*2")?;
                    } else {
                        sheet.set_shared_formula_member(&addr, 1, None)?;
                    }
                    continue;
                }
                _ => format!("Source!A{i}+1"),
            };
            sheet.set_formula(&addr, formula)?;
        }
        fs::write(dir.join(format!("{name}.xlsx")), book.build()?)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|s| s == "--generate") {
        args.next();
        return generate(Path::new(&args.next().ok_or("missing directory")?));
    }
    for path in args {
        let book = ImportedWorkbook::from_owned_bytes(fs::read(&path)?)?;
        let mut samples = Vec::new();
        for _ in 0..6 {
            let start = Instant::now();
            let calc = evaluate_document(book.document())?;
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            let mut sum = 0.;
            for value in calc.values.values() {
                let Value::Number(v) = value else {
                    return Err(format!("{path}: {value:?}").into());
                };
                sum += v;
            }
            if !calc.diagnostics.is_empty() {
                return Err(format!("{:?}", calc.diagnostics.first()).into());
            }
            samples.push(elapsed);
            if samples.len() == 6 {
                samples.remove(0);
                samples.sort_by(f64::total_cmp);
                println!("{path} {} {sum} {:.3}", calc.len(), samples[2]);
            }
        }
    }
    Ok(())
}
