//! Hardening regression tests for streams, open-file quotas, multi-frame GC,
//! snapshot container isolation, `CurrentRegion` bounds, VFS rename/path rules,
//! and HTTP redirect policy enforcement.

use std::collections::BTreeMap;

use teburu_core::{CellAddr, CellValue};
use teburu_vba::{
    ExecutionLimits, HttpRequest, Interpreter, MemoryWorkbook, MockResponse, MockTransport,
    ModuleKind, NetworkError, NetworkPolicy, NetworkRuntime, ParsedModule, Program, RuntimeError,
    SandboxHost, Value, VfsError, VfsMountConfig, VfsQuotas, VirtualFileSystem, parse_http_url,
    parse_module,
};

fn run_main_with_vfs_instance(
    source: &str,
    vfs: VirtualFileSystem,
    limits: ExecutionLimits,
) -> (Result<Value, RuntimeError>, Interpreter) {
    let program = Program::from_source(source).expect("VBA source compiles");
    let host = SandboxHost::new().with_vfs(vfs);
    let mut interp = Interpreter::with_host(program, limits, Box::new(host));
    interp.enable_object_model();
    interp.enable_default_object_factories();
    let result = interp.run("Main", &[]);
    (result, interp)
}

#[test]
fn text_stream_read_after_invalid_utf8_and_readonly_writeblanklines() {
    let mut vfs = VirtualFileSystem::sandbox();
    vfs.write("sandbox/bad.bin", b"\xff\xfe\r\n\xff\x80", false)
        .expect("seed bad utf8");
    let source = concat!(
        "Function Main() As String\n",
        "    Dim fso As Object, ts As Object\n",
        "    Set fso = CreateObject(\"Scripting.FileSystemObject\")\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\bad.bin\", 1)\n",
        "    Dim l1 As String, r1 As String, rest As String, r2 As String\n",
        "    l1 = ts.ReadLine\n",
        "    r1 = ts.Read(1)\n",
        "    rest = ts.ReadAll\n",
        "    r2 = ts.Read(4)\n",
        "    On Error Resume Next\n",
        "    ts.WriteBlankLines 2\n",
        "    Dim werr As Long\n",
        "    werr = Err.Number\n",
        "    Err.Clear\n",
        "    On Error GoTo 0\n",
        "    ts.Close\n",
        "    Main = CStr(Len(r2)) & \":\" & CStr(werr)\n",
        "End Function\n",
    );
    let (res, _) = run_main_with_vfs_instance(source, vfs, ExecutionLimits::default());
    assert_eq!(
        res.expect("Main succeeds"),
        Value::String("0:54".to_string())
    );
}

#[test]
fn ado_stream_read_after_utf16_readtext_does_not_panic() {
    let source = concat!(
        "Function Main() As Long\n",
        "    Dim s As Object\n",
        "    Set s = CreateObject(\"ADODB.Stream\")\n",
        "    s.Type = 2\n",
        "    s.Charset = \"utf-16\"\n",
        "    s.Open\n",
        "    s.WriteText ChrW(&H20AC) & ChrW(&H20AC)\n",
        "    s.Position = 0\n",
        "    Dim txt As String\n",
        "    txt = s.ReadText\n",
        "    Dim tail As Variant\n",
        "    tail = s.Read(8)\n",
        "    Main = UBound(tail) - LBound(tail) + 1\n",
        "End Function\n",
    );
    let program = Program::from_source(source).expect("parses");
    let mut interp = Interpreter::new(program);
    interp.enable_object_model();
    interp.enable_default_object_factories();
    assert_eq!(interp.run("Main", &[]).expect("runs"), Value::Long(0));
}

#[test]
fn stream_load_and_open_enforce_1mib_cap_and_vfs_denials() {
    let mut vfs = VirtualFileSystem::new().with_mount(VfsMountConfig::new("sandbox").with_quotas(
        VfsQuotas {
            max_file_bytes: 2 * 1024 * 1024,
            max_total_bytes: 4 * 1024 * 1024,
            ..VfsQuotas::default()
        },
    ));
    vfs.write("sandbox/big.bin", &vec![b'x'; 1_048_577], false)
        .expect("write >1MiB");
    vfs.create_dir("sandbox/sub").expect("create dir");

    // ADODB.Stream.LoadFromFile via interpreter VFS bridge rejects >1 MiB.
    let ado_source = concat!(
        "Function Main() As Long\n",
        "    Dim s As Object\n",
        "    Set s = CreateObject(\"ADODB.Stream\")\n",
        "    s.Type = 1\n",
        "    s.Open\n",
        "    On Error Resume Next\n",
        "    s.LoadFromFile \"sandbox\\big.bin\"\n",
        "    Main = Err.Number\n",
        "End Function\n",
    );
    let (res, _) = run_main_with_vfs_instance(ado_source, vfs.clone(), ExecutionLimits::default());
    assert_eq!(res.expect("runs"), Value::Long(7));

    // FSO.OpenTextFile must not swallow traversal/missing-mount denials or bypass 1 MiB.
    let fso_source = concat!(
        "Function Main() As String\n",
        "    Dim fso As Object, ts As Object\n",
        "    Set fso = CreateObject(\"Scripting.FileSystemObject\")\n",
        "    On Error Resume Next\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\..\\escape.txt\", 1, True)\n",
        "    Dim e1 As Long: e1 = Err.Number: Err.Clear\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\sub\", 1, True)\n",
        "    Dim e2 As Long: e2 = Err.Number: Err.Clear\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\..\\escape.txt\", 8, True)\n",
        "    Dim e3 As Long: e3 = Err.Number: Err.Clear\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\missing.txt\", 8, False)\n",
        "    Dim e4 As Long: e4 = Err.Number: Err.Clear\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\big.bin\", 1)\n",
        "    Dim e5 As Long: e5 = Err.Number: Err.Clear\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\created.txt\", 8, True)\n",
        "    Dim e6 As Long: e6 = Err.Number: Err.Clear\n",
        "    ts.WriteLine \"ok\"\n",
        "    ts.Close\n",
        "    Main = CStr(e1) & \",\" & CStr(e2) & \",\" & CStr(e3) & \",\" & CStr(e4) & \",\" & CStr(e5) & \",\" & CStr(e6)\n",
        "End Function\n",
    );
    let (res, _) = run_main_with_vfs_instance(fso_source, vfs, ExecutionLimits::default());
    assert_eq!(
        res.expect("runs"),
        Value::String("52,54,52,53,7,0".to_string())
    );
}

#[test]
fn file_open_enforces_open_file_buffer_limit() {
    let mut vfs = VirtualFileSystem::sandbox();
    vfs.write("sandbox/a.txt", &[b'a'; 40], false)
        .expect("write a");
    vfs.write("sandbox/b.txt", &[b'b'; 40], false)
        .expect("write b");
    vfs.write("sandbox/big.txt", &[b'c'; 100], false)
        .expect("write big");

    let limits = ExecutionLimits {
        max_string_bytes: 64,
        ..ExecutionLimits::default()
    };

    let single = concat!(
        "Sub Main()\n",
        "    Open \"sandbox\\big.txt\" For Input As #1\n",
        "    Close #1\n",
        "End Sub\n",
    );
    let (res, _) = run_main_with_vfs_instance(single, vfs.clone(), limits.clone());
    assert!(
        matches!(
            res,
            Err(RuntimeError::StringLimitExceeded {
                bytes: 100,
                limit: 64
            })
        ),
        "expected StringLimitExceeded, got {res:?}"
    );

    let cumulative = concat!(
        "Sub Main()\n",
        "    Open \"sandbox\\a.txt\" For Input As #1\n",
        "    Open \"sandbox\\b.txt\" For Input As #2\n",
        "    Close #1\n",
        "    Close #2\n",
        "End Sub\n",
    );
    let (res, _) = run_main_with_vfs_instance(cumulative, vfs, limits);
    assert!(
        matches!(
            res,
            Err(RuntimeError::StringLimitExceeded {
                bytes: 80,
                limit: 64
            })
        ),
        "expected cumulative StringLimitExceeded, got {res:?}"
    );
}

#[test]
fn arena_gc_reclaims_at_nested_call_depth_and_preserves_caller_roots() {
    let source = concat!(
        "Function TriggerGcOffset() As Long\n",
        "    Dim j As Long\n",
        "    For j = 1 To 120\n",
        "        Sheet1.Range(\"A2\").Value = j\n",
        "        Sheets(\"Sheet1\").Range(\"B2\").Value = j\n",
        "    Next j\n",
        "    TriggerGcOffset = 1\n",
        "End Function\n",
        "Sub InnerLoop(ByVal keepRange As Object)\n",
        "    Dim k As Long\n",
        "    For k = 1 To 250\n",
        "        Sheet1.Range(\"A1\").Value = k\n",
        "        Worksheets(\"Sheet1\").Range(\"C1\").Value = k\n",
        "    Next k\n",
        "    keepRange.Value = 77\n",
        "End Sub\n",
        "Function Helper(ByVal r As Object) As String\n",
        "    InnerLoop r\n",
        "    Sheet1.Range(\"E5\").Offset(TriggerGcOffset(), 0).Value = 99\n",
        "    Helper = r.Address & \":\" & CStr(Sheet1.Range(\"E6\").Value)\n",
        "End Function\n",
        "Function Main() As String\n",
        "    Dim localR As Object\n",
        "    Set localR = Sheet1.Range(\"D4\")\n",
        "    With Sheet1.Range(\"B3\")\n",
        "        Dim mid As String\n",
        "        mid = Helper(Sheet1.Range(\"C3\"))\n",
        "        .Value = 55\n",
        "        Main = localR.Address & \"|\" & .Address & \"|\" & mid & \"|\" & CStr(Sheet1.Range(\"C3\").Value) & \"|\" & CStr(Sheet1.Range(\"B3\").Value)\n",
        "    End With\n",
        "End Function\n",
    );
    let program = Program::from_source(source).expect("parses");
    let limits = ExecutionLimits {
        max_objects: 80,
        ..ExecutionLimits::default()
    };
    let mut interp = Interpreter::with_limits(program, limits);
    interp.enable_object_model();
    let res = interp
        .run("Main", &[])
        .expect("GC keeps nested loop within max_objects=80");
    assert_eq!(res, Value::String("$D$4|$B$3|$C$3:99|77|55".to_string()));
}

#[test]
fn class_terminate_respects_caller_frame_references() {
    let class_mod = parse_module(concat!(
        "Public Label As String\n",
        "Private Sub Class_Terminate()\n",
        "    TerminatedCount = TerminatedCount + 1\n",
        "End Sub\n",
    ))
    .expect("class parses");
    let main_mod = parse_module(concat!(
        "Public TerminatedCount As Long\n",
        "Sub DropCopy(ByVal c As Tracker)\n",
        "    Set c = Nothing\n",
        "End Sub\n",
        "Function Main() As String\n",
        "    Dim t As New Tracker\n",
        "    t.Label = \"alive\"\n",
        "    DropCopy t\n",
        "    Dim mid As Long\n",
        "    mid = TerminatedCount\n",
        "    Set t = Nothing\n",
        "    Main = CStr(mid) & \":\" & CStr(TerminatedCount)\n",
        "End Function\n",
    ))
    .expect("main parses");
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "MainMod".to_string(),
            kind: ModuleKind::Standard,
            module: main_mod,
        },
        ParsedModule {
            name: "Tracker".to_string(),
            kind: ModuleKind::Class,
            module: class_mod,
        },
    ]);
    let mut interp = Interpreter::new(program);
    assert_eq!(
        interp.run("Main", &[]).expect("runs"),
        Value::String("0:1".to_string())
    );
}

#[test]
fn call_by_name_vblet_does_not_alias_array_in_dictionary() {
    let cbn_source = concat!(
        "Function Main() As Long\n",
        "    Dim d As Object\n",
        "    Set d = CreateObject(\"Scripting.Dictionary\")\n",
        "    Dim a(0 To 1) As Long\n",
        "    a(0) = 10\n",
        "    a(1) = 20\n",
        "    CallByName d, \"k\", 4, a\n",
        "    a(0) = 999\n",
        "    Dim outArr As Variant\n",
        "    outArr = d(\"k\")\n",
        "    Main = outArr(0)\n",
        "End Function\n",
    );
    let program = Program::from_source(cbn_source).expect("parses");
    let mut interp = Interpreter::new(program);
    interp.enable_object_model();
    interp.enable_default_object_factories();
    assert_eq!(interp.run("Main", &[]).expect("runs"), Value::Long(10));
}

#[test]
fn current_region_multicell_empty_adjacent_and_diagonal_probe_cap() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"B2\").Value = 1\n",
        "    Sheet1.Range(\"B3\").Value = 2\n",
        "    Main = Sheet1.Range(\"A1:B2\").CurrentRegion.Address & \"|\" & Sheet1.Range(\"A1\").CurrentRegion.Address & \"|\" & Sheet1.Range(\"Z50\").CurrentRegion.Address\n",
        "End Function\n",
    );
    let program = Program::from_source(source).expect("parses");
    let mut interp = Interpreter::new(program);
    interp.enable_object_model();
    assert_eq!(
        interp.run("Main", &[]).expect("runs"),
        Value::String("$A$1:$B$3|$A$1:$B$3|$Z$50".to_string())
    );

    // Diagonal of 720 cells would otherwise execute >500,000 probes in 1 VBA step.
    let mut wb = MemoryWorkbook::new("Book1");
    for i in 1..=720u32 {
        let a1 = CellAddr::new(i, i).expect("addr").to_a1();
        wb.set_cell("Sheet1", &a1, CellValue::Number(f64::from(i)))
            .expect("set diagonal");
    }
    let diag_src = concat!(
        "Function Main() As Long\n",
        "    On Error Resume Next\n",
        "    Dim addr As String\n",
        "    addr = Sheet1.Range(\"A1\").CurrentRegion.Address\n",
        "    Main = Err.Number\n",
        "End Function\n",
    );
    let program = Program::from_source(diag_src).expect("parses");
    let mut interp = Interpreter::new(program);
    interp.set_workbook_host(Box::new(wb));
    assert_eq!(interp.run("Main", &[]).expect("runs"), Value::Long(1004));
}

#[test]
fn vfs_rename_self_descendant_readonly_and_cwd_path_length_enforced() {
    let mut vfs = VirtualFileSystem::sandbox();
    vfs.create_dir("sandbox/a").expect("create_dir a");
    vfs.write("sandbox/a/f.txt", b"hello", false)
        .expect("write f");
    assert!(matches!(
        vfs.rename("sandbox/a", "sandbox/a/b"),
        Err(VfsError::InvalidPath(_))
    ));
    assert_eq!(vfs.read("sandbox/a/f.txt").expect("still intact"), b"hello");

    vfs.write("sandbox/ro.txt", b"locked", false)
        .expect("write ro");
    vfs.set_attributes("sandbox/ro.txt", 1)
        .expect("mark readonly");
    assert!(matches!(
        vfs.rename("sandbox/ro.txt", "sandbox/ro2.txt"),
        Err(VfsError::ReadOnly(_))
    ));

    // Building a deep cwd + relative path > MAX_PATH_BYTES (1024) must fail.
    let seg = "d".repeat(120);
    let mut cur = "sandbox".to_string();
    for _ in 0..7 {
        cur.push('/');
        cur.push_str(&seg);
        vfs.create_dir(&cur).expect("create_dir deep");
    }
    vfs.chdir(&cur).expect("chdir deep");
    let tail = format!("{}/file.txt", "x".repeat(200));
    assert!(matches!(
        vfs.write(&tail, b"overflow", false),
        Err(VfsError::InvalidPath(_))
    ));
}

#[test]
fn network_redirect_rechecks_method_and_ipv6_origin_brackets() {
    // 1. POST-only policy must reject 303 redirect downgraded to GET.
    let policy = NetworkPolicy {
        allowed_domains: vec!["api.example.com".to_string()],
        allowed_methods: vec!["POST".to_string()],
        ..NetworkPolicy::default()
    };
    let mut headers = BTreeMap::new();
    headers.insert("Location".to_string(), "/done".to_string());
    let transport = MockTransport::new()
        .with_route(
            "POST",
            "https://api.example.com/submit",
            MockResponse::Respond {
                status: 303,
                headers,
                body: Vec::new(),
            },
        )
        .with_route(
            "GET",
            "https://api.example.com/done",
            MockResponse::ok_text("should not run"),
        );
    let mut runtime = NetworkRuntime::new(policy, transport);
    let err = runtime
        .execute_with_effect(&HttpRequest {
            method: "POST".to_string(),
            url: "https://api.example.com/submit".to_string(),
            headers: BTreeMap::new(),
            body: Some(b"payload".to_vec()),
            timeout_ms: None,
            follow_redirects: true,
        })
        .expect_err("GET redirect must be rejected under POST-only policy");
    assert_eq!(err, NetworkError::MethodNotAllowed("GET".to_string()));

    // 2. IPv6 origin must bracket host so relative redirects parse cleanly.
    let ipv6 = "2606:2800:220:1:248:1893:25c8:1946";
    let parsed = parse_http_url(&format!("https://[{ipv6}]:8443/start")).expect("parses ipv6");
    assert_eq!(parsed.origin(), format!("https://[{ipv6}]:8443"));

    let ipv6_policy = NetworkPolicy {
        allowed_domains: vec![ipv6.to_string()],
        allowed_ports: vec![8443],
        ..NetworkPolicy::default()
    };
    let mut redir_headers = BTreeMap::new();
    redir_headers.insert("Location".to_string(), "/next".to_string());
    let ipv6_transport = MockTransport::new()
        .with_route(
            "GET",
            format!("https://[{ipv6}]:8443/start"),
            MockResponse::Respond {
                status: 302,
                headers: redir_headers,
                body: Vec::new(),
            },
        )
        .with_route(
            "GET",
            format!("https://[{ipv6}]:8443/next"),
            MockResponse::ok_text("ipv6-ok"),
        );
    let mut ipv6_runtime = NetworkRuntime::new(ipv6_policy, ipv6_transport);
    let (resp, effect) = ipv6_runtime
        .execute_with_effect(&HttpRequest {
            method: "GET".to_string(),
            url: format!("https://[{ipv6}]:8443/start"),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            follow_redirects: true,
        })
        .expect("IPv6 relative redirect succeeds");
    assert_eq!(resp.body, b"ipv6-ok");
    assert_eq!(
        effect.final_url.as_deref(),
        Some(format!("https://[{ipv6}]:8443/next").as_str())
    );
}

#[test]
fn for_loop_honors_module_and_class_counter_types_and_step_semantics() {
    let class_mod = parse_module(concat!(
        "Public Cnt As Integer\n",
        "Public Function RunLoop() As String\n",
        "    Dim acc As Long\n",
        "    For Cnt = 1 To 3\n",
        "        acc = acc + Cnt\n",
        "    Next Cnt\n",
        "    RunLoop = TypeName(Cnt) & \":\" & CStr(acc)\n",
        "End Function\n",
    ))
    .expect("class parses");
    let main_mod = parse_module(concat!(
        "Dim ModCnt As Integer\n",
        "Function Main() As String\n",
        "    Dim sumMod As Long\n",
        "    For ModCnt = 5 To 1 Step -2\n",
        "        sumMod = sumMod + ModCnt\n",
        "    Next ModCnt\n",
        "    Dim dSum As Double, x As Double\n",
        "    For x = 0.5 To 2 Step 0.5\n",
        "        dSum = dSum + x\n",
        "    Next x\n",
        "    Dim zRuns As Long, z As Long\n",
        "    For z = 1 To 5 Step 0\n",
        "        zRuns = zRuns + 1\n",
        "        If zRuns = 3 Then Exit For\n",
        "    Next z\n",
        "    On Error Resume Next\n",
        "    Dim ov As Integer\n",
        "    For ov = 32766 To 32767\n",
        "    Next ov\n",
        "    Dim ovErr As Long: ovErr = Err.Number\n",
        "    Err.Clear\n",
        "    On Error GoTo 0\n",
        "    Dim c As New Counter\n",
        "    Main = TypeName(ModCnt) & \":\" & CStr(sumMod) & \"|\" & c.RunLoop() & \"|\" & CStr(dSum) & \"|\" & CStr(zRuns) & \"|\" & CStr(ovErr)\n",
        "End Function\n",
    ))
    .expect("main parses");
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "MainMod".to_string(),
            kind: ModuleKind::Standard,
            module: main_mod,
        },
        ParsedModule {
            name: "Counter".to_string(),
            kind: ModuleKind::Class,
            module: class_mod,
        },
    ]);
    let mut interp = Interpreter::new(program);
    assert_eq!(
        interp.run("Main", &[]).expect("runs"),
        Value::String("Integer:9|Integer:6|5|3|6".to_string())
    );
}

#[test]
fn dictionary_default_and_item_indexed_assignment_works_and_stays_indexed() {
    let source = concat!(
        "Function Main() As String\n",
        "    Dim d As Object\n",
        "    Set d = CreateObject(\"Scripting.Dictionary\")\n",
        "    d.CompareMode = 1\n",
        "    Dim i As Long, total As Long\n",
        "    For i = 1 To 2000\n",
        "        Dim k As String\n",
        "        k = \"K\" & CStr(i)\n",
        "        d(k) = i\n",
        "        If d.Exists(\"k\" & CStr(i)) Then\n",
        "            d.Item(\"k\" & CStr(i)) = i * 2\n",
        "        End If\n",
        "    Next i\n",
        "    Dim inner As Object\n",
        "    Set inner = CreateObject(\"Scripting.Dictionary\")\n",
        "    inner.Item(\"nested\") = \"yes\"\n",
        "    Set d.Item(\"child\") = inner\n",
        "    total = d(\"K1\") + d.Item(\"k2000\")\n",
        "    Main = CStr(d.Count) & \":\" & CStr(total) & \":\" & d(\"child\")(\"nested\")\n",
        "End Function\n",
    );
    let program = Program::from_source(source).expect("parses");
    let mut interp = Interpreter::with_limits(
        program,
        ExecutionLimits {
            max_steps: 5_000_000,
            ..ExecutionLimits::default()
        },
    );
    interp.enable_object_model();
    interp.enable_default_object_factories();
    assert_eq!(
        interp.run("Main", &[]).expect("runs"),
        Value::String("2001:4002:yes".to_string())
    );
}

#[test]
fn parse_assign_or_call_supports_parenthesized_first_arg_and_named_byval() {
    let class_mod = parse_module(concat!(
        "Public Log As String\n",
        "Public Sub Record(ByVal msg As Variant, ByRef bump As Long)\n",
        "    If Len(Log) > 0 Then Log = Log & \";\"\n",
        "    Log = Log & CStr(msg)\n",
        "    bump = bump + 1\n",
        "End Sub\n",
    ))
    .expect("class parses");
    let main_mod = parse_module(concat!(
        "Public Out As String\n",
        "Sub Swap(ByRef a As Long, ByRef b As Long)\n",
        "    Dim t As Long: t = a: a = b: b = t\n",
        "End Sub\n",
        "Sub Capture(ByVal text As String)\n",
        "    Out = text\n",
        "End Sub\n",
        "Sub Mutate(ByRef target As Long, ByRef other As Long)\n",
        "    target = 100\n",
        "    other = 200\n",
        "End Sub\n",
        "Function Main() As String\n",
        "    Dim x As Long, y As Long\n",
        "    x = 1: y = 2\n",
        "    Swap (x), y\n",
        "    Dim a As Long, b As Long\n",
        "    a = 3: b = 4\n",
        "    Capture (a + b) & \"!\"\n",
        "    Dim c As Long: c = 10\n",
        "    Dim rec As New Recorder\n",
        "    rec.Record (a + b) * 2, c\n",
        "    With rec\n",
        "        .Record (a + b) + 1, c\n",
        "    End With\n",
        "    Dim m1 As Long, m2 As Long\n",
        "    m1 = 5: m2 = 6\n",
        "    Mutate target:=ByVal m1, other:=m2\n",
        "    Dim arr(1 To 2) As Long\n",
        "    arr(1) = 42\n",
        "    Main = CStr(x) & \",\" & CStr(y) & \"|\" & Out & \"|\" & rec.Log & \"|\" & CStr(c) & \"|\" & CStr(m1) & \",\" & CStr(m2) & \"|\" & CStr(arr(1))\n",
        "End Function\n",
    ))
    .expect("main parses");
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "MainMod".to_string(),
            kind: ModuleKind::Standard,
            module: main_mod,
        },
        ParsedModule {
            name: "Recorder".to_string(),
            kind: ModuleKind::Class,
            module: class_mod,
        },
    ]);
    let mut interp = Interpreter::new(program);
    assert_eq!(
        interp.run("Main", &[]).expect("runs"),
        Value::String("1,1|7!|14;8|12|5,200|42".to_string())
    );
}

#[test]
fn array_dim_full_i32_range_never_truncates_to_zero_and_redim_overflow_fails_closed() {
    let full = teburu_vba::ArrayDim {
        lower: i32::MIN,
        upper: i32::MAX,
    };
    assert_ne!(full.len(), 0);
    assert_eq!(
        full.len(),
        usize::try_from(4_294_967_296u64).unwrap_or(usize::MAX)
    );
    let empty = teburu_vba::ArrayDim { lower: 5, upper: 4 };
    assert_eq!(empty.len(), 0);

    let source = concat!(
        "Sub Main()\n",
        "    Dim a() As Long\n",
        "    ReDim a(0 To 1000000, 0 To 1000000, 0 To 1000000)\n",
        "End Sub\n",
    );
    let program = Program::from_source(source).expect("parses");
    let mut interp = Interpreter::new(program);
    let err = interp.run("Main", &[]).expect_err("must reject overflow");
    assert!(
        matches!(err, RuntimeError::ArrayLimitExceeded { .. }),
        "expected ArrayLimitExceeded, got {err:?}"
    );
}

#[test]
fn ephemeral_worksheet_pinned_across_calculate_event_callback() {
    let sheet_mod = parse_module(concat!(
        "Private Sub Worksheet_Calculate()\n",
        "    Dim i As Long\n",
        "    For i = 1 To 120\n",
        "        Range(\"A1\").Value = i\n",
        "    Next i\n",
        "    Set GlobalDict = CreateObject(\"Scripting.Dictionary\")\n",
        "    GlobalDict(\"ok\") = \"alive\"\n",
        "End Sub\n",
    ))
    .expect("sheet parses");
    let main_mod = parse_module(concat!(
        "Public GlobalDict As Object\n",
        "Function Main() As String\n",
        "    Sheet1.Calculate\n",
        "    Main = GlobalDict(\"ok\")\n",
        "End Function\n",
    ))
    .expect("main parses");
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "MainMod".to_string(),
            kind: ModuleKind::Standard,
            module: main_mod,
        },
        ParsedModule {
            name: "Sheet1".to_string(),
            kind: ModuleKind::Document,
            module: sheet_mod,
        },
    ]);
    let limits = ExecutionLimits {
        max_objects: 60,
        ..ExecutionLimits::default()
    };
    let mut interp = Interpreter::with_limits(program, limits);
    interp.enable_object_model();
    interp.enable_default_object_factories();
    assert_eq!(
        interp
            .run("Main", &[])
            .expect("GlobalDict must survive release"),
        Value::String("alive".to_string())
    );
}

#[test]
fn apply_value_call_and_assign_indexed_pin_receivers_across_gc() {
    let source = concat!(
        "Public D As Object\n",
        "Public Other As Object\n",
        "Function TriggerGcRow() As Long\n",
        "    Dim i As Long\n",
        "    For i = 1 To 120\n",
        "        Sheet1.Range(\"A1\").Value = i\n",
        "    Next i\n",
        "    TriggerGcRow = 2\n",
        "End Function\n",
        "Function DropDAndTriggerGc() As String\n",
        "    Set D = Nothing\n",
        "    Dim i As Long\n",
        "    For i = 1 To 120\n",
        "        Sheet1.Range(\"A1\").Value = i\n",
        "    Next i\n",
        "    Set Other = CreateObject(\"Scripting.Dictionary\")\n",
        "    Other(\"tag\") = \"safe\"\n",
        "    DropDAndTriggerGc = \"k\"\n",
        "End Function\n",
        "Function Main() As String\n",
        "    Sheet1.Range(\"B3\").Value = 99\n",
        "    Dim cellVal As Long\n",
        "    cellVal = Sheet1.Range(\"B2:C3\")(TriggerGcRow(), 1)\n",
        "    Dim rowAddr As String\n",
        "    rowAddr = Sheet1.Range(\"B2:C3\").Rows(TriggerGcRow()).Address\n",
        "    Set D = CreateObject(\"Scripting.Dictionary\")\n",
        "    D(DropDAndTriggerGc()) = 42\n",
        "    Main = CStr(cellVal) & \"|\" & rowAddr & \"|\" & Other(\"tag\") & \"|\" & CStr(Other.Exists(\"k\"))\n",
        "End Function\n",
    );
    let program = Program::from_source(source).expect("parses");
    let limits = ExecutionLimits {
        max_objects: 60,
        ..ExecutionLimits::default()
    };
    let mut interp = Interpreter::with_limits(program, limits);
    interp.enable_object_model();
    interp.enable_default_object_factories();
    assert_eq!(
        interp.run("Main", &[]).expect("receivers stay pinned"),
        Value::String("99|$B$3:$C$3|safe|False".to_string())
    );
}

#[test]
fn raise_event_pins_arguments_across_arg_eval_and_multiple_sinks() {
    let emitter_mod = parse_module(concat!(
        "Public Event Changed(ByVal r As Object, ByVal n As Long)\n",
        "Public Sub Fire()\n",
        "    RaiseEvent Changed(Sheet1.Range(\"D5\"), TriggerGcVal())\n",
        "End Sub\n",
    ))
    .expect("emitter parses");
    let sink_mod = parse_module(concat!(
        "Public WithEvents Src As Emitter\n",
        "Public Seen As String\n",
        "Private Sub Src_Changed(ByVal r As Object, ByVal n As Long)\n",
        "    Dim i As Long\n",
        "    For i = 1 To 120\n",
        "        Sheet1.Range(\"A1\").Value = i\n",
        "    Next i\n",
        "    Seen = r.Address & \":\" & CStr(n)\n",
        "End Sub\n",
    ))
    .expect("sink parses");
    let main_mod = parse_module(concat!(
        "Public Function TriggerGcVal() As Long\n",
        "    Dim i As Long\n",
        "    For i = 1 To 120\n",
        "        Sheet1.Range(\"A1\").Value = i\n",
        "    Next i\n",
        "    TriggerGcVal = 7\n",
        "End Function\n",
        "Function Main() As String\n",
        "    Dim e As New Emitter\n",
        "    Dim s1 As New Listener\n",
        "    Dim s2 As New Listener\n",
        "    Set s1.Src = e\n",
        "    Set s2.Src = e\n",
        "    e.Fire\n",
        "    Main = s1.Seen & \"|\" & s2.Seen\n",
        "End Function\n",
    ))
    .expect("main parses");
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "MainMod".to_string(),
            kind: ModuleKind::Standard,
            module: main_mod,
        },
        ParsedModule {
            name: "Emitter".to_string(),
            kind: ModuleKind::Class,
            module: emitter_mod,
        },
        ParsedModule {
            name: "Listener".to_string(),
            kind: ModuleKind::Class,
            module: sink_mod,
        },
    ]);
    let limits = ExecutionLimits {
        max_objects: 60,
        ..ExecutionLimits::default()
    };
    let mut interp = Interpreter::with_limits(program, limits);
    interp.enable_object_model();
    assert_eq!(
        interp.run("Main", &[]).expect("RaiseEvent pins args"),
        Value::String("$D$5:7|$D$5:7".to_string())
    );
}

#[test]
fn this_obj_pinned_in_class_initialize_and_properties_prevents_premature_terminate() {
    let class_mod = parse_module(concat!(
        "Private Sub Class_Initialize()\n",
        "    Dim tmp As Object\n",
        "    Set tmp = Me\n",
        "    Set tmp = Nothing\n",
        "    InitSeenTerm = TermCount\n",
        "End Sub\n",
        "Public Property Get SelfCheck() As Long\n",
        "    Set GlobalGuard = Nothing\n",
        "    SelfCheck = TermCount\n",
        "End Property\n",
        "Public Property Let TriggerDrop(ByVal v As Long)\n",
        "    Set GlobalGuard = Nothing\n",
        "    LetSeenTerm = TermCount + v\n",
        "End Property\n",
        "Private Sub Class_Terminate()\n",
        "    TermCount = TermCount + 1\n",
        "End Sub\n",
    ))
    .expect("class parses");
    let main_mod = parse_module(concat!(
        "Public TermCount As Long\n",
        "Public InitSeenTerm As Long\n",
        "Public LetSeenTerm As Long\n",
        "Public GlobalGuard As Object\n",
        "Function Main() As String\n",
        "    Set GlobalGuard = New Guard\n",
        "    Dim getTerm As Long\n",
        "    getTerm = GlobalGuard.SelfCheck\n",
        "    Set GlobalGuard = New Guard\n",
        "    GlobalGuard.TriggerDrop = 0\n",
        "    Main = CStr(InitSeenTerm) & \",\" & CStr(getTerm) & \",\" & CStr(LetSeenTerm)\n",
        "End Function\n",
    ))
    .expect("main parses");
    let program = Program::from_parsed(vec![
        ParsedModule {
            name: "MainMod".to_string(),
            kind: ModuleKind::Standard,
            module: main_mod,
        },
        ParsedModule {
            name: "Guard".to_string(),
            kind: ModuleKind::Class,
            module: class_mod,
        },
    ]);
    let mut interp = Interpreter::new(program);
    assert_eq!(
        interp.run("Main", &[]).expect("Me stays rooted"),
        Value::String("0,0,0".to_string())
    );
}

#[test]
fn streams_readtext_and_skip_handle_u32_overflow_counts() {
    let mut vfs = VirtualFileSystem::sandbox();
    vfs.write("sandbox/lines.txt", b"line1\r\nline2\r\n", false)
        .expect("seed lines");
    let source = concat!(
        "Function Main() As String\n",
        "    Dim s As Object\n",
        "    Set s = CreateObject(\"ADODB.Stream\")\n",
        "    s.Type = 2\n",
        "    s.Charset = \"utf-8\"\n",
        "    s.Open\n",
        "    s.WriteText \"hello\"\n",
        "    s.Position = 0\n",
        "    Dim txt As String\n",
        "    txt = s.ReadText(2147483647)\n",
        "    Dim fso As Object, ts As Object\n",
        "    Set fso = CreateObject(\"Scripting.FileSystemObject\")\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\lines.txt\", 1)\n",
        "    ts.Skip 2147483647\n",
        "    Main = txt & \":\" & CStr(ts.AtEndOfStream)\n",
        "End Function\n",
    );
    let (res, _) = run_main_with_vfs_instance(source, vfs, ExecutionLimits::default());
    assert_eq!(res.expect("runs"), Value::String("hello:True".to_string()));
}
