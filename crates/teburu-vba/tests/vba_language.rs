//! Integration tests for the VBA parser, symbol index, value system,
//! interpreter, and runtime library slice.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use teburu_vba::{
    ExecutionLimits, FixedHost, FixtureModule, HostReply, HostServices, Interpreter, ModuleKind,
    ParserLimits, Program, RuntimeError, SymbolIndex, SymbolSeverity, Value, VbaInputRequest,
    VbaMessage, VbaProject, VbaProjectBuilder, parse_module, parse_module_with_limits,
    parse_project_modules,
};

fn program(source: &str) -> Program {
    match Program::from_source(source) {
        Ok(program) => program,
        Err(error) => panic!("parse failed: {error}\nsource:\n{source}"),
    }
}

fn run(source: &str, procedure: &str, args: &[Value]) -> Value {
    let program = program(source);
    let mut interpreter = Interpreter::new(program);
    match interpreter.run(procedure, args) {
        Ok(value) => value,
        Err(error) => panic!(
            "run failed: {error}\ndiagnostics: {:?}\nsource:\n{source}",
            interpreter.program().diagnostics()
        ),
    }
}

fn run_err(source: &str, procedure: &str, args: &[Value]) -> RuntimeError {
    let program = program(source);
    let mut interpreter = Interpreter::new(program);
    interpreter
        .run(procedure, args)
        .expect_err("expected runtime error")
}

fn run_host(source: &str, procedure: &str, args: &[Value], host: Box<dyn HostServices>) -> Value {
    let program = program(source);
    let mut interpreter = Interpreter::with_host(program, ExecutionLimits::default(), host);
    interpreter.run(procedure, args).expect("run with host")
}

fn run_host_err(
    source: &str,
    procedure: &str,
    args: &[Value],
    host: Box<dyn HostServices>,
) -> RuntimeError {
    let program = program(source);
    let mut interpreter = Interpreter::with_host(program, ExecutionLimits::default(), host);
    interpreter
        .run(procedure, args)
        .expect_err("expected runtime error")
}

fn num(value: &Value) -> f64 {
    match value {
        Value::Byte(v) => f64::from(*v),
        Value::Integer(v) => f64::from(*v),
        Value::Long(v) => f64::from(*v),
        Value::LongLong(v) | Value::LongPtr(v) => *v as f64,
        Value::Single(v) => f64::from(*v),
        Value::Double(v) => *v,
        Value::Currency(v) => *v as f64 / 10_000.0,
        Value::Decimal(v) => v.to_f64(),
        Value::Bool(v) => {
            if *v {
                -1.0
            } else {
                0.0
            }
        }
        other => panic!("not numeric: {other:?}"),
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text,
        other => panic!("not string: {other:?}"),
    }
}

fn assert_close(value: &Value, expected: f64) {
    let actual = num(value);
    assert!(
        (actual - expected).abs() < 1e-8,
        "expected {expected}, got {actual} ({value:?})"
    );
}

#[derive(Clone)]
struct CaptureHost {
    now: Option<f64>,
    timer: Option<f64>,
    seed: u64,
    env: BTreeMap<String, String>,
    messages: Rc<RefCell<Vec<VbaMessage>>>,
    inputs: Rc<RefCell<Vec<String>>>,
    accept_messages: bool,
}

impl CaptureHost {
    fn new() -> Self {
        Self {
            now: Some(43831.5), // 2020-01-01 12:00:00
            timer: Some(43_200.0),
            seed: 12345,
            env: BTreeMap::new(),
            messages: Rc::new(RefCell::new(Vec::new())),
            inputs: Rc::new(RefCell::new(Vec::new())),
            accept_messages: true,
        }
    }
}

impl HostServices for CaptureHost {
    fn now_serial(&mut self) -> Option<f64> {
        self.now
    }

    fn timer_seconds(&mut self) -> Option<f64> {
        self.timer
    }

    fn random_seed(&mut self) -> Option<u64> {
        Some(self.seed)
    }

    fn emit_message(&mut self, message: &VbaMessage) -> bool {
        self.messages.borrow_mut().push(message.clone());
        self.accept_messages
    }

    fn request_input(&mut self, _request: &VbaInputRequest) -> HostReply<String> {
        let mut inputs = self.inputs.borrow_mut();
        if inputs.is_empty() {
            HostReply::Denied {
                code: "test.no_input".to_string(),
                detail: "no queued input".to_string(),
            }
        } else {
            HostReply::Ready(inputs.remove(0))
        }
    }

    fn environ(&mut self, name: &str) -> Option<String> {
        self.env.get(name).cloned()
    }
}

// ---------------------------------------------------------------------------
// Parser / AST tests
// ---------------------------------------------------------------------------

#[test]
fn parses_module_header_options_and_attributes() {
    let source = concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Option Explicit\r\n",
        "Option Base 1\r\n",
        "Option Compare Text\r\n",
        "Option Private Module\r\n",
        "Public Sub Hello()\r\nEnd Sub\r\n"
    );
    let module = parse_module(source).expect("parses");
    assert_eq!(module.name.as_deref(), Some("Module1"));
    assert!(module.options.explicit);
    assert_eq!(module.options.base, 1);
    assert_eq!(module.options.compare, teburu_vba::OptionCompare::Text);
    assert!(module.options.private_module);
    assert_eq!(module.attributes.len(), 1);
    assert_eq!(module.procedures().count(), 1);
}

#[test]
fn parses_declaration_forms_with_spans() {
    let source = concat!(
        "Option Explicit\n",
        "Public Const MAX_VALUE As Long = 10, NAME As String = \"x\"\n",
        "Private WithEvents App As Object\n",
        "Public Type Point\n",
        "    X As Long\n",
        "    Y(1 To 2) As Double\n",
        "End Type\n",
        "Public Enum Color\n",
        "    Red\n",
        "    Green = 5\n",
        "    Blue\n",
        "End Enum\n",
        "Public Event Changed(ByVal source As Object, ByVal code As Long)\n",
        "Implements IFoo\n",
        "Private Declare PtrSafe Function GetTickCount Lib \"kernel32\" () As Long\n",
        "Public Static Sub S(ByVal a As Long, Optional ByRef b As String = \"z\", ParamArray rest() As Variant)\n",
        "End Sub\n",
        "Friend Function F(arr() As Long) As Double\n",
        "End Function\n",
        "Public Default Property Get Item(ByVal index As Long) As Variant\n",
        "End Property\n",
        "Public Property Let Item(ByVal index As Long, ByVal v As Variant)\n",
        "End Property\n",
        "Public Property Set ItemRef(ByVal obj As Object)\n",
        "End Property\n",
    );
    let module = parse_module(source).expect("parses");
    assert_eq!(module.constants().count(), 1);
    assert_eq!(module.constants().next().expect("const").decls.len(), 2);
    assert_eq!(module.udts().count(), 1);
    assert_eq!(module.udts().next().expect("udt").fields.len(), 2);
    let enum_decl = module.enums().next().expect("enum");
    assert_eq!(enum_decl.members.len(), 3);
    assert_eq!(enum_decl.members[1].name, "Green");
    let procs: Vec<_> = module.procedures().collect();
    assert_eq!(procs.len(), 5);
    assert_eq!(procs[0].name, "S");
    assert!(procs[0].is_static);
    assert_eq!(procs[0].params.len(), 3);
    assert_eq!(
        procs[0].params[1].pass_mode,
        Some(teburu_vba::PassMode::ByRef)
    );
    assert!(procs[0].params[1].optional);
    assert!(procs[0].params[1].default.is_some());
    assert!(procs[0].params[2].param_array);
    assert_eq!(procs[1].visibility, teburu_vba::Visibility::Friend);
    assert!(procs[1].params[0].is_array);
    assert!(procs[2].is_default);
    assert_eq!(procs[2].kind, teburu_vba::ProcedureKind::PropertyGet);
    assert_eq!(procs[3].kind, teburu_vba::ProcedureKind::PropertyLet);
    assert_eq!(procs[4].kind, teburu_vba::ProcedureKind::PropertySet);
    assert!(procs.iter().all(|proc| proc.span.start < proc.span.end));
    assert_eq!(module.declares().count(), 1);
    assert_eq!(module.declares().next().expect("declare").lib, "kernel32");
    let with_events = module.variables().next().expect("variable");
    assert!(with_events.is_with_events);
    assert!(
        module
            .declarations
            .iter()
            .any(|decl| matches!(decl, teburu_vba::ModuleDecl::Implements { .. }))
    );
}

#[test]
fn parses_precedence_and_expressions() {
    let module = parse_module(
        "Function F() As Double\n    F = -2 ^ 2 + 10 Mod 4 * 2 \\ 3 & \"x\"\nEnd Function\n",
    )
    .expect("parses");
    let proc = module.procedures().next().expect("proc");
    assert_eq!(proc.body.len(), 1);
    let stmt = &proc.body[0];
    let teburu_vba::StmtKind::Assign { value, .. } = &stmt.kind else {
        panic!("not assign");
    };
    // Top-level operator should be `&` (lower precedence than arithmetic).
    let teburu_vba::ExprKind::Binary { op, .. } = &value.kind else {
        panic!("not binary");
    };
    assert_eq!(op, &teburu_vba::BinaryOp::Concat);
}

#[test]
fn parses_statements_all_forms() {
    let source = concat!(
        "Sub AllForms()\n",
        "    Dim x As Long, arr(1 To 3) As Long, dyn() As String\n",
        "    Const local As Long = 3\n",
        "    Let x = 1\n",
        "    Set dyn = Array(\"a\", \"b\")\n",
        "    ReDim Preserve arr(1 To 5)\n",
        "    Erase arr\n",
        "    If x > 0 Then x = 2 Else x = 3\n",
        "    If x > 1 Then\n",
        "        x = 4\n",
        "    ElseIf x = 1 Then\n",
        "        x = 5\n",
        "    Else\n",
        "        x = 6\n",
        "    End If\n",
        "    Select Case x\n",
        "        Case 1, 2\n",
        "            x = 7\n",
        "        Case 3 To 5\n",
        "            x = 8\n",
        "        Case Is > 10\n",
        "            x = 9\n",
        "        Case Else\n",
        "            x = 10\n",
        "    End Select\n",
        "    For i = 1 To 3 Step 2\n",
        "        GoSub Helper\n",
        "        Exit For\n",
        "Helper:\n",
        "        GoTo Done\n",
        "    Next i\n",
        "    For Each v In Array(1, 2)\n",
        "        x = x + 1\n",
        "    Next\n",
        "    Do While x > 0\n",
        "        x = x - 1\n",
        "        If x = 5 Then Exit Do\n",
        "    Loop\n",
        "    Do Until x = 0\n",
        "        x = x - 1\n",
        "    Loop\n",
        "    Do\n",
        "        Exit Do\n",
        "    Loop\n",
        "    While x < 3\n",
        "        x = x + 1\n",
        "    Wend\n",
        "    With Array(1)\n",
        "        x = .Item(0)\n",
        "    End With\n",
        "Done:\n",
        "    On Error Resume Next\n",
        "    On Error GoTo 0\n",
        "    On Error GoTo Done\n",
        "    Resume Next\n",
        "    Resume\n",
        "    Resume Done\n",
        "    Return\n",
        "    Stop\n",
        "    End\n",
        "End Sub\n",
        "Sub Helper()\nEnd Sub\n",
    );
    let module = parse_module(source).expect("parses");
    let proc = module.procedures().next().expect("proc");
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::SelectCase(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::For(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::ForEach(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::With(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::OnError(_)))
    );
    assert!(
        proc.body
            .iter()
            .any(|stmt| matches!(stmt.kind, teburu_vba::StmtKind::Resume(_)))
    );
}

#[test]
fn parse_error_spans_and_limits() {
    let error = parse_module("Sub Foo( \nEnd Sub").expect_err("must fail");
    assert_eq!(error.code(), "vba.parse.unexpected_token");
    assert!(error.span.start_line >= 1);
    assert!(error.to_string().contains(error.code()));

    let error = parse_module("Sub Foo()\n    x = 1\n").expect_err("missing End Sub");
    assert_eq!(error.code(), "vba.parse.missing_end");

    let error = parse_module("Sub Foo()\n    x = AddressOf Bar\nEnd Sub").expect_err("addressof");
    assert_eq!(error.code(), "vba.parse.unsupported_address_of");

    let limits = ParserLimits {
        max_source_bytes: 8,
        ..ParserLimits::default()
    };
    let error =
        parse_module_with_limits("Sub Foo()\nEnd Sub\n", &limits).expect_err("source limit");
    assert_eq!(error.code(), "vba.lex.source_too_long");

    let limits = ParserLimits {
        max_tokens: 3,
        ..ParserLimits::default()
    };
    let error = parse_module_with_limits("Sub Foo()\nEnd Sub\n", &limits).expect_err("token limit");
    assert_eq!(error.code(), "vba.lex.too_many_tokens");

    let nested = format!(
        "Function F() As Long\n{}F = 1\n{}End Function\n",
        "If True Then\n".repeat(40),
        "End If\n".repeat(40)
    );
    let limits = ParserLimits {
        max_nesting_depth: 5,
        ..ParserLimits::default()
    };
    let error = parse_module_with_limits(&nested, &limits).expect_err("depth limit");
    assert_eq!(error.code(), "vba.parse.nesting_too_deep");

    let many = format!(
        "Sub Big()\n{}\nEnd Sub\n",
        (0..100)
            .map(|i| format!("x = {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let limits = ParserLimits {
        max_nodes: 10,
        ..ParserLimits::default()
    };
    let error = parse_module_with_limits(&many, &limits).expect_err("node limit");
    assert_eq!(error.code(), "vba.parse.too_many_nodes");
}

#[test]
fn conditional_compilation_and_line_continuations() {
    let source = concat!(
        "#Const FEATURE = 1\r\n",
        "#If VBA7 And FEATURE Then\r\n",
        "Function Chosen() As Long\r\n",
        "    Chosen = 1 + _\r\n",
        "        2 ' comment\r\n",
        "End Function\r\n",
        "#Else\r\n",
        "Function Chosen() As Long\r\n",
        "    Chosen = 99\r\n",
        "End Function\r\n",
        "#End If\r\n",
    );
    let module = parse_module(source).expect("parses preprocessor");
    assert_eq!(module.procedures().count(), 1);
    let value = run(source, "Chosen", &[]);
    assert_eq!(value, Value::Long(3));
}

#[test]
fn file_statements_parse_as_unsupported_ops() {
    let module = parse_module(
        "Sub FileStuff()\n    Open \"a.txt\" For Input As #1\n    Close #1\nEnd Sub\n",
    )
    .expect("parses");
    let proc = module.procedures().next().expect("proc");
    assert_eq!(proc.body.len(), 2);
    assert!(matches!(
        proc.body[0].kind,
        teburu_vba::StmtKind::Unsupported { .. }
    ));
    let error = run_err(
        "Sub FileStuff()\n    Open \"a.txt\" For Input As #1\nEnd Sub\n",
        "FileStuff",
        &[],
    );
    assert_eq!(error.code(), "vba.capability.file_unavailable");
}

// ---------------------------------------------------------------------------
// Symbol index tests
// ---------------------------------------------------------------------------

#[test]
fn symbol_index_visibility_udfs_macros_and_events() {
    let standard = parse_module(concat!(
        "Option Explicit\n",
        "Public Sub MacroOne()\nEnd Sub\n",
        "Public Function UdfOne(ByVal x As Long) As Long\n    UdfOne = x\nEnd Function\n",
        "Private Function Hidden() As Long\nEnd Function\n",
        "Friend Sub FriendSub()\nEnd Sub\n",
    ))
    .expect("standard");
    let class = parse_module("Public Sub ClassMethod()\nEnd Sub\n").expect("class");
    let document = parse_module(concat!(
        "Private Sub Workbook_Open()\nEnd Sub\n",
        "Public Sub Worksheet_Change(ByVal Target As Object)\nEnd Sub\n",
    ))
    .expect("document");
    let modules = vec![
        teburu_vba::ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module: standard,
        },
        teburu_vba::ParsedModule {
            name: "Class1".to_string(),
            kind: ModuleKind::Class,
            module: class,
        },
        teburu_vba::ParsedModule {
            name: "ThisWorkbook".to_string(),
            kind: ModuleKind::Document,
            module: document,
        },
    ];
    let index = SymbolIndex::from_parsed(&modules);
    assert_eq!(index.udfs.len(), 1);
    assert_eq!(index.udfs[0].name, "UdfOne");
    assert!(index.macros.iter().any(|m| m.name == "MacroOne"));
    assert!(index.macros.iter().any(|m| m.name == "UdfOne"));
    assert!(!index.macros.iter().any(|m| m.name == "Hidden"));
    assert_eq!(index.event_procedures.len(), 2);
    assert_eq!(index.event_procedures[0].object_name, "Workbook");
    assert_eq!(index.event_procedures[0].event_name, "Open");
    assert_eq!(index.event_procedures[1].parameters.len(), 1);
    let hidden = index.procedures_named(Some("Module1"), "Hidden");
    assert_eq!(hidden.len(), 1);
    assert_eq!(hidden[0].visibility, teburu_vba::Visibility::Private);
    let friend_proc = index.procedures_named(Some("Module1"), "FriendSub");
    assert_eq!(friend_proc[0].visibility, teburu_vba::Visibility::Friend);
    assert!(
        index
            .diagnostics
            .iter()
            .all(|d| d.severity != SymbolSeverity::Error)
    );
}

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

// ---------------------------------------------------------------------------
// Interpreter core tests
// ---------------------------------------------------------------------------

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

#[test]
fn conversions_and_type_info() {
    let source = concat!(
        "Function S() As String\n",
        "    S = CStr(CInt(\"42\")) & \"|\" & CStr(CBool(1)) & \"|\" & CStr(CDbl(\"1.5\")) & \"|\" & CStr(CCur(12.34565)) & \"|\" & CStr(CDec(\"1.25\"))\n",
        "End Function\n",
        "Function T() As String\n",
        "    T = TypeName(CInt(1)) & \",\" & TypeName(\"x\") & \",\" & TypeName(Empty) & \",\" & TypeName(Null) & \",\" & TypeName(Array(1))\n",
        "End Function\n",
        "Function V() As Long\n",
        "    V = VarType(CLng(1)) + VarType(CDbl(1)) + VarType(CStr(\"x\"))\n",
        "End Function\n",
        "Function I() As String\n",
        "    I = CStr(IsNumeric(\"1.5\")) & \",\" & CStr(IsNumeric(\"abc\")) & \",\" & CStr(IsDate(\"1/2/2020\")) & \",\" & CStr(IsEmpty(Empty)) & \",\" & CStr(IsNull(Null)) & \",\" & CStr(IsArray(Array(1))) & \",\" & CStr(IsError(CVErr(2007)))\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "S", &[])), "42|True|1.5|12.3456|1.25");
    assert_eq!(
        text(&run(source, "T", &[])),
        "Integer,String,Empty,Null,Variant()"
    );
    assert_eq!(run(source, "V", &[]), Value::Long(3 + 5 + 8));
    assert_eq!(
        text(&run(source, "I", &[])),
        "True,False,True,True,True,True,True"
    );
}

#[test]
fn arrays_option_base_lbound_ubound_and_redim_preserve() {
    let source = concat!(
        "Option Base 1\n",
        "Function Bounds() As String\n",
        "    Dim a(3) As Long\n",
        "    Bounds = CStr(LBound(a)) & \":\" & CStr(UBound(a))\n",
        "End Function\n",
        "Function TwoD() As Long\n",
        "    Dim m(1 To 2, 1 To 3) As Long\n",
        "    m(2, 3) = 7\n",
        "    TwoD = m(2, 3)\n",
        "End Function\n",
        "Function Dynamic() As String\n",
        "    Dim a() As Long\n",
        "    ReDim a(1 To 2)\n",
        "    a(1) = 10\n",
        "    a(2) = 20\n",
        "    ReDim Preserve a(1 To 4)\n",
        "    a(4) = 40\n",
        "    Dynamic = CStr(a(1)) & \",\" & CStr(a(2)) & \",\" & CStr(a(3)) & \",\" & CStr(a(4)) & \",\" & CStr(UBound(a))\n",
        "End Function\n",
        "Function Preserve2D() As Long\n",
        "    Dim m() As Long\n",
        "    ReDim m(1 To 2, 1 To 2)\n",
        "    m(2, 2) = 9\n",
        "    ReDim Preserve m(1 To 2, 1 To 3)\n",
        "    Preserve2D = m(2, 2)\n",
        "End Function\n",
        "Function BadPreserve() As Long\n",
        "    Dim m() As Long\n",
        "    ReDim m(1 To 2, 1 To 2)\n",
        "    On Error Resume Next\n",
        "    ReDim Preserve m(1 To 3, 1 To 2)\n",
        "    BadPreserve = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "Bounds", &[])), "1:3");
    assert_eq!(run(source, "TwoD", &[]), Value::Long(7));
    assert_eq!(text(&run(source, "Dynamic", &[])), "10,20,0,40,4");
    assert_eq!(run(source, "Preserve2D", &[]), Value::Long(9));
    assert_eq!(run(source, "BadPreserve", &[]), Value::Long(9));
}

#[test]
fn option_compare_text_binary_and_like() {
    let text_source = concat!(
        "Option Compare Text\n",
        "Function Cmp() As Long\n",
        "    Cmp = StrComp(\"abc\", \"ABC\")\n",
        "End Function\n",
        "Function Pos() As Long\n",
        "    Pos = InStr(\"Hello World\", \"world\")\n",
        "End Function\n",
        "Function Lk() As Boolean\n",
        "    Lk = \"Hello\" Like \"h*\"\n",
        "End Function\n",
    );
    assert_eq!(run(text_source, "Cmp", &[]), Value::Long(0));
    assert_eq!(run(text_source, "Pos", &[]), Value::Long(7));
    assert_eq!(run(text_source, "Lk", &[]), Value::Bool(true));

    let binary_source = concat!(
        "Option Compare Binary\n",
        "Function Cmp() As Long\n",
        "    Cmp = StrComp(\"abc\", \"ABC\")\n",
        "End Function\n",
        "Function Pos() As Long\n",
        "    Pos = InStr(\"Hello World\", \"world\")\n",
        "End Function\n",
        "Function Lk() As Boolean\n",
        "    Lk = \"Hello\" Like \"h*\"\n",
        "End Function\n",
    );
    assert_eq!(run(binary_source, "Cmp", &[]), Value::Long(1));
    assert_eq!(run(binary_source, "Pos", &[]), Value::Long(0));
    assert_eq!(run(binary_source, "Lk", &[]), Value::Bool(false));
}

#[test]
fn control_flow_if_select_loops_exit() {
    let source = concat!(
        "Function LoopSum() As Long\n",
        "    Dim total As Long\n",
        "    For i = 1 To 10\n",
        "        If i = 3 Then\n",
        "            total = total + 10\n",
        "        ElseIf i > 8 Then\n",
        "            Exit For\n",
        "        Else\n",
        "            total = total + i\n",
        "        End If\n",
        "    Next i\n",
        "    LoopSum = total\n",
        "End Function\n",
        "Function SelectTest(ByVal x As Long) As String\n",
        "    Select Case x\n",
        "        Case 1, 2\n",
        "            SelectTest = \"low\"\n",
        "        Case 3 To 5\n",
        "            SelectTest = \"mid\"\n",
        "        Case Is > 10\n",
        "            SelectTest = \"high\"\n",
        "        Case Else\n",
        "            SelectTest = \"other\"\n",
        "    End Select\n",
        "End Function\n",
        "Function DoSum() As Long\n",
        "    Dim n As Long, s As Long\n",
        "    n = 5\n",
        "    Do While n > 0\n",
        "        s = s + n\n",
        "        n = n - 1\n",
        "    Loop\n",
        "    n = 0\n",
        "    Do Until n = 3\n",
        "        n = n + 1\n",
        "    Loop\n",
        "    Do\n",
        "        s = s + 100\n",
        "        Exit Do\n",
        "    Loop\n",
        "    While n < 5\n",
        "        n = n + 1\n",
        "    Wend\n",
        "    DoSum = s + n\n",
        "End Function\n",
        "Function ForEachSum() As Long\n",
        "    Dim v As Variant, total As Long\n",
        "    For Each v In Array(1, 2, 3, 4)\n",
        "        total = total + v\n",
        "    Next v\n",
        "    ForEachSum = total\n",
        "End Function\n",
    );
    assert_eq!(run(source, "LoopSum", &[]), Value::Long(43));
    assert_eq!(text(&run(source, "SelectTest", &[Value::Long(2)])), "low");
    assert_eq!(text(&run(source, "SelectTest", &[Value::Long(4)])), "mid");
    assert_eq!(text(&run(source, "SelectTest", &[Value::Long(20)])), "high");
    assert_eq!(text(&run(source, "SelectTest", &[Value::Long(7)])), "other");
    assert_eq!(run(source, "DoSum", &[]), Value::Long(120));
    assert_eq!(run(source, "ForEachSum", &[]), Value::Long(10));
}

#[test]
fn goto_gosub_labels_and_line_numbers() {
    let source = concat!(
        "Function Jump() As Long\n",
        "    Dim x As Long\n",
        "    x = 1\n",
        "    GoTo 100\n",
        "    x = 99\n",
        "100 x = x + 1\n",
        "    GoSub Sub1\n",
        "    Jump = x\n",
        "    Exit Function\n",
        "Sub1:\n",
        "    x = x + 10\n",
        "    Return\n",
        "End Function\n",
        "Function LabelJump() As Long\n",
        "    Dim x As Long\n",
        "    GoTo Done\n",
        "    x = 1\n",
        "Done:\n",
        "    x = x + 5\n",
        "    LabelJump = x\n",
        "End Function\n",
        "Function BadReturn() As Long\n",
        "    On Error Resume Next\n",
        "    Return\n",
        "    BadReturn = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(run(source, "Jump", &[]), Value::Long(12));
    assert_eq!(run(source, "LabelJump", &[]), Value::Long(5));
    assert_eq!(run(source, "BadReturn", &[]), Value::Long(3));
}

#[test]
fn udt_type_and_with_blocks() {
    let source = concat!(
        "Public Type Inner\n",
        "    Value As Long\n",
        "End Type\n",
        "Public Type Outer\n",
        "    Name As String\n",
        "    Inner As Inner\n",
        "    Items(1 To 2) As Long\n",
        "End Type\n",
        "Function UdtTest() As String\n",
        "    Dim u As Outer\n",
        "    u.Name = \"box\"\n",
        "    u.Inner.Value = 42\n",
        "    u.Items(2) = 7\n",
        "    UdtTest = u.Name & \":\" & CStr(u.Inner.Value) & \":\" & CStr(u.Items(2))\n",
        "End Function\n",
        "Function WithTest() As Long\n",
        "    Dim u As Outer\n",
        "    With u\n",
        "        .Name = \"x\"\n",
        "        .Inner.Value = 5\n",
        "        With .Inner\n",
        "            .Value = .Value + 2\n",
        "        End With\n",
        "    End With\n",
        "    WithTest = u.Inner.Value\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "UdtTest", &[])), "box:42:7");
    assert_eq!(run(source, "WithTest", &[]), Value::Long(7));
}

#[test]
fn byref_byval_optional_ismissing_paramarray_and_defaults() {
    let source = concat!(
        "Sub Swap(ByRef a As Variant, ByRef b As Variant)\n",
        "    Dim t As Variant\n",
        "    t = a\n",
        "    a = b\n",
        "    b = t\n",
        "End Sub\n",
        "Sub IncTyped(ByRef x As Long)\n",
        "    x = x + 1\n",
        "End Sub\n",
        "Sub IncByVal(ByVal x As Long)\n",
        "    x = x + 1\n",
        "End Sub\n",
        "Function OptTest(Optional ByVal a As Long = 5, Optional ByVal b As Variant) As String\n",
        "    OptTest = CStr(a) & \":\" & CStr(IsMissing(b))\n",
        "End Function\n",
        "Function SumAll(ParamArray values() As Variant) As Double\n",
        "    Dim v As Variant\n",
        "    For Each v In values\n",
        "        SumAll = SumAll + v\n",
        "    Next\n",
        "End Function\n",
        "Function Calls() As String\n",
        "    Dim x As Long, y As Long\n",
        "    x = 1: y = 2\n",
        "    Swap x, y\n",
        "    IncTyped x\n",
        "    IncByVal x\n",
        "    Calls = CStr(x) & \",\" & CStr(y) & \",\" & OptTest() & \",\" & OptTest(9, 1) & \",\" & CStr(SumAll(1, 2, 3))\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "Calls", &[])), "3,1,5:True,9:False,6");
}

#[test]
fn recursion_static_locals_and_persistent_module_state() {
    let source = concat!(
        "Public counter As Long\n",
        "Function Fact(ByVal n As Long) As Double\n",
        "    If n <= 1 Then\n",
        "        Fact = 1\n",
        "    Else\n",
        "        Fact = n * Fact(n - 1)\n",
        "    End If\n",
        "End Function\n",
        "Function NextStatic() As Long\n",
        "    Static calls As Long\n",
        "    calls = calls + 1\n",
        "    NextStatic = calls\n",
        "End Function\n",
        "Function Bump() As Long\n",
        "    counter = counter + 1\n",
        "    Bump = counter\n",
        "End Function\n",
    );
    let program = program(source);
    let mut interpreter = Interpreter::new(program);
    assert_close(
        &interpreter.run("Fact", &[Value::Long(6)]).expect("fact"),
        720.0,
    );
    assert_eq!(
        interpreter.run("NextStatic", &[]).expect("s1"),
        Value::Long(1)
    );
    assert_eq!(
        interpreter.run("NextStatic", &[]).expect("s2"),
        Value::Long(2)
    );
    assert_eq!(interpreter.run("Bump", &[]).expect("b1"), Value::Long(1));
    assert_eq!(interpreter.run("Bump", &[]).expect("b2"), Value::Long(2));
    assert_eq!(
        interpreter.run("NextStatic", &[]).expect("s3"),
        Value::Long(3)
    );
}

#[test]
fn sub_call_forms_and_function_return_conversion() {
    let source = concat!(
        "Sub SetGlobal(ByVal v As Long)\n",
        "    g = v\n",
        "End Sub\n",
        "Sub SetGlobalParens(ByVal v As Long)\n",
        "    g = v * 2\n",
        "End Sub\n",
        "Public g As Long\n",
        "Function Roundtrip() As Integer\n",
        "    Call SetGlobal(5)\n",
        "    Roundtrip = g + 0.6\n",
        "    SetGlobalParens 7\n",
        "End Function\n",
        "Function GetG() As Long\n",
        "    GetG = g\n",
        "End Function\n",
    );
    let program = program(source);
    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        interpreter.run("Roundtrip", &[]).expect("rt"),
        Value::Integer(6)
    );
    assert_eq!(interpreter.run("GetG", &[]).expect("g"), Value::Long(14));
    assert_eq!(
        interpreter.run("Module1.GetG", &[]).expect("qualified"),
        Value::Long(14)
    );
}

#[test]
fn class_module_properties_initialize_terminate_and_me() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Public initialized As Long\n",
                "Public terminated As Long\n",
                "Function ClassTest() As String\n",
                "    Dim c As Class1\n",
                "    Set c = New Class1\n",
                "    c.Value = 10\n",
                "    c.Bump 5\n",
                "    Dim r As String\n",
                "    r = CStr(c.Value) & \":\" & CStr(c.Indexed(2)) & \":\" & CStr(initialized) & \":\" & c.Name\n",
                "    Set c = Nothing\n",
                "    ClassTest = r & \":\" & CStr(terminated)\n",
                "End Function\n",
            ),
        ))
        .with_module(FixtureModule::class(
            "Class1",
            concat!(
                "Private mValue As Long\n",
                "Private mInit As Long\n",
                "Private Sub Class_Initialize()\n",
                "    mInit = 1\n",
                "    initialized = initialized + mInit\n",
                "End Sub\n",
                "Private Sub Class_Terminate()\n",
                "    terminated = terminated + 1\n",
                "End Sub\n",
                "Public Property Get Value() As Long\n",
                "    Value = mValue\n",
                "End Property\n",
                "Public Property Let Value(ByVal v As Long)\n",
                "    mValue = v\n",
                "End Property\n",
                "Public Sub Bump(ByVal amount As Long)\n",
                "    mValue = mValue + amount\n",
                "End Sub\n",
                "Public Function Indexed(ByVal i As Long) As Long\n",
                "    Indexed = mValue * i\n",
                "End Function\n",
                "Public Property Get Name() As String\n",
                "    Name = \"Class1\"\n",
                "End Property\n",
            ),
        ))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("project");
    let program = Program::from_project(&project, &ParserLimits::default()).expect("program");
    let mut interpreter = Interpreter::new(program);
    let result = interpreter.run("ClassTest", &[]).expect("class test");
    assert_eq!(text(&result), "15:30:1:Class1:1");
}

#[test]
fn error_handling_resume_next_goto_and_err_object() {
    let source = concat!(
        "Function ResumeNextTest() As Long\n",
        "    Dim x As Long\n",
        "    On Error Resume Next\n",
        "    x = 1 / 0\n",
        "    ResumeNextTest = Err.Number\n",
        "    Err.Clear\n",
        "    x = x + 1\n",
        "End Function\n",
        "Function HandlerTest() As String\n",
        "    Dim s As String, handled As String\n",
        "    On Error GoTo Handler\n",
        "    s = \"before\"\n",
        "    Err.Raise 5, \"MySource\", \"boom\"\n",
        "    If handled = \"\" Then s = \"after\"\n",
        "    HandlerTest = handled & \":\" & s\n",
        "    Exit Function\n",
        "Handler:\n",
        "    handled = CStr(Err.Number) & \":\" & Err.Description & \":\" & Err.Source & \":\" & s\n",
        "    Resume Next\n",
        "End Function\n",
        "Function ResumeRetry() As Long\n",
        "    Dim attempts As Long\n",
        "    On Error GoTo FixIt\n",
        "Attempt:\n",
        "    attempts = attempts + 1\n",
        "    If attempts < 2 Then\n",
        "        Err.Raise 11\n",
        "    End If\n",
        "    ResumeRetry = attempts\n",
        "    Exit Function\n",
        "FixIt:\n",
        "    Resume Attempt\n",
        "End Function\n",
        "Function Propagate() As Long\n",
        "    On Error Resume Next\n",
        "    Propagate = RaiseInner()\n",
        "    Propagate = Err.Number\n",
        "End Function\n",
        "Function RaiseInner() As Long\n",
        "    Err.Raise 13\n",
        "    RaiseInner = 1\n",
        "End Function\n",
        "Function CvErrData() As String\n",
        "    Dim e As Variant\n",
        "    e = CVErr(2007)\n",
        "    CvErrData = CStr(IsError(e)) & \":\" & TypeName(e) & \":\" & CStr(VarType(e))\n",
        "End Function\n",
    );
    assert_eq!(run(source, "ResumeNextTest", &[]), Value::Long(11));
    assert_eq!(
        text(&run(source, "HandlerTest", &[])),
        "5:boom:MySource:before:before"
    );
    assert_eq!(run(source, "ResumeRetry", &[]), Value::Long(2));
    assert_eq!(run(source, "Propagate", &[]), Value::Long(13));
    assert_eq!(text(&run(source, "CvErrData", &[])), "True:Error:10");
}

#[test]
fn option_explicit_runtime_diagnostics_and_no_explicit_dynamic() {
    let explicit = "Option Explicit\nFunction F() As Long\n    F = unknownVar + 1\nEnd Function\n";
    let program = program(explicit);
    assert!(
        program
            .diagnostics()
            .iter()
            .any(|diag| diag.code == "vba.semantic.undeclared_identifier")
    );
    let mut interpreter = Interpreter::new(program);
    let error = interpreter.run("F", &[]).expect_err("undeclared");
    assert_eq!(error.code(), "vba.runtime.undefined_name");

    let implicit = "Function F() As Long\n    x = 5\n    F = x + 1\nEnd Function\n";
    assert_eq!(run(implicit, "F", &[]), Value::Long(6));
}

#[test]
fn denied_constructs_at_runtime_and_placeholder_host_objects() {
    let shell_source = "Sub S()\n    Shell \"cmd\"\nEnd Sub\n";
    let error = run_err(shell_source, "S", &[]);
    assert_eq!(error.code(), "vba.sandbox.shell_blocked");

    let error = run_err(
        "Sub S()\n    CreateObject \"Scripting.Dictionary\"\nEnd Sub\n",
        "S",
        &[],
    );
    assert_eq!(error.code(), "vba.sandbox.createobject_blocked");

    let error = run_err("Sub S()\n    GetObject \"x\"\nEnd Sub\n", "S", &[]);
    assert_eq!(error.code(), "vba.sandbox.getobject_blocked");

    let error = run_err(
        "Sub S()\n    SaveSetting \"a\", \"b\", \"c\", \"d\"\nEnd Sub\n",
        "S",
        &[],
    );
    assert_eq!(error.code(), "vba.sandbox.registry_blocked");

    let error = run_err(
        "Function F() As Long\n    F = Range(\"A1\").Value\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.code(), "vba.runtime.unsupported_host_object");

    let error = run_err(
        "Function F() As Long\n    F = Application.Version\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.code(), "vba.runtime.unsupported_object_member");
}

#[test]
fn limits_fuel_depth_array_string() {
    let loop_source = "Sub Forever()\n    Do\n        x = x + 1\n    Loop\nEnd Sub\n";
    let prog = program(loop_source);
    let limits = ExecutionLimits {
        max_steps: 200,
        ..ExecutionLimits::default()
    };
    let mut interpreter = Interpreter::with_limits(prog, limits);
    let error = interpreter.run("Forever", &[]).expect_err("fuel");
    assert_eq!(error.code(), "vba.runtime.fuel_exhausted");

    let recursion = "Function Rec(ByVal n As Long) As Long\n    Rec = Rec(n + 1)\nEnd Function\n";
    let prog = program(recursion);
    let limits = ExecutionLimits {
        max_call_depth: 20,
        ..ExecutionLimits::default()
    };
    let mut interpreter = Interpreter::with_limits(prog, limits);
    let error = interpreter
        .run("Rec", &[Value::Long(0)])
        .expect_err("depth");
    assert_eq!(error.code(), "vba.runtime.call_depth_exceeded");

    let big_array =
        "Function Big() As Long\n    Dim a(1 To 100) As Long\n    Big = 1\nEnd Function\n";
    let prog = program(big_array);
    let limits = ExecutionLimits {
        max_array_cells: 10,
        ..ExecutionLimits::default()
    };
    let mut interpreter = Interpreter::with_limits(prog, limits);
    let error = interpreter.run("Big", &[]).expect_err("array");
    assert_eq!(error.code(), "vba.runtime.array_limit_exceeded");

    let big_string = "Function Big() As String\n    Big = Space(100)\nEnd Function\n";
    let prog = program(big_string);
    let limits = ExecutionLimits {
        max_string_bytes: 10,
        ..ExecutionLimits::default()
    };
    let mut interpreter = Interpreter::with_limits(prog, limits);
    let error = interpreter.run("Big", &[]).expect_err("string");
    assert_eq!(error.code(), "vba.runtime.string_limit_exceeded");
}

// ---------------------------------------------------------------------------
// Runtime library tests
// ---------------------------------------------------------------------------

#[test]
fn string_functions_breadth() {
    let source = concat!(
        "Function S1() As String\n",
        "    S1 = Left(\"abcdef\", 3) & \"|\" & Right(\"abcdef\", 2) & \"|\" & Mid(\"abcdef\", 2, 3) & \"|\" & Mid(\"abcdef\", 5)\n",
        "End Function\n",
        "Function S2() As String\n",
        "    S2 = CStr(Len(\"héllo\")) & \"|\" & CStr(InStr(\"banana\", \"na\")) & \"|\" & CStr(InStr(3, \"banana\", \"na\")) & \"|\" & CStr(InStrRev(\"banana\", \"na\")) & \"|\" & CStr(StrComp(\"a\", \"b\"))\n",
        "End Function\n",
        "Function S3() As String\n",
        "    S3 = Replace(\"a-b-c\", \"-\", \"+\") & \"|\" & Join(Split(\"a,b,c\", \",\"), \";\") & \"|\" & Trim(\"  x  \") & \"|\" & LTrim(\"  x\") & \"|\" & RTrim(\"x  \")\n",
        "End Function\n",
        "Function S4() As String\n",
        "    S4 = LCase(\"AbC\") & \"|\" & UCase(\"AbC\") & \"|\" & StrReverse(\"abc\") & \"|\" & Space(3) & \"|\" & String(3, \"x\") & \"|\" & StrConv(\"hello world\", 3)\n",
        "End Function\n",
        "Function S5() As String\n",
        "    S5 = CStr(Asc(\"A\")) & \"|\" & Chr(66) & \"|\" & ChrW(67) & \"|\" & CStr(AscW(\"D\"))\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "S1", &[])), "abc|ef|bcd|ef");
    assert_eq!(text(&run(source, "S2", &[])), "5|3|3|5|-1");
    assert_eq!(text(&run(source, "S3", &[])), "a+b+c|a;b;c|x|x|x");
    assert_eq!(
        text(&run(source, "S4", &[])),
        "abc|ABC|cba|   |xxx|Hello World"
    );
    assert_eq!(text(&run(source, "S5", &[])), "65|B|C|68");
}

#[test]
fn split_join_filter_and_empty_cases() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim parts() As String\n",
        "    parts = Split(\"alpha,beta,gamma\", \",\")\n",
        "    F = CStr(UBound(parts)) & \":\" & Join(parts, \"-\")\n",
        "End Function\n",
        "Function Flt() As String\n",
        "    Dim a() As String\n",
        "    a = Split(\"apple,banana,apricot\", \",\")\n",
        "    Flt = Join(Filter(a, \"ap\"), \",\")\n",
        "End Function\n",
        "Function Lim() As String\n",
        "    Lim = Join(Split(\"a,b,c,d\", \",\", 2), \"|\")\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "2:alpha-beta-gamma");
    assert_eq!(text(&run(source, "Flt", &[])), "apple,apricot");
    assert_eq!(text(&run(source, "Lim", &[])), "a|b,c,d");
}

#[test]
fn hex_oct_str_val_and_escape_formats() {
    let source = concat!(
        "Function F() As String\n",
        "    F = Hex(255) & \"|\" & Hex(-1) & \"|\" & Oct(8) & \"|\" & Str(42) & \"|\" & Str(-3) & \"|\" & CStr(Val(\"  12.5abc\")) & \"|\" & CStr(Val(\"&HFF\"))\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "FF|FFFF|10| 42|-3|12.5|255");
}

#[test]
fn format_family_common_patterns_and_unsupported() {
    let source = concat!(
        "Function F1() As String\n",
        "    F1 = Format(1234.5, \"#,##0.00\") & \"|\" & Format(0.5, \"0%\") & \"|\" & Format(255, \"000\")\n",
        "End Function\n",
        "Function F2() As String\n",
        "    F2 = FormatNumber(1234.567, 2) & \"|\" & FormatPercent(0.125, 1) & \"|\" & FormatCurrency(12.5, 2)\n",
        "End Function\n",
        "Function F3() As String\n",
        "    F3 = Format(DateSerial(2020, 1, 2), \"yyyy-mm-dd\") & \"|\" & FormatDateTime(DateSerial(2020, 1, 2), 2)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F1", &[])), "1,234.50|50%|255");
    assert_eq!(text(&run(source, "F2", &[])), "1,234.57|12.5%|$12.50");
    assert_eq!(text(&run(source, "F3", &[])), "2020-01-02|1/2/2020");
    assert_eq!(
        text(&run(
            "Function F() As String\nF = Format(1, \"??\")\nEnd Function\n",
            "F",
            &[]
        )),
        " 1"
    );
    let error = run_err(
        "Function Bad() As String\n    Bad = Format(1, \"[DBNum1]0\")\nEnd Function\n",
        "Bad",
        &[],
    );
    assert_eq!(error.code(), "vba.runtime.unsupported_format");
}

#[test]
fn math_functions_and_domain_errors() {
    let source = concat!(
        "Function M() As String\n",
        "    M = CStr(Abs(-3)) & \"|\" & CStr(Int(-1.2)) & \"|\" & CStr(Fix(-1.2)) & \"|\" & CStr(Sgn(-7)) & \"|\" & CStr(Round(1.235, 2)) & \"|\" & CStr(Round(2.675, 2))\n",
        "End Function\n",
        "Function Trig() As Double\n",
        "    Trig = Sqr(16) + Exp(0) + Log(1) + Sin(0) + Cos(0) + Tan(0) + Atan(0)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "M", &[])), "3|-2|-1|-1|1.24|2.68");
    // Round banker's at binary representation: 2.675 -> check deterministic
    // via explicit 2.5/3.5 cases in other test; Trig = 4+1+0+0+1+0+0 = 6.
    assert_close(&run(source, "Trig", &[]), 6.0);
    let error = run_err(
        "Function F() As Double\n    F = Sqr(-1)\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.vba_number(), Some(5));
    let error = run_err(
        "Function F() As Double\n    F = Log(0)\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.vba_number(), Some(5));
}

#[test]
fn financial_functions_values() {
    let source = concat!(
        "Function FVTest() As Double\n",
        "    FVTest = FV(0.06 / 12, 10, -200, -500, 1)\n",
        "End Function\n",
        "Function PMTTest() As Double\n",
        "    PMTTest = Pmt(0.08 / 12, 10, 10000)\n",
        "End Function\n",
        "Function PVTest() As Double\n",
        "    PVTest = PV(0.08 / 12, 240, 500)\n",
        "End Function\n",
        "Function NPerTest() As Double\n",
        "    NPerTest = NPer(0.12 / 12, -100, -1000, 10000)\n",
        "End Function\n",
        "Function NPVTest() As Double\n",
        "    NPVTest = NPV(0.1, -10000, 3000, 4200, 6800)\n",
        "End Function\n",
        "Function IRRTest() As Double\n",
        "    IRRTest = IRR(Array(-70000, 12000, 15000, 18000, 21000, 26000))\n",
        "End Function\n",
        "Function MIRRTest() As Double\n",
        "    MIRRTest = MIRR(Array(-120000, 39000, 30000, 21000, 37000, 46000), 0.1, 0.12)\n",
        "End Function\n",
        "Function RateTest() As Double\n",
        "    RateTest = Rate(48, -200, 8000)\n",
        "End Function\n",
        "Function SLNTest() As Double\n",
        "    SLNTest = SLN(30000, 7500, 10)\n",
        "End Function\n",
        "Function SYDTest() As Double\n",
        "    SYDTest = SYD(30000, 7500, 10, 1)\n",
        "End Function\n",
        "Function DDBTest() As Double\n",
        "    DDBTest = DDB(2400, 300, 10, 1, 2)\n",
        "End Function\n",
        "Function IPmtTest() As Double\n",
        "    IPmtTest = IPmt(0.1 / 12, 1, 36, 8000)\n",
        "End Function\n",
        "Function PPmtTest() As Double\n",
        "    PPmtTest = PPmt(0.1 / 12, 1, 36, 8000)\n",
        "End Function\n",
    );
    assert_close(&run(source, "FVTest", &[]), 2581.403374060136);
    assert_close(&run(source, "PMTTest", &[]), -1037.03208935916);
    assert_close(&run(source, "PVTest", &[]), -59777.1458511875);
    assert_close(&run(source, "NPerTest", &[]), 60.0821228537617);
    assert_close(&run(source, "NPVTest", &[]), 1188.44341233522);
    assert_close(&run(source, "IRRTest", &[]), 0.0866309480365316);
    assert_close(&run(source, "MIRRTest", &[]), 0.126094130365907);
    assert_close(&run(source, "RateTest", &[]), 0.0077014724882018);
    assert_close(&run(source, "SLNTest", &[]), 2250.0);
    assert_close(&run(source, "SYDTest", &[]), 4090.90909090909);
    assert_close(&run(source, "DDBTest", &[]), 480.0);
    assert_close(&run(source, "IPmtTest", &[]), -66.6666666666667);
    assert_close(&run(source, "PPmtTest", &[]), -191.47083088403394);

    let error = run_err(
        "Function F() As Double\n    F = IRR(Array(1, 2, 3))\nEnd Function\n",
        "F",
        &[],
    );
    assert_eq!(error.vba_number(), Some(5));
}

#[test]
fn date_time_functions_and_injected_clock() {
    let source = concat!(
        "Function D() As String\n",
        "    D = CStr(CDbl(DateSerial(2020, 13, 1))) & \"|\" & CStr(CDbl(DateSerial(2020, 1, 0))) & \"|\" & CStr(Day(DateSerial(2020, 1, 31))) & \"|\" & CStr(Month(DateSerial(2020, 12, 1))) & \"|\" & CStr(Year(DateSerial(2021, 1, 1)))\n",
        "End Function\n",
        "Function AddDiff() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 1, 31)\n",
        "    AddDiff = CStr(CDbl(DateAdd(\"m\", 1, d))) & \"|\" & CStr(CDbl(DateAdd(\"d\", 10, d))) & \"|\" & CStr(DateDiff(\"d\", d, DateAdd(\"d\", 10, d))) & \"|\" & CStr(DateDiff(\"m\", DateSerial(2020, 1, 31), DateSerial(2020, 2, 1)))\n",
        "End Function\n",
        "Function Parts() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 3, 1) + TimeSerial(13, 30, 15)\n",
        "    Parts = CStr(DatePart(\"q\", d)) & \"|\" & CStr(DatePart(\"w\", DateSerial(2020, 1, 5))) & \"|\" & CStr(Weekday(DateSerial(2020, 1, 5))) & \"|\" & MonthName(2) & \"|\" & WeekdayName(1) & \"|\" & Format(d, \"yyyy-mm-dd hh:nn:ss\")\n",
        "End Function\n",
        "Function Parse() As String\n",
        "    Parse = CStr(CDbl(DateValue(\"2020-01-02\"))) & \"|\" & CStr(CDbl(CDate(\"1/2/2020 3:45 PM\"))) & \"|\" & CStr(CDbl(TimeValue(\"15:45\")))\n",
        "End Function\n",
        "Function Clock() As String\n",
        "    Clock = CStr(Date) & \"|\" & CStr(Time) & \"|\" & CStr(Now) & \"|\" & CStr(Timer)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "D", &[])), "44197|43830|31|12|2021");
    assert_eq!(text(&run(source, "AddDiff", &[])), "43890|43871|10|1");
    assert_eq!(
        text(&run(source, "Parts", &[])),
        "1|1|1|February|Sunday|2020-03-01 13:30:15"
    );
    assert_eq!(
        text(&run(source, "Parse", &[])),
        "43832|43832.65625|0.65625"
    );
    let host = CaptureHost::new();
    let result = run_host(source, "Clock", &[], Box::new(host));
    assert_eq!(text(&result), "1/01/2020|12:00:00|1/01/2020 12:00:00|43200");
    let error = run_host_err(
        "Function F() As Date\n    F = Now\nEnd Function\n",
        "F",
        &[],
        Box::new(FixedHost::without_clock()),
    );
    assert_eq!(error.code(), "vba.capability.clock_unavailable");
}

#[test]
fn misc_iif_choose_switch_partition_colors() {
    let source = concat!(
        "Function inc(ByRef x As Long) As Long\n",
        "    x = x + 1\n",
        "    inc = x\n",
        "End Function\n",
        "Function IIfTest() As Long\n",
        "    Dim calls As Long\n",
        "    calls = 0\n",
        "    Dim r As Variant\n",
        "    r = IIf(True, inc(calls), inc(calls))\n",
        "    IIfTest = calls\n",
        "End Function\n",
        "Function ChooseSwitch() As String\n",
        "    ChooseSwitch = CStr(Choose(2, \"a\", \"b\", \"c\")) & \"|\" & CStr(IsNull(Choose(9, \"a\"))) & \"|\" & CStr(Switch(False, \"x\", True, \"y\")) & \"|\" & CStr(IsNull(Switch(False, 1)))\n",
        "End Function\n",
        "Function Misc() As String\n",
        "    Misc = Partition(20, 0, 100, 10) & \"|\" & CStr(RGB(1, 2, 3)) & \"|\" & CStr(QBColor(9)) & \"|\" & Partition(200, 0, 100, 10)\n",
        "End Function\n",
    );
    // VBA IIf is eager: both branches evaluate, so calls == 2.
    assert_eq!(run(source, "IIfTest", &[]), Value::Long(2));
    assert_eq!(text(&run(source, "ChooseSwitch", &[])), "b|True|y|True");
    assert_eq!(text(&run(source, "Misc", &[])), " 20: 29|197121|255|");
}

#[test]
fn rng_deterministic_seed_repeat_and_negative() {
    let source = concat!(
        "Function Seq() As String\n",
        "    Randomize 42\n",
        "    Dim a As Single, b As Single, c As Single, d As Single\n",
        "    a = Rnd()\n",
        "    b = Rnd()\n",
        "    c = Rnd(0)\n",
        "    d = Rnd(-7)\n",
        "    Seq = CStr(a) & \"|\" & CStr(b) & \"|\" & CStr(c) & \"|\" & CStr(d)\n",
        "End Function\n",
        "Function DefaultSeed() As Single\n",
        "    Randomize\n",
        "    DefaultSeed = Rnd\n",
        "End Function\n",
    );
    let first = text(&run(source, "Seq", &[])).to_string();
    let second = text(&run(source, "Seq", &[])).to_string();
    assert_eq!(first, second);
    let parts: Vec<&str> = first.split('|').collect();
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[1], parts[2], "Rnd(0) repeats last value");
    let value: f32 = parts[0].parse().expect("float");
    assert!((0.0..1.0).contains(&value));
    let default_a = num(&run(source, "DefaultSeed", &[]));
    assert!((0.0..1.0).contains(&default_a));
}

#[test]
fn collection_operations() {
    let source = concat!(
        "Function Coll() As String\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add \"one\", \"k1\"\n",
        "    c.Add \"two\"\n",
        "    c.Add \"three\", , 1\n",
        "    Dim s As String, v As Variant\n",
        "    s = CStr(c.Count) & \":\" & CStr(c.Item(1)) & \":\" & CStr(c.Item(\"k1\")) & \":\" & CStr(c(\"k1\")) & \":\" & CStr(TypeName(c))\n",
        "    For Each v In c\n",
        "        s = s & v\n",
        "    Next v\n",
        "    c.Remove 2\n",
        "    Coll = s & \":\" & CStr(c.Count)\n",
        "End Function\n",
        "Function DupKey() As Long\n",
        "    Dim c As Collection\n",
        "    Set c = New Collection\n",
        "    c.Add 1, \"a\"\n",
        "    On Error Resume Next\n",
        "    c.Add 2, \"a\"\n",
        "    DupKey = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "Coll", &[])),
        "3:three:one:one:Collectionthreeonetwo:2"
    );
    assert_eq!(run(source, "DupKey", &[]), Value::Long(457));
}

#[test]
fn msgbox_inputbox_environ_capability_bridge() {
    let source = concat!(
        "Function Ask() As String\n",
        "    Dim name As Variant\n",
        "    name = InputBox(\"Name?\", \"Title\", \"default\")\n",
        "    Ask = CStr(name) & \"|\" & CStr(MsgBox(\"Hello\", 0, \"T\")) & \"|\" & Environ(\"HOME\")\n",
        "End Function\n",
    );
    let mut host = CaptureHost::new();
    host.env.insert("HOME".to_string(), "/sandbox".to_string());
    let messages = Rc::clone(&host.messages);
    host.inputs.borrow_mut().push("Alice".to_string());
    let result = run_host(source, "Ask", &[], Box::new(host));
    assert_eq!(text(&result), "Alice|1|/sandbox");
    let captured = messages.borrow();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].prompt, "Hello");
    assert_eq!(captured[0].title, "T");

    let error = run_host_err(
        "Function F() As Long\n    F = MsgBox(\"hi\")\nEnd Function\n",
        "F",
        &[],
        Box::new(FixedHost::without_clock()),
    );
    assert_eq!(error.code(), "vba.capability.message_unavailable");

    let error = run_host_err(
        "Function F() As String\n    F = InputBox(\"Q?\")\nEnd Function\n",
        "F",
        &[],
        Box::new(FixedHost::without_clock()),
    );
    assert_eq!(error.code(), "vba.capability.input_unavailable");

    let error = run_host_err(
        "Function F() As String\n    F = Environ(\"PATH\")\nEnd Function\n",
        "F",
        &[],
        Box::new(FixedHost::without_clock()),
    );
    assert_eq!(error.code(), "vba.capability.environment_unavailable");
}

#[test]
fn host_placeholder_and_generic_unsupported_members_never_panic() {
    let sources = [
        "Function F() As Long\n    F = ActiveSheet.Cells(1, 1).Value\nEnd Function\n",
        "Function F() As Long\n    F = ThisWorkbook.Worksheets(1).Range(\"A1\")\nEnd Function\n",
        "Sub F()\n    Debug.Print \"x\"\nEnd Sub\n",
    ];
    for source in sources {
        let program = program(source);
        let mut interpreter = Interpreter::new(program);
        let result = interpreter.run("F", &[]);
        assert!(
            result.is_err(),
            "source should fail deterministically: {source}"
        );
        let error = result.expect_err("err");
        assert!(
            error.code().starts_with("vba.runtime.") || error.code().starts_with("vba.sandbox."),
            "unexpected code {}",
            error.code()
        );
    }
}

#[test]
fn pseudo_fuzz_random_sources_and_expressions_never_panic() {
    let alphabet: Vec<char> = "abcXYZ0123_ \t\r\n'\"#&%$@()[]{}<>:=,.;!+\\^/*?日本語"
        .chars()
        .collect();
    let mut state = 0x1234_5678_9ABC_DEF0u64;
    for iteration in 0..250 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let length = (iteration * 29) % 200;
        let mut source = String::new();
        for _ in 0..length {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            source.push(alphabet[(state as usize) % alphabet.len()]);
        }
        let _ = parse_module(&source);
        if let Ok(program) = Program::from_source(&source) {
            let mut interpreter = Interpreter::with_limits(
                program,
                ExecutionLimits {
                    max_steps: 2_000,
                    max_call_depth: 16,
                    max_array_cells: 1_000,
                    max_string_bytes: 1_000,
                    max_collection_items: 100,
                    max_objects: 100,
                },
            );
            for name in ["Main", "F", "Test"] {
                let _ = interpreter.run(name, &[]);
            }
        }
    }
}

#[test]
fn parses_options_errors_and_as_new_type_ref() {
    let module = parse_module(
        "Option Explicit\nFunction F() As Long\n    Dim c As New Class1\n    F = 1\nEnd Function\n",
    )
    .expect("parses As New");
    let proc = module.procedures().next().expect("proc");
    let teburu_vba::StmtKind::Dim { decls, .. } = &proc.body[0].kind else {
        panic!("dim expected");
    };
    let type_ref = decls[0].type_name.as_ref().expect("type");
    assert_eq!(type_ref.name, "Class1");
    assert!(type_ref.is_new);

    let error = parse_module("Option Base 2\n").expect_err("bad base");
    assert_eq!(error.code(), "vba.parse.invalid_option");
    let error =
        parse_module("Function F()\nIf True Then\nEnd Function\n").expect_err("missing end if");
    assert!(matches!(
        error.code(),
        "vba.parse.missing_end" | "vba.parse.invalid_statement"
    ));
    let error = parse_module("Sub S()\nEnd With\nEnd Sub\n").expect_err("unexpected end with");
    assert_eq!(error.code(), "vba.parse.invalid_statement");
    let error = parse_module("#If 1 Then\nSub S()\nEnd Sub\n").expect_err("unterminated if");
    assert_eq!(error.code(), "vba.parse.missing_end");
    let error = parse_module("#Bogus X\n").expect_err("unsupported directive");
    assert_eq!(error.code(), "vba.parse.unsupported_construct");
    let error = parse_module("Sub S()\n    x = &HZZ\nEnd Sub\n").expect_err("invalid number");
    assert_eq!(error.code(), "vba.lex.invalid_number");
}

#[test]
fn typeof_is_and_object_identity() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Function F() As String\n",
                "    Dim o As Class1, n As Object\n",
                "    Set o = New Class1\n",
                "    Dim a As String\n",
                "    a = CStr(TypeOf o Is Class1) & \":\" & CStr(TypeOf o Is Object) & \":\" & CStr(TypeOf n Is Nothing) & \":\" & CStr(o Is Nothing) & \":\" & CStr(o IsNot n) & \":\" & CStr(n Is Nothing)\n",
                "    F = a\n",
                "End Function\n",
                "Function G() As String\n",
                "    Dim c As Collection\n",
                "    Set c = New Collection\n",
                "    G = CStr(TypeOf c Is Collection) & \":\" & CStr(TypeOf c Is Object)\n",
                "End Function\n",
            ),
        ))
        .with_module(FixtureModule::class("Class1", "Public Value As Long\n"))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("project");
    let program = Program::from_project(&project, &ParserLimits::default()).expect("program");
    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        text(&interpreter.run("F", &[]).expect("F")),
        "True:True:True:False:True:True"
    );
    assert_eq!(text(&interpreter.run("G", &[]).expect("G")), "True:True");
}

#[test]
fn short_circuit_andalso_orelse_vs_eager_and_or() {
    let source = concat!(
        "Function Bump(ByRef counter As Long, ByVal result As Boolean) As Boolean\n",
        "    counter = counter + 1\n",
        "    Bump = result\n",
        "End Function\n",
        "Function ShortCircuit() As String\n",
        "    Dim calls As Long\n",
        "    Dim a As Boolean, b As Boolean\n",
        "    a = False AndAlso Bump(calls, True)\n",
        "    b = True OrElse Bump(calls, False)\n",
        "    ShortCircuit = CStr(a) & \":\" & CStr(b) & \":\" & CStr(calls)\n",
        "End Function\n",
        "Function Eager() As String\n",
        "    Dim calls As Long\n",
        "    Dim a As Boolean, b As Boolean\n",
        "    a = False And Bump(calls, True)\n",
        "    b = True Or Bump(calls, False)\n",
        "    Eager = CStr(a) & \":\" & CStr(b) & \":\" & CStr(calls)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "ShortCircuit", &[])), "False:True:0");
    assert_eq!(text(&run(source, "Eager", &[])), "False:True:2");
}

#[test]
fn null_empty_and_three_valued_logic() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim r As Variant\n",
        "    r = Null + 1\n",
        "    Dim a As String\n",
        "    a = TypeName(r) & \":\" & CStr(IsNull(r)) & \":\" & CStr(IsNull(Null = 1)) & \":\" & CStr(Null And False) & \":\" & CStr(IsNull(Null And True)) & \":\" & CStr(Null Or True)\n",
        "    a = a & \":\" & (\"a\" & Null) & \":\" & CStr(Empty = 0) & \":\" & CStr(Empty = \"\") & \":\" & CStr(Empty = False)\n",
        "    F = a\n",
        "End Function\n",
        "Function NullIf() As Long\n",
        "    On Error Resume Next\n",
        "    If Null Then\n",
        "        NullIf = 0\n",
        "    End If\n",
        "    NullIf = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "Null:True:True:False:True:True:a:True:True:True"
    );
    assert_eq!(run(source, "NullIf", &[]), Value::Long(94));
}

#[test]
fn numeric_types_longlong_currency_single_decimal_and_bitwise() {
    let source = concat!(
        "Function Types() As String\n",
        "    Dim big As LongLong, ptr As LongPtr\n",
        "    big = CLngLng(\"3000000000\")\n",
        "    ptr = CLngPtr(5)\n",
        "    Dim s As Single, c As Currency, d As Decimal\n",
        "    s = CSng(1.5)\n",
        "    c = CCur(10.005)\n",
        "    d = CDec(\"123.4500\")\n",
        "    Types = TypeName(big) & \":\" & CStr(big) & \":\" & TypeName(ptr) & \":\" & CStr(ptr) & \":\" & TypeName(s) & \":\" & TypeName(c) & \":\" & CStr(c) & \":\" & CStr(d) & \":\" & CStr(VarType(d))\n",
        "End Function\n",
        "Function Bits() As String\n",
        "    Bits = CStr(5 And 3) & \":\" & CStr(5 Or 3) & \":\" & CStr(5 Xor 3) & \":\" & CStr(5 Eqv 3) & \":\" & CStr(5 Imp 3) & \":\" & CStr(Not 0) & \":\" & CStr(Not True) & \":\" & CStr(Not 1 = 2)\n",
        "End Function\n",
        "Function HexNeg() As String\n",
        "    HexNeg = Hex(-1&) & \":\" & Hex(-2^31)\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "Types", &[])),
        "LongLong:3000000000:LongPtr:5:Single:Currency:10.005:123.45:14"
    );
    assert_eq!(text(&run(source, "Bits", &[])), "1:7:6:-7:-5:-1:False:True");
    assert_eq!(text(&run(source, "HexNeg", &[])), "FFFFFFFF:80000000");
}

#[test]
fn array_edges_erase_typed_elements_and_errors() {
    let source = concat!(
        "Function EmptyArray() As String\n",
        "    Dim a As Variant\n",
        "    a = Array()\n",
        "    EmptyArray = CStr(LBound(a)) & \":\" & CStr(UBound(a))\n",
        "End Function\n",
        "Function DefaultBase() As String\n",
        "    Dim a(2) As Long\n",
        "    DefaultBase = CStr(LBound(a)) & \":\" & CStr(UBound(a))\n",
        "End Function\n",
        "Function EraseTest() As String\n",
        "    Dim a(1 To 2) As Long\n",
        "    a(1) = 7: a(2) = 8\n",
        "    Erase a\n",
        "    Dim b() As Long\n",
        "    ReDim b(1 To 2)\n",
        "    b(1) = 3\n",
        "    Erase b\n",
        "    On Error Resume Next\n",
        "    Dim ub As Long\n",
        "    ub = UBound(b)\n",
        "    EraseTest = CStr(a(1)) & \":\" & CStr(a(2)) & \":\" & CStr(Err.Number)\n",
        "End Function\n",
        "Function TypedAndErrors() As String\n",
        "    Dim a(1 To 2) As Long\n",
        "    a(1) = 2.6\n",
        "    On Error Resume Next\n",
        "    a(3) = 1\n",
        "    Dim e1 As Long\n",
        "    e1 = Err.Number\n",
        "    Err.Clear\n",
        "    Dim m(1 To 2, 1 To 2) As Long\n",
        "    Dim e2 As Long\n",
        "    e2 = 0\n",
        "    On Error Resume Next\n",
        "    Dim x As Variant\n",
        "    x = m(1)\n",
        "    e2 = Err.Number\n",
        "    TypedAndErrors = CStr(a(1)) & \":\" & CStr(e1) & \":\" & CStr(e2)\n",
        "End Function\n",
        "Function FixedReDim() As Long\n",
        "    Dim a(1 To 2) As Long\n",
        "    On Error Resume Next\n",
        "    ReDim Preserve a(1 To 3)\n",
        "    FixedReDim = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "EmptyArray", &[])), "0:-1");
    assert_eq!(text(&run(source, "DefaultBase", &[])), "0:2");
    assert_eq!(text(&run(source, "EraseTest", &[])), "0:0:9");
    assert_eq!(text(&run(source, "TypedAndErrors", &[])), "3:9:9");
    assert_eq!(run(source, "FixedReDim", &[]), Value::Long(10));
}

#[test]
fn option_compare_affects_replace_split_filter_and_instrrev() {
    let source = concat!(
        "Option Compare Text\n",
        "Function F() As String\n",
        "    F = Replace(\"aXbXc\", \"x\", \"-\") & \"|\" & Join(Split(\"aXbXc\", \"x\"), \",\") & \"|\" & Join(Filter(Split(\"Apple,banana,APRICOT\", \",\"), \"ap\"), \";\") & \"|\" & CStr(InStrRev(\"Banana\", \"NA\")) & \"|\" & CStr(InStr(1, \"abc\", \"B\", 0))\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "a-b-c|a,b,c|Apple;APRICOT|5|0"
    );
}

#[test]
fn byte_string_variants_ascii() {
    let source = concat!(
        "Function F() As String\n",
        "    F = CStr(Len(\"héllo\")) & \":\" & CStr(LenB(\"héllo\")) & \":\" & LeftB(\"abcdef\", 3) & \":\" & RightB(\"abcdef\", 2) & \":\" & MidB(\"abcdef\", 2, 3) & \":\" & CStr(InStrB(\"banana\", \"na\")) & \":\" & CStr(AscB(\"A\")) & \":\" & ChrB(66) & \":\" & AscW(\"€\") & \":\" & ChrW(8364)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "5:6:abc:ef:bcd:3:65:B:8364:€");
}

#[test]
fn format_more_patterns_and_datetime_formats() {
    let source = concat!(
        "Function F() As String\n",
        "    F = Format(1234.5, \"$#,##0.00\") & \"|\" & Format(-12, \"0;(0)\") & \"|\" & Format(0.5, \"#.##\") & \"|\" & Format(12.3, \"0.0%\")\n",
        "End Function\n",
        "Function D() As String\n",
        "    Dim dt As Date\n",
        "    dt = DateSerial(2020, 3, 5) + TimeSerial(14, 5, 6)\n",
        "    D = Format(dt, \"dddd, mmmm d, yyyy\") & \"|\" & Format(dt, \"m/d/yy h:mm AM/PM\") & \"|\" & FormatDateTime(dt, 1) & \"|\" & FormatDateTime(dt, 4)\n",
        "End Function\n",
        "Function N() As String\n",
        "    N = FormatNumber(1234.5, 1) & \"|\" & FormatNumber(-1234.5, 2, 0, -1, 0) & \"|\" & FormatPercent(-0.25, 0) & \"|\" & FormatCurrency(-1234.5, 2, 0, -1, -1)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "$1,234.50|(12)|.5|1230.0%");
    assert_eq!(
        text(&run(source, "D", &[])),
        "Thursday, March 5, 2020|3/5/20 2:05 PM|Thursday, March 5, 2020|14:05"
    );
    assert_eq!(
        text(&run(source, "N", &[])),
        "1,234.5|(1234.50)|-25%|($1,234.50)"
    );
}

#[test]
fn date_time_extended_intervals_and_errors() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim d1 As Date, d2 As Date\n",
        "    d1 = DateSerial(2019, 12, 31) + TimeSerial(23, 0, 0)\n",
        "    d2 = DateSerial(2020, 1, 1) + TimeSerial(1, 30, 0)\n",
        "    F = CStr(DateDiff(\"yyyy\", d1, d2)) & \":\" & CStr(DateDiff(\"q\", DateSerial(2020, 3, 31), DateSerial(2020, 4, 1))) & \":\" & CStr(DateDiff(\"m\", d1, d2)) & \":\" & CStr(DateDiff(\"h\", d1, d2)) & \":\" & CStr(DateDiff(\"n\", d1, d2)) & \":\" & CStr(DateDiff(\"s\", d1, d2))\n",
        "End Function\n",
        "Function P() As String\n",
        "    Dim d As Date\n",
        "    d = DateSerial(2020, 1, 1)\n",
        "    P = CStr(DatePart(\"y\", DateSerial(2020, 3, 1))) & \":\" & CStr(DatePart(\"ww\", d)) & \":\" & MonthName(1, True) & \":\" & WeekdayName(2, True) & \":\" & WeekdayName(1, False, 2) & \":\" & CStr(Weekday(d, 2))\n",
        "End Function\n",
        "Function T() As String\n",
        "    T = CStr(CDbl(TimeSerial(25, 0, 0))) & \":\" & CStr(CDbl(TimeSerial(12, 90, 0)))\n",
        "End Function\n",
        "Function ErrRange() As Long\n",
        "    On Error Resume Next\n",
        "    Dim d As Date\n",
        "    d = DateAdd(\"m\", 1, DateSerial(9999, 12, 1))\n",
        "    ErrRange = Err.Number\n",
        "End Function\n",
        "Function ErrValue() As Long\n",
        "    On Error Resume Next\n",
        "    Dim d As Date\n",
        "    d = DateValue(\"not a date\")\n",
        "    ErrValue = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "1:1:1:2:150:9000");
    assert_eq!(text(&run(source, "P", &[])), "61:1:Jan:Mon:Monday:3");
    assert_eq!(text(&run(source, "T", &[])), "0.041666666666666664:0.5625");
    assert_eq!(run(source, "ErrRange", &[]), Value::Long(5));
    assert_eq!(run(source, "ErrValue", &[]), Value::Long(13));
}

#[test]
fn financial_zero_rate_and_failure_diagnostics() {
    let source = concat!(
        "Function Zero() As String\n",
        "    Zero = CStr(FV(0, 10, -100, -500)) & \":\" & CStr(PV(0, 10, -100, -500)) & \":\" & CStr(Pmt(0, 10, 1000)) & \":\" & CStr(NPer(0, -100, 1000))\n",
        "End Function\n",
        "Function FailDDB() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = DDB(2400, 300, 10, 11)\n",
        "    FailDDB = Err.Number\n",
        "End Function\n",
        "Function FailSLN() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = SLN(100, 10, 0)\n",
        "    FailSLN = Err.Number\n",
        "End Function\n",
        "Function FailSYD() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = SYD(100, 10, 5, 6)\n",
        "    FailSYD = Err.Number\n",
        "End Function\n",
        "Function FailNPV() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = NPV(-1, 1, 2)\n",
        "    FailNPV = Err.Number\n",
        "End Function\n",
        "Function FailNPer() As Long\n",
        "    On Error Resume Next\n",
        "    Dim x As Double\n",
        "    x = NPer(0, 0, 1000)\n",
        "    FailNPer = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "Zero", &[])), "1500:1500:-100:10");
    assert_eq!(run(source, "FailDDB", &[]), Value::Long(5));
    assert_eq!(run(source, "FailSLN", &[]), Value::Long(11));
    assert_eq!(run(source, "FailSYD", &[]), Value::Long(5));
    assert_eq!(run(source, "FailNPV", &[]), Value::Long(11));
    assert_eq!(run(source, "FailNPer", &[]), Value::Long(5));
}

#[test]
fn host_pending_request_and_seed_source() {
    struct PendingHost {
        seed: u64,
    }
    impl HostServices for PendingHost {
        fn now_serial(&mut self) -> Option<f64> {
            None
        }
        fn random_seed(&mut self) -> Option<u64> {
            Some(self.seed)
        }
        fn request_input(&mut self, request: &VbaInputRequest) -> HostReply<String> {
            HostReply::Pending(teburu_vba::PendingRequest::new(
                "req-1",
                teburu_vba::RequestKind::Input,
                request.prompt.clone(),
                "test",
            ))
        }
        fn emit_message(&mut self, _message: &VbaMessage) -> bool {
            false
        }
    }
    let program_a = program("Function F() As Single\n    Randomize\n    F = Rnd\nEnd Function\n");
    let mut interp_a = Interpreter::with_host(
        program_a,
        ExecutionLimits::default(),
        Box::new(PendingHost { seed: 99 }),
    );
    let a = interp_a.run("F", &[]).expect("seed");
    let program_b = program("Function F() As Single\n    Randomize\n    F = Rnd\nEnd Function\n");
    let mut interp_b = Interpreter::with_host(
        program_b,
        ExecutionLimits::default(),
        Box::new(PendingHost { seed: 99 }),
    );
    let b = interp_b.run("F", &[]).expect("seed");
    assert_eq!(a, b);

    let program_c =
        program("Function F() As String\n    F = InputBox(\"Question\")\nEnd Function\n");
    let mut interp_c = Interpreter::with_host(
        program_c,
        ExecutionLimits::default(),
        Box::new(PendingHost { seed: 1 }),
    );
    let error = interp_c.run("F", &[]).expect_err("pending");
    assert_eq!(error.code(), "vba.runtime.suspended");
    assert!(matches!(error, RuntimeError::Suspended(_)));
}

#[test]
fn error_propagation_resume_retry_and_handler_error() {
    let source = concat!(
        "Function PlainResume() As Long\n",
        "    Dim d As Long, x As Long\n",
        "    On Error GoTo Handler\n",
        "    d = 0\n",
        "    x = 10 \\ d\n",
        "    PlainResume = x\n",
        "    Exit Function\n",
        "Handler:\n",
        "    d = 2\n",
        "    Resume\n",
        "End Function\n",
        "Function HandlerFails() As Long\n",
        "    On Error Resume Next\n",
        "    HandlerFails = 0\n",
        "    On Error GoTo BadHandler\n",
        "    Err.Raise 5\n",
        "    Exit Function\n",
        "BadHandler:\n",
        "    Err.Raise 13\n",
        "    Resume Next\n",
        "End Function\n",
        "Function CallerCatchesHandlerFailure() As Long\n",
        "    On Error Resume Next\n",
        "    CallerCatchesHandlerFailure = HandlerFails()\n",
        "    CallerCatchesHandlerFailure = Err.Number\n",
        "End Function\n",
        "Function DisableHandler() As String\n",
        "    On Error Resume Next\n",
        "    Dim x As Long\n",
        "    x = 1 / 0\n",
        "    Dim first As Long\n",
        "    first = Err.Number\n",
        "    On Error GoTo 0\n",
        "    Err.Clear\n",
        "    Dim second As Long\n",
        "    second = Err.Number\n",
        "    DisableHandler = CStr(first) & \":\" & CStr(second)\n",
        "End Function\n",
    );
    assert_eq!(run(source, "PlainResume", &[]), Value::Long(5));
    assert_eq!(
        run(source, "CallerCatchesHandlerFailure", &[]),
        Value::Long(13)
    );
    assert_eq!(text(&run(source, "DisableHandler", &[])), "11:0");
}

#[test]
fn class_default_property_and_property_set() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Function Test() As String\n",
                "    Dim c As Class1\n",
                "    Set c = New Class1\n",
                "    Dim r As Class2\n",
                "    Set r = New Class2\n",
                "    r.Code = 7\n",
                "    Set c.Ref = r\n",
                "    c.Item(2) = 50\n",
                "    c(1) = 11\n",
                "    Test = CStr(c(2)) & \":\" & CStr(c.Ref.Code) & \":\" & CStr(c.Value)\n",
                "End Function\n",
            ),
        ))
        .with_module(FixtureModule::class(
            "Class1",
            concat!(
                "Private mRef As Object\n",
                "Private mItem(1 To 2) As Long\n",
                "Public Property Get Value() As Long\n",
                "    Value = mItem(1) + mItem(2)\n",
                "End Property\n",
                "Public Property Get Item(ByVal i As Long) As Long\n",
                "    Item = mItem(i)\n",
                "End Property\n",
                "Public Property Let Item(ByVal i As Long, ByVal v As Long)\n",
                "    mItem(i) = v\n",
                "End Property\n",
                "Public Property Set Ref(ByVal obj As Class2)\n",
                "    Set mRef = obj\n",
                "End Property\n",
                "Public Property Get Ref() As Class2\n",
                "    Set Ref = mRef\n",
                "End Property\n",
                "Public Default Property Get DefaultItem(ByVal i As Long) As Long\n",
                "    DefaultItem = mItem(i) * 2\n",
                "End Property\n",
                "Public Property Let DefaultItem(ByVal i As Long, ByVal v As Long)\n",
                "    mItem(i) = v\n",
                "End Property\n",
            ),
        ))
        .with_module(FixtureModule::class("Class2", "Public Code As Long\n"))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("project");
    let program = Program::from_project(&project, &ParserLimits::default()).expect("program");
    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        text(&interpreter.run("Test", &[]).expect("test")),
        "100:7:61"
    );
}

#[test]
fn with_nothing_and_private_member_errors() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Function NothingAccess() As Long\n",
                "    Dim o As Object\n",
                "    On Error Resume Next\n",
                "    Dim x As Long\n",
                "    x = o.Value\n",
                "    NothingAccess = Err.Number\n",
                "End Function\n",
                "Function WithNothing() As Long\n",
                "    Dim o As Class1\n",
                "    On Error Resume Next\n",
                "    With o\n",
                "        .Value = 1\n",
                "    End With\n",
                "    WithNothing = Err.Number\n",
                "End Function\n",
                "Function SetScalar() As Long\n",
                "    Dim o As Object\n",
                "    On Error Resume Next\n",
                "    Set o = 5\n",
                "    SetScalar = Err.Number\n",
                "End Function\n",
                "Function PrivateAccess() As Long\n",
                "    Dim o As Class1\n",
                "    Set o = New Class1\n",
                "    On Error Resume Next\n",
                "    o.Secret = 1\n",
                "    PrivateAccess = Err.Number\n",
                "End Function\n",
                "Function PrivateCall() As Long\n",
                "    Dim o As Class1\n",
                "    Set o = New Class1\n",
                "    On Error Resume Next\n",
                "    o.Hidden\n",
                "    PrivateCall = Err.Number\n",
                "End Function\n",
            ),
        ))
        .with_module(FixtureModule::class(
            "Class1",
            concat!(
                "Private mValue As Long\n",
                "Public Property Get Value() As Long\n",
                "    Value = mValue\n",
                "End Property\n",
                "Public Property Let Value(ByVal v As Long)\n",
                "    mValue = v\n",
                "End Property\n",
                "Private Secret As Long\n",
                "Private Sub Hidden()\n",
                "End Sub\n",
            ),
        ))
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("project");
    let program = Program::from_project(&project, &ParserLimits::default()).expect("program");
    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        interpreter.run("NothingAccess", &[]).expect("nothing"),
        Value::Long(91)
    );
    assert_eq!(
        interpreter.run("WithNothing", &[]).expect("with"),
        Value::Long(91)
    );
    assert_eq!(
        interpreter.run("SetScalar", &[]).expect("set"),
        Value::Long(424)
    );
    assert_eq!(
        interpreter.run("PrivateAccess", &[]).expect("private"),
        Value::Long(438)
    );
    assert_eq!(
        interpreter.run("PrivateCall", &[]).expect("private call"),
        Value::Long(438)
    );
}

#[test]
fn byref_array_element_and_udt_field_copy_out() {
    let source = concat!(
        "Public Type Box\n",
        "    Value As Long\n",
        "End Type\n",
        "Sub Inc(ByRef x As Long)\n",
        "    x = x + 1\n",
        "End Sub\n",
        "Sub Mutate(ByVal c As Object)\n",
        "    c.Code = 9\n",
        "End Sub\n",
        "Function F() As String\n",
        "    Dim a(1 To 2) As Long\n",
        "    a(1) = 10\n",
        "    Inc a(1)\n",
        "    Dim b As Box\n",
        "    b.Value = 20\n",
        "    Inc b.Value\n",
        "    F = CStr(a(1)) & \":\" & CStr(b.Value)\n",
        "End Function\n",
    );
    assert_eq!(text(&run(source, "F", &[])), "11:21");
}

#[test]
fn multi_module_globals_constants_visibility_and_errors() {
    let module1 = parse_module(concat!(
        "Public g As Long\n",
        "Public Const K As Long = 7\n",
        "Private secret As Long\n",
        "Public Function ReadK() As Long\n",
        "    ReadK = K\n",
        "End Function\n",
        "Private Function PrivateHelper() As Long\n",
        "    PrivateHelper = 1\n",
        "End Function\n",
    ))
    .expect("module1");
    let module2 = parse_module(concat!(
        "Option Explicit\n",
        "Function UseGlobals() As String\n",
        "    Module1.g = 5\n",
        "    g = g + 1\n",
        "    UseGlobals = CStr(g) & \":\" & CStr(Module1.K) & \":\" & CStr(Module1.ReadK())\n",
        "End Function\n",
        "Function CallsPrivate() As Long\n",
        "    On Error Resume Next\n",
        "    CallsPrivate = Module1.PrivateHelper()\n",
        "    CallsPrivate = Err.Number\n",
        "End Function\n",
    ))
    .expect("module2");
    let parsed = vec![
        teburu_vba::ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module: module1,
        },
        teburu_vba::ParsedModule {
            name: "Module2".to_string(),
            kind: ModuleKind::Standard,
            module: module2,
        },
    ];
    let program = Program::from_parsed(parsed);
    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        text(&interpreter.run("Module2.UseGlobals", &[]).expect("globals")),
        "6:7:7"
    );
    assert_eq!(
        interpreter
            .run("Module2.CallsPrivate", &[])
            .expect("private"),
        Value::Long(438)
    );
}

#[test]
fn error_statement_cverr_and_err_property_setters() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim a As String\n",
        "    On Error Resume Next\n",
        "    Error 5\n",
        "    a = CStr(Err.Number) & \":\" & Err.Description\n",
        "    Err.Clear\n",
        "    Err.Number = 53\n",
        "    Err.Description = \"custom\"\n",
        "    Err.Source = \"src\"\n",
        "    a = a & \"|\" & CStr(Err.Number) & \":\" & Err.Description & \":\" & Err.Source\n",
        "    Dim e As Variant\n",
        "    e = CVErr(2029)\n",
        "    a = a & \"|\" & CStr(IsError(e)) & \":\" & CStr(e = CVErr(2029)) & \":\" & CStr(CStr(e))\n",
        "    Err.Clear\n",
        "    Dim x As Long\n",
        "    x = CInt(e)\n",
        "    a = a & \"|\" & CStr(Err.Number)\n",
        "    F = a\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "5:Invalid procedure call or argument|53:custom:src|True:True:Error 2029|13"
    );
}

#[test]
fn interpreter_state_isolation_and_program_clone() {
    let source = concat!(
        "Public n As Long\n",
        "Function Tick() As Long\n",
        "    Static s As Long\n",
        "    s = s + 1\n",
        "    n = n + 1\n",
        "    Tick = s + n * 10\n",
        "End Function\n",
    );
    let prog = program(source);
    let mut first = Interpreter::new(prog.clone());
    let mut second = Interpreter::new(prog);
    assert_eq!(first.run("Tick", &[]).expect("a"), Value::Long(11));
    assert_eq!(first.run("Tick", &[]).expect("b"), Value::Long(22));
    assert_eq!(second.run("Tick", &[]).expect("c"), Value::Long(11));
}

#[test]
fn limits_objects_collections_and_direct_expression_errors() {
    let coll_source = "Function F() As Long\n    Dim c As Collection\n    Set c = New Collection\n    Dim i As Long\n    For i = 1 To 5\n        c.Add i\n    Next\n    F = c.Count\nEnd Function\n";
    let prog = program(coll_source);
    let limits = ExecutionLimits {
        max_collection_items: 3,
        ..ExecutionLimits::default()
    };
    let mut interp = Interpreter::with_limits(prog, limits);
    let error = interp.run("F", &[]).expect_err("collection limit");
    assert!(error.code().starts_with("vba.runtime."));

    let obj_source = "Function F() As Long\n    Dim i As Long, c As Collection\n    For i = 1 To 5\n        Set c = New Collection\n    Next\n    F = 1\nEnd Function\n";
    let prog = program(obj_source);
    let limits = ExecutionLimits {
        max_objects: 2,
        ..ExecutionLimits::default()
    };
    let mut interp = Interpreter::with_limits(prog, limits);
    let error = interp.run("F", &[]).expect_err("object limit");
    assert_eq!(error.code(), "vba.runtime.object_limit_exceeded");

    let limits = ExecutionLimits {
        max_steps: 0,
        ..ExecutionLimits::default()
    };
    assert!(limits.validate().is_err());
}

#[test]
fn declared_helpers_and_type_name_vartype_matrix() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim a As Boolean, b As Byte, c As Integer, d As Long, e As LongLong, p As LongPtr\n",
        "    Dim g As Single, h As Double, i As Currency, j As Date, k As String, l As Variant\n",
        "    Dim arr(1 To 2) As Long\n",
        "    F = TypeName(a) & \":\" & TypeName(b) & \":\" & TypeName(c) & \":\" & TypeName(d) & \":\" & TypeName(e) & \":\" & TypeName(p) & \":\" & TypeName(g) & \":\" & TypeName(h) & \":\" & TypeName(i) & \":\" & TypeName(j) & \":\" & TypeName(k) & \":\" & TypeName(arr)\n",
        "End Function\n",
        "Function VT() As String\n",
        "    Dim a As Boolean, b As Byte, c As Integer, d As Long, e As LongLong, f As Single, g As Double, h As Currency, i As Date, j As String, k As Variant\n",
        "    VT = CStr(VarType(a)) & \":\" & CStr(VarType(b)) & \":\" & CStr(VarType(c)) & \":\" & CStr(VarType(d)) & \":\" & CStr(VarType(e)) & \":\" & CStr(VarType(f)) & \":\" & CStr(VarType(g)) & \":\" & CStr(VarType(h)) & \":\" & CStr(VarType(i)) & \":\" & CStr(VarType(j)) & \":\" & CStr(VarType(k))\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "Boolean:Byte:Integer:Long:LongLong:LongPtr:Single:Double:Currency:Date:String:Long()"
    );
    assert_eq!(text(&run(source, "VT", &[])), "11:17:2:3:20:4:5:6:7:8:0");
}

#[test]
fn unsupported_constructs_raise_gated_and_candidate_denials() {
    let source = concat!(
        "Sub Main()\n",
        "    On Error Resume Next\n",
        "    Dim f As Long\n",
        "    f = FreeFile()\n",
        "    Dim d As String\n",
        "    d = Dir(\"*.*\")\n",
        "    MsgBox \"x\"\n",
        "End Sub\n",
    );
    let error = run_err(source, "Main", &[]);
    assert!(matches!(
        error.code(),
        "vba.capability.file_unavailable" | "vba.capability.message_unavailable"
    ));

    let error = run_err(
        "Private Declare PtrSafe Sub Sleep Lib \"kernel32\" (ByVal ms As Long)\nSub UseIt()\n    Sleep 10\nEnd Sub\n",
        "UseIt",
        &[],
    );
    assert_eq!(error.code(), "vba.sandbox.declare_blocked");

    let error = run_err(
        "Function F() As Long\n    F = 1\nEnd Function\n",
        "MissingProcedure",
        &[],
    );
    assert_eq!(error.vba_number(), Some(35));
}

#[test]
fn unicode_format_and_byte_string_offsets_are_safe() {
    let source = concat!(
        "Function F() As String\n",
        "    F = Format(DateSerial(2020, 1, 2), \"日本語 yyyy\") & \"|\" & Format(DateSerial(2020, 1, 2), \"年m月d日\") & \"|\" & Format(1.5, \"€0.00\") & \"|\" & CStr(InStrB(1, \"éx\", \"x\")) & \"|\" & CStr(InStrB(2, \"éx\", \"x\"))\n",
        "End Function\n",
        "Function G() As String\n",
        "    G = LeftB(\"éx\", 1)\n",
        "End Function\n",
    );
    assert_eq!(
        text(&run(source, "F", &[])),
        "日本語 2020|年1月2日|€1.50|3|3"
    );
    let _ = run(source, "G", &[]);
}

#[test]
fn end_stop_and_exit_function_control_flow() {
    let source = concat!(
        "Function Ends() As Long\n",
        "    Dim x As Long\n",
        "    x = 1\n",
        "    End\n",
        "    x = 2\n",
        "    Ends = x\n",
        "End Function\n",
        "Function Stops() As Long\n",
        "    Stop\n",
        "    Stops = 1\n",
        "End Function\n",
        "Function Exits() As Long\n",
        "    Exits = 5\n",
        "    Exit Function\n",
        "    Exits = 9\n",
        "End Function\n",
    );
    assert_eq!(run(source, "Ends", &[]), Value::Empty);
    assert_eq!(run(source, "Stops", &[]), Value::Empty);
    assert_eq!(run(source, "Exits", &[]), Value::Long(5));
}

#[test]
fn conditional_compilation_checks_precedence_comments_and_bounds() {
    for expression in [
        "True",
        "True Or True Xor False",
        "Not (True Or True Xor True)",
        "Not 2 = 3",
        "LABEL = \"O'Brien\"",
        "Not False And VBA7",
    ] {
        let source = format!(
            "#Const LABEL = \"O'Brien\" ' note\n#If {expression} Then ' test\nFunction F() As Long\nF = 42\nEnd Function\n#Else\ninvalid code\n#End If\n"
        );
        assert_eq!(run(&source, "F", &[]), Value::Long(42), "{expression}");
    }
    for expression in ["1/0", "1.2.3", "1 @", "\"unterminated"] {
        assert!(parse_module(&format!("#If {expression} Then\n#End If\n")).is_err());
    }
    let branches = "#If False Then\ninvalid\n#ElseIf True Then\nFunction F() As Long\nF = 7\nEnd Function\n#ElseIf 1/0 Then\ninvalid\n#Else\ninvalid\n#End If\n";
    assert_eq!(run(branches, "F", &[]), Value::Long(7));
    assert!(parse_module("#If False Then\n#Else\n#Else\n#End If\n").is_err());
    assert!(
        parse_module(&format!(
            "#If {}1{} Then\n#End If\n",
            "(".repeat(2000),
            ")".repeat(2000)
        ))
        .is_err()
    );
    assert!(parse_module(&format!("#If {}True Then\n#End If\n", "Not ".repeat(2000))).is_ok());
}

#[test]
fn negative_on_error_targets_never_disable_the_handler_silently() {
    for target in ["-0", "-2", "-label", "-1.5", "-1 + 2"] {
        assert!(parse_module(&format!("Sub S()\nOn Error GoTo {target}\nEnd Sub\n")).is_err());
    }
}

#[test]
fn default_type_statements_apply_to_declarations_parameters_and_results() {
    let source = r#"DefInt A-C, I
DefLng X-Z
DefBool F
Dim count
Function Increment(ByVal x)
    Increment = x + 1
End Function
Function Main() As String
    Dim a, flag, b As String, c&, zebra
    Main = TypeName(a) & "|" & TypeName(flag) & "|" & TypeName(b) & "|" & TypeName(c) & "|" & TypeName(zebra) & "|" & TypeName(count) & "|" & TypeName(Increment(3))
End Function
"#;
    assert_eq!(
        run(source, "Main", &[]),
        Value::String("Integer|Boolean|String|Long|Long|Integer|Integer".into())
    );
    for invalid in [
        "DefInt Z-A",
        "DefInt A-Z\nDefLng I",
        "DefBool AB",
        "DefInt 3",
        "DefInt A,",
    ] {
        assert!(parse_module(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn implicit_variables_use_module_defaults_and_respect_suffixes() {
    let source = r#"DefInt A-C
DefLng X-Z
DefBool F
Function Main() As String
    Main = TypeName(a) & "|" & TypeName(x) & "|" & TypeName(flag)
    b = 2.5
    c& = 40000
    flag = 1
    Main = Main & "|" & b & "|" & TypeName(c&) & "|" & flag & "|" & TypeName(other)
End Function
"#;
    assert_eq!(
        run(source, "Main", &[]),
        Value::String("Integer|Long|Boolean|2|Long|True|Empty".into())
    );
    assert_eq!(
        run_err("DefInt A\nSub Main()\na = 32768\nEnd Sub", "Main", &[]).vba_number(),
        Some(6)
    );
    assert!(matches!(
        run_err(
            "Option Explicit\nDefLng X\nSub Main()\nx = 42\nEnd Sub",
            "Main",
            &[]
        ),
        RuntimeError::UndefinedName { .. }
    ));
}

#[test]
fn reset_active_exception_allows_another_handler_and_discards_resume_location() {
    let source = r#"Function Main() As String
    On Error GoTo First
    Err.Raise 5
    Exit Function
First:
    Main = CStr(Err.Number)
    On Error GoTo -1
    Main = Main & "|" & Err.Number
    On Error GoTo Second
    Err.Raise 13
    Exit Function
Second:
    Main = Main & "|" & Err.Number
End Function"#;
    assert_eq!(run(source, "Main", &[]), Value::String("5|0|13".into()));
    assert_eq!(
        run_err(
            &source.replace("On Error GoTo -1", "Err.Clear"),
            "Main",
            &[]
        )
        .vba_number(),
        Some(13)
    );
    let stale = "Sub S()\nOn Error Resume Next\nErr.Raise 5\nOn Error GoTo -1\nOn Error GoTo 0\nResume Next\nEnd Sub";
    assert_eq!(run_err(stale, "S", &[]).vba_number(), Some(20));
}

#[test]
fn conditional_constants_share_vba_operators_and_limit_text_expansion() {
    assert_eq!(
        run(
            "Function F() As String\nF = \"12\" + \"34\"\nEnd Function\n",
            "F",
            &[]
        ),
        Value::String("1234".into())
    );
    for expr in [
        r"17 \ 3 Mod 2 = 1",
        "2 ^ 3 = 8",
        "-2 ^ 2 = -4",
        "(&H12 And 3) = 2",
        "Not (1 And 2)",
        "True Eqv True",
        "False Imp False",
        r#""a" & "b" = "ab""#,
        r#""12" + "34" = "1234""#,
    ] {
        let source = format!(
            "#If {expr} Then\nFunction F() As Long\nF = 42\nEnd Function\n#Else\ninvalid code\n#End If\n"
        );
        assert_eq!(run(&source, "F", &[]), Value::Long(42), "{expr}");
    }
    for expr in [r#""abc" * 3"#, "1 Mod 0", "1 +", "(2", "1)", "Shell(1)"] {
        assert!(
            parse_module(&format!("#If {expr} Then\n#End If\n")).is_err(),
            "{expr}"
        );
    }
    let source = format!("#Const s = \"abc\"\n{}", "#Const s = s + s\n".repeat(12));
    let limits = ParserLimits {
        max_source_bytes: 512,
        ..ParserLimits::default()
    };
    let error = parse_module_with_limits(&source, &limits).unwrap_err();
    assert!(error.message.contains("byte budget"), "{error:?}");
}

#[test]
fn project_conditions_select_the_same_branches_for_analysis_and_execution() {
    let build = |defs: &str| {
        let bytes = VbaProjectBuilder::new()
            .with_constants(defs)
            .with_module(FixtureModule::standard(
                "One",
                r#"#Const mode = 0
#If mode Then
invalid
#Else
Function LocalValue() As Long
LocalValue = 2
End Function
#End If"#,
            ))
            .with_module(FixtureModule::standard(
                "Two",
                r##"#If MODE = 2 And tag Like "r:#" And #1/1/2020# < #1/2/2020# And Empty = 0 Then
Function Main() As Long
Main = LocalValue() + 40
End Function
#Else
invalid
#End If"##,
            ))
            .build()
            .unwrap();
        VbaProject::parse(&bytes).unwrap()
    };
    let limits = ParserLimits::default();
    let project = build(r#"mode = 2 : tag = "r:7""#);
    let parsed = parse_project_modules(&project, &limits);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    assert_eq!(parsed.modules.len(), 2);
    let program = Program::from_project(&project, &limits).unwrap();
    assert_eq!(
        Interpreter::new(program).run("Main", &[]).unwrap(),
        Value::Long(42)
    );
    for bad in ["missing", "mode=1/0", "mode=2 : tag=Shell(1)"] {
        let project = build(bad);
        assert!(Program::from_project(&project, &limits).is_err());
        assert!(
            !parse_project_modules(&project, &limits)
                .diagnostics
                .is_empty()
        );
    }
}

#[test]
fn like_matches_classes_and_rejects_excessive_work() {
    assert_eq!(
        run(
            "Function Main() As Boolean\nMain = String(9000, \"a\") Like String(9000, \"?\")\nEnd Function",
            "Main",
            &[]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        run(
            r#"Function Main() As Boolean
Main = "a22xyz" Like "a*#[x-z]?z" And "" Like "**" And Not ("abc" Like "*[!a-c]*")
End Function"#,
            "Main",
            &[]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        run_err(
            "Sub Main()\nx = String(9000, \"a\") Like \"*\" & String(9000, \"?\")\nEnd Sub",
            "Main",
            &[]
        )
        .vba_number(),
        Some(7)
    );
}

#[test]
fn conditional_directives_preserve_offsets_and_require_complete_statements() {
    for source in [
        "#If True\n#End If",
        "#If True Then\n#Else extra\n#End If",
        "#If True Then\n#End If junk",
        "#Const 2bad = 1",
    ] {
        assert!(parse_module(source).is_err(), "{source}");
    }
    let source = "#If False Then\n未使用\n#End If\nSub Bad(\nEnd Sub";
    let error = parse_module(source).unwrap_err();
    assert!(
        error.span.start >= source.find("Bad").unwrap() + 3,
        "{error:?}"
    );
}
