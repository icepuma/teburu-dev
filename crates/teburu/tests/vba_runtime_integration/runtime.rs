use super::*;

#[test]
fn runtime_from_restored_bundle_attaches_vba_and_emits_equivalently() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Stamp() As String\r\n",
        "    Sheet1.Range(\"A1\").Value = \"stamped\"\r\n",
        "    Stamp = \"stamped\"\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let bundle_json = teburu::bundle::export_bundle_json(imported.document()).expect("bundle json");
    let restored = teburu::bundle::import_bundle_json(&bundle_json).expect("restore bundle");
    let mut runtime =
        Runtime::from_bundle(&restored, BindingManifest::new(), RuntimeOptions::default())
            .expect("runtime from bundle");
    assert_eq!(
        runtime.base_document().package().vba_project_bytes(),
        Some(project_bytes.as_slice())
    );
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("Stamp", &[]).expect("stamp");
    assert_eq!(outcome.state, SessionState::Completed);
    let emitted = emit_document_default(runtime.base_document()).expect("emit");
    let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport");
    assert_eq!(
        reimported.vba_project_bytes(),
        Some(project_bytes.as_slice())
    );
    assert_eq!(
        reimported
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Text("stamped".to_string()))
    );
}

#[test]
fn message_bounds_and_multiple_sequential_messages_preserve_order() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function ManyMessages() As String\r\n",
        "    Dim a As Long, b As Long\r\n",
        "    a = MsgBox(\"first\")\r\n",
        "    b = MsgBox(\"second\")\r\n",
        "    ManyMessages = CStr(a) & \":\" & CStr(b)\r\n",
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
    let outcome = runtime.run_macro("ManyMessages", &[]).expect("start");
    assert_eq!(outcome.messages.len(), 1);
    assert_eq!(outcome.messages[0].text, "first");
    let id = outcome.pending_inputs[0].id.clone();
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Integer(1),
        )])
        .expect("first msg");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.messages.len(), 2);
    assert_eq!(outcome.messages[0].text, "first");
    assert_eq!(outcome.messages[1].text, "second");
    let id = outcome.pending_inputs[0].id.clone();
    let outcome = runtime
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Text("ok".to_string()),
        )])
        .expect("second msg");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("1:1".to_string()))
    );
    assert_eq!(outcome.messages.len(), 2);

    // Message limit exceeded returns typed runtime error and fails session.
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut limited = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default().with_max_messages(1),
    )
    .expect("runtime");
    attach_default(&mut limited, &project_bytes);
    let outcome = limited
        .run_macro("ManyMessages", &[])
        .expect("start limited");
    let id = outcome.pending_inputs[0].id.clone();
    let error = limited
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            id,
            InputValue::Integer(1),
        )])
        .expect_err("message limit exceeded");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::MessageLimitExceeded { maximum: 1 }
    ));
    assert_eq!(limited.session_state(), SessionState::Failed);
}

#[test]
fn multiple_sheets_active_sheet_and_sheet_metadata_bridge() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Sheets() As String\r\n",
        "    Dim ws As Worksheet\r\n",
        "    Set ws = ThisWorkbook.Worksheets(\"Sheet2\")\r\n",
        "    ws.Range(\"A1\").Value = 99\r\n",
        "    ws.Activate\r\n",
        "    Dim name As String\r\n",
        "    name = ActiveSheet.Name\r\n",
        "    Sheet1.Range(\"A1\").Value = name\r\n",
        "    Sheets = CStr(ThisWorkbook.Worksheets.Count) & \"|\" & name & \"|\" & CStr(ws.Range(\"A1\").Value)\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder.add_worksheet("Sheet2");
    });
    let manifest = BindingManifest::new()
        .with_output(OutputBinding::new(
            "sheet2_value",
            BindingTarget::cell("Sheet2", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "active_name",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Text,
        ));
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("Sheets", &[]).expect("run");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("2|Sheet2|99".to_string()))
    );
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("sheet2_value").expect("sheet2"),
        OutputValue::Number(99.0)
    );
    assert_eq!(
        runtime.read_output("active_name").expect("active"),
        OutputValue::Text("Sheet2".to_string())
    );
}

#[test]
fn unsupported_v3_metadata_and_worksheet_function_errors_are_typed() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Sub NumberFormatFail()\r\n",
        "    Sheet1.Range(\"A1\").NumberFormat = \"0.00\"\r\n",
        "End Sub\r\n",
        "Public Sub ValidationFail()\r\n",
        "    Sheet1.Range(\"A1\").Validation.Type = 1\r\n",
        "End Sub\r\n",
        "Public Sub CommentFail()\r\n",
        "    Sheet1.Range(\"A1\").AddComment \"note\"\r\n",
        "End Sub\r\n",
        "Public Sub SheetVisibilityFail()\r\n",
        "    Sheet1.Visible = 0\r\n",
        "End Sub\r\n",
        "Public Function BadFunction() As Variant\r\n",
        "    BadFunction = Application.WorksheetFunction.NoSuchFunction(1)\r\n",
        "End Function\r\n",
        "Public Function BadName() As Variant\r\n",
        "    BadName = Application.WorksheetFunction.Sum(1, 2)\r\n",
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
    for macro_name in [
        "NumberFormatFail",
        "ValidationFail",
        "CommentFail",
        "SheetVisibilityFail",
    ] {
        let outcome = runtime.run_macro(macro_name, &[]).expect(macro_name);
        assert_eq!(
            outcome.state,
            SessionState::Failed,
            "{macro_name}: {:?}",
            runtime.vba_report()
        );
        let error = runtime.vba_report().expect("report").error.expect("error");
        assert_eq!(error.code(), "vba.object.unrepresentable", "{macro_name}");
    }
    let outcome = runtime.run_macro("BadFunction", &[]).expect("bad fn");
    assert_eq!(outcome.state, SessionState::Failed);
    let error = runtime.vba_report().expect("report").error.expect("error");
    assert_eq!(error.code(), "vba.object.worksheet_function_unavailable");
    let outcome = runtime.run_macro("BadName", &[]).expect("sum");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(runtime.vba_result(), Some(VbaValue::Double(3.0)));
}
