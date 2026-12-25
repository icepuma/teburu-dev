//! Regression tests for v0.5.0-compatible security, quota, correctness,
//! batching, arena/dictionary, and additive API fixes in `teburu-vba`.

use std::collections::BTreeMap;
use std::panic::UnwindSafe;

use teburu_core::document::WorkbookDocument;
use teburu_core::{
    Cell, CellAddr, CellEdit, CellValue, DocumentEdit, Limits, Package, RangeRef, Sheet, SheetId,
    SheetKind, SheetName, Workbook, WorkbookId,
};
use teburu_vba::{
    DocumentWorkbookHost, ExecutionLimits, HttpRequest, Interpreter, MockResponse, MockTransport,
    ModuleKind, NetworkError, NetworkPolicy, NetworkRuntime, ParsedModule, Program, RuntimeError,
    RuntimeWorkbookHost, SandboxHost, Value, VbaSession, VfsError, VfsMountConfig, VfsQuotas,
    VirtualFileSystem, WorkbookEvent, WorkbookHost, parse_module,
};

fn compile_source(source: &str) -> Program {
    Program::from_source(source).expect("VBA source compiles")
}

fn run_main(source: &str) -> Value {
    let program = compile_source(source);
    let mut interp = Interpreter::new(program);
    interp.enable_object_model();
    interp.enable_default_object_factories();
    interp.run("Main", &[]).expect("Main succeeds")
}

fn run_main_with_limits(source: &str, limits: ExecutionLimits) -> Result<Value, RuntimeError> {
    let program = compile_source(source);
    let mut interp = Interpreter::with_limits(program, limits);
    interp.enable_object_model();
    interp.enable_default_object_factories();
    interp.run("Main", &[])
}

fn run_main_with_vfs(source: &str, limits: ExecutionLimits) -> Result<Value, RuntimeError> {
    let program = compile_source(source);
    let host = SandboxHost::new().with_vfs(VirtualFileSystem::sandbox());
    let mut interp = Interpreter::with_host(program, limits, Box::new(host));
    interp.enable_object_model();
    interp.enable_default_object_factories();
    interp.run("Main", &[])
}

fn sample_document() -> WorkbookDocument {
    let workbook_id = WorkbookId::derive(&[b"vba-audit-regression"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut workbook = Workbook::new(workbook_id);
    workbook
        .add_sheet(Sheet::new(
            sheet_id.clone(),
            SheetName::new("Sheet1").expect("sheet name"),
            SheetKind::Worksheet,
        ))
        .expect("sheet");
    let package = Package::from_parts(Vec::new(), None).expect("package");
    let mut doc = WorkbookDocument::new(package, workbook, Limits::default()).expect("document");
    doc.apply_edit(DocumentEdit {
        sheet: sheet_id.clone(),
        addr: CellAddr::parse_a1("A1").expect("A1"),
        edit: CellEdit::SetValue(CellValue::Number(10.0)),
    })
    .expect("set A1");
    doc.apply_edit(DocumentEdit {
        sheet: sheet_id,
        addr: CellAddr::parse_a1("B1").expect("B1"),
        edit: CellEdit::SetFormula(teburu_core::Formula::normal("=A1*2")),
    })
    .expect("set B1");
    doc
}

#[test]
fn network_redirects_enforce_ports_and_strip_sensitive_headers() {
    // Default port policy blocks redirect to non-80/443 port.
    let bad_port = MockTransport::new().with_route(
        "GET",
        "https://example.com/start",
        MockResponse::Respond {
            status: 302,
            headers: BTreeMap::from([(
                "Location".to_string(),
                "https://example.com:8443/next".to_string(),
            )]),
            body: Vec::new(),
        },
    );
    let mut rt = NetworkRuntime::new(
        NetworkPolicy::allow(["example.com"]).with_redirects(true, 3),
        bad_port,
    );
    let follow = |url: &str| HttpRequest {
        follow_redirects: true,
        ..HttpRequest::get(url)
    };
    let err = rt
        .execute(&follow("https://example.com/start"))
        .expect_err("redirect to disallowed port must fail");
    assert_eq!(err.code(), "vba.network.port_not_allowed");

    // Explicit allowed_ports also enforced on redirect hop.
    let disallowed_default_port = MockTransport::new().with_route(
        "GET",
        "https://example.com:8443/start",
        MockResponse::Respond {
            status: 302,
            headers: BTreeMap::from([(
                "Location".to_string(),
                "https://example.com/default-port".to_string(),
            )]),
            body: Vec::new(),
        },
    );
    let mut rt_ports = NetworkRuntime::new(
        NetworkPolicy {
            allowed_ports: vec![8443],
            ..NetworkPolicy::allow(["example.com"]).with_redirects(true, 3)
        },
        disallowed_default_port,
    );
    let err = rt_ports
        .execute(&follow("https://example.com:8443/start"))
        .expect_err("redirect to port 443 blocked when only 8443 is allowed");
    assert_eq!(err.code(), "vba.network.port_not_allowed");

    // Redirect loop detection normalizes scheme, host case, default port, and fragment.
    let loop_transport = MockTransport::new()
        .with_route(
            "GET",
            "https://example.com/start",
            MockResponse::Respond {
                status: 302,
                headers: BTreeMap::from([(
                    "Location".to_string(),
                    "HTTPS://EXAMPLE.COM:443/start#frag".to_string(),
                )]),
                body: Vec::new(),
            },
        )
        .with_default(MockResponse::ok_text("should not hit"));
    let mut rt_loop = NetworkRuntime::new(
        NetworkPolicy::allow(["example.com"]).with_redirects(true, 5),
        loop_transport,
    );
    let err = rt_loop
        .execute(&follow("https://example.com/start"))
        .expect_err("normalized redirect loop must stop");
    assert_eq!(err.code(), "vba.network.too_many_redirects");

    // Redirect to hostname resolving to private address stays blocked.
    let dns_rebind = MockTransport::new()
        .with_addresses("evil.example.com", ["10.0.0.1".parse().unwrap()])
        .with_route(
            "GET",
            "https://example.com/start",
            MockResponse::Respond {
                status: 302,
                headers: BTreeMap::from([(
                    "Location".to_string(),
                    "https://evil.example.com/secret".to_string(),
                )]),
                body: Vec::new(),
            },
        );
    let mut rt_dns = NetworkRuntime::new(
        NetworkPolicy::allow(["example.com", "*.example.com"]).with_redirects(true, 3),
        dns_rebind,
    );
    let err = rt_dns
        .execute(&follow("https://example.com/start"))
        .expect_err("redirect resolving to private IP must be blocked");
    assert_eq!(err.code(), "vba.network.private_address_blocked");
}

#[test]
fn network_redirect_header_stripping_exact_assertions() {
    use std::cell::RefCell;
    use std::rc::Rc;

    struct SharedCapture {
        captured: Rc<RefCell<Vec<BTreeMap<String, String>>>>,
        next_location: String,
    }
    impl teburu_vba::Transport for SharedCapture {
        fn send(
            &mut self,
            request: &HttpRequest,
        ) -> Result<teburu_vba::HttpResponse, NetworkError> {
            let first = self.captured.borrow().is_empty();
            self.captured.borrow_mut().push(request.headers.clone());
            if first {
                Ok(teburu_vba::HttpResponse {
                    status: 302,
                    headers: BTreeMap::from([("Location".to_string(), self.next_location.clone())]),
                    body: Vec::new(),
                    final_url: None,
                })
            } else {
                Ok(teburu_vba::HttpResponse {
                    status: 200,
                    headers: BTreeMap::new(),
                    body: b"ok".to_vec(),
                    final_url: None,
                })
            }
        }
        fn resolve(&mut self, _host: &str) -> Result<Vec<std::net::IpAddr>, NetworkError> {
            Ok(vec![std::net::Ipv4Addr::new(93, 184, 215, 14).into()])
        }
    }

    let mut req = HttpRequest {
        follow_redirects: true,
        ..HttpRequest::get("https://example.com/start")
    };
    req.headers
        .insert("Authorization".to_string(), "Bearer secret".to_string());
    req.headers
        .insert("Cookie".to_string(), "sid=abc".to_string());
    req.headers
        .insert("Proxy-Authorization".to_string(), "Basic xyz".to_string());
    req.headers.insert("X-Trace".to_string(), "1".to_string());

    for (location, expect_stripped) in [
        ("HTTPS://EXAMPLE.COM:443/same", false),
        ("HTTP://example.com/downgrade", true),
        ("https://api.example.com/cross-host", true),
        ("https://example.com:8443/cross-port", true),
    ] {
        let captured = Rc::new(RefCell::new(Vec::new()));
        let mut rt = NetworkRuntime::new(
            NetworkPolicy {
                allowed_ports: vec![80, 443, 8443],
                ..NetworkPolicy::allow(["example.com", "*.example.com"]).with_redirects(true, 3)
            },
            SharedCapture {
                captured: Rc::clone(&captured),
                next_location: location.to_string(),
            },
        );
        rt.execute(&req).expect("redirect completes");
        let hops = captured.borrow();
        assert_eq!(hops.len(), 2, "location {location}");
        assert_eq!(hops[1].get("X-Trace").map(String::as_str), Some("1"));
        for header in ["Authorization", "Cookie", "Proxy-Authorization"] {
            assert_eq!(
                hops[1].contains_key(header),
                !expect_stripped,
                "location {location}, header {header}"
            );
        }
    }
}

#[test]
fn file_stream_and_vfs_dir_bounds_enforced() {
    let tight = ExecutionLimits {
        max_string_bytes: 100,
        ..ExecutionLimits::default()
    };

    // Aggregate open-file buffer cap across Write # and Print #.
    let err = run_main_with_vfs(
        concat!(
            "Function Main()\n",
            "    Open \"sandbox/a.txt\" For Output As #1\n",
            "    Open \"sandbox/b.txt\" For Output As #2\n",
            "    Print #1, String(60, \"a\")\n",
            "    Write #2, String(50, \"b\")\n",
            "End Function\n",
        ),
        tight.clone(),
    )
    .expect_err("aggregate open file buffer limit must fail");
    assert_eq!(err.code(), "vba.runtime.string_limit_exceeded");

    // Put # sparse seek beyond limit fails before resizing.
    let err = run_main_with_vfs(
        concat!(
            "Function Main()\n",
            "    Open \"sandbox/bin.dat\" For Binary As #1\n",
            "    Put #1, 120, \"x\"\n",
            "End Function\n",
        ),
        tight,
    )
    .expect_err("Put # past limit must fail");
    assert_eq!(err.code(), "vba.runtime.string_limit_exceeded");

    // TextStream cumulative 1 MiB cap across Write/WriteLine/WriteBlankLines.
    let text_stream_err = run_main_with_vfs(
        concat!(
            "Function Main()\n",
            "    Dim fso As Object, ts As Object, chunk As String\n",
            "    Set fso = CreateObject(\"Scripting.FileSystemObject\")\n",
            "    Set ts = fso.CreateTextFile(\"sandbox/big.txt\", True)\n",
            "    chunk = String(600000, \"a\")\n",
            "    ts.Write chunk\n",
            "    ts.WriteLine chunk\n",
            "End Function\n",
        ),
        ExecutionLimits::default(),
    )
    .expect_err("TextStream cumulative 1 MiB cap must fail");
    assert!(
        matches!(text_stream_err, RuntimeError::Vba { number: 7, .. }),
        "{text_stream_err:?}"
    );

    // ADODB.Stream cumulative 1 MiB cap across WriteText (UTF-16) and Write.
    let ado_text_err = run_main(concat!(
        "Function Main()\n",
        "    Dim st As Object, chunk As String\n",
        "    On Error Resume Next\n",
        "    Set st = CreateObject(\"ADODB.Stream\")\n",
        "    st.Type = 2\n",
        "    st.Charset = \"utf-16\"\n",
        "    chunk = String(300000, \"a\")\n",
        "    st.WriteText chunk\n",
        "    st.WriteText chunk\n",
        "    Main = Err.Number\n",
        "End Function\n",
    ));
    assert_eq!(ado_text_err, Value::Long(7));

    let ado_write_err = run_main(concat!(
        "Function Main()\n",
        "    Dim st As Object, chunk As String\n",
        "    On Error Resume Next\n",
        "    Set st = CreateObject(\"ADODB.Stream\")\n",
        "    st.Type = 1\n",
        "    chunk = String(600000, \"a\")\n",
        "    st.Write chunk\n",
        "    st.Write chunk\n",
        "    Main = Err.Number\n",
        "End Function\n",
    ));
    assert_eq!(ado_write_err, Value::Long(7));

    let ado_array_err = run_main(concat!(
        "Function Main()\n",
        "    Dim st As Object, arr() As Byte\n",
        "    On Error Resume Next\n",
        "    Set st = CreateObject(\"ADODB.Stream\")\n",
        "    st.Type = 1\n",
        "    st.Write String(1048570, \"a\")\n",
        "    ReDim arr(10)\n",
        "    st.Write arr\n",
        "    Main = Err.Number\n",
        "End Function\n",
    ));
    assert_eq!(ado_array_err, Value::Long(7));

    // VFS directory count quota reuses max_files without changing VfsQuotas.
    let mut vfs =
        VirtualFileSystem::new().with_mount(VfsMountConfig::new("q").with_quotas(VfsQuotas {
            max_file_bytes: 1024,
            max_files: 2,
            max_total_bytes: 4096,
        }));
    vfs.create_dir("q/d1").expect("d1");
    vfs.create_dir("q/d2").expect("d2");
    assert_eq!(
        vfs.create_dir("q/d3"),
        Err(VfsError::TooManyFiles { limit: 2 })
    );
}

#[test]
fn document_host_batches_edits_and_preserves_clear_styles() {
    let workbook_id = WorkbookId::derive(&[b"vba-audit-styled-clear"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let styled_addr = CellAddr::parse_a1("C1").expect("C1");
    let mut sheet = Sheet::new(
        sheet_id.clone(),
        SheetName::new("Sheet1").expect("sheet name"),
        SheetKind::Worksheet,
    );
    sheet.data_mut().insert(
        styled_addr,
        Cell::from_value(CellValue::Number(1.0)).with_style_index(4),
    );
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet).expect("sheet");
    let package = Package::from_parts(Vec::new(), None).expect("package");
    let doc = WorkbookDocument::new(package, workbook, Limits::default()).expect("document");

    let mut host = DocumentWorkbookHost::new(doc);
    let rev0 = host.document().revision().get();
    host.set_range_values(
        "Sheet1",
        CellAddr::parse_a1("A2").expect("A2"),
        &[vec![
            CellValue::Number(1.0),
            CellValue::Number(2.0),
            CellValue::Number(3.0),
        ]],
    )
    .expect("batch values");
    assert_eq!(host.document().revision().get(), rev0 + 3);

    let rev1 = host.document().revision().get();
    host.set_range_formulas(
        "Sheet1",
        CellAddr::parse_a1("A3").expect("A3"),
        &[vec![
            "=1+1".to_string(),
            "=2+2".to_string(),
            "=3+3".to_string(),
        ]],
    )
    .expect("batch formulas");
    assert_eq!(host.document().revision().get(), rev1 + 3);

    let rev2 = host.document().revision().get();
    host.clear_range(
        "Sheet1",
        RangeRef::from_addrs(
            CellAddr::parse_a1("C1").expect("C1"),
            CellAddr::parse_a1("C2").expect("C2"),
        )
        .expect("range"),
        false,
    )
    .expect("batch clear contents");
    assert_eq!(host.document().revision().get(), rev2 + 2);
    assert_eq!(
        host.document()
            .cell(&sheet_id, styled_addr)
            .and_then(Cell::style_index),
        Some(4)
    );

    let rev3 = host.document().revision().get();
    let xfd1 = CellAddr::parse_a1("XFD1").expect("XFD1");
    assert!(
        host.set_range_values(
            "Sheet1",
            xfd1,
            &[vec![CellValue::Number(1.0), CellValue::Number(2.0)]],
        )
        .is_err()
    );
    assert!(host.document().cell(&sheet_id, xfd1).is_none());
    assert_eq!(host.document().revision().get(), rev3);

    host.clear_range(
        "Sheet1",
        RangeRef::from_addrs(styled_addr, styled_addr).expect("range"),
        true,
    )
    .expect("clear formats removes cell");
    assert!(host.document().cell(&sheet_id, styled_addr).is_none());
}

#[test]
fn runtime_host_stays_send_unwind_safe_and_batches_mixed_formulas_in_manual_mode() {
    fn assert_send_unwind_safe<T: Send + UnwindSafe>() {}
    assert_send_unwind_safe::<RuntimeWorkbookHost>();

    let mut host = RuntimeWorkbookHost::new(sample_document());
    host.recalculate().expect("initial eval");
    host.set_calculation_mode("manual").expect("manual");
    let program = compile_source(concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"A2:D2\").Formula = Array(\"=A1+1\", \"=A1+2\", \"plain\", \"=A1+4\")\n",
        "    Main = CStr(Sheet1.Range(\"A2\").Value) & \"|\" & CStr(Sheet1.Range(\"B2\").Value) & \"|\" & CStr(Sheet1.Range(\"C2\").Value) & \"|\" & CStr(Sheet1.Range(\"D2\").Value)\n",
        "End Function\n",
    ));
    let mut interp = Interpreter::new(program);
    interp.set_workbook_host(Box::new(host));
    let value = interp.run("Main", &[]).expect("manual batched write");
    assert_eq!(value, Value::String("11|12|plain|14".to_string()));
}

#[test]
fn host_object_reclamation_and_dictionary_index_work() {
    let tight = ExecutionLimits {
        max_objects: 200,
        ..ExecutionLimits::default()
    };
    let val = run_main_with_limits(
        concat!(
            "Function Main() As Long\n",
            "    Dim i As Long\n",
            "    For i = 1 To 500\n",
            "        Sheet1.Range(\"A1\").Value = i\n",
            "    Next i\n",
            "    Main = Sheet1.Range(\"A1\").Value\n",
            "End Function\n",
        ),
        tight.clone(),
    )
    .expect("reclaimed transient host objects");
    assert_eq!(val, Value::Long(500));

    let dict_val = run_main(concat!(
        "Function Main() As String\n",
        "    Dim d As Object, i As Long\n",
        "    Set d = CreateObject(\"Scripting.Dictionary\")\n",
        "    d.CompareMode = 1\n",
        "    For i = 1 To 1000\n",
        "        d.Add \"Key\" & CStr(i), i\n",
        "    Next i\n",
        "    d.Remove \"key500\"\n",
        "    Main = CStr(d.Count) & \"|\" & CStr(d.Exists(\"KEY1\")) & \"|\" & CStr(d.Exists(\"key500\")) & \"|\" & CStr(d.Item(\"KEY1000\"))\n",
        "End Function\n",
    ));
    assert_eq!(dict_val, Value::String("999|True|False|1000".to_string()));

    // Nested Dictionary -> Dictionary -> Range must stay rooted during GC sweeps.
    let dict_root_val = run_main_with_limits(
        concat!(
            "Function Main() As String\n",
            "    Dim outer As Object, inner As Object, i As Long\n",
            "    Sheet1.Range(\"A1\").Value = \"keep\"\n",
            "    Set outer = CreateObject(\"Scripting.Dictionary\")\n",
            "    Set inner = CreateObject(\"Scripting.Dictionary\")\n",
            "    inner.Add \"r\", Sheet1.Range(\"A1\")\n",
            "    outer.Add \"nested\", inner\n",
            "    Set inner = Nothing\n",
            "    For i = 1 To 500\n",
            "        Range(\"B1\").Value = i\n",
            "    Next i\n",
            "    Main = outer.Item(\"nested\").Item(\"r\").Address & \"|\" & CStr(outer.Item(\"nested\").Item(\"r\").Value)\n",
            "End Function\n",
        ),
        tight,
    )
    .expect("Range rooted inside nested Dictionary survives sweep");
    assert_eq!(dict_root_val, Value::String("$A$1|keep".to_string()));
}

#[test]
fn current_region_anchors_and_expands_upward_and_diagonally() {
    let source = concat!(
        "Function Main() As String\n",
        "    Sheet1.Range(\"A1\").Value = 1\n",
        "    Sheet1.Range(\"D10\").Value = 2\n",
        "    Sheet1.Range(\"E10\").Value = 3\n",
        "    Sheet1.Range(\"D11\").Value = 4\n",
        "    Sheet1.Range(\"E12\").Value = 5\n",
        "    Sheet1.Range(\"B2\").Value = 6\n",
        "    Sheet1.Range(\"C3\").Value = 7\n",
        "    Main = Sheet1.Range(\"D10\").CurrentRegion.Address & \"|\" & Sheet1.Range(\"E12\").CurrentRegion.Address & \"|\" & Sheet1.Range(\"A1\").CurrentRegion.Address\n",
        "End Function\n",
    );
    assert_eq!(
        run_main(source),
        Value::String("$D$10:$E$12|$D$10:$E$12|$A$1:$C$3".to_string())
    );
}

#[test]
fn additive_hooks_set_mount_read_only_and_trigger_event_with_args() {
    let mut vfs = VirtualFileSystem::sandbox();
    assert!(vfs.set_mount_read_only("SANDBOX", true));
    assert!(matches!(
        vfs.write("sandbox/a.txt", b"hi", false),
        Err(VfsError::ReadOnly(_))
    ));
    assert!(vfs.set_mount_read_only("sandbox", false));
    assert_eq!(vfs.write("sandbox/a.txt", b"hi", false), Ok(2));
    assert!(!vfs.set_mount_read_only("missing", true));

    let program = Program::from_parsed(vec![ParsedModule {
        name: "ThisWorkbook".to_string(),
        kind: ModuleKind::Document,
        module: parse_module(concat!(
            "Public Captured As String\n",
            "Public Sub MyEvent(ByVal x As Long, ByVal y As String)\n",
            "    Captured = CStr(x) & \":\" & y\n",
            "End Sub\n",
            "Public Sub Ping()\n",
            "    Captured = \"ping\"\n",
            "End Sub\n",
            "Public Function ReadCaptured() As String\n",
            "    ReadCaptured = Captured\n",
            "End Function\n",
        ))
        .expect("parses"),
    }]);
    let mut session = VbaSession::new(Interpreter::new(program));
    let outcome = session.trigger_event_with_args(
        WorkbookEvent::Custom {
            name: "MyEvent".to_string(),
        },
        &[Value::Long(7), Value::String("ok".to_string())],
    );
    assert!(outcome.is_completed(), "{outcome:?}");
    let captured = session
        .interpreter_mut()
        .run("ThisWorkbook.ReadCaptured", &[])
        .expect("read captured");
    assert_eq!(captured, Value::String("7:ok".to_string()));

    let outcome = session.trigger_event(WorkbookEvent::Custom {
        name: "Ping".to_string(),
    });
    assert!(outcome.is_completed(), "{outcome:?}");
    let captured = session
        .interpreter_mut()
        .run("ThisWorkbook.ReadCaptured", &[])
        .expect("read ping");
    assert_eq!(captured, Value::String("ping".to_string()));
}
