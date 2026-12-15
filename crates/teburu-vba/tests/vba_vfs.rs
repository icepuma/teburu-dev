//! VFS capability tests: confinement, quotas, read-only mounts, case rules,
//! file statements, `Scripting.FileSystemObject`, `ADODB.Stream`, effects, and
//! resumable capability suspension.

use teburu_vba::{
    CapabilityResult, ExecutionLimits, FileEffectKind, HostReply, HostServices, Interpreter,
    Program, SandboxHost, Value, VbaSession, VfsError, VfsMountConfig, VfsOperation, VfsQuotas,
    VfsResult, VirtualFileSystem,
};

fn run_files(
    source: &str,
    function: &str,
    host: SandboxHost,
) -> Result<Value, teburu_vba::RuntimeError> {
    let program = Program::from_source(source).expect("program");
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    interpreter.run(function, &[])
}

fn run_value(source: &str, function: &str, host: SandboxHost) -> Value {
    match run_files(source, function, host) {
        Ok(value) => value,
        Err(error) => panic!("run failed: {error}"),
    }
}

#[test]
fn vfs_confinement_rejects_traversal_absolute_device_and_stream_paths() {
    let mut vfs = VirtualFileSystem::sandbox();
    vfs.write("sandbox/a.txt", b"data", false).unwrap();
    for bad in [
        "..",
        "../secret",
        "sandbox/../secret",
        "sandbox/..\\secret",
        "/etc/passwd",
        "\\windows\\system32",
        "C:/secret",
        "sandbox/C:/secret",
        "\\\\server\\share\\file",
        "\\\\?\\C:\\secret",
        "sandbox/CON",
        "sandbox/nul.txt",
        "sandbox/COM1",
        "sandbox/a.txt:stream",
        "sandbox/\0bad",
    ] {
        let error = vfs
            .read(bad)
            .expect_err(&format!("path should be rejected: {bad}"));
        assert_eq!(error.code(), "vba.vfs.invalid_path", "path {bad}");
    }
    // Valid nested paths and duplicate separators normalize.
    vfs.create_dir("sandbox/sub").unwrap();
    vfs.write("sandbox\\sub\\\\b.txt", b"ok", false).unwrap();
    assert_eq!(vfs.read("sandbox/sub/b.txt").unwrap(), b"ok");
}

#[test]
fn vfs_vba_open_traversal_maps_to_vba_error_52() {
    let source = concat!(
        "Function F() As Long\n",
        "    On Error Resume Next\n",
        "    Open \"..\\\\escape.txt\" For Output As #1\n",
        "    F = Err.Number\n",
        "End Function\n",
    );
    let value = run_value(source, "F", SandboxHost::new().with_default_vfs());
    assert_eq!(value, Value::Long(52));
}

#[test]
fn vfs_unknown_mount_and_missing_files_map_to_vba_errors() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim e1 As Long, e2 As Long, e3 As Long\n",
        "    On Error Resume Next\n",
        "    Open \"nope\\\\x.txt\" For Input As #1\n",
        "    e1 = Err.Number\n",
        "    Err.Clear\n",
        "    Open \"sandbox\\\\missing.txt\" For Input As #2\n",
        "    e2 = Err.Number\n",
        "    Err.Clear\n",
        "    Kill \"sandbox\\\\missing.txt\"\n",
        "    e3 = Err.Number\n",
        "    F = CStr(e1) & \",\" & CStr(e2) & \",\" & CStr(e3)\n",
        "End Function\n",
    );
    let value = run_value(source, "F", SandboxHost::new().with_default_vfs());
    assert_eq!(value, Value::String("53,53,53".to_string()));
}

#[test]
fn vfs_read_only_mount_rejects_mutation() {
    let vfs = VirtualFileSystem::new()
        .with_mount(VfsMountConfig::new("ro").read_only(true))
        .with_mount(VfsMountConfig::new("rw"));
    let mut vfs = vfs;
    vfs.write("ro/seed.txt", b"seed", false)
        .expect_err("read-only");
    let host = SandboxHost::new().with_vfs(vfs);
    let source = concat!(
        "Function F() As String\n",
        "    Dim e As Long\n",
        "    On Error Resume Next\n",
        "    Open \"ro\\\\new.txt\" For Output As #1\n",
        "    Print #1, \"x\"\n",
        "    Close #1\n",
        "    F = CStr(Err.Number)\n",
        "End Function\n",
    );
    let value = run_value(source, "F", host);
    assert_eq!(value, Value::String("70".to_string()));
}

#[test]
fn vfs_quotas_file_size_count_and_total_bytes() {
    let quotas = VfsQuotas {
        max_file_bytes: 10,
        max_files: 2,
        max_total_bytes: 15,
    };
    let mut vfs =
        VirtualFileSystem::new().with_mount(VfsMountConfig::new("sandbox").with_quotas(quotas));
    // File size quota.
    let err = vfs
        .write("sandbox/big.txt", b"0123456789A", false)
        .unwrap_err();
    assert!(matches!(err, VfsError::FileTooLarge { .. }));
    // Total bytes quota.
    vfs.write("sandbox/a.txt", b"12345678", false).unwrap();
    let err = vfs.write("sandbox/b.txt", b"12345678", false).unwrap_err();
    assert!(matches!(err, VfsError::QuotaExceeded { .. }));
    // File count quota.
    vfs.write("sandbox/b.txt", b"123", false).unwrap();
    let err = vfs.write("sandbox/c.txt", b"1", false).unwrap_err();
    assert!(matches!(err, VfsError::TooManyFiles { limit: 2 }));
    // Atomic: failed writes did not alter files.
    assert_eq!(vfs.read("sandbox/a.txt").unwrap(), b"12345678");
    assert!(!vfs.exists("sandbox/c.txt").unwrap());
}

#[test]
fn vfs_quota_via_vba_reports_disk_full_error_61() {
    let quotas = VfsQuotas {
        max_file_bytes: 4,
        max_files: 8,
        max_total_bytes: 64,
    };
    let host = SandboxHost::new().with_vfs(
        VirtualFileSystem::new().with_mount(VfsMountConfig::new("sandbox").with_quotas(quotas)),
    );
    let source = concat!(
        "Function F() As Long\n",
        "    On Error Resume Next\n",
        "    Open \"sandbox\\\\big.txt\" For Output As #1\n",
        "    Print #1, \"123456789\"\n",
        "    Close #1\n",
        "    F = Err.Number\n",
        "End Function\n",
    );
    assert_eq!(run_value(source, "F", host), Value::Long(61));
}

#[test]
fn vfs_case_sensitivity_rules_and_listing() {
    let mut sensitive =
        VirtualFileSystem::new().with_mount(VfsMountConfig::new("work").case_insensitive(false));
    sensitive.write("work/File.txt", b"upper", false).unwrap();
    assert!(sensitive.read("work/file.txt").is_err());
    assert!(sensitive.read("work/File.txt").is_ok());

    let mut insensitive =
        VirtualFileSystem::new().with_mount(VfsMountConfig::new("work").case_insensitive(true));
    insensitive.write("work/File.txt", b"upper", false).unwrap();
    assert_eq!(insensitive.read("work/file.txt").unwrap(), b"upper");
    insensitive.write("work/sub", b"", false).ok();
    insensitive.create_dir("work/DirA").unwrap();
    let listing = insensitive.list("work").unwrap();
    assert!(listing.contains(&"File.txt".to_string()));
    assert!(listing.contains(&"DirA".to_string()));
}

#[test]
fn vfs_dir_wildcards_filelen_filedatetime_and_curdir() {
    let source = concat!(
        "Function F() As String\n",
        "    MkDir \"sandbox\\\\sub\"\n",
        "    ChDir \"sandbox\\\\sub\"\n",
        "    Dim d As String\n",
        "    d = CurDir()\n",
        "    Open \"one.txt\" For Output As #1\n",
        "    Print #1, \"abc\"\n",
        "    Close #1\n",
        "    Open \"two.log\" For Output As #2\n",
        "    Print #2, \"xy\"\n",
        "    Close #2\n",
        "    Dim first As String, second As String, third As String\n",
        "    first = Dir(\"*.txt\")\n",
        "    second = Dir()\n",
        "    Open \"data.txt\" For Output As #3\n",
        "    Print #3, \"123456\"\n",
        "    Close #3\n",
        "    F = d & \"|\" & first & \"|\" & second & \"|\" & CStr(FileLen(\"data.txt\")) & \"|\" & CStr(FileDateTime(\"data.txt\") > 0)\n",
        "End Function\n",
    );
    let mut host = SandboxHost::new().with_default_vfs();
    host.vfs.set_clock(45000.0);
    let value = run_value(source, "F", host);
    assert_eq!(
        value,
        Value::String("sandbox/sub|one.txt||8|True".to_string())
    );
}

#[test]
fn vfs_console_file_management_statements() {
    let source = concat!(
        "Function F() As String\n",
        "    Open \"sandbox\\\\a.txt\" For Output As #1\n",
        "    Print #1, \"hello\"\n",
        "    Close #1\n",
        "    FileCopy \"sandbox\\\\a.txt\", \"sandbox\\\\b.txt\"\n",
        "    Name \"sandbox\\\\b.txt\" As \"sandbox\\\\c.txt\"\n",
        "    MkDir \"sandbox\\\\dir1\"\n",
        "    Dim e1 As Long, e2 As Long\n",
        "    On Error Resume Next\n",
        "    FileCopy \"sandbox\\\\a.txt\", \"sandbox\\\\c.txt\"\n",
        "    e1 = Err.Number\n",
        "    Err.Clear\n",
        "    RmDir \"sandbox\\\\dir1\"\n",
        "    Kill \"sandbox\\\\c.txt\"\n",
        "    Kill \"sandbox\\\\c.txt\"\n",
        "    e2 = Err.Number\n",
        "    F = CStr(e1) & \"|\" & CStr(e2) & \"|\" & CStr(FileLen(\"sandbox\\\\a.txt\"))\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_default_vfs();
    let value = run_value(source, "F", host);
    assert_eq!(value, Value::String("58|53|7".to_string()));
}

#[test]
fn vfs_binary_get_put_seek_lof_eof() {
    let source = concat!(
        "Function F() As String\n",
        "    Open \"sandbox\\\\bin.dat\" For Binary As #1\n",
        "    Put #1, 1, \"ABCD\"\n",
        "    Put #1, 5, \"EF\"\n",
        "    F = CStr(LOF(1))\n",
        "    Seek #1, 2\n",
        "    Dim part As String\n",
        "    Get #1, 2, part\n",
        "    Close #1\n",
        "    F = F & \"|\" & part & \"|\" & CStr(FileLen(\"sandbox\\\\bin.dat\"))\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_default_vfs();
    let value = run_value(source, "F", host);
    // record_len defaults to 0 for Binary; Get reads remaining bytes from Seek(2) (1-based -> pos 1).
    assert_eq!(value, Value::String("6|BCDEF|6".to_string()));
}

#[test]
fn vfs_append_input_function_and_line_input() {
    let source = concat!(
        "Function RunIt() As String\n",
        "    Dim f As Integer\n",
        "    f = FreeFile\n",
        "    Open \"sandbox\\\\log.txt\" For Output As #f\n",
        "    Print #f, \"first\"\n",
        "    Close #f\n",
        "    Open \"sandbox\\\\log.txt\" For Append As #f\n",
        "    Print #f, \"second\"\n",
        "    Close #f\n",
        "    Open \"sandbox\\\\log.txt\" For Input As #f\n",
        "    Dim l1 As String, l2 As String, ch As String\n",
        "    Line Input #f, l1\n",
        "    Line Input #f, l2\n",
        "    ch = Input(3, #f)\n",
        "    RunIt = l1 & \"|\" & l2 & \"|\" & ch & \"|\" & CStr(EOF(f)) & \"|\" & CStr(LOF(f))\n",
        "    Close #f\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_default_vfs();
    let value = run_value(source, "RunIt", host);
    assert_eq!(value, Value::String("first|second||True|15".to_string()));
}

#[test]
fn vfs_unconfigured_capability_reports_file_unavailable() {
    let source = "Function F() As Long\n    Open \"sandbox/read.txt\" For Input As #1\n    F = 1\nEnd Function\n";
    let program = Program::from_source(source).unwrap();
    let mut interpreter = Interpreter::with_host(
        program,
        ExecutionLimits::default(),
        Box::new(teburu_vba::FixedHost::without_clock()),
    );
    let error = interpreter.run("F", &[]).expect_err("no vfs host");
    assert_eq!(error.code(), "vba.capability.file_unavailable");
}

#[test]
fn vfs_effects_and_snapshot_discard() {
    let host = SandboxHost::new().with_default_vfs();
    let before = host.vfs.clone();
    let source = concat!(
        "Sub Make()\n",
        "    Dim f As Integer\n",
        "    f = FreeFile\n",
        "    Open \"sandbox\\\\effect.txt\" For Output As #f\n",
        "    Print #f, \"one\"\n",
        "    Close #f\n",
        "    MkDir \"sandbox\\\\folder\"\n",
        "End Sub\n",
    );
    let program = Program::from_source(source).unwrap();
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    interpreter.run("Make", &[]).expect("make");
    assert!(interpreter.open_file_count() == 0);
    // Effects are emitted through the session report from journaled events.
    let events: Vec<_> = interpreter.execution_events().to_vec();
    let file_effects: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            teburu_vba::ExecutionEvent::File(effect) => Some(effect.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(file_effects.len(), 2);
    assert_eq!(file_effects[0].kind, FileEffectKind::Write);
    assert_eq!(file_effects[1].kind, FileEffectKind::CreateDir);
    // Discard policy: host restores a snapshot of the VFS.
    drop(interpreter);
    // The host was moved into the interpreter, so demonstrate discard with
    // a direct VFS clone instead.
    let mut vfs = before.clone();
    vfs.write("sandbox/temp.txt", b"x", false).unwrap();
    let snapshot = vfs.clone();
    vfs.remove_file("sandbox/temp.txt").unwrap();
    assert!(!vfs.exists("sandbox/temp.txt").unwrap());
    vfs = snapshot;
    assert!(vfs.exists("sandbox/temp.txt").unwrap());
}

#[test]
fn vfs_filesystem_object_textstream_roundtrip() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim fso As Object\n",
        "    Set fso = CreateObject(\"Scripting.FileSystemObject\")\n",
        "    Dim ts As Object\n",
        "    Set ts = fso.CreateTextFile(\"sandbox\\\\fso.txt\", True)\n",
        "    ts.WriteLine \"alpha\"\n",
        "    ts.Write \"beta\"\n",
        "    ts.Close\n",
        "    Dim exists1 As Boolean, exists2 As Boolean\n",
        "    exists1 = fso.FileExists(\"sandbox\\\\fso.txt\")\n",
        "    exists2 = fso.FolderExists(\"sandbox\\\\fso.txt\")\n",
        "    Set ts = fso.OpenTextFile(\"sandbox\\\\fso.txt\", 1)\n",
        "    Dim content As String\n",
        "    content = ts.ReadAll\n",
        "    ts.Close\n",
        "    F = CStr(exists1) & \"|\" & CStr(exists2) & \"|\" & content & \"|\" & fso.GetFileName(\"sandbox\\\\fso.txt\") & \"|\" & fso.GetBaseName(\"a.b.c\") & \"|\" & fso.GetExtensionName(\"a.b.c\") & \"|\" & fso.BuildPath(\"sandbox\", \"x.txt\")\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_default_vfs();
    let value = run_value(source, "F", host);
    assert_eq!(
        value,
        Value::String("True|False|alpha\r\nbeta|fso.txt|a.b|c|sandbox/x.txt".to_string())
    );
}

#[test]
fn vfs_filesystem_object_folders_copy_move_delete() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim fso As Object\n",
        "    Set fso = CreateObject(\"Scripting.FileSystemObject\")\n",
        "    fso.CreateFolder \"sandbox\\\\src\"\n",
        "    Dim ts As Object, content As String\n",
        "    Set ts = fso.CreateTextFile(\"sandbox\\\\src\\\\a.txt\", True)\n",
        "    ts.WriteLine \"data\"\n",
        "    ts.Close\n",
        "    fso.CopyFile \"sandbox\\\\src\\\\a.txt\", \"sandbox\\\\src\\\\b.txt\", False\n",
        "    fso.MoveFile \"sandbox\\\\src\\\\b.txt\", \"sandbox\\\\c.txt\"\n",
        "    Dim exists1 As Boolean, exists2 As Boolean\n",
        "    exists1 = fso.FileExists(\"sandbox\\\\src\\\\b.txt\")\n",
        "    exists2 = fso.FileExists(\"sandbox\\\\c.txt\")\n",
        "    fso.DeleteFile \"sandbox\\\\c.txt\"\n",
        "    Dim ts2 As Object\n",
        "    Set ts2 = fso.OpenTextFile(\"sandbox\\\\src\\\\a.txt\", 1)\n",
        "    content = ts2.ReadLine\n",
        "    ts2.Close\n",
        "    F = CStr(exists1) & \"|\" & CStr(exists2) & \"|\" & content & \"|\" & CStr(fso.FolderExists(\"sandbox\\\\src\"))\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_default_vfs();
    let value = run_value(source, "F", host);
    assert_eq!(value, Value::String("False|True|data|True".to_string()));
}

#[test]
fn vfs_adodb_stream_blob_and_save_load() {
    let source = concat!(
        "Function F() As String\n",
        "    Dim s As Object\n",
        "    Set s = CreateObject(\"ADODB.Stream\")\n",
        "    s.Type = 2\n",
        "    s.Charset = \"utf-8\"\n",
        "    s.Open\n",
        "    s.WriteText \"hello blob\"\n",
        "    s.Position = 0\n",
        "    Dim first As String\n",
        "    first = s.ReadText(5)\n",
        "    s.SaveToFile \"sandbox\\\\blob.txt\"\n",
        "    s.Position = 5\n",
        "    Dim second As String\n",
        "    second = s.ReadText\n",
        "    s.Close\n",
        "    Dim s2 As Object\n",
        "    Set s2 = CreateObject(\"ADODB.Stream\")\n",
        "    s2.Open\n",
        "    s2.LoadFromFile \"sandbox\\\\blob.txt\"\n",
        "    s2.Type = 2\n",
        "    s2.Position = 0\n",
        "    Dim loaded As String\n",
        "    loaded = s2.ReadText\n",
        "    s2.Close\n",
        "    F = first & \"|\" & second & \"|\" & loaded & \"|\" & CStr(s.Size)\n",
        "End Function\n",
    );
    let host = SandboxHost::new().with_default_vfs();
    let value = run_value(source, "F", host);
    assert_eq!(
        value,
        Value::String("hello| blob|hello blob|10".to_string())
    );
}

#[test]
fn vfs_snapshot_restore_roundtrip_direct_api() {
    let mut vfs = VirtualFileSystem::sandbox();
    vfs.write("sandbox/a.txt", b"one", false).unwrap();
    vfs.create_dir("sandbox/d").unwrap();
    vfs.write("sandbox/d/b.txt", b"two", false).unwrap();
    vfs.chdir("sandbox/d").unwrap();
    let saved = vfs.clone();
    let effects_before = vfs.effects().len();
    vfs.write("sandbox/d/b.txt", b"changed", false).unwrap();
    vfs.remove_file("sandbox/a.txt").unwrap();
    vfs.read("sandbox/d/b.txt").unwrap();
    vfs.chdir("sandbox").unwrap();
    assert!(vfs.effects().len() > effects_before);
    vfs.take_effects();
    assert!(vfs.effects().is_empty());
    vfs = saved;
    assert_eq!(vfs.current_dir(), "sandbox/d");
    assert_eq!(vfs.read("sandbox/d/b.txt").unwrap(), b"two");
    assert_eq!(vfs.read("sandbox/a.txt").unwrap(), b"one");
}

#[test]
fn vfs_deferred_capability_suspends_and_resumes_with_effect() {
    // Custom host that suspends the first Write operation as a pending
    // capability request and applies it when resumed by the session.
    struct DeferredWriteHost {
        inner: SandboxHost,
        pending_write: bool,
    }
    impl HostServices for DeferredWriteHost {
        fn resolve_capability(
            &mut self,
            request: &teburu_vba::CapabilityRequest,
        ) -> HostReply<CapabilityResult> {
            if self.pending_write
                && matches!(
                    &request.kind,
                    teburu_vba::CapabilityKind::Vfs(VfsOperation::Write { .. })
                )
            {
                self.pending_write = false;
                return HostReply::Pending(teburu_vba::PendingRequest::new(
                    request.id.clone(),
                    teburu_vba::RequestKind::Capability,
                    "vfs write".to_string(),
                    "vfs".to_string(),
                ));
            }
            self.inner.resolve_capability(request)
        }
    }
    let source = concat!(
        "Sub Save()\n",
        "    Open \"sandbox\\\\async.txt\" For Output As #1\n",
        "    Print #1, \"payload\"\n",
        "    Close #1\n",
        "End Sub\n",
    );
    let program = Program::from_source(source).unwrap();
    let host = DeferredWriteHost {
        inner: SandboxHost::new().with_default_vfs(),
        pending_write: true,
    };
    let interpreter = Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    let mut session = VbaSession::new(interpreter);
    let outcome = session.start("Save", &[]);
    let pending = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, .. } => pending.clone(),
        other => panic!("expected pending VFS write, got {other:?}"),
    };
    let teburu_vba::PendingInteractionKind::Capability(request) = &pending.kind else {
        panic!("expected capability pending");
    };
    assert!(matches!(
        request.kind,
        teburu_vba::CapabilityKind::Vfs(VfsOperation::Write { .. })
    ));
    let request_id = pending.id.clone();
    let outcome = session
        .provide_capability(&request_id, CapabilityResult::Vfs(VfsResult::Written(9)))
        .expect("resume capability");
    let report = match outcome {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(report.file_effects().len(), 1);
    assert_eq!(report.file_effects()[0].path, "sandbox/async.txt");
    assert_eq!(report.file_effects()[0].bytes, 9);
    let _ = interpreter;
}
