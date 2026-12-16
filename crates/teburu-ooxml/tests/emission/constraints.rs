use super::*;

#[test]
fn patch_is_deterministic_for_repeated_calls() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let patches = [
        CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("x"),
        },
        CellPatch::SetFormula {
            addr: a1("C3"),
            formula: Formula::normal("SUM(A1:A2)"),
        },
    ];
    let first = patch_default(&xml, &patches);
    let second = patch_default(&xml, &patches);
    assert_eq!(first, second);
}

#[test]
fn patch_preserves_utf8_bom() {
    let xml = format!(
        "\u{FEFF}<?xml version=\"1.0\"?><worksheet xmlns=\"{MAIN_NS}\"><sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData></worksheet>"
    );
    let out = patch_default(
        &xml,
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(2.0).expect("finite"),
        }],
    );
    assert!(out.starts_with(&[0xEF, 0xBB, 0xBF]));
    let text = std::str::from_utf8(&out[3..]).expect("utf8");
    assert!(text.contains("<v>2</v>"));
    assert!(text.contains("<?xml version=\"1.0\"?>"));
}

#[test]
fn patch_handles_utf16le_and_utf16be_without_losing_untouched_bytes() {
    let base = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?><worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row></sheetData></worksheet>"#
    );
    for (bytes, decode, little) in [
        (
            utf16le_with_bom(&base),
            decode_utf16le as fn(&[u8]) -> String,
            true,
        ),
        (
            utf16be_with_bom(&base),
            decode_utf16be as fn(&[u8]) -> String,
            false,
        ),
    ] {
        let out = patch_worksheet(
            &bytes,
            &[CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::text("utf16 ✓"),
            }],
            &default_options(),
            &Limits::default(),
        )
        .expect("patch utf16");
        assert_eq!(
            &out[..2],
            if little { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] }
        );
        let text = decode(&out);
        assert!(text.contains("<v>2</v>"));
        assert!(text.contains("utf16 ✓"));
        assert!(text.contains("encoding=\"UTF-16\""));
        // The untouched B1 cell bytes in the target encoding are unchanged by a
        // round-trip decode/encode of the source string.
        let expected = base.replace(
            "<c r=\"A1\"><v>1</v></c>",
            "<c r=\"A1\" t=\"inlineStr\"><is><t>utf16 ✓</t></is></c>",
        );
        assert_eq!(text, expected);
    }
}

#[test]
fn patch_rejects_unsupported_declared_encoding_and_malformed_utf() {
    let xml =
        format!(r#"<?xml version="1.0" encoding="ISO-8859-1"?><worksheet xmlns="{MAIN_NS}"/>"#);
    let error = patch_worksheet(xml.as_bytes(), &[], &default_options(), &Limits::default())
        .expect_err("unsupported encoding");
    assert!(
        matches!(error, OoxmlError::UnsupportedXmlEncoding { .. }),
        "{error:?}"
    );

    let bad_utf8 = b"<worksheet>\xFF</worksheet>";
    let error = patch_worksheet(bad_utf8, &[], &default_options(), &Limits::default())
        .expect_err("invalid utf8");
    assert!(matches!(error, OoxmlError::Xml { .. }), "{error:?}");

    let odd_utf16 = [0xFF, 0xFE, 0x3C, 0x00, 0x3F];
    let error = patch_worksheet(&odd_utf16, &[], &default_options(), &Limits::default())
        .expect_err("odd utf16");
    assert!(matches!(error, OoxmlError::Xml { .. }), "{error:?}");
}

#[test]
fn patch_fails_closed_on_malformed_non_worksheet_and_dtd_xml() {
    for input in [
        "<worksheet><sheetData></worksheet>",
        "<worksheet><sheetData><row r=\"1\"><c r=\"A1\"><v>1</c></row></sheetData></worksheet>",
        "<notworksheet/>",
        "<worksheet xmlns=\"urn:other\"><sheetData/></worksheet>",
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"2\"/><row r=\"1\"/></sheetData></worksheet>",
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\"><c r=\"B1\"/><c r=\"A1\"/></row></sheetData></worksheet>",
    ] {
        let result = patch_worksheet(
            input.as_bytes(),
            &[CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(1.0).expect("finite"),
            }],
            &default_options(),
            &Limits::default(),
        );
        let error = result.expect_err("malformed or invalid worksheet must fail");
        assert!(
            matches!(
                error,
                OoxmlError::Xml { .. } | OoxmlError::InvalidWorksheet { .. }
            ),
            "{input}: {error:?}"
        );
    }
    let dtd = format!(
        r#"<!DOCTYPE worksheet [<!ENTITY x "boom">]><worksheet xmlns="{MAIN_NS}"><sheetData/></worksheet>"#
    );
    let error = patch_worksheet(dtd.as_bytes(), &[], &default_options(), &Limits::default())
        .expect_err("dtd");
    assert!(
        matches!(error, OoxmlError::DtdForbidden { .. }),
        "{error:?}"
    );

    let mut deep = String::from("<worksheet>");
    for _ in 0..10 {
        deep.push_str("<a>");
    }
    for _ in 0..10 {
        deep.push_str("</a>");
    }
    deep.push_str("</worksheet>");
    let deep = deep.replace("<worksheet>", &format!(r#"<worksheet xmlns="{MAIN_NS}">"#));
    let error = patch_worksheet(
        deep.as_bytes(),
        &[],
        &default_options(),
        &Limits::default().with_max_xml_depth(3),
    )
    .expect_err("depth");
    assert!(
        matches!(error, OoxmlError::XmlDepthExceeded { .. }),
        "{error:?}"
    );
}

#[test]
fn patch_fails_closed_on_complex_formula_cells() {
    for formula_markup in [
        r#"<f t="shared" si="0" ref="A1:A2">B1</f>"#,
        r#"<f t="array" ref="A1:A2">SUM(B1:B2)</f>"#,
        r#"<f t="dataTable" ref="A1:A2" dt2D="1" dtr="1"/>"#,
        r#"<f t="dynamic" ref="A1:A2">SEQUENCE(2)</f>"#,
    ] {
        let xml = format!(
            r#"<worksheet xmlns="{MAIN_NS}"><sheetData><row r="1"><c r="A1">{formula_markup}<v>1</v></c></row></sheetData></worksheet>"#
        );
        for patch in [
            CellPatch::SetValue {
                addr: a1("A1"),
                value: CellValue::number(5.0).expect("finite"),
            },
            CellPatch::SetFormula {
                addr: a1("A1"),
                formula: Formula::normal("1+1"),
            },
            CellPatch::Clear { addr: a1("A1") },
        ] {
            let error = patch_worksheet(
                xml.as_bytes(),
                &[patch],
                &default_options(),
                &Limits::default(),
            )
            .expect_err("complex formula cell must fail closed");
            assert!(
                matches!(error, OoxmlError::UnsupportedEdit { .. }),
                "{error:?}"
            );
        }
    }
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    for kind in [
        FormulaKind::shared(0, None, None),
        FormulaKind::array(None),
        FormulaKind::data_table(None, true, false),
        FormulaKind::dynamic_array(None),
    ] {
        let error = patch_worksheet(
            xml.as_bytes(),
            &[CellPatch::SetFormula {
                addr: a1("A1"),
                formula: Formula::new("1+1", kind),
            }],
            &default_options(),
            &Limits::default(),
        )
        .expect_err("complex formula kind must fail closed");
        assert!(
            matches!(error, OoxmlError::UnsupportedEdit { .. }),
            "{error:?}"
        );
    }
}

#[test]
fn patch_fails_closed_on_invalid_cell_values_and_text() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let nan_error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::Number(f64::NAN),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("non-finite number");
    assert!(
        matches!(nan_error, OoxmlError::InvalidCellValue { .. }),
        "{nan_error:?}"
    );

    let control_error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("bad\u{0001}char"),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("illegal xml char");
    assert!(
        matches!(control_error, OoxmlError::InvalidCellValue { .. }),
        "{control_error:?}"
    );

    let empty_formula = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetFormula {
            addr: a1("A1"),
            formula: Formula::normal("=   "),
        }],
        &default_options(),
        &Limits::default(),
    )
    .expect_err("empty formula body");
    assert!(
        matches!(empty_formula, OoxmlError::InvalidCellValue { .. }),
        "{empty_formula:?}"
    );
}

#[test]
fn patch_enforces_output_and_entry_limits() {
    let xml = worksheet_xml(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::text("expanded-text-value"),
        }],
        &default_options(),
        &Limits::default().with_max_entry_bytes(20),
    )
    .expect_err("entry limit");
    assert!(
        matches!(error, OoxmlError::PartTooLarge { .. }),
        "{error:?}"
    );

    let error = patch_worksheet(
        xml.as_bytes(),
        &[CellPatch::SetValue {
            addr: a1("A1"),
            value: CellValue::number(2.0).expect("finite"),
        }],
        &default_options(),
        &Limits::default().with_max_export_bytes(10),
    )
    .expect_err("export limit");
    assert!(
        matches!(error, OoxmlError::ExportTooLarge { .. }),
        "{error:?}"
    );
}

#[test]
fn patch_never_panics_on_crafted_xml_inputs() {
    let crafted: [&[u8]; 12] = [
        b"",
        b"<",
        b"<>",
        b"<worksheet",
        b"<worksheet xmlns=",
        b"<worksheet xmlns=''>",
        b"<worksheet xmlns=\"x\"><sheetData><row r=\"0\"/></sheetData></worksheet>",
        b"<worksheet xmlns=\"x\"><sheetData><row r=\"99999999\"/></sheetData></worksheet>",
        b"<worksheet xmlns=\"x\"><sheetData><row r=\"1\"><c r=\"ZZZZ1\"/></row></sheetData></worksheet>",
        b"<worksheet xmlns=\"x\"><sheetData><row r=\"1\"><c r=\"A1\"><f t=\"shared\"/></c></row></sheetData></worksheet>",
        b"<?xml version=\"1.0\"?>",
        b"<worksheet><sheetData/></worksheet></worksheet>",
    ];
    for input in crafted {
        let _ = patch_worksheet(input, &[], &default_options(), &Limits::default());
    }
}
