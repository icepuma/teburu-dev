#![cfg(feature = "family-all")]

//! M6-14 web/cube/external capability tests: ENCODEURL, bounded FILTERXML,
//! WEBSERVICE transport limits, cube mock capabilities, and external function
//! unavailable/mock behavior with diagnostics.

mod common;

use common::Fixture;
use teburu_calc::value::Value;
use teburu_calc::{DIAG_CAPABILITY_UNAVAILABLE, Evaluation, Limits, MockEnvironment};
use teburu_core::value::ExcelError;

fn evaluate(fixture: &Fixture, formula: &str, env: &mut MockEnvironment) -> Evaluation {
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    fixture
        .eval_with("Sheet1", formula, env, &limits, &registry)
        .expect("evaluation succeeds")
}

fn value(formula: &str, env: &mut MockEnvironment) -> Value {
    let fixture = Fixture::new(&["Sheet1"]);
    evaluate(&fixture, formula, env).value
}

fn number(formula: &str, env: &mut MockEnvironment) -> f64 {
    match value(formula, env) {
        Value::Number(number) => number,
        other => panic!("expected number for {formula}, got {other:?}"),
    }
}

fn text(formula: &str, env: &mut MockEnvironment) -> String {
    match value(formula, env) {
        Value::Text(text) => text,
        other => panic!("expected text for {formula}, got {other:?}"),
    }
}

fn error(formula: &str, env: &mut MockEnvironment) -> ExcelError {
    match value(formula, env) {
        Value::Error(error) => error,
        other => panic!("expected error for {formula}, got {other:?}"),
    }
}

fn assert_capability_diag(evaluation: &Evaluation) {
    assert!(
        evaluation
            .diagnostics
            .iter()
            .any(|diag| diag.code == DIAG_CAPABILITY_UNAVAILABLE),
        "missing capability diagnostic: {:?}",
        evaluation.diagnostics
    );
}

#[test]
fn encodeurl_basic_percent_encoding() {
    let mut env = MockEnvironment::default();
    assert_eq!(
        text("=ENCODEURL(\"Hello World!\")", &mut env),
        "Hello%20World%21"
    );
    assert_eq!(
        text("=ENCODEURL(\"https://a.b/c?d=e&f=g\")", &mut env),
        "https%3A%2F%2Fa.b%2Fc%3Fd%3De%26f%3Dg"
    );
    assert_eq!(text("=ENCODEURL(\"AZaz09-_.~\")", &mut env), "AZaz09-_.~");
}

#[test]
fn encodeurl_unicode_utf8_bytes() {
    let mut env = MockEnvironment::default();
    assert_eq!(text("=ENCODEURL(\"café\")", &mut env), "caf%C3%A9");
    assert_eq!(text("=ENCODEURL(\"日本\")", &mut env), "%E6%97%A5%E6%9C%AC");
    assert_eq!(text("=ENCODEURL(\"\")", &mut env), "");
}

#[test]
fn encodeurl_arrays_and_error_propagation() {
    let mut env = MockEnvironment::default();
    let fixture = Fixture::new(&["Sheet1"]);
    let result = evaluate(&fixture, "=ENCODEURL({\"a b\",\"c/d\"})", &mut env);
    match result.value {
        Value::Array(array) => {
            assert_eq!(array.rows(), 1);
            assert_eq!(array.cols(), 2);
            assert_eq!(
                array.values(),
                &[
                    Value::Text("a%20b".to_owned()),
                    Value::Text("c%2Fd".to_owned())
                ]
            );
        }
        other => panic!("expected array, got {other:?}"),
    }
    assert_eq!(error("=ENCODEURL(1/0)", &mut env), ExcelError::Div0);
}

#[test]
fn filterxml_single_and_multiple_nodes() {
    let mut env = MockEnvironment::default();
    let xml = "<root><item>a</item><item>b</item></root>";
    assert_eq!(
        text(
            &format!("=FILTERXML(\"{xml}\",\"/root/item[1]\")"),
            &mut env
        ),
        "a"
    );
    let fixture = Fixture::new(&["Sheet1"]);
    let result = evaluate(
        &fixture,
        &format!("=FILTERXML(\"{xml}\",\"/root/item\")"),
        &mut env,
    );
    match result.value {
        Value::Array(array) => {
            assert_eq!((array.rows(), array.cols()), (2, 1));
            assert_eq!(
                array.values(),
                &[Value::Text("a".to_owned()), Value::Text("b".to_owned())]
            );
        }
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn filterxml_descendant_wildcard_and_last_predicates() {
    let mut env = MockEnvironment::default();
    let xml = "<doc><g><x>1</x><x>2</x></g><g><x>3</x></g></doc>";
    for (path, expected) in [
        ("//x[last()]", ["2", "3"]),
        ("/doc/g/x[1]", ["1", "3"]),
        ("//x[position()=1]", ["1", "3"]),
    ] {
        let Value::Array(matches) = value(&format!(r#"=FILTERXML("{xml}","{path}")"#), &mut env)
        else {
            panic!("{path}")
        };
        assert_eq!(matches.values(), &expected.map(|s| Value::Text(s.into())));
    }
    assert_eq!(
        text(&format!("=FILTERXML(\"{xml}\",\"//x[2]\")"), &mut env),
        "2"
    );
    assert_eq!(
        text(
            &format!("=FILTERXML(\"{xml}\",\"/doc/g[1]/*[1]\")"),
            &mut env
        ),
        "1"
    );
}

#[test]
fn filterxml_attributes_and_text_predicate() {
    let mut env = MockEnvironment::default();
    let xml = "<books><book id='1'><title>Alpha</title></book><book id='2'><title>Beta</title></book></books>";
    assert_eq!(
        text(
            &format!("=FILTERXML(\"{xml}\",\"//book[@id='2']/@id\")"),
            &mut env
        ),
        "2"
    );
    assert_eq!(
        text(
            &format!("=FILTERXML(\"{xml}\",\"//book[@id='2']/title\")"),
            &mut env
        ),
        "Beta"
    );
    assert_eq!(
        text(
            &format!("=FILTERXML(\"{xml}\",\"//title[text()='Alpha']\")"),
            &mut env
        ),
        "Alpha"
    );
}

#[test]
fn filterxml_cdata_comments_entities_and_union() {
    let mut env = MockEnvironment::default();
    assert_eq!(
        text(
            "=FILTERXML(\"<r><!-- c --><a x='1'>&lt;&amp;&#65;</a></r>\",\"/r/a\")",
            &mut env
        ),
        "<&A"
    );
    assert_eq!(
        text(
            "=FILTERXML(\"<r><a><![CDATA[<raw>]]></a></r>\",\"/r/a\")",
            &mut env
        ),
        "<raw>"
    );
    let fixture = Fixture::new(&["Sheet1"]);
    let result = evaluate(
        &fixture,
        "=FILTERXML(\"<r><a>1</a><b>2</b></r>\",\"//a|//b\")",
        &mut env,
    );
    match result.value {
        Value::Array(array) => assert_eq!(
            array.values(),
            &[Value::Text("1".to_owned()), Value::Text("2".to_owned())]
        ),
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn filterxml_invalid_xml_xpath_and_dtd_rejected() {
    let mut env = MockEnvironment::default();
    assert_eq!(
        error("=FILTERXML(\"<r><a></r>\",\"//a\")", &mut env),
        ExcelError::Value
    );
    assert_eq!(
        error("=FILTERXML(\"<r>\",\"//a\")", &mut env),
        ExcelError::Value
    );
    assert_eq!(
        error(
            "=FILTERXML(\"<!DOCTYPE x [<!ENTITY e 'boom'>]><r>&e;</r>\",\"//r\")",
            &mut env
        ),
        ExcelError::Value
    );
    assert_eq!(
        error("=FILTERXML(\"<r>&unknown;</r>\",\"//r\")", &mut env),
        ExcelError::Value
    );
    assert_eq!(
        error("=FILTERXML(\"<r><a>1</a></r>\",\"//missing\")", &mut env),
        ExcelError::Value
    );
    assert_eq!(
        error("=FILTERXML(\"<r><a>1</a></r>\",\"//a[\")", &mut env),
        ExcelError::Value
    );
    assert_eq!(
        error("=FILTERXML(\"<r><a x='1' x='2'/></r>\",\"//a\")", &mut env),
        ExcelError::Value
    );
}

#[test]
fn filterxml_depth_and_size_limits_are_typed() {
    let mut env = MockEnvironment::default();
    let fixture = Fixture::new(&["Sheet1"]);
    let mut deep = String::new();
    for _ in 0..80 {
        deep.push_str("<a>");
    }
    for _ in 0..80 {
        deep.push_str("</a>");
    }
    let formula = format!("=FILTERXML(\"{deep}\",\"//a\")");
    let result = fixture.eval_with(
        "Sheet1",
        &formula,
        &mut env,
        &Limits::default(),
        &teburu_functions::builtin_registry(),
    );
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::ResourceLimitExceeded {
            resource: "xml_depth",
            ..
        })
    ));
    let huge = "a".repeat(70_000);
    let mut huge_fixture = Fixture::new(&["Sheet1"]);
    huge_fixture.set_text("Sheet1", "A1", &huge);
    let result = huge_fixture.eval_with(
        "Sheet1",
        "=FILTERXML(A1,\"//a\")",
        &mut env,
        &Limits::default(),
        &teburu_functions::builtin_registry(),
    );
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::ResourceLimitExceeded {
            resource: "xml_size",
            ..
        })
    ));
}

#[test]
fn webservice_without_capability_is_na_with_diagnostic() {
    let mut env = MockEnvironment::default();
    let fixture = Fixture::new(&["Sheet1"]);
    let result = evaluate(
        &fixture,
        "=WEBSERVICE(\"https://example.com/data\")",
        &mut env,
    );
    assert_eq!(result.value, Value::Error(ExcelError::Na));
    assert_capability_diag(&result);
}

#[test]
fn webservice_mock_transport_response_and_allowlist() {
    let mut env = MockEnvironment::default()
        .with_capability("network", "enabled")
        .with_capability("network.allowlist", "example.com, *.example.org")
        .with_capability("network.response.https://example.com/data", "hello world");
    assert_eq!(
        text("=WEBSERVICE(\"https://example.com/data\")", &mut env),
        "hello world"
    );
    assert_eq!(
        error("=WEBSERVICE(\"https://blocked.test/data\")", &mut env),
        ExcelError::Value
    );
    let mut wildcard_env = MockEnvironment::default()
        .with_capability("network", "enabled")
        .with_capability("network.allowlist", "*.example.org")
        .with_capability("network.response.https://api.example.org/x", "success");
    assert_eq!(
        text(
            "=WEBSERVICE(\"https://api.example.org/x\")",
            &mut wildcard_env
        ),
        "success"
    );
}

#[test]
fn webservice_url_validation_and_pending_timeout() {
    let mut env = MockEnvironment::default().with_capability("network", "enabled");
    assert_eq!(
        error("=WEBSERVICE(\"ftp://example.com\")", &mut env),
        ExcelError::Value
    );
    assert_eq!(
        error("=WEBSERVICE(\"not a url\")", &mut env),
        ExcelError::Value
    );
    assert_eq!(error("=WEBSERVICE(\"\")", &mut env), ExcelError::Value);
    let mut pending = MockEnvironment::default()
        .with_capability("network", "enabled")
        .with_capability("network.response.https://example.com/x", "pending");
    assert_eq!(
        error("=WEBSERVICE(\"https://example.com/x\")", &mut pending),
        ExcelError::GettingData
    );
    let mut timeout = MockEnvironment::default()
        .with_capability("network", "enabled")
        .with_capability("network.timeout_ms", "100")
        .with_capability("network.latency.https://example.com/x", "150")
        .with_capability("network.response.https://example.com/x", "late");
    assert_eq!(
        error("=WEBSERVICE(\"https://example.com/x\")", &mut timeout),
        ExcelError::Value
    );
}

#[test]
fn webservice_request_response_size_limits() {
    let mut small_request = MockEnvironment::default()
        .with_capability("network", "enabled")
        .with_capability("network.max_request_bytes", "10");
    assert_eq!(
        error("=WEBSERVICE(\"https://example.com/x\")", &mut small_request),
        ExcelError::Value
    );
    let mut small_response = MockEnvironment::default()
        .with_capability("network", "enabled")
        .with_capability("network.max_response_bytes", "4")
        .with_capability("network.response.https://example.com/x", "toolong");
    assert_eq!(
        error(
            "=WEBSERVICE(\"https://example.com/x\")",
            &mut small_response
        ),
        ExcelError::Value
    );
}

#[test]
fn cube_functions_absent_capability_are_na_with_diagnostics() {
    let mut env = MockEnvironment::default();
    let fixture = Fixture::new(&["Sheet1"]);
    for formula in [
        "=CUBEVALUE(\"conn\")",
        "=CUBEMEMBER(\"conn\",\"[Measures].[Sales]\")",
        "=CUBEMEMBERPROPERTY(\"conn\",\"m\",\"p\")",
        "=CUBERANKEDMEMBER(\"conn\",\"s\",1)",
        "=CUBESET(\"conn\",\"s\")",
        "=CUBESETCOUNT(\"set\")",
        "=CUBEKPIMEMBER(\"conn\",\"kpi\",\"value\")",
    ] {
        let result = evaluate(&fixture, formula, &mut env);
        assert_eq!(result.value, Value::Error(ExcelError::Na), "{formula}");
        assert_capability_diag(&result);
    }
}

#[test]
fn cube_functions_use_mock_capability_values() {
    let mut env = MockEnvironment::default()
        .with_capability("cube", "enabled")
        .with_capability("cube.CUBEVALUE", "1234.5")
        .with_capability("cube.CUBEMEMBER", "text:Sales")
        .with_capability("cube.CUBESETCOUNT", "3");
    assert_eq!(
        number("=CUBEVALUE(\"conn\",\"[Measures].[Sales]\")", &mut env),
        1234.5
    );
    assert_eq!(text("=CUBEMEMBER(\"conn\",\"m\")", &mut env), "Sales");
    assert_eq!(number("=CUBESETCOUNT(\"set\")", &mut env), 3.0);
    let mut pending = MockEnvironment::default().with_capability("cube", "pending");
    assert_eq!(
        error("=CUBEVALUE(\"conn\")", &mut pending),
        ExcelError::GettingData
    );
}

#[test]
fn cube_function_arg_specific_mock_and_error_propagation() {
    let mut env = MockEnvironment::default()
        .with_capability("cube", "enabled")
        .with_capability("cube.CUBEVALUE.conn|[Sales]", "99");
    assert_eq!(number("=CUBEVALUE(\"conn\",\"[Sales]\")", &mut env), 99.0);
    assert_eq!(
        error("=CUBEVALUE(\"conn\",1/0)", &mut env),
        ExcelError::Div0
    );
}

#[test]
fn stockhistory_capability_gating_and_mock_array() {
    let mut env = MockEnvironment::default();
    let fixture = Fixture::new(&["Sheet1"]);
    let result = evaluate(&fixture, "=STOCKHISTORY(\"MSFT\",DATE(2024,1,1))", &mut env);
    assert_eq!(result.value, Value::Error(ExcelError::Na));
    assert_capability_diag(&result);

    let mut mock = MockEnvironment::default()
        .with_capability("linked-data", "enabled")
        .with_capability("network", "enabled")
        .with_capability("linked-data.STOCKHISTORY", "array:100,101;102,103");
    let result = evaluate(
        &fixture,
        "=STOCKHISTORY(\"MSFT\",DATE(2024,1,1))",
        &mut mock,
    );
    match result.value {
        Value::Array(array) => {
            assert_eq!((array.rows(), array.cols()), (2, 2));
            assert_eq!(array.get(0, 0), Some(&Value::Number(100.0)));
            assert_eq!(array.get(1, 1), Some(&Value::Number(103.0)));
        }
        other => panic!("expected array, got {other:?}"),
    }
}

#[test]
fn image_rtd_fieldvalue_entity_getpivotdata_capability_behavior() {
    let mut env = MockEnvironment::default();
    assert_eq!(
        error("=IMAGE(\"https://example.com/a.png\")", &mut env),
        ExcelError::Na
    );
    assert_eq!(
        error("=RTD(\"prog\",\"server\",\"topic\")", &mut env),
        ExcelError::Na
    );
    assert_eq!(
        error("=FIELDVALUE(\"MSFT\",\"Price\")", &mut env),
        ExcelError::Na
    );
    assert_eq!(error("=ENTITY(\"MSFT\")", &mut env), ExcelError::Na);
    assert_eq!(
        error("=GETPIVOTDATA(\"Sales\",A1)", &mut env),
        ExcelError::Ref
    );

    let mut mock = MockEnvironment::default()
        .with_capability("image", "enabled")
        .with_capability("image.IMAGE", "text:picture")
        .with_capability("rtd", "enabled")
        .with_capability("rtd.RTD", "42")
        .with_capability("linked-data", "enabled")
        .with_capability("linked-data.FIELDVALUE.Price", "123.45")
        .with_capability("linked-data.ENTITY", "text:Microsoft")
        .with_capability("pivot", "enabled")
        .with_capability("pivot.GETPIVOTDATA", "987");
    assert_eq!(
        text("=IMAGE(\"https://example.com/a.png\")", &mut mock),
        "picture"
    );
    assert_eq!(
        number("=RTD(\"prog\",\"server\",\"topic\")", &mut mock),
        42.0
    );
    assert_eq!(number("=FIELDVALUE(\"MSFT\",\"Price\")", &mut mock), 123.45);
    assert_eq!(text("=ENTITY(\"MSFT\")", &mut mock), "Microsoft");
    assert_eq!(number("=GETPIVOTDATA(\"Sales\",A1)", &mut mock), 987.0);
}

#[test]
fn external_function_pending_and_invalid_arguments() {
    let mut pending = MockEnvironment::default()
        .with_capability("image", "pending")
        .with_capability("rtd", "enabled")
        .with_capability("rtd.RTD", "pending")
        .with_capability("pivot", "enabled")
        .with_capability("pivot.GETPIVOTDATA", "pending");
    assert_eq!(
        error("=IMAGE(\"https://example.com/a.png\")", &mut pending),
        ExcelError::GettingData
    );
    assert_eq!(
        error("=RTD(\"prog\",\"server\",\"topic\")", &mut pending),
        ExcelError::GettingData
    );
    assert_eq!(
        error("=GETPIVOTDATA(\"Sales\",A1)", &mut pending),
        ExcelError::GettingData
    );
    let mut env = MockEnvironment::default();
    assert_eq!(error("=IMAGE(\"\")", &mut env), ExcelError::Value);
    assert_eq!(
        error("=GETPIVOTDATA(\"Sales\",A1,\"Region\")", &mut env),
        ExcelError::Value
    );
}

#[test]
fn hyperlink_returns_friendly_name_or_location() {
    let mut env = MockEnvironment::default();
    assert_eq!(
        text("=HYPERLINK(\"https://example.com\",\"Click\")", &mut env),
        "Click"
    );
    assert_eq!(
        text("=HYPERLINK(\"https://example.com\")", &mut env),
        "https://example.com"
    );
    assert_eq!(
        text("=HYPERLINK(\"https://example.com\",\"\")", &mut env),
        "https://example.com"
    );
    assert_eq!(error("=HYPERLINK(1/0)", &mut env), ExcelError::Div0);
}

#[test]
fn capability_payload_error_literals_and_typed_values() {
    let mut env = MockEnvironment::default()
        .with_capability("cube", "enabled")
        .with_capability("cube.CUBEVALUE", "#N/A")
        .with_capability("cube.CUBEMEMBER", "text:member")
        .with_capability("cube.CUBESET", "bool:TRUE");
    assert_eq!(error("=CUBEVALUE(\"c\")", &mut env), ExcelError::Na);
    assert_eq!(text("=CUBEMEMBER(\"c\",\"m\")", &mut env), "member");
    assert_eq!(value("=CUBESET(\"c\",\"s\")", &mut env), Value::Bool(true));
}

#[test]
fn filterxml_document_order_union_identity_and_nested_steps() {
    let mut env = MockEnvironment::default();
    let xml = "<r><a id='1'>pre<b>in</b>post</a><a id='2'>in</a></r>";
    for (path, expected) in [
        ("/r/a[b='in']", "preinpost"),
        ("//a[text()='post']/@id", "1"),
        ("//a[text()='in']/@id", "2"),
        ("//a[contains(text(),'in')]/@id", "2"),
        ("//a[contains(.,'post')]/@id", "1"),
        ("//a[starts-with(.,'in')]/@id", "2"),
        ("//a[1]|//a[1]", "preinpost"),
        ("//missing[1]|//b", "in"),
    ] {
        assert_eq!(
            text(&format!(r#"=FILTERXML("{xml}","{path}")"#), &mut env),
            expected
        );
    }
    for (path, expected) in [
        ("//a/text()", vec!["pre", "post", "in"]),
        (
            "//a/text()|//b|//b/text()",
            vec!["pre", "in", "in", "post", "in"],
        ),
        ("//text()", vec!["pre", "in", "post", "in"]),
        ("//@id", vec!["1", "2"]),
        ("//b|//a|//b", vec!["preinpost", "in", "in"]),
        ("//*//*", vec!["preinpost", "in", "in"]),
    ] {
        let Value::Array(found) = value(&format!(r#"=FILTERXML("{xml}","{path}")"#), &mut env)
        else {
            panic!("{path}")
        };
        assert_eq!(
            found.values(),
            expected
                .into_iter()
                .map(|s| Value::Text(s.into()))
                .collect::<Vec<_>>()
        );
    }
    for path in ["//a/@id/b", "//a|", "//a[@id='1' or ]", "//a[0]"] {
        assert_eq!(
            error(&format!(r#"=FILTERXML("{xml}","{path}")"#), &mut env),
            ExcelError::Value
        );
    }
}

#[test]
fn filterxml_text_nodes_coalesce_cdata_and_split_at_comments() {
    let xml = "<r>α<![CDATA[β]]>&amp;<!--x-->γ<?pi x?>δ</r>";
    let mut env = MockEnvironment::default();
    let Value::Array(found) = value(&format!(r#"=FILTERXML("{xml}","/r/text()")"#), &mut env)
    else {
        panic!("expected separate direct text nodes")
    };
    assert_eq!(
        found.values(),
        ["αβ&", "γ", "δ"].map(|s| Value::Text(s.into()))
    );
}

#[test]
fn filterxml_boolean_numeric_and_position_predicates() {
    let mut env = MockEnvironment::default();
    let xml =
        "<r><a n='2' tag='a or b'>two</a><a n='10'>ten</a><a n='20'>twenty</a><a>missing</a></r>";
    for (path, expected) in [
        ("//a[@n='2' or @n='10'][last()]", "ten"),
        ("//a[3]/preceding-sibling::a[1]", "ten"),
        ("//a[1]/following::a[2]", "twenty"),
        ("/child::r/descendant::a[2]/../a[1]", "two"),
        ("//a/ancestor::r/a[1]/self::a/attribute::n", "2"),
        ("//a[last()]/preceding::a[2]", "ten"),
        ("//a[@n>2 and @n<=10]", "ten"),
        ("//a[not(@n)]", "missing"),
        ("//a[@tag='a or b']", "two"),
        ("//a[starts-with(@tag,'a ')]", "two"),
        ("//a[position()>=2][position()=last()-1]", "twenty"),
        ("//a[position()<last()][last()-1]", "ten"),
        ("//a[(@n='2' or @n='10') and @n!='2']", "ten"),
        ("//a[@n='2' or @n='10' and @n='20']", "two"),
    ] {
        assert_eq!(
            text(&format!(r#"=FILTERXML("{xml}","{path}")"#), &mut env),
            expected,
            "{path}"
        );
    }
    let deep = format!("{}@n{}", "not(".repeat(25), ")".repeat(25));
    for predicate in ["@n>=NaN", "position()>last()+1", "@n='2' or ", &deep] {
        assert_eq!(
            error(
                &format!(r#"=FILTERXML("{xml}","//a[{predicate}]")"#),
                &mut env
            ),
            ExcelError::Value
        );
    }
}

#[test]
fn filterxml_namespace_predicates_follow_nested_bindings() {
    let mut env = MockEnvironment::default();
    let xml = "<r xmlns='urn:root' xmlns:p='urn:a'><p:x id='first'>a</p:x><g xmlns:p='urn:b'><p:x>b</p:x></g><p:x>c</p:x><x xmlns=''>d</x><x>e</x></r>";
    for (path, expected) in [
        ("//*[local-name()='x' and namespace-uri()='urn:b']", "b"),
        ("//*[name()='p:x' and namespace-uri()='urn:a'][last()]", "c"),
        ("//*[local-name()='x' and namespace-uri()='']", "d"),
        ("//*[name()='x' and namespace-uri()='urn:root']", "e"),
        ("//p:x/@*", "first"),
        ("/r/g/p:x/namespace::p", "urn:b"),
        ("/r/p:x[last()]/namespace::p", "urn:a"),
        ("/r/g/namespace::*[name()='p']", "urn:b"),
        ("/r/namespace::*[name()='']", "urn:root"),
        ("/r/namespace::xml", "http://www.w3.org/XML/1998/namespace"),
    ] {
        assert_eq!(
            text(&format!(r#"=FILTERXML("{xml}","{path}")"#), &mut env),
            expected,
            "{path}"
        );
    }
    assert_eq!(
        text(
            r#"=FILTERXML("<r xmlns:p='u' p:key='ok'/>","/r/@*")"#,
            &mut env
        ),
        "ok"
    );
}

#[test]
fn filterxml_rejects_invalid_prefixes_and_duplicate_expanded_attributes() {
    let mut env = MockEnvironment::default();
    for xml in [
        "<p:r/>",
        "<r p:id='1'/>",
        "<r xmlns:p=''/>",
        "<r xmlns:xml='wrong'/>",
        "<r xmlns:xmlns='u'/>",
        "<r xmlns:p='http://www.w3.org/XML/1998/namespace'/>",
        "<r xmlns:p='a' xmlns:q='a' p:id='1' q:id='2'/>",
        "<r><a xmlns:p='a'/><p:b/></r>",
        "<r:/>",
        "<a:b:c/>",
        "<r bad?='x'/>",
    ] {
        assert_eq!(
            error(&format!(r#"=FILTERXML("{xml}","/*")"#), &mut env),
            ExcelError::Value,
            "{xml}"
        );
    }
    assert_eq!(
        text(
            r#"=FILTERXML("<r xml:lang='de'/>","/r/@xml:lang")"#,
            &mut env
        ),
        "de"
    );
}

#[test]
fn filterxml_prefix_wildcards_and_normalized_text_preserve_source_values() {
    let mut env = MockEnvironment::default();
    let xml = "<r xmlns:p='urn:p'><p:a p:n='yes' n='no'> first   item </p:a><a>second</a></r>";
    for (path, expected) in [
        ("//p:*/@p:*", "yes"),
        ("//p:*[normalize-space(.)='first item']/@n", "no"),
        (
            "//*[namespace-uri() and starts-with(normalize-space(),'first')]/@p:n",
            "yes",
        ),
    ] {
        assert_eq!(
            text(&format!(r#"=FILTERXML("{xml}","{path}")"#), &mut env),
            expected,
            "{path}"
        );
    }
    for xml in [
        "<r a='1'b='2'/>",
        "<r>&#x1;</r>",
        "<r>&#65535;</r>",
        "<r>&#11;</r>",
    ] {
        assert_eq!(
            error(&format!(r#"=FILTERXML("{xml}","/r")"#), &mut env),
            ExcelError::Value,
            "{xml}"
        );
    }
}

#[test]
fn filterxml_limits_repeated_inherited_bindings() {
    let xml = format!(
        "<r xmlns:p='{}'>{}</r>",
        "x".repeat(1024),
        "<i/>".repeat(70)
    );
    let result = Fixture::new(&["Sheet1"]).eval_with(
        "Sheet1",
        &format!(r#"=FILTERXML("{xml}","//i/namespace::p")"#),
        &mut MockEnvironment::default(),
        &Limits::default(),
        &teburu_functions::builtin_registry(),
    );
    assert!(matches!(
        result,
        Err(teburu_calc::EvalError::ResourceLimitExceeded {
            resource: "xpath_namespace_work",
            ..
        })
    ));
}

#[test]
fn filterxml_nested_expressions_over_axis_results() {
    let mut env = MockEnvironment::default();
    let xml = "<r><a> 2 </a><a> 3 </a></r>";
    for (path, expected) in [
        ("concat(count(//a),'-',sum(//a))", "2-5"),
        ("normalize-space(string(//a[1]/following-sibling::a))", "3"),
        (
            "substring-after(concat('a,b',string-length(//a)),',')",
            "b3",
        ),
    ] {
        assert_eq!(
            text(&format!(r#"=FILTERXML("{xml}","{path}")"#), &mut env),
            expected
        );
    }

    let many = format!("<r>{}</r>", "<a/>".repeat(300));
    let large = format!(
        "{}{}{}",
        "<i>".repeat(50),
        "1".repeat(6000),
        "</i>".repeat(50)
    );
    for (xml, path, limit) in [
        (
            many,
            "//a/preceding-sibling::a".to_owned(),
            "xpath_axis_work",
        ),
        (
            large,
            format!("concat({})", ["//*"; 16].join(",")),
            "xpath_results",
        ),
    ] {
        let result = Fixture::new(&["Sheet1"]).eval_with(
            "Sheet1",
            &format!(r#"=FILTERXML("{xml}","{path}")"#),
            &mut env,
            &Limits::default(),
            &teburu_functions::builtin_registry(),
        );
        assert!(
            matches!(result,Err(teburu_calc::EvalError::ResourceLimitExceeded{resource,..}) if resource==limit),
            "{result:?}"
        );
    }
}
