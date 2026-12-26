//! Explicit conversions between wire DTOs and core/graph domain types.

mod computation;
mod diagnostics;
mod graph;
mod package;
mod workbook;

pub(crate) use computation::{
    change_from_dto, change_to_dto, computation_from_dto, computation_to_dto, overlay_from_dto,
    overlay_to_dto,
};
pub(crate) use diagnostics::{
    diagnostic_from_dto, diagnostic_to_dto, limits_from_dto, limits_to_dto,
};
pub(crate) use graph::{edge_from_dto, edge_to_dto, node_from_dto, node_to_dto};
pub(crate) use package::{
    capabilities_from_dto, capabilities_to_dto, fidelity_from_dto, fidelity_to_dto,
    part_role_from_wire, part_role_to_wire, zip_metadata_from_dto, zip_metadata_to_dto,
};
use workbook::parse_sheet_id;
pub(crate) use workbook::{
    cell_state_from_dto, cell_state_to_dto, workbook_from_dto, workbook_to_dto,
};

use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, RangeRef, SheetName};
use teburu_core::date::DateSystem;
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::document::{
    CellChange, CellOverlay, FidelityReport, OverlayKind, WorkbookCapabilities,
};
use teburu_core::ids::{EdgeId, NodeId, SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::{CompressionMethod, PartRole, ZipEntryMetadata};
use teburu_core::sheet::{
    Cell, CellContent, Formula, FormulaKind, SharedText, Sheet, SheetDataBuilder, SheetKind,
    SheetVisibility,
};
use teburu_core::value::{CellValue, ExcelError};
use teburu_core::workbook::{
    CalcMode, CalcSettings, DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink,
    ExternalTargetMode, Table, TableColumn, Workbook, WorkbookMetadata,
};
use teburu_graph::model::{Edge, EdgeKind, Node, NodeKind};
use teburu_graph::value::GraphValue;
use teburu_graph::{GraphComputationOverlay, ScalarComputationValue};

use super::dto::{
    CalcSettingsDto, CellChangeDto, CellContentDto, CellStateDto, CellValueDto, DefinedNameDto,
    DiagnosticDto, DiagnosticLocationDto, ExternalLinkDto, FidelityReportDto, FormulaDto,
    FormulaKindDto, LimitsDto, OverlayDto, SheetCellDto, SheetDto, TableColumnDto, TableDto,
    WorkbookCapabilitiesDto, WorkbookDto, WorkbookMetadataDto, ZipEntryMetadataDto,
};
use super::error::BundleError;
use crate::base64::{Base64Limits, decode_with_limits, encode};
use crate::json::{JsonMap, JsonNumber, JsonValue};

fn non_finite(context: impl Into<String>) -> BundleError {
    BundleError::NonFiniteNumber {
        context: context.into(),
    }
}

/// Converts a core [`CellValue`] into its tagged portable DTO.
pub(crate) fn cell_value_to_dto(
    value: &CellValue,
    context: &str,
) -> Result<CellValueDto, BundleError> {
    match value {
        CellValue::Empty => Ok(CellValueDto::Empty),
        CellValue::Number(number) => {
            if !number.is_finite() {
                return Err(non_finite(context));
            }
            Ok(CellValueDto::Number {
                value: if *number == 0.0 { 0.0 } else { *number },
            })
        }
        CellValue::Text(text) => Ok(CellValueDto::Text {
            value: text.clone(),
        }),
        CellValue::Bool(flag) => Ok(CellValueDto::Bool { value: *flag }),
        CellValue::Error(error) => Ok(CellValueDto::Error {
            value: error.as_str().to_owned(),
        }),
    }
}

/// Converts a tagged portable cell-value DTO into a core [`CellValue`].
pub(crate) fn cell_value_from_dto(
    value: &CellValueDto,
    context: &str,
) -> Result<CellValue, BundleError> {
    match value {
        CellValueDto::Empty => Ok(CellValue::Empty),
        CellValueDto::Number { value } => {
            if !value.is_finite() {
                return Err(non_finite(context));
            }
            CellValue::number(if *value == 0.0 { 0.0 } else { *value })
                .map_err(|_| non_finite(context))
        }
        CellValueDto::Text { value } => Ok(CellValue::text(value.clone())),
        CellValueDto::Bool { value } => Ok(CellValue::boolean(*value)),
        CellValueDto::Error { value } => {
            ExcelError::parse(value).map(CellValue::error).map_err(|_| {
                BundleError::invalid_field(
                    "cell_value",
                    "error",
                    format!("unknown Excel error literal {value:?}"),
                )
            })
        }
    }
}

fn formula_kind_to_dto(kind: FormulaKind) -> FormulaKindDto {
    match kind {
        FormulaKind::Normal => FormulaKindDto::Normal,
        FormulaKind::Shared {
            index,
            master,
            range,
        } => FormulaKindDto::Shared {
            index,
            master: master.map(CellAddr::to_a1),
            range: range.map(|value| value.to_string()),
        },
        FormulaKind::Array { range } => FormulaKindDto::Array {
            range: range.map(|value| value.to_string()),
        },
        FormulaKind::DataTable {
            range,
            two_dimensional,
            row_input,
        } => FormulaKindDto::DataTable {
            range: range.map(|value| value.to_string()),
            two_dimensional,
            row_input,
        },
        FormulaKind::DynamicArray { range } => FormulaKindDto::DynamicArray {
            range: range.map(|value| value.to_string()),
        },
    }
}

pub(super) fn format_a1_string(addr: CellAddr) -> String {
    let mut buf = [0u8; 16];
    let len = format_a1_buf(addr, &mut buf);
    // `format_a1_buf` writes ASCII uppercase column letters and ASCII digits.
    let text = std::str::from_utf8(&buf[..len]).unwrap_or_default();
    text.to_owned()
}

fn format_a1_buf(addr: CellAddr, buf: &mut [u8; 16]) -> usize {
    let mut pos = 0usize;
    let mut col = addr.col();
    let mut col_buf = [0u8; 4];
    let mut col_pos = col_buf.len();
    while col > 0 {
        let rem = ((col - 1) % 26) as u8;
        col_pos -= 1;
        col_buf[col_pos] = b'A' + rem;
        col = (col - 1) / 26;
    }
    let col_slice = &col_buf[col_pos..];
    buf[pos..pos + col_slice.len()].copy_from_slice(col_slice);
    pos += col_slice.len();
    let mut row = addr.row();
    let mut row_buf = [0u8; 10];
    let mut row_pos = row_buf.len();
    loop {
        row_pos -= 1;
        row_buf[row_pos] = b'0' + (row % 10) as u8;
        row /= 10;
        if row == 0 {
            break;
        }
    }
    let row_slice = &row_buf[row_pos..];
    buf[pos..pos + row_slice.len()].copy_from_slice(row_slice);
    pos += row_slice.len();
    pos
}

fn is_canonical_a1(addr: CellAddr, text: &str) -> bool {
    let mut buf = [0u8; 16];
    let pos = format_a1_buf(addr, &mut buf);
    text.as_bytes() == &buf[..pos]
}

fn parse_canonical_addr(
    text: &str,
    context: &'static str,
    field: &'static str,
) -> Result<CellAddr, BundleError> {
    let addr = CellAddr::parse_a1(text).map_err(|error| {
        BundleError::invalid_field(
            context,
            field,
            format!("invalid cell address {text:?}: {error}"),
        )
    })?;
    if !is_canonical_a1(addr, text) {
        return Err(BundleError::invalid_field(
            context,
            field,
            format!("cell address {text:?} is not canonical ({})", addr.to_a1()),
        ));
    }
    Ok(addr)
}

fn parse_canonical_range(
    text: &str,
    context: &'static str,
    field: &'static str,
) -> Result<RangeRef, BundleError> {
    let range = RangeRef::parse_a1(text).map_err(|error| {
        BundleError::invalid_field(context, field, format!("invalid range {text:?}: {error}"))
    })?;
    if range.to_string() != text {
        return Err(BundleError::invalid_field(
            context,
            field,
            format!("range {text:?} is not canonical ({range})"),
        ));
    }
    Ok(range)
}

fn formula_kind_from_dto(kind: &FormulaKindDto) -> Result<FormulaKind, BundleError> {
    match kind {
        FormulaKindDto::Normal => Ok(FormulaKind::Normal),
        FormulaKindDto::Shared {
            index,
            master,
            range,
        } => {
            let master = master
                .as_deref()
                .map(|text| parse_canonical_addr(text, "formula_kind", "master"))
                .transpose()?;
            let range = range
                .as_deref()
                .map(|text| parse_canonical_range(text, "formula_kind", "range"))
                .transpose()?;
            Ok(FormulaKind::shared(*index, master, range))
        }
        FormulaKindDto::Array { range } => {
            let range = range
                .as_deref()
                .map(|text| parse_canonical_range(text, "formula_kind", "range"))
                .transpose()?;
            Ok(FormulaKind::array(range))
        }
        FormulaKindDto::DataTable {
            range,
            two_dimensional,
            row_input,
        } => {
            let range = range
                .as_deref()
                .map(|text| parse_canonical_range(text, "formula_kind", "range"))
                .transpose()?;
            Ok(FormulaKind::data_table(range, *two_dimensional, *row_input))
        }
        FormulaKindDto::DynamicArray { range } => {
            let range = range
                .as_deref()
                .map(|text| parse_canonical_range(text, "formula_kind", "range"))
                .transpose()?;
            Ok(FormulaKind::dynamic_array(range))
        }
    }
}
