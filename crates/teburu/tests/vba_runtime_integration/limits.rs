use super::*;

#[test]
fn call_depth_fuel_and_capability_timeout_failures_are_deterministic() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Recurse(ByVal n As Long) As Long\r\n",
        "    Recurse = Recurse(n + 1) + 1\r\n",
        "End Function\r\n",
        "Public Function Fetch() As String\r\n",
        "    Fetch = WebService(\"https://example.com\")\r\n",
        "End Function\r\n",
        "Public Sub ClearFail()\r\n",
        "    Sheet1.Range(\"A1\").Clear\r\n",
        "End Sub\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    let limits = ExecutionLimits {
        max_call_depth: 5,
        ..ExecutionLimits::default()
    };
    runtime
        .attach_vba(
            &project_bytes,
            VbaAttachOptions::default().with_execution_limits(limits),
        )
        .expect("attach");
    let outcome = runtime
        .run_macro("Recurse", &[VbaValue::Long(1)])
        .expect("recurse");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.runtime.call_depth_exceeded")
    );
    let outcome = runtime.run_macro("Fetch", &[]).expect("fetch");
    let id = outcome.pending_capabilities[0].id.clone();
    let outcome = runtime
        .provide_capability_results([(
            id,
            CapabilityResult::Timeout {
                message: "slow".to_string(),
            },
        )])
        .expect("timeout result");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "vba.network.timeout" || d.code == "vba.capability.timeout")
    );
    let outcome = runtime.run_macro("ClearFail", &[]).expect("clear fail");
    assert_eq!(outcome.state, SessionState::Failed);
    let error = runtime.vba_report().expect("report").error.expect("error");
    assert_eq!(error.code(), "vba.object.unrepresentable");
}

#[test]
fn signed_workbook_macro_edit_guardrail_fails_closed_without_mutation() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Edit() As String\r\n",
        "    Sheet1.Range(\"A1\").Value = 42\r\n",
        "    Edit = \"edited\"\r\n",
        "End Function\r\n",
    ));
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsm, NamespaceFlavor::Transitional);
    builder.set_vba_project(project_bytes.clone());
    builder.enable_signature_marker();
    builder
        .sheet_mut(0)
        .expect("sheet")
        .set_value("A1", CellValue::Number(1.0))
        .expect("cell");
    let workbook_bytes = builder.build().expect("signed xlsm");
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    assert!(imported.fidelity().blocks_edits());
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    let outcome = runtime.run_macro("Edit", &[]).expect("run");
    assert_eq!(outcome.state, SessionState::Failed);
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(1.0))
    );
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.formula()),
        None
    );
    // Remove signature marker? not relevant; original validated package preserved.
    let bytes = emit_document_default(runtime.base_document()).expect("emit pristine");
    assert_eq!(bytes.bytes, workbook_bytes);
    // Attach error paths remain typed.
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime2 = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    let error = runtime2.run_macro("Edit", &[]).expect_err("not attached");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::InvalidState { .. }
    ));
    runtime2
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    let error = runtime2
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect_err("duplicate attach");
    assert!(matches!(error, teburu::FacadeError::Runtime(_)));
}

#[test]
fn malformed_designer_stream_attach_error_is_typed_facade_error() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(
            FixtureModule::form(
                "BadForm",
                "Attribute VB_Name = \"BadForm\"\r\nPrivate Sub UserForm_Initialize()\r\nEnd Sub\r\n",
            )
            .with_designer("VERSION 5.00\r\nBegin {GUID} BadForm\r\n   Begin {GUID} TextBox\r\n"),
        )
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    let error = runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect_err("malformed designer");
    assert!(matches!(error, teburu::FacadeError::VbaRuntime(_)));
    assert!(!runtime.has_vba());
    assert!(runtime.run_macro("X", &[]).is_err());
}

#[test]
fn runtime_snapshot_and_export_json_remain_consistent_with_vba_attached() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Ping() As Long\r\n",
        "    Ping = 1\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    runtime.run_macro("Ping", &[]).expect("ping");
    assert!(runtime.vba_report_json().expect("report json").is_some());
    let snapshot = runtime.snapshot();
    let restored = runtime.snapshot_json().expect("snapshot json");
    assert!(restored.contains("teburu.runtime.session-snapshot.v1"));
    runtime.restore(snapshot).expect("restore");
    assert_eq!(
        runtime.vba_session_state(),
        Some(teburu::teburu_vba::SessionState::Cancelled)
    );
    runtime.run_macro("Ping", &[]).expect("ping after restore");
    assert!(runtime.pending_forms().is_empty());
    assert_eq!(runtime.vba_result(), Some(VbaValue::Long(1)));
}
