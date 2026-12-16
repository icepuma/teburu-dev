use super::{
    BTreeSet, CONTENT_TYPES_MARKER, CT_CHART, CT_CHARTSHEET, CT_COMMENTS, CT_CONNECTIONS,
    CT_CUSTOM_XML_PROPS, CT_DIALOGSHEET, CT_DRAWING, CT_EXTERNAL_LINK, CT_IRM_PROTECTION,
    CT_MACROSHEET, CT_METADATA, CT_PIVOT_CACHE_DEFINITION, CT_PIVOT_CACHE_RECORDS, CT_PIVOT_TABLE,
    CT_QUERY_TABLE, CT_SHARED_STRINGS, CT_SIGNATURE_ORIGIN, CT_SIGNATURE_XML, CT_STYLES, CT_TABLE,
    CT_VBA, CT_VBA_SIGNATURE, CT_VML, CT_WORKBOOK_MARKER, CT_WORKSHEET, CT_XML, CellContentFixture,
    FixtureCompression, NAMESPACE_SPREADSHEETML_STRICT, NAMESPACE_SPREADSHEETML_TRANSITIONAL,
    NamespaceFlavor, OoxmlError, OoxmlResult, PartName, REL_NS_STRICT, REL_NS_TRANSITIONAL,
    RELS_MARKER, RELS_TYPE_OFFICE_DOCUMENT, RelsBuilder, RenderedPart, SIG_ORIGIN_REL_TYPE,
    SIG_SIGNATURE_REL_TYPE, SheetFeatureRelIds, SheetKind, WorkbookFixtureBuilder, ZipFixtureEntry,
    ZipPackageBuilder, rels_part_name, render_chart_skeleton, render_comments, render_connections,
    render_content_types, render_custom_xml_props, render_drawing_skeleton, render_external_link,
    render_metadata_skeleton, render_pivot_cache_definition, render_pivot_cache_records,
    render_pivot_table, render_query_table, render_shared_strings, render_sheet,
    render_signature_origin, render_signature_skeleton, render_styles_skeleton, render_table,
    render_vml_skeleton, render_workbook, sheet_kind_parts,
};

impl WorkbookFixtureBuilder {
    /// Builds the deterministic archive bytes.
    ///
    /// # Errors
    ///
    /// Returns typed errors for invalid sheet/address/relationship state,
    /// duplicate generated part names, invalid shared-string references,
    /// unknown part overrides, or ZIP writer failures.
    pub fn build(&self) -> OoxmlResult<Vec<u8>> {
        if self.sheets.is_empty() {
            return Err(OoxmlError::InvalidWorkbook {
                part: "xl/workbook.xml".to_owned(),
                detail: "fixture workbook must contain at least one sheet".to_owned(),
            });
        }
        let flavor = self.effective_flavor();
        let ns = match flavor {
            NamespaceFlavor::Strict => NAMESPACE_SPREADSHEETML_STRICT,
            _ => NAMESPACE_SPREADSHEETML_TRANSITIONAL,
        };
        let rel_ns = match flavor {
            NamespaceFlavor::Strict => REL_NS_STRICT,
            _ => REL_NS_TRANSITIONAL,
        };

        let mut workbook_rels = RelsBuilder::default();
        let mut sheet_workbook_rel_ids = Vec::with_capacity(self.sheets.len());
        for (index, sheet) in self.sheets.iter().enumerate() {
            let (directory, rel_suffix) = sheet_kind_parts(sheet.kind);
            let target = format!("{directory}/sheet{}.xml", index + 1);
            let rel_id = workbook_rels.add(&format!("{rel_ns}/{rel_suffix}"), &target, false);
            sheet_workbook_rel_ids.push(rel_id);
        }

        let mut body_parts: Vec<RenderedPart> = Vec::new();
        let mut next_drawing = 1usize;
        let mut next_pivot = 1usize;
        let mut next_query = 1usize;
        let mut pivot_caches: Vec<(u32, String)> = Vec::new();

        for (sheet_index, sheet) in self.sheets.iter().enumerate() {
            let (directory, sheet_ct) = match sheet.kind {
                SheetKind::Worksheet => ("worksheets", CT_WORKSHEET),
                SheetKind::ChartSheet => ("chartsheets", CT_CHARTSHEET),
                SheetKind::DialogSheet => ("dialogsheets", CT_DIALOGSHEET),
                SheetKind::MacroSheet => ("macrosheets", CT_MACROSHEET),
            };
            let sheet_part_name = format!("xl/{directory}/sheet{}.xml", sheet_index + 1);
            let mut sheet_rels = RelsBuilder::default();
            let mut ids = SheetFeatureRelIds::default();
            let mut local_parts: Vec<RenderedPart> = Vec::new();

            for table in &sheet.tables {
                let table_part = format!("xl/tables/table{}.xml", table.id);
                let rel_id = sheet_rels.add(
                    &format!("{rel_ns}/table"),
                    &format!("../tables/table{}.xml", table.id),
                    false,
                );
                ids.table_rel_ids.push(rel_id);
                local_parts.push(RenderedPart::new(
                    table_part,
                    render_table(table, ns)?,
                    CT_TABLE,
                ));
            }

            for hyperlink in &sheet.hyperlinks {
                let rel_id =
                    sheet_rels.add(&format!("{rel_ns}/hyperlink"), &hyperlink.target, true);
                ids.hyperlink_rel_ids.push(rel_id);
            }

            if !sheet.comments.is_empty() {
                let n = sheet_index + 1;
                ids.comments_rel_id = Some(sheet_rels.add(
                    &format!("{rel_ns}/comments"),
                    &format!("../comments{n}.xml"),
                    false,
                ));
                ids.legacy_drawing_rel_id = Some(sheet_rels.add(
                    &format!("{rel_ns}/vmlDrawing"),
                    &format!("../drawings/vmlDrawing{n}.vml"),
                    false,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/comments{n}.xml"),
                    render_comments(&sheet.comments, ns),
                    CT_COMMENTS,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/drawings/vmlDrawing{n}.vml"),
                    render_vml_skeleton(),
                    CT_VML,
                ));
            }

            if sheet.drawing_chart {
                let n = next_drawing;
                next_drawing += 1;
                ids.drawing_rel_id = Some(sheet_rels.add(
                    &format!("{rel_ns}/drawing"),
                    &format!("../drawings/drawing{n}.xml"),
                    false,
                ));
                let mut drawing_rels = RelsBuilder::default();
                drawing_rels.add(
                    &format!("{rel_ns}/chart"),
                    &format!("../charts/chart{n}.xml"),
                    false,
                );
                local_parts.push(RenderedPart::new(
                    format!("xl/drawings/drawing{n}.xml"),
                    render_drawing_skeleton(n),
                    CT_DRAWING,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/drawings/_rels/drawing{n}.xml.rels"),
                    drawing_rels.render(),
                    RELS_MARKER,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/charts/chart{n}.xml"),
                    render_chart_skeleton(n, rel_ns),
                    CT_CHART,
                ));
            }

            for pivot_name in &sheet.pivot_tables {
                let n = next_pivot;
                next_pivot += 1;
                ids.pivot_rel_ids.push(sheet_rels.add(
                    &format!("{rel_ns}/pivotTable"),
                    &format!("../pivotTables/pivotTable{n}.xml"),
                    false,
                ));
                let workbook_rel_id = workbook_rels.add(
                    &format!("{rel_ns}/pivotCacheDefinition"),
                    &format!("pivotCache/pivotCacheDefinition{n}.xml"),
                    false,
                );
                pivot_caches.push((u32::try_from(n).unwrap_or(u32::MAX), workbook_rel_id));
                let mut pivot_table_rels = RelsBuilder::default();
                pivot_table_rels.add(
                    &format!("{rel_ns}/pivotCacheDefinition"),
                    &format!("../pivotCache/pivotCacheDefinition{n}.xml"),
                    false,
                );
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotTables/pivotTable{n}.xml"),
                    render_pivot_table(pivot_name, n, &sheet.name, ns),
                    CT_PIVOT_TABLE,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotTables/_rels/pivotTable{n}.xml.rels"),
                    pivot_table_rels.render(),
                    RELS_MARKER,
                ));
                let mut cache_rels = RelsBuilder::default();
                cache_rels.add(
                    &format!("{rel_ns}/pivotCacheRecords"),
                    &format!("pivotCacheRecords{n}.xml"),
                    false,
                );
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotCache/pivotCacheDefinition{n}.xml"),
                    render_pivot_cache_definition(&sheet.name, ns, rel_ns),
                    CT_PIVOT_CACHE_DEFINITION,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotCache/_rels/pivotCacheDefinition{n}.xml.rels"),
                    cache_rels.render(),
                    RELS_MARKER,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/pivotCache/pivotCacheRecords{n}.xml"),
                    render_pivot_cache_records(ns, rel_ns),
                    CT_PIVOT_CACHE_RECORDS,
                ));
            }

            for query_name in &sheet.query_tables {
                let n = next_query;
                next_query += 1;
                ids.query_table_rel_ids.push(sheet_rels.add(
                    &format!("{rel_ns}/queryTable"),
                    &format!("../queryTables/queryTable{n}.xml"),
                    false,
                ));
                local_parts.push(RenderedPart::new(
                    format!("xl/queryTables/queryTable{n}.xml"),
                    render_query_table(query_name, ns),
                    CT_QUERY_TABLE,
                ));
            }

            let sheet_xml = render_sheet(sheet, ns, rel_ns, &ids, self.shared_strings.len())?;
            body_parts.push(RenderedPart::new(
                sheet_part_name.clone(),
                sheet_xml,
                sheet_ct,
            ));
            if !sheet_rels.is_empty() {
                body_parts.push(RenderedPart::new(
                    rels_part_name(&sheet_part_name),
                    sheet_rels.render(),
                    RELS_MARKER,
                ));
            }
            body_parts.extend(local_parts);
        }

        if !self.shared_strings.is_empty() {
            workbook_rels.add(
                &format!("{rel_ns}/sharedStrings"),
                "sharedStrings.xml",
                false,
            );
            let shared_count: usize = self
                .sheets
                .iter()
                .map(|sheet| {
                    sheet
                        .cells
                        .values()
                        .filter(|cell| matches!(cell.content, CellContentFixture::SharedString(_)))
                        .count()
                })
                .sum();
            body_parts.push(RenderedPart::new(
                "xl/sharedStrings.xml",
                render_shared_strings(&self.shared_strings, shared_count, ns),
                CT_SHARED_STRINGS,
            ));
        }
        if self.include_styles {
            workbook_rels.add(&format!("{rel_ns}/styles"), "styles.xml", false);
            body_parts.push(RenderedPart::new(
                "xl/styles.xml",
                render_styles_skeleton(ns),
                CT_STYLES,
            ));
        }
        if self.include_metadata {
            workbook_rels.add(&format!("{rel_ns}/sheetMetadata"), "metadata.xml", false);
            body_parts.push(RenderedPart::new(
                "xl/metadata.xml",
                render_metadata_skeleton(ns),
                CT_METADATA,
            ));
        }

        let mut external_reference_rel_ids = Vec::new();
        for (index, (target, sheet_names)) in self.external_links.iter().enumerate() {
            let n = index + 1;
            let rel_id = workbook_rels.add(
                &format!("{rel_ns}/externalLink"),
                &format!("externalLinks/externalLink{n}.xml"),
                false,
            );
            external_reference_rel_ids.push(rel_id);
            let mut link_rels = RelsBuilder::default();
            link_rels.add(&format!("{rel_ns}/externalLinkPath"), target, true);
            body_parts.push(RenderedPart::new(
                format!("xl/externalLinks/externalLink{n}.xml"),
                render_external_link(sheet_names, ns, rel_ns),
                CT_EXTERNAL_LINK,
            ));
            body_parts.push(RenderedPart::new(
                format!("xl/externalLinks/_rels/externalLink{n}.xml.rels"),
                link_rels.render(),
                RELS_MARKER,
            ));
        }

        let needs_connections = self.include_connections
            || self
                .sheets
                .iter()
                .any(|sheet| !sheet.query_tables.is_empty());
        if needs_connections {
            workbook_rels.add(&format!("{rel_ns}/connections"), "connections.xml", false);
            body_parts.push(RenderedPart::new(
                "xl/connections.xml",
                render_connections(ns),
                CT_CONNECTIONS,
            ));
        }

        if let Some(vba_project) = &self.vba_project {
            workbook_rels.add(&format!("{rel_ns}/vbaProject"), "vbaProject.bin", false);
            body_parts.push(RenderedPart::new(
                "xl/vbaProject.bin",
                vba_project.clone(),
                CT_VBA,
            ));
        }
        if let Some(signature) = &self.vba_project_signature {
            workbook_rels.add(
                &format!("{rel_ns}/vbaProjectSignature"),
                "vbaProjectSignature.bin",
                false,
            );
            body_parts.push(RenderedPart::new(
                "xl/vbaProjectSignature.bin",
                signature.clone(),
                CT_VBA_SIGNATURE,
            ));
        }
        if self.include_irm_protection {
            body_parts.push(RenderedPart::new(
                "xl/irmProtection.xml",
                br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><irmProtection xmlns="urn:teburu:irm" marker="rights-management"/>"#.to_vec(),
                CT_IRM_PROTECTION,
            ));
        }

        let mut root_rels = RelsBuilder::default();
        root_rels.add(
            &format!("{rel_ns}/{RELS_TYPE_OFFICE_DOCUMENT}"),
            "xl/workbook.xml",
            false,
        );
        if let Some(custom_xml) = &self.custom_xml {
            root_rels.add(&format!("{rel_ns}/customXml"), "customXml/item1.xml", false);
            body_parts.push(RenderedPart::new(
                "customXml/item1.xml",
                custom_xml.as_bytes().to_vec(),
                CT_XML,
            ));
            body_parts.push(RenderedPart::new(
                "customXml/itemProps1.xml",
                render_custom_xml_props(),
                CT_CUSTOM_XML_PROPS,
            ));
            let mut custom_rels = RelsBuilder::default();
            custom_rels.add(&format!("{rel_ns}/customXmlProps"), "itemProps1.xml", false);
            body_parts.push(RenderedPart::new(
                "customXml/_rels/item1.xml.rels",
                custom_rels.render(),
                RELS_MARKER,
            ));
        }
        if self.signature_marker {
            root_rels.add(SIG_ORIGIN_REL_TYPE, "_xmlsignatures/origin.sigs", false);
            body_parts.push(RenderedPart::new(
                "_xmlsignatures/origin.sigs",
                render_signature_origin(),
                CT_SIGNATURE_ORIGIN,
            ));
            let mut signature_rels = RelsBuilder::default();
            signature_rels.add(SIG_SIGNATURE_REL_TYPE, "sig1.xml", false);
            body_parts.push(RenderedPart::new(
                "_xmlsignatures/_rels/origin.sigs.rels",
                signature_rels.render(),
                RELS_MARKER,
            ));
            body_parts.push(RenderedPart::new(
                "_xmlsignatures/sig1.xml",
                render_signature_skeleton(),
                CT_SIGNATURE_XML,
            ));
        }

        for opaque in &self.opaque_parts {
            PartName::new(opaque.name.clone()).map_err(|error| OoxmlError::InvalidPartName {
                name: opaque.name.clone(),
                detail: error.to_string(),
            })?;
            body_parts.push(RenderedPart::new(
                opaque.name.clone(),
                opaque.payload.clone(),
                opaque.content_type.clone(),
            ));
        }

        let workbook_xml = render_workbook(
            self,
            ns,
            rel_ns,
            &sheet_workbook_rel_ids,
            &external_reference_rel_ids,
            &pivot_caches,
        )?;

        let mut ordered_parts = vec![
            RenderedPart::new(
                "xl/workbook.xml",
                workbook_xml.into_bytes(),
                CT_WORKBOOK_MARKER,
            ),
            RenderedPart::new(
                "xl/_rels/workbook.xml.rels",
                workbook_rels.render(),
                RELS_MARKER,
            ),
        ];
        ordered_parts.extend(body_parts);

        let mut seen_names: BTreeSet<String> = BTreeSet::new();
        for part in &ordered_parts {
            if !seen_names.insert(part.name.clone()) {
                return Err(OoxmlError::DuplicatePart {
                    name: part.name.clone(),
                });
            }
        }

        let content_types = render_content_types(&ordered_parts, self.kind);
        let mut final_parts = Vec::with_capacity(ordered_parts.len() + 2);
        final_parts.push(RenderedPart::new(
            "[Content_Types].xml",
            content_types.into_bytes(),
            CONTENT_TYPES_MARKER,
        ));
        final_parts.push(RenderedPart::new(
            "_rels/.rels",
            root_rels.render(),
            RELS_MARKER,
        ));
        final_parts.extend(ordered_parts);

        for (name, payload) in &self.overrides {
            let Some(part) = final_parts.iter_mut().find(|part| &part.name == name) else {
                return Err(OoxmlError::PartNotFound { name: name.clone() });
            };
            part.payload = payload.clone();
        }

        let mut zip = ZipPackageBuilder::new();
        zip.default_dos_time(self.zip_dos_date, self.zip_dos_time);
        zip.zip64(self.zip64);
        zip.default_compression(if self.zip_stored {
            FixtureCompression::Stored
        } else {
            FixtureCompression::Deflated
        });
        if let Some(comment) = &self.zip_archive_comment {
            zip.archive_comment(comment.clone());
        }
        for directory in &self.zip_directories {
            zip.add_directory(directory.clone());
        }
        for part in final_parts {
            let compression = if self.zip_stored {
                FixtureCompression::Stored
            } else {
                FixtureCompression::Deflated
            };
            zip.add_fixture_entry(ZipFixtureEntry {
                name: part.name,
                payload: part.payload,
                compression,
                dos_date: self.zip_dos_date,
                dos_time: self.zip_dos_time,
                comment: self.zip_entry_comment.clone(),
                extra: self.zip_extra_fields.clone(),
                zip64: self.zip64,
            });
        }
        zip.build()
    }
}
