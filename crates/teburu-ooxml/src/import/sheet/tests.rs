use super::*;
use std::io::Read;

struct OneByte<'a>(&'a [u8]);
impl Read for OneByte<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(1);
        self.0.read(&mut buf[..n])
    }
}

fn compare(xml: &str, depth: u32, budget: u64) -> OoxmlResult<SheetData> {
    let shared = SharedStrings {
        entries: teburu_core::sheet::SharedText::new(vec!["shared".into()]),
        guides: BTreeMap::from([(0, Arc::from("reading"))]),
        copied: std::cell::Cell::new(0),
        max_copied: u64::MAX,
    };
    let limits = Limits::default().with_max_xml_depth(depth);
    let empty_cm = BTreeSet::new();
    let parse = |input: &mut dyn Read| {
        parse_worksheet(
            "sheet",
            input,
            &shared,
            &empty_cm,
            DateSystem::default(),
            &limits,
            budget,
            None,
        )
    };
    let result = parse(&mut xml.as_bytes());
    assert_eq!(result, parse(&mut OneByte(xml.as_bytes())));
    result
}

#[test]
fn buffered_cells_match_single_byte_events_across_bands() {
    let mut xml = String::from("<worksheet><sheetData>");
    for r in 1..=540 {
        use std::fmt::Write;
        write!(xml,r#"<row r="{r}"><c r="A{r}" s="0"><v>-1.2E+3</v></c><c r="B{r}" t="s"><v>0</v></c><c r="C{r}"><v>&#52;</v></c><c><f>A1</f><v>42</v></c></row>"#).unwrap();
    }
    xml.push_str("</sheetData></worksheet>");
    let data = compare(&xml, 5, 2160).unwrap();
    assert_eq!(data.len(), 2160);
    assert_eq!(
        data.phonetic(CellAddr::parse_a1("B257").unwrap()),
        Some("reading")
    );
    assert_eq!(
        data.get(CellAddr::parse_a1("A512").unwrap())
            .unwrap()
            .style_index(),
        Some(0)
    );
    assert!(matches!(
        compare(&xml, 4, 2160),
        Err(OoxmlError::XmlDepthExceeded { .. })
    ));
    assert!(matches!(
        compare(&xml, 5, 2159),
        Err(OoxmlError::CellLimitExceeded { .. })
    ));
}

#[test]
fn direct_formula_cells_preserve_cached_values_styles_and_limits() {
    let xml = r#"<worksheet><sheetData><row r="1"><c r="A1"><f>1+1</f><v>2</v></c><c r="B1"><f>A1&amp;A1</f></c><c r="C1" s="3"><f>SUM(A1:A1)</f><v>1.5e2</v></c></row></sheetData></worksheet>"#;
    let data = compare(xml, 5, 3).unwrap();
    assert_eq!(data.len(), 3);
    assert_eq!(
        data.get(CellAddr::parse_a1("C1").unwrap())
            .unwrap()
            .style_index(),
        Some(3)
    );
    assert!(matches!(
        compare(xml, 4, 3),
        Err(OoxmlError::XmlDepthExceeded { .. })
    ));
    assert!(matches!(
        compare(xml, 5, 2),
        Err(OoxmlError::CellLimitExceeded { .. })
    ));
}

#[test]
fn direct_cells_do_not_bypass_xml_or_semantic_checks() {
    for cell in [
        r#"<c r="A1"><v>1e9999</v></c>"#,
        r#"<c r="A1"><v>2</v></c><c r="A1"><v>3</v></c>"#,
        r#"<c r="B2"><v>2</v></c>"#,
        r#"<c r="B1" t="s"><v>1</v></c>"#,
        r#"<c r="B1" x:r="A1"><v>1</v></c>"#,
        r#"<c r="B1"><v>1</v></c><c r="C1"><v>1</w></c>"#,
        r#"<c r="B1"><v>1</v></c><c r="C1"><v>&bad;</v></c>"#,
    ] {
        let xml = format!("<worksheet><sheetData><row>{cell}</row></sheetData></worksheet>");
        assert!(compare(&xml, 5, 2).is_err());
    }
}

#[test]
fn direct_styled_blanks_and_shared_strings_match_events() {
    let xml = r#"<worksheet><sheetData><row r="1"><c r="A1" s="0"/><c r="B1" s="7" t="s"><v>0</v></c><c r="C1"><v>12</v></c></row></sheetData></worksheet>"#;
    let data = compare(xml, 5, 3).unwrap();
    let a = CellAddr::parse_a1("A1").unwrap();
    let b = CellAddr::parse_a1("B1").unwrap();
    assert_eq!(data.get(a).unwrap().style_index(), Some(0));
    assert_eq!(data.get(b).unwrap().style_index(), Some(7));
    assert_eq!(data.phonetic(b), Some("reading"));
    assert!(matches!(
        compare(xml, 5, 1),
        Err(OoxmlError::CellLimitExceeded { .. })
    ));
    assert!(matches!(
        compare(&xml.replace("<v>0", "<v>1"), 5, 3),
        Err(OoxmlError::SharedStringOutOfRange { .. })
    ));
}

#[test]
fn shared_members_match_events_before_and_after_the_master() {
    let xml = r#"<worksheet><sheetData><row r="1"><c r="A1" s="3"><f t="shared" si="9"/><v>-1.2e2</v></c><c r="B1"><f t="shared" ref="A1:C1" si="9">B2</f></c><c r="C1"><f t="shared" si="9"/></c></row></sheetData></worksheet>"#;
    let data = compare(xml, 5, 3).unwrap();
    let mut meter = crate::reader::Meter {
        now: &|| 0.,
        profile: Default::default(),
    };
    parse_worksheet(
        "sheet",
        &mut xml.as_bytes(),
        &SharedStrings::empty(),
        &BTreeSet::new(),
        DateSystem::default(),
        &Limits::default(),
        3,
        Some(&mut meter),
    )
    .unwrap();
    assert_eq!(meter.profile.direct_cells, 2);
    let a = data.get(CellAddr::parse_a1("A1").unwrap()).unwrap();
    assert_eq!(a.style_index(), Some(3));
    assert_eq!(a.cached_value(), Some(&CellValue::Number(-120.)));
    for addr in ["A1", "C1"] {
        let member = data
            .get(CellAddr::parse_a1(addr).unwrap())
            .unwrap()
            .formula()
            .unwrap();
        assert_eq!(
            member.kind(),
            FormulaKind::shared(
                9,
                Some(CellAddr::parse_a1("B1").unwrap()),
                Some(RangeRef::parse_a1("A1:C1").unwrap())
            )
        );
    }
    assert!(matches!(
        compare(xml, 5, 2),
        Err(OoxmlError::CellLimitExceeded { .. })
    ));
    assert!(matches!(
        compare(xml, 4, 3),
        Err(OoxmlError::XmlDepthExceeded { .. })
    ));
    for invalid in [
        xml.replace("-1.2e2", "1e9999"),
        xml.replace("si=\"9\"", "si=\"4294967296\""),
        xml.replace("si=\"9\"", "si=\"9\" si=\"1\""),
    ] {
        assert!(compare(&invalid, 5, 3).is_err());
    }
}

fn direct_cells(xml: &str) -> u64 {
    let mut meter = crate::reader::Meter {
        now: &|| 0.,
        profile: Default::default(),
    };
    parse_worksheet(
        "sheet",
        &mut xml.as_bytes(),
        &SharedStrings::empty(),
        &BTreeSet::new(),
        DateSystem::default(),
        &Limits::default(),
        100,
        Some(&mut meter),
    )
    .unwrap();
    meter.profile.direct_cells
}

#[test]
fn text_error_and_boolean_cells_match_events() {
    // The direct reader starts after the row tag, so it can take every cell.
    for (cell, direct) in [
        (
            r#"<c r="A1" t="str"><v> a &lt;&amp;&gt;&quot;&apos; é
	</v></c>"#,
            1,
        ),
        (r#"<c r="A1" s="2" t="str"><v></v></c>"#, 1),
        (r#"<c r="A1" s="2" t="e"><v> #N/A </v></c>"#, 1),
        (r#"<c r="A1" t="b"><v>true</v></c>"#, 1),
        (r#"<c r="A1" t="b"><f>A2&gt;"é"</f><v>0</v></c>"#, 1),
        (r#"<c r="A1" t="str"><f>A2&amp;"x"</f><v>&amp;x</v></c>"#, 1),
        (r#"<c r="A1" s="1" t="e"><f>1/0</f><v>#DIV/0!</v></c>"#, 1),
        (r#"<c r="A1" t="str"><f t="shared" si="3"/><v>q</v></c>"#, 1),
        (r#"<c r="A1" t="str"><f>A2</f></c>"#, 1),
        (r#"<c r="A1" t="str"><v>a_x000D__x005F_x0041_</v></c>"#, 1),
        // The event reader owns these forms.
        ("<c r=\"A1\" t=\"str\"><v>a\r\nb</v></c>", 0),
        (r#"<c r="A1" t="str"><v>&#65;</v></c>"#, 0),
        (r#"<c r="A1" t="str"><v><![CDATA[<a>]]></v></c>"#, 0),
        (r#"<c r="A1" t="str"><v/></c>"#, 0),
        (r#"<c r="A1" t="str"><v xml:space="preserve"> a</v></c>"#, 0),
    ] {
        let xml =
            format!(r#"<worksheet><sheetData><row r="1">{cell}</row></sheetData></worksheet>"#);
        let data = compare(&xml, 5, 1).unwrap_or_else(|error| panic!("{cell}: {error}"));
        assert_eq!(data.len(), 1, "{cell}");
        assert_eq!(direct_cells(&xml), direct, "{cell}");
        assert!(matches!(
            compare(&xml, 5, 0),
            Err(OoxmlError::CellLimitExceeded { .. })
        ));
    }
    for cell in [
        r#"<c r="A1" t="b"><v>TRUE</v></c>"#,
        r#"<c r="A1" t="b"><v></v></c>"#,
        r#"<c r="A1" t="e"><v>#NOPE</v></c>"#,
        r#"<c r="A1" t="e"><f>1</f><v></v></c>"#,
        r#"<c r="A1" t="str"><v>&nope;</v></c>"#,
        r#"<c r="A1" t="str"><v>a & b</v></c>"#,
        r#"<c r="A1" t="str"><v>a</v></d>"#,
        r#"<c r="A1" t="wat"><v>a</v></c>"#,
    ] {
        let xml =
            format!(r#"<worksheet><sheetData><row r="1">{cell}</row></sheetData></worksheet>"#);
        assert!(compare(&xml, 5, 1).is_err(), "{cell}");
    }
}

#[test]
fn cell_strings_decode_character_escapes() {
    let xml = r#"<worksheet><sheetData><row r="1"><c r="A1" t="str"><v>a_x000D_b</v></c><c r="B1" t="str"><f>1</f><v>_x0041_</v></c><c r="C1" t="inlineStr"><is><r><t>_x005F_x0041_</t></r><r><t>_x00</t></r><r><t>41_</t></r></is></c><c r="D1" t="str"><v>_x0001_ _xD83D_ _x41_ _X0041_</v></c></row></sheetData></worksheet>"#;
    let data = compare(xml, 9, 4).unwrap();
    for (addr, expected) in [
        ("A1", "a\rb"),
        ("B1", "A"),
        ("C1", "_x0041__x0041_"),
        ("D1", "_x0001_ _xD83D_ _x41_ _X0041_"),
    ] {
        let cell = data.get(CellAddr::parse_a1(addr).unwrap()).unwrap();
        assert_eq!(cell.cached_value(), Some(&CellValue::text(expected)));
    }
}

#[test]
fn dynamic_array_metadata_and_empty_volatile_children_import_as_values() {
    let xml = r#"<worksheet><sheetData>
        <row r="1"><c r="A1" cm="1"><f t="array" ref="A1:A3">SEQUENCE(3)</f><v>1</v></c></row>
        <row r="2"><c r="A2"><f ca="1"/><v>2</v></c></row>
        <row r="3"><c r="A3"><f ca="1"></f><v>3</v></c></row>
    </sheetData></worksheet>"#;
    let shared = SharedStrings {
        entries: teburu_core::sheet::SharedText::new(Vec::new()),
        guides: BTreeMap::new(),
        copied: std::cell::Cell::new(0),
        max_copied: u64::MAX,
    };
    let limits = Limits::default();
    let dynamic_cm = BTreeSet::from([1u32]);
    let data = parse_worksheet(
        "sheet",
        &mut xml.as_bytes(),
        &shared,
        &dynamic_cm,
        DateSystem::default(),
        &limits,
        10,
        None,
    )
    .expect("parse worksheet");
    let anchor = data.get(CellAddr::parse_a1("A1").unwrap()).unwrap();
    assert!(matches!(
        anchor.formula().unwrap().kind(),
        FormulaKind::DynamicArray { range: Some(range) }
            if range == RangeRef::parse_a1("A1:A3").unwrap()
    ));
    for (a1, expected) in [("A2", 2.0), ("A3", 3.0)] {
        let child = data.get(CellAddr::parse_a1(a1).unwrap()).unwrap();
        assert!(child.formula().is_none(), "{a1} should be a value cell");
        assert_eq!(child.cached_value(), Some(&CellValue::Number(expected)));
    }
}
