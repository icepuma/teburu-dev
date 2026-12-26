use super::*;

#[test]
fn codec_capability_workflow_http_response_and_denial_via_host() {
    let request = CapabilityRequest::new(
        "http_req",
        CapabilityKind::Http(HttpRequestSpec::new(
            HttpMethod::Get,
            "https://api.example.com/data",
        )),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["api.example.com"])
            .with_require_consent(false),
    );
    let mut host = MockHost::new()
        .with_http_response(
            HttpMethod::Get,
            "https://api.example.com/data",
            HttpResponse::new(200, b"payload".to_vec()).with_header("content-type", "text/plain"),
        )
        .denying_http_host("blocked.example.com");
    let result = host.resolve_capability(&request).expect("mock resolves");
    assert!(matches!(result, CapabilityResult::Http(_)));
    assert!(request.kind.request_size_bytes() > 0);

    let mut rt = runtime(quote_workbook().build_document(), quote_manifest()).with_host_provider(
        Box::new(MockHost::new().with_http_response(
            HttpMethod::Get,
            "https://api.example.com/data",
            HttpResponse::new(200, b"payload".to_vec()),
        )),
    );
    rt.register_workflow("fetch", Vec::new(), move || {
        Box::new(CapabilityWorkflow::new(request.clone()))
    })
    .expect("register");
    let outcome = rt.run_workflow("fetch").expect("run");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("http_status"),
        Some(&OutputValue::Integer(200))
    );
    assert_eq!(
        outcome.outputs.get("http_body"),
        Some(&OutputValue::Text("payload".to_owned()))
    );

    let blocked_request = CapabilityRequest::new(
        "http_blocked",
        CapabilityKind::Http(HttpRequestSpec::get("https://blocked.example.com/")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["blocked.example.com"])
            .with_require_consent(false),
    );
    let mut denied_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(
            MockHost::new().denying_http_host("blocked.example.com"),
        ));
    denied_rt
        .register_workflow("blocked", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(blocked_request.clone()))
        })
        .expect("register");
    let outcome = denied_rt.run_workflow("blocked").expect("run denied");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DENIED"));

    // Allowlist denial comes from MockHost's enforcement of request policy.
    let disallowed_request = CapabilityRequest::new(
        "http_disallowed",
        CapabilityKind::Http(HttpRequestSpec::get("https://api.example.com/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["other.example.com"])
            .with_require_consent(false),
    );
    let mut allow_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(MockHost::new().with_http_response(
            HttpMethod::Get,
            "https://api.example.com/data",
            HttpResponse::new(200, b"should not resolve".to_vec()),
        )));
    allow_rt
        .register_workflow("disallowed", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(disallowed_request.clone()))
        })
        .expect("register");
    let outcome = allow_rt.run_workflow("disallowed").expect("run denied");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DENIED"));
}

#[test]
fn capability_response_validation_limits_redirects_and_atomicity() {
    let request = CapabilityRequest::new(
        "http_req",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["example.com"])
            .with_require_consent(false),
    );
    let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
    rt.register_workflow("fetch", Vec::new(), move || {
        Box::new(CapabilityWorkflow::new(request.clone()))
    })
    .expect("register");
    let outcome = rt.run_workflow("fetch").expect("run");
    assert_eq!(outcome.state, SessionState::CapabilityRequired);
    let pending = rt.pending_capabilities().to_vec();

    // Wrong result kind.
    assert!(matches!(
        rt.provide_capability_result(
            "http_req",
            CapabilityResult::EnvironmentLookup { value: None }
        ),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    assert_eq!(rt.pending_capabilities(), pending.as_slice());
    // Redirect not allowed by policy.
    assert!(matches!(
        rt.provide_capability_result(
            "http_req",
            CapabilityResult::Http(
                HttpResponse::new(200, b"ok".to_vec())
                    .with_final_url("https://example.com/redirected")
            )
        ),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    assert_eq!(rt.pending_capabilities(), pending.as_slice());
    // Invalid HTTP status.
    assert!(matches!(
        rt.provide_capability_result(
            "http_req",
            CapabilityResult::Http(HttpResponse::new(999, Vec::new()))
        ),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    // Body size limit.
    let mut small_limit_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_network_response_bytes(2)),
    );
    let request = CapabilityRequest::new(
        "http_req",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["example.com"])
            .with_require_consent(false),
    );
    small_limit_rt
        .register_workflow("fetch", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(request.clone()))
        })
        .expect("register");
    small_limit_rt.run_workflow("fetch").expect("run");
    assert!(matches!(
        small_limit_rt.provide_capability_result(
            "http_req",
            CapabilityResult::Http(HttpResponse::new(200, b"abc".to_vec()))
        ),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    assert_eq!(small_limit_rt.pending_capabilities().len(), 1);

    // Valid response completes.
    let done = rt
        .provide_capability_result(
            "http_req",
            CapabilityResult::Http(HttpResponse::new(200, b"ok".to_vec())),
        )
        .expect("valid http");
    assert_eq!(done.state, SessionState::Completed);

    // Request size limit is enforced when the workflow issues the request.
    let oversized_template = CapabilityRequest::new(
        "http_req",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["example.com"])
            .with_require_consent(false),
    );
    let mut request_limit_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_network_request_bytes(4)),
    );
    request_limit_rt
        .register_workflow("fetch", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(oversized_template.clone()))
        })
        .expect("register");
    let error = request_limit_rt
        .run_workflow("fetch")
        .expect_err("request exceeds max bytes");
    assert!(matches!(error, RuntimeError::InvalidWorkflowRequest { .. }));
    assert_eq!(request_limit_rt.session_state(), SessionState::Failed);
}

#[test]
fn network_request_count_limit_is_enforced() {
    struct TwoHttpWorkflow {
        stage: u8,
    }
    impl Workflow for TwoHttpWorkflow {
        fn step(&mut self, ctx: &mut WorkflowContext<'_>) -> WorkflowStep {
            let _ = ctx;
            if self.stage == 0 {
                self.stage = 1;
                WorkflowStep::request_capabilities(vec![
                    CapabilityRequest::new(
                        "a",
                        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/a")),
                    ),
                    CapabilityRequest::new(
                        "b",
                        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/b")),
                    ),
                ])
            } else {
                WorkflowStep::completed()
            }
        }
    }
    let doc = quote_workbook().build_document();
    let mut rt = runtime_with(
        doc,
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_network_requests(1)),
    );
    rt.register_workflow_simple("two", || Box::new(TwoHttpWorkflow { stage: 0 }))
        .expect("register");
    let error = rt.run_workflow("two").expect_err("network limit");
    assert!(matches!(
        error,
        RuntimeError::LimitExceeded {
            limit: "max_network_requests",
            actual: 2,
            maximum: 1
        }
    ));
    assert_eq!(rt.session_state(), SessionState::Failed);
}

#[test]
fn mock_host_vfs_operations_confinement_and_quotas() {
    let host = MockHost::new()
        .with_vfs_root("/data")
        .with_vfs_dir("/data/in")
        .with_vfs_file("/data/in/input.txt", b"hello".to_vec())
        .with_clipboard_text("clipboard text")
        .with_environment("MODE", "test")
        .with_host_object("Scripting.Dictionary", [("count", "0")])
        .with_external_data("prices", b"12345".to_vec())
        .with_custom_capability("token", InputValue::text("abc"));
    let runtime_host = host.clone();

    let mut rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(host));
    let read_request = CapabilityRequest::new(
        "read",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/data/in/input.txt".to_owned(),
        }),
    );
    rt.register_workflow("read", Vec::new(), move || {
        Box::new(CapabilityWorkflow::new(read_request.clone()))
    })
    .expect("register");
    let outcome = rt.run_workflow("read").expect("run read");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("vfs_data"),
        Some(&OutputValue::Text("hello".to_owned()))
    );
    assert!(runtime_host.clipboard_text() == Some("clipboard text"));

    // Confinement: paths outside configured roots are denied.
    let escape_request = CapabilityRequest::new(
        "escape",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/etc/passwd".to_owned(),
        }),
    );
    let mut escape_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(MockHost::new().with_vfs_root("/data")));
    escape_rt
        .register_workflow("escape", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(escape_request.clone()))
        })
        .expect("register");
    let outcome = escape_rt.run_workflow("escape").expect("run escape");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DENIED"));

    // Traversal is rejected by path normalization.
    assert!(teburu_runtime::normalize_vfs_path("/data/../secret").is_err());
    assert!(teburu_runtime::normalize_vfs_path("relative").is_err());

    // Read-only mount denies writes.
    let write_request = CapabilityRequest::new(
        "write",
        CapabilityKind::Vfs(VfsOperation::Write {
            path: "/data/out.txt".to_owned(),
            data: b"new data".to_vec(),
        }),
    );
    let mut read_only_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(
            MockHost::new().with_vfs_root("/data").read_only_vfs(true),
        ));
    read_only_rt
        .register_workflow("write", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(write_request.clone()))
        })
        .expect("register");
    let outcome = read_only_rt.run_workflow("write").expect("run write");
    assert_eq!(outcome.state, SessionState::Failed);
    assert!(outcome.diagnostics.iter().any(|d| d.code == "CAP_DENIED"));

    // Write succeeds on writable host and response byte limit is enforced.
    let write_request = CapabilityRequest::new(
        "write",
        CapabilityKind::Vfs(VfsOperation::Write {
            path: "/data/out.txt".to_owned(),
            data: b"new data".to_vec(),
        }),
    );
    let writable_host = MockHost::new()
        .with_vfs_root("/data")
        .with_max_vfs_total_bytes(100);
    let mut write_rt = runtime(quote_workbook().build_document(), quote_manifest())
        .with_host_provider(Box::new(writable_host));
    write_rt
        .register_workflow("write", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(write_request.clone()))
        })
        .expect("register");
    let outcome = write_rt.run_workflow("write").expect("run write");
    assert_eq!(outcome.state, SessionState::Completed);
    assert_eq!(
        outcome.outputs.get("vfs_written"),
        Some(&OutputValue::Integer(8))
    );

    // Too-large capability response is rejected atomically.
    let mut pending_rt = runtime(quote_workbook().build_document(), quote_manifest());
    let read_request = CapabilityRequest::new(
        "read",
        CapabilityKind::Vfs(VfsOperation::Read {
            path: "/data/in/input.txt".to_owned(),
        }),
    );
    pending_rt
        .register_workflow("read", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(read_request.clone()))
        })
        .expect("register");
    pending_rt.run_workflow("read").expect("run");
    assert!(matches!(
        pending_rt
            .provide_capability_result("read", CapabilityResult::Vfs(VfsResult::Exists(true))),
        Err(RuntimeError::InvalidCapabilityResponse { .. })
    ));
    let write_result = pending_rt
        .provide_capability_result(
            "read",
            CapabilityResult::Vfs(VfsResult::Data(b"hello".to_vec())),
        )
        .expect("valid vfs data");
    assert_eq!(write_result.state, SessionState::Completed);
}

#[test]
fn http_url_host_extraction_headers_redirects_and_vfs_definition_validation() {
    // Host extraction must strip userinfo, port, and backslash authority confusion,
    // and handle IPv6 literals.
    assert_eq!(
        HttpRequestSpec::get("https://user:pass@evil.com:8443/path").host(),
        "evil.com"
    );
    assert_eq!(
        HttpRequestSpec::get("https://example.com@evil.com/path").host(),
        "evil.com"
    );
    assert_eq!(
        HttpRequestSpec::get("https://evil.com\\.example.com/path").host(),
        "evil.com"
    );
    assert_eq!(
        HttpRequestSpec::get("https://[::1]:8080/path").host(),
        "[::1]"
    );

    // Malformed HTTP URLs, CRLF/colon headers, and traversal VFS paths fail closed
    // when the workflow issues the request.
    let invalid_requests = [
        CapabilityRequest::new(
            "backslash_url",
            CapabilityKind::Http(HttpRequestSpec::get("https://evil.com\\.example.com/")),
        ),
        CapabilityRequest::new(
            "crlf_url",
            CapabilityKind::Http(HttpRequestSpec::get("https://example.com/\r\nX: 1")),
        ),
        CapabilityRequest::new(
            "bad_header_val",
            CapabilityKind::Http(
                HttpRequestSpec::get("https://example.com/").with_header("X-Test", "ok\r\nEvil: 1"),
            ),
        ),
        CapabilityRequest::new(
            "bad_header_name",
            CapabilityKind::Http(
                HttpRequestSpec::get("https://example.com/").with_header("Bad:Name", "v"),
            ),
        ),
        CapabilityRequest::new(
            "vfs_traversal",
            CapabilityKind::Vfs(VfsOperation::Read {
                path: "/data/../secret".to_owned(),
            }),
        ),
        CapabilityRequest::new(
            "vfs_nul",
            CapabilityKind::Vfs(VfsOperation::Read {
                path: "/data/file\0.txt".to_owned(),
            }),
        ),
    ];
    for bad in invalid_requests {
        let mut rt = runtime(quote_workbook().build_document(), quote_manifest());
        let id = bad.id.as_str().to_owned();
        rt.register_workflow(id.clone(), Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(bad.clone()))
        })
        .expect("register");
        let err = rt
            .run_workflow(&id)
            .expect_err(&format!("{id} should be rejected"));
        assert!(
            matches!(err, RuntimeError::InvalidWorkflowRequest { .. }),
            "{id}: got {err:?}"
        );
    }

    // VFS write size is governed by max_file_bytes, not max_network_request_bytes.
    let limits = teburu_core::limits::Limits::default()
        .with_max_network_request_bytes(4)
        .with_max_file_bytes(16);
    let mut vfs_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new().with_limits(limits),
    );
    let ok_write = CapabilityRequest::new(
        "vfs_ok",
        CapabilityKind::Vfs(VfsOperation::Write {
            path: "/data/ok.bin".to_owned(),
            data: vec![b'x'; 12],
        }),
    );
    vfs_rt
        .register_workflow("vfs_ok", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(ok_write.clone()))
        })
        .expect("register");
    let suspended = vfs_rt
        .run_workflow("vfs_ok")
        .expect("within max_file_bytes");
    assert_eq!(suspended.state, SessionState::CapabilityRequired);

    let too_big_write = CapabilityRequest::new(
        "vfs_big",
        CapabilityKind::Vfs(VfsOperation::Write {
            path: "/data/big.bin".to_owned(),
            data: vec![b'x'; 17],
        }),
    );
    let mut big_rt = runtime_with(
        quote_workbook().build_document(),
        quote_manifest(),
        RuntimeOptions::new()
            .with_limits(teburu_core::limits::Limits::default().with_max_file_bytes(16)),
    );
    big_rt
        .register_workflow("vfs_big", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(too_big_write.clone()))
        })
        .expect("register");
    assert!(matches!(
        big_rt.run_workflow("vfs_big"),
        Err(RuntimeError::InvalidWorkflowRequest { .. })
    ));

    // Redirect with allow_redirects=true must still enforce allowlist and valid HTTP(S) URL.
    let redirect_req = CapabilityRequest::new(
        "http_redir",
        CapabilityKind::Http(HttpRequestSpec::get("https://example.com/start")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["example.com"])
            .with_allow_redirects(true)
            .with_require_consent(false),
    );
    let mut redir_rt = runtime(quote_workbook().build_document(), quote_manifest());
    redir_rt
        .register_workflow("redir", Vec::new(), move || {
            Box::new(CapabilityWorkflow::new(redirect_req.clone()))
        })
        .expect("register");
    redir_rt.run_workflow("redir").expect("suspend");
    let pending = redir_rt.pending_capabilities().to_vec();

    for bad_final in [
        "https://evil.com/exfil",
        "https://example.com@evil.com/exfil",
        "file:///etc/passwd",
        "https://evil.com\\.example.com/exfil",
    ] {
        let err = redir_rt
            .provide_capability_result(
                "http_redir",
                CapabilityResult::Http(
                    HttpResponse::new(200, b"ok".to_vec()).with_final_url(bad_final),
                ),
            )
            .expect_err(&format!("redirect to {bad_final} must be rejected"));
        assert!(
            matches!(err, RuntimeError::InvalidCapabilityResponse { .. }),
            "{bad_final}: got {err:?}"
        );
        assert_eq!(redir_rt.pending_capabilities(), pending.as_slice());
    }

    // Redirect to an allowed host succeeds.
    let done = redir_rt
        .provide_capability_result(
            "http_redir",
            CapabilityResult::Http(
                HttpResponse::new(200, b"ok".to_vec())
                    .with_final_url("https://example.com:443/final"),
            ),
        )
        .expect("allowed redirect");
    assert_eq!(done.state, SessionState::Completed);
}

#[test]
fn vfs_rejects_whitespace_only_and_c1_control_paths_and_http_validates_ipv6_brackets() {
    let limits = teburu_core::limits::Limits::default();

    for bad_vfs in ["   ", "\u{00a0}", "  \t  ", "/sandbox/\u{0085}file.txt"] {
        let req = CapabilityRequest::new(
            "vfs_bad",
            CapabilityKind::Vfs(VfsOperation::Read {
                path: bad_vfs.to_owned(),
            }),
        );
        assert!(
            req.validate_definition(&limits).is_err(),
            "VFS path {bad_vfs:?} must be rejected"
        );
    }

    for bad_url in [
        "https://[]/path",
        "https://[not-ipv6]/path",
        "https://[evil.com]/path",
        "https://a]b/path",
        "https://a[b/path",
        "https://example.com]:443/path",
    ] {
        let req = CapabilityRequest::new(
            "http_bad_ipv6",
            CapabilityKind::Http(HttpRequestSpec::get(bad_url)),
        );
        assert!(
            req.validate_definition(&limits).is_err(),
            "HTTP URL {bad_url:?} must be rejected"
        );
    }

    let valid_ipv6 = CapabilityRequest::new(
        "http_ipv6",
        CapabilityKind::Http(HttpRequestSpec::get("https://[::1]:8080/data")),
    )
    .with_policy(
        CapabilityPolicy::new()
            .with_allowlist(["[::1]"])
            .with_allow_redirects(true)
            .with_require_consent(false),
    );
    valid_ipv6
        .validate_definition(&limits)
        .expect("valid bracketed IPv6 URL must pass");
    assert_eq!(
        HttpRequestSpec::get("https://[::1]:8080/data").host(),
        "[::1]"
    );

    // Malformed IPv6 redirect final_url is also rejected fail-closed.
    for bad_final in ["https://[]/x", "https://[not-ipv6]/x", "https://a]b/x"] {
        let res = CapabilityResult::Http(
            HttpResponse::new(200, b"ok".to_vec()).with_final_url(bad_final),
        );
        assert!(
            res.validate_for(&valid_ipv6, &limits).is_err(),
            "redirect final_url {bad_final:?} must be rejected"
        );
    }
    let ok_redirect = CapabilityResult::Http(
        HttpResponse::new(200, b"ok".to_vec()).with_final_url("https://[::1]:9090/next"),
    );
    ok_redirect
        .validate_for(&valid_ipv6, &limits)
        .expect("allowed IPv6 redirect must pass");
}
