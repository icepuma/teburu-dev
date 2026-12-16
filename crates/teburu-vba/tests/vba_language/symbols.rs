use super::*;

#[test]
fn symbol_index_duplicates_and_option_explicit() {
    let source = concat!(
        "Option Explicit\n",
        "Public x As Long\n",
        "Private x As String\n",
        "Public Sub Foo()\nEnd Sub\n",
        "Public Sub Foo()\nEnd Sub\n",
        "Public Sub UseUndeclared()\n",
        "    y = 1\n",
        "    Foo\n",
        "End Sub\n",
    );
    let parsed = teburu_vba::ParsedModule {
        name: "Module1".to_string(),
        kind: ModuleKind::Standard,
        module: parse_module(source).expect("parses"),
    };
    let index = SymbolIndex::from_parsed(&[parsed]);
    assert!(
        index
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.semantic.duplicate_variable")
    );
    assert!(
        index
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.semantic.duplicate_procedure")
    );
    assert!(
        index
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.semantic.undeclared_identifier")
    );
    assert!(index.has_errors());

    // Without Option Explicit, undeclared names do not produce diagnostics.
    let source = "Sub NoExplicit()\n    y = 1\n    z = y + 1\nEnd Sub\n";
    let parsed = teburu_vba::ParsedModule {
        name: "Module1".to_string(),
        kind: ModuleKind::Standard,
        module: parse_module(source).expect("parses"),
    };
    let index = SymbolIndex::from_parsed(&[parsed]);
    assert!(
        !index
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.semantic.undeclared_identifier")
    );
}

#[test]
fn symbol_index_ambiguous_calls_and_sandbox_denials() {
    let module_a = parse_module("Public Sub Shared()\nEnd Sub\n").expect("a");
    let module_b = parse_module("Public Sub Shared()\nEnd Sub\n").expect("b");
    let caller = parse_module(concat!(
        "Sub Caller()\n",
        "    Shared\n",
        "    Shell \"cmd\"\n",
        "    CreateObject \"Scripting.Dictionary\"\n",
        "    GetObject \"x\"\n",
        "    SaveSetting \"a\", \"b\", \"c\", \"d\"\n",
        "    SendKeys \"x\"\n",
        "End Sub\n",
        "Private Sub Secret()\nEnd Sub\n",
    ))
    .expect("caller");
    let modules = vec![
        teburu_vba::ParsedModule {
            name: "A".into(),
            kind: ModuleKind::Standard,
            module: module_a,
        },
        teburu_vba::ParsedModule {
            name: "B".into(),
            kind: ModuleKind::Standard,
            module: module_b,
        },
        teburu_vba::ParsedModule {
            name: "C".into(),
            kind: ModuleKind::Standard,
            module: caller,
        },
    ];
    let index = SymbolIndex::from_parsed(&modules);
    let codes: Vec<&str> = index.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert!(
        codes.contains(&"vba.semantic.ambiguous_procedure"),
        "{codes:?}"
    );
    assert!(codes.contains(&"vba.sandbox.shell_blocked"), "{codes:?}");
    assert!(
        codes.contains(&"vba.sandbox.createobject_blocked"),
        "{codes:?}"
    );
    assert!(
        codes.contains(&"vba.sandbox.getobject_blocked"),
        "{codes:?}"
    );
    assert!(codes.contains(&"vba.sandbox.registry_blocked"), "{codes:?}");
    assert!(
        codes.contains(&"vba.sandbox.ui_automation_blocked"),
        "{codes:?}"
    );

    let declare_source = "Private Declare PtrSafe Sub Sleep Lib \"kernel32\" (ByVal ms As Long)\n";
    let parsed = teburu_vba::ParsedModule {
        name: "M".into(),
        kind: ModuleKind::Standard,
        module: parse_module(declare_source).expect("declare parses"),
    };
    let index = SymbolIndex::from_parsed(&[parsed]);
    assert!(
        index
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.sandbox.declare_blocked")
    );
}

#[test]
fn project_modules_parse_integration_and_parse_failures_collected() {
    let good = "Attribute VB_Name = \"Good\"\nOption Explicit\nPublic Function AddOne(ByVal x As Long) As Long\n    AddOne = x + 1\nEnd Function\n";
    let bad = "Attribute VB_Name = \"Bad\"\nSub Broken(\nEnd Sub\n";
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("Good", good))
        .with_module(FixtureModule::standard("Bad", bad))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("project");
    let parsed = parse_project_modules(&project, &ParserLimits::default());
    assert_eq!(parsed.modules.len(), 1);
    assert_eq!(parsed.modules[0].name, "Good");
    assert_eq!(parsed.diagnostics.len(), 1);
    assert_eq!(parsed.diagnostics[0].module, "Bad");
    assert!(parsed.diagnostics[0].code.starts_with("vba.parse."));

    let program = Program::from_project(&project, &ParserLimits::default());
    assert!(program.is_err());
}

#[test]
fn program_from_project_compiles_all_fixture_modules() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\nOption Explicit\nPublic Function DoubleIt(ByVal x As Long) As Long\n    DoubleIt = x * 2\nEnd Function\n",
        ))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("project");
    let program = Program::from_project(&project, &ParserLimits::default()).expect("program");
    assert!(
        program
            .procedure_names()
            .contains(&"Module1.DoubleIt".to_string())
    );
}

#[test]
fn arithmetic_precedence_integer_division_mod_power() {
    let source = concat!(
        "Function F() As Double\n",
        "    F = -2 ^ 2\n",
        "End Function\n",
        "Function G() As Long\n",
        "    G = 17 \\ 5\n",
        "End Function\n",
        "Function H() As Long\n",
        "    H = 17 Mod 5\n",
        "End Function\n",
        "Function K() As String\n",
        "    K = \"a\" & 1 + 2\n",
        "End Function\n",
    );
    assert_close(&run(source, "F", &[]), -4.0);
    assert_eq!(run(source, "G", &[]), Value::Long(3));
    assert_eq!(run(source, "H", &[]), Value::Long(2));
    assert_eq!(text(&run(source, "K", &[])), "a3");
}

#[test]
fn banker_rounding_and_overflow_on_assignment() {
    let source = concat!(
        "Function R1() As Long\n",
        "    R1 = 2.5\n",
        "End Function\n",
        "Function R2() As Long\n",
        "    R2 = 3.5\n",
        "End Function\n",
        "Function R3() As Long\n",
        "    R3 = -2.5\n",
        "End Function\n",
        "Function R4() As Double\n",
        "    R4 = Round(2.5)\n",
        "End Function\n",
        "Function R5() As Double\n",
        "    R5 = Round(3.5)\n",
        "End Function\n",
    );
    assert_eq!(run(source, "R1", &[]), Value::Long(2));
    assert_eq!(run(source, "R2", &[]), Value::Long(4));
    assert_eq!(run(source, "R3", &[]), Value::Long(-2));
    assert_close(&run(source, "R4", &[]), 2.0);
    assert_close(&run(source, "R5", &[]), 4.0);

    let overflow = run_err(
        "Function O() As Integer\n    O = 32768\nEnd Function\n",
        "O",
        &[],
    );
    assert_eq!(overflow.vba_number(), Some(6));
    assert_eq!(overflow.code(), "vba.runtime.vba_error");
}
