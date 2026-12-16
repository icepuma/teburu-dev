use super::*;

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
