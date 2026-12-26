//! Security and sandbox adversarial tests: OS-boundary denials, malformed
//! inputs/responses, path/device/symlink-style confinement, deterministic
//! pseudo-fuzzing, resource limits, and no-panic guarantees.

use std::collections::BTreeMap;

use teburu_vba::{
    CapabilityResult, ExecutionLimits, FormResponse, HostServices, Interpreter, MockTransport,
    NetworkPolicy, Program, SandboxHost, Value, VbaSession, VfsError, VfsMountConfig,
    VirtualFileSystem, parse_form_designer, parse_http_url, parse_module,
};

fn run_err(source: &str, function: &str) -> teburu_vba::RuntimeError {
    let program = Program::from_source(source).expect("program");
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.run(function, &[]).expect_err("expected error")
}

#[test]
fn declare_win32_dll_shell_registry_ui_and_com_are_denied() {
    // Running a declared external call is denied deterministically.
    let error = run_err(
        "Private Declare PtrSafe Sub Sleep Lib \"kernel32\" (ByVal ms As Long)\nSub F()\nSleep 1\nEnd Sub\n",
        "F",
    );
    assert_eq!(error.code(), "vba.sandbox.declare_blocked");

    for (source, code) in [
        (
            "Sub F()\nShell \"cmd /c dir\"\nEnd Sub\n",
            "vba.sandbox.shell_blocked",
        ),
        (
            "Sub F()\nSaveSetting \"App\", \"Sec\", \"Key\", \"Val\"\nEnd Sub\n",
            "vba.sandbox.registry_blocked",
        ),
        (
            "Function F() As String\nF = GetSetting(\"App\", \"Sec\", \"Key\")\nEnd Function\n",
            "vba.sandbox.registry_blocked",
        ),
        (
            "Sub F()\nDeleteSetting \"App\", \"Sec\", \"Key\"\nEnd Sub\n",
            "vba.sandbox.registry_blocked",
        ),
        (
            "Sub F()\nSendKeys \"{ENTER}\"\nEnd Sub\n",
            "vba.sandbox.ui_automation_blocked",
        ),
        (
            "Sub F()\nAppActivate \"Notepad\"\nEnd Sub\n",
            "vba.sandbox.ui_automation_blocked",
        ),
        (
            "Sub F()\nDim o As Object\nSet o = CreateObject(\"WScript.Shell\")\nEnd Sub\n",
            "vba.sandbox.createobject_blocked",
        ),
        (
            "Sub F()\nDim o As Object\nSet o = CreateObject(\"MSXML2.XMLHTTP\", \"remote-server\")\nEnd Sub\n",
            "vba.sandbox.createobject_blocked",
        ),
        (
            "Sub F()\nDim o As Object\nSet o = GetObject(\"winmgmts:root\")\nEnd Sub\n",
            "vba.sandbox.getobject_blocked",
        ),
        (
            "Sub F()\nDim o As Object\nSet o = CreateObject(\"Scripting.Shell\")\nEnd Sub\n",
            "vba.sandbox.createobject_blocked",
        ),
    ] {
        let error = run_err(source, "F");
        assert_eq!(error.code(), code, "source: {source}");
    }
}

#[test]
fn dynamic_code_and_unsafe_constructs_do_not_escape() {
    for source in [
        "Function F() As Long\nF = Eval(\"1+1\")\nEnd Function\n",
        "Sub F()\nExecute \"MsgBox 1\"\nEnd Sub\n",
        "Function F() As Long\nF = CallByName(1, \"x\", 0)\nEnd Function\n",
    ] {
        let program = Program::from_source(source);
        if let Ok(program) = program {
            let mut interpreter = Interpreter::with_host(
                program,
                ExecutionLimits::default(),
                Box::new(SandboxHost::new()),
            );
            // Unknown builtins fail as catchable or typed errors, never execute ambient code.
            let result = interpreter.run("F", &[]);
            if let Err(error) = result {
                assert!(
                    error.code().starts_with("vba."),
                    "unexpected code: {}",
                    error.code()
                );
            }
        }
    }
    // AddressOf parses cleanly so modules remain inspectable, and fails closed
    // statically and at runtime (even under On Error Resume Next).
    let addr_source = concat!(
        "Sub Foo()\nEnd Sub\n",
        "Sub F()\n",
        "    On Error Resume Next\n",
        "    Dim p As Long\n",
        "    p = AddressOf Foo\n",
        "End Sub\n",
    );
    let parsed = parse_module(addr_source).expect("AddressOf parses");
    let index = teburu_vba::SymbolIndex::from_parsed(&[teburu_vba::ParsedModule {
        name: "Module1".to_string(),
        kind: teburu_vba::ModuleKind::Standard,
        module: parsed,
    }]);
    assert!(
        index
            .diagnostics
            .iter()
            .any(|diag| diag.code == "vba.sandbox.address_of_blocked"),
        "expected static address_of_blocked diagnostic, got {:?}",
        index.diagnostics
    );
    let error = run_err(addr_source, "F");
    assert_eq!(error.code(), "vba.sandbox.address_of_blocked");
    assert!(parse_module("Sub F()\nDim p As Long\np = AddressOf 123\nEnd Sub\n").is_err());
    assert!(parse_module("Sub F()\n").is_err());
}

#[test]
fn vfs_hostile_path_forms_never_escape_or_panic() {
    let mut vfs = VirtualFileSystem::sandbox();
    vfs.write("sandbox/ok.txt", b"ok", false).unwrap();
    let hostile = [
        "sandbox/../../../../etc/passwd",
        "sandbox/%2e%2e/secret",
        "sandbox/....//secret",
        "sandbox/.. /secret",
        "sandbox/ . . /secret",
        "sandbox/\\..\\secret",
        "sandbox/sub/../../../secret",
        "sandbox/../sandbox/ok.txt",
        "sandbox/ok.txt::$DATA",
        "sandbox/ok.txt:Zone.Identifier",
        "sandbox/\\\\?\\C:\\secret",
        "sandbox/\\\\.\\PhysicalDrive0",
        "sandbox/CON.txt",
        "sandbox/PRN",
        "sandbox/AUX.tar.gz",
        "sandbox/NUL.",
        "sandbox/COM9",
        "sandbox/LPT1.log",
        "sandbox/trailing.",
        "sandbox/trailing ",
        "sandbox/\u{0000}null",
        "sandbox/\\u{202e}txt.exe",
        "\\\\server\\share\\file",
        "C:\\Windows\\System32\\config\\SAM",
        "/etc/shadow",
    ];
    for path in hostile {
        let result = vfs.read(path);
        assert!(result.is_err(), "hostile path accepted: {path:?}");
    }
    // Wildly long path rejected deterministically.
    let long = format!("sandbox/{}", "a".repeat(5000));
    assert!(matches!(vfs.read(&long), Err(VfsError::InvalidPath(_))));
    // Correct path still intact and unaffected by hostile attempts.
    assert_eq!(vfs.read("sandbox/ok.txt").unwrap(), b"ok");
    // Symlink-style intermediate components do not exist in the VFS; nothing
    // can be followed outside a mount.
    assert!(vfs.read("sandbox/link/secret").is_err());
}

#[test]
fn vfs_read_only_and_symlink_style_alias_paths_are_confined() {
    let mut vfs = VirtualFileSystem::new()
        .with_mount(VfsMountConfig::new("public").case_insensitive(true))
        .with_mount(VfsMountConfig::new("private").read_only(true));
    vfs.write("public/a.txt", b"public", false).unwrap();
    assert_eq!(vfs.read("public/a.txt").unwrap(), b"public");
    assert!(matches!(
        vfs.write("private/b.txt", b"private", false),
        Err(VfsError::ReadOnly(_))
    ));
    assert!(matches!(
        vfs.remove_file("private/b.txt"),
        Err(VfsError::ReadOnly(_))
    ));
    assert!(matches!(
        vfs.create_dir("private/dir"),
        Err(VfsError::ReadOnly(_))
    ));
    // Directory aliases by case are the same directory.
    vfs.create_dir("public/Dir").unwrap();
    assert!(vfs.exists("public/dir").unwrap());
    // Cannot rename across mounts (fails without moving either file).
    assert!(vfs.rename("public/a.txt", "private/a.txt").is_err());
    assert_eq!(vfs.read("public/a.txt").unwrap(), b"public");
}

#[test]
fn malformed_form_and_capability_responses_are_rejected_atomically() {
    let designer = "VERSION 5.00\r\nBegin {G} F\r\n   Begin {G} TextBox\r\n      Name = \"Qty\"\r\n      ValueType = Integer\r\n      Required = True\r\n   End\r\nEnd\r\n";
    let definition = parse_form_designer("F", designer.as_bytes()).unwrap();
    for values in [
        BTreeMap::from([("Qty".to_string(), "not-int".to_string())]),
        BTreeMap::from([("Qty".to_string(), "1e999".to_string())]),
        BTreeMap::from([("Qty".to_string(), "".to_string())]),
        BTreeMap::from([
            ("Other".to_string(), "1".to_string()),
            ("Qty".to_string(), "1".to_string()),
        ]),
    ] {
        let response = FormResponse {
            values,
            cancelled: false,
        };
        assert!(teburu_vba::validate_form_response(&definition.spec, &response).is_err());
    }
    let oversized = FormResponse {
        values: BTreeMap::from([("Qty".to_string(), "1".repeat(5000))]),
        cancelled: false,
    };
    assert!(teburu_vba::validate_form_response(&definition.spec, &oversized).is_err());
}

#[test]
fn capability_kind_mismatches_and_malformed_results_never_panic() {
    let request_kinds = [
        teburu_vba::CapabilityKind::Vfs(teburu_vba::VfsOperation::Read {
            path: "sandbox/x".to_string(),
        }),
        teburu_vba::CapabilityKind::Http(teburu_vba::HttpRequest::get("https://example.com/")),
        teburu_vba::CapabilityKind::EnvironmentLookup {
            name: "X".to_string(),
        },
        teburu_vba::CapabilityKind::Clipboard(teburu_vba::ClipboardOperation::ReadText),
    ];
    let results = [
        CapabilityResult::Vfs(teburu_vba::VfsResult::Data(vec![])),
        CapabilityResult::Http(teburu_vba::HttpResponse {
            status: 500,
            headers: BTreeMap::new(),
            body: Vec::new(),
            final_url: None,
        }),
        CapabilityResult::Environment(None),
        CapabilityResult::Clipboard(Default::default()),
        CapabilityResult::Denied {
            code: "x".to_string(),
            detail: "y".to_string(),
        },
        CapabilityResult::Failed {
            detail: "boom".to_string(),
        },
        CapabilityResult::Timeout {
            detail: "late".to_string(),
        },
        CapabilityResult::Cancelled,
    ];
    // Cross-product should never panic; success kinds must line up exactly.
    for kind in &request_kinds {
        for result in &results {
            let matches = result.matches_kind(kind);
            if result.is_failure() {
                assert!(matches);
            } else {
                let same_family = matches!(
                    (kind, result),
                    (teburu_vba::CapabilityKind::Vfs(_), CapabilityResult::Vfs(_))
                        | (
                            teburu_vba::CapabilityKind::Http(_),
                            CapabilityResult::Http(_)
                        )
                        | (
                            teburu_vba::CapabilityKind::EnvironmentLookup { .. },
                            CapabilityResult::Environment(_)
                        )
                        | (
                            teburu_vba::CapabilityKind::Clipboard(_),
                            CapabilityResult::Clipboard(_)
                        )
                );
                assert_eq!(matches, same_family);
            }
        }
    }
}

#[test]
fn url_and_form_fuzz_never_panics_and_is_deterministic() {
    let alphabet: Vec<char> = "abcXYZ019:/?#@[]%.\\- _\r\n\u{0}日本語".chars().collect();
    let mut state = 0xC0FF_EE00_1234_5678u64;
    for iteration in 0..500 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let length = (iteration * 7) % 80 + 1;
        let mut text = String::new();
        for _ in 0..length {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            text.push(alphabet[(state as usize) % alphabet.len()]);
        }
        let first = parse_http_url(&text);
        let second = parse_http_url(&text);
        assert_eq!(first, second, "parse must be deterministic");
        let form_a = parse_form_designer("F", text.as_bytes());
        let form_b = parse_form_designer("F", text.as_bytes());
        assert_eq!(
            form_a.as_ref().map(|def| &def.spec),
            form_b.as_ref().map(|def| &def.spec)
        );
        // Random bytes into the designer parser never panic.
        let bytes: Vec<u8> = text.bytes().map(|byte| byte.wrapping_mul(31)).collect();
        let _ = parse_form_designer("G", &bytes);
    }
}

#[test]
fn vfs_operation_fuzz_never_panics_and_keeps_mounts_confined() {
    let mut vfs = VirtualFileSystem::new()
        .with_mount(VfsMountConfig::new("a"))
        .with_mount(VfsMountConfig::new("b").read_only(true));
    let paths = [
        "a/x",
        "a/y/z",
        "b/x",
        "../x",
        "a/../b",
        "",
        ".",
        "a/.",
        "a//x",
        "a/\\x",
        "a/CON",
        "a/\u{0}",
        &"a/".repeat(200),
    ];
    for (index, path) in paths.iter().enumerate() {
        let data = vec![index as u8; index % 32];
        let _ = vfs.write(path, &data, index % 2 == 0);
        let _ = vfs.read(path);
        let _ = vfs.exists(path);
        let _ = vfs.list(path);
        let _ = vfs.create_dir(path);
        let _ = vfs.stat(path);
        let _ = vfs.chdir(path);
        let _ = vfs.rename(path, "a/renamed");
        let _ = vfs.copy_file("a/x", path, false);
        let _ = vfs.remove_file(path);
        let _ = vfs.remove_dir(path);
    }
    // No operation escaped into writing to the read-only mount.
    assert!(!vfs.exists("b/x").unwrap_or(true));
}

#[test]
fn interpreter_fuzz_with_capabilities_and_limits_never_panics() {
    let snippets = [
        "Function F() As Long\nF = InputBox(\"Q\")\nEnd Function\n",
        "Function F() As Long\nOn Error Resume Next\nOpen \"sandbox/x\" For Input As #1\nF = Err.Number\nEnd Function\n",
        "Function F() As String\nF = Environ(\"A\")\nEnd Function\n",
        "Function F() As String\nF = CStr(MsgBox(\"M\"))\nEnd Function\n",
        "Function F() As Long\nDim a() As Long\nReDim a(1 To 100000)\nF = 1\nEnd Function\n",
        "Function F() As String\nF = String$(10000000, \"x\")\nEnd Function\n",
    ];
    for source in snippets {
        if let Ok(program) = Program::from_source(source) {
            for (prompt, clock) in [(None, None), (Some("answer"), Some((100.0, 50.0)))] {
                let mut host = SandboxHost::new().with_default_vfs();
                if let Some(answer) = prompt {
                    host.inputs.push_back(answer.to_string());
                    host.message_responses.push_back(1);
                }
                if let Some((now, timer)) = clock {
                    host.now_serial = Some(now);
                    host.timer_seconds = Some(timer);
                }
                host.accept_messages = true;
                let mut interpreter = Interpreter::with_host(
                    program.clone(),
                    ExecutionLimits {
                        max_steps: 50_000,
                        max_array_cells: 1_000,
                        max_string_bytes: 1_000,
                        ..ExecutionLimits::default()
                    },
                    Box::new(host),
                );
                interpreter.enable_object_model();
                interpreter.enable_default_object_factories();
                let _ = interpreter.run("F", &[]);
            }
        }
    }
}

#[test]
fn network_policy_fuzz_never_panics_and_never_allows_private_by_default() {
    let transport = MockTransport::new().with_default(teburu_vba::MockResponse::ok_text("ok"));
    let mut rt = teburu_vba::NetworkRuntime::new(NetworkPolicy::allow(["*"]), transport);
    let hosts = [
        "127.0.0.1",
        "127.255.255.254",
        "10.255.255.255",
        "172.31.255.255",
        "192.168.0.1",
        "169.254.169.254",
        "0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
        "100.64.0.1",
        "localhost",
        "LOCALHOST.",
        "sub.localhost",
        "[::1]",
        "[fe80::1]",
        "[fc00::1]",
        "[::ffff:10.0.0.1]",
    ];
    for host in hosts {
        let host_text = host.trim_matches(['[', ']']);
        let url = format!("http://{host}/");
        let result = rt.execute(&teburu_vba::HttpRequest::get(&url));
        assert!(result.is_err(), "private target allowed: {url}");
        let error = result.unwrap_err();
        assert!(
            error.code() == "vba.network.private_address_blocked"
                || error.code() == "vba.network.invalid_url",
            "unexpected error for {host_text}: {error}"
        );
    }
    // Requests with malformed headers/URLs never panic.
    for url in [
        "",
        "http://",
        "https:///",
        "https://[::1",
        "https://a@b/",
        "https://a:99999/",
    ] {
        let _ = rt.execute(&teburu_vba::HttpRequest::get(url));
    }
}

#[test]
fn session_rejects_malformed_and_unsolicited_replies_without_mutation() {
    let source = "Function F() As String\nF = InputBox(\"Q\")\nEnd Function\n";
    let mut host = SandboxHost::new();
    host.defer_inputs = true;
    let program = Program::from_source(source).unwrap();
    let interpreter = Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    let mut s = VbaSession::new(interpreter);
    // Unsolicited responses.
    assert_eq!(
        s.resume(teburu_vba::InteractionReply::Input("x".to_string()))
            .unwrap_err()
            .code(),
        "vba.session.not_waiting"
    );
    let outcome = s.start("F", &[]);
    let id = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, .. } => pending.id.clone(),
        other => panic!("{other:?}"),
    };
    let before = s.report().clone();
    for reply in [
        teburu_vba::InteractionReply::Message(1),
        teburu_vba::InteractionReply::Capability(CapabilityResult::Cancelled),
    ] {
        assert_eq!(
            s.resume(reply).unwrap_err().code(),
            "vba.session.mismatched_reply"
        );
        assert_eq!(s.report(), &before);
        assert_eq!(s.pending().unwrap().id, id);
    }
    // Wrong id via typed helper.
    assert_eq!(
        s.provide_input("bogus", "x").unwrap_err().code(),
        "vba.session.mismatched_id"
    );
    assert_eq!(s.report(), &before);
    // Valid reply completes.
    let report = match s.provide_input(&id, "ok").expect("resume") {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("{other:?}"),
    };
    assert_eq!(report.result, Some(Value::String("ok".to_string())));
}

#[test]
fn limits_are_deterministic_and_typed_for_memory_arrays_strings() {
    let program = Program::from_source(
        "Function BigString() As Long\n    Dim s As String\n    s = String(1000, \"x\")\n    BigString = Len(s)\nEnd Function\nFunction BigArray() As Long\n    Dim a() As Long\n    ReDim a(1 To 100)\n    BigArray = 1\nEnd Function\n",
    )
    .unwrap();
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits {
            max_string_bytes: 100,
            max_array_cells: 10,
            ..ExecutionLimits::default()
        },
        Box::new(SandboxHost::new()),
    );
    let error = interpreter.run("BigString", &[]).expect_err("string limit");
    assert_eq!(error.code(), "vba.runtime.string_limit_exceeded");
    let error = interpreter.run("BigArray", &[]).expect_err("array limit");
    assert_eq!(error.code(), "vba.runtime.array_limit_exceeded");

    // Invalid limits (zero) are rejected deterministically before execution.
    let program = Program::from_source("Function F() As Long\nF = 1\nEnd Function\n").unwrap();
    let mut interpreter = Interpreter::with_limits(
        program,
        ExecutionLimits {
            max_steps: 0,
            ..ExecutionLimits::default()
        },
    );
    let error = interpreter.run("F", &[]).expect_err("invalid limits");
    assert_eq!(error.code(), "vba.runtime.invalid_limits");
}

#[test]
fn event_reentrancy_and_depth_stay_bounded_under_adversarial_handlers() {
    // Handler re-enters workbook events by mutating cells repeatedly. The
    // automatic event guard suppresses nested dispatch instead of recursing.
    let program = Program::from_parsed(vec![
        teburu_vba::ParsedModule {
            name: "Sheet1".to_string(),
            kind: teburu_vba::ModuleKind::Document,
            module: parse_module(
                "Public Hits As Long\nPrivate Sub Worksheet_Change(ByVal Target As Range)\n    Hits = Hits + 1\n    Sheet1.Range(\"B1\").Value = 1\n    Sheet1.Range(\"C1\").ClearContents\nEnd Sub\n",
            )
            .unwrap(),
        },
        teburu_vba::ParsedModule {
            name: "Module1".to_string(),
            kind: teburu_vba::ModuleKind::Standard,
            module: parse_module("Sub Fire()\n    Sheet1.Range(\"A1\").Value = 1\nEnd Sub\n")
                .unwrap(),
        },
    ]);
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(SandboxHost::new()),
    );
    interpreter.enable_object_model();
    interpreter.run("Fire", &[]).expect("no stack overflow");
    assert_eq!(interpreter.current_event_depth(), 0);
    assert_eq!(interpreter.last_event_report().unwrap().handlers.len(), 1);
}

#[test]
fn sandbox_host_default_denies_all_capabilities() {
    let mut host = SandboxHost::new();
    let requests = [
        teburu_vba::CapabilityRequest::new(
            "req-1",
            teburu_vba::CapabilityKind::Vfs(teburu_vba::VfsOperation::Read {
                path: "sandbox/x".to_string(),
            }),
        ),
        teburu_vba::CapabilityRequest::new(
            "req-2",
            teburu_vba::CapabilityKind::Http(teburu_vba::HttpRequest::get("https://example.com/")),
        ),
        teburu_vba::CapabilityRequest::new(
            "req-3",
            teburu_vba::CapabilityKind::EnvironmentLookup {
                name: "HOME".to_string(),
            },
        ),
        teburu_vba::CapabilityRequest::new(
            "req-4",
            teburu_vba::CapabilityKind::FilePicker(teburu_vba::FilePickerRequest {
                mode: teburu_vba::FilePickerMode::Open,
                title: String::new(),
                initial_dir: None,
                media_types: Vec::new(),
                multi_select: false,
                max_bytes: None,
            }),
        ),
        teburu_vba::CapabilityRequest::new(
            "req-5",
            teburu_vba::CapabilityKind::HostObject(teburu_vba::HostObjectRequest {
                prog_id: "Evil.Object".to_string(),
                arguments: Vec::new(),
            }),
        ),
    ];
    for request in requests {
        let reply = host.resolve_capability(&request);
        assert!(
            matches!(reply, teburu_vba::HostReply::Denied { .. }),
            "default sandbox should deny {}: {reply:?}",
            request.kind_name()
        );
    }
}
