//! Explicit conversions between wire DTOs and core/graph domain types.

use std::collections::BTreeMap;

use teburu_core::address::{CellAddr, RangeRef, SheetName};
use teburu_core::date::DateSystem;
use teburu_core::diagnostic::{Diagnostic, DiagnosticCategory, DiagnosticLocation, Severity};
use teburu_core::document::{
    CellChange, CellOverlay, FidelityReport, OverlayKind, WorkbookCapabilities,
};
use teburu_core::ids::{EdgeId, NodeId, SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::{CompressionMethod, PackagePart, PartName, PartRole, ZipEntryMetadata};
use teburu_core::sheet::{
    Cell, CellContent, Formula, FormulaKind, Sheet, SheetData, SheetKind, SheetVisibility,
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

/// Encodes a finite `f64` into a JSON number, failing closed on non-finite input.
pub(crate) fn json_number(value: f64, context: &str) -> Result<JsonNumber, BundleError> {
    if !value.is_finite() {
        return Err(non_finite(context));
    }
    let normalized = if value == 0.0 { 0.0 } else { value };
    JsonNumber::from_f64(normalized).ok_or_else(|| non_finite(context))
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
    if addr.to_a1() != text {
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

pub(crate) fn formula_to_dto(formula: &Formula, context: &str) -> Result<FormulaDto, BundleError> {
    let cached = formula
        .cached_value()
        .map(|value| cell_value_to_dto(value, context))
        .transpose()?;
    Ok(FormulaDto {
        raw_text: formula.raw_text().to_owned(),
        kind: formula_kind_to_dto(formula.kind()),
        cached,
    })
}

pub(crate) fn formula_from_dto(dto: &FormulaDto, context: &str) -> Result<Formula, BundleError> {
    let kind = formula_kind_from_dto(&dto.kind)?;
    let cached = dto
        .cached
        .as_ref()
        .map(|value| cell_value_from_dto(value, context))
        .transpose()?;
    Ok(Formula::new(dto.raw_text.clone(), kind).with_cached(cached))
}

pub(crate) fn cell_state_to_dto(cell: &Cell, context: &str) -> Result<CellStateDto, BundleError> {
    let content = match cell.content() {
        CellContent::Value(value) => CellContentDto::Value {
            value: cell_value_to_dto(value, context)?,
        },
        CellContent::Formula(formula) => CellContentDto::Formula {
            formula: formula_to_dto(formula, context)?,
        },
    };
    Ok(CellStateDto {
        content,
        style_index: cell.style_index(),
        metadata_cm: cell.metadata_cm(),
        metadata_vm: cell.metadata_vm(),
    })
}

pub(crate) fn cell_state_from_dto(
    dto: &CellStateDto,
    context: &'static str,
) -> Result<Cell, BundleError> {
    let content = match &dto.content {
        CellContentDto::Value { value } => CellContent::Value(cell_value_from_dto(value, context)?),
        CellContentDto::Formula { formula } => {
            CellContent::Formula(Box::new(formula_from_dto(formula, context)?))
        }
    };
    let mut cell = Cell::new(content);
    if let Some(style_index) = dto.style_index {
        cell = cell.with_style_index(style_index);
    }
    if let Some(metadata_cm) = dto.metadata_cm {
        cell = cell.with_metadata_cm(metadata_cm);
    }
    if let Some(metadata_vm) = dto.metadata_vm {
        cell = cell.with_metadata_vm(metadata_vm);
    }
    if cell.is_blank_storage() {
        return Err(BundleError::InvalidWorkbook {
            reason: "a stored cell cannot be a blank value without style/metadata".to_owned(),
        });
    }
    Ok(cell)
}

fn parse_sheet_id(text: &str) -> Result<SheetId, BundleError> {
    SheetId::parse(text).map_err(|error| BundleError::InvalidId {
        kind: "sheet_id",
        value: text.to_owned(),
        reason: error.to_string(),
    })
}

/// Converts a core [`Workbook`] into its canonical DTO.
pub(crate) fn workbook_to_dto(workbook: &Workbook) -> Result<WorkbookDto, BundleError> {
    let sheets = workbook
        .sheets()
        .iter()
        .map(|sheet| {
            let cells = sheet
                .data()
                .iter_compact()
                .map(|(addr, cell)| {
                    Ok(SheetCellDto {
                        address: addr.to_a1(),
                        cell: cell_state_to_dto(&cell, "workbook.cell")?,
                    })
                })
                .collect::<Result<Vec<_>, BundleError>>()?;
            Ok(SheetDto {
                id: sheet.id().as_str().to_owned(),
                name: sheet.name().as_str().to_owned(),
                kind: sheet.kind().as_str().to_owned(),
                visibility: sheet.visibility().as_str().to_owned(),
                cells,
            })
        })
        .collect::<Result<Vec<_>, BundleError>>()?;

    let defined_names = workbook
        .defined_names()
        .iter()
        .map(|defined| {
            let (scope, scope_sheet_id) = match defined.scope() {
                DefinedNameScope::Workbook => ("workbook", None),
                DefinedNameScope::Sheet(sheet) => ("sheet", Some(sheet.as_str().to_owned())),
            };
            DefinedNameDto {
                name: defined.name().to_owned(),
                scope: scope.to_owned(),
                scope_sheet_id,
                hidden: defined.is_hidden(),
                builtin: defined.is_builtin(),
                refers_to: defined.refers_to().to_owned(),
                comment: defined.comment().map(str::to_owned),
            }
        })
        .collect::<Vec<_>>();

    let tables = workbook
        .tables()
        .iter()
        .map(|table| {
            let columns = table
                .columns()
                .iter()
                .map(|column| {
                    Ok(TableColumnDto {
                        id: column.id(),
                        name: column.name().to_owned(),
                        calculated_column_formula: column
                            .calculated_column_formula()
                            .map(|formula| formula_to_dto(formula, "table.column.formula"))
                            .transpose()?,
                        totals_row_function: column.totals_row_function().map(str::to_owned),
                        totals_row_label: column.totals_row_label().map(str::to_owned),
                    })
                })
                .collect::<Result<Vec<_>, BundleError>>()?;
            Ok(TableDto {
                id: table.id(),
                name: table.name().to_owned(),
                sheet_id: table.sheet().as_str().to_owned(),
                reference: table.reference().to_string(),
                header_row_count: table.header_row_count(),
                totals_row_count: table.totals_row_count(),
                columns,
            })
        })
        .collect::<Result<Vec<_>, BundleError>>()?;

    let external_links = workbook
        .external_links()
        .iter()
        .map(|link| ExternalLinkDto {
            index: link.index(),
            target: link.book().target().to_owned(),
            relationship_id: link.book().relationship_id().map(str::to_owned),
            target_mode: link
                .book()
                .target_mode()
                .map(|mode| mode.as_str().to_owned()),
            sheet_names: link.book().sheet_names().to_vec(),
        })
        .collect();

    let settings = workbook.calc_settings();
    if !settings.iterate_delta().is_finite() {
        return Err(non_finite("workbook.calc_settings.iterate_delta"));
    }
    let calc_settings = CalcSettingsDto {
        mode: settings.mode().as_str().to_owned(),
        iterate: settings.iterate(),
        iterate_count: settings.iterate_count(),
        iterate_delta: if settings.iterate_delta() == 0.0 {
            0.0
        } else {
            settings.iterate_delta()
        },
        full_calc_on_load: settings.full_calc_on_load(),
        date_system: match settings.date_system() {
            DateSystem::Date1900 => "1900".to_owned(),
            DateSystem::Date1904 => "1904".to_owned(),
        },
    };

    Ok(WorkbookDto {
        id: workbook.id().as_str().to_owned(),
        metadata: WorkbookMetadataDto {
            title: workbook.metadata().title.clone(),
            creator: workbook.metadata().creator.clone(),
        },
        calc_settings,
        sheets,
        defined_names,
        tables,
        external_links,
    })
}

/// Converts a canonical workbook DTO into a validated core [`Workbook`].
pub(crate) fn workbook_from_dto(dto: &WorkbookDto) -> Result<Workbook, BundleError> {
    let id = WorkbookId::parse(&dto.id).map_err(|error| BundleError::InvalidId {
        kind: "workbook_id",
        value: dto.id.clone(),
        reason: error.to_string(),
    })?;
    let mut metadata = WorkbookMetadata::new();
    metadata.title = dto.metadata.title.clone();
    metadata.creator = dto.metadata.creator.clone();

    let mode = match dto.calc_settings.mode.as_str() {
        "automatic" => CalcMode::Automatic,
        "manual" => CalcMode::Manual,
        "automatic_except_tables" => CalcMode::AutomaticExceptTables,
        other => {
            return Err(BundleError::invalid_field(
                "calc_settings",
                "mode",
                format!("unknown calc mode {other:?}"),
            ));
        }
    };
    if !dto.calc_settings.iterate_delta.is_finite() {
        return Err(non_finite("calc_settings.iterate_delta"));
    }
    let date_system = match dto.calc_settings.date_system.as_str() {
        "1900" => DateSystem::Date1900,
        "1904" => DateSystem::Date1904,
        other => {
            return Err(BundleError::invalid_field(
                "calc_settings",
                "date_system",
                format!("unknown date system {other:?}"),
            ));
        }
    };
    let calc_settings = CalcSettings::new()
        .with_mode(mode)
        .with_iterate(dto.calc_settings.iterate)
        .with_iterate_count(dto.calc_settings.iterate_count)
        .with_iterate_delta(dto.calc_settings.iterate_delta)
        .with_full_calc_on_load(dto.calc_settings.full_calc_on_load)
        .with_date_system(date_system);

    let mut workbook = Workbook::new(id)
        .with_metadata(metadata)
        .with_calc_settings(calc_settings);

    for sheet_dto in &dto.sheets {
        let sheet_id = parse_sheet_id(&sheet_dto.id)?;
        let name = SheetName::new(sheet_dto.name.clone()).map_err(|error| {
            BundleError::invalid_field("sheet", "name", format!("invalid sheet name: {error}"))
        })?;
        let kind = match sheet_dto.kind.as_str() {
            "worksheet" => SheetKind::Worksheet,
            "chart_sheet" => SheetKind::ChartSheet,
            "dialog_sheet" => SheetKind::DialogSheet,
            "macro_sheet" => SheetKind::MacroSheet,
            other => {
                return Err(BundleError::invalid_field(
                    "sheet",
                    "kind",
                    format!("unknown sheet kind {other:?}"),
                ));
            }
        };
        let visibility = match sheet_dto.visibility.as_str() {
            "visible" => SheetVisibility::Visible,
            "hidden" => SheetVisibility::Hidden,
            "very_hidden" => SheetVisibility::VeryHidden,
            other => {
                return Err(BundleError::invalid_field(
                    "sheet",
                    "visibility",
                    format!("unknown sheet visibility {other:?}"),
                ));
            }
        };
        let mut data = SheetData::new();
        let mut previous_addr: Option<CellAddr> = None;
        for cell_dto in &sheet_dto.cells {
            let addr = parse_canonical_addr(&cell_dto.address, "sheet.cell", "address")?;
            if let Some(previous) = previous_addr
                && previous >= addr
            {
                return Err(BundleError::invalid_field(
                    "sheet",
                    "cells",
                    format!(
                        "cells must be in strictly ascending row-major address order (at {})",
                        cell_dto.address
                    ),
                ));
            }
            previous_addr = Some(addr);
            let cell = cell_state_from_dto(&cell_dto.cell, "sheet.cell")?;
            let _ = data.insert(addr, cell);
        }
        let sheet = Sheet::new(sheet_id, name, kind)
            .with_visibility(visibility)
            .with_data(data);
        workbook.add_sheet(sheet)?;
    }

    for defined_dto in &dto.defined_names {
        let scope = match defined_dto.scope.as_str() {
            "workbook" => {
                if defined_dto.scope_sheet_id.is_some() {
                    return Err(BundleError::invalid_field(
                        "defined_name",
                        "scope_sheet_id",
                        "workbook-scoped defined name cannot carry scope_sheet_id",
                    ));
                }
                DefinedNameScope::Workbook
            }
            "sheet" => {
                let Some(sheet_text) = defined_dto.scope_sheet_id.as_deref() else {
                    return Err(BundleError::invalid_field(
                        "defined_name",
                        "scope_sheet_id",
                        "sheet-scoped defined name requires scope_sheet_id",
                    ));
                };
                DefinedNameScope::Sheet(parse_sheet_id(sheet_text)?)
            }
            other => {
                return Err(BundleError::invalid_field(
                    "defined_name",
                    "scope",
                    format!("unknown defined-name scope {other:?}"),
                ));
            }
        };
        let mut defined = DefinedName::new(
            defined_dto.name.clone(),
            scope,
            defined_dto.refers_to.clone(),
        )?;
        if defined_dto.hidden {
            defined = defined.with_hidden(true);
        }
        if defined_dto.builtin {
            defined = defined.with_builtin(true);
        }
        if let Some(comment) = &defined_dto.comment {
            defined = defined.with_comment(comment.clone());
        }
        workbook.add_defined_name(defined)?;
    }

    for table_dto in &dto.tables {
        let sheet_id = parse_sheet_id(&table_dto.sheet_id)?;
        let reference = parse_canonical_range(&table_dto.reference, "table", "reference")?;
        if !matches!(reference, RangeRef::Cells { .. }) {
            return Err(BundleError::invalid_field(
                "table",
                "reference",
                "table reference must be a cell rectangle",
            ));
        }
        let columns = table_dto
            .columns
            .iter()
            .map(|column| {
                let mut col = TableColumn::new(column.id, column.name.clone())?;
                if let Some(formula) = &column.calculated_column_formula {
                    col = col.with_calculated_column_formula(formula_from_dto(
                        formula,
                        "table.column.formula",
                    )?);
                }
                if let Some(function) = &column.totals_row_function {
                    col = col.with_totals_row_function(function.clone());
                }
                if let Some(label) = &column.totals_row_label {
                    col = col.with_totals_row_label(label.clone());
                }
                Ok(col)
            })
            .collect::<Result<Vec<_>, BundleError>>()?;
        let table = Table::new(
            table_dto.id,
            table_dto.name.clone(),
            sheet_id,
            reference,
            columns,
        )?
        .with_header_row_count(table_dto.header_row_count)
        .with_totals_row_count(table_dto.totals_row_count);
        workbook.add_table(table)?;
    }

    for link_dto in &dto.external_links {
        let mut book = ExternalBookRef::new(link_dto.target.clone())?;
        if let Some(relationship_id) = &link_dto.relationship_id {
            book = book.with_relationship_id(relationship_id.clone());
        }
        if let Some(mode) = &link_dto.target_mode {
            let mode = match mode.as_str() {
                "internal" => ExternalTargetMode::Internal,
                "external" => ExternalTargetMode::External,
                other => {
                    return Err(BundleError::invalid_field(
                        "external_link",
                        "target_mode",
                        format!("unknown external target mode {other:?}"),
                    ));
                }
            };
            book = book.with_target_mode(mode);
        }
        if !link_dto.sheet_names.is_empty() {
            book = book.with_sheet_names(link_dto.sheet_names.clone());
        }
        workbook.add_external_link(ExternalLink::new(link_dto.index, book)?)?;
    }

    workbook.validate()?;
    Ok(workbook)
}

/// Encodes a graph property value into canonical JSON.
pub(crate) fn graph_value_to_json(
    value: &GraphValue,
    property: &str,
) -> Result<JsonValue, BundleError> {
    match value {
        GraphValue::Null => Ok(JsonValue::Null),
        GraphValue::Bool(flag) => Ok(JsonValue::Bool(*flag)),
        GraphValue::Int(number) => Ok(JsonValue::Number(JsonNumber::from(*number))),
        GraphValue::Number(number) => Ok(JsonValue::Number(json_number(
            *number,
            &format!("graph property {property:?}"),
        )?)),
        GraphValue::String(text) => Ok(JsonValue::String(text.clone())),
        GraphValue::Array(items) => Ok(JsonValue::Array(
            items
                .iter()
                .map(|item| graph_value_to_json(item, property))
                .collect::<Result<Vec<_>, BundleError>>()?,
        )),
        GraphValue::Map(entries) => {
            let mut map = JsonMap::new();
            for (key, item) in entries {
                map.insert(key.clone(), graph_value_to_json(item, property)?);
            }
            Ok(JsonValue::Object(map))
        }
    }
}

/// Decodes canonical JSON into a typed graph property value.
pub(crate) fn graph_value_from_json(
    value: &JsonValue,
    property: &str,
) -> Result<GraphValue, BundleError> {
    match value {
        JsonValue::Null => Ok(GraphValue::Null),
        JsonValue::Bool(flag) => Ok(GraphValue::Bool(*flag)),
        JsonValue::Number(number) => {
            if number.is_i64()
                && let Some(value) = number.as_i64()
            {
                return Ok(GraphValue::Int(value));
            }
            if number.is_u64()
                && let Some(value) = number.as_u64()
            {
                let value = i64::try_from(value).map_err(|_| BundleError::InvalidGraphValue {
                    property: property.to_owned(),
                    reason: "unsigned integer exceeds signed 64-bit range".to_owned(),
                })?;
                return Ok(GraphValue::Int(value));
            }
            if number.is_f64()
                && let Some(value) = number.as_f64()
            {
                if !value.is_finite() {
                    return Err(non_finite(format!("graph property {property:?}")));
                }
                return Ok(GraphValue::Number(if value == 0.0 { 0.0 } else { value }));
            }
            Err(BundleError::InvalidGraphValue {
                property: property.to_owned(),
                reason: "JSON number is not representable as i64 or finite f64".to_owned(),
            })
        }
        JsonValue::String(text) => Ok(GraphValue::String(text.clone())),
        JsonValue::Array(items) => Ok(GraphValue::Array(
            items
                .iter()
                .map(|item| graph_value_from_json(item, property))
                .collect::<Result<Vec<_>, BundleError>>()?,
        )),
        JsonValue::Object(entries) => {
            let mut map = BTreeMap::new();
            for (key, item) in entries {
                map.insert(key.clone(), graph_value_from_json(item, property)?);
            }
            Ok(GraphValue::Map(map))
        }
    }
}

/// Converts a graph node kind into its stable schema tag.
pub(crate) fn node_kind_tag(kind: NodeKind) -> &'static str {
    kind.as_str()
}

/// Parses a graph node-kind schema tag.
pub(crate) fn node_kind_from_tag(tag: &str) -> Result<NodeKind, BundleError> {
    match tag {
        "workbook" => Ok(NodeKind::Workbook),
        "sheet" => Ok(NodeKind::Sheet),
        "cell" => Ok(NodeKind::Cell),
        "range" => Ok(NodeKind::Range),
        "defined_name" => Ok(NodeKind::DefinedName),
        "table" => Ok(NodeKind::Table),
        "table_column" => Ok(NodeKind::TableColumn),
        "external_workbook" => Ok(NodeKind::ExternalWorkbook),
        other => Err(BundleError::invalid_field(
            "node",
            "kind",
            format!("unknown node kind {other:?}"),
        )),
    }
}

/// Converts a graph edge kind into its stable schema tag.
pub(crate) fn edge_kind_tag(kind: EdgeKind) -> &'static str {
    kind.as_str()
}

/// Parses a graph edge-kind schema tag.
pub(crate) fn edge_kind_from_tag(tag: &str) -> Result<EdgeKind, BundleError> {
    match tag {
        "contains" => Ok(EdgeKind::Contains),
        "references" => Ok(EdgeKind::References),
        "defines" => Ok(EdgeKind::Defines),
        "table_region" => Ok(EdgeKind::TableRegion),
        "column_region" => Ok(EdgeKind::ColumnRegion),
        "structured_table" => Ok(EdgeKind::StructuredTable),
        "external" => Ok(EdgeKind::External),
        "spill" => Ok(EdgeKind::Spill),
        other => Err(BundleError::invalid_field(
            "edge",
            "kind",
            format!("unknown edge kind {other:?}"),
        )),
    }
}

/// Converts a domain graph node into its wire record.
pub(crate) fn node_to_dto(node: &Node) -> Result<super::dto::NodeRecordDto, BundleError> {
    let mut properties = BTreeMap::new();
    for (key, value) in &node.properties {
        properties.insert(key.clone(), graph_value_to_json(value, key)?);
    }
    Ok(super::dto::NodeRecordDto {
        id: node.id.as_str().to_owned(),
        kind: node_kind_tag(node.kind).to_owned(),
        label: node.label.clone(),
        properties,
    })
}

/// Converts a wire node record into a domain graph node.
pub(crate) fn node_from_dto(dto: &super::dto::NodeRecordDto) -> Result<Node, BundleError> {
    let id = NodeId::parse(&dto.id).map_err(|error| BundleError::InvalidId {
        kind: "node_id",
        value: dto.id.clone(),
        reason: error.to_string(),
    })?;
    let kind = node_kind_from_tag(&dto.kind)?;
    let mut properties = BTreeMap::new();
    for (key, value) in &dto.properties {
        properties.insert(key.clone(), graph_value_from_json(value, key)?);
    }
    Ok(Node::new(id, kind, dto.label.clone(), properties))
}

/// Converts a domain graph edge into its wire record.
pub(crate) fn edge_to_dto(edge: &Edge) -> Result<super::dto::EdgeRecordDto, BundleError> {
    let mut properties = BTreeMap::new();
    for (key, value) in &edge.properties {
        properties.insert(key.clone(), graph_value_to_json(value, key)?);
    }
    Ok(super::dto::EdgeRecordDto {
        id: edge.id.as_str().to_owned(),
        from: edge.from.as_str().to_owned(),
        to: edge.to.as_str().to_owned(),
        kind: edge_kind_tag(edge.kind).to_owned(),
        ordinal: edge.ordinal,
        properties,
    })
}

/// Converts a wire edge record into a domain graph edge.
pub(crate) fn edge_from_dto(dto: &super::dto::EdgeRecordDto) -> Result<Edge, BundleError> {
    let id = EdgeId::parse(&dto.id).map_err(|error| BundleError::InvalidId {
        kind: "edge_id",
        value: dto.id.clone(),
        reason: error.to_string(),
    })?;
    let from = NodeId::parse(&dto.from).map_err(|error| BundleError::InvalidId {
        kind: "node_id",
        value: dto.from.clone(),
        reason: error.to_string(),
    })?;
    let to = NodeId::parse(&dto.to).map_err(|error| BundleError::InvalidId {
        kind: "node_id",
        value: dto.to.clone(),
        reason: error.to_string(),
    })?;
    let kind = edge_kind_from_tag(&dto.kind)?;
    let mut properties = BTreeMap::new();
    for (key, value) in &dto.properties {
        properties.insert(key.clone(), graph_value_from_json(value, key)?);
    }
    Ok(Edge::new(id, from, to, kind, dto.ordinal, properties))
}

/// Converts role enum into its stable wire string.
pub(crate) fn part_role_to_wire(role: &PartRole) -> String {
    match role {
        PartRole::ContentTypes
        | PartRole::Relationships
        | PartRole::Workbook
        | PartRole::Worksheet
        | PartRole::SharedStrings
        | PartRole::Styles
        | PartRole::Theme
        | PartRole::Table
        | PartRole::VbaProject
        | PartRole::CalcChain
        | PartRole::Metadata
        | PartRole::Drawing
        | PartRole::Chart
        | PartRole::CustomXml => role.as_str().to_owned(),
        PartRole::Other(name) => format!("other:{name}"),
    }
}

/// Parses a wire role string into a [`PartRole`].
pub(crate) fn part_role_from_wire(role: &str) -> Result<PartRole, BundleError> {
    if let Some(other) = role.strip_prefix("other:") {
        return Ok(PartRole::Other(other.to_owned()));
    }
    match role {
        "content_types" => Ok(PartRole::ContentTypes),
        "relationships" => Ok(PartRole::Relationships),
        "workbook" => Ok(PartRole::Workbook),
        "worksheet" => Ok(PartRole::Worksheet),
        "shared_strings" => Ok(PartRole::SharedStrings),
        "styles" => Ok(PartRole::Styles),
        "theme" => Ok(PartRole::Theme),
        "table" => Ok(PartRole::Table),
        "vba_project" => Ok(PartRole::VbaProject),
        "calc_chain" => Ok(PartRole::CalcChain),
        "metadata" => Ok(PartRole::Metadata),
        "drawing" => Ok(PartRole::Drawing),
        "chart" => Ok(PartRole::Chart),
        "custom_xml" => Ok(PartRole::CustomXml),
        other => Err(BundleError::invalid_field(
            "package_entry",
            "role",
            format!("unknown part role {other:?}"),
        )),
    }
}

/// Converts core ZIP entry metadata into its DTO.
pub(crate) fn zip_metadata_to_dto(metadata: &ZipEntryMetadata) -> ZipEntryMetadataDto {
    ZipEntryMetadataDto {
        crc32: metadata.crc32,
        compressed_size: metadata.compressed_size,
        uncompressed_size: metadata.uncompressed_size,
        compression_method: metadata.compression_method.to_u16(),
        dos_time: metadata.dos_time,
        dos_date: metadata.dos_date,
        flags: metadata.flags,
        comment_base64: metadata.comment.as_deref().map(encode),
        extra_base64: metadata.extra.as_deref().map(encode),
    }
}

/// Converts a ZIP metadata DTO into core metadata, decoding optional raw bytes.
pub(crate) fn zip_metadata_from_dto(
    dto: &ZipEntryMetadataDto,
    limits: &Base64Limits,
    context: &str,
) -> Result<ZipEntryMetadata, BundleError> {
    let comment = dto
        .comment_base64
        .as_deref()
        .map(|text| {
            decode_with_limits(text, limits).map_err(|source| BundleError::Base64 {
                context: format!("{context}.comment_base64"),
                source,
            })
        })
        .transpose()?;
    let extra = dto
        .extra_base64
        .as_deref()
        .map(|text| {
            decode_with_limits(text, limits).map_err(|source| BundleError::Base64 {
                context: format!("{context}.extra_base64"),
                source,
            })
        })
        .transpose()?;
    Ok(ZipEntryMetadata {
        crc32: dto.crc32,
        compressed_size: dto.compressed_size,
        uncompressed_size: dto.uncompressed_size,
        compression_method: CompressionMethod::from_u16(dto.compression_method),
        dos_time: dto.dos_time,
        dos_date: dto.dos_date,
        flags: dto.flags,
        comment,
        extra,
    })
}

/// Converts a package entry DTO and payload into a [`PackagePart`].
pub(crate) fn package_part_from_dto(
    entry: &super::dto::PackageEntryDto,
    payload: Vec<u8>,
    limits: &Base64Limits,
) -> Result<PackagePart, BundleError> {
    let name = PartName::new(&entry.name).map_err(|error| BundleError::InvalidPartName {
        name: entry.name.clone(),
        reason: error.to_string(),
    })?;
    if name.as_str() != entry.name {
        return Err(BundleError::InvalidPartName {
            name: entry.name.clone(),
            reason: "part name must be stored in canonical package-relative form".to_owned(),
        });
    }
    let role = entry.role.as_deref().map(part_role_from_wire).transpose()?;
    let metadata = zip_metadata_from_dto(&entry.metadata, limits, &entry.name)?;
    let mut part = PackagePart::new(name, payload).with_metadata(metadata);
    if let Some(content_type) = &entry.content_type {
        part = part.with_content_type(content_type.clone());
    }
    if let Some(role) = role {
        part = part.with_role(role);
    }
    if entry.dirty {
        part.mark_dirty();
    }
    Ok(part)
}

/// Converts core capability flags into their DTO.
pub(crate) fn capabilities_to_dto(capabilities: &WorkbookCapabilities) -> WorkbookCapabilitiesDto {
    WorkbookCapabilitiesDto {
        has_vba_project: capabilities.has_vba_project,
        has_external_links: capabilities.has_external_links,
        has_tables: capabilities.has_tables,
        has_defined_names: capabilities.has_defined_names,
        has_shared_formulas: capabilities.has_shared_formulas,
        has_array_formulas: capabilities.has_array_formulas,
        has_dynamic_array_formulas: capabilities.has_dynamic_array_formulas,
        has_data_table_formulas: capabilities.has_data_table_formulas,
        has_non_worksheet_sheets: capabilities.has_non_worksheet_sheets,
        has_hidden_sheets: capabilities.has_hidden_sheets,
    }
}

/// Converts a capabilities DTO into core flags.
pub(crate) fn capabilities_from_dto(dto: &WorkbookCapabilitiesDto) -> WorkbookCapabilities {
    WorkbookCapabilities {
        has_vba_project: dto.has_vba_project,
        has_external_links: dto.has_external_links,
        has_tables: dto.has_tables,
        has_defined_names: dto.has_defined_names,
        has_shared_formulas: dto.has_shared_formulas,
        has_array_formulas: dto.has_array_formulas,
        has_dynamic_array_formulas: dto.has_dynamic_array_formulas,
        has_data_table_formulas: dto.has_data_table_formulas,
        has_non_worksheet_sheets: dto.has_non_worksheet_sheets,
        has_hidden_sheets: dto.has_hidden_sheets,
    }
}

/// Converts a core fidelity report into its DTO.
pub(crate) fn fidelity_to_dto(fidelity: &FidelityReport) -> FidelityReportDto {
    FidelityReportDto {
        opaque_features: fidelity.opaque_features().to_vec(),
        edit_blockers: fidelity.edit_blockers().to_vec(),
        notes: fidelity.notes().to_vec(),
    }
}

/// Converts a fidelity DTO into a core report.
pub(crate) fn fidelity_from_dto(dto: &FidelityReportDto) -> Result<FidelityReport, BundleError> {
    let mut seen_features = std::collections::BTreeSet::new();
    for feature in &dto.opaque_features {
        if !seen_features.insert(feature) {
            return Err(BundleError::invalid_field(
                "fidelity",
                "opaque_features",
                format!("duplicate opaque feature {feature:?}"),
            ));
        }
    }
    let mut seen_blockers = std::collections::BTreeSet::new();
    for blocker in &dto.edit_blockers {
        if !seen_blockers.insert(blocker) {
            return Err(BundleError::invalid_field(
                "fidelity",
                "edit_blockers",
                format!("duplicate edit blocker {blocker:?}"),
            ));
        }
    }
    let mut report = FidelityReport::new();
    for feature in &dto.opaque_features {
        report.add_opaque_feature(feature.clone());
    }
    for blocker in &dto.edit_blockers {
        report.add_edit_blocker(blocker.clone());
    }
    for note in &dto.notes {
        report.add_note(note.clone());
    }
    Ok(report)
}

fn severity_to_wire(severity: Severity) -> &'static str {
    severity.as_str()
}

fn severity_from_wire(text: &str) -> Result<Severity, BundleError> {
    match text {
        "error" => Ok(Severity::Error),
        "warning" => Ok(Severity::Warning),
        "info" => Ok(Severity::Info),
        other => Err(BundleError::invalid_field(
            "diagnostic",
            "severity",
            format!("unknown severity {other:?}"),
        )),
    }
}

fn category_from_wire(text: &str) -> Result<DiagnosticCategory, BundleError> {
    match text {
        "binding" => Ok(DiagnosticCategory::Binding),
        "formula" => Ok(DiagnosticCategory::Formula),
        "graph" => Ok(DiagnosticCategory::Graph),
        "calculation" => Ok(DiagnosticCategory::Calculation),
        "runtime" => Ok(DiagnosticCategory::Runtime),
        "capability" => Ok(DiagnosticCategory::Capability),
        "vba" => Ok(DiagnosticCategory::Vba),
        "limit" => Ok(DiagnosticCategory::Limit),
        "io" => Ok(DiagnosticCategory::Io),
        "format" => Ok(DiagnosticCategory::Format),
        "validation" => Ok(DiagnosticCategory::Validation),
        "configuration" => Ok(DiagnosticCategory::Configuration),
        "other" => Ok(DiagnosticCategory::Other),
        other => Err(BundleError::invalid_field(
            "diagnostic",
            "category",
            format!("unknown category {other:?}"),
        )),
    }
}

fn location_to_dto(location: &DiagnosticLocation) -> Result<DiagnosticLocationDto, BundleError> {
    match location {
        DiagnosticLocation::Part { part, offset } => Ok(DiagnosticLocationDto::Part {
            part: part.clone(),
            offset: *offset,
        }),
        DiagnosticLocation::Sheet { sheet } => Ok(DiagnosticLocationDto::Sheet {
            sheet: sheet.clone(),
        }),
        DiagnosticLocation::Cell { sheet, cell } => Ok(DiagnosticLocationDto::Cell {
            sheet: sheet.clone(),
            cell: cell.to_a1(),
        }),
        DiagnosticLocation::Range { sheet, range } => Ok(DiagnosticLocationDto::Range {
            sheet: sheet.clone(),
            range: range.to_string(),
        }),
        DiagnosticLocation::FormulaSpan {
            sheet,
            cell,
            start,
            end,
        } => Ok(DiagnosticLocationDto::FormulaSpan {
            sheet: sheet.clone(),
            cell: cell.map(CellAddr::to_a1),
            start: *start,
            end: *end,
        }),
        DiagnosticLocation::Input { name } => {
            Ok(DiagnosticLocationDto::Input { name: name.clone() })
        }
        DiagnosticLocation::Capability { name } => {
            Ok(DiagnosticLocationDto::Capability { name: name.clone() })
        }
        DiagnosticLocation::Vba {
            module,
            procedure,
            line,
        } => Ok(DiagnosticLocationDto::Vba {
            module: module.clone(),
            procedure: procedure.clone(),
            line: *line,
        }),
    }
}

fn location_from_dto(location: &DiagnosticLocationDto) -> Result<DiagnosticLocation, BundleError> {
    match location {
        DiagnosticLocationDto::Part { part, offset } => Ok(DiagnosticLocation::Part {
            part: part.clone(),
            offset: *offset,
        }),
        DiagnosticLocationDto::Sheet { sheet } => Ok(DiagnosticLocation::Sheet {
            sheet: sheet.clone(),
        }),
        DiagnosticLocationDto::Cell { sheet, cell } => Ok(DiagnosticLocation::Cell {
            sheet: sheet.clone(),
            cell: parse_canonical_addr(cell, "diagnostic.location", "cell")?,
        }),
        DiagnosticLocationDto::Range { sheet, range } => Ok(DiagnosticLocation::Range {
            sheet: sheet.clone(),
            range: parse_canonical_range(range, "diagnostic.location", "range")?,
        }),
        DiagnosticLocationDto::FormulaSpan {
            sheet,
            cell,
            start,
            end,
        } => Ok(DiagnosticLocation::FormulaSpan {
            sheet: sheet.clone(),
            cell: cell
                .as_deref()
                .map(|text| parse_canonical_addr(text, "diagnostic.location", "cell"))
                .transpose()?,
            start: *start,
            end: *end,
        }),
        DiagnosticLocationDto::Input { name } => {
            Ok(DiagnosticLocation::Input { name: name.clone() })
        }
        DiagnosticLocationDto::Capability { name } => {
            Ok(DiagnosticLocation::Capability { name: name.clone() })
        }
        DiagnosticLocationDto::Vba {
            module,
            procedure,
            line,
        } => Ok(DiagnosticLocation::Vba {
            module: module.clone(),
            procedure: procedure.clone(),
            line: *line,
        }),
    }
}

/// Converts a core diagnostic into its wire DTO.
pub(crate) fn diagnostic_to_dto(diagnostic: &Diagnostic) -> Result<DiagnosticDto, BundleError> {
    let related = diagnostic
        .related
        .iter()
        .map(location_to_dto)
        .collect::<Result<Vec<_>, BundleError>>()?;
    Ok(DiagnosticDto {
        code: diagnostic.code.clone(),
        severity: severity_to_wire(diagnostic.severity).to_owned(),
        category: diagnostic.category.as_str().to_owned(),
        message: diagnostic.message.clone(),
        primary: location_to_dto(&diagnostic.primary)?,
        related,
        notes: diagnostic.notes.clone(),
    })
}

/// Converts a diagnostic DTO into a core diagnostic.
pub(crate) fn diagnostic_from_dto(dto: &DiagnosticDto) -> Result<Diagnostic, BundleError> {
    let severity = severity_from_wire(&dto.severity)?;
    let category = category_from_wire(&dto.category)?;
    let primary = location_from_dto(&dto.primary)?;
    let related = dto
        .related
        .iter()
        .map(location_from_dto)
        .collect::<Result<Vec<_>, BundleError>>()?;
    Ok(Diagnostic::new(
        dto.code.clone(),
        severity,
        category,
        dto.message.clone(),
        primary,
    )
    .with_related_locations(related)
    .with_notes(dto.notes.clone()))
}

/// Converts core limits into their DTO.
pub(crate) fn limits_to_dto(limits: &Limits) -> LimitsDto {
    LimitsDto {
        max_archive_bytes: limits.max_archive_bytes,
        max_archive_entries: limits.max_archive_entries,
        max_entry_bytes: limits.max_entry_bytes,
        max_uncompressed_bytes: limits.max_uncompressed_bytes,
        max_xml_depth: limits.max_xml_depth,
        max_cells: limits.max_cells,
        max_formula_depth: limits.max_formula_depth,
        max_formula_ast_nodes: limits.max_formula_ast_nodes,
        max_array_cells: limits.max_array_cells,
        max_eval_steps: limits.max_eval_steps,
        max_vba_steps: limits.max_vba_steps,
        max_inputs: limits.max_inputs,
        max_input_bytes: limits.max_input_bytes,
        max_network_requests: limits.max_network_requests,
        max_network_request_bytes: limits.max_network_request_bytes,
        max_network_response_bytes: limits.max_network_response_bytes,
        max_file_bytes: limits.max_file_bytes,
        max_vfs_total_bytes: limits.max_vfs_total_bytes,
        max_export_bytes: limits.max_export_bytes,
    }
}

/// Converts and validates a limits DTO into core [`Limits`].
pub(crate) fn limits_from_dto(dto: &LimitsDto) -> Result<Limits, BundleError> {
    let limits = Limits {
        max_archive_bytes: dto.max_archive_bytes,
        max_archive_entries: dto.max_archive_entries,
        max_entry_bytes: dto.max_entry_bytes,
        max_uncompressed_bytes: dto.max_uncompressed_bytes,
        max_xml_depth: dto.max_xml_depth,
        max_cells: dto.max_cells,
        max_formula_depth: dto.max_formula_depth,
        max_formula_ast_nodes: dto.max_formula_ast_nodes,
        max_array_cells: dto.max_array_cells,
        max_eval_steps: dto.max_eval_steps,
        max_vba_steps: dto.max_vba_steps,
        max_inputs: dto.max_inputs,
        max_input_bytes: dto.max_input_bytes,
        max_network_requests: dto.max_network_requests,
        max_network_request_bytes: dto.max_network_request_bytes,
        max_network_response_bytes: dto.max_network_response_bytes,
        max_file_bytes: dto.max_file_bytes,
        max_vfs_total_bytes: dto.max_vfs_total_bytes,
        max_export_bytes: dto.max_export_bytes,
    };
    limits
        .validate()
        .map_err(
            |teburu_core::limits::LimitError::Zero { field }| BundleError::InvalidLimit { field },
        )?;
    Ok(limits)
}

/// Converts a cell change into its DTO.
pub(crate) fn change_to_dto(
    change: &CellChange,
    context: &str,
) -> Result<CellChangeDto, BundleError> {
    let baseline = change
        .baseline()
        .map(|cell| cell_state_to_dto(cell, context))
        .transpose()?;
    let current = change
        .current()
        .map(|cell| cell_state_to_dto(cell, context))
        .transpose()?;
    Ok(CellChangeDto {
        sheet_id: change.sheet().as_str().to_owned(),
        address: change.addr().to_a1(),
        baseline,
        current,
    })
}

/// Converts a cell-change DTO into its validated core components.
pub(crate) fn change_from_dto(
    dto: &CellChangeDto,
) -> Result<(SheetId, CellAddr, Option<Cell>, Option<Cell>), BundleError> {
    let sheet = parse_sheet_id(&dto.sheet_id)?;
    let addr = parse_canonical_addr(&dto.address, "change", "address")?;
    let baseline = dto
        .baseline
        .as_ref()
        .map(|cell| cell_state_from_dto(cell, "change.baseline"))
        .transpose()?;
    let current = dto
        .current
        .as_ref()
        .map(|cell| cell_state_from_dto(cell, "change.current"))
        .transpose()?;
    if baseline == current {
        return Err(BundleError::InvalidDocument {
            reason: format!(
                "change on sheet {} cell {} equals its baseline",
                dto.sheet_id, dto.address
            ),
        });
    }
    Ok((sheet, addr, baseline, current))
}

/// Converts a document overlay into its DTO.
pub(crate) fn overlay_to_dto(overlay: &CellOverlay) -> Result<OverlayDto, BundleError> {
    Ok(OverlayDto {
        sheet_id: overlay.sheet().as_str().to_owned(),
        address: overlay.addr().to_a1(),
        kind: overlay.kind().as_str().to_owned(),
        value: cell_value_to_dto(overlay.value(), "overlay.value")?,
    })
}

/// Converts an overlay DTO into its validated core components.
pub(crate) fn overlay_from_dto(
    dto: &OverlayDto,
) -> Result<(SheetId, CellAddr, CellValue, OverlayKind), BundleError> {
    let sheet = parse_sheet_id(&dto.sheet_id)?;
    let addr = parse_canonical_addr(&dto.address, "overlay", "address")?;
    let kind = match dto.kind.as_str() {
        "runtime_input" => OverlayKind::RuntimeInput,
        "calculation_result" => OverlayKind::CalculationResult,
        other => {
            return Err(BundleError::invalid_field(
                "overlay",
                "kind",
                format!("unknown overlay kind {other:?}"),
            ));
        }
    };
    let value = cell_value_from_dto(&dto.value, "overlay.value")?;
    Ok((sheet, addr, value, kind))
}

// ---------------------------------------------------------------------------
// Computation/provenance state (M7-02)
// ---------------------------------------------------------------------------

fn scalar_from_cell_value(value: CellValue) -> ScalarComputationValue {
    match value {
        CellValue::Empty => ScalarComputationValue::Empty,
        CellValue::Number(number) => ScalarComputationValue::Number(number),
        CellValue::Text(text) => ScalarComputationValue::Text(text),
        CellValue::Bool(flag) => ScalarComputationValue::Bool(flag),
        CellValue::Error(error) => ScalarComputationValue::Error(error),
    }
}

fn scalar_to_cell_value(value: &ScalarComputationValue) -> CellValue {
    match value {
        ScalarComputationValue::Empty => CellValue::Empty,
        ScalarComputationValue::Number(number) => CellValue::Number(*number),
        ScalarComputationValue::Text(text) => CellValue::Text(text.clone()),
        ScalarComputationValue::Bool(flag) => CellValue::Bool(*flag),
        ScalarComputationValue::Error(error) => CellValue::Error(*error),
    }
}

fn scalar_to_dto(
    value: &ScalarComputationValue,
    context: &str,
) -> Result<super::dto::CellValueDto, BundleError> {
    cell_value_to_dto(&scalar_to_cell_value(value), context)
}

fn scalar_from_dto(
    dto: &super::dto::CellValueDto,
    context: &str,
) -> Result<ScalarComputationValue, BundleError> {
    Ok(scalar_from_cell_value(cell_value_from_dto(dto, context)?))
}

/// Converts a domain computation overlay into its versioned DTO.
pub(crate) fn computation_to_dto(
    overlay: &GraphComputationOverlay,
) -> Result<super::dto::ComputationStateDto, BundleError> {
    let mut cells = Vec::with_capacity(overlay.cells.len());
    for ((sheet_id, address), state) in &overlay.cells {
        let computed_value = state
            .computed_value
            .as_ref()
            .map(|value| scalar_to_dto(value, "computation.cell.computed_value"))
            .transpose()?;
        let spill_anchor = state
            .spill_anchor
            .as_ref()
            .map(|anchor| super::dto::SpillAnchorDto {
                bounds: anchor.bounds.to_string(),
                rows: anchor.rows,
                cols: anchor.cols,
                status: anchor.status.clone(),
                obstructed_by: anchor.obstructed_by.map(teburu_core::CellAddr::to_a1),
                child_count: anchor.child_count,
            });
        let (spill_owner_sheet_id, spill_owner_address) = match &state.spill_owner {
            Some((owner_sheet, owner_addr)) => (
                Some(owner_sheet.as_str().to_owned()),
                Some(owner_addr.to_a1()),
            ),
            None => (None, None),
        };
        cells.push(super::dto::CellComputationDto {
            sheet_id: sheet_id.as_str().to_owned(),
            address: address.to_a1(),
            authored: state.authored,
            computed: state.computed,
            dirty: state.dirty,
            computed_value,
            flags: state
                .flags
                .iter()
                .map(|flag| flag.as_str().to_owned())
                .collect(),
            dynamic_functions: state.dynamic_functions.clone(),
            volatile_functions: state.volatile_functions.clone(),
            capability_functions: state.capability_functions.clone(),
            host_functions: state.host_functions.clone(),
            unresolved_references: state.unresolved_references as u64,
            spill_owner_sheet_id,
            spill_owner_address,
            spill_anchor,
        });
    }
    let dynamic_edges = overlay
        .dynamic_edges
        .iter()
        .map(|edge| super::dto::DynamicDependencyDto {
            dependent_sheet_id: edge.dependent_sheet_id.as_str().to_owned(),
            dependent_address: edge.dependent_address.to_a1(),
            function: edge.function.clone(),
            target_sheet_id: edge.target_sheet_id.as_str().to_owned(),
            target_sheet_name: edge.target_sheet_name.clone(),
            bounds: edge.bounds.to_string(),
        })
        .collect();
    let spills = overlay
        .spills
        .iter()
        .map(|spill| {
            let children = spill
                .children
                .iter()
                .map(|child| {
                    Ok(super::dto::SpillChildDto {
                        address: child.address.to_a1(),
                        value: child
                            .value
                            .as_ref()
                            .map(|value| scalar_to_dto(value, "computation.spill.child.value"))
                            .transpose()?,
                    })
                })
                .collect::<Result<Vec<_>, BundleError>>()?;
            Ok(super::dto::SpillStateDto {
                sheet_id: spill.sheet_id.as_str().to_owned(),
                sheet_name: spill.sheet_name.clone(),
                anchor: spill.anchor.to_a1(),
                bounds: spill.bounds.to_string(),
                rows: spill.rows,
                cols: spill.cols,
                status: spill.status.clone(),
                obstructed_by: spill.obstructed_by.map(teburu_core::CellAddr::to_a1),
                children,
            })
        })
        .collect::<Result<Vec<_>, BundleError>>()?;
    Ok(super::dto::ComputationStateDto {
        calculation_revision: overlay.calculation_revision,
        calculation_epoch: overlay.calculation_epoch,
        dirty: overlay.dirty,
        computed_values_persisted: overlay.computed_values_persisted,
        cells,
        dynamic_edges,
        spills,
    })
}

/// Converts a computation-state DTO back into domain types with fail-closed
/// validation of canonical addresses, ranges, ids, flags, and ordering.
pub(crate) fn computation_from_dto(
    dto: &super::dto::ComputationStateDto,
) -> Result<GraphComputationOverlay, BundleError> {
    let mut cells = std::collections::BTreeMap::new();
    let mut previous_cell: Option<(SheetId, CellAddr)> = None;
    for cell in &dto.cells {
        let sheet_id = parse_sheet_id(&cell.sheet_id)?;
        let address = parse_canonical_addr(&cell.address, "computation.cell", "address")?;
        let key = (sheet_id, address);
        if let Some(previous) = &previous_cell
            && previous >= &key
        {
            return Err(BundleError::InvalidField {
                context: "document.computation.cells",
                field: "cells",
                reason:
                    "computation cells must be strictly sorted and unique by (sheet_id, address)"
                        .to_owned(),
            });
        }
        previous_cell = Some(key.clone());
        let mut flags = std::collections::BTreeSet::new();
        for flag in &cell.flags {
            let Some(parsed) = teburu_graph::ComputationFlag::parse(flag) else {
                return Err(BundleError::InvalidField {
                    context: "document.computation.cells",
                    field: "flags",
                    reason: format!("unknown computation flag {flag:?}"),
                });
            };
            flags.insert(parsed);
        }
        let computed_value = cell
            .computed_value
            .as_ref()
            .map(|value| scalar_from_dto(value, "computation.cell.computed_value"))
            .transpose()?;
        let spill_anchor = match &cell.spill_anchor {
            Some(anchor) => Some(teburu_graph::SpillAnchorState {
                bounds: parse_canonical_range(
                    &anchor.bounds,
                    "computation.cell.spill_anchor",
                    "bounds",
                )?,
                rows: anchor.rows,
                cols: anchor.cols,
                status: anchor.status.clone(),
                obstructed_by: anchor
                    .obstructed_by
                    .as_deref()
                    .map(|text| {
                        parse_canonical_addr(text, "computation.cell.spill_anchor", "obstructed_by")
                    })
                    .transpose()?,
                child_count: anchor.child_count,
            }),
            None => None,
        };
        let spill_owner = match (&cell.spill_owner_sheet_id, &cell.spill_owner_address) {
            (Some(sheet), Some(address)) => Some((
                parse_sheet_id(sheet)?,
                parse_canonical_addr(address, "computation.cell", "spill_owner_address")?,
            )),
            (None, None) => None,
            _ => {
                return Err(BundleError::InvalidField {
                    context: "document.computation.cells",
                    field: "spill_owner",
                    reason: "spill owner sheet id and address must both be present or both null"
                        .to_owned(),
                });
            }
        };
        let state = teburu_graph::CellComputationState {
            authored: cell.authored,
            computed: cell.computed,
            dirty: cell.dirty,
            computed_value,
            flags,
            dynamic_functions: cell.dynamic_functions.clone(),
            volatile_functions: cell.volatile_functions.clone(),
            capability_functions: cell.capability_functions.clone(),
            host_functions: cell.host_functions.clone(),
            unresolved_references: usize::try_from(cell.unresolved_references).map_err(|_| {
                BundleError::InvalidField {
                    context: "document.computation.cells",
                    field: "unresolved_references",
                    reason: "unresolved reference count exceeds platform usize".to_owned(),
                }
            })?,
            spill_owner,
            spill_anchor,
        };
        cells.insert(key, state);
    }
    let mut dynamic_edges = Vec::with_capacity(dto.dynamic_edges.len());
    for edge in &dto.dynamic_edges {
        if edge.function.trim().is_empty() || edge.target_sheet_name.trim().is_empty() {
            return Err(BundleError::InvalidField {
                context: "document.computation.dynamic_edges",
                field: "function/target_sheet_name",
                reason: "dynamic dependency function and target sheet name must be non-empty"
                    .to_owned(),
            });
        }
        dynamic_edges.push(teburu_graph::DynamicDependencyOverlay {
            dependent_sheet_id: parse_sheet_id(&edge.dependent_sheet_id)?,
            dependent_address: parse_canonical_addr(
                &edge.dependent_address,
                "computation.dynamic_edge",
                "dependent_address",
            )?,
            function: edge.function.clone(),
            target_sheet_id: parse_sheet_id(&edge.target_sheet_id)?,
            target_sheet_name: edge.target_sheet_name.clone(),
            bounds: parse_canonical_range(&edge.bounds, "computation.dynamic_edge", "bounds")?,
        });
    }
    let mut spills = Vec::with_capacity(dto.spills.len());
    for spill in &dto.spills {
        if spill.rows == 0 || spill.cols == 0 || spill.status.trim().is_empty() {
            return Err(BundleError::InvalidField {
                context: "document.computation.spills",
                field: "rows/cols/status",
                reason: "spill dimensions must be positive and status non-empty".to_owned(),
            });
        }
        let mut children = Vec::with_capacity(spill.children.len());
        let mut previous_child: Option<CellAddr> = None;
        for child in &spill.children {
            let address =
                parse_canonical_addr(&child.address, "computation.spill.child", "address")?;
            if let Some(previous) = &previous_child
                && previous >= &address
            {
                return Err(BundleError::InvalidField {
                    context: "document.computation.spills",
                    field: "children",
                    reason: "spill children must be strictly sorted by address".to_owned(),
                });
            }
            previous_child = Some(address);
            children.push(teburu_graph::SpillChildState {
                address,
                value: child
                    .value
                    .as_ref()
                    .map(|value| scalar_from_dto(value, "computation.spill.child.value"))
                    .transpose()?,
            });
        }
        spills.push(teburu_graph::SpillOverlay {
            sheet_id: parse_sheet_id(&spill.sheet_id)?,
            sheet_name: spill.sheet_name.clone(),
            anchor: parse_canonical_addr(&spill.anchor, "computation.spill", "anchor")?,
            bounds: parse_canonical_range(&spill.bounds, "computation.spill", "bounds")?,
            rows: spill.rows,
            cols: spill.cols,
            status: spill.status.clone(),
            obstructed_by: spill
                .obstructed_by
                .as_deref()
                .map(|text| parse_canonical_addr(text, "computation.spill", "obstructed_by"))
                .transpose()?,
            children,
        });
    }
    let overlay = GraphComputationOverlay {
        calculation_revision: dto.calculation_revision,
        calculation_epoch: dto.calculation_epoch,
        dirty: dto.dirty,
        computed_values_persisted: dto.computed_values_persisted,
        cells,
        dynamic_edges,
        spills,
    };
    overlay
        .validate()
        .map_err(|reason| BundleError::InvalidField {
            context: "document.computation",
            field: "computation",
            reason,
        })?;
    Ok(overlay)
}
