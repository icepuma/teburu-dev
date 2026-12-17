//! V3 object-model wave A/B tests: formatting, validation, conditional
//! formatting, comments/notes, protection, properties, tables, names, sort,
//! AutoFilter, windows/panes, shapes, charts, representability and fail-closed
//! behavior on Core/Document hosts.

#[path = "vba_object_model_v3/charts.rs"]
mod charts;
#[path = "vba_object_model_v3/comments.rs"]
mod comments;
#[path = "vba_object_model_v3/drawing.rs"]
mod drawing;
#[path = "vba_object_model_v3/errors.rs"]
mod errors;
#[path = "vba_object_model_v3/formatting.rs"]
mod formatting;
#[path = "vba_object_model_v3/local_edits.rs"]
mod local_edits;
#[path = "vba_object_model_v3/sorting.rs"]
mod sorting;
#[path = "vba_object_model_v3/validation.rs"]
mod validation;
#[path = "vba_object_model_v3/worksheets.rs"]
mod worksheets;

use teburu_core::{
    CellAddr, CellValue, Limits, Package, PackagePart, PartName, RangeRef, Sheet, SheetId,
    SheetKind, SheetName, Workbook, WorkbookDocument, WorkbookId, WorkbookMetadata,
};
use teburu_vba::{
    BorderFormat, CoreWorkbookHost, DocumentWorkbookHost, ExecutionLimits, FontFormat, HostError,
    InteriorFormat, Interpreter, MemoryWorkbook, Program, SandboxHost, Value, WorkbookHost,
};

fn object_interpreter(source: &str) -> Interpreter {
    let program = Program::from_source(source).expect("program");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    interpreter
}

fn run_obj_err(source: &str, function: &str) -> teburu_vba::RuntimeError {
    let mut interpreter = object_interpreter(source);
    interpreter
        .run(function, &[])
        .expect_err("expected runtime error")
}

fn run_with_workbook(
    source: &str,
    function: &str,
    mut workbook: MemoryWorkbook,
) -> (Value, Interpreter) {
    let program = Program::from_source(source).expect("program");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.set_workbook_host(Box::new(std::mem::take(&mut workbook)));
    let value = interpreter.run(function, &[]).expect("run");
    (value, interpreter)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "test helper takes owned Value for concise assertions"
)]
fn text(value: Value) -> String {
    value.to_vba_string().expect("string")
}

fn effect_kinds(interpreter: &Interpreter) -> Vec<String> {
    interpreter
        .object_model()
        .host()
        .effects()
        .into_iter()
        .map(|effect| effect.kind)
        .collect()
}

fn empty_core_host() -> CoreWorkbookHost {
    let workbook_id = WorkbookId::derive(&[b"vba-v3-core-host"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut workbook = Workbook::new(workbook_id);
    workbook
        .add_sheet(Sheet::new(
            sheet_id,
            SheetName::new("Sheet1").expect("sheet name"),
            SheetKind::Worksheet,
        ))
        .expect("sheet");
    CoreWorkbookHost::new(workbook)
}

fn document_host() -> DocumentWorkbookHost {
    let workbook_id = WorkbookId::derive(&[b"vba-v3-document-host"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut workbook =
        Workbook::new(workbook_id).with_metadata(WorkbookMetadata::new().with_title("Doc"));
    workbook
        .add_sheet(Sheet::new(
            sheet_id,
            SheetName::new("Sheet1").expect("sheet name"),
            SheetKind::Worksheet,
        ))
        .expect("sheet");
    let package = Package::from_parts(
        vec![PackagePart::new(
            PartName::new("xl/workbook.xml").expect("part name"),
            b"<workbook/>".to_vec(),
        )],
        Some(b"PK-original".to_vec()),
    )
    .expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
    DocumentWorkbookHost::new(document)
}

fn sort_workbook() -> MemoryWorkbook {
    let mut workbook = MemoryWorkbook::new("Book1");
    for (addr, value) in [
        ("A1", "Name"),
        ("B1", "Qty"),
        ("C1", "Score"),
        ("A2", "Apple"),
        ("B2", "2"),
        ("C2", "10"),
        ("A3", "banana"),
        ("B3", "10"),
        ("C3", "5"),
        ("A4", "Apricot"),
        ("B4", "10"),
        ("C4", "20"),
    ] {
        let cell = if addr.contains('1') && !addr.starts_with('A') {
            CellValue::Text(value.to_string())
        } else if let Ok(number) = value.parse::<f64>() {
            CellValue::Number(number)
        } else {
            CellValue::Text(value.to_string())
        };
        workbook.set_cell("Sheet1", addr, cell).unwrap();
    }
    workbook
}
