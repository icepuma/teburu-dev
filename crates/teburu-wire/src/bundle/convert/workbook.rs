use super::{
    BundleError, CalcMode, CalcSettings, CalcSettingsDto, Cell, CellAddr, CellContent,
    CellContentDto, CellStateDto, CellValueDto, DateSystem, DefinedName, DefinedNameDto,
    DefinedNameScope, ExternalBookRef, ExternalLink, ExternalLinkDto, ExternalTargetMode, Formula,
    FormulaDto, RangeRef, SharedText, Sheet, SheetCellDto, SheetDataBuilder, SheetDto, SheetId,
    SheetKind, SheetName, SheetVisibility, Table, TableColumn, TableColumnDto, TableDto, Workbook,
    WorkbookDto, WorkbookId, WorkbookMetadata, WorkbookMetadataDto, cell_value_from_dto,
    cell_value_to_dto, format_a1_string, formula_kind_from_dto, formula_kind_to_dto, non_finite,
    parse_canonical_addr, parse_canonical_range,
};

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

pub(super) fn parse_sheet_id(text: &str) -> Result<SheetId, BundleError> {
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
            let mut cells = Vec::with_capacity(sheet.data().len());
            for (addr, cell) in sheet.data().iter_compact() {
                cells.push(SheetCellDto {
                    address: format_a1_string(addr),
                    cell: cell_state_to_dto(&cell, "workbook.cell")?,
                });
            }
            Ok(SheetDto {
                id: sheet.id().to_string().to_owned(),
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
                DefinedNameScope::Sheet(sheet) => ("sheet", Some(sheet.to_string())),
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
                sheet_id: table.sheet().to_string().to_owned(),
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
        id: workbook.id().to_string().to_owned(),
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
        let mut builder = SheetDataBuilder::new(SharedText::new(Vec::new()));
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
            if cell_dto.cell.metadata_cm.is_none()
                && cell_dto.cell.metadata_vm.is_none()
                && let CellContentDto::Value {
                    value: CellValueDto::Number { value },
                } = &cell_dto.cell.content
            {
                if !value.is_finite() {
                    return Err(non_finite("sheet.cell"));
                }
                let normalized = if *value == 0.0 { 0.0 } else { *value };
                let _ = builder.push_number(addr, normalized, cell_dto.cell.style_index);
            } else {
                let cell = cell_state_from_dto(&cell_dto.cell, "sheet.cell")?;
                let _ = builder.push(addr, cell, None);
            }
        }
        let data = builder.finish();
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
