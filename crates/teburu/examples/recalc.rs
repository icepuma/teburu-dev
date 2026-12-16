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

// Match the anonymous counters of the nine-sheet sample. References and values
// are invented. Function frequencies assume two equal evaluation passes.
fn finance(shared_input: bool) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut book =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    for id in 1..=8 {
        let index = book.add_worksheet(format!("Data{id}"));
        let sheet = book.sheet_mut(index).ok_or("missing data")?;
        let rows = match id {
            1 => 2000,
            2 => 2,
            3 => 1482,
            _ => 1000,
        };
        let cols = match id {
            1 => 4,
            2 => 2000,
            _ => 1,
        };
        for r in 1..=rows {
            for c in 1..=cols {
                let address = teburu::teburu_core::address::CellAddr::new(r, c)?.to_string();
                let n = r * c;
                sheet.set_value(&address, CellValue::number(f64::from(n))?)?;
            }
        }
    }
    let out = book.sheet_mut(0).ok_or("missing output")?;
    for i in 1..=13436 {
        let r = 1 + (i - 1) % 1000;
        let key = (i * 97) % 2000 + 1;
        let expr = match i {
            1..=643 if i % 2 == 1 || i > 582 => {
                format!("VLOOKUP({key},Data1!$A$1:$D$2000,3,FALSE)")
            }
            1..=643 => format!("HLOOKUP({key},Data2!$A$1:$BXX$2,2,FALSE)"),
            644..=786 => format!("MATCH({key},Data1!$A$1:$A$2000,0)"),
            787..=989 => format!("OFFSET(Data3!A{r},1,0)"),
            990..=995 => format!("INDIRECT(\"Data3!A{r}\")"),
            // Distinct windows exercise about 69,000 array slots per broad edit.
            996..=1056 if shared_input => {
                let first = i - 995;
                let last = first + 565;
                format!("SUMPRODUCT(Data1!A{first}:A{last},Data1!B{first}:B{last})")
            }
            996..=1056 => "SUMPRODUCT(Data1!A1:A100,Data1!B1:B100)".into(),
            1057..=2969 => format!("SUM(Data1!B1:B{r})"),
            2970..=3513 => format!("--CONCATENATE(Data4!A{r},\"0\")"),
            3514..=3656 => format!("YEAR(Data4!A{r}+42000)"),
            3657..=3730 => format!("--AND(Data4!A{r}>0,Data5!A{r}>0)"),
            3731..=3794 => format!("--ISNUMBER(Data4!A{r})"),
            3795..=3802 => "AVERAGE(Data4!A1:A50)".into(),
            3803..=3804 => "TODAY()-TODAY()".into(),
            3807..=3809 => "IRR({-100,110})".into(),
            3810..=3814 => format!("--ISBLANK(Data5!A{r})"),
            3815..=3820 => format!("--OR(Data4!A{r}>0,Data5!A{r}>0)"),
            3821..=3822 => "ROUND(MONTH(42000),0)+ISERROR(1)".into(),
            11856..=13436 => format!("Data6!A{r}+Data7!A{r}"),
            _ => format!("Data6!A{r}+Data7!A{r}+Data8!A{r}"),
        };
        let expr = if i <= 405 {
            format!("IFERROR({expr},0)")
        } else {
            expr
        };
        let expr = if i <= 2727 {
            format!("IF(Data3!A{r}>0,{expr},0)")
        } else {
            expr
        };
        // Make one input affect exactly 1,771 formulas, including the
        // dynamic references, lookups, sums and all SUMPRODUCT calls.
        let expr = if shared_input && matches!(i, 1..=74 | 644..=647 | 787..=1170 | 4001..=5309) {
            format!("({expr})+Data5!$A$1000")
        } else {
            expr
        };
        out.set_formula(&format!("C{i}"), expr)?;
    }
    Ok(book.build()?)
}

fn horizontal() -> Result<Vec<u8>, Box<dyn Error>> {
    use teburu::teburu_core::CellAddr;
    let mut book =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = book.sheet_mut(0).ok_or("missing sheet")?;
    for col in 1..=96 {
        sheet.set_value(
            &CellAddr::new(1, col)?.to_string(),
            CellValue::number(f64::from(col))?,
        )?;
    }
    for row in 2..=129 {
        let start = format!("A{row}");
        let end = CellAddr::new(row, 96)?;
        sheet.set_shared_formula_master(
            &start,
            row,
            &format!("{start}:{end}"),
            format!("IF(A$1>0,A$1*{row},0)"),
        )?;
        for col in 2..=96 {
            sheet.set_shared_formula_member(&CellAddr::new(row, col)?.to_string(), row, None)?;
        }
    }
    Ok(book.build()?)
}

fn generate(dir: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join("horizontal.xlsx"), horizontal()?)?;
    fs::write(dir.join("finance.xlsx"), finance(false)?)?;
    fs::write(dir.join("finance-edit.xlsx"), finance(true)?)?;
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
        ("lookup-gaps", 1000),
        ("calculated", 515),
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
            if matches!(name, "lookup-gaps" | "calculated") {
                input.set_formula(&format!("B{i}"), format!("A{i}*2"))?;
            } else if name == "lookup" {
                input.set_value(&format!("B{i}"), CellValue::number(f64::from(i * 2))?)?;
            }
        }
        let sheet = book.sheet_mut(0).ok_or("missing sheet")?;
        if name == "calculated" {
            // The unused branch adds a static cycle. INDIRECT triggers a second pass.
            sheet.set_formula("D1", "IF(FALSE,D1,7)")?;
            sheet.set_formula("E1", r#"INDIRECT("A1")"#)?;
        }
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
                "calculated" if i > 352 => break,
                "calculated" => format!("VLOOKUP(A{i},$A$1:$B${n},MATCH(4,$B$1:$B${n},0),FALSE)"),
                "lookup" => format!("VLOOKUP(A{i},$A$1:$B${n},2,FALSE)"),
                "lookup-gaps" => format!("VLOOKUP(A{i},$A$1:$B${},2,TRUE)", n + 10),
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
