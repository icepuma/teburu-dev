use super::*;

#[test]
fn macro_formula_error_recalc_validation_error_analysis_and_explain() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function WriteErrors() As String\r\n",
        "    Sheet1.Range(\"A1\").Value = 0\r\n",
        "    Sheet1.Range(\"A2\").Formula = \"=1/A1\"\r\n",
        "    Sheet1.Range(\"A3\").Formula = \"=A2+1\"\r\n",
        "    Sheet1.Range(\"B1\").Value = CVErr(2007)\r\n",
        "    WriteErrors = \"done\"\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let manifest = BindingManifest::new()
        .with_output(OutputBinding::new(
            "ratio",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Any,
        ))
        .with_output(OutputBinding::new(
            "error_cell",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Any,
        ));
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("WriteErrors", &[]).expect("write errors");
    assert_eq!(outcome.state, SessionState::Completed);
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("ratio").expect("ratio"),
        OutputValue::Error(teburu::teburu_core::ExcelError::Div0)
    );
    assert_eq!(
        runtime.read_output("error_cell").expect("error cell"),
        OutputValue::Error(teburu::teburu_core::ExcelError::Div0)
    );
    let report = runtime.validate().expect("validate");
    assert!(!report.ok);
    assert!(report.error_analysis.is_some());
    let analysis = runtime.error_analysis().expect("analysis");
    assert!(
        analysis
            .error_cells
            .iter()
            .any(|c| c.error == teburu::teburu_core::ExcelError::Div0)
    );
    assert!(
        analysis
            .output_errors
            .iter()
            .any(|o| o.output == "ratio" && o.excel_error.is_some())
    );
    let explanation = runtime.explain_output("ratio").expect("explain output");
    assert!(explanation.root_causes.iter().any(
        |root| root.location.cell == teburu::teburu_core::CellAddr::parse_a1("A2").expect("A2")
    ));
    let explanation_json = runtime
        .explain_output_json("ratio")
        .expect("explain json")
        .expect("some");
    assert!(explanation_json.contains("teburu.runtime.error-explanation.v1"));
    let validation_json = runtime.validate_json().expect("validation json");
    assert!(validation_json.contains("teburu.runtime.validation.v1"));
    assert!(
        runtime
            .error_analysis_json()
            .expect("analysis json")
            .is_some()
    );
    let session_json = runtime.export_session_json().expect("session json");
    assert!(session_json.contains("teburu.runtime.session-export.v1"));
    let snap_json = runtime.snapshot_json().expect("snapshot json");
    assert!(snap_json.contains("teburu.runtime.session-snapshot.v1"));
    let summary_json = runtime.summary_json().expect("summary json");
    assert!(summary_json.contains("teburu.runtime.session-summary.v1"));
    assert!(
        runtime
            .manifest_json()
            .expect("manifest")
            .contains("teburu.runtime.manifest.v1")
    );
}

#[test]
fn macro_matrix_writes_clears_emit_and_reimport_equivalence() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function FillAndClear() As String\r\n",
        "    Dim data(1 To 2, 1 To 2) As Variant\r\n",
        "    data(1, 1) = 10: data(1, 2) = 20\r\n",
        "    data(2, 1) = 30: data(2, 2) = 40\r\n",
        "    Sheet1.Range(\"A1:B2\").Value = data\r\n",
        "    Sheet1.Range(\"C1\").Formula = \"=SUM(A1:B2)\"\r\n",
        "    Sheet1.Range(\"D1\").Value = \"gone\"\r\n",
        "    Sheet1.Range(\"D1\").ClearContents\r\n",
        "    FillAndClear = CStr(Sheet1.Range(\"C1\").Value) & \"|\" & CStr(Sheet1.Range(\"B2\").Value)\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("D1", CellValue::Text("initial".to_string()))
            .expect("cell");
    });
    let manifest = BindingManifest::new().with_output(OutputBinding::new(
        "grid",
        BindingTarget::range("Sheet1", "A1:B2").expect("target"),
        BindingType::matrix(BindingType::Any),
    ));
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("FillAndClear", &[]).expect("run");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("100|40".to_string()))
    );
    runtime.recalculate().expect("recalc");
    let grid = runtime.read_output("grid").expect("grid");
    let OutputValue::Matrix(matrix) = grid else {
        panic!("expected matrix");
    };
    assert_eq!(matrix.rows(), 2);
    assert_eq!(matrix.cols(), 2);
    assert_eq!(matrix.get(0, 0), Some(&OutputValue::Number(10.0)));
    assert_eq!(matrix.get(1, 1), Some(&OutputValue::Number(40.0)));
    let document = runtime.base_document().clone();
    let sheet = document.workbook().sheet_by_name("Sheet1").expect("sheet");
    assert!(
        sheet
            .cell(teburu::teburu_core::CellAddr::parse_a1("D1").unwrap())
            .is_none()
    );
    let emitted = emit_document_default(&document).expect("emit");
    let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport");
    assert_eq!(
        reimported.vba_project_bytes(),
        Some(project_bytes.as_slice())
    );
    let sheet = reimported
        .workbook()
        .sheet_by_name("Sheet1")
        .expect("sheet");
    assert_eq!(
        sheet
            .cell(teburu::teburu_core::CellAddr::parse_a1("C1").unwrap())
            .and_then(|c| c.formula().map(|f| f.raw_text().to_string())),
        Some("SUM(A1:B2)".to_string())
    );
    assert_eq!(
        sheet
            .cell(teburu::teburu_core::CellAddr::parse_a1("B2").unwrap())
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(40.0))
    );
}

#[test]
fn macro_reads_runtime_input_overlays_and_writes_updates_manifest_outputs() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Mirror() As String\r\n",
        "    Mirror = CStr(Sheet1.Range(\"A1\").Value) & \"|\" & CStr(Sheet1.Range(\"A2\").Value)\r\n",
        "    Sheet1.Range(\"B1\").Value = Sheet1.Range(\"A1\").Value * 10\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |builder| {
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_value("A1", CellValue::Number(1.0))
            .expect("cell");
        builder
            .sheet_mut(0)
            .expect("sheet")
            .set_formula("A2", "=A1*2")
            .expect("formula");
    });
    let manifest = BindingManifest::new()
        .with_input(InputBinding::new(
            "seed",
            BindingTarget::cell("Sheet1", "A1").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "doubled",
            BindingTarget::cell("Sheet1", "A2").expect("target"),
            BindingType::Number,
        ))
        .with_output(OutputBinding::new(
            "mirrored",
            BindingTarget::cell("Sheet1", "B1").expect("target"),
            BindingType::Number,
        ));
    let imported = ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let mut runtime = Runtime::from_document(
        imported.document().clone(),
        manifest,
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    runtime
        .set_input("seed", InputValue::Number(7.0))
        .expect("seed");
    runtime.recalculate().expect("recalc before macro");
    assert_eq!(
        runtime.read_output("doubled").expect("doubled"),
        OutputValue::Number(14.0)
    );
    let outcome = runtime.run_macro("Mirror", &[]).expect("mirror");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Text("7|14".to_string()))
    );
    runtime.recalculate().expect("recalc after macro");
    assert_eq!(
        runtime.read_output("mirrored").expect("mirrored"),
        OutputValue::Number(70.0)
    );
    assert_eq!(
        runtime.read_output("doubled").expect("doubled"),
        OutputValue::Number(14.0)
    );
}

#[test]
fn capability_prefill_parity_for_environment_and_http() {
    let project_bytes = macro_project(concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Public Function Net() As String\r\n",
        "    Net = Environ(\"MODE\") & \":\" & WebService(\"https://example.com/data\")\r\n",
        "End Function\r\n",
    ));
    let workbook_bytes = macro_xlsx(&project_bytes, |_| {});
    let imports = || ImportedWorkbook::from_bytes(&workbook_bytes).expect("import");
    let options = RuntimeOptions::default()
        .with_prefilled_capability(
            "req-1",
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_string()),
            },
        )
        .with_prefilled_capability(
            "req-2",
            CapabilityResult::Http(teburu::teburu_runtime::HttpResponse::new(
                200,
                b"pong".to_vec(),
            )),
        );
    let mut prefilled = Runtime::from_document(
        imports().document().clone(),
        BindingManifest::new(),
        options,
    )
    .expect("runtime");
    attach_default(&mut prefilled, &project_bytes);
    let pre_outcome = prefilled.run_macro("Net", &[]).expect("prefilled");
    assert_eq!(pre_outcome.state, SessionState::Completed);
    assert_eq!(
        pre_outcome.outputs.get("result"),
        Some(&OutputValue::Text("prod:pong".to_string()))
    );

    let mut paused = Runtime::from_document(
        imports().document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut paused, &project_bytes);
    let outcome = paused.run_macro("Net", &[]).expect("start");
    let env_id = outcome.pending_capabilities[0].id.clone();
    let outcome = paused
        .provide_capability_results([(
            env_id,
            CapabilityResult::EnvironmentLookup {
                value: Some("prod".to_string()),
            },
        )])
        .expect("env");
    let http_id = outcome.pending_capabilities[0].id.clone();
    let outcome = paused
        .provide_capability_results([(
            http_id,
            CapabilityResult::Http(teburu::teburu_runtime::HttpResponse::new(
                200,
                b"pong".to_vec(),
            )),
        )])
        .expect("http");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("result"),
        pre_outcome.outputs.get("result")
    );
    assert_eq!(
        paused.vba_report().expect("paused report").steps,
        prefilled.vba_report().expect("prefilled report").steps
    );
    // Prefill by spec/origin? Capability requests use request ids; unknown
    // response ids are rejected atomically.
    let mut runtime = Runtime::from_document(
        imports().document().clone(),
        BindingManifest::new(),
        RuntimeOptions::default(),
    )
    .expect("runtime");
    attach_default(&mut runtime, &project_bytes);
    let outcome = runtime.run_macro("Net", &[]).expect("start2");
    let id = outcome.pending_capabilities[0].id.clone();
    let error = runtime
        .provide_capability_results([(
            teburu::teburu_runtime::RequestId::new("bad-id"),
            CapabilityResult::EnvironmentLookup { value: None },
        )])
        .expect_err("unknown request rejected");
    assert!(matches!(
        error,
        teburu::teburu_runtime::RuntimeError::UnknownRequest { .. }
    ));
    assert_eq!(runtime.session_state(), SessionState::CapabilityRequired);
    assert_eq!(runtime.pending_capabilities()[0].id, id);
}
