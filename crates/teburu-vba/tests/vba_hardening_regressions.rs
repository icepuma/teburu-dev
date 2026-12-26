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
