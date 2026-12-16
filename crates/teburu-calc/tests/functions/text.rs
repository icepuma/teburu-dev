use super::*;

#[test]
fn len_left_right_and_mid_use_unicode_char_semantics_and_bounds() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=LEN(\"héllo\")"), 5.0);
    assert_eq!(fixture.eval_number("Sheet1", "=LEN(\"\")"), 0.0);
    assert_eq!(fixture.eval_number("Sheet1", "=LEN(123)"), 3.0);
    assert_eq!(fixture.eval_text("Sheet1", "=LEFT(\"abcdef\",3)"), "abc");
    assert_eq!(fixture.eval_text("Sheet1", "=LEFT(\"abc\")"), "a");
    assert_eq!(fixture.eval_text("Sheet1", "=LEFT(\"abc\",0)"), "");
    assert_eq!(
        fixture.eval_error("Sheet1", "=LEFT(\"abc\",-1)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_text("Sheet1", "=RIGHT(\"abcdef\",2)"), "ef");
    assert_eq!(fixture.eval_text("Sheet1", "=RIGHT(\"abc\",10)"), "abc");
    assert_eq!(fixture.eval_text("Sheet1", "=MID(\"abcdef\",2,3)"), "bcd");
    assert_eq!(fixture.eval_text("Sheet1", "=MID(\"abc\",2,10)"), "bc");
    assert_eq!(fixture.eval_text("Sheet1", "=MID(\"abc\",10,1)"), "");
    assert_eq!(
        fixture.eval_error("Sheet1", "=MID(\"abc\",0,1)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MID(\"abc\",2,-1)"),
        ExcelError::Value
    );
}

#[test]
fn find_and_search_are_case_sensitive_insensitive_and_support_wildcards() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=FIND(\"b\",\"abc\")"), 2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FIND(\"B\",\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_number("Sheet1", "=FIND(\"\",\"abc\",2)"), 2.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=FIND(\"z\",\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=FIND(\"a\",\"abc\",0)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SEARCH(\"B\",\"abc\")"), 2.0);
    assert_eq!(
        fixture.eval_number("Sheet1", "=SEARCH(\"?c\",\"abcd\")"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=SEARCH(\"a*c\",\"abc\")"),
        1.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SEARCH(\"x\",\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SEARCH(\"a\",\"abc\",5)"),
        ExcelError::Value
    );
}

#[test]
fn substitute_replace_trim_and_case_functions_cover_string_edges() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_text("Sheet1", "=SUBSTITUTE(\"a-b-c\",\"-\",\"_\")"),
        "a_b_c"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=SUBSTITUTE(\"a-b-c\",\"-\",\"_\",2)"),
        "a-b_c"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=SUBSTITUTE(\"abc\",\"\",\"x\")"),
        "abc"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SUBSTITUTE(\"abc\",\"a\",\"x\",0)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=REPLACE(\"abcdef\",2,3,\"XY\")"),
        "aXYef"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=REPLACE(\"abc\",10,2,\"Z\")"),
        "abcZ"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=REPLACE(\"abc\",0,1,\"x\")"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval_text("Sheet1", "=TRIM(\"  a   b  \")"), "a b");
    assert_eq!(fixture.eval_text("Sheet1", "=LOWER(\"AbC\")"), "abc");
    assert_eq!(fixture.eval_text("Sheet1", "=UPPER(\"AbC\")"), "ABC");
    assert_eq!(
        fixture.eval_text("Sheet1", "=PROPER(\"hello world\")"),
        "Hello World"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=PROPER(\"don't stop\")"),
        "Don'T Stop"
    );
}

#[test]
fn concat_textjoin_value_and_exact_handle_coercion_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_number("Sheet1", "A1", 1.0);
    fixture.set_number("Sheet1", "A2", 2.0);
    assert_eq!(
        fixture.eval_text("Sheet1", "=CONCAT(\"a\",1,TRUE)"),
        "a1TRUE"
    );
    assert_eq!(fixture.eval_text("Sheet1", "=CONCAT(A1:A2)"), "12");
    assert_eq!(
        fixture.eval_text("Sheet1", "=CONCATENATE(\"x\",\"y\")"),
        "xy"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=CONCAT(\"a\",#N/A)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTJOIN(\"-\",TRUE,\"a\",\"\",\"b\")"),
        "a-b"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=TEXTJOIN(\"-\",FALSE,\"a\",\"\",\"b\")"),
        "a--b"
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=VALUE(\"$1,234.5\")"),
        1234.5
    );
    assert_eq!(fixture.eval_number("Sheet1", "=VALUE(\"5%\")"), 0.05);
    assert_eq!(fixture.eval_number("Sheet1", "=VALUE(12)"), 12.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=VALUE(\"abc\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=VALUE(TRUE)"),
        ExcelError::Value
    );
    assert!(fixture.eval_bool("Sheet1", "=EXACT(\"abc\",\"abc\")"));
    assert!(!fixture.eval_bool("Sheet1", "=EXACT(\"abc\",\"ABC\")"));
    assert_eq!(
        fixture.eval_error("Sheet1", "=EXACT(1,#REF!)"),
        ExcelError::Ref
    );
}
