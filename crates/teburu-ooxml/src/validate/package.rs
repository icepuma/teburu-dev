use super::{
    BTreeSet, CONTENT_TYPES_STREAM, EXCEL_MACRO_NS, Event, Limits, NamespaceFlavor, NamespaceScope,
    OoxmlPackage, PartExpectation, SchemaKind, ValidationReport, is_spreadsheet_namespace,
    issue_from_error, split_qname, visit_xml_events,
};

pub(super) fn some_rels_candidate(name: &str) -> bool {
    name.ends_with(".rels")
}

pub(super) fn is_xml_payload(name: &str, content_type: Option<&str>) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".bin")
        || lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".gif")
        || lower.ends_with(".emf")
        || lower.ends_with(".wmf")
        || lower.ends_with(".tif")
        || lower.ends_with(".tiff")
    {
        return false;
    }
    if lower.ends_with(".xml")
        || lower.ends_with(".rels")
        || lower.ends_with(".vml")
        || lower.ends_with(".svg")
    {
        return true;
    }
    content_type.is_some_and(|content_type| {
        let lower = content_type.trim().to_ascii_lowercase();
        lower.ends_with("xml") || lower.ends_with("+xml") || lower == "text/xml"
    })
}

pub(super) fn classify_expectation(
    package: &OoxmlPackage,
    part_name: &teburu_core::PartName,
    content_type: Option<&str>,
    is_rels: bool,
    is_xml: bool,
) -> Option<PartExpectation> {
    if !is_xml && !is_rels {
        return None;
    }
    if part_name.as_str() == CONTENT_TYPES_STREAM {
        return Some(PartExpectation::ContentTypes);
    }
    if is_rels {
        return Some(PartExpectation::Relationships);
    }
    let lower_name = part_name.as_str().to_ascii_lowercase();
    let lower_ct = content_type.unwrap_or_default().to_ascii_lowercase();
    if part_name == package.workbook_part() {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "workbook",
            schema: SchemaKind::Workbook,
        });
    }
    if lower_name.starts_with("xl/worksheets/") || lower_ct.contains("spreadsheetml.worksheet+xml")
    {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "worksheet",
            schema: SchemaKind::Worksheet,
        });
    }
    if lower_name.starts_with("xl/chartsheets/") || lower_ct.contains("chartsheet") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "chartsheet",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/dialogsheets/") || lower_ct.contains("dialogsheet") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "dialogsheet",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/macrosheets/") || lower_ct.contains("macrosheet") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "macrosheet",
            schema: SchemaKind::None,
        });
    }
    if lower_name == "xl/sharedstrings.xml" || lower_ct.contains("sharedstrings+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "sst",
            schema: SchemaKind::None,
        });
    }
    if lower_name == "xl/styles.xml" || lower_ct.contains("spreadsheetml.styles+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "styleSheet",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/tables/") || lower_ct.contains("spreadsheetml.table+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "table",
            schema: SchemaKind::Table,
        });
    }
    if lower_name.starts_with("xl/externallinks/") || lower_ct.contains("externallink+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "externalLink",
            schema: SchemaKind::None,
        });
    }
    if (lower_name.starts_with("xl/comments") && lower_name.ends_with(".xml"))
        || lower_ct.contains("spreadsheetml.comments+xml")
    {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "comments",
            schema: SchemaKind::None,
        });
    }
    if lower_name == "xl/metadata.xml"
        || lower_name == "xl/sheetmetadata.xml"
        || lower_ct.contains("sheetmetadata+xml")
    {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "metadata",
            schema: SchemaKind::None,
        });
    }
    if lower_name == "xl/connections.xml" || lower_ct.contains("connections+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "connections",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/querytables/") || lower_ct.contains("querytable+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "queryTable",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/pivottables/") || lower_ct.contains("pivottable+xml") {
        return Some(PartExpectation::Spreadsheet {
            expected_local: "pivotTableDefinition",
            schema: SchemaKind::None,
        });
    }
    if lower_name.starts_with("xl/pivotcache/")
        || lower_ct.contains("pivotcachedefinition")
        || lower_ct.contains("pivotcacherecords")
    {
        let expected_local = if lower_name.contains("records") || lower_ct.contains("records") {
            "pivotCacheRecords"
        } else {
            "pivotCacheDefinition"
        };
        return Some(PartExpectation::Spreadsheet {
            expected_local,
            schema: SchemaKind::None,
        });
    }
    None
}

pub(super) fn inspect_part_xml(
    report: &mut ValidationReport,
    package: &OoxmlPackage,
    part: &str,
    xml: &[u8],
    limits: &Limits,
    flavor: NamespaceFlavor,
    expectation: Option<PartExpectation>,
) {
    let mut scope = NamespaceScope::new();
    let mut root: Option<(String, Option<String>, Option<String>)> = None;
    let mut last_rank: Option<usize> = None;
    let mut last_local: Option<String> = None;
    let mut seen_known: BTreeSet<&'static str> = BTreeSet::new();
    let mut saw_sheet_data = false;
    let schema = expectation
        .and_then(|expectation| match expectation {
            PartExpectation::Spreadsheet { schema, .. } => Some(schema),
            _ => None,
        })
        .unwrap_or(SchemaKind::None);
    let check_schema = schema != SchemaKind::None;

    let result = visit_xml_events(part, xml, limits, |event, depth, span| {
        match event {
            Event::Start(element) | Event::Empty(element) => {
                let is_empty = matches!(event, Event::Empty(_));
                scope.push_frame(part, element, span.raw_start)?;
                let raw_name = element.name().into_inner().to_owned();
                let (prefix, local) = split_qname(part, &raw_name, span.raw_start)?;
                let namespace = match &prefix {
                    Some(prefix) => scope.resolve(prefix),
                    None => scope.resolve(""),
                };
                if depth == 1 {
                    root = Some((local.clone(), namespace.clone(), Some(raw_name)));
                    if let Some(expectation) = expectation {
                        check_root(
                            report,
                            package,
                            part,
                            expectation,
                            &local,
                            namespace.as_deref(),
                            flavor,
                        );
                    }
                } else if depth == 2 {
                    if local == "sheetData" {
                        saw_sheet_data = true;
                    }
                    if check_schema {
                        check_schema_child(
                            report,
                            part,
                            schema,
                            &local,
                            &mut last_rank,
                            &mut last_local,
                            &mut seen_known,
                        );
                    }
                }
                if is_empty {
                    scope.pop_frame();
                }
            }
            Event::End(_) => {
                scope.pop_frame();
            }
            _ => {}
        }
        Ok(())
    });

    if let Err(error) = result {
        report
            .errors
            .push(issue_from_error(Some(part.to_owned()), &error));
        return;
    }

    match expectation {
        Some(PartExpectation::ContentTypes) => {
            if let Some((local, namespace, _)) = &root
                && (local != "Types"
                    || namespace.as_deref()
                        != Some("http://schemas.openxmlformats.org/package/2006/content-types"))
            {
                report.push_error(
                    "NAMESPACE_INVALID",
                    Some(part.to_owned()),
                    format!(
                        "content-types root must be <Types> in the OPC content-types namespace, found <{local}> with namespace {namespace:?}"
                    ),
                );
            }
        }
        Some(PartExpectation::Relationships) => {
            if let Some((local, namespace, _)) = &root
                && (local != "Relationships"
                    || namespace.as_deref()
                        != Some("http://schemas.openxmlformats.org/package/2006/relationships"))
            {
                report.push_error(
                    "NAMESPACE_INVALID",
                    Some(part.to_owned()),
                    format!(
                        "relationships root must be <Relationships> in the OPC relationships namespace, found <{local}> with namespace {namespace:?}"
                    ),
                );
            }
        }
        _ => {}
    }

    if schema == SchemaKind::Worksheet && !saw_sheet_data {
        report.push_warning(
            "MISSING_SHEET_DATA",
            Some(part.to_owned()),
            "worksheet has no <sheetData> child; empty worksheets may still import",
        );
    }
}

fn check_root(
    report: &mut ValidationReport,
    package: &OoxmlPackage,
    part: &str,
    expectation: PartExpectation,
    local: &str,
    namespace: Option<&str>,
    flavor: NamespaceFlavor,
) {
    let PartExpectation::Spreadsheet {
        expected_local,
        schema,
    } = expectation
    else {
        return;
    };
    let _ = schema;
    if local != expected_local {
        report.push_error(
            "UNEXPECTED_ROOT_ELEMENT",
            Some(part.to_owned()),
            format!("expected <{expected_local}> root element, found <{local}>"),
        );
    }
    let macro_sheet_namespace = expected_local == "macrosheet" && namespace == Some(EXCEL_MACRO_NS);
    if !is_spreadsheet_namespace(namespace) && !macro_sheet_namespace {
        report.push_error(
            "NAMESPACE_INVALID",
            Some(part.to_owned()),
            format!("expected SpreadsheetML transitional or strict namespace, found {namespace:?}"),
        );
        return;
    }
    if macro_sheet_namespace {
        return;
    }
    let actual = NamespaceFlavor::from_namespace(namespace);
    if flavor != NamespaceFlavor::Unknown && actual != NamespaceFlavor::Unknown && actual != flavor
    {
        report.push_warning(
            "NAMESPACE_FLAVOR_MISMATCH",
            Some(part.to_owned()),
            format!(
                "part uses {} SpreadsheetML namespace but workbook is {}",
                actual.as_str(),
                package.namespace_flavor().as_str()
            ),
        );
    }
}

fn schema_order(kind: SchemaKind) -> &'static [&'static str] {
    match kind {
        SchemaKind::Workbook => &[
            "fileVersion",
            "fileSharing",
            "workbookPr",
            "workbookProtection",
            "bookViews",
            "sheets",
            "functionGroups",
            "externalReferences",
            "definedNames",
            "calcPr",
            "oleSize",
            "customWorkbookViews",
            "pivotCaches",
            "smartTagPr",
            "smartTagTypes",
            "webPublishing",
            "fileRecoveryPr",
            "webPublishObjects",
            "extLst",
        ],
        SchemaKind::Worksheet => &[
            "sheetPr",
            "dimension",
            "sheetViews",
            "sheetFormatPr",
            "cols",
            "sheetData",
            "sheetCalcPr",
            "sheetProtection",
            "protectedRanges",
            "scenarios",
            "autoFilter",
            "sortState",
            "dataConsolidate",
            "customSheetViews",
            "mergeCells",
            "phoneticPr",
            "conditionalFormatting",
            "dataValidations",
            "hyperlinks",
            "printOptions",
            "pageMargins",
            "pageSetup",
            "headerFooter",
            "rowBreaks",
            "colBreaks",
            "customProperties",
            "cellWatches",
            "ignoredErrors",
            "smartTags",
            "drawing",
            "legacyDrawing",
            "legacyDrawingHF",
            "picture",
            "oleObjects",
            "controls",
            "webPublishItems",
            "tableParts",
            "extLst",
        ],
        SchemaKind::Table => &[
            "autoFilter",
            "sortState",
            "tableColumns",
            "tableStyleInfo",
            "extLst",
        ],
        SchemaKind::None => &[],
    }
}

fn is_repeatable_schema_child(kind: SchemaKind, local: &str) -> bool {
    matches!(kind, SchemaKind::Worksheet) && matches!(local, "conditionalFormatting")
}

fn check_schema_child(
    report: &mut ValidationReport,
    part: &str,
    kind: SchemaKind,
    local: &str,
    last_rank: &mut Option<usize>,
    last_local: &mut Option<String>,
    seen_known: &mut BTreeSet<&'static str>,
) {
    let order = schema_order(kind);
    let Some(rank) = order.iter().position(|candidate| *candidate == local) else {
        // Unknown/extension children (for example mc:AlternateContent) are left
        // to their own namespace/extension validation.
        return;
    };
    let known = order[rank];
    if !is_repeatable_schema_child(kind, local) && !seen_known.insert(known) {
        report.push_error(
            "SCHEMA_DUPLICATE_ELEMENT",
            Some(part.to_owned()),
            format!("element <{local}> appears more than once"),
        );
    }
    if let Some(previous_rank) = *last_rank
        && rank < previous_rank
    {
        report.push_error(
            "SCHEMA_ORDER",
            Some(part.to_owned()),
            format!(
                "element <{local}> appears after <{}> but SpreadsheetML schema order requires it earlier",
                last_local.as_deref().unwrap_or("?")
            ),
        );
    }
    if last_rank.is_none_or(|previous| rank >= previous) {
        *last_rank = Some(rank);
        *last_local = Some(local.to_owned());
    }
}
