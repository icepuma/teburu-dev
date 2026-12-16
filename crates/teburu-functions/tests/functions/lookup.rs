use super::*;

#[test]
fn match_handles_exact_approximate_descending_text_and_wildcard_lookup() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    for (row, key) in [10.0, 20.0, 30.0, 40.0].into_iter().enumerate() {
        fixture.set_number("Sheet1", &format!("A{}", row + 1), key);
    }
    assert_eq!(fixture.eval_number("Sheet1", "=MATCH(30,A1:A4,0)"), 3.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MATCH(25,A1:A4,0)"),
        ExcelError::Na
    );
    assert_eq!(fixture.eval_number("Sheet1", "=MATCH(25,A1:A4)"), 2.0);
    assert_eq!(fixture.eval_number("Sheet1", "=MATCH(50,A1:A4,1)"), 4.0);
    assert_eq!(
        fixture.eval_error("Sheet1", "=MATCH(5,A1:A4,1)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=MATCH(25,{40,30,20,10},-1)"),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=MATCH(\"B\",{\"a\",\"b\",\"c\"},0)"),
        2.0
    );
    assert_eq!(
        fixture.eval_number(
            "Sheet1",
            "=MATCH(\"b*\",{\"apple\",\"banana\",\"cherry\"},0)"
        ),
        2.0
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=MATCH(1,{1,2;3,4},0)"),
        ExcelError::Na
    );
}

#[test]
fn xlookup_handles_exact_not_found_defaults_approximate_wildcard_and_reverse_search() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let keys = [10.0, 20.0, 30.0, 40.0];
    let labels = ["alpha", "beta", "gamma", "delta"];
    let values = [100.0, 200.0, 300.0, 400.0];
    for index in 0..4 {
        let row = index + 1;
        fixture.set_number("Sheet1", &format!("A{row}"), keys[index]);
        fixture.set_text("Sheet1", &format!("B{row}"), labels[index]);
        fixture.set_number("Sheet1", &format!("C{row}"), values[index]);
    }
    fixture.set_number("Sheet1", "E1", 1.0);
    fixture.set_number("Sheet1", "E2", 2.0);
    fixture.set_number("Sheet1", "E3", 2.0);
    fixture.set_text("Sheet1", "F1", "x");
    fixture.set_text("Sheet1", "F2", "y");
    fixture.set_text("Sheet1", "F3", "z");

    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(30,A1:A4,B1:B4)"),
        "gamma"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(99,A1:A4,B1:B4,\"missing\")"),
        "missing"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=XLOOKUP(99,A1:A4,B1:B4)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(25,A1:A4,B1:B4,\"none\",-1)"),
        "beta"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(25,A1:A4,B1:B4,\"none\",1)"),
        "gamma"
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=XLOOKUP(\"b*\",B1:B4,C1:C4,\"none\",2)"),
        200.0
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=XLOOKUP(2,E1:E3,F1:F3,\"none\",0,-1)"),
        "z"
    );
}

#[test]
fn vlookup_hlookup_and_lookup_handle_exact_approximate_and_array_forms() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(
        fixture.eval_number(
            "Sheet1",
            r#"=VLOOKUP("b*",{"a",1;"Beta",2;"bb",3},2,FALSE)"#
        ),
        2.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", r#"=HLOOKUP("~?",{"a","?";1,2},2,FALSE)"#),
        2.0
    );
    let rows = [
        (10.0, "ten", 100.0),
        (20.0, "twenty", 200.0),
        (30.0, "thirty", 300.0),
        (40.0, "forty", 400.0),
    ];
    for (index, (key, label, value)) in rows.into_iter().enumerate() {
        let row = index + 1;
        fixture.set_number("Sheet1", &format!("A{row}"), key);
        fixture.set_text("Sheet1", &format!("B{row}"), label);
        fixture.set_number("Sheet1", &format!("C{row}"), value);
    }
    for (col, key) in [1.0, 2.0, 3.0, 4.0].into_iter().enumerate() {
        let letters = ["H", "I", "J", "K"][col];
        fixture.set_number("Sheet1", &format!("{letters}1"), key);
        fixture.set_text("Sheet1", &format!("{letters}2"), &format!("label{key}"));
    }
    assert_eq!(
        fixture.eval_number("Sheet1", "=VLOOKUP(20,A1:C4,3,FALSE)"),
        200.0
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=VLOOKUP(25,A1:C4,2,TRUE)"),
        "twenty"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=VLOOKUP(25,A1:C4,2,FALSE)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=VLOOKUP(10,A1:C4,0,FALSE)"),
        ExcelError::Value
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=VLOOKUP(10,A1:C4,4,FALSE)"),
        ExcelError::Ref
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=HLOOKUP(2,H1:K2,2,FALSE)"),
        "label2"
    );
    assert_eq!(
        fixture.eval_text("Sheet1", "=HLOOKUP(2.5,H1:K2,2,TRUE)"),
        "label2"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=HLOOKUP(9,H1:K2,2,FALSE)"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=HLOOKUP(1,H1:K2,3,FALSE)"),
        ExcelError::Ref
    );
    assert_eq!(
        fixture.eval_text(
            "Sheet1",
            "=LOOKUP(25,{10,20,30,40},{\"a\",\"b\",\"c\",\"d\"})"
        ),
        "b"
    );
    assert_eq!(
        fixture.eval_text(
            "Sheet1",
            "=LOOKUP(50,{10,20,30,40},{\"a\",\"b\",\"c\",\"d\"})"
        ),
        "d"
    );
    assert_eq!(
        fixture.eval_error("Sheet1", "=LOOKUP(5,{10,20},{\"a\",\"b\"})"),
        ExcelError::Na
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=LOOKUP(2,{1,2,3;10,20,30})"),
        20.0
    );
    assert_eq!(
        fixture.eval_number("Sheet1", "=LOOKUP(2,{1,10;2,20;3,30})"),
        20.0
    );
}
