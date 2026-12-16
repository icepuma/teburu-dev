use super::{
    CONTENT_TYPES_MARKER, CONTENT_TYPES_NS, CT_RELS, CT_WORKBOOK_MARKER, CT_XML, CalcMode,
    CalcSettingsFixture, CommentFixture, NamespaceFlavor, OoxmlError, OoxmlResult,
    OoxmlWorkbookKind, RELS_MARKER, RangeRef, RenderedPart, RichTextRun, SharedStringFixture,
    SheetVisibility, TableFixture, WorkbookFixtureBuilder, needs_space_preserve, xml_escape_attr,
    xml_escape_text,
};

pub(super) fn render_content_types(parts: &[RenderedPart], kind: OoxmlWorkbookKind) -> String {
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="{CT_XML}"/>"#
    );
    for part in parts {
        let content_type = match part.content_type.as_str() {
            CT_WORKBOOK_MARKER => kind.content_type(),
            RELS_MARKER | CONTENT_TYPES_MARKER => continue,
            other => other,
        };
        out.push_str(&format!(
            r#"<Override PartName="{}" ContentType="{}"/>"#,
            xml_escape_attr(&format!("/{}", part.name)),
            xml_escape_attr(content_type)
        ));
    }
    out.push_str("</Types>");
    out
}

pub(super) fn render_workbook(
    builder: &WorkbookFixtureBuilder,
    ns: &str,
    rel_ns: &str,
    sheet_rel_ids: &[String],
    external_rel_ids: &[String],
    pivot_caches: &[(u32, String)],
) -> OoxmlResult<String> {
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{ns}" xmlns:r="{rel_ns}""#
    );
    if builder.effective_flavor() == NamespaceFlavor::Strict {
        out.push_str(r#" conformance="strict""#);
    }
    out.push('>');
    if builder.calc.date_1904 {
        out.push_str(r#"<workbookPr date1904="1"/>"#);
    }
    out.push_str("<sheets>");
    for (index, sheet) in builder.sheets.iter().enumerate() {
        out.push_str(&format!(
            r#"<sheet name="{}" sheetId="{}""#,
            xml_escape_attr(&sheet.name),
            index + 1
        ));
        match sheet.visibility {
            SheetVisibility::Visible => {}
            SheetVisibility::Hidden => out.push_str(r#" state="hidden""#),
            SheetVisibility::VeryHidden => out.push_str(r#" state="veryHidden""#),
        }
        out.push_str(&format!(
            r#" r:id="{}"/>"#,
            xml_escape_attr(sheet_rel_ids.get(index).map_or("", String::as_str))
        ));
    }
    out.push_str("</sheets>");
    if !external_rel_ids.is_empty() {
        out.push_str("<externalReferences>");
        for rel_id in external_rel_ids {
            out.push_str(&format!(
                r#"<externalReference r:id="{}"/>"#,
                xml_escape_attr(rel_id)
            ));
        }
        out.push_str("</externalReferences>");
    }
    if !builder.defined_names.is_empty() {
        out.push_str("<definedNames>");
        for defined in &builder.defined_names {
            out.push_str(&format!(
                r#"<definedName name="{}""#,
                xml_escape_attr(&defined.name)
            ));
            if let Some(sheet_index) = defined.scope_sheet_index {
                if sheet_index >= builder.sheets.len() {
                    return Err(OoxmlError::InvalidWorkbook {
                        part: "xl/workbook.xml".to_owned(),
                        detail: format!(
                            "defined name {:?} localSheetId {sheet_index} is out of range",
                            defined.name
                        ),
                    });
                }
                out.push_str(&format!(r#" localSheetId="{sheet_index}""#));
            }
            if defined.hidden {
                out.push_str(r#" hidden="1""#);
            }
            if let Some(comment) = &defined.comment {
                out.push_str(&format!(r#" comment="{}""#, xml_escape_attr(comment)));
            }
            out.push('>');
            out.push_str(&xml_escape_text(&defined.refers_to));
            out.push_str("</definedName>");
        }
        out.push_str("</definedNames>");
    }
    let default_calc = CalcSettingsFixture::default();
    let calc = &builder.calc;
    let has_calc_attrs = calc.mode != default_calc.mode
        || calc.iterate
        || calc.iterate_count != default_calc.iterate_count
        || calc.iterate_delta != default_calc.iterate_delta
        || calc.full_calc_on_load;
    if has_calc_attrs {
        out.push_str(r#"<calcPr calcId="191029""#);
        match calc.mode {
            CalcMode::Automatic => {}
            CalcMode::Manual => out.push_str(r#" calcMode="manual""#),
            CalcMode::AutomaticExceptTables => out.push_str(r#" calcMode="autoNoTable""#),
        }
        if calc.iterate {
            out.push_str(r#" iterate="1""#);
        }
        if calc.iterate_count != default_calc.iterate_count {
            out.push_str(&format!(r#" iterateCount="{}""#, calc.iterate_count));
        }
        if calc.iterate_delta != default_calc.iterate_delta {
            out.push_str(&format!(r#" iterateDelta="{}""#, calc.iterate_delta));
        }
        if calc.full_calc_on_load {
            out.push_str(r#" fullCalcOnLoad="1""#);
        }
        out.push_str("/>");
    }
    if !pivot_caches.is_empty() {
        out.push_str("<pivotCaches>");
        for (cache_id, rel_id) in pivot_caches {
            out.push_str(&format!(
                r#"<pivotCache cacheId="{cache_id}" r:id="{}"/>"#,
                xml_escape_attr(rel_id)
            ));
        }
        out.push_str("</pivotCaches>");
    }
    if let Some(ext_lst) = &builder.workbook_ext_lst {
        out.push_str("<extLst>");
        out.push_str(ext_lst);
        out.push_str("</extLst>");
    }
    out.push_str("</workbook>");
    Ok(out)
}

pub(super) fn render_shared_strings(
    entries: &[SharedStringFixture],
    shared_cell_count: usize,
    ns: &str,
) -> Vec<u8> {
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><sst xmlns="{ns}" count="{shared_cell_count}" uniqueCount="{}">"#,
        entries.len()
    );
    for entry in entries {
        match entry {
            SharedStringFixture::Plain(text) => {
                out.push_str("<si>");
                let preserve = if needs_space_preserve(text) {
                    r#" xml:space="preserve""#
                } else {
                    ""
                };
                out.push_str(&format!("<t{preserve}>{}</t>", xml_escape_text(text)));
                out.push_str("</si>");
            }
            SharedStringFixture::Rich(runs) => {
                out.push_str("<si>");
                for run in runs {
                    out.push_str("<r>");
                    if run.bold || run.italic {
                        out.push_str("<rPr>");
                        if run.bold {
                            out.push_str("<b/>");
                        }
                        if run.italic {
                            out.push_str("<i/>");
                        }
                        out.push_str("</rPr>");
                    }
                    let preserve = if needs_space_preserve(&run.text) {
                        r#" xml:space="preserve""#
                    } else {
                        ""
                    };
                    out.push_str(&format!("<t{preserve}>{}</t>", xml_escape_text(&run.text)));
                    out.push_str("</r>");
                }
                out.push_str("</si>");
            }
            SharedStringFixture::Phonetic { text, phonetic } => {
                let preserve = if needs_space_preserve(text) {
                    r#" xml:space="preserve""#
                } else {
                    ""
                };
                out.push_str("<si>");
                out.push_str(&format!(
                    "<t{preserve}>{}</t><rPh sb=\"0\" eb=\"{}\"><t>{}</t></rPh>",
                    xml_escape_text(text),
                    text.encode_utf16().count(),
                    xml_escape_text(phonetic)
                ));
                out.push_str("</si>");
            }
        }
    }
    out.push_str("</sst>");
    out.into_bytes()
}

pub(super) fn render_rich_runs_xml(runs: &[RichTextRun]) -> String {
    let mut out = String::new();
    for run in runs {
        out.push_str("<r>");
        if run.bold || run.italic {
            out.push_str("<rPr>");
            if run.bold {
                out.push_str("<b/>");
            }
            if run.italic {
                out.push_str("<i/>");
            }
            out.push_str("</rPr>");
        }
        let preserve = if needs_space_preserve(&run.text) {
            r#" xml:space="preserve""#
        } else {
            ""
        };
        out.push_str(&format!("<t{preserve}>{}</t>", xml_escape_text(&run.text)));
        out.push_str("</r>");
    }
    out
}

pub(super) fn render_table(table: &TableFixture, ns: &str) -> OoxmlResult<String> {
    if table.columns.is_empty() {
        return Err(OoxmlError::InvalidTable {
            part: format!("xl/tables/table{}.xml", table.id),
            detail: "fixture table must have at least one column".to_owned(),
        });
    }
    // Reject invalid references early so fixture mistakes fail typed.
    if let Err(error) = RangeRef::parse_a1(&table.reference) {
        return Err(OoxmlError::InvalidTable {
            part: format!("xl/tables/table{}.xml", table.id),
            detail: format!("invalid table reference {:?}: {error}", table.reference),
        });
    }
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><table xmlns="{ns}" id="{}" name="{}" displayName="{}" ref="{}" headerRowCount="{}" totalsRowShown="{}" totalsRowCount="{}">"#,
        table.id,
        xml_escape_attr(&table.name),
        xml_escape_attr(&table.name),
        xml_escape_attr(&table.reference),
        table.header_row_count,
        if table.totals_row_count > 0 { "1" } else { "0" },
        table.totals_row_count
    );
    if table.header_row_count > 0 {
        out.push_str(&format!(
            r#"<autoFilter ref="{}"/>"#,
            xml_escape_attr(&table.reference)
        ));
    }
    out.push_str(&format!(
        r#"<tableColumns count="{}">"#,
        table.columns.len()
    ));
    for column in &table.columns {
        out.push_str(&format!(
            r#"<tableColumn id="{}" name="{}""#,
            column.id,
            xml_escape_attr(&column.name)
        ));
        if let Some(function) = &column.totals_row_function {
            out.push_str(&format!(
                r#" totalsRowFunction="{}""#,
                xml_escape_attr(function)
            ));
        }
        if let Some(label) = &column.totals_row_label {
            out.push_str(&format!(r#" totalsRowLabel="{}""#, xml_escape_attr(label)));
        }
        if let Some(formula) = &column.calculated_column_formula {
            out.push_str(&format!(
                "><calculatedColumnFormula>{}</calculatedColumnFormula></tableColumn>",
                xml_escape_text(formula)
            ));
        } else {
            out.push_str("/>");
        }
    }
    out.push_str("</tableColumns></table>");
    Ok(out)
}

pub(super) fn render_comments(comments: &[CommentFixture], ns: &str) -> Vec<u8> {
    let mut authors: Vec<String> = Vec::new();
    for comment in comments {
        if !authors.contains(&comment.author) {
            authors.push(comment.author.clone());
        }
    }
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><comments xmlns="{ns}"><authors>"#
    );
    for author in &authors {
        out.push_str(&format!("<author>{}</author>", xml_escape_text(author)));
    }
    out.push_str("</authors><commentList>");
    for comment in comments {
        let author_id = authors
            .iter()
            .position(|author| author == &comment.author)
            .unwrap_or(0);
        out.push_str(&format!(
            r#"<comment ref="{}" authorId="{author_id}"><text><r><t xml:space="preserve">{}</t></r></text></comment>"#,
            xml_escape_attr(&comment.addr),
            xml_escape_text(&comment.text)
        ));
    }
    out.push_str("</commentList></comments>");
    out.into_bytes()
}

pub(super) fn render_vml_skeleton() -> Vec<u8> {
    br##"<?xml version="1.0" encoding="UTF-8"?><xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel"><v:shape id="_x0000_s1025" type="#_x0000_t202" style="position:absolute;width:108pt;height:59pt;visibility:hidden"><v:textbox><div style="text-align:left"/></v:textbox><x:ClientData ObjectType="Note"><x:MoveWithCells/><x:SizeWithCells/><x:Row>0</x:Row><x:Column>0</x:Column></x:ClientData></v:shape></xml>"##.to_vec()
}

pub(super) fn render_drawing_skeleton(n: usize) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><xdr:twoCellAnchor editAs="oneCell"><xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>0</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>8</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:graphicFrame macro=""><xdr:nvGraphicFramePr><xdr:cNvPr id="{n}" name="Chart {n}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId1" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>"#
    )
    .into_bytes()
}

pub(super) fn render_chart_skeleton(n: usize, rel_ns: &str) -> Vec<u8> {
    let _ = n;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{rel_ns}"><c:chart><c:plotArea><c:layout/></c:plotArea></c:chart></c:chartSpace>"#
    )
    .into_bytes()
}

pub(super) fn render_pivot_table(name: &str, n: usize, sheet_name: &str, ns: &str) -> Vec<u8> {
    let _ = sheet_name;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><pivotTableDefinition xmlns="{ns}" name="{}" cacheId="{n}" dataOnRows="1" applyNumberFormats="0" applyBorderFormats="0" applyFontFormats="0" applyPatternFormats="0" applyAlignmentFormats="0" applyWidthHeightFormats="1" updatedVersion="8" minRefreshableVersion="3" useAutoFormatting="1" itemPrintTitles="1" createdVersion="8" indent="0" outline="1" outlineData="1" multipleFieldFilters="0"><location ref="A3:B4" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><pivotFields count="1"><pivotField axis="axisRow" showAll="0"><items count="1"><item x="0"/></items></pivotField></pivotFields><rowFields count="0"/><rowItems count="0"/><colFields count="0"/><colItems count="0"/><pivotTableStyleInfo name="PivotStyleLight16" showRowHeaders="1" showColHeaders="1" showRowStripes="0" showColStripes="0" showLastColumn="1"/></pivotTableDefinition>"#,
        xml_escape_attr(name)
    )
    .into_bytes()
}

pub(super) fn render_pivot_cache_definition(sheet_name: &str, ns: &str, rel_ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><pivotCacheDefinition xmlns="{ns}" xmlns:r="{rel_ns}" r:id="rId1" invalid="1" saveData="1" refreshedBy="teburu-fixture" refreshedVersion="8" minRefreshableVersion="3" recordCount="0" createdVersion="8" refreshedDate="0"><cacheSource type="worksheet"><worksheetSource ref="A1:B4" sheet="{}"/></cacheSource><cacheFields count="1"><cacheField name="Col1" numFmtId="0"><sharedItems count="0"/></cacheField></cacheFields></pivotCacheDefinition>"#,
        xml_escape_attr(sheet_name)
    )
    .into_bytes()
}

pub(super) fn render_pivot_cache_records(ns: &str, rel_ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><pivotCacheRecords xmlns="{ns}" xmlns:r="{rel_ns}" count="0"/>"#
    )
    .into_bytes()
}

pub(super) fn render_query_table(name: &str, ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><queryTable xmlns="{ns}" name="{}" connectionId="1" autoFormatId="0" applyNumberFormats="0" applyBorderFormats="0" applyFontFormats="0" applyPatternFormats="0" applyAlignmentFormats="0" applyWidthHeightFormats="1"/>"#,
        xml_escape_attr(name)
    )
    .into_bytes()
}

pub(super) fn render_connections(ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><connections xmlns="{ns}"><connection id="1" name="Connection1" type="5" refreshedVersion="8" background="1" saveData="1"><webPr url="https://example.invalid/teburu-fixture"/></connection></connections>"#
    )
    .into_bytes()
}

pub(super) fn render_metadata_skeleton(ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><metadata xmlns="{ns}"><metadataTypes count="1"><metadataType name="XLDAPR" minSupportedVersion="120000" copy="1" pasteAll="1" pasteValues="1" merge="1" splitFirst="1" rowColShift="1" clearFormats="1" clearComments="1" assign="1" coerce="1" cellMeta="1"/></metadataTypes><futureMetadata name="XLDAPR" count="1"><bk><extLst><ext uri="{{bdbb8cdc-fa1e-496e-a857-3c3f30c029c3}}"><xda:dynamicArrayProperties xmlns:xda="http://schemas.microsoft.com/office/spreadsheetml/2017/dynamicarray" fDynamic="1" fCollapsed="0"/></ext></extLst></bk></futureMetadata><cellMetadata count="1"><bk><rc t="1" v="0"/></bk></cellMetadata></metadata>"#
    )
    .into_bytes()
}

pub(super) fn render_styles_skeleton(ns: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{ns}"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#
    )
    .into_bytes()
}

pub(super) fn render_external_link(sheet_names: &[String], ns: &str, rel_ns: &str) -> Vec<u8> {
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><externalLink xmlns="{ns}" xmlns:r="{rel_ns}"><externalBook r:id="rId1"><sheetNames>"#
    );
    for sheet_name in sheet_names {
        out.push_str(&format!(
            r#"<sheetName val="{}"/>"#,
            xml_escape_attr(sheet_name)
        ));
    }
    out.push_str("</sheetNames></externalBook></externalLink>");
    out.into_bytes()
}

pub(super) fn render_custom_xml_props() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{A1B2C3D4-E5F6-4789-ABCD-0123456789AB}"><ds:schemaRefs/></ds:datastoreItem>"#.to_vec()
}

pub(super) fn render_signature_origin() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><ds:SignatureOrigin xmlns:ds="http://www.w3.org/2000/09/xmldsig#"/>"#.to_vec()
}

pub(super) fn render_signature_skeleton() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><ds:Signature xmlns:ds="http://www.w3.org/2000/09/xmldsig#" Id="idPackageSignature"><ds:SignedInfo><ds:CanonicalizationMethod Algorithm="http://www.w3.org/TR/2001/REC-xml-c14n-20010315"/><ds:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#rsa-sha256"/><ds:Reference URI=""><ds:DigestMethod Algorithm="http://www.w3.org/2001/04/xmlenc#sha256"/><ds:DigestValue>AAAA</ds:DigestValue></ds:Reference></ds:SignedInfo><ds:SignatureValue>AAAA</ds:SignatureValue></ds:Signature>"#.to_vec()
}
