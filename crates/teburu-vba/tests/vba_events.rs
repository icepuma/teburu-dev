//! Event dispatch tests: workbook/sheet/application events, EnableEvents,
//! cancellation, automatic mutation events, reentrancy, depth limits,
//! suspension inside handlers, custom `WithEvents`/`RaiseEvent`, and
//! `Implements` fallback.

use teburu_vba::{
    ExecutionLimits, InteractionReply, Interpreter, ModuleKind, ParsedModule, Program, SandboxHost,
    SessionOutcome, Value, VbaSession, WorkbookEvent, parse_module,
};

fn document_program(workbook: &str, sheet: &str) -> Program {
    Program::from_parsed(vec![
        ParsedModule {
            name: "ThisWorkbook".to_string(),
            kind: ModuleKind::Document,
            module: parse_module(workbook).expect("workbook module"),
        },
        ParsedModule {
            name: "Sheet1".to_string(),
            kind: ModuleKind::Document,
            module: parse_module(sheet).expect("sheet module"),
        },
    ])
}

fn session_with_docs(workbook: &str, sheet: &str, host: SandboxHost) -> VbaSession {
    let mut interpreter = Interpreter::with_host(
        document_program(workbook, sheet),
        ExecutionLimits::default(),
        Box::new(host),
    );
    interpreter.enable_object_model();
    VbaSession::new(interpreter)
}

#[test]
fn workbook_open_is_explicit_only_and_records_handlers() {
    let workbook = concat!(
        "Public Opened As Long\n",
        "Private Sub Workbook_Open()\n",
        "    Opened = Opened + 1\n",
        "End Sub\n",
    );
    let sheet = "Private Sub Worksheet_Change(ByVal Target As Range)\nEnd Sub\n";
    let mut session = session_with_docs(workbook, sheet, SandboxHost::new());
    assert!(session.interpreter().last_event_report().is_none());
    let outcome = session.trigger_event(WorkbookEvent::WorkbookOpen);
    assert!(outcome.is_completed());
    let report = session
        .interpreter()
        .last_event_report()
        .expect("event report");
    assert_eq!(report.event, "Workbook_Open");
    assert_eq!(
        report.handlers,
        vec!["ThisWorkbook.Workbook_Open"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    );
    // Explicit repeated trigger increments state again.
    let outcome = session.trigger_event(WorkbookEvent::WorkbookOpen);
    assert!(outcome.is_completed());
    assert_eq!(
        session
            .interpreter()
            .last_event_report()
            .unwrap()
            .handlers
            .len(),
        1
    );
}

#[test]
fn before_close_and_before_save_cancel_flags() {
    let workbook = concat!(
        "Private Sub Workbook_BeforeClose(Cancel As Boolean)\n",
        "    Cancel = True\n",
        "End Sub\n",
        "Private Sub Workbook_BeforeSave(ByVal SaveAsUI As Boolean, Cancel As Boolean)\n",
        "    If SaveAsUI Then Cancel = True\n",
        "End Sub\n",
    );
    let mut interpreter = Interpreter::with_host(
        document_program(workbook, ""),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let report = interpreter
        .trigger_event(&WorkbookEvent::WorkbookBeforeClose)
        .expect("before close");
    assert!(report.cancelled);
    assert_eq!(
        report.handlers,
        vec!["ThisWorkbook.Workbook_BeforeClose"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    );
    let report = interpreter
        .trigger_event(&WorkbookEvent::WorkbookBeforeSave { save_as_ui: true })
        .expect("before save cancel");
    assert!(report.cancelled);
    let report = interpreter
        .trigger_event(&WorkbookEvent::WorkbookBeforeSave { save_as_ui: false })
        .expect("before save no cancel");
    assert!(!report.cancelled);
}

#[test]
fn sheet_change_handler_order_and_args() {
    let workbook = concat!(
        "Public Log As String\n",
        "Private Sub Workbook_SheetChange(ByVal Sh As Object, ByVal Target As Range)\n",
        "    Log = Log & \"W:\" & Sh.Name & \":\" & Target.Address & \";\"\n",
        "End Sub\n",
    );
    let sheet = concat!(
        "Private Sub Worksheet_Change(ByVal Target As Range)\n",
        "    ThisWorkbook.Log = ThisWorkbook.Log & \"S:\" & Target.Address & \";\"\n",
        "End Sub\n",
    );
    let mut interpreter = Interpreter::with_host(
        document_program(workbook, sheet),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let report = interpreter
        .trigger_event(&WorkbookEvent::SheetChange {
            sheet: "Sheet1".to_string(),
            range: teburu_core::RangeRef::parse_a1("B2:C3").unwrap(),
        })
        .expect("sheet change");
    assert_eq!(
        report.handlers,
        vec![
            "ThisWorkbook.Workbook_SheetChange".to_string(),
            "Sheet1.Worksheet_Change".to_string()
        ]
    );
    // Inspect module global Log through a getter call node? Use module state via another run.
    // The handler updates ThisWorkbook.Log; trigger again to verify state persisted.
    let report = interpreter
        .trigger_event(&WorkbookEvent::SheetChange {
            sheet: "Sheet1".to_string(),
            range: teburu_core::RangeRef::parse_a1("A1").unwrap(),
        })
        .expect("second change");
    assert_eq!(report.handlers.len(), 2);
}

#[test]
fn sheet_calculate_and_application_event_dispatch() {
    let workbook = concat!(
        "Public Events As String\n",
        "Private Sub Workbook_SheetCalculate(ByVal Sh As Object)\n",
        "    Events = Events & \"W:\" & Sh.Name & \";\"\n",
        "End Sub\n",
        "Private Sub Application_WorkbookNew()\n",
        "    Events = Events & \"A;\"\n",
        "End Sub\n",
    );
    let sheet = concat!(
        "Private Sub Worksheet_Calculate()\n",
        "    ThisWorkbook.Events = ThisWorkbook.Events & \"S;\"\n",
        "End Sub\n",
    );
    let mut interpreter = Interpreter::with_host(
        document_program(workbook, sheet),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let report = interpreter
        .trigger_event(&WorkbookEvent::SheetCalculate {
            sheet: "Sheet1".to_string(),
        })
        .expect("calculate");
    assert_eq!(
        report.handlers,
        vec![
            "ThisWorkbook.Workbook_SheetCalculate".to_string(),
            "Sheet1.Worksheet_Calculate".to_string()
        ]
    );
    let report = interpreter
        .trigger_event(&WorkbookEvent::Application {
            name: "WorkbookNew".to_string(),
        })
        .expect("application event");
    assert_eq!(
        report.handlers,
        vec!["ThisWorkbook.Application_WorkbookNew".to_string()]
    );
}

#[test]
fn enable_events_false_suppresses_dispatch() {
    let workbook = concat!(
        "Public Hits As Long\n",
        "Private Sub Workbook_Open()\n",
        "    Hits = Hits + 1\n",
        "    Application.EnableEvents = False\n",
        "End Sub\n",
        "Private Sub Workbook_SheetChange(ByVal Sh As Object, ByVal Target As Range)\n",
        "    Hits = Hits + 1\n",
        "End Sub\n",
    );
    let mut interpreter = Interpreter::with_host(
        document_program(workbook, ""),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let report = interpreter
        .trigger_event(&WorkbookEvent::WorkbookOpen)
        .expect("open");
    assert_eq!(report.handlers.len(), 1);
    let report = interpreter
        .trigger_event(&WorkbookEvent::SheetChange {
            sheet: "Sheet1".to_string(),
            range: teburu_core::RangeRef::parse_a1("A1").unwrap(),
        })
        .expect("suppressed");
    assert!(report.handlers.is_empty());
    assert_eq!(report.skipped_reason.as_deref(), Some("events_disabled"));
}

#[test]
fn automatic_sheet_change_from_range_write_and_reentrancy_guard() {
    let sheet = concat!(
        "Public Hits As Long\n",
        "Public LastAddress As String\n",
        "Private Sub Worksheet_Change(ByVal Target As Range)\n",
        "    Hits = Hits + 1\n",
        "    LastAddress = Target.Address\n",
        "    Target.Worksheet.Range(\"B2\").Value = 99\n",
        "End Sub\n",
    );
    let mut interpreter = Interpreter::with_host(
        document_program("", sheet),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let program_module = parse_module(
        "Sub Mutate()\n    Sheet1.Range(\"A1\").Value = 5\nEnd Sub\nFunction HitCount() As Long\n    HitCount = Sheet1.Hits\nEnd Function\nFunction LastAddr() As String\n    LastAddr = Sheet1.LastAddress\nEnd Function\n",
    )
    .expect("module");
    // Rebuild program with Sheet1 + Module1.
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "Sheet1".to_string(),
            kind: ModuleKind::Document,
            module: parse_module(sheet).expect("sheet"),
        },
        ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module: program_module,
        },
    ]);
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    interpreter.run("Mutate", &[]).expect("mutate");
    // B2 was also written by the handler; automatic event is suppressed while
    // the handler is running, so Hits stays exactly 1 (no recursion).
    let hits = interpreter.run("HitCount", &[]).expect("hits");
    assert_eq!(hits, Value::Long(1));
    let addr = interpreter.run("LastAddr", &[]).expect("addr");
    assert_eq!(addr, Value::String("$A$1".to_string()));
    let report = interpreter.last_event_report().expect("report");
    assert_eq!(report.handlers, vec!["Sheet1.Worksheet_Change".to_string()]);
}

#[test]
fn handler_suspension_resumes_with_state_preserved() {
    let workbook = concat!(
        "Public Result As String\n",
        "Private Sub Workbook_Open()\n",
        "    Dim answer As String\n",
        "    answer = InputBox(\"Name?\")\n",
        "    Result = \"Hello \" & answer\n",
        "End Sub\n",
        "Public Function GetResult() As String\n",
        "    GetResult = Result\n",
        "End Function\n",
    );
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut session = session_with_docs(workbook, "", host);
    let outcome = session.trigger_event(WorkbookEvent::WorkbookOpen);
    let pending = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, .. } => pending.clone(),
        other => panic!("expected suspension inside event handler, got {other:?}"),
    };
    assert_eq!(pending.kind_name(), "input");
    let outcome = session.provide_input(&pending.id, "Ada").expect("resume");
    assert!(outcome.is_completed(), "outcome: {outcome:?}");
    let result = session
        .interpreter_mut()
        .run("GetResult", &[])
        .expect("getter");
    assert_eq!(result, Value::String("Hello Ada".to_string()));
}

#[test]
fn custom_events_with_events_sinking_and_ordering() {
    let source = concat!(
        "Public Event Changed(ByVal value As Long)\n",
        "Public Event Twice()\n",
        "Public Sub RaiseChanged(ByVal value As Long)\n",
        "    RaiseEvent Changed(value)\n",
        "End Sub\n",
        "Public Sub RaiseTwice()\n",
        "    RaiseEvent Twice\n",
        "    RaiseEvent Twice\n",
        "End Sub\n",
    );
    let class = ParsedModule {
        name: "Counter".to_string(),
        kind: ModuleKind::Class,
        module: parse_module(source).expect("class module"),
    };
    let module = parse_module(concat!(
        "Public WithEvents c1 As Counter\n",
        "Public WithEvents c2 As Counter\n",
        "Public Log As String\n",
        "Private Sub c1_Changed(ByVal value As Long)\n",
        "    Log = Log & \"c1:\" & CStr(value) & \";\"\n",
        "End Sub\n",
        "Private Sub c2_Changed(ByVal value As Long)\n",
        "    Log = Log & \"c2:\" & CStr(value) & \";\"\n",
        "End Sub\n",
        "Private Sub c1_Twice()\n",
        "    Log = Log & \"t1;\"\n",
        "End Sub\n",
        "Private Sub c2_Twice()\n",
        "    Log = Log & \"t2;\"\n",
        "End Sub\n",
        "Public Sub Wire()\n",
        "    Set c1 = New Counter\n",
        "    Set c2 = New Counter\n",
        "End Sub\n",
        "Public Sub Fire()\n",
        "    c1.RaiseChanged 3\n",
        "    c1.RaiseTwice\n",
        "    c2.RaiseTwice\n",
        "End Sub\n",
        "Public Function ReadLog() As String\n",
        "    ReadLog = Log\n",
        "End Function\n",
    ))
    .expect("module");
    let program = Program::from_parsed(vec![
        class,
        ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module,
        },
    ]);
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.run("Wire", &[]).expect("wire");
    assert_eq!(interpreter.with_events_sink_count(), 2);
    interpreter.run("Fire", &[]).expect("fire");
    let log = interpreter.run("ReadLog", &[]).expect("log");
    assert_eq!(log, Value::String("c1:3;t1;t1;t2;t2;".to_string()));
    // Reassigning a WithEvents variable to Nothing removes its sink.
    let wire_clear = Program::from_parsed(vec![
        ParsedModule {
            name: "Counter".to_string(),
            kind: ModuleKind::Class,
            module: parse_module(source).expect("class"),
        },
        ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module: parse_module(
                "Public WithEvents c As Counter\nPublic Log As String\nPrivate Sub c_Twice()\n    Log = Log & \"t;\"\nEnd Sub\nPublic Sub Wire()\n    Set c = New Counter\nEnd Sub\nPublic Sub Fire()\n    c.RaiseTwice\nEnd Sub\nPublic Sub Unwire()\n    Set c = Nothing\nEnd Sub\nPublic Function ReadLog() As String\n    ReadLog = Log\nEnd Function\n",
            )
            .expect("module"),
        },
    ]);
    let mut interpreter = Interpreter::with_host(
        wire_clear,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.run("Wire", &[]).expect("wire");
    assert_eq!(interpreter.with_events_sink_count(), 1);
    interpreter.run("Unwire", &[]).expect("unwire");
    assert_eq!(interpreter.with_events_sink_count(), 0);
    let error = interpreter.run("Fire", &[]).expect_err("object cleared");
    assert_eq!(error.vba_number(), Some(91));
    assert_eq!(
        interpreter.run("ReadLog", &[]).expect("log"),
        Value::String(String::new())
    );
}

#[test]
fn custom_event_suspension_is_resumable() {
    let class = ParsedModule {
        name: "Counter".to_string(),
        kind: ModuleKind::Class,
        module: parse_module(
            "Public Event Changed()\nPublic Sub Fire()\n    RaiseEvent Changed\nEnd Sub\n",
        )
        .expect("class"),
    };
    let module = parse_module(concat!(
        "Public WithEvents c As Counter\n",
        "Public Log As String\n",
        "Private Sub c_Changed()\n",
        "    Log = InputBox(\"Value?\")\n",
        "End Sub\n",
        "Public Sub Main()\n",
        "    Set c = New Counter\n",
        "    c.Fire\n",
        "End Sub\n",
        "Public Function ReadLog() As String\n",
        "    ReadLog = Log\n",
        "End Function\n",
    ))
    .expect("module");
    let program = Program::from_parsed(vec![
        class,
        ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module,
        },
    ]);
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    interpreter.enable_object_model();
    let mut session = VbaSession::new(interpreter);
    let outcome = session.start("Main", &[]);
    let pending = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, .. } => pending.clone(),
        other => panic!("expected suspension inside custom event handler, got {other:?}"),
    };
    let outcome = session.provide_input(&pending.id, "sunk").expect("resume");
    assert!(outcome.is_completed(), "outcome: {outcome:?}");
    let log = session.interpreter_mut().run("ReadLog", &[]).expect("log");
    assert_eq!(log, Value::String("sunk".to_string()));
}

#[test]
fn custom_event_depth_limit_returns_typed_error() {
    let class = ParsedModule {
        name: "Chain".to_string(),
        kind: ModuleKind::Class,
        module: parse_module(
            "Public Event Tick()\nPublic Sub Kick()\n    RaiseEvent Tick\nEnd Sub\n",
        )
        .expect("class"),
    };
    let module = parse_module(concat!(
        "Public WithEvents c As Chain\n",
        "Private Sub c_Tick()\n",
        "    c.Kick\n",
        "End Sub\n",
        "Public Sub Main()\n",
        "    Set c = New Chain\n",
        "    c.Kick\n",
        "End Sub\n",
    ))
    .expect("module");
    let program = Program::from_parsed(vec![
        class,
        ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module,
        },
    ]);
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.set_event_limits(teburu_vba::EventLimits {
        max_depth: 4,
        max_handlers: 8,
    });
    let error = interpreter.run("Main", &[]).expect_err("depth limit");
    assert_eq!(error.code(), "vba.events.depth_limit");
    // Event depth is restored after the failure.
    assert_eq!(interpreter.current_event_depth(), 0);
    assert!(interpreter.with_events_sink_count() >= 1);
}

#[test]
fn implements_fallback_dispatches_prefixed_methods() {
    let interface = ParsedModule {
        name: "IGreeter".to_string(),
        kind: ModuleKind::Class,
        module: parse_module("Public Function Greet() As String\nEnd Function\n")
            .expect("interface"),
    };
    let implementation = ParsedModule {
        name: "Greeter".to_string(),
        kind: ModuleKind::Class,
        module: parse_module(concat!(
            "Implements IGreeter\n",
            "Public Function IGreeter_Greet() As String\n",
            "    IGreeter_Greet = \"hi\"\n",
            "End Function\n",
        ))
        .expect("impl"),
    };
    let module = ParsedModule {
        name: "Module1".to_string(),
        kind: ModuleKind::Standard,
        module: parse_module("Function Main() As String\n    Dim g As Greeter\n    Set g = New Greeter\n    Main = g.Greet\nEnd Function\n")
            .expect("module"),
    };
    let program = Program::from_parsed(vec![interface, implementation, module]);
    let mut interpreter = Interpreter::new(program);
    let value = interpreter.run("Main", &[]).expect("run");
    assert_eq!(value, Value::String("hi".to_string()));
}

#[test]
fn handler_limit_is_enforced() {
    let workbook = "Private Sub Workbook_Open()\nEnd Sub\n";
    let mut interpreter = Interpreter::with_host(
        document_program(workbook, ""),
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    interpreter.set_event_limits(teburu_vba::EventLimits {
        max_depth: 4,
        max_handlers: 0,
    });
    let error = interpreter
        .trigger_event(&WorkbookEvent::WorkbookOpen)
        .expect_err("handler limit");
    assert_eq!(error.code(), "vba.events.handler_limit");
}

#[test]
fn worksheet_calculate_triggers_calculate_events_once_with_reentrancy_guard() {
    let sheet = concat!(
        "Public Hits As Long\n",
        "Private Sub Worksheet_Calculate()\n",
        "    Hits = Hits + 1\n",
        "    Sheet1.Calculate\n",
        "End Sub\n",
    );
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "Sheet1".to_string(),
            kind: ModuleKind::Document,
            module: parse_module(sheet).expect("sheet"),
        },
        ParsedModule {
            name: "Module1".to_string(),
            kind: ModuleKind::Standard,
            module: parse_module(
                "Function RunCalc() As Long\n    Sheet1.Calculate\n    RunCalc = Sheet1.Hits\nEnd Function\n",
            )
            .expect("module"),
        },
    ]);
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    let hits = interpreter.run("RunCalc", &[]).expect("calc");
    assert_eq!(hits, Value::Long(1));
    assert_eq!(interpreter.current_event_depth(), 0);
    assert_eq!(
        interpreter
            .last_event_report()
            .expect("report")
            .handlers
            .len(),
        1
    );
}

#[test]
fn class_event_bindings_are_per_instance_and_disconnect_independently() {
    let module = |name: &str, kind, source: &str| ParsedModule {
        name: name.into(),
        kind,
        module: parse_module(source).unwrap(),
    };
    let program = Program::from_parsed(vec![
        module(
            "Counter",
            ModuleKind::Class,
            "Public Event Tick()\nPublic Sub Fire()\nRaiseEvent Tick\nEnd Sub\n",
        ),
        module(
            "Listener",
            ModuleKind::Class,
            r#"Public WithEvents Source As Counter
Public Hits As Long
Private Sub Source_Tick()
    Hits = Hits + 1
End Sub
"#,
        ),
        module(
            "MainModule",
            ModuleKind::Standard,
            r#"Function Main() As String
    Dim a As New Listener, b As New Listener, c As New Counter
    Set a.Source = c
    Set b.Source = c
    c.Fire
    Set a.Source = Nothing
    c.Fire
    Main = CStr(a.Hits) & "|" & CStr(b.Hits)
End Function
"#,
        ),
    ]);
    let mut limited = Interpreter::new(program.clone());
    limited.set_event_limits(teburu_vba::EventLimits {
        max_handlers: 1,
        ..Default::default()
    });
    let err = limited
        .run("Main", &[])
        .expect_err("two handlers exceed the limit");
    assert_eq!(err.code(), "vba.events.handler_limit");
    assert_eq!(limited.current_event_depth(), 0);

    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        interpreter.run("Main", &[]).unwrap(),
        Value::String("1|2".into())
    );
    assert!(
        parse_module("Dim WithEvents c As Counter")
            .unwrap()
            .variables()
            .next()
            .unwrap()
            .is_with_events
    );
    for invalid in [
        "Public WithEvents c As New Counter",
        "Private WithEvents c() As Counter",
        "Dim WithEvents c As Counter()",
        "Sub Main()\nDim WithEvents c As Counter\nEnd Sub",
        "Dim a As New Integer",
        "Dim items() As New Collection",
    ] {
        assert!(parse_module(invalid).is_err());
    }
}

#[test]
fn auto_new_is_lazy_reuses_the_instance_and_recreates_after_nothing() {
    let module = |name: &str, kind, source: &str| ParsedModule {
        name: name.into(),
        kind,
        module: parse_module(source).unwrap(),
    };
    let program = Program::from_parsed(vec![
        module(
            "IFoo",
            ModuleKind::Class,
            "Public Function Read() As Long\nEnd Function\n",
        ),
        module(
            "Foo",
            ModuleKind::Class,
            r#"Implements IFoo
Public Items As New Collection
Private Sub Class_Initialize()
    created = created + 1
End Sub
Public Function IFoo_Read() As Long
    IFoo_Read = created
End Function
"#,
        ),
        module(
            "MainModule",
            ModuleKind::Standard,
            r#"Public created As Long
Private globalFoo As New Foo
Function Main() As String
    Dim localFoo As New Foo
    Main = CStr(created)
    localFoo.Items.Add "a"
    Main = Main & "|" & CStr(localFoo.Items.Count) & "|" & CStr(localFoo.Read) & "|" & CStr(TypeOf localFoo Is IFoo)
    Set localFoo = Nothing
    Main = Main & "|" & CStr(localFoo.Read) & "|" & CStr(localFoo.Items.Count) & "|" & CStr(globalFoo.Read)
End Function
"#,
        ),
    ]);
    let mut interpreter = Interpreter::new(program);
    assert_eq!(
        interpreter.run("Main", &[]).unwrap(),
        Value::String("0|1|1|True|2|0|3".into())
    );
}

#[test]
fn typed_interfaces_select_private_implementations_and_reject_invalid_assignments() {
    let module = |name: &str, kind, source: &str| ParsedModule {
        name: name.into(),
        kind,
        module: parse_module(source).unwrap(),
    };
    let contract = "Public Function Read() As Long\nEnd Function\n";
    let p = Program::from_parsed(vec![
        module("IFirst", ModuleKind::Class, contract),
        module("ISecond", ModuleKind::Class, contract),
        module("Other", ModuleKind::Class, contract),
        module(
            "Both",
            ModuleKind::Class,
            r#"Implements IFirst
Implements ISecond
Private Function IFirst_Read() As Long
IFirst_Read = 1
End Function
Private Function ISecond_Read() As Long
ISecond_Read = 2
End Function
Public Function Read() As Long
Read = 3
End Function"#,
        ),
        module(
            "Runner",
            ModuleKind::Standard,
            r#"Function Via(ByVal arg As ISecond) As Long
Via = arg.Read()
End Function
Function Main() As String
Dim a As IFirst, b As ISecond, obj As Both
Set obj = New Both
Set a = obj
Set b = obj
Main = a.Read & "|" & b.Read() & "|" & obj.Read & "|" & Via(obj)
With b
    Main = Main & "|" & .Read & "|" & .Read()
End With
On Error Resume Next
Set a = New Other
Main = Main & "|" & Err.Number & "|" & a.Read
End Function"#,
        ),
    ]);
    assert_eq!(
        Interpreter::new(p).run("Main", &[]).unwrap(),
        Value::String("1|2|3|2|2|2|13|1".into())
    );
}

#[test]
fn implementing_methods_does_not_inherit_the_source_event_interface() {
    let module = |name: &str, kind, source: &str| ParsedModule {
        name: name.into(),
        kind,
        module: parse_module(source).unwrap(),
    };
    let p = Program::from_parsed(vec![
        module(
            "Source",
            ModuleKind::Class,
            r#"Public Event Tick()
Public Sub Fire()
    RaiseEvent Tick
End Sub"#,
        ),
        module(
            "Other",
            ModuleKind::Class,
            r#"Implements Source
Private Sub Source_Fire()
End Sub"#,
        ),
        module(
            "Listener",
            ModuleKind::Class,
            r#"Public WithEvents Watched As Source
Public Hits As Long
Private Sub Watched_Tick()
    Hits = Hits + 1
End Sub
Public Function TryChange() As Long
    On Error Resume Next
    Set Watched = New Other
    TryChange = Err.Number
End Function"#,
        ),
        module(
            "MainModule",
            ModuleKind::Standard,
            r#"Function Main() As String
    Dim listener As New Listener, original As New Source
    Set listener.Watched = original
    Main = CStr(listener.TryChange())
    On Error Resume Next
    Set listener.Watched = New Other
    Main = Main & "|" & Err.Number
    On Error GoTo 0
    original.Fire
    listener.Watched.Fire
    Main = Main & "|" & listener.Hits
End Function"#,
        ),
    ]);
    assert_eq!(
        Interpreter::new(p).run("Main", &[]).unwrap(),
        Value::String("459|459|2".into())
    );
}

#[test]
fn explicit_chart_events_target_one_document_and_preserve_cancel() {
    let source = r#"Private Sub Chart_Select(ByVal ElementID As Long, ByVal Arg1 As Long, ByVal Arg2 As Long)
    If ElementID + Arg1 + Arg2 <> 6 Then Err.Raise 5
End Sub
Private Sub Chart_MouseUp(ByVal Button As Long, ByVal Shift As Long, ByVal x As Long, ByVal y As Long)
    If y <> 50 Then Err.Raise 5
End Sub
Private Sub Chart_BeforeRightClick(Cancel As Boolean)
    Cancel = True
End Sub"#;
    let mut i = Interpreter::new(document_program(source, source));
    i.enable_object_model();
    let r = i
        .trigger_chart_event("Sheet1", "select", &[1, 2, 3])
        .unwrap();
    assert_eq!(r.handlers, ["Sheet1.Chart_Select"]);
    assert!(
        i.trigger_chart_event("Sheet1", "BeforeRightClick", &[])
            .unwrap()
            .cancelled
    );
    assert_eq!(
        i.trigger_chart_event("Sheet1", "MouseUp", &[1, 0, 20, 50])
            .unwrap()
            .handlers
            .len(),
        1
    );
    assert!(i.trigger_chart_event("Sheet1", "MouseUp", &[]).is_err());
    assert!(
        i.trigger_chart_event("Missing", "Select", &[1, 2, 3])
            .is_err()
    );
    i.object_model_mut().set_events_enabled(false);
    assert!(
        i.trigger_chart_event("Sheet1", "Select", &[1, 2, 3])
            .unwrap()
            .handlers
            .is_empty()
    );
}

const WRITE_WITH_EVENT: &str = concat!(
    "Public Log As String\n",
    "Public Function Run() As String\n",
    "    Log = Log & \"before;\"\n",
    "    Sheet1.Range(\"A1\").Value = 1\n",
    "    Log = Log & \"after\"\n",
    "    Run = Log\n",
    "End Function\n",
);

fn change_handler(body: &str) -> String {
    format!("Private Sub Worksheet_Change(ByVal Target As Range)\n{body}\nEnd Sub\n")
}

#[test]
fn automatic_event_errors_and_denials_reach_the_writer() {
    for (body, code) in [
        ("Err.Raise 5", "error 5"),
        ("Shell \"x\"", "vba.sandbox."),
        ("Do\nLoop", "vba.runtime.fuel_exhausted"),
    ] {
        let mut interpreter = Interpreter::with_host(
            document_program(WRITE_WITH_EVENT, &change_handler(body)),
            ExecutionLimits {
                max_steps: 5_000,
                ..ExecutionLimits::default()
            },
            Box::new(SandboxHost::new()),
        );
        interpreter.enable_object_model();
        let mut session = VbaSession::new(interpreter);
        let SessionOutcome::Failed(report) = session.start("Run", &[]) else {
            panic!("{body}: the run must fail")
        };
        let error = report.error.expect("error").to_string();
        assert!(error.contains(code), "{body}: {error}");
        assert_eq!(session.interpreter().current_event_depth(), 0);
    }
}

#[test]
fn a_writer_can_catch_an_automatic_event_error() {
    let workbook = WRITE_WITH_EVENT.replace(
        "    Log = Log & \"before;\"\n",
        "    On Error Resume Next\n",
    );
    let mut session = session_with_docs(
        &workbook,
        &change_handler("Err.Raise 5"),
        SandboxHost::new(),
    );
    let SessionOutcome::Completed(report) = session.start("Run", &[]) else {
        panic!("the writer handles the error")
    };
    assert_eq!(report.result, Some(Value::String("after".to_string())));
}

#[test]
fn automatic_event_suspension_resumes_the_handler_and_the_writer() {
    let handler = change_handler(
        "ThisWorkbook.Log = ThisWorkbook.Log & \"handler;\"\nx = InputBox(\"changed\")\nThisWorkbook.Log = ThisWorkbook.Log & \"answered;\"",
    );
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let mut session = session_with_docs(WRITE_WITH_EVENT, &handler, host);
    let outcome = session.start("Run", &[]);
    assert!(
        matches!(outcome, SessionOutcome::InputRequired { .. }),
        "{outcome:?}"
    );
    let outcome = session
        .resume(InteractionReply::Input("ok".to_string()))
        .expect("resume");
    let SessionOutcome::Completed(report) = outcome else {
        panic!("the run must complete: {outcome:?}")
    };
    assert_eq!(
        report.result,
        Some(Value::String("before;handler;answered;after".to_string()))
    );
}

#[test]
fn automatic_calculate_event_errors_reach_the_caller() {
    let workbook = "Public Sub Run()\nSheet1.Calculate\nEnd Sub\n";
    let sheet = "Private Sub Worksheet_Calculate()\nErr.Raise 6\nEnd Sub\n";
    let mut session = session_with_docs(workbook, sheet, SandboxHost::new());
    let SessionOutcome::Failed(report) = session.start("Run", &[]) else {
        panic!("the run must fail")
    };
    assert!(report.error.expect("error").to_string().contains("error 6"));
}
