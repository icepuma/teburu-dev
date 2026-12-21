//! Core V2/V3 object-model bridge tests: COM-like handles, Application /
//! Workbook / Worksheet / Range / Names / ListObjects, arrays/scalars/errors,
//! Application.Run, WorksheetFunction, Evaluate, unsupported-member
//! diagnostics, and Core `Workbook`/`WorkbookDocument` host bridges.

#[path = "vba_object_model/application.rs"]
mod application;
#[path = "vba_object_model/ranges.rs"]
mod ranges;
#[path = "vba_object_model/workbook.rs"]
mod workbook;

use teburu_core::{
    Cell, CellAddr, CellValue, ExcelError, Limits, Package, PackagePart, PartName, RangeRef, Sheet,
    SheetId, SheetKind, SheetName, Workbook, WorkbookDocument, WorkbookId, WorkbookMetadata,
};
use teburu_vba::{
    CallArg, CoreWorkbookHost, DocumentWorkbookHost, ExecutionLimits, HostError, Interpreter,
    MemoryWorkbook, ObjectModelState, Program, SandboxHost, TableColumnInfo, TableInfo, Value,
    WorkbookHost, bind_args, parse_range_reference,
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

fn run_obj(source: &str, function: &str) -> Value {
    let mut interpreter = object_interpreter(source);
    match interpreter.run(function, &[]) {
        Ok(value) => value,
        Err(error) => panic!(
            "run failed: {error}\ndiagnostics: {:?}",
            interpreter.program().diagnostics()
        ),
    }
}

fn run_obj_with_workbook(
    source: &str,
    function: &str,
    workbook: MemoryWorkbook,
) -> (Value, Interpreter) {
    let program = Program::from_source(source).expect("program");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.set_workbook_host(Box::new(workbook));
    let value = interpreter.run(function, &[]).expect("run");
    (value, interpreter)
}
