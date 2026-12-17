//! Opt-in output requests. The caller commits the snapshots after successful
//! execution. Replay never writes a file, prints or changes a desktop window.
use super::{
    CallArg, HostObject, ObjectError, ObjectModelState, Value, WorkbookHost, bind_args,
    get_chart_record, value_to_i64, value_to_string, value_truthy, vba_error,
};
use std::rc::Rc;

/// Host actions that require separate, explicit grants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputKind {
    /// Save to the current workbook location.
    Save,
    /// Save a separate named file.
    SaveAs,
    /// Close the current workbook after the macro finishes.
    Close,
    /// Render a workbook as PDF or XPS.
    ExportWorkbook,
    /// Render one sheet as PDF or XPS.
    ExportSheet,
    /// Print one sheet.
    PrintSheet,
    /// Render an embedded chart to an image.
    ExportChart,
    /// Ask the host to arrange workbook windows.
    Arrange,
}

/// Pending host action. All filenames and printer names are untrusted hints.
/// Validate them against host policy before committing the request.
#[derive(Clone, Debug)]
pub struct OutputRequest {
    /// Granted operation.
    pub kind: OutputKind,
    /// Optional sheet name.
    pub sheet: Option<String>,
    /// Chart name for image export.
    pub chart: Option<String>,
    /// Arguments in Excel parameter order, including omitted slots.
    pub arguments: Vec<Option<Value>>,
    /// State at the request, independent of later edits.
    pub snapshot: Rc<dyn WorkbookHost>,
}

#[derive(Clone, Default)]
pub(super) struct OutputQueue {
    grants: Vec<OutputKind>,
    pending: Vec<OutputRequest>,
}

impl ObjectModelState {
    /// Replace the output grants. An empty list denies all output.
    /// Replacing the workbook clears grants and pending requests.
    pub fn set_output_grants(&mut self, grants: &[OutputKind]) {
        self.output.grants = grants.to_vec();
    }

    /// Take pending requests after successful execution. Discard requests
    /// after a failure or cancellation. Never commit during replay.
    pub fn take_output_requests(&mut self) -> Vec<OutputRequest> {
        std::mem::take(&mut self.output.pending)
    }
}

pub(super) fn stage(
    state: &mut ObjectModelState,
    object: &HostObject,
    method: &str,
    args: &[CallArg],
) -> Option<Result<Value, ObjectError>> {
    use OutputKind::{
        Arrange, Close, ExportChart, ExportSheet, ExportWorkbook, PrintSheet, Save, SaveAs,
    };
    let (kind, sheet, chart) = match (object, method.to_ascii_lowercase().as_str()) {
        (HostObject::Workbook, "save") => (Save, None, None),
        (HostObject::Workbook, "saveas") => (SaveAs, None, None),
        (HostObject::Workbook, "close") => (Close, None, None),
        (HostObject::Workbook, "exportasfixedformat") => (ExportWorkbook, None, None),
        (HostObject::Worksheet { name }, "exportasfixedformat") => (ExportSheet, Some(name), None),
        (HostObject::Worksheet { name }, "printout") => (PrintSheet, Some(name), None),
        (HostObject::Chart { sheet, name }, "export") => (ExportChart, Some(sheet), Some(name)),
        (HostObject::Windows, "arrange") => (Arrange, None, None),
        _ => return None,
    };
    if !state.output.grants.contains(&kind) {
        return None;
    }
    Some((|| {
        if state.output.pending.len() >= 4 {
            return Err(vba_error(7, "Pending output snapshot limit reached"));
        }
        if let Some(sheet) = sheet {
            if state.resolve_sheet(sheet).is_none() {
                return Err(vba_error(9, "Unknown output sheet"));
            }
            if let Some(chart) = chart {
                get_chart_record(state, sheet, chart)?;
            }
        }
        let arguments = options(kind, method, args)?;
        state.output.pending.push(OutputRequest {
            kind,
            sheet: sheet.cloned(),
            chart: chart.cloned(),
            arguments,
            snapshot: Rc::from(state.host.clone_box()),
        });
        Ok(if kind == ExportChart {
            Value::Bool(true)
        } else {
            Value::Empty
        })
    })())
}

fn options(
    kind: OutputKind,
    method: &str,
    args: &[CallArg],
) -> Result<Vec<Option<Value>>, ObjectError> {
    use OutputKind::{
        Arrange, Close, ExportChart, ExportSheet, ExportWorkbook, PrintSheet, Save, SaveAs,
    };
    let (params, required): (&[&str], usize) = match kind {
        Save => (&[], 0),
        SaveAs => (&["FileName", "FileFormat"], 1),
        Close => (&["SaveChanges", "FileName", "RouteWorkbook"], 0),
        ExportWorkbook | ExportSheet => (
            &[
                "Type",
                "FileName",
                "Quality",
                "IncludeDocProperties",
                "IgnorePrintAreas",
                "From",
                "To",
                "OpenAfterPublish",
            ],
            1,
        ),
        PrintSheet => (
            &[
                "From",
                "To",
                "Copies",
                "Preview",
                "ActivePrinter",
                "PrintToFile",
                "Collate",
                "PrToFileName",
                "IgnorePrintAreas",
            ],
            0,
        ),
        ExportChart => (&["FileName", "FilterName", "Interactive"], 1),
        Arrange => (
            &[
                "ArrangeStyle",
                "ActiveWorkbook",
                "SyncHorizontal",
                "SyncVertical",
            ],
            0,
        ),
    };
    let mut values = bind_args(method, params, required, args)?;
    for (param, slot) in params.iter().zip(&mut values) {
        let Some(v) = slot else { continue };
        *v = match *param {
            "FileName" | "FilterName" | "ActivePrinter" | "PrToFileName" => {
                let text = value_to_string(v)?;
                if text.trim().is_empty() || text.contains('\0') || text.len() > 4096 {
                    return Err(vba_error(5, "Invalid output name"));
                }
                Value::String(text)
            }
            "Type" | "Quality" | "From" | "To" | "Copies" | "ArrangeStyle" | "FileFormat" => {
                let n = value_to_i64(v)?;
                let valid = match *param {
                    "Type" | "Quality" => matches!(n, 0 | 1),
                    "ArrangeStyle" => matches!(n, 1 | 7 | -4128 | -4166),
                    "FileFormat" => true,
                    _ => n > 0,
                };
                if !valid {
                    return Err(vba_error(5, format!("Invalid {param}")));
                }
                Value::Long(n as i32)
            }
            _ => Value::Bool(value_truthy(v)?),
        };
    }
    if let Some(i) = params.iter().position(|p| *p == "From")
        && let (Some(Value::Long(from)), Some(Value::Long(to))) = (&values[i], &values[i + 1])
        && from > to
    {
        return Err(vba_error(5, "Page range is reversed"));
    }
    Ok(values)
}
