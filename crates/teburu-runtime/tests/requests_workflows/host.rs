use super::*;

#[test]
fn mock_host_environment_clipboard_host_objects_external_and_custom() {
    let host = MockHost::new()
        .with_environment("MODE", "test")
        .with_clipboard_text("clip text")
        .with_clipboard_bytes(b"clip bytes".to_vec())
        .with_host_object("Scripting.Dictionary", [("count", "0")])
        .with_external_data("prices", b"12345".to_vec())
        .with_custom_capability("token", InputValue::text("abc"))
        .fail_capability("failing", "boom")
        .timeout_capability("slow");
    let make_rt = || {
        runtime(quote_workbook().build_document(), quote_manifest())
            .with_host_provider(Box::new(host.clone()))
    };
    let run_capability = |rt: &mut WorkbookRuntime, request: CapabilityRequest| -> RunOutcome {
        let name = format!("wf_{}", request.id);
        rt.register_workflow(name.clone(), Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(request.clone()))
        })
        .expect("register");
        rt.run_workflow(&name).expect("run")
    };

    let mut rt = make_rt();
    let env = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "env",
            CapabilityKind::EnvironmentLookup {
                name: "MODE".to_owned(),
            },
        ),
    );
    assert_eq!(
        env.outputs.get("env_value"),
        Some(&OutputValue::Text("test".to_owned()))
    );

    let clip = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "clip",
            CapabilityKind::Clipboard(ClipboardOperation::ReadText),
        ),
    );
    assert_eq!(
        clip.outputs.get("clipboard_text"),
        Some(&OutputValue::Text("clip text".to_owned()))
    );

    let obj = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "obj",
            CapabilityKind::HostObject {
                class: "Scripting.Dictionary".to_owned(),
                arguments: Vec::new(),
            },
        ),
    );
    assert_eq!(
        obj.outputs.get("host_handle"),
        Some(&OutputValue::Text("obj:Scripting.Dictionary".to_owned()))
    );
    assert_eq!(
        obj.outputs.get("host_props"),
        Some(&OutputValue::Text("count=0".to_owned()))
    );

    let external = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "external",
            CapabilityKind::ExternalData {
                source: "prices".to_owned(),
                query: Some("latest".to_owned()),
            },
        ),
    );
    assert_eq!(
        external.outputs.get("external_len"),
        Some(&OutputValue::Integer(5))
    );

    let custom = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "custom",
            CapabilityKind::Custom {
                name: "token".to_owned(),
                parameters: std::collections::BTreeMap::new(),
            },
        ),
    );
    assert_eq!(
        custom.outputs.get("custom_value"),
        Some(&OutputValue::Text("abc".to_owned()))
    );

    // Mock failure and timeout simulation surface as workflow failures.
    let failing = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "failing",
            CapabilityKind::Custom {
                name: "failing".to_owned(),
                parameters: std::collections::BTreeMap::new(),
            },
        ),
    );
    assert_eq!(failing.state, SessionState::Failed);
    assert!(failing.diagnostics.iter().any(|d| d.code == "CAP_FAILED"));

    let slow = run_capability(
        &mut rt,
        CapabilityRequest::new(
            "slow",
            CapabilityKind::Custom {
                name: "slow".to_owned(),
                parameters: std::collections::BTreeMap::new(),
            },
        ),
    );
    assert_eq!(slow.state, SessionState::Failed);
    assert!(slow.diagnostics.iter().any(|d| d.code == "CAP_TIMEOUT"));

    // Write clipboard updates mock state.
    let mut write_rt = make_rt();
    let write = run_capability(
        &mut write_rt,
        CapabilityRequest::new(
            "clip_write",
            CapabilityKind::Clipboard(ClipboardOperation::WriteText {
                text: "new clip".to_owned(),
            }),
        ),
    );
    assert_eq!(write.state, SessionState::Completed);
    assert_eq!(
        write.outputs.get("clipboard_text"),
        Some(&OutputValue::Text("new clip".to_owned()))
    );
}

#[test]
fn mock_host_http_error_timeout_redirect_and_size_simulation() {
    let host = MockHost::new()
        .with_http_response(
            HttpMethod::Get,
            "https://example.com/ok",
            HttpResponse::new(200, b"ok".to_vec()),
        )
        .with_http_error(
            HttpMethod::Get,
            "https://example.com/err",
            "connection reset",
        )
        .with_http_timeout(HttpMethod::Get, "https://example.com/slow", "timed out")
        .with_http_response(
            HttpMethod::Get,
            "https://example.com/redirect",
            HttpResponse::new(302, Vec::new()).with_final_url("https://example.com/final"),
        );
    let policy = CapabilityPolicy::new()
        .with_allowlist(["example.com"])
        .with_require_consent(false);
    let run = |rt: &mut WorkbookRuntime, request: CapabilityRequest| -> RunOutcome {
        let name = format!("wf_{}", request.id);
        rt.register_workflow(name.clone(), Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(request.clone()))
        })
        .expect("register");
        rt.run_workflow(&name).expect("run")
    };

    let mut rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(host.clone()));
    let ok = run(
        &mut rt,
        CapabilityRequest::new(
            "ok",
            CapabilityKind::Http(HttpRequestSpec::get("https://example.com/ok")),
        )
        .with_policy(policy.clone()),
    );
    assert_eq!(
        ok.outputs.get("http_status"),
        Some(&OutputValue::Integer(200))
    );
    let err = run(
        &mut rt,
        CapabilityRequest::new(
            "err",
            CapabilityKind::Http(HttpRequestSpec::get("https://example.com/err")),
        )
        .with_policy(policy.clone()),
    );
    assert_eq!(err.state, SessionState::Failed);
    assert!(err.diagnostics.iter().any(|d| d.code == "CAP_FAILED"));
    let timeout = run(
        &mut rt,
        CapabilityRequest::new(
            "slow",
            CapabilityKind::Http(HttpRequestSpec::get("https://example.com/slow")),
        )
        .with_policy(policy.clone()),
    );
    assert_eq!(timeout.state, SessionState::Failed);
    assert!(timeout.diagnostics.iter().any(|d| d.code == "CAP_TIMEOUT"));

    // Redirects are rejected unless allowed by policy metadata.
    let redirect_request = CapabilityRequest::new(
        "redirect",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/redirect")),
    )
    .with_policy(policy.clone());
    let mut redirect_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(host.clone()));
    redirect_rt
        .register_workflow("redirect", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(redirect_request.clone()))
        })
        .expect("register");
    // Auto-resolved invalid capability response fails the run with an API error.
    let error = redirect_rt
        .run_workflow("redirect")
        .expect_err("redirect not allowed");
    assert!(matches!(
        error,
        RuntimeError::InvalidCapabilityResponse { .. }
    ));
    assert_eq!(redirect_rt.session_state(), SessionState::Failed);

    let allowed_redirect = CapabilityRequest::new(
        "redirect_ok",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/redirect")),
    )
    .with_policy(policy.with_allow_redirects(true));
    let mut allowed_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(host));
    allowed_rt
        .register_workflow("redirect_ok", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(allowed_redirect.clone()))
        })
        .expect("register");
    let outcome = allowed_rt
        .run_workflow("redirect_ok")
        .expect("run redirect");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("http_status"),
        Some(&OutputValue::Integer(302))
    );

    // MockHost can simulate response size policy via explicit oversized body.
    let small_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_network_response_bytes(2)),
    );
    let mut small_rt = small_rt.with_host_provider(Box::new(MockHost::new().with_http_response(
        HttpMethod::Get,
        "https://example.com/big",
        HttpResponse::new(200, b"too big".to_vec()),
    )));
    let request = CapabilityRequest::new(
        "big",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/big")),
    )
    .with_policy(CapabilityPolicy::new().with_allowlist(["example.com"]));
    // Use prefill to bypass host allowlist consent semantics and exercise size rejection.
    small_rt
        .register_workflow("big", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(request.clone()))
        })
        .expect("register");
    small_rt.prefill_capability(
        "big",
        CapabilityResult::Http(HttpResponse::new(200, b"too big".to_vec())),
    );
    assert!(matches!(
        small_rt.run_workflow("big"),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
}

#[test]
fn session_export_captures_pending_requests_and_messages() {
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow_simple("prompt", || Box::new(PromptWorkflow { stage: 0 }))
        .expect("register");
    rt.recalculate().expect("recalc");
    rt.run_workflow("prompt").expect("run");
    let export = rt.export_session().expect("export pending");
    assert_eq!(export.state, SessionState::InputRequired);
    assert_eq!(export.pending_inputs, vec![RequestId::new("ask_name")]);
    assert_eq!(export.messages.len(), 1);
    assert!(!export.dirty);
    assert!(export.outputs.contains_key("total"));
}

#[test]
fn capability_response_decline_via_protocol() {
    let request = CapabilityRequest::new(
        "cap",
        CapabilityKind::EnvironmentLookup {
            name: "X".to_owned(),
        },
    );
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow("cap", Vec::new(), move || {
        Box::new(CapabilityWorkflow::new(request.clone()))
    })
    .expect("register");
    rt.run_workflow("cap").expect("run");
    assert_eq!(rt.session_state(), SessionState::CapabilityRequired);
    let outcome = rt.decline_capability("cap").expect("decline");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DECLINED"));
    assert_eq!(
        rt.decline_capability("cap").expect("idempotent").state,
        SessionState::Failed
    );
}

#[test]
fn mock_host_enforces_parsed_host_and_redirect_destination_policy() {
    let mut host = MockHost::new()
        .denying_http_host("evil.com")
        .with_http_response(
            HttpMethod::Get,
            "https://evil.com:443/data",
            HttpResponse::new(200, b"secret".to_vec()),
        )
        .with_http_response(
            HttpMethod::Get,
            "https://user@evil.com/data",
            HttpResponse::new(200, b"secret".to_vec()),
        )
        .with_http_response(
            HttpMethod::Get,
            "https://example.com:443/ok",
            HttpResponse::new(200, b"ok".to_vec()),
        )
        .with_http_response(
            HttpMethod::Get,
            "https://example.com/bounce-disallowed",
            HttpResponse::new(200, b"oops".to_vec()).with_final_url("https://other.org/exfil"),
        )
        .with_http_response(
            HttpMethod::Get,
            "https://example.com/bounce-denied",
            HttpResponse::new(200, b"oops".to_vec()).with_final_url("https://evil.com:443/exfil"),
        );

    let evil_policy = CapabilityPolicy::new()
        .with_allowlist(["evil.com"])
        .with_require_consent(false);
    for url in ["https://evil.com:443/data", "https://user@evil.com/data"] {
        let req = CapabilityRequest::new("deny", CapabilityKind::Http(HttpRequestSpec::get(url)))
            .with_policy(evil_policy.clone());
        assert!(
            matches!(
                host.resolve_capability(&req),
                Some(CapabilityResult::Denied { .. })
            ),
            "expected deny for {url}"
        );
    }

    let ok_req = CapabilityRequest::new(
        "port_ok",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com:443/ok")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["example.com"])
            .with_require_consent(false),
    );
    assert!(matches!(
        host.resolve_capability(&ok_req),
        Some(CapabilityResult::Http(resp)) if resp.status == 200
    ));

    let redirect_policy = CapabilityPolicy::new()
        .with_allowlist(["example.com"])
        .with_allow_redirects(true)
        .with_require_consent(false);
    for url in [
        "https://example.com/bounce-disallowed",
        "https://example.com/bounce-denied",
    ] {
        let req = CapabilityRequest::new("bounce", CapabilityKind::Http(HttpRequestSpec::get(url)))
            .with_policy(redirect_policy.clone());
        assert!(
            matches!(
                host.resolve_capability(&req),
                Some(CapabilityResult::Denied { .. })
            ),
            "expected redirect deny for {url}"
        );
    }
}
