use super::*;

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
