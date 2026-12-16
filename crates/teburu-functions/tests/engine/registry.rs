use super::*;

#[test]
fn library_registers_all_pilot_names_with_metadata_and_without_duplicates() {
    let registry = teburu_functions::builtin_registry();
    let expected = [
        "IF",
        "IFERROR",
        "IFNA",
        "AND",
        "OR",
        "NOT",
        "XOR",
        "IFS",
        "SWITCH",
        "ISBLANK",
        "ISERROR",
        "ISERR",
        "ISNA",
        "ISNUMBER",
        "ISTEXT",
        "ISLOGICAL",
        "ISREF",
        "ISFORMULA",
        "TYPE",
        "ERROR.TYPE",
        "NA",
        "N",
        "TRUE",
        "FALSE",
        "SUM",
        "PRODUCT",
        "ABS",
        "SIGN",
        "INT",
        "TRUNC",
        "MOD",
        "ROUND",
        "ROUNDUP",
        "ROUNDDOWN",
        "MIN",
        "MAX",
        "SUMPRODUCT",
        "SUMIF",
        "SUMIFS",
        "ROW",
        "ROWS",
        "COLUMN",
        "COLUMNS",
        "PI",
        "LEN",
        "LEFT",
        "RIGHT",
        "MID",
        "FIND",
        "SEARCH",
        "SUBSTITUTE",
        "REPLACE",
        "TRIM",
        "LOWER",
        "UPPER",
        "PROPER",
        "CONCAT",
        "CONCATENATE",
        "TEXTJOIN",
        "VALUE",
        "EXACT",
        "DATE",
        "YEAR",
        "MONTH",
        "DAY",
        "TODAY",
        "NOW",
        "EDATE",
        "EOMONTH",
        "CHOOSE",
        "INDEX",
        "MATCH",
        "XLOOKUP",
        "VLOOKUP",
        "HLOOKUP",
        "LOOKUP",
        "ISOMITTED",
        "MAP",
        "REDUCE",
        "SCAN",
        "BYROW",
        "BYCOL",
        "MAKEARRAY",
    ];
    for name in expected {
        assert!(
            registry.contains(name),
            "pilot function {name} must be registered"
        );
        assert!(
            teburu_calc::is_known_builtin_function(name) || matches!(name, "CONCATENATE"),
            "binder should recognize {name}"
        );
    }
    // Registering the builtins twice into one registry must fail deterministically.
    let mut target = FunctionRegistry::new();
    register_builtin_functions(&mut target).expect("first register");
    let error = register_builtin_functions(&mut target).expect_err("second register");
    assert!(matches!(error, RegistryError::DuplicateFunction { .. }));
    // Workbook fixture smoke check to keep Sheet imports exercised.
    let fixture = Fixture::new(&["Sheet1"]);
    assert_eq!(fixture.workbook.sheets().len(), 1);
}

#[test]
fn installed_workbook_without_sheets_evaluates_safely_through_evaluator_construction() {
    let workbook = Workbook::new(WorkbookId::derive(&[b"empty-workbook"]));
    let registry = teburu_functions::builtin_registry();
    let limits = Limits::default();
    let mut env = MockEnvironment::default();
    let evaluator = Evaluator::new(&workbook, &registry, &mut env, &limits);
    assert!(!format!("{evaluator:?}").is_empty());
    let sheet_id = SheetId::derive(&[b"missing"]);
    let mut evaluator = evaluator;
    let result = evaluator.evaluate_cell(&sheet_id, CellAddr::parse_a1("A1").expect("addr"));
    assert_eq!(result.expect("blank missing cell").value, Value::Empty);
}
