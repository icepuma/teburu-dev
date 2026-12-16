//! Boundary cases for text functions.
use super::*;

#[test]
fn text_conversion_handles_blanks_quotes_and_errors() {
    let mut f = Fixture::new(&["S"]);
    f.set_text("S", "A1", "a\"b");
    for (formula, expected) in [
        (
            r#"=ARRAYTOTEXT({TRUE,FALSE;"x",#N/A},0)"#,
            "TRUE, FALSE, x, #N/A",
        ),
        (
            r#"=ARRAYTOTEXT({TRUE,FALSE;"x",#N/A},1)"#,
            r#"{TRUE,FALSE;"x",#N/A}"#,
        ),
        ("=VALUETOTEXT(A1,1)", r#""a""b""#),
        ("=VALUETOTEXT(A2,1)", "\"\""),
        ("=VALUETOTEXT(A2)", ""),
        ("=VALUETOTEXT({TRUE,FALSE})", "TRUE"),
        ("=VALUETOTEXT(FALSE)", "FALSE"),
        ("=VALUETOTEXT({#N/A,1})", "#N/A"),
    ] {
        assert_eq!(f.eval_text("S", formula), expected, "{formula}");
    }
    errors(
        &f,
        ExcelError::Value,
        &["=VALUETOTEXT(1,2)", "=ARRAYTOTEXT({1,2},-1)"],
    );
}

#[test]
fn delimiters_can_come_from_ranges_or_arrays() {
    let mut f = Fixture::new(&["S"]);
    f.set_text("S", "A1", "-");
    f.set_text("S", "A3", "--");
    f.set_value("S", "A4", CellValue::Error(ExcelError::Na));
    assert_eq!(f.eval_text("S", r#"=TEXTAFTER("a--b",A1:A3)"#), "b");
    assert_eq!(
        f.eval_text("S", r#"=TEXTBEFORE("a-b:c",{":","-"},-1)"#),
        "a-b"
    );
    errors(
        &f,
        ExcelError::Na,
        &[r#"=TEXTBEFORE("x",A1:A4)"#, r#"=TEXTAFTER("x",{":",#N/A})"#],
    );
    errors(
        &f,
        ExcelError::Value,
        &[
            r#"=TEXTAFTER("x",A5:A6)"#,
            r#"=TEXTBEFORE("x","x",1,2)"#,
            r#"=TEXTAFTER("x","x",0)"#,
            r#"=TEXTSPLIT("x","-",,FALSE,2)"#,
        ],
    );
}

#[test]
fn xml_rejects_malformed_documents_and_paths() {
    let f = Fixture::new(&["S"]);
    for xml in [
        "<r>",
        "<r/><r/>",
        "<r a/>",
        "<r a=1/>",
        "<r a='x/>",
        "<r></s>",
        "<r>&bogus;</r>",
        "<r>&#x110000;</r>",
        "<r>&#xzz;</r>",
        "<r>&#bad;</r>",
        "<r>&amp</r>",
        "<!--",
        "<?xml",
        "<r><!--</r>",
        "<r><</r>",
        "text<r/>",
    ] {
        errors(
            &f,
            ExcelError::Value,
            &[&format!(r#"=FILTERXML("{xml}","/r")"#)],
        );
    }
    for path in [
        "",
        "/",
        "/r/",
        "///r",
        "/r[",
        "/r[]",
        "/r[0]",
        "/r[position()=x]",
        "/r/@",
        "/r/@id/x",
        "/r[unknown()]",
    ] {
        errors(
            &f,
            ExcelError::Value,
            &[&format!(r#"=FILTERXML("<r>x</r>","{path}")"#)],
        );
    }
    assert_eq!(
        f.eval_text(
            "S",
            r#"=FILTERXML("<?xml version='1.0'?><!--a--><r>&#65;&#x42;&amp;</r>","/r")"#
        ),
        "AB&"
    );
}

#[test]
fn encoding_preserves_errors_in_a_reference() {
    let mut f = Fixture::new(&["S"]);
    f.set_text("S", "A1", "a b");
    f.set_value("S", "A2", CellValue::Error(ExcelError::Na));
    let Value::Array(a) = f.eval("S", "=ENCODEURL(A1:A2)").value else {
        panic!("expected encoded column")
    };
    assert_eq!(
        a.values(),
        &[Value::Text("a%20b".into()), Value::Error(ExcelError::Na)]
    );
    errors(
        &f,
        ExcelError::Na,
        &[
            "=WEBSERVICE(#N/A)",
            "=IMAGE(#N/A)",
            "=HYPERLINK(\"url\",#N/A)",
            "=FIELDVALUE(#N/A,\"price\")",
        ],
    );
}

#[test]
fn text_functions_propagate_input_errors_and_clip_long_lengths() {
    let mut f = Fixture::new(&["S"]);
    f.set_text("S", "A1", "first");
    f.set_text("S", "A3", "last");
    assert_eq!(
        f.eval_text("S", "=TEXTJOIN(\"/\",TRUE,A1:A3)"),
        "first/last"
    );
    for name in [
        "LEN", "LOWER", "UPPER", "TRIM", "PROPER", "LEFT", "RIGHT", "VALUE",
    ] {
        errors(&f, ExcelError::Na, &[&format!("={name}(#N/A)")]);
    }
    for formula in [
        r#"=LEFT("abc",1E30)"#,
        r#"=RIGHT("abc",1E30)"#,
        r#"=MID("abc",1,1E30)"#,
        r#"=SUBSTITUTE("abc","a","z",1E30)"#,
    ] {
        assert_eq!(f.eval_text("S", formula), "abc", "{formula}");
    }
    numbers(&f, &[(r#"=SEARCH("~","a~")"#, 2.)]);
    errors(&f, ExcelError::Na, &["=TEXTJOIN(\",\",TRUE,{1,#N/A})"]);
}
