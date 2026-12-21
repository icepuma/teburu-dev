//! Network capability tests: URL/allowlist/SSRF policy, limits, redirects,
//! deterministic mock transport, VBA `WEBSERVICE`/XMLHTTP integration, async
//! suspension, and effect reporting.

use std::collections::BTreeMap;

use teburu_vba::{
    CapabilityKind, CapabilityResult, ExecutionLimits, HostServices, HttpRequest, HttpResponse,
    Interpreter, MockResponse, MockTransport, NetworkError, NetworkPolicy, NetworkRuntime,
    PendingInteractionKind, Program, SandboxHost, Transport, Value, VbaSession,
    host_matches_pattern, parse_http_url, validate_request,
};

fn runtime(policy: NetworkPolicy, transport: MockTransport) -> NetworkRuntime<MockTransport> {
    NetworkRuntime::new(policy, transport)
}

#[test]
fn url_parser_accepts_http_https_and_normalizes_host() {
    let parsed = parse_http_url("HTTPS://API.Example.COM.:8443/v1?q=1#frag").unwrap();
    assert_eq!(parsed.scheme, "https");
    assert_eq!(parsed.host, "api.example.com");
    assert_eq!(parsed.port, 8443);
    assert_eq!(parsed.path, "/v1?q=1");
    assert!(parsed.explicit_port);
    let default = parse_http_url("http://example.com").unwrap();
    assert_eq!(default.port, 80);
    assert_eq!(default.path, "/");
}

#[test]
fn url_parser_rejects_unsafe_forms() {
    for url in [
        "",
        "ftp://example.com",
        "file:///etc/passwd",
        "https://user:pass@example.com/",
        "https://example.com\\@evil.test/",
        "https://ex%61mple.com/",
        "https://[::1/",
        "https://example.com:0/",
        "https://example.com:99999/",
        "https://example.com with space/",
        "https:///nohost",
    ] {
        assert!(
            parse_http_url(url).is_err(),
            "URL should be rejected: {url}"
        );
    }
    assert!(matches!(
        parse_http_url("gopher://example.com/"),
        Err(NetworkError::UnsupportedScheme(_))
    ));
    let long = format!("https://example.com/{}", "a".repeat(9000));
    assert!(matches!(
        parse_http_url(&long),
        Err(NetworkError::UrlTooLong(_))
    ));
}

#[test]
fn allowlist_matching_is_suffix_safe() {
    assert!(host_matches_pattern("example.com", "example.com"));
    assert!(host_matches_pattern("api.example.com", "*.example.com"));
    assert!(host_matches_pattern(
        "deep.api.example.com",
        "*.example.com"
    ));
    assert!(!host_matches_pattern("evilexample.com", "*.example.com"));
    assert!(!host_matches_pattern("evil-example.com", "*.example.com"));
    assert!(!host_matches_pattern(
        "example.com.attacker.test",
        "example.com"
    ));
    assert!(!host_matches_pattern("api.example.com", "example.com"));
    assert!(!host_matches_pattern("anything.test", "*."));
    assert!(!host_matches_pattern("anything.test", ""));
    assert!(!host_matches_pattern("anything.test", "**.example.com"));
    assert!(host_matches_pattern("anything.test", "*"));
}

#[test]
fn runtime_denies_unlisted_hosts_and_empty_allowlist() {
    let transport = MockTransport::new().with_default(MockResponse::ok_text("ok"));
    let mut blocked = runtime(NetworkPolicy::default(), transport.clone());
    let error = blocked
        .execute(&HttpRequest::get("https://example.com/"))
        .expect_err("empty allowlist denies");
    assert_eq!(error.code(), "vba.network.host_not_allowed");

    let mut runtime_ok = runtime(NetworkPolicy::allow(["example.com"]), transport);
    let response = runtime_ok
        .execute(&HttpRequest::get("https://example.com/x"))
        .expect("allowed");
    assert_eq!(response.status, 200);
    assert_eq!(runtime_ok.requests_used(), 1);

    let error = runtime_ok
        .execute(&HttpRequest::get("https://api.example.com/"))
        .expect_err("exact allowlist does not match subdomain");
    assert_eq!(error.code(), "vba.network.host_not_allowed");
}

#[test]
fn ssrf_targets_blocked_by_default_even_when_allowlisted() {
    let transport = MockTransport::new().with_default(MockResponse::ok_text("secret"));
    for target in [
        "http://localhost/",
        "http://127.0.0.1/",
        "http://127.1.2.3/",
        "http://10.0.0.1/",
        "http://172.16.5.4/",
        "http://192.168.1.1/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[::1]/",
        "http://[::ffff:127.0.0.1]/",
        "http://0.0.0.0/",
        "http://127.1/",
        "http://2130706433/",
        "http://0x7f000001/",
        "http://0X7F.1/",
        "http://0177.0.0.1/",
        "http://127.0.0.1./",
        "http://0251.0376.0251.0376/",
        "http://256.1.1.1/",
        "http://08.8.8.8/",
        "http://1.2.3.4.5/",
        "http://[::127.0.0.1]/",
        "http://[::ffff:100.64.0.1]/",
        "http://[::ffff:0:127.0.0.1]/",
        "http://[64:ff9b::7f00:1]/",
        "http://[2002:7f00:1::1]/",
        "http://[fec0::1]/",
    ] {
        let host = parse_http_url(target).unwrap().host;
        let mut rt = runtime(
            NetworkPolicy::allow([host.clone(), "*".to_string()]),
            transport.clone(),
        );
        let error = rt
            .execute(&HttpRequest::get(target))
            .expect_err("SSRF blocked");
        assert_eq!(
            error.code(),
            "vba.network.private_address_blocked",
            "target {target}"
        );
    }
    // Explicit opt-in permits private targets when also allowlisted.
    let mut permitted = runtime(
        NetworkPolicy::allow(["127.0.0.1"]).allowing_private_network(),
        transport,
    );
    assert!(
        permitted
            .execute(&HttpRequest::get("http://127.0.0.1/"))
            .is_ok()
    );
}

#[test]
fn method_port_consent_and_header_policy() {
    let transport = MockTransport::new().with_default(MockResponse::ok_text("ok"));
    let policy = NetworkPolicy {
        allowed_methods: vec!["GET".to_string()],
        allowed_ports: vec![8443],
        ..NetworkPolicy::allow(["example.com"])
    };
    let mut rt = runtime(policy, transport.clone());
    let error = rt
        .execute(&HttpRequest::post("https://example.com:8443/x", b"data"))
        .expect_err("POST not allowed");
    assert_eq!(error.code(), "vba.network.method_not_allowed");
    let error = rt
        .execute(&HttpRequest::get("https://example.com/x"))
        .expect_err("port 443 not allowed");
    assert_eq!(error.code(), "vba.network.port_not_allowed");
    assert!(
        rt.execute(&HttpRequest::get("https://example.com:8443/x"))
            .is_ok()
    );

    let mut consent = runtime(
        NetworkPolicy::allow(["example.com"]).requiring_consent(),
        transport.clone(),
    );
    assert_eq!(
        consent
            .execute(&HttpRequest::get("https://example.com/"))
            .expect_err("consent"),
        NetworkError::ConsentRequired
    );

    let mut headers = runtime(NetworkPolicy::allow(["example.com"]), transport);
    let mut bad_host = HttpRequest::get("https://example.com/");
    bad_host
        .headers
        .insert("Host".to_string(), "evil.test".to_string());
    assert_eq!(
        headers.execute(&bad_host).unwrap_err().code(),
        "vba.network.invalid_header"
    );
    let mut crlf = HttpRequest::get("https://example.com/");
    crlf.headers
        .insert("X-Test".to_string(), "a\r\nInjected: 1".to_string());
    assert_eq!(
        headers.execute(&crlf).unwrap_err().code(),
        "vba.network.invalid_header"
    );
    let mut bad_name = HttpRequest::get("https://example.com/");
    bad_name
        .headers
        .insert("Bad Header".to_string(), "1".to_string());
    assert_eq!(
        headers.execute(&bad_name).unwrap_err().code(),
        "vba.network.invalid_header"
    );
    let mut bad_length = HttpRequest::get("https://example.com/");
    bad_length
        .headers
        .insert("Content-Length".to_string(), "100".to_string());
    assert_eq!(
        headers.execute(&bad_length).unwrap_err().code(),
        "vba.network.invalid_header"
    );
}

#[test]
fn request_and_response_size_limits_and_rate_limit() {
    let transport = MockTransport::new().with_default(MockResponse::ok_text("0123456789"));
    let policy = NetworkPolicy::allow(["example.com"])
        .with_limits(4, 5)
        .with_max_requests(1);
    let mut rt = runtime(policy, transport);
    let big = HttpRequest::post("https://example.com/", b"12345");
    let error = rt.execute(&big).expect_err("request too large");
    assert_eq!(error.code(), "vba.network.request_too_large");
    let error = rt
        .execute(&HttpRequest::get("https://example.com/"))
        .expect_err("response too large");
    assert_eq!(error.code(), "vba.network.response_too_large");
    // requests_used incremented only after successful validation; the failed
    // response still counted once toward the budget.
    let mut rt2 = runtime(
        NetworkPolicy::allow(["example.com"]).with_max_requests(1),
        MockTransport::new().with_default(MockResponse::ok_text("ok")),
    );
    assert!(
        rt2.execute(&HttpRequest::get("https://example.com/"))
            .is_ok()
    );
    let error = rt2
        .execute(&HttpRequest::get("https://example.com/"))
        .expect_err("budget");
    assert_eq!(error.code(), "vba.network.rate_limited");
}

#[test]
fn timeout_is_deterministic() {
    let transport = MockTransport::new().with_route(
        "GET",
        "https://example.com/slow",
        MockResponse::Timeout { delay_ms: 5000 },
    );
    let mut rt = runtime(NetworkPolicy::allow(["example.com"]), transport);
    let error = rt
        .execute(&HttpRequest::get("https://example.com/slow"))
        .expect_err("timeout");
    assert_eq!(error.code(), "vba.network.timeout");
}

#[test]
fn redirects_enforce_limits_hosts_and_methods() {
    let mut headers = BTreeMap::new();
    headers.insert(
        "Location".to_string(),
        "https://api.example.com/final".to_string(),
    );
    let transport = MockTransport::new()
        .with_route(
            "GET",
            "https://example.com/start",
            MockResponse::Respond {
                status: 302,
                headers: headers.clone(),
                body: Vec::new(),
            },
        )
        .with_route(
            "GET",
            "https://api.example.com/final",
            MockResponse::ok_text("done"),
        );
    let mut ok = runtime(
        NetworkPolicy::allow(["example.com", "*.example.com"]).with_redirects(true, 2),
        transport.clone(),
    );
    let (response, effect) = ok
        .execute_with_effect(&HttpRequest {
            follow_redirects: true,
            ..HttpRequest::get("https://example.com/start")
        })
        .expect("redirect ok");
    assert_eq!(response.status, 200);
    assert_eq!(
        response.final_url.as_deref(),
        Some("https://api.example.com/final")
    );
    assert_eq!(effect.redirects, 1);

    // Zero redirect allowance.
    let mut zero = runtime(
        NetworkPolicy::allow(["example.com", "*.example.com"]).with_redirects(false, 0),
        transport.clone(),
    );
    let error = zero
        .execute(&HttpRequest::get("https://example.com/start"))
        .expect_err("redirects disabled");
    assert_eq!(error.code(), "vba.network.too_many_redirects");

    // Redirect to a non-allowlisted host.
    let hostile_transport = MockTransport::new().with_route(
        "GET",
        "https://example.com/start",
        MockResponse::Respond {
            status: 302,
            headers: BTreeMap::from([(
                "Location".to_string(),
                "https://evil.test/steal".to_string(),
            )]),
            body: Vec::new(),
        },
    );
    let mut hostile = runtime(
        NetworkPolicy::allow(["example.com"]).with_redirects(true, 3),
        hostile_transport,
    );
    let error = hostile
        .execute(&HttpRequest {
            follow_redirects: true,
            ..HttpRequest::get("https://example.com/start")
        })
        .expect_err("redirect host blocked");
    assert_eq!(error.code(), "vba.network.host_not_allowed");

    // Redirect loop hits max redirects.
    let loop_response = || MockResponse::Respond {
        status: 302,
        headers: BTreeMap::from([(
            "Location".to_string(),
            "https://example.com/start".to_string(),
        )]),
        body: Vec::new(),
    };
    let loop_transport =
        MockTransport::new().with_route("GET", "https://example.com/start", loop_response());
    let mut rt = runtime(
        NetworkPolicy::allow(["example.com"]).with_redirects(true, 2),
        loop_transport,
    );
    let error = rt
        .execute(&HttpRequest {
            follow_redirects: true,
            ..HttpRequest::get("https://example.com/start")
        })
        .expect_err("loop");
    assert_eq!(error.code(), "vba.network.too_many_redirects");
}

#[test]
fn webservice_builtin_returns_body_and_reports_network_effect() {
    let source = "Function GetIt() As String\n    GetIt = WEBSERVICE(\"https://api.example.com/text\")\nEnd Function\n";
    let transport = MockTransport::new().with_route(
        "GET",
        "https://api.example.com/text",
        MockResponse::ok_text("from mock"),
    );
    let host =
        SandboxHost::new().with_network(NetworkPolicy::allow(["*.example.com"]), transport.clone());
    let program = Program::from_source(source).unwrap();
    let mut interpreter =
        Interpreter::with_host(program, ExecutionLimits::default(), Box::new(host));
    interpreter.enable_object_model();
    let mut session = VbaSession::new(interpreter);
    let report = match session.start("GetIt", &[]) {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(report.result, Some(Value::String("from mock".to_string())));
    assert_eq!(report.network_effects().len(), 1);
    assert_eq!(
        report.network_effects()[0].url,
        "https://api.example.com/text"
    );
}

#[test]
fn xmlhttp_suspends_and_resumes_with_host_response() {
    let source = concat!(
        "Function Fetch() As String\n",
        "    Dim http As Object\n",
        "    Set http = CreateObject(\"MSXML2.ServerXMLHTTP\")\n",
        "    http.Open \"GET\", \"https://api.example.com/async\"\n",
        "    http.Send\n",
        "    Fetch = CStr(http.Status) & \":\" & http.ResponseText\n",
        "End Function\n",
    );
    let transport = MockTransport::new().with_route(
        "GET",
        "https://api.example.com/async",
        MockResponse::ok_text("never-called"),
    );
    let mut host =
        SandboxHost::new().with_network(NetworkPolicy::allow(["api.example.com"]), transport);
    host.defer_http = true;
    let mut interpreter = Interpreter::with_host(
        Program::from_source(source).unwrap(),
        ExecutionLimits::default(),
        Box::new(host),
    );
    interpreter.enable_default_object_factories();
    let mut session = VbaSession::new(interpreter);
    let outcome = session.start("Fetch", &[]);
    let pending = match &outcome {
        teburu_vba::SessionOutcome::InputRequired { pending, .. } => pending.clone(),
        other => panic!("expected HTTP suspension, got {other:?}"),
    };
    let PendingInteractionKind::Capability(request) = &pending.kind else {
        panic!("expected capability request");
    };
    assert!(matches!(request.kind, CapabilityKind::Http(_)));
    // Invalid reply kinds/ids are rejected atomically.
    let error = session
        .provide_capability("req-99", CapabilityResult::Cancelled)
        .expect_err("id mismatch");
    assert_eq!(error.code(), "vba.session.mismatched_id");
    let error = session
        .provide_capability(
            "req-1",
            CapabilityResult::Environment(Some("x".to_string())),
        )
        .expect_err("kind mismatch");
    assert_eq!(error.code(), "vba.session.mismatched_reply");
    assert_eq!(session.state(), teburu_vba::SessionState::InputRequired);
    let outcome = session
        .provide_capability(
            &pending.id,
            CapabilityResult::Http(HttpResponse {
                status: 201,
                headers: BTreeMap::new(),
                body: b"async body".to_vec(),
                final_url: None,
            }),
        )
        .expect("resume HTTP");
    let report = match outcome {
        teburu_vba::SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(
        report.result,
        Some(Value::String("201:async body".to_string()))
    );
    assert_eq!(report.network_effects().len(), 1);
    assert_eq!(report.network_effects()[0].status, 201);
}

#[test]
fn xmlhttp_timeout_maps_to_typed_diagnostic_and_policy_denial() {
    let source = concat!(
        "Function Fetch() As Long\n",
        "    Dim http As Object\n",
        "    Set http = CreateObject(\"WinHttp.WinHttpRequest.5.1\")\n",
        "    http.Open \"GET\", \"https://example.com/slow\"\n",
        "    http.Send\n",
        "    Fetch = 1\n",
        "End Function\n",
    );
    let transport = MockTransport::new().with_route(
        "GET",
        "https://example.com/slow",
        MockResponse::Timeout { delay_ms: 1000 },
    );
    let host = SandboxHost::new().with_network(NetworkPolicy::allow(["example.com"]), transport);
    let mut interpreter = Interpreter::with_host(
        Program::from_source(source).unwrap(),
        ExecutionLimits::default(),
        Box::new(host),
    );
    interpreter.enable_default_object_factories();
    let mut session = VbaSession::new(interpreter);
    let report = match session.start("Fetch", &[]) {
        teburu_vba::SessionOutcome::Failed(report) => report,
        other => panic!("expected timeout failure, got {other:?}"),
    };
    assert_eq!(report.diagnostic_code(), Some("vba.network.timeout"));
    assert!(report.events.iter().any(|event| matches!(
        event,
        teburu_vba::ExecutionEvent::PolicyDenied { code, .. } if code == "vba.network.timeout"
    )));

    // Denied because host is not allowlisted.
    let source_blocked = source.replace("example.com", "blocked.test");
    let transport = MockTransport::new().with_default(MockResponse::ok_text("x"));
    let host = SandboxHost::new().with_network(NetworkPolicy::allow(["example.com"]), transport);
    let mut interpreter = Interpreter::with_host(
        Program::from_source(&source_blocked).unwrap(),
        ExecutionLimits::default(),
        Box::new(host),
    );
    interpreter.enable_default_object_factories();
    let error = interpreter.run("Fetch", &[]).expect_err("denied");
    assert_eq!(error.code(), "vba.capability.http_denied");
}

#[test]
fn xmlhttp_headers_and_response_body_accessors() {
    let source = concat!(
        "Function Fetch() As String\n",
        "    Dim http As Object\n",
        "    Set http = CreateObject(\"MSXML2.XMLHTTP\")\n",
        "    http.Open \"POST\", \"https://api.example.com/echo\", False\n",
        "    http.setRequestHeader \"X-Token\", \"abc\"\n",
        "    http.Send \"payload\"\n",
        "    Fetch = http.getResponseHeader(\"X-Reply\") & \"|\" & CStr(http.Status) & \"|\" & CStr(UBound(http.ResponseBody))\n",
        "End Function\n",
    );
    let mut reply_headers = BTreeMap::new();
    reply_headers.insert("X-Reply".to_string(), "yes".to_string());
    let transport = MockTransport::new().with_route(
        "POST",
        "https://api.example.com/echo",
        MockResponse::Respond {
            status: 202,
            headers: reply_headers,
            body: b"xy".to_vec(),
        },
    );
    let host =
        SandboxHost::new().with_network(NetworkPolicy::allow(["api.example.com"]), transport);
    let mut interpreter = Interpreter::with_host(
        Program::from_source(source).unwrap(),
        ExecutionLimits::default(),
        Box::new(host),
    );
    interpreter.enable_default_object_factories();
    let value = interpreter.run("Fetch", &[]).expect("fetch");
    assert_eq!(value, Value::String("yes|202|1".to_string()));
}

#[test]
fn xmlhttp_credentials_are_blocked() {
    let source = concat!(
        "Sub S()\n",
        "    Dim http As Object\n",
        "    Set http = CreateObject(\"MSXML2.XMLHTTP\")\n",
        "    http.Open \"GET\", \"https://example.com/\", False, \"user\", \"pass\"\n",
        "End Sub\n",
    );
    let mut interpreter = Interpreter::with_host(
        Program::from_source(source).unwrap(),
        ExecutionLimits::default(),
        Box::new(
            SandboxHost::new()
                .with_network(NetworkPolicy::allow(["example.com"]), MockTransport::new()),
        ),
    );
    interpreter.enable_default_object_factories();
    let error = interpreter.run("S", &[]).expect_err("credentials blocked");
    assert_eq!(error.code(), "vba.sandbox.credentials_blocked");
}

#[test]
fn network_policy_capability_metadata_and_validate_request() {
    let policy = NetworkPolicy::allow(["example.com"])
        .with_limits(10, 20)
        .with_timeout_ms(500)
        .with_redirects(true, 3)
        .requiring_consent();
    let metadata = policy.capability_policy();
    assert_eq!(metadata.allowlist, vec!["example.com".to_string()]);
    assert!(metadata.require_consent);
    assert_eq!(metadata.max_bytes, Some(20));
    assert_eq!(metadata.timeout_ms, Some(500));
    assert!(metadata.allow_redirects);
    assert_eq!(metadata.max_redirects, 3);
    let request = HttpRequest::get("https://example.com/");
    let error = validate_request(&request, &policy, 500).expect_err("consent");
    assert_eq!(error.code(), "vba.network.consent_required");
}

#[test]
fn external_data_and_host_object_capabilities_are_explicit() {
    let mut host = SandboxHost::new().with_default_vfs();
    host.external_data
        .insert("ledger".to_string(), b"payload".to_vec());
    let request = teburu_vba::CapabilityRequest::new(
        "req-x",
        CapabilityKind::ExternalData {
            source: "ledger".to_string(),
            query: None,
        },
    );
    let teburu_vba::HostReply::Ready(CapabilityResult::ExternalData(data)) =
        host.resolve_capability(&request)
    else {
        panic!("external data should resolve");
    };
    assert_eq!(data, b"payload");
    let missing = teburu_vba::CapabilityRequest::new(
        "req-y",
        CapabilityKind::ExternalData {
            source: "missing".to_string(),
            query: None,
        },
    );
    assert!(matches!(
        host.resolve_capability(&missing),
        teburu_vba::HostReply::Denied { .. }
    ));
}

#[test]
fn public_addresses_and_names_with_digits_are_not_private() {
    let transport = MockTransport::new().with_default(MockResponse::ok_text("ok"));
    for target in [
        "http://8.8.8.8/",
        "http://134744072/",
        "http://[2606:4700::1111]/",
        "http://[64:ff9b::808:808]/",
        "http://127.0.0.1.example.com/",
        "http://10.example/",
        "http://0x7f.example/",
    ] {
        let mut rt = runtime(NetworkPolicy::allow(["*"]), transport.clone());
        let result = rt.execute(&HttpRequest::get(target));
        assert!(result.is_ok(), "{target}: {result:?}");
    }
}

#[test]
fn names_that_resolve_to_private_addresses_are_blocked_on_every_hop() {
    let transport = || {
        MockTransport::new()
            .with_default(MockResponse::ok_text("secret"))
            .with_addresses(
                "inside.example",
                ["93.184.215.14", "10.0.0.7"].map(|a| a.parse().unwrap()),
            )
            .with_addresses(
                "inside6.example",
                ["::ffff:169.254.169.254".parse().unwrap()],
            )
            .with_addresses("nowhere.example", [])
            .with_route(
                "GET",
                "https://public.example/",
                MockResponse::Respond {
                    status: 302,
                    headers: BTreeMap::from([(
                        "Location".to_string(),
                        "https://inside.example/".to_string(),
                    )]),
                    body: Vec::new(),
                },
            )
    };
    for url in [
        "https://inside.example/",
        "https://INSIDE.example./",
        "https://inside6.example/",
        "https://public.example/",
    ] {
        let mut runtime = runtime(NetworkPolicy::allow(["*"]), transport());
        let request = HttpRequest {
            follow_redirects: true,
            ..HttpRequest::get(url)
        };
        let result = runtime.execute(&request);
        assert!(
            matches!(result, Err(NetworkError::PrivateAddressBlocked(_))),
            "{url}: {result:?}"
        );
    }
    let mut blocked = runtime(NetworkPolicy::allow(["*"]), transport());
    let missing = blocked.execute(&HttpRequest::get("https://nowhere.example/"));
    assert!(matches!(missing, Err(NetworkError::Transport(_))));
    let mut allowed = runtime(
        NetworkPolicy::allow(["*"]).allowing_private_network(),
        transport(),
    );
    assert!(
        allowed
            .execute(&HttpRequest::get("https://inside.example/"))
            .is_ok()
    );
}

#[test]
fn transports_that_do_not_report_addresses_are_refused() {
    struct Silent;
    impl Transport for Silent {
        fn send(&mut self, _: &HttpRequest) -> Result<HttpResponse, NetworkError> {
            panic!("sent without an address check");
        }
    }
    let mut runtime = NetworkRuntime::new(NetworkPolicy::allow(["*"]), Silent);
    let result = runtime.execute(&HttpRequest::get("https://example.com/"));
    assert!(matches!(result, Err(NetworkError::Transport(_))));
}
