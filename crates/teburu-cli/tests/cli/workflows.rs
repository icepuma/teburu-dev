use super::*;

#[test]
fn run_workflow_prompt_suspend_resume_decline_and_prefill() {
    let temp = TempDir::new("workflow-prompt");
    let (workbook, manifest, inputs) = workflow_setup(&temp);

    let suspended = run_workflow(&workbook, &manifest, &inputs, "prompt", &[]);
    assert_eq!(suspended.code, 3, "stderr: {}", suspended.stderr);
    let value = suspended.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("input_required")
    );
    let pending = value
        .as_object()
        .and_then(|o| o.get("pending_inputs"))
        .and_then(JsonValue::as_array)
        .expect("pending inputs");
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0]
            .as_object()
            .and_then(|o| o.get("id"))
            .and_then(JsonValue::as_str),
        Some("prompt")
    );
    assert_eq!(
        pending[0]
            .as_object()
            .and_then(|o| o.get("spec"))
            .and_then(|s| s.get("kind"))
            .and_then(|k| k.get("kind"))
            .and_then(JsonValue::as_str),
        Some("prompt")
    );
    let messages = value
        .as_object()
        .and_then(|o| o.get("messages"))
        .and_then(JsonValue::as_array)
        .expect("messages");
    assert!(!messages.is_empty());

    let responses = temp.write_str(
        "responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"inputs":{"prompt":{"kind":"text","value":"Ada"}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "prompt",
        &["--responses", &responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("completed")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("value"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("Ada")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("pending_inputs"))
            .and_then(JsonValue::as_array)
            .map(Vec::len),
        Some(0)
    );

    let declined = temp.write_str(
        "decline.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"declined_inputs":["prompt"]}"#,
    );
    let result = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "prompt",
        &["--responses", &declined],
    );
    assert_eq!(result.code, 1, "stderr: {}", result.stderr);
    let value = result.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("failed")
    );
    let diagnostics = value
        .as_object()
        .and_then(|o| o.get("diagnostics"))
        .and_then(JsonValue::as_array)
        .expect("diagnostics");
    assert!(diagnostics.iter().any(|d| {
        d.as_object()
            .and_then(|o| o.get("code"))
            .and_then(JsonValue::as_str)
            == Some("USER_DECLINED")
    }));

    // Prefill resolves before suspension without needing responses.
    let prefill = temp.write_str(
        "prefill.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"inputs":{"value":{"kind":"text","value":"Prefilled"}}}"#,
    );
    let prefilled = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "prompt",
        &["--prefill", &prefill],
    );
    assert_eq!(prefilled.code, 0, "stderr: {}", prefilled.stderr);
    let value = prefilled.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("completed")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("value"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("Prefilled")
    );

    // Invalid response plan schema fails closed.
    let bad_plan = temp.write_str(
        "bad-plan.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":2,"inputs":{}}"#,
    );
    let result = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "prompt",
        &["--responses", &bad_plan],
    );
    assert_eq!(result.code, 2);
    assert_eq!(
        result
            .error_json()
            .as_object()
            .and_then(|o| o.get("error"))
            .and_then(|e| e.get("kind"))
            .and_then(JsonValue::as_str),
        Some("automation")
    );
}

#[test]
fn run_workflow_form_vfs_http_host_object_and_pending_capability() {
    let temp = TempDir::new("workflow-capability");
    let (workbook, manifest, inputs) = workflow_setup(&temp);

    let form_suspended = run_workflow(&workbook, &manifest, &inputs, "form", &[]);
    assert_eq!(form_suspended.code, 3);
    let value = form_suspended.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("input_required")
    );
    let pending = value
        .as_object()
        .and_then(|o| o.get("pending_inputs"))
        .and_then(JsonValue::as_array)
        .expect("pending");
    assert_eq!(
        pending[0]
            .as_object()
            .and_then(|o| o.get("spec"))
            .and_then(|s| s.get("kind"))
            .and_then(|k| k.get("kind"))
            .and_then(JsonValue::as_str),
        Some("form")
    );
    let form_fields = pending[0]
        .as_object()
        .and_then(|o| o.get("spec"))
        .and_then(|s| s.get("kind"))
        .and_then(|k| k.get("form"))
        .and_then(|f| f.get("fields"))
        .and_then(JsonValue::as_array)
        .expect("form fields");
    assert_eq!(form_fields.len(), 3);

    let form_responses = temp.write_str(
        "form-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"inputs":{"form":{"kind":"form","fields":{"name":{"kind":"text","value":"Ada"},"quantity":{"kind":"integer","value":3},"priority":{"kind":"text","value":"high"}}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "form",
        &["--responses", &form_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("name"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("Ada")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("quantity"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(3)
    );

    let vfs_responses = temp.write_str(
        "vfs-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"vfs":{"kind":"vfs","result":{"kind":"data","data_base64":"aGVsbG8="}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "vfs",
        &["--responses", &vfs_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("vfs_data"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("hello")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("vfs_bytes"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(5)
    );

    let http_suspended = run_workflow(&workbook, &manifest, &inputs, "http", &[]);
    assert_eq!(http_suspended.code, 3);
    let value = http_suspended.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("capability_required")
    );
    let pending_caps = value
        .as_object()
        .and_then(|o| o.get("pending_capabilities"))
        .and_then(JsonValue::as_array)
        .expect("pending capabilities");
    assert_eq!(
        pending_caps[0]
            .as_object()
            .and_then(|o| o.get("id"))
            .and_then(JsonValue::as_str),
        Some("http")
    );
    assert_eq!(
        pending_caps[0]
            .as_object()
            .and_then(|o| o.get("policy"))
            .and_then(|p| p.get("require_consent"))
            .and_then(JsonValue::as_bool),
        Some(false)
    );

    let http_responses = temp.write_str(
        "http-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"http":{"kind":"http","response":{"status":200,"headers":{"Content-Type":"text/plain"},"body_base64":"b2s=","final_url":"https://example.com/final"}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "http",
        &["--responses", &http_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("http_status"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_i64),
        Some(200)
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("http_body"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("ok")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("http_final_url"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("https://example.com/final")
    );

    let host_responses = temp.write_str(
        "host-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"host_object":{"kind":"host_object","handle":"obj:Scripting.Dictionary","properties":{"alpha":"1","beta":"2"}}}}"#,
    );
    let completed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "host_object",
        &["--responses", &host_responses],
    );
    assert_eq!(completed.code, 0, "stderr: {}", completed.stderr);
    let value = completed.json();
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("host_handle"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("obj:Scripting.Dictionary")
    );
    assert_eq!(
        value
            .as_object()
            .and_then(|o| o.get("workflow_outputs"))
            .and_then(|o| o.get("host_properties"))
            .and_then(|o| o.get("value"))
            .and_then(JsonValue::as_str),
        Some("alpha=1;beta=2")
    );

    let denied_responses = temp.write_str(
        "denied-responses.json",
        r#"{"schema":"teburu.cli.responses.v1","schema_version":1,"capabilities":{"http":{"kind":"denied","reason":"policy"}}}"#,
    );
    let failed = run_workflow(
        &workbook,
        &manifest,
        &inputs,
        "http",
        &["--responses", &denied_responses],
    );
    assert_eq!(failed.code, 1);
    assert_eq!(
        failed
            .json()
            .as_object()
            .and_then(|o| o.get("state"))
            .and_then(JsonValue::as_str),
        Some("failed")
    );
}
