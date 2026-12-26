use super::*;

#[test]
fn snapshot_json_roundtrip_paused_resume_parity() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function AskTwice() As String\r\n",
                "    Dim a As String, b As String\r\n",
                "    a = InputBox(\"First?\")\r\n",
                "    b = InputBox(\"Second?\")\r\n",
                "    Sheet1.Range(\"A1\").Value = a & \":\" & b\r\n",
                "    AskTwice = a & \":\" & b\r\n",
                "End Function\r\n",
            ),
        ))
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let build_runtime = |prefills: bool| {
        let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
        let mut options = RuntimeOptions::default();
        if prefills {
            options = options
                .with_prefilled_input("req-1", InputValue::Text("one".to_string()))
                .with_prefilled_input("req-2", InputValue::Text("two".to_string()));
        }
        let mut runtime =
            Runtime::from_document(imported.document().clone(), BindingManifest::new(), options)
                .expect("runtime");
        let host = DeferAllHost::default();
        runtime
            .attach_vba(&project_bytes, VbaAttachOptions::default().with_host(host))
            .expect("attach");
        runtime
    };

    // Reference prefilled run.
    let mut reference = build_runtime(true);
    let outcome = reference.run_macro("AskTwice", &[]).expect("prefilled");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("one:two".to_string()))
    );
    let reference_steps = reference.vba_report().expect("report").steps;

    // Paused run -> snapshot JSON after first suspension.
    let mut paused = build_runtime(false);
    let outcome = paused.run_macro("AskTwice", &[]).expect("start");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let first_id = outcome.pending_inputs[0].id.clone();
    let snapshot_json = paused.vba_snapshot_json().expect("snapshot json");
    assert!(snapshot_json.contains("teburu.vba.session-snapshot.v1"));
    assert!(snapshot_json.contains("\"journal\""));

    // Restore into a fresh runtime with the same base document/project/options.
    let mut restored = build_runtime(false);
    let outcome = restored
        .restore_vba_snapshot_json(&snapshot_json)
        .expect("restore snapshot");
    assert_eq!(outcome.state, SessionState::InputRequired);
    assert_eq!(outcome.pending_inputs.len(), 1);
    assert_eq!(outcome.pending_inputs[0].id.as_str(), first_id.as_str());
    assert_eq!(
        outcome.pending_inputs[0].spec.kind,
        paused.pending_inputs()[0].spec.kind
    );

    // Resume both identically; restored snapshot parity.
    let original_outcome = paused
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            first_id.clone(),
            InputValue::Text("one".to_string()),
        )])
        .expect("resume original 1");
    let restored_outcome = restored
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            first_id,
            InputValue::Text("one".to_string()),
        )])
        .expect("resume restored 1");
    assert_eq!(original_outcome.state, SessionState::InputRequired);
    assert_eq!(restored_outcome.state, SessionState::InputRequired);
    let second_original = original_outcome.pending_inputs[0].id.clone();
    let second_restored = restored_outcome.pending_inputs[0].id.clone();
    assert_eq!(second_original, second_restored);
    let original_outcome = paused
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            second_original,
            InputValue::Text("two".to_string()),
        )])
        .expect("resume original 2");
    let restored_outcome = restored
        .provide_inputs([teburu::teburu_runtime::InputResponse::new(
            second_restored,
            InputValue::Text("two".to_string()),
        )])
        .expect("resume restored 2");
    assert_eq!(original_outcome.state, SessionState::Completed);
    assert_eq!(restored_outcome.state, SessionState::Completed);
    assert_eq!(
        original_outcome.outputs.get("result"),
        Some(&OutputValue::Text("one:two".to_string()))
    );
    assert_eq!(
        restored_outcome.outputs.get("result"),
        original_outcome.outputs.get("result")
    );
    assert_eq!(
        restored.vba_report().expect("restored report").steps,
        paused.vba_report().expect("paused report").steps
    );
    assert_eq!(
        paused.vba_report().expect("paused report").steps,
        reference_steps
    );
    assert_eq!(
        restored
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(teburu::teburu_core::CellAddr::parse_a1("A1").unwrap()))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Text("one:two".to_string()))
    );
}

#[test]
fn object_bridge_reads_names_tables_sheets_and_fails_closed_unrepresentable() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Inspect() As String\r\n",
                "    Inspect = ThisWorkbook.Name & \"|\" & Sheet1.Name & \"|\" & Sheet1.Range(\"A1\").Value & \"|\" & ThisWorkbook.Names(\"Rate\").RefersTo & \"|\" & Sheet1.ListObjects(1).Name & \"|\" & CStr(ThisWorkbook.Worksheets.Count)\r\n",
                "End Function\r\n",
                "Public Sub FormatFail()\r\n",
                "    Sheet1.Range(\"A1\").Interior.Color = RGB(1, 2, 3)\r\n",
                "End Sub\r\n",
                "Public Sub StructuralFail()\r\n",
                "    ThisWorkbook.Worksheets.Add\r\n",
                "End Sub\r\n",
            ),
        ))
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", CellValue::Number(5.0))
            .expect("cell");
        builder.sheet_mut(0).expect("sheet").add_table(
            teburu::teburu_ooxml::fixtures::TableFixture::new(1, "Sales", "A1:B2")
                .with_column(teburu::teburu_ooxml::fixtures::TableColumnFixture::new(
                    1, "Item",
                ))
                .with_column(teburu::teburu_ooxml::fixtures::TableColumnFixture::new(
                    2, "Amount",
                )),
        );
        builder.add_defined_name(
            teburu::teburu_ooxml::fixtures::DefinedNameFixture::workbook("Rate", "=Sheet1!$A$1"),
        );
    });
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    let outcome = runtime.run_macro("Inspect", &[]).expect("inspect");
    assert_eq!(outcome.state, SessionState::Completed);
    let result = runtime.vba_result();
    let VbaValue::String(text) = result.expect("result") else {
        panic!("expected string result");
    };
    assert_eq!(text, "Book1|Sheet1|5|=Sheet1!$A$1|Sales|1");

    let outcome = runtime.run_macro("FormatFail", &[]).expect("format fail");
    assert_eq!(outcome.state, SessionState::Failed);
    let report = runtime.vba_report().expect("report");
    let error = report.error.expect("error");
    assert_eq!(error.code(), "vba.object.unrepresentable");

    let outcome = runtime
        .run_macro("StructuralFail", &[])
        .expect("structural fail");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(
        outcome
            .diagnostics
            .iter()
            .any(|d| d.code.starts_with("vba."))
    );
}

#[test]
fn workspace_range_cells_areas_and_worksheet_function_evaluate_bridge() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Matrix() As String\r\n",
                "    Dim data(1 To 2, 1 To 2) As Variant\r\n",
                "    data(1, 1) = 1: data(1, 2) = 2\r\n",
                "    data(2, 1) = 3: data(2, 2) = 4\r\n",
                "    Sheet1.Range(\"C1:D2\").Value = data\r\n",
                "    Dim out As Variant\r\n",
                "    out = Sheet1.Range(\"C1:D2\").Value\r\n",
                "    Matrix = CStr(out(1, 1)) & \",\" & CStr(out(2, 2)) & \"|\" & CStr(Sheet1.Range(\"C1\").Offset(1, 1).Value) & \"|\" & CStr(Sheet1.Range(\"C1\").Resize(2, 2).Count) & \"|\" & CStr(Sheet1.Range(\"C1\").End(-4121).Value)\r\n",
                "End Function\r\n",
                "Public Function CalcBridge() As String\r\n",
                "    CalcBridge = CStr(Application.WorksheetFunction.Sum(1, 2, 3)) & \"|\" & CStr(Application.Evaluate(\"2*4\"))\r\n",
                "End Function\r\n",
            ),
        ))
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
    runtime
        .attach_vba(&project_bytes, VbaAttachOptions::default())
        .expect("attach");
    let outcome = runtime.run_macro("Matrix", &[]).expect("matrix");
    assert_eq!(
        outcome.state,
        SessionState::Completed,
        "report={:?}",
        runtime.vba_report()
    );
    assert_eq!(
        runtime.vba_result(),
        Some(VbaValue::String("1,4|4|4|3".to_string()))
    );
    let outcome = runtime.run_macro("CalcBridge", &[]).expect("calc bridge");
    assert_eq!(
        outcome.state,
        SessionState::Completed,
        "report={:?}",
        runtime.vba_report()
    );
    assert_eq!(
        runtime.vba_result(),
        Some(VbaValue::String("6|8".to_string()))
    );
}

#[test]
fn restore_vba_snapshot_rejects_waiting_and_preserves_limits_on_error() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function AskOne() As String\r\n",
                "    AskOne = InputBox(\"Name?\")\r\n",
                "End Function\r\n",
            ),
        ))
        .build()
        .expect("project");
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let build_runtime = |max_steps: u64, max_resumes: usize| {
        let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
        let mut runtime = Runtime::from_document(
            imported.document().clone(),
            BindingManifest::new(),
            RuntimeOptions::default(),
        )
        .expect("runtime");
        let limits = teburu::teburu_vba::ExecutionLimits {
            max_steps,
            ..Default::default()
        };
        let mut attach_opts = VbaAttachOptions::default()
            .with_host(DeferAllHost::default())
            .with_execution_limits(limits);
        attach_opts.max_resumes = max_resumes;
        runtime
            .attach_vba(&project_bytes, attach_opts)
            .expect("attach");
        runtime
    };

    let mut paused = build_runtime(50_000, 7);
    let outcome = paused.run_macro("AskOne", &[]).expect("pause");
    assert_eq!(outcome.state, SessionState::InputRequired);
    let paused_dto = paused.vba_snapshot_dto().expect("paused dto");

    // Restoring a snapshot while the runtime is actively waiting must fail closed
    // with RunActive without mutating limits or pending inputs.
    let mut alt_dto = paused_dto.clone();
    alt_dto.execution_limits.max_steps = 9_999;
    alt_dto.max_resumes = 2;
    let err = paused
        .restore_vba_snapshot_dto(&alt_dto)
        .expect_err("waiting runtime rejects snapshot restore");
    assert!(
        matches!(
            err,
            teburu::FacadeError::Runtime(teburu::teburu_runtime::RuntimeError::RunActive { .. })
        ),
        "unexpected error: {err:?}"
    );
    let after_waiting = paused.vba_snapshot_dto().expect("still intact");
    assert_eq!(after_waiting.execution_limits.max_steps, 50_000);
    assert_eq!(after_waiting.max_resumes, 7);
    assert_eq!(paused.pending_inputs().len(), 1);

    // Failed restore into an idle runtime (host mismatch and workflow rejection)
    // must preserve prior bridge limits & max_resumes.
    let mut idle = build_runtime(77_777, 11);
    let mut wrong_host = paused_dto.clone();
    wrong_host.execution_limits.max_steps = 1_234;
    wrong_host.max_resumes = 3;
    wrong_host.host.locale = "de-DE".to_owned();
    let err = idle
        .restore_vba_snapshot_dto(&wrong_host)
        .expect_err("mismatched host config must fail");
    assert!(
        matches!(
            err,
            teburu::FacadeError::Runtime(teburu::teburu_runtime::RuntimeError::InvalidState { .. })
        ),
        "unexpected error: {err:?}"
    );
    let preserved = idle.vba_snapshot_dto().expect("preserved dto");
    assert_eq!(preserved.execution_limits.max_steps, 77_777);
    assert_eq!(preserved.max_resumes, 11);

    // Also verify rollback when restore_session_snapshot fails mid-restore
    // (after configure_from_snapshot) due to runtime workflow limit rejection.
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let first_id = paused_dto.pending.as_ref().expect("pending").id.clone();
    let mut constrained = Runtime::from_document(
        imported.document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default()
            .with_limits(teburu::teburu_core::Limits::default().with_max_input_bytes(1))
            .with_prefilled_input(first_id, InputValue::Text("exceeds-limit".to_owned())),
    )
    .expect("runtime");
    let limits = teburu::teburu_vba::ExecutionLimits {
        max_steps: 88_888,
        ..Default::default()
    };
    let mut attach_opts = VbaAttachOptions::default()
        .with_host(DeferAllHost::default())
        .with_execution_limits(limits);
    attach_opts.max_resumes = 13;
    constrained
        .attach_vba(&project_bytes, attach_opts)
        .expect("attach");
    let mut mutated = paused_dto;
    mutated.execution_limits.max_steps = 4_321;
    mutated.max_resumes = 2;
    let err = constrained
        .restore_vba_snapshot_dto(&mutated)
        .expect_err("oversized prefilled input must fail workflow start");
    assert!(
        matches!(err, teburu::FacadeError::Runtime(_)),
        "unexpected error: {err:?}"
    );
    let rolled_back = constrained.vba_snapshot_dto().expect("rolled back dto");
    assert_eq!(rolled_back.execution_limits.max_steps, 88_888);
    assert_eq!(rolled_back.max_resumes, 13);
}
