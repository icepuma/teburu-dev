use super::*;

#[test]
fn if_is_lazy_and_coerces_conditions_with_default_false_branch() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=IF(1>0,10,1/0)"), 10.0);
    assert_eq!(fixture.eval_number("Sheet1", "=IF(0,1/0,20)"), 20.0);
    assert_eq!(fixture.eval_number("Sheet1", "=IF(\"TRUE\",5,6)"), 5.0);
    assert_eq!(
        fixture.eval("Sheet1", "=IF(TRUE,5)").value,
        Value::Number(5.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=IF(FALSE,5)").value,
        Value::Bool(false)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=IF(TRUE,,9)").value,
        Value::Number(0.0)
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=IF(\"nope\",1,2)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=IF(#N/A,1,2)"),
        ExcelError::Na
    );
}

#[test]
fn iferror_and_ifna_only_evaluate_fallback_on_matching_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.eval_number("Sheet1", "=IFERROR(1/0,42)"), 42.0);
    assert_eq!(fixture.eval_number("Sheet1", "=IFERROR(5,1/0)"), 5.0);
    assert_eq!(fixture.eval_number("Sheet1", "=IFNA(NA(),7)"), 7.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=IFNA(1/0,7)"),
        ExcelError::Div0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=IFERROR(1/0,)"), 0.0);
    assert_eq!(fixture.eval_text("Sheet1", "=IFERROR(\"ok\",0)"), "ok");
}

#[test]
fn ifs_and_switch_short_circuit_and_return_documented_errors() {
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number("Sheet1", "=IFS(FALSE,1/0,TRUE,2,TRUE,3/0)"),
        2.0
    );
    assert_eq!(fixture.eval_number("Sheet1", "=IFS(1,5,1,1/0)"), 5.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=IFS(FALSE,1,FALSE,2)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=IFS(TRUE,1,TRUE)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=SWITCH(2,1,\"one\",2,\"two\",\"other\")"),
        "two"
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=SWITCH(\"b\",\"A\",1,\"B\",2,99)"),
        2.0
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=SWITCH(5,1,\"one\",\"def\")"),
        "def"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=SWITCH(5,1,\"one\",2,\"two\")"),
        ExcelError::Na
    );
    assert_eq!(fixture.eval_number("Sheet1", "=SWITCH(1,1,2,2,1/0)"), 2.0);
}

#[test]
fn and_or_not_xor_handle_booleans_references_arrays_and_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_bool("Sheet1", "A1", true);
    fixture.set_number("Sheet1", "A2", 1.0);
    fixture.set_text("Sheet1", "A3", "ignored");
    fixture.set_number("Sheet1", "B1", 0.0);
    assert!(fixture.eval_bool("Sheet1", "=AND(TRUE,1)"));
    assert!(!fixture.eval_bool("Sheet1", "=AND(TRUE,0)"));
    assert!(fixture.eval_bool("Sheet1", "=OR(FALSE,0,2)"));
    assert!(fixture.eval_bool("Sheet1", "=NOT(0)"));
    assert!(fixture.eval_bool("Sheet1", "=XOR(TRUE,TRUE,TRUE)"));
    assert!(!fixture.eval_bool("Sheet1", "=XOR(TRUE,TRUE)"));
    assert!(fixture.eval_bool("Sheet1", "=AND(A1:A3)"));
    assert!(!fixture.eval_bool("Sheet1", "=AND(B1,TRUE)"));
    assert!(fixture.eval_bool("Sheet1", "=OR(A1:A3)"));
    assert_eq!(
        fixture.eval_error("Sheet1", "=AND(TRUE,#N/A)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=OR(FALSE,\"nope\")"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=AND(D1:D1)"),
        ExcelError::Value
    );
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=NOT({TRUE,FALSE})").value),
        vec![Value::Bool(false), Value::Bool(true)]
    );
}

#[test]
fn information_functions_inspect_values_blank_errors_and_arrays() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_text("Sheet1", "A2", "");
    fixture.set_number("Sheet1", "A3", 5.0);
    assert!(fixture.eval_bool("Sheet1", "=ISBLANK(A1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISBLANK(A2)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISBLANK(\"\")"));
    assert!(fixture.eval_bool("Sheet1", "=ISERROR(1/0)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISERROR(1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISERR(NA())"));
    assert!(fixture.eval_bool("Sheet1", "=ISERR(1/0)"));
    assert!(fixture.eval_bool("Sheet1", "=ISNA(NA())"));
    assert!(!fixture.eval_bool("Sheet1", "=ISNA(1/0)"));
    assert!(fixture.eval_bool("Sheet1", "=ISNUMBER(1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISNUMBER(\"1\")"));
    assert!(!fixture.eval_bool("Sheet1", "=ISNUMBER(A1)"));
    assert!(fixture.eval_bool("Sheet1", "=ISTEXT(\"\")"));
    assert!(fixture.eval_bool("Sheet1", "=ISLOGICAL(TRUE)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISLOGICAL(1)"));
    assert_eq!(
        array_values(&fixture.eval("Sheet1", "=ISNUMBER({1,\"x\"})").value),
        vec![Value::Bool(true), Value::Bool(false)]
    );
}

#[test]
fn isref_isformula_type_error_type_na_n_and_boolean_literals() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "D1", "=1+1");
    fixture.set_number("Sheet1", "D2", 3.0);
    assert!(fixture.eval_bool("Sheet1", "=ISREF(A1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISREF(1+1)"));
    assert!(fixture.eval_bool("Sheet1", "=ISREF(A1:A2)"));
    assert!(fixture.eval_bool("Sheet1", "=ISFORMULA(D1)"));
    assert!(!fixture.eval_bool("Sheet1", "=ISFORMULA(D2)"));
    assert_eq!(
        fixture.eval_error("Sheet1", "=ISFORMULA(1)"),
        ExcelError::Value
    );
    assert_eq!(fixture.eval("Sheet1", "=TYPE(1)").value, Value::Number(1.0));
    assert_eq!(
        fixture.eval("Sheet1", "=TYPE(\"x\")").value,
        Value::Number(2.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=TYPE(TRUE)").value,
        Value::Number(4.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=TYPE(1/0)").value,
        Value::Number(16.0)
    );
    assert_eq!(
        fixture.eval("Sheet1", "=TYPE({1,2})").value,
        Value::Number(64.0)
    );
    assert_eq!(fixture.eval_number("Sheet1", "=ERROR.TYPE(1/0)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=ERROR.TYPE(NA())"), 7.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=ERROR.TYPE(1)"),
        ExcelError::Na
    );
    assert_eq!(fixture.eval_error("Sheet1", "=NA()"), ExcelError::Na);
    assert_eq!(fixture.eval_number("Sheet1", "=N(TRUE)"), 1.0);
    assert_eq!(fixture.eval_number("Sheet1", "=N(\"5\")"), 0.0);
    assert_eq!(fixture.eval_error("Sheet1", "=N(1/0)"), ExcelError::Div0);
    assert!(fixture.eval_bool("Sheet1", "=TRUE()"));
    assert!(!fixture.eval_bool("Sheet1", "=FALSE()"));
}
