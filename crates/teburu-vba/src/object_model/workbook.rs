use super::{
    CallArg, CellAddr, CollectionKind, HostError, HostObject, ObjectError, ObjectModelState,
    ObjectRef, RangeAxis, RangeObject, RangeRef, SheetProtection, Value, WorkbookProtection,
    arg_string, bind_args, call_chart_objects_method, call_shapes_method, call_windows_method,
    cell_from_row_col, cell_to_value, collection_member_with_args, collection_sheet, error_number,
    filter_info, host_error_vba, method_unsupported, names_in, parse_range_reference, value_to_i64,
    value_to_string, value_truthy, vba_error,
};

pub(super) fn get_application_member(
    state: &mut ObjectModelState,
    lower: &str,
) -> Result<Value, ObjectError> {
    match lower {
        "findformat" | "replaceformat" => Ok(super::search_format::handle(
            state,
            lower == "replaceformat",
            "",
        )),
        "checksum" => state.services.checksum.map(Value::Long).ok_or_else(|| {
            ObjectError::unsupported("Application.Checksum", "No host checksum supplied")
        }),
        "enablecancelkey" => state.services.cancel_mode.map(Value::Long).ok_or_else(|| {
            ObjectError::unsupported(
                "Application.EnableCancelKey",
                "Cancel-key handling is disabled",
            )
        }),
        "enableevents" => Ok(Value::Bool(state.app.enable_events)),
        "screenupdating" => Ok(Value::Bool(state.app.screen_updating)),
        "displayalerts" => Ok(Value::Bool(state.app.display_alerts)),
        "interactive" => Ok(Value::Bool(state.app.interactive)),
        "statusbar" => Ok(Value::String(state.app.status_bar.clone())),
        "version" | "build" => Ok(Value::String(state.app.version.clone())),
        "calculation" => {
            let mode = state.host.calculation_mode();
            let code = match mode.as_str() {
                "manual" => -4135,
                "automatic_except_tables" => 2,
                _ => -4105,
            };
            Ok(Value::Long(code))
        }
        "activeworkbook" if state.books.active.is_some() => Ok(state.active_book()),
        "activeworkbook" | "thisworkbook" => {
            let index = state.alloc(HostObject::Workbook);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "activechart" => Ok(state.active_chart()),
        "activesheet" => {
            let sheet = state.active_sheet_name();
            let object = state.alloc_worksheet(&sheet);
            Ok(Value::Object(Some(object)))
        }
        "sheets" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Sheets),
        ))),
        "worksheets" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Worksheets),
        ))),
        "workbooks" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Workbooks),
        ))),
        "names" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Names),
        ))),
        "worksheetfunction" => {
            let index = state.alloc(HostObject::WorksheetFunction);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "name" => Ok(Value::String("Microsoft Excel".to_string())),
        "operatingsystem" | "osversion" => Ok(Value::String("Teburu Sandbox".to_string())),
        "caption" | "username" => Ok(Value::String("Teburu".to_string())),
        "defaultfilepath" | "startuppath" | "path" => Ok(Value::String(String::new())),
        "standardfont" => Ok(Value::String("Calibri".to_string())),
        "standardfontsize" => Ok(Value::Double(11.0)),
        "decimalseparator" => Ok(Value::String(".".to_string())),
        "thousandsseparator" => Ok(Value::String(",".to_string())),
        "usesystemseparators" => Ok(Value::Bool(true)),
        "windows" => {
            let index = state.alloc(HostObject::Windows);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "activewindow" => {
            let windows = state.host.windows().map_err(host_error_vba)?;
            if windows.is_empty() {
                Ok(Value::Object(None))
            } else {
                let index = state.alloc(HostObject::Window { index: 0 });
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            }
        }
        "commandbars" | "filedialog" => Err(ObjectError::denied(
            "vba.sandbox.ui_automation_blocked",
            format!("Application.{lower}"),
            "legacy UI automation surfaces are blocked by the sandbox; use capability requests instead",
        )),
        "visible" => Ok(Value::Bool(state.visible)),
        "windowstate" => Ok(Value::Long(state.window_state)),
        "usercontrol" => Err(ObjectError::unsupported(
            format!("Application.{lower}"),
            "window/UI state is not modelled in the headless sandbox",
        )),
        _ => Err(ObjectError::unsupported(
            format!("Application.{lower}"),
            "Application member is not supported by the V2 bridge",
        )),
    }
}

pub(super) fn get_workbook_member(
    state: &mut ObjectModelState,
    lower: &str,
) -> Result<Value, ObjectError> {
    match lower {
        "name" | "fullname" => Ok(Value::String(state.host.workbook_name())),
        "path" => Ok(Value::String(String::new())),
        "sheets" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Sheets),
        ))),
        "worksheets" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Worksheets),
        ))),
        "activechart" => Ok(state.active_chart()),
        "activesheet" => {
            let sheet = state.active_sheet_name();
            let object = state.alloc_worksheet(&sheet);
            Ok(Value::Object(Some(object)))
        }
        "names" => Ok(Value::Object(Some(
            state.alloc_collection(CollectionKind::Names),
        ))),
        "readonly" | "saved" => Ok(Value::Bool(true)),
        "revision" => Ok(Value::Double(state.host.revision() as f64)),
        "protected" => {
            let protection = state.host.workbook_protection().map_err(host_error_vba)?;
            Ok(Value::Bool(protection.structure || protection.windows))
        }
        "protectstructure" => {
            let protection = state.host.workbook_protection().map_err(host_error_vba)?;
            Ok(Value::Bool(protection.structure))
        }
        "protectwindows" => {
            let protection = state.host.workbook_protection().map_err(host_error_vba)?;
            Ok(Value::Bool(protection.windows))
        }
        "hasvbproject" => Ok(Value::Bool(false)),
        "builtindocumentproperties" => {
            let index = state.alloc(HostObject::DocumentProperties);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "windows" => {
            let index = state.alloc(HostObject::Windows);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        _ => Err(ObjectError::unsupported(
            format!("Workbook.{lower}"),
            "Workbook member is not supported by the V2 bridge",
        )),
    }
}

pub(super) fn get_worksheet_member(
    state: &mut ObjectModelState,
    sheet: &str,
    lower: &str,
) -> Result<Value, ObjectError> {
    let resolved = state
        .resolve_sheet(sheet)
        .ok_or_else(|| host_error_vba(HostError::UnknownSheet(sheet.to_string())))?;
    match lower {
        "name" | "codename" => Ok(Value::String(resolved)),
        "index" => {
            let position = state
                .host
                .sheet_names()
                .iter()
                .position(|name| name == &resolved)
                .map_or(1, |index| index + 1);
            Ok(Value::Long(position as i32))
        }
        "visible" => {
            let visibility = state
                .host
                .sheet_visibility(&resolved)
                .map_err(host_error_vba)?;
            let code = match visibility.as_str() {
                "visible" => -1,
                "hidden" => 0,
                _ => 2,
            };
            Ok(Value::Long(code))
        }
        "parent" | "application" => {
            let index = state.alloc(if lower == "application" {
                HostObject::Application
            } else {
                HostObject::Workbook
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "cells" => {
            let full = RangeRef::from_addrs(
                CellAddr::new(1, 1)
                    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?,
                CellAddr::new(teburu_core::MAX_ROWS, teburu_core::MAX_COLS)
                    .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?,
            )
            .map_err(|err| host_error_vba(HostError::InvalidReference(err.to_string())))?;
            Ok(Value::Object(Some(state.alloc_range(&resolved, full))))
        }
        "rows" | "columns" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::Areas,
                sheet: Some(resolved.clone()),
                table: None,
                areas: Vec::new(),
                area_sheet: Some(if lower == "rows" {
                    "rows".to_string()
                } else {
                    "columns".to_string()
                }),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "listobjects" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::ListObjects,
                sheet: Some(resolved),
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "usedrange" => {
            let range = state
                .host
                .used_bounds(&resolved)
                .map_err(host_error_vba)?
                .and_then(|(top_left, bottom_right)| {
                    RangeRef::from_addrs(top_left, bottom_right).ok()
                })
                .unwrap_or(
                    RangeRef::from_addrs(
                        CellAddr::new(1, 1).expect("valid A1"),
                        CellAddr::new(1, 1).expect("valid A1"),
                    )
                    .expect("valid range"),
                );
            Ok(Value::Object(Some(state.alloc_range(&resolved, range))))
        }
        "names" => {
            let index = state.alloc(HostObject::Collection {
                kind: CollectionKind::Names,
                sheet: Some(resolved.clone()),
                table: None,
                areas: Vec::new(),
                area_sheet: None,
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "protectcontents" => {
            let protection = state
                .host
                .sheet_protection(&resolved)
                .map_err(host_error_vba)?;
            Ok(Value::Bool(protection.protected && protection.contents))
        }
        "protectdrawingobjects" => {
            let protection = state
                .host
                .sheet_protection(&resolved)
                .map_err(host_error_vba)?;
            Ok(Value::Bool(
                protection.protected && protection.drawing_objects,
            ))
        }
        "protectscenarios" => {
            let protection = state
                .host
                .sheet_protection(&resolved)
                .map_err(host_error_vba)?;
            Ok(Value::Bool(protection.protected && protection.scenarios))
        }
        "protectionmode" => {
            let protection = state
                .host
                .sheet_protection(&resolved)
                .map_err(host_error_vba)?;
            Ok(Value::Bool(protection.protected))
        }
        "tabcolor" => {
            let color = state
                .host
                .sheet_tab_color(&resolved)
                .map_err(host_error_vba)?;
            Ok(match color {
                Some(value) => Value::Long(value),
                None => Value::Empty,
            })
        }
        "displayrighttoleft" => {
            let flag = state
                .host
                .sheet_right_to_left(&resolved)
                .map_err(host_error_vba)?;
            Ok(Value::Bool(flag))
        }
        "hyperlinks" => Ok(super::hyperlinks::handle(state, &resolved, None)),
        "shapes" | "drawings" | "drawingobjects" => {
            let index = state.alloc(HostObject::Shapes {
                sheet: resolved.clone(),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "chartobjects" => {
            let index = state.alloc(HostObject::ChartObjects {
                sheet: resolved.clone(),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "comments" => {
            collection_member_with_args(state, CollectionKind::Comments, Some(resolved), &[])
        }
        "sort" => {
            let id = state.alloc(HostObject::Sort { sheet: resolved });
            Ok(Value::Object(Some(ObjectRef::HostObject(id))))
        }
        "autofilter" => {
            let filter = state.host.auto_filter(&resolved).map_err(host_error_vba)?;
            if filter.is_none() {
                return Ok(Value::Object(None));
            }
            let index = state.alloc(HostObject::AutoFilter {
                sheet: resolved.clone(),
            });
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "autofiltermode" => {
            let filter = state.host.auto_filter(&resolved).map_err(host_error_vba)?;
            Ok(Value::Bool(filter.is_some()))
        }
        _ => Err(ObjectError::unsupported(
            format!("Worksheet.{lower}"),
            "Worksheet member is not supported by the V2 bridge",
        )),
    }
}

pub(super) fn get_collection_member(
    state: &mut ObjectModelState,
    _object: &HostObject,
    kind: &CollectionKind,
    lower: &str,
) -> Result<Value, ObjectError> {
    match (kind, lower) {
        (_, "count") => Ok(Value::Long(collection_len(state, _object)? as i32)),
        (CollectionKind::Workbooks, "parent" | "application") => {
            let index = state.alloc(HostObject::Application);
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        _ => Err(ObjectError::unsupported(
            format!("Collection.{lower}"),
            "collection member is not supported",
        )),
    }
}

pub(super) fn collection_len(
    state: &ObjectModelState,
    object: &HostObject,
) -> Result<usize, ObjectError> {
    let HostObject::Collection {
        kind,
        sheet,
        table,
        areas,
        area_sheet,
    } = object
    else {
        return Err(ObjectError::Vba {
            number: error_number::OBJECT_REQUIRED,
            description: "not a collection".to_string(),
        });
    };
    Ok(match kind {
        CollectionKind::Workbooks => 1 + state.books.others.len(),
        CollectionKind::Worksheets | CollectionKind::Sheets => state.host.sheet_names().len(),
        CollectionKind::Names => names_in(state, sheet.as_deref()).count(),
        CollectionKind::ListObjects => {
            let filter = sheet.as_deref();
            state
                .host
                .tables()
                .into_iter()
                .filter(|table| filter.is_none_or(|sheet| table.sheet.eq_ignore_ascii_case(sheet)))
                .count()
        }
        CollectionKind::ListColumns => {
            let name = table.as_deref().unwrap_or("");
            state
                .host
                .tables()
                .into_iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(name))
                .map_or(0, |table| table.columns.len())
        }
        CollectionKind::ListRows => {
            let name = table.as_deref().unwrap_or("");
            let Some(table) = state
                .host
                .tables()
                .into_iter()
                .find(|candidate| candidate.name.eq_ignore_ascii_case(name))
            else {
                return Ok(0);
            };
            let total_rows = table.range.row_count() as usize;
            let header = usize::from(table.has_header);
            let totals = usize::from(table.has_totals);
            total_rows.saturating_sub(header + totals)
        }
        CollectionKind::Comments => state
            .host
            .comment_cells(collection_sheet(sheet.as_deref())?)
            .map_err(host_error_vba)?
            .len(),
        CollectionKind::Filters => filter_info(state, collection_sheet(sheet.as_deref())?)?
            .range
            .col_count() as usize,
        CollectionKind::Areas => {
            let _ = area_sheet;
            areas.len()
        }
    })
}

pub(super) fn call_application_method(
    state: &mut ObjectModelState,
    method: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match method.to_ascii_lowercase().as_str() {
        "worksheets" | "sheets" => {
            collection_member_with_args(state, CollectionKind::Sheets, None, args)
        }
        "workbooks" => collection_member_with_args(state, CollectionKind::Workbooks, None, args),
        "names" => collection_member_with_args(state, CollectionKind::Names, None, args),
        "windows" => {
            if args.is_empty() {
                let index = state.alloc(HostObject::Windows);
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            } else {
                call_windows_method(state, Some("item"), args)
            }
        }
        "run" => {
            // Handled by the interpreter (needs procedure invocation). This
            // path is reached only if called with an unsupported shape.
            Err(ObjectError::Unsupported {
                code: "vba.object.application_run_requires_interpreter",
                feature: "Application.Run".to_string(),
                detail: "Application.Run must be dispatched by the interpreter".to_string(),
            })
        }
        "evaluate" => {
            let expression = arg_string(args, "Evaluate", &["Name"], 0)?;
            state
                .host
                .evaluate(&expression)
                .map(|value| cell_to_value(&value))
                .map_err(host_error_vba)
        }
        "calculate" | "calculatefull" => {
            let generation = state.host.recalculate().map_err(host_error_vba)?;
            Ok(Value::Double(generation as f64))
        }
        "intersect" | "union" => {
            if args.len() != 2 {
                return Err(ObjectError::Vba {
                    number: error_number::WRONG_ARGUMENT_COUNT,
                    description: format!("Application.{method} requires two range arguments"),
                });
            }
            Err(ObjectError::unsupported(
                format!("Application.{method}"),
                "Intersect/Union requires range argument extraction not exposed to host methods",
            ))
        }
        "getopenfilename" | "getsaveasfilename" => {
            // The interpreter intercepts these to raise capability requests.
            Err(ObjectError::Unsupported {
                code: "vba.object.picker_requires_interpreter",
                feature: format!("Application.{method}"),
                detail: "file pickers must be dispatched through the capability bridge".to_string(),
            })
        }
        "quit" => Err(ObjectError::denied(
            "vba.sandbox.quit_blocked",
            "Application.Quit",
            "quitting the host application is blocked by the sandbox",
        )),
        "sendkeys" | "appactivate" | "onkey" => Err(ObjectError::denied(
            "vba.sandbox.ui_automation_blocked",
            format!("Application.{method}"),
            "UI automation is blocked by the sandbox; no ambient keyboard/window control exists",
        )),
        "shell" => Err(ObjectError::denied(
            "vba.sandbox.shell_blocked",
            "Application.Shell",
            "process spawning is blocked by the sandbox; no ambient process execution exists",
        )),
        "executeexcel4macro" | "registerxll" => Err(ObjectError::denied(
            "vba.sandbox.os_platform_blocked",
            format!("Application.{method}"),
            "native add-ins and Excel 4.0 macro execution are blocked by the sandbox",
        )),
        "ddeinitiate" | "ddeexecute" => Err(ObjectError::denied(
            "vba.sandbox.com_blocked",
            format!("Application.{method}"),
            "DDE/COM automation is blocked by the sandbox",
        )),
        "ontime" => super::scheduling::schedule(state, args),
        "rowsource" | "enablecancelkey" | "checksum" => Err(ObjectError::unsupported(
            format!("Application.{method}"),
            "scheduling/UI state is not modelled in the headless sandbox",
        )),
        other => Err(method_unsupported("Application", other)),
    }
}

pub(super) fn call_workbook_method(
    state: &mut ObjectModelState,
    method: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match method.to_ascii_lowercase().as_str() {
        "worksheets" | "sheets" | "workbooks" => {
            collection_member_with_args(state, CollectionKind::Sheets, None, args)
        }
        "names" => collection_member_with_args(state, CollectionKind::Names, None, args),
        "activate" => {
            state.books.active = None;
            Ok(Value::Object(None))
        }
        "windows" => {
            if args.is_empty() {
                let index = state.alloc(HostObject::Windows);
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            } else {
                call_windows_method(state, Some("item"), args)
            }
        }
        "protect" => {
            let bound = bind_args(
                "Workbook.Protect",
                &["Password", "Structure", "Windows"],
                0,
                args,
            )?;
            let mut protection = state.host.workbook_protection().map_err(host_error_vba)?;
            if let Some(password) = bound[0].as_ref() {
                let password = value_to_string(password)?;
                protection.password = if password.is_empty() {
                    None
                } else {
                    Some(teburu_core::sha256_hex(password.as_bytes()))
                };
            }
            protection.structure = bound[1]
                .as_ref()
                .map(value_truthy)
                .transpose()?
                .unwrap_or(true);
            protection.windows = bound[2]
                .as_ref()
                .map(value_truthy)
                .transpose()?
                .unwrap_or(false);
            state
                .host
                .set_workbook_protection(&protection)
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        "unprotect" => {
            let bound = bind_args("Workbook.Unprotect", &["Password"], 0, args)?;
            let protection = state.host.workbook_protection().map_err(host_error_vba)?;
            if let Some(expected) = &protection.password {
                let supplied = bound[0]
                    .as_ref()
                    .map(value_to_string)
                    .transpose()?
                    .unwrap_or_default();
                if teburu_core::sha256_hex(supplied.as_bytes()) != *expected {
                    return Err(vba_error(1004, "workbook password is incorrect"));
                }
            }
            state
                .host
                .set_workbook_protection(&WorkbookProtection::default())
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        "save" | "saveas" | "close" => Err(ObjectError::unsupported(
            format!("Workbook.{method}"),
            "workbook persistence/open-close operations are host-controlled; macros cannot save or close workbooks",
        )),
        "exportasfixedformat" => Err(ObjectError::unsupported_code(
            "vba.object.export_unsupported",
            "Workbook.ExportAsFixedFormat",
            "rendering/export to PDF/XPS is host UI/emission work and is not available in the headless sandbox",
        )),
        "printout" => Err(ObjectError::unsupported_code(
            "vba.object.print_unsupported",
            "Workbook.PrintOut",
            "printing/rendering is host UI work and is not available in the headless sandbox",
        )),
        other => Err(method_unsupported("Workbook", other)),
    }
}

pub(super) fn call_worksheet_method(
    state: &mut ObjectModelState,
    sheet: &str,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let resolved = state
        .resolve_sheet(sheet)
        .ok_or_else(|| host_error_vba(HostError::UnknownSheet(sheet.to_string())))?;
    let method = name.unwrap_or("range");
    match method.to_ascii_lowercase().as_str() {
        "range" => {
            let reference = arg_string(args, "Range", &["Cell1", "Cell2"], 0)?;
            let mut areas = parse_range_reference(&resolved, &reference)?;
            if let Some(second) = args.get(1).and_then(|arg| arg.value.as_ref()) {
                let second_ref = value_to_string(second)?;
                let second_areas = parse_range_reference(&resolved, &second_ref)?;
                if areas.len() == 1 && second_areas.len() == 1 {
                    let first_range = areas[0].1;
                    let other_range = second_areas[0].1;
                    let top = first_range
                        .top_left()
                        .row()
                        .min(other_range.top_left().row());
                    let left = first_range
                        .top_left()
                        .col()
                        .min(other_range.top_left().col());
                    let bottom = first_range
                        .bottom_right()
                        .row()
                        .max(other_range.bottom_right().row());
                    let right = first_range
                        .bottom_right()
                        .col()
                        .max(other_range.bottom_right().col());
                    let start = CellAddr::new(top, left).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let end = CellAddr::new(bottom, right).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    let combined = RangeRef::from_addrs(start, end).map_err(|err| {
                        host_error_vba(HostError::InvalidReference(err.to_string()))
                    })?;
                    areas = vec![(resolved.clone(), combined)];
                }
            }
            let mut ranges = Vec::new();
            for (area_sheet, range) in areas {
                let sheet = state
                    .resolve_sheet(&area_sheet)
                    .ok_or_else(|| host_error_vba(HostError::UnknownSheet(area_sheet)))?;
                if sheet != resolved && state.host.sheet_names().iter().all(|s| s != &sheet) {
                    return Err(host_error_vba(HostError::UnknownSheet(sheet)));
                }
                ranges.push(range);
            }
            let index = state.alloc(HostObject::Range(RangeObject {
                sheet: resolved,
                areas: ranges,
                axis: RangeAxis::None,
            }));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "cells" => {
            let bound = bind_args("Cells", &["Row", "Column"], 2, args)?;
            let row = value_to_i64(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Cells requires Row".to_string(),
            })?)?;
            let col = value_to_i64(bound[1].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Cells requires Column".to_string(),
            })?)?;
            let addr = cell_from_row_col(row, col)?;
            let range = RangeRef::single(teburu_core::CellRef::new(addr));
            let index = state.alloc(HostObject::Range(RangeObject::new(&resolved, range)));
            Ok(Value::Object(Some(ObjectRef::HostObject(index))))
        }
        "calculate" => {
            let generation = state.host.recalculate().map_err(host_error_vba)?;
            Ok(Value::Double(generation as f64))
        }
        "activate" | "select" => {
            state
                .host
                .set_active_sheet(&resolved)
                .map_err(host_error_vba)?;
            state.active_chart = None;
            Ok(Value::Bool(true))
        }
        "listobjects" => {
            collection_member_with_args(state, CollectionKind::ListObjects, Some(resolved), args)
        }
        "names" => collection_member_with_args(state, CollectionKind::Names, Some(resolved), args),
        "comments" => {
            collection_member_with_args(state, CollectionKind::Comments, Some(resolved), args)
        }
        "shapes" | "drawings" | "drawingobjects" => {
            if args.is_empty() {
                let index = state.alloc(HostObject::Shapes { sheet: resolved });
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            } else {
                call_shapes_method(state, &resolved, None, args)
            }
        }
        "chartobjects" => {
            if args.is_empty() {
                let index = state.alloc(HostObject::ChartObjects { sheet: resolved });
                Ok(Value::Object(Some(ObjectRef::HostObject(index))))
            } else {
                call_chart_objects_method(state, &resolved, None, args)
            }
        }
        "protect" => {
            let bound = bind_args(
                "Worksheet.Protect",
                &[
                    "Password",
                    "DrawingObjects",
                    "Contents",
                    "Scenarios",
                    "UserInterfaceOnly",
                    "AllowFormattingCells",
                    "AllowFormattingColumns",
                    "AllowFormattingRows",
                    "AllowInsertingColumns",
                    "AllowInsertingRows",
                    "AllowSorting",
                    "AllowFiltering",
                    "AllowUsingPivotTables",
                ],
                0,
                args,
            )?;
            let mut protection = state
                .host
                .sheet_protection(&resolved)
                .map_err(host_error_vba)?;
            if let Some(password) = bound[0].as_ref() {
                let password = value_to_string(password)?;
                protection.password = if password.is_empty() {
                    None
                } else {
                    Some(teburu_core::sha256_hex(password.as_bytes()))
                };
            }
            let boolean = |index: usize, default: bool| -> Result<bool, ObjectError> {
                bound[index]
                    .as_ref()
                    .map(value_truthy)
                    .transpose()
                    .map(|value| value.unwrap_or(default))
            };
            protection.protected = true;
            protection.drawing_objects = boolean(1, true)?;
            protection.contents = boolean(2, true)?;
            protection.scenarios = boolean(3, true)?;
            protection.user_interface_only = boolean(4, false)?;
            protection.allow_formatting_cells = boolean(5, false)?;
            protection.allow_formatting_columns = boolean(6, false)?;
            protection.allow_formatting_rows = boolean(7, false)?;
            protection.allow_inserting_columns = boolean(8, false)?;
            protection.allow_inserting_rows = boolean(9, false)?;
            protection.allow_sorting = boolean(10, false)?;
            protection.allow_filtering = boolean(11, false)?;
            protection.allow_using_pivot_tables = boolean(12, false)?;
            state
                .host
                .set_sheet_protection(&resolved, &protection)
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        "unprotect" => {
            let bound = bind_args("Worksheet.Unprotect", &["Password"], 0, args)?;
            let protection = state
                .host
                .sheet_protection(&resolved)
                .map_err(host_error_vba)?;
            if let Some(expected) = &protection.password {
                let supplied = bound[0]
                    .as_ref()
                    .map(value_to_string)
                    .transpose()?
                    .unwrap_or_default();
                if teburu_core::sha256_hex(supplied.as_bytes()) != *expected {
                    return Err(vba_error(1004, "worksheet password is incorrect"));
                }
            }
            state
                .host
                .set_sheet_protection(&resolved, &SheetProtection::default())
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        "showalldata" => {
            state
                .host
                .set_auto_filter(&resolved, None)
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        "printout" => Err(ObjectError::unsupported_code(
            "vba.object.print_unsupported",
            "Worksheet.PrintOut",
            "printing/rendering is host UI work and is not available in the headless sandbox",
        )),
        "exportasfixedformat" => Err(ObjectError::unsupported_code(
            "vba.object.export_unsupported",
            "Worksheet.ExportAsFixedFormat",
            "rendering/export to PDF/XPS is host UI/emission work and is not available in the headless sandbox",
        )),
        "range_named" => Err(method_unsupported("Worksheet", "Range")),
        other => Err(method_unsupported("Worksheet", other)),
    }
}
