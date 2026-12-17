//! Synthetic file lock cases.
use super::*;

#[test]
fn locks_match_records_to_bytes_and_release_on_close() {
    let code = r#"Function F() As String
Open "sandbox/x" For Random As #1 Len = 4
Open "sandbox/./x" For Binary As #2
Lock #1, 2 To 3
Lock #2, To 4
On Error Resume Next
Lock #2, 5
F = Err.Number
Err.Clear
Put #2, 5, "blocked"
F = F & "|" & Err.Number
Err.Clear
Unlock #1, 2
F = F & "|" & Err.Number
On Error GoTo 0
Unlock #1, 2 To 3
Lock #2, 5
Close #2
Lock #1
Unlock #1
Close
End Function"#;
    assert_eq!(
        text(run_with_host(code, "F", Box::new(SandboxHost::new().with_default_vfs())).unwrap()),
        "70|70|70"
    );
}

#[test]
fn bad_lock_ranges_fail() {
    for (stmt, n) in [
        ("Lock #2", 52),
        ("Lock #1, 0", 5),
        ("Lock #1, 5 To 2", 5),
        ("Unlock #1", 70),
    ] {
        let code = format!("Sub S()\nOpen \"sandbox/x\" For Binary As #1\n{stmt}\nEnd Sub");
        assert_eq!(
            run_with_host(&code, "S", Box::new(SandboxHost::new().with_default_vfs()))
                .unwrap_err()
                .vba_number(),
            Some(n)
        );
    }
}

#[test]
fn attributes_affect_listing_and_protect_content() {
    let source = r#"Function F() As String
    Open "sandbox/data" For Output As #1
    Print #1, "test"
    Close #1
    SetAttr "sandbox/data", vbHidden Or vbReadOnly Or vbArchive
    F = GetAttr("sandbox/data") & "|" & Dir("sandbox/*") & "|" & Dir("sandbox/*",vbHidden)
    On Error Resume Next
    Kill "sandbox/data"
    F = F & "|" & Err.Number
    On Error GoTo 0
    SetAttr "sandbox/data", vbNormal
    F = F & "|" & GetAttr("sandbox/data")
    Kill "sandbox/data"
End Function"#;
    assert_eq!(
        text(run_with_host(source, "F", Box::new(SandboxHost::new().with_default_vfs())).unwrap()),
        "35||data|70|0"
    );
}

#[test]
fn attributes_reject_bad_masks_and_open_handles() {
    for (line, number) in [
        ("SetAttr \"sandbox/x\",16", 5),
        ("SetAttr \"sandbox/./x\",1", 55),
    ] {
        let code = format!("Sub S()\nOpen \"sandbox/x\" For Binary As #1\n{line}\nEnd Sub");
        let err =
            run_with_host(&code, "S", Box::new(SandboxHost::new().with_default_vfs())).unwrap_err();
        assert_eq!(err.vba_number(), Some(number));
    }
}

#[test]
fn read_only_files_reject_write_and_delete_without_effects() {
    let mut fs = teburu_vba::VirtualFileSystem::sandbox();
    fs.write("sandbox/file", b"old", false).unwrap();
    fs.set_attributes("sandbox/file", 1).unwrap();
    let snapshot = fs.snapshot();
    assert!(fs.write("sandbox/file", b"new", false).is_err());
    assert!(fs.remove_file("sandbox/file").is_err());
    assert_eq!(fs.read("sandbox/file").unwrap(), b"old");
    assert_eq!(fs.effects(), snapshot.effects());
    fs.set_attributes("sandbox/file", 0).unwrap();
    fs.restore_snapshot(snapshot);
    assert_eq!(fs.stat("sandbox/file").unwrap().attributes, 1);
}
