use super::*;

#[test]
fn patch_preserves_declaration_whitespace_comments_pis_cdata_entities_and_unknown_tokens() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!-- top comment -->
<?custom-pi keep="this"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:m="urn:meta">
  <dimension ref="A1:C2"/>
  <sheetData>
    <!-- row comment -->
    <row r="1" customRow="yes">
      <c r="A1" s="2" customCell="keep me" t="n"><v>1</v></c>
      <c r="B1"><v><![CDATA[12]]></v></c>
      <c r="C1"><f>A1 &amp; B1</f><v>3</v></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>a &lt;tag&gt; &amp; more</t></is></c>
    </row>
  </sheetData>
  <mergeCells count="1"><mergeCell ref="A2:A2"/></mergeCells>
  <extLst><ext uri="{X}"><m:opaque data="???"/></ext></extLst>
</worksheet>
"#;
    let out = patch_default(
        xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(7.0).expect("finite"),
        }],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    let expected = xml.replace(
        r#"<c r="A1" s="2" customCell="keep me" t="n"><v>1</v></c>"#,
        r#"<c r="A1" s="2" customCell="keep me" t="n"><v>7</v></c>"#,
    );
    assert_eq!(out_text, expected);
    assert!(out_text.contains("<![CDATA[12]]>"));
    assert!(out_text.contains("A1 &amp; B1"));
    assert!(out_text.contains("a &lt;tag&gt; &amp; more"));
    assert!(out_text.contains("<!-- row comment -->"));
    assert!(out_text.contains("<?custom-pi keep=\"this\"?>"));
    assert!(out_text.contains(r#"<m:opaque data="???"/>"#));
}

#[test]
fn patch_preserves_attribute_order_quotes_and_cell_metadata_attrs() {
    let xml = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c t='n' r='A1' s='3' cm='2' vm='4' custom="x"> <v>1</v> </c></row></sheetData></worksheet>"#;
    let out = patch_default(
        xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::boolean(true),
        }],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    assert!(
        out_text.contains(r#"<c t='b' r='A1' s='3' cm='2' vm='4' custom="x"> <v>1</v> </c>"#),
        "{out_text}"
    );
    // Existing whitespace/comments inside cell body are preserved: only <v> span changes.
    assert!(out_text.contains("<v>1</v>"));
}

#[test]
fn patch_updates_existing_cell_value_types_and_clears_cell() {
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1" t="n"><v>3</v></c><c r="D1" t="b"><v>1</v></c><c r="E1" t="e"><v>#N/A</v></c></row>"#,
    );
    let patches = [
        CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("hi & <there> \"quoted\" 'x'"),
        },
        CellPatch::SetValue {
            addr: a1("B1"),
            value: CellValue::number(2.5).expect("finite"),
        },
        CellPatch::SetValue {
            addr: a1("C1"),
            value: CellValue::boolean(false),
        },
        CellPatch::SetValue {
            addr: a1("D1"),
            value: CellValue::error(ExcelError::Div0),
        },
        CellPatch::Clear { addr: a1("E1") },
    ];
    let out = patch_default(&xml, &patches);
    let out_text = std::str::from_utf8(&out).expect("utf8");
    assert!(out_text.contains(
        r#"<c r="A1" t="inlineStr"><is><t>hi &amp; &lt;there&gt; "quoted" 'x'</t></is></c>"#
    ));
    assert!(out_text.contains(r#"<c r="B1"><v>2.5</v></c>"#));
    assert!(out_text.contains(r#"<c r="C1" t="b"><v>0</v></c>"#));
    assert!(out_text.contains(r#"<c r="D1" t="e"><v>#DIV/0!</v></c>"#));
    assert!(!out_text.contains("E1"));
}

#[test]
fn patch_preserves_leading_trailing_whitespace_and_escapes_cr() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let text = "  lead\ttrail  \r\n";
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text(text),
        }],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    assert!(out_text.contains(r#"<is><t xml:space="preserve">"#));
    assert!(out_text.contains("&#xD;"));
    // Re-import through a package to verify exact round-trip.
    let bytes = single_sheet_bytes(out_text);
    let doc = import_doc(&bytes);
    let cell = doc.cell(&sheet_id(&doc), a1("A1")).expect("cell");
    assert_eq!(cell.value().and_then(CellValue::as_text), Some(text));
}

#[test]
fn patch_formula_strips_equals_escapes_text_and_drops_stale_cache_by_default() {
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1"><f>OLD()</f><v>99</v></c><c r="B1" t="str"><f>x</f><v>old</v></c></row>"#,
    );
    let out = patch_default(
        &xml,
        &[CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("=IF(A1<2,\"a&b\",\"c\")")
                .with_cached_value(CellValue::number(5.0).expect("finite")),
        }],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    assert!(out_text.contains(r#"<c r="A1"><f>IF(A1&lt;2,"a&amp;b","c")</f></c>"#));
    assert!(!out_text.contains("OLD()"));
    assert!(!out_text.contains("<v>99</v>"));
    // Unrelated B1 formula/cache kept byte-identical.
    assert!(out_text.contains(r#"<c r="B1" t="str"><f>x</f><v>old</v></c>"#));
}

#[test]
fn patch_cached_formula_modes_write_computed_and_mark_recalc() {
    let xml = worksheet_xml(
        r#"<row r="1"><c r="A1"><f>1</f><v>1</v></c><c r="B1"><f>1</f><v>1</v></c><c r="C1"><f>1</f><v>1</v></c><c r="D1"><f>1</f><v>1</v></c></row>"#,
    );
    let patches = [
        CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("1+1")
                .with_cached_value(CellValue::number(2.0).expect("finite")),
        },
        CellPatch::SetFormula {
            addr: a1("B1"),
            formula: Formula::normal("1+1").with_cached_value(CellValue::text("a&b")),
        },
        CellPatch::SetFormula {
            addr: a1("C1"),
            formula: Formula::normal("1+1").with_cached_value(CellValue::boolean(true)),
        },
        CellPatch::SetFormula {
            addr: a1("D1"),
            formula: Formula::normal("1+1").with_cached_value(CellValue::error(ExcelError::Na)),
        },
    ];
    let computed = patch_worksheet(
        xml.as_bytes(),
        &patches,
        &EmitOptions {
            cached_values: CachedValueMode::WriteComputed,
        },
        &Limits::default(),
    )
    .expect("write computed");
    let computed_text = std::str::from_utf8(&computed).expect("utf8");
    assert!(computed_text.contains(r#"<c r="A1"><f>1+1</f><v>2</v></c>"#));
    assert!(computed_text.contains(r#"<c r="B1" t="str"><f>1+1</f><v>a&amp;b</v></c>"#));
    assert!(computed_text.contains(r#"<c r="C1" t="b"><f>1+1</f><v>1</v></c>"#));
    assert!(computed_text.contains(r#"<c r="D1" t="e"><f>1+1</f><v>#N/A</v></c>"#));

    let recalc = patch_worksheet(
        xml.as_bytes(),
        &patches,
        &EmitOptions {
            cached_values: CachedValueMode::MarkRecalc,
        },
        &Limits::default(),
    )
    .expect("mark recalc");
    let recalc_text = std::str::from_utf8(&recalc).expect("utf8");
    assert!(recalc_text.contains(r#"<c r="A1"><f>1+1</f></c>"#));
    assert!(recalc_text.contains(r#"<c r="B1"><f>1+1</f></c>"#));
    assert!(!recalc_text.contains("<v>2</v>"));
}

#[test]
fn patch_inserts_cells_in_sorted_order_and_preserves_other_cells() {
    let xml = r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:C2"/><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="C1"><v>3</v></c></row></sheetData></worksheet>"#;
    let out = patch_default(
        xml,
        &[
            CellPatch::SetValue {
                addr: a1("B1"),
                value: CellValue::number(2.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("B2"),
                value: CellValue::number(4.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("D3"),
                value: CellValue::number(5.0).expect("finite"),
            },
        ],
    );
    let out_text = std::str::from_utf8(&out).expect("utf8");
    let a = out_text.find(r#"<c r="A1">"#).expect("A1");
    let b = out_text.find(r#"<c r="B1">"#).expect("B1");
    let c = out_text.find(r#"<c r="C1">"#).expect("C1");
    assert!(a < b && b < c, "{out_text}");
    let r1 = out_text.find(r#"<row r="1">"#).expect("row1");
    let r2 = out_text.find(r#"<row r="2">"#).expect("row2");
    let r3 = out_text.find(r#"<row r="3">"#).expect("row3");
    assert!(r1 < r2 && r2 < r3, "{out_text}");
    assert!(
        out_text.contains(r#"<dimension ref="A1:D3"/>"#),
        "{out_text}"
    );
    // Untouched prefix/suffix bytes survive.
    assert!(out_text.starts_with(r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:D3"/><sheetData>"#));
    assert!(out_text.ends_with("</sheetData></worksheet>"));
}

#[test]
fn patch_expands_self_closing_row_sheet_data_and_root_elements() {
    let row_xml = worksheet_xml(r#"<row r="1"/>"#);
    let row_out = patch_default(
        &row_xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(1.0).expect("finite"),
        }],
    );
    let row_text = std::str::from_utf8(&row_out).expect("utf8");
    assert!(row_text.contains(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#));

    let sd_xml = format!(r#"<worksheet xmlns="{MAIN_NS}"><sheetData/></worksheet>"#);
    let sd_out = patch_default(
        &sd_xml,
        &[CellPatch::SetValue {
            addr: a1("B2"),
            value: CellValue::number(2.0).expect("finite"),
        }],
    );
    let sd_text = std::str::from_utf8(&sd_out).expect("utf8");
    assert!(sd_text.contains(r#"<sheetData><row r="2"><c r="B2"><v>2</v></c></row></sheetData>"#));

    let missing_sd = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><mergeCells count="1"><mergeCell ref="A1:A2"/></mergeCells></worksheet>"#
    );
    let missing_out = patch_default(
        &missing_sd,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(3.0).expect("finite"),
        }],
    );
    let missing_text = std::str::from_utf8(&missing_out).expect("utf8");
    let sd_pos = missing_text.find("<sheetData>").expect("sheetData");
    let mc_pos = missing_text.find("<mergeCells").expect("mergeCells");
    assert!(sd_pos < mc_pos);
    assert!(missing_text.contains("<row r=\"1\"><c r=\"A1\"><v>3</v></c></row>"));

    let root_self = format!(r#"<worksheet xmlns="{MAIN_NS}"/>"#);
    let root_out = patch_default(
        &root_self,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(4.0).expect("finite"),
        }],
    );
    let root_text = std::str::from_utf8(&root_out).expect("utf8");
    assert_eq!(
        root_text,
        format!(
            r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1"><v>4</v></c></row></sheetData></worksheet>"#
        )
    );
}

#[test]
fn patch_sheet_data_self_closing_out_of_order_rows_updates_dimension_once() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="5"><c r="A5"><v>5</v></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("B1"),
                value: CellValue::number(1.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("C2"),
                value: CellValue::number(2.0).expect("finite"),
            },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    let r1 = text.find(r#"<row r="1">"#).expect("row1");
    let r2 = text.find(r#"<row r="2">"#).expect("row2");
    let r5 = text.find(r#"<row r="5">"#).expect("row5");
    assert!(r1 < r2 && r2 < r5);
    // No dimension element existed; none is fabricated.
    assert!(!text.contains("<dimension"));
}

#[test]
fn patch_handles_rows_and_cells_without_r_and_updates_inferred_cells() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row><c><v>1</v></c><c><v>2</v></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(9.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("B1"),
                value: CellValue::number(8.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("C1"),
                value: CellValue::number(7.0).expect("finite"),
            },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.contains("<c><v>9</v></c>"), "{text}");
    assert!(text.contains("<c><v>8</v></c>"), "{text}");
    assert!(text.contains(r#"<c r="C1"><v>7</v></c>"#), "{text}");
    let bytes = single_sheet_bytes(text);
    let doc = import_doc(&bytes);
    let sid = sheet_id(&doc);
    assert_eq!(
        doc.cell(&sid, a1("A1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(9.0)
    );
    assert_eq!(
        doc.cell(&sid, a1("B1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(8.0)
    );
    assert_eq!(
        doc.cell(&sid, a1("C1"))
            .and_then(|c| c.value())
            .and_then(CellValue::as_number),
        Some(7.0)
    );
}

#[test]
fn patch_preserves_unknown_cell_children_and_ext_lst_when_adding_value() {
    let xml = format!(
        r#"<worksheet xmlns="{MAIN_NS}" xmlns:x14="urn:x14"><sheetData><row r="1"><c r="A1" s="1"><extLst><ext uri="{{CELL-EXT}}"><x14:thing/></ext></extLst></c></row></sheetData></worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("value"),
        }],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    let is_pos = text.find("<is><t>value</t></is>").expect("inline string");
    let ext_pos = text.find("<extLst>").expect("extLst");
    assert!(is_pos < ext_pos, "{text}");
    assert!(text.contains(r#"<x14:thing/>"#));
    assert!(text.contains(r#"s="1""#));
}

#[test]
fn patch_style_only_blank_cell_expansion_preserves_style() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1" s="7"/></row>"#);
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(45000.0).expect("finite"),
        }],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(
        text.contains(r#"<c r="A1" s="7"><v>45000</v></c>"#),
        "{text}"
    );
}

#[test]
fn patch_strict_namespace_and_arbitrary_prefixes() {
    let xml = format!(
        r#"<?xml version="1.0"?><x:worksheet xmlns:x="{STRICT_NS}"><x:dimension ref="A1:A1"/><x:sheetData><x:row r="1"><x:c r="A1"><x:v>1</x:v></x:c></x:row></x:sheetData><x:extLst><x:ext uri="{{E}}"/></x:extLst></x:worksheet>"#
    );
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(10.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("B2"),
                value: CellValue::text("prefixed"),
            },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.starts_with(r#"<?xml version="1.0"?><x:worksheet xmlns:x="http://purl.oclc.org/ooxml/spreadsheetml/main">"#));
    assert!(
        text.contains(r#"<x:c r="A1"><x:v>10</x:v></x:c>"#),
        "{text}"
    );
    assert!(
        text.contains(r#"<x:sheetData><x:row r="1"><x:c r="A1"><x:v>10</x:v></x:c></x:row><x:row r="2"><x:c r="B2" t="inlineStr"><x:is><x:t>prefixed</x:t></x:is></x:c></x:row></x:sheetData>"#),
        "{text}"
    );
    assert!(text.contains(r#"<x:extLst><x:ext uri="{E}"/></x:extLst>"#));
    assert!(text.contains(r#"<x:dimension ref="A1:B2"/>"#));
}

#[test]
fn patch_worksheet_patcher_builder_matches_functional_api() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let mut patcher = WorksheetPatcher::new(xml.as_bytes(), &Limits::default()).expect("scan");
    patcher
        .set_value(a1("A1"), CellValue::boolean(true))
        .expect("set value");
    patcher
        .set_formula(a1("B1"), Formula::normal("A1+1"))
        .expect("set formula");
    patcher.clear(a1("C1"));
    let built = patcher
        .finish(&default_options(), &Limits::default())
        .expect("finish");
    let direct = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::boolean(true),
            },
            CellPatch::SetFormula {
                addr: a1("B1"),
                formula: Formula::normal("A1+1"),
            },
            CellPatch::Clear { addr: a1("C1") },
        ],
    );
    assert_eq!(built, direct);
}

#[test]
fn patch_inserts_into_wide_row_and_multiple_missing_rows_in_single_pass() {
    let mut existing = String::from(r#"<row r="1">"#);
    for col in [1u32, 3, 5, 7, 9, 11, 13, 15] {
        let addr = CellAddr::new(1, col).expect("addr");
        existing.push_str(&format!(r#"<c r="{}"><v>{col}</v></c>"#, addr.to_a1()));
    }
    existing.push_str("</row>");
    let xml = worksheet_xml(&existing);
    let out = patch_default(
        &xml,
        &[
            CellPatch::SetValue {
                addr: a1("B1"),
                value: CellValue::number(2.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("H1"),
                value: CellValue::number(8.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("P1"),
                value: CellValue::number(16.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("A3"),
                value: CellValue::number(30.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("B5"),
                value: CellValue::number(50.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("A5"),
                value: CellValue::number(49.0).expect("finite"),
            },
        ],
    );
    let text = std::str::from_utf8(&out).expect("utf8");
    assert!(text.contains(r#"<c r="B1"><v>2</v></c><c r="C1"><v>3</v></c>"#));
    assert!(text.contains(r#"<c r="H1"><v>8</v></c><c r="I1"><v>9</v></c>"#));
    assert!(text.contains(r#"<c r="P1"><v>16</v></c></row>"#));
    assert!(text.contains(
        r#"<row r="3"><c r="A3"><v>30</v></c></row><row r="5"><c r="A5"><v>49</v></c><c r="B5"><v>50</v></c></row>"#
    ));
}

#[test]
fn worksheet_patcher_and_find_workbook_part_honor_caller_limits() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let strict = Limits {
        max_formula_depth: 1,
        ..Limits::default()
    };
    let mut patcher = WorksheetPatcher::new(xml.as_bytes(), &strict).expect("scan");
    let err = patcher
        .set_formula(a1("B1"), Formula::normal("((1+2)+3)"))
        .expect_err("strict depth must reject eagerly");
    assert!(matches!(err, OoxmlError::InvalidFormula { .. }), "{err:?}");

    let raised = Limits {
        max_formula_depth: 300,
        ..Limits::default()
    };
    let deep_formula = format!("{}1{}", "(".repeat(260), ")".repeat(260));
    let xml_for_thread = xml.clone();
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let mut patcher = WorksheetPatcher::new(xml_for_thread.as_bytes(), &raised)
                .expect("scan with raised depth");
            patcher
                .set_formula(a1("B1"), Formula::normal(deep_formula))
                .expect("raised depth must accept eagerly");
            let out = patcher
                .finish(&default_options(), &raised)
                .expect("finish with raised depth");
            assert!(std::str::from_utf8(&out).expect("utf8").contains("B1"));
        })
        .expect("spawn")
        .join()
        .expect("thread");

    // Build a document whose workbook part has no role and non-default path, so
    // `find_workbook_part` must parse `_rels/.rels` using the caller's limits.
    let mut pkg = teburu_core::Package::new();
    let ct_xml = br#"<Types/>"#;
    pkg.insert_part(teburu_core::PackagePart::new(
        teburu_core::PartName::new("[Content_Types].xml").expect("ct"),
        ct_xml.to_vec(),
    ))
    .expect("insert ct");
    let rels_xml = br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/book.xml"/></Relationships>"#;
    pkg.insert_part(teburu_core::PackagePart::new(
        teburu_core::PartName::new("_rels/.rels").expect("rels"),
        rels_xml.to_vec(),
    ))
    .expect("insert rels");
    pkg.insert_part(teburu_core::PackagePart::new(
        teburu_core::PartName::new("xl/book.xml").expect("book"),
        br#"<workbook/>"#.to_vec(),
    ))
    .expect("insert book");
    let mut wb = teburu_core::Workbook::new(teburu_core::WorkbookId::derive(&[b"limits-wb"]));
    wb.add_sheet(teburu_core::Sheet::new(
        teburu_core::SheetId::derive_for_workbook(wb.id(), "Sheet1"),
        teburu_core::SheetName::new("Sheet1").expect("name"),
        teburu_core::SheetKind::Worksheet,
    ))
    .expect("sheet");
    let doc = teburu_core::WorkbookDocument::new(pkg, wb, Limits::default()).expect("doc");
    let tiny = Limits {
        max_entry_bytes: 32,
        ..Limits::default()
    };
    let err = emit_document(&doc, default_options(), &tiny).expect_err("tiny limit must fail");
    assert!(
        matches!(err, OoxmlError::PartTooLarge { ref part, .. } if part == "_rels/.rels"),
        "{err:?}"
    );
}

#[test]
fn patch_prefixed_cells_avoid_double_prefix_for_colliding_prefixes() {
    for prefix in ["iso", "is", "t", "tb", "v", "vml", "f"] {
        let xml = format!(
            concat!(
                r#"<?xml version="1.0"?>"#,
                r#"<{p}:worksheet xmlns:{p}="{ns}">"#,
                r#"<{p}:sheetData>"#,
                r#"<{p}:row r="1">"#,
                r#"<{p}:c r="A1"><{p}:v>1</{p}:v></{p}:c>"#,
                r#"<{p}:c r="B1"><{p}:v>2</{p}:v></{p}:c>"#,
                r#"<{p}:c r="C1"><{p}:f>1+1</{p}:f><{p}:v>2</{p}:v></{p}:c>"#,
                r#"</{p}:row>"#,
                r#"</{p}:sheetData>"#,
                r#"</{p}:worksheet>"#,
            ),
            p = prefix,
            ns = MAIN_NS,
        );
        let patches = [
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(42.0).expect("finite"),
            },
            CellPatch::SetValue {
                addr: a1("B1"),
                value: CellValue::text("  hello <v> "),
            },
            CellPatch::SetFormula {
                addr: a1("C1"),
                formula: Formula::normal("A1+1")
                    .with_cached_value(CellValue::number(43.0).expect("finite")),
            },
            CellPatch::SetValue {
                addr: a1("D2"),
                value: CellValue::text("new"),
            },
        ];
        let out = patch_worksheet(
            xml.as_bytes(),
            &patches,
            &EmitOptions {
                cached_values: CachedValueMode::WriteComputed,
            },
            &Limits::default(),
        )
        .expect("patch succeeds");
        let text = std::str::from_utf8(&out).expect("utf8");
        assert!(
            !text.contains(&format!("<{prefix}:{prefix}:")),
            "double-prefixed output for prefix {prefix:?}: {text}"
        );
        assert!(
            text.contains(&format!("<{prefix}:v>42</{prefix}:v>")),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "<{prefix}:is><{prefix}:t xml:space=\"preserve\">  hello &lt;v&gt; </{prefix}:t></{prefix}:is>"
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "<{prefix}:f>A1+1</{prefix}:f><{prefix}:v>43</{prefix}:v>"
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "<{prefix}:is><{prefix}:t>new</{prefix}:t></{prefix}:is>"
            )),
            "{text}"
        );

        let bytes = single_sheet_bytes(text);
        let report = teburu_ooxml::validate::validate_bytes(&bytes, &Limits::default());
        assert!(report.is_valid(), "prefix {prefix:?} invalid: {report:?}");
        let doc = import_doc(&bytes);
        let sid = sheet_id(&doc);
        assert_eq!(
            doc.cell(&sid, a1("A1"))
                .and_then(teburu_core::Cell::value)
                .and_then(CellValue::as_number),
            Some(42.0)
        );
        assert_eq!(
            doc.cell(&sid, a1("B1"))
                .and_then(teburu_core::Cell::value)
                .and_then(CellValue::as_text),
            Some("  hello <v> ")
        );
        assert_eq!(
            doc.cell(&sid, a1("C1"))
                .and_then(teburu_core::Cell::formula)
                .map(|f| (
                    f.raw_text(),
                    f.cached_value().and_then(CellValue::as_number)
                )),
            Some(("A1+1", Some(43.0)))
        );
        assert_eq!(
            doc.cell(&sid, a1("D2"))
                .and_then(teburu_core::Cell::value)
                .and_then(CellValue::as_text),
            Some("new")
        );
    }
}
