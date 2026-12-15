//! Deterministic synthetic benchmark workloads.
//!
//! These generators are shared by the Criterion benches, `xtask bench`, and
//! tests. Every workload is a pure function of its size parameters: no ambient
//! time, randomness, locale, or filesystem state is consulted. No spreadsheet
//! engine other than Teburu itself is involved.

use teburu_core::address::{CellAddr, column_to_letters};
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::sheet::{Cell, Formula, Sheet, SheetKind};
use teburu_core::value::CellValue;
use teburu_core::workbook::{CalcSettings, Workbook};
use teburu_ooxml::fixtures::workbook::{
    DefinedNameFixture, TableColumnFixture, TableFixture, WorkbookFixtureBuilder,
};
use teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};

use crate::calc::FormulaError;

/// Default sheet name used by synthetic workloads.
pub const SHEET_NAME: &str = "Sheet1";

/// Generated synthetic dataset metadata and bytes.
#[derive(Debug, Clone)]
pub struct Dataset {
    /// Deterministic fixture bytes.
    pub bytes: Vec<u8>,
    /// Number of populated cells (values + formulas).
    pub cells: usize,
    /// Number of formula cells.
    pub formulas: usize,
    /// Structural memory proxy for the generated workbook (bytes).
    pub estimated_model_bytes: usize,
}

/// Generates a deterministic dense `.xlsx` workbook with `rows x cols`
/// populated cells; the last column of each row contains a formula referencing
/// column A. Includes a workbook-scoped defined name.
///
/// # Errors
///
/// Returns [`FormulaError`] if an address/value cannot be built or the fixture
/// cannot be serialized.
pub fn dense_xlsx(rows: u32, cols: u32) -> Result<Dataset, FormulaError> {
    if rows == 0 || cols == 0 {
        return Err(FormulaError::Invalid(
            "dense_xlsx requires rows > 0 and cols > 0".to_owned(),
        ));
    }
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let formula_col = cols;
    {
        let sheet = builder
            .sheet_mut(0)
            .ok_or_else(|| FormulaError::Invalid("fixture sheet missing".to_owned()))?;
        for row in 1..=rows {
            for col in 1..=cols {
                let col_letters = column_to_letters(col)
                    .map_err(|error| FormulaError::Invalid(error.to_string()))?;
                let address = format!("{col_letters}{row}");
                if col == formula_col && cols > 1 {
                    sheet
                        .set_formula(&address, format!("=A{row}*2"))
                        .map_err(|error| FormulaError::Invalid(error.to_string()))?;
                } else {
                    let value = f64::from(row) * f64::from(cols) + f64::from(col);
                    sheet
                        .set_value(&address, CellValue::number(value)?)
                        .map_err(|error| FormulaError::Invalid(error.to_string()))?;
                }
            }
        }
    }
    let last_col =
        column_to_letters(cols).map_err(|error| FormulaError::Invalid(error.to_string()))?;
    builder.add_defined_name(DefinedNameFixture::workbook(
        "DenseData",
        format!("=Sheet1!$A$1:${last_col}${rows}"),
    ));
    let bytes = builder
        .build()
        .map_err(|error| FormulaError::Invalid(error.to_string()))?;
    let cells = usize::try_from(rows)
        .unwrap_or(usize::MAX)
        .saturating_mul(usize::try_from(cols).unwrap_or(usize::MAX));
    let formulas = if cols > 1 {
        usize::try_from(rows).unwrap_or(usize::MAX)
    } else {
        0
    };
    Ok(Dataset {
        bytes,
        cells,
        formulas,
        estimated_model_bytes: cells
            .saturating_mul(96)
            .saturating_add(formulas.saturating_mul(64)),
    })
}

/// Generates a deterministic sparse `.xlsx` workbook with two populated cells
/// at extreme sheet bounds (`A1` and `XFD1048576`) and huge declared
/// dimensions.
///
/// # Errors
///
/// Returns [`FormulaError`] if addresses/values cannot be built or serialized.
pub fn sparse_xlsx() -> Result<Dataset, FormulaError> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    {
        let sheet = builder
            .sheet_mut(0)
            .ok_or_else(|| FormulaError::Invalid("fixture sheet missing".to_owned()))?;
        sheet
            .set_value("A1", CellValue::number(1.0)?)
            .map_err(|error| FormulaError::Invalid(error.to_string()))?;
        sheet
            .set_value("XFD1048576", CellValue::number(2.0)?)
            .map_err(|error| FormulaError::Invalid(error.to_string()))?;
    }
    let bytes = builder
        .build()
        .map_err(|error| FormulaError::Invalid(error.to_string()))?;
    Ok(Dataset {
        bytes,
        cells: 2,
        formulas: 0,
        estimated_model_bytes: 4096,
    })
}

/// Generates a deterministic sparse `.xlsx` workbook with `cell_count`
/// scattered cells across huge sheet dimensions (including `A1` and
/// `XFD1048576`), keeping the archive small relative to the declared bounds.
///
/// # Errors
///
/// Returns [`FormulaError`] if addresses/values cannot be built or serialized.
pub fn sparse_large_xlsx(cell_count: u32) -> Result<Dataset, FormulaError> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let mut populated = 2u32;
    {
        let sheet = builder
            .sheet_mut(0)
            .ok_or_else(|| FormulaError::Invalid("fixture sheet missing".to_owned()))?;
        sheet
            .set_value("A1", CellValue::number(1.0)?)
            .map_err(|error| FormulaError::Invalid(error.to_string()))?;
        sheet
            .set_value("XFD1048576", CellValue::number(2.0)?)
            .map_err(|error| FormulaError::Invalid(error.to_string()))?;
        for index in 0..cell_count {
            let row = 1 + ((u64::from(index) * 1_000_003) % 1_048_576) as u32;
            let col = 1 + ((u64::from(index) * 104_729) % 16_384) as u32;
            let col_letters =
                column_to_letters(col).map_err(|error| FormulaError::Invalid(error.to_string()))?;
            let address = format!("{col_letters}{row}");
            if address == "A1" || address == "XFD1048576" {
                continue;
            }
            sheet
                .set_value(&address, CellValue::number(f64::from(index) + 3.0)?)
                .map_err(|error| FormulaError::Invalid(error.to_string()))?;
            populated += 1;
        }
    }
    let bytes = builder
        .build()
        .map_err(|error| FormulaError::Invalid(error.to_string()))?;
    Ok(Dataset {
        bytes,
        cells: populated as usize,
        formulas: 0,
        estimated_model_bytes: (populated as usize)
            .saturating_mul(128)
            .saturating_add(4096),
    })
}

/// Generates a deterministic table/name-bearing `.xlsx` workbook with `rows`
/// data rows, a structured table (`SalesTable`) and a calculated column.
///
/// # Errors
///
/// Returns [`FormulaError`] if the fixture cannot be built.
pub fn table_xlsx(rows: u32) -> Result<Dataset, FormulaError> {
    if rows == 0 {
        return Err(FormulaError::Invalid(
            "table_xlsx requires rows > 0".to_owned(),
        ));
    }
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    {
        let sheet = builder
            .sheet_mut(0)
            .ok_or_else(|| FormulaError::Invalid("fixture sheet missing".to_owned()))?;
        sheet
            .set_value("A1", CellValue::text("Item"))
            .map_err(|error| FormulaError::Invalid(error.to_string()))?;
        sheet
            .set_value("B1", CellValue::text("Qty"))
            .map_err(|error| FormulaError::Invalid(error.to_string()))?;
        sheet
            .set_value("C1", CellValue::text("Double"))
            .map_err(|error| FormulaError::Invalid(error.to_string()))?;
        for row in 2..=rows + 1 {
            sheet
                .set_value(&format!("A{row}"), CellValue::text(format!("item-{row}")))
                .map_err(|error| FormulaError::Invalid(error.to_string()))?;
            sheet
                .set_value(&format!("B{row}"), CellValue::number(f64::from(row))?)
                .map_err(|error| FormulaError::Invalid(error.to_string()))?;
            sheet
                .set_formula(&format!("C{row}"), format!("=B{row}*2"))
                .map_err(|error| FormulaError::Invalid(error.to_string()))?;
        }
        sheet.add_table(
            TableFixture::new(1, "SalesTable", format!("A1:C{}", rows + 1))
                .with_column(TableColumnFixture::new(1, "Item"))
                .with_column(TableColumnFixture::new(2, "Qty"))
                .with_column(
                    TableColumnFixture::new(3, "Double").with_calculated_formula("=[@Qty]*2"),
                ),
        );
    }
    builder.add_defined_name(DefinedNameFixture::workbook(
        "TableData",
        format!("=Sheet1!$A$1:$C${}", rows + 1),
    ));
    let bytes = builder
        .build()
        .map_err(|error| FormulaError::Invalid(error.to_string()))?;
    Ok(Dataset {
        bytes,
        cells: usize::try_from(rows + 1)
            .unwrap_or(usize::MAX)
            .saturating_mul(3),
        formulas: usize::try_from(rows).unwrap_or(usize::MAX),
        estimated_model_bytes: usize::try_from(rows)
            .unwrap_or(usize::MAX)
            .saturating_mul(256),
    })
}

/// Generates a semantic workbook with a linear DAG of `formula_count` simple
/// formulas (`=Arow*2+1`) over `formula_count` numeric input cells.
///
/// # Errors
///
/// Returns [`FormulaError`] if addresses/values cannot be built.
pub fn linear_formula_workbook(formula_count: usize) -> Result<Workbook, FormulaError> {
    let workbook_id = WorkbookId::derive(&[b"teburu-testkit-linear"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, SHEET_NAME);
    let mut sheet = Sheet::new(
        sheet_id,
        teburu_core::address::SheetName::new(SHEET_NAME)?,
        SheetKind::Worksheet,
    );
    for row in 1..=formula_count {
        let row_u32 = u32::try_from(row)
            .map_err(|_| FormulaError::Invalid("row count exceeds Excel bounds".to_owned()))?;
        let input = CellAddr::parse_a1(&format!("A{row_u32}"))?;
        sheet.data_mut().insert(
            input,
            Cell::from_value(CellValue::number(f64::from(row_u32))?),
        );
        let output = CellAddr::parse_a1(&format!("B{row_u32}"))?;
        sheet.data_mut().insert(
            output,
            Cell::from_formula(Formula::normal(format!("=A{row_u32}*2+1"))),
        );
    }
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet)?;
    Ok(workbook)
}

/// Generates a semantic workbook with a chain of `formula_count` dependent
/// formulas (`Brow = Bprev + 1`), useful for deep-chain evaluation and
/// incremental recalculation benchmarks.
///
/// # Errors
///
/// Returns [`FormulaError`] if addresses/values cannot be built.
pub fn chain_formula_workbook(formula_count: usize) -> Result<Workbook, FormulaError> {
    let workbook_id = WorkbookId::derive(&[b"teburu-testkit-chain"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, SHEET_NAME);
    let mut sheet = Sheet::new(
        sheet_id,
        teburu_core::address::SheetName::new(SHEET_NAME)?,
        SheetKind::Worksheet,
    );
    for row in 1..=formula_count {
        let row_u32 = u32::try_from(row)
            .map_err(|_| FormulaError::Invalid("row count exceeds Excel bounds".to_owned()))?;
        let addr = CellAddr::parse_a1(&format!("B{row_u32}"))?;
        let cell = if row == 1 {
            Cell::from_formula(Formula::normal("=1"))
        } else {
            Cell::from_formula(Formula::normal(format!("=B{}+1", row_u32 - 1)))
        };
        sheet.data_mut().insert(addr, cell);
    }
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet)?;
    Ok(workbook)
}

/// Generates a semantic workbook with `rows` rows of keys/labels and
/// lookup/criteria-heavy formulas (`XLOOKUP`, `MATCH`, `SUMIF`, `COUNTIF`,
/// `SUMIFS`) over columns `A:E`.
///
/// # Errors
///
/// Returns [`FormulaError`] if addresses/values cannot be built.
pub fn lookup_criteria_workbook(rows: usize) -> Result<Workbook, FormulaError> {
    if rows == 0 {
        return Err(FormulaError::Invalid(
            "lookup_criteria_workbook requires rows > 0".to_owned(),
        ));
    }
    let workbook_id = WorkbookId::derive(&[b"teburu-testkit-lookup"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, SHEET_NAME);
    let mut sheet = Sheet::new(
        sheet_id,
        teburu_core::address::SheetName::new(SHEET_NAME)?,
        SheetKind::Worksheet,
    );
    for row in 1..=rows {
        let row_u32 = u32::try_from(row)
            .map_err(|_| FormulaError::Invalid("row count exceeds Excel bounds".to_owned()))?;
        let key_addr = CellAddr::parse_a1(&format!("A{row_u32}"))?;
        let label_addr = CellAddr::parse_a1(&format!("B{row_u32}"))?;
        let group_addr = CellAddr::parse_a1(&format!("C{row_u32}"))?;
        let amount_addr = CellAddr::parse_a1(&format!("D{row_u32}"))?;
        sheet.data_mut().insert(
            key_addr,
            Cell::from_value(CellValue::number(f64::from(row_u32))?),
        );
        sheet.data_mut().insert(
            label_addr,
            Cell::from_value(CellValue::text(format!("item-{row:05}"))),
        );
        sheet.data_mut().insert(
            group_addr,
            Cell::from_value(CellValue::text(if row % 2 == 0 { "even" } else { "odd" })),
        );
        sheet.data_mut().insert(
            amount_addr,
            Cell::from_value(CellValue::number(f64::from(row_u32) % 97.0)?),
        );
    }
    let lookup_row = rows / 2 + 1;
    let formulas = [
        (
            "F1",
            format!("=XLOOKUP({lookup_row},A1:A{rows},B1:B{rows})"),
        ),
        ("F2", format!("=MATCH({lookup_row},A1:A{rows},0)")),
        ("F3", format!("=SUMIF(C1:C{rows},\"even\",D1:D{rows})")),
        ("F4", format!("=COUNTIF(D1:D{rows},\">50\")")),
        (
            "F5",
            format!("=SUMIFS(D1:D{rows},C1:C{rows},\"odd\",D1:D{rows},\">=10\")"),
        ),
    ];
    for (address, formula) in formulas {
        sheet.data_mut().insert(
            CellAddr::parse_a1(address)?,
            Cell::from_formula(Formula::normal(formula)),
        );
    }
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet)?;
    Ok(workbook)
}

/// Generates a semantic workbook whose `A1` dynamic-array formula spills
/// `rows x cols` via `=SEQUENCE(rows,cols)`.
///
/// # Errors
///
/// Returns [`FormulaError`] if the fixture cannot be built.
pub fn spill_workbook(rows: u32, cols: u32) -> Result<Workbook, FormulaError> {
    let workbook_id = WorkbookId::derive(&[b"teburu-testkit-spill"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, SHEET_NAME);
    let mut sheet = Sheet::new(
        sheet_id,
        teburu_core::address::SheetName::new(SHEET_NAME)?,
        SheetKind::Worksheet,
    );
    sheet.data_mut().insert(
        CellAddr::parse_a1("A1")?,
        Cell::from_formula(Formula::normal(format!("=SEQUENCE({rows},{cols})"))),
    );
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet)?;
    Ok(workbook)
}

/// Generates a semantic workbook with dynamic references (`INDIRECT`,
/// `OFFSET`) over a small data table.
///
/// # Errors
///
/// Returns [`FormulaError`] if the fixture cannot be built.
pub fn dynamic_ref_workbook() -> Result<Workbook, FormulaError> {
    let workbook_id = WorkbookId::derive(&[b"teburu-testkit-dynamic"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, SHEET_NAME);
    let mut sheet = Sheet::new(
        sheet_id,
        teburu_core::address::SheetName::new(SHEET_NAME)?,
        SheetKind::Worksheet,
    );
    for row in 1..=5u32 {
        sheet.data_mut().insert(
            CellAddr::parse_a1(&format!("A{row}"))?,
            Cell::from_value(CellValue::number(f64::from(row) * 10.0)?),
        );
        sheet.data_mut().insert(
            CellAddr::parse_a1(&format!("B{row}"))?,
            Cell::from_value(CellValue::text(format!("row-{row}"))),
        );
    }
    sheet.data_mut().insert(
        CellAddr::parse_a1("C1")?,
        Cell::from_formula(Formula::normal("=INDIRECT(\"A3\")")),
    );
    sheet.data_mut().insert(
        CellAddr::parse_a1("C2")?,
        Cell::from_formula(Formula::normal("=INDIRECT(\"B2\")")),
    );
    sheet.data_mut().insert(
        CellAddr::parse_a1("C3")?,
        Cell::from_formula(Formula::normal("=SUM(OFFSET(A1,1,0,3,1))")),
    );
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet)?;
    Ok(workbook)
}

/// Generates a semantic workbook with a self-referencing iterative formula
/// (`A1 = A1*0.5+1`) configured with the supplied iteration count and change
/// threshold.
///
/// # Errors
///
/// Returns [`FormulaError`] if the fixture cannot be built.
pub fn iterative_workbook(iterations: u32) -> Result<Workbook, FormulaError> {
    let workbook_id = WorkbookId::derive(&[b"teburu-testkit-iterative"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, SHEET_NAME);
    let mut sheet = Sheet::new(
        sheet_id,
        teburu_core::address::SheetName::new(SHEET_NAME)?,
        SheetKind::Worksheet,
    );
    sheet.data_mut().insert(
        CellAddr::parse_a1("A1")?,
        Cell::from_formula(Formula::normal("=A1*0.5+1")),
    );
    let mut workbook = Workbook::new(workbook_id).with_calc_settings(
        CalcSettings::new()
            .with_iterate(true)
            .with_iterate_count(iterations)
            .with_iterate_delta(0.0001),
    );
    workbook.add_sheet(sheet)?;
    Ok(workbook)
}

/// Returns a representative set of formula texts for parse/bind/IR
/// microbenchmarks (operators, nested calls, ranges, names, arrays, lambdas,
/// structured references, dynamic functions).
#[must_use]
pub fn formula_samples() -> &'static [&'static str] {
    &[
        "=A1+B1*2",
        "=SUM(A1:A100)",
        "=SUMIFS(C1:C100,A1:A100,\">5\",B1:B100,\"<=20\")",
        "=IF(A1>0,IFERROR(B1/A1,0),-1)",
        "=XLOOKUP(A1,A2:A100,B2:B100,\"missing\",0,1)",
        "=INDEX(A1:C10,MATCH(1,B1:B10,0),2)",
        "=SUMPRODUCT((A1:A50>0)*(B1:B50))",
        "=LET(x,A1+1,y,x*2,x+y)",
        "=LAMBDA(x,x*x)(A1)",
        "=MAP(A1:A10,LAMBDA(x,x+1))",
        "=FILTER(A1:B20,A1:A20>5)",
        "=SORT(UNIQUE(A1:A50))",
        "=SEQUENCE(10,5,1,2)",
        "=TEXT(DATE(2026,12,15),\"yyyy-mm-dd\")",
        "=SUM(OFFSET(A1,0,0,10,1))",
        "=INDIRECT(\"Sheet1!A1\")",
        "=SUM(Sheet1!A1:A10,Sheet2!B1:B10)",
        "=CONCAT(\"a\",\"b\",TEXT(A1,\"0.00\"))",
        "=AVERAGEIFS(B1:B50,A1:A50,\">0\",C1:C50,\"<10\")",
        "=SUBTOTAL(109,A1:A100)",
        "=FORECAST.ETS(A1,A2:A50,B2:B50,1,1)",
        "=MDETERM(A1:C3)",
        "=BAHTTEXT(1234.5)",
        "=SalesTable[[#This Row],[Qty]]*2",
        "=NameManager+1",
        "=@A1:A10",
        "=SUM(A1:A10 B1:B10)",
        "=IFS(A1<0,\"neg\",A1=0,\"zero\",TRUE,\"pos\")",
        "=NUMBERVALUE(\"1.234,5\",\",\",\".\")",
        "=DATEDIF(DATE(2020,1,1),DATE(2026,12,15),\"Y\")",
    ]
}

/// Generates a deterministic VBA module source containing a simple function,
/// a bounded arithmetic loop, and a `Range("A1").Value` read/write procedure.
///
/// The loop executes `iterations` iterations; callers must supply execution
/// limits (the default fuel limit is ample for benchmark sizes).
#[must_use]
pub fn vba_benchmark_module(iterations: u32) -> String {
    format!(
        concat!(
            "Attribute VB_Name = \"Module1\"\r\n",
            "Public Function Add(ByVal a As Long, ByVal b As Long) As Long\r\n",
            "    Add = a + b\r\n",
            "End Function\r\n",
            "Public Function LoopSum(ByVal n As Long) As Long\r\n",
            "    Dim i As Long, total As Long\r\n",
            "    For i = 1 To n\r\n",
            "        total = total + i\r\n",
            "    Next i\r\n",
            "    LoopSum = total\r\n",
            "End Function\r\n",
            "Public Function AskOnce() As String\r\n",
            "    AskOnce = \"got:\" & InputBox(\"value?\")\r\n",
            "End Function\r\n",
            "Public Sub WriteCell()\r\n",
            "    Range(\"A1\").Value = 42\r\n",
            "End Sub\r\n",
            "Public Sub BenchLoop()\r\n",
            "    Dim i As Long\r\n",
            "    For i = 1 To {iterations}\r\n",
            "        Range(\"A1\").Value = i\r\n",
            "    Next i\r\n",
            "End Sub\r\n"
        ),
        iterations = iterations
    )
}
