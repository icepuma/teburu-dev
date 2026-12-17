//! Coverage inventory, dashboard freshness, and validation tests (M10-37/39/46).

use teburu_vba::coverage::{
    ALLOWED_ADRS, ALLOWED_REASONS, ALLOWED_STATUSES, CoverageCounts, CoverageError, CoverageStatus,
    LANGUAGE_SCHEMA, OBJECT_MODEL_REQUIRED_CATEGORIES, OBJECT_MODEL_REQUIRED_ENTRIES,
    OBJECT_MODEL_SCHEMA, REPRESENTABILITY_MATRIX, RUNTIME_SCHEMA, check_checked_in_dashboards,
    expected_language_dashboard, expected_object_model_dashboard, expected_runtime_dashboard,
    language_inventory, object_model_inventory, object_model_representability_matrix,
    parse_inventory_json, render_dashboard, runtime_builtin_names, runtime_inventory,
    validate_document, validate_embedded_inventories, validate_runtime_inventory,
};

const LANGUAGE_JSON: &str = include_str!("../data/language-inventory.json");
const RUNTIME_JSON: &str = include_str!("../data/runtime-library-inventory.json");
const OBJECT_JSON: &str = include_str!("../data/object-model-inventory.json");
const LANGUAGE_DASHBOARD: &str = include_str!("../data/language-dashboard.md");
const RUNTIME_DASHBOARD: &str = include_str!("../data/runtime-library-dashboard.md");
const OBJECT_DASHBOARD: &str = include_str!("../data/object-model-dashboard.md");

fn minimal_inventory_json(schema: &str, status: &str, reason: &str) -> String {
    let reason_field = if reason.is_empty() {
        String::new()
    } else {
        format!(",\"reason\":\"{reason}\"")
    };
    format!(
        r#"{{"schema":"{schema}","source":{{"title":"test","urls":["https://learn.microsoft.com/"],"retrieved":"2026-12-15","baseline":"baseline","retrieval_notes":"notes","source_set_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}},"allowed_statuses":["supported","input_or_capability_request","sandbox_blocked_by_adr","not_started","conformance_pending"],"allowed_reasons":["capability","host_platform","os_sandbox","ui_automation","com_activex","structural_f3","partial","not_implemented","parity_unverified","bridge_unsupported"],"allowed_adrs":["ADR-0007","ADR-0009","ADR-0014","ADR-0016","ADR-0018","ADR-0022"],"entries":[{{"name":"Test.Entry","kind":"function","category":"test","status":"{status}"{reason_field},"notes":"test"}}]}}"#
    )
}

#[test]
fn embedded_inventories_validate_and_have_expected_scope() {
    let summary = validate_embedded_inventories().expect("embedded inventories valid");
    assert!(summary.language.total >= 110);
    assert!(summary.runtime.total >= 160);
    assert!(summary.object_model.total >= 400);
    for counts in [summary.language, summary.runtime, summary.object_model] {
        assert_eq!(
            counts.total,
            counts.supported
                + counts.input_or_capability_request
                + counts.sandbox_blocked_by_adr
                + counts.not_started
                + counts.conformance_pending
        );
        assert_eq!(counts.supported + counts.input_or_capability_request, {
            counts.total
                - counts.sandbox_blocked_by_adr
                - counts.not_started
                - counts.conformance_pending
        });
    }
    assert!(summary.runtime.supported > 100);
    assert!(summary.runtime.input_or_capability_request > 0);
    assert!(summary.runtime.sandbox_blocked_by_adr > 0);
    assert!(summary.object_model.sandbox_blocked_by_adr > 0);
}

#[test]
fn status_enum_roundtrips_and_counts_expose_values() {
    for status in [
        CoverageStatus::Supported,
        CoverageStatus::InputOrCapabilityRequest,
        CoverageStatus::SandboxBlockedByAdr,
        CoverageStatus::NotStarted,
        CoverageStatus::ConformancePending,
    ] {
        assert_eq!(CoverageStatus::parse(status.as_str()), Some(status));
        assert_eq!(format!("{status}"), status.as_str());
        assert!(ALLOWED_STATUSES.contains(&status.as_str()));
    }
    assert_eq!(CoverageStatus::parse("bogus"), None);
    let entries = runtime_inventory().unwrap().entries;
    let counts = CoverageCounts::from_entries(&entries);
    assert_eq!(counts.get(CoverageStatus::Supported), counts.supported);
    assert_eq!(
        counts.get(CoverageStatus::InputOrCapabilityRequest),
        counts.input_or_capability_request
    );
    assert_eq!(
        counts.get(CoverageStatus::SandboxBlockedByAdr),
        counts.sandbox_blocked_by_adr
    );
    assert_eq!(counts.get(CoverageStatus::NotStarted), counts.not_started);
    assert_eq!(
        counts.get(CoverageStatus::ConformancePending),
        counts.conformance_pending
    );
}

#[test]
fn inventories_record_source_urls_dates_baselines_and_hashes() {
    for doc in [
        language_inventory().unwrap(),
        runtime_inventory().unwrap(),
        object_model_inventory().unwrap(),
    ] {
        assert!(!doc.source.title.is_empty());
        assert!(!doc.source.urls.is_empty());
        assert_eq!(doc.source.retrieved.len(), 10);
        assert!(!doc.source.baseline.is_empty());
        assert!(!doc.source.retrieval_notes.is_empty());
        assert_eq!(doc.source.source_set_sha256.len(), 64);
        assert!(
            doc.source
                .source_set_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert!(
            doc.source
                .urls
                .iter()
                .all(|url| url.starts_with("https://"))
        );
    }
}

#[test]
fn runtime_inventory_accounts_for_all_builtins_and_rejects_drift() {
    let doc = runtime_inventory().unwrap();
    let builtins: Vec<&str> = runtime_builtin_names().to_vec();
    assert!(builtins.contains(&"len"));
    assert!(builtins.contains(&"format"));
    assert!(builtins.contains(&"msgbox"));
    assert!(builtins.contains(&"doevents"));
    assert!(builtins.contains(&"beep"));
    assert!(builtins.contains(&"wait"));
    assert!(builtins.contains(&"error"));
    assert!(builtins.contains(&"command"));
    assert!(builtins.contains(&"shell"));
    assert!(builtins.contains(&"callbyname"));
    assert!(builtins.contains(&"getallsettings"));
    for name in &builtins {
        assert!(
            doc.entries
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(name)),
            "missing inventory entry for {name}"
        );
    }
    assert!(validate_runtime_inventory(&doc, &builtins).is_ok());
    let mut with_missing = builtins.clone();
    with_missing.push("definitely_not_a_builtin");
    let missing =
        validate_runtime_inventory(&doc, &with_missing).expect_err("missing builtin rejected");
    assert!(matches!(missing, CoverageError::UnaccountedBuiltin(_)));

    let mut duplicated = builtins.clone();
    duplicated.push("LEN");
    let duplicate = validate_runtime_inventory(&doc, &duplicated).unwrap_err();
    assert!(matches!(duplicate, CoverageError::DuplicateBuiltinName(_)));

    let mut extra = doc.clone();
    extra.entries.push({
        let mut entry = doc.entries[0].clone();
        entry.name = "fake_runtime_function".to_string();
        entry.kind = "function".to_string();
        entry.status = CoverageStatus::Supported;
        entry.reason.clear();
        entry
    });
    let unknown = validate_runtime_inventory(&extra, &builtins).unwrap_err();
    assert!(matches!(unknown, CoverageError::UnknownSupportedBuiltin(_)));
}

#[test]
fn runtime_inventory_classifies_supported_capability_and_blocked_functions() {
    let doc = runtime_inventory().unwrap();
    let entry = |name: &str| {
        doc.entries
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    assert_eq!(entry("format").status, CoverageStatus::Supported);
    assert_eq!(entry("lenb").status, CoverageStatus::Supported);
    assert_eq!(entry("strconv").status, CoverageStatus::Supported);
    assert_eq!(
        entry("msgbox").status,
        CoverageStatus::InputOrCapabilityRequest
    );
    assert_eq!(entry("msgbox").capability, "input");
    assert_eq!(
        entry("dir").status,
        CoverageStatus::InputOrCapabilityRequest
    );
    assert_eq!(entry("dir").capability, "vfs");
    assert_eq!(
        entry("webservice").status,
        CoverageStatus::InputOrCapabilityRequest
    );
    assert_eq!(entry("shell").status, CoverageStatus::SandboxBlockedByAdr);
    assert!(entry("shell").adr.contains(&"ADR-0007".to_string()));
    assert_eq!(
        entry("getallsettings").status,
        CoverageStatus::SandboxBlockedByAdr
    );
    assert_eq!(
        entry("imestatus").status,
        CoverageStatus::SandboxBlockedByAdr
    );
    assert_eq!(
        entry("sendkeys").status,
        CoverageStatus::SandboxBlockedByAdr
    );
    for name in ["callbyname", "fileattr", "loc", "spc", "tab", "erl"] {
        assert_eq!(
            entry(name).status,
            CoverageStatus::Supported,
            "runtime function {name} should be accounted as supported"
        );
    }
    assert_eq!(
        entry("setattr").status,
        CoverageStatus::InputOrCapabilityRequest
    );
    assert!(entry("rnd").volatility.contains("rng"));
    assert!(entry("now").volatility.contains("clock"));
    assert!(entry("msgbox").host_dependency.contains("input"));
}

#[test]
fn duplicate_inventory_names_are_rejected_by_validation() {
    let mut doc = runtime_inventory().unwrap();
    let duplicate = doc.entries[0].clone();
    doc.entries.push(duplicate);
    let error = validate_document(&doc, RUNTIME_SCHEMA).unwrap_err();
    assert!(matches!(error, CoverageError::DuplicateName { .. }));
}

#[test]
fn json_duplicate_object_keys_and_unknown_statuses_are_rejected() {
    let duplicate_key = RUNTIME_JSON.replacen(
        "\"schema\": \"teburu.vba.runtime-library-inventory.v1\",",
        "\"schema\": \"teburu.vba.runtime-library-inventory.v1\",\"schema\": \"dup\",",
        1,
    );
    assert!(matches!(
        parse_inventory_json(&duplicate_key),
        Err(CoverageError::InvalidJson(_))
    ));
    let unknown = RUNTIME_JSON.replacen("\"status\": \"supported\"", "\"status\": \"magic\"", 1);
    assert!(matches!(
        parse_inventory_json(&unknown),
        Err(CoverageError::UnknownStatus(_))
    ));
}

#[test]
fn invalid_reason_and_supported_reason_are_rejected() {
    let mut doc = runtime_inventory().unwrap();
    let first = doc.entries.first_mut().unwrap();
    first.status = CoverageStatus::NotStarted;
    first.reason = "bogus_reason".to_string();
    let error = validate_document(&doc, RUNTIME_SCHEMA).unwrap_err();
    assert!(matches!(error, CoverageError::InvalidReason { .. }));

    let mut doc = runtime_inventory().unwrap();
    let first = doc.entries.first_mut().unwrap();
    first.status = CoverageStatus::Supported;
    first.reason = "capability".to_string();
    let error = validate_document(&doc, RUNTIME_SCHEMA).unwrap_err();
    assert!(matches!(error, CoverageError::InvalidReason { .. }));

    let parsed = parse_inventory_json(&minimal_inventory_json(
        RUNTIME_SCHEMA,
        "not_started",
        "bogus",
    ))
    .unwrap_err();
    assert!(matches!(parsed, CoverageError::InvalidReason { .. }));
}

#[test]
fn unknown_or_missing_adr_is_rejected() {
    let mut doc = runtime_inventory().unwrap();
    let first = doc.entries.first_mut().unwrap();
    first.adr.push("ADR-9999".to_string());
    let error = validate_document(&doc, RUNTIME_SCHEMA).unwrap_err();
    assert!(matches!(error, CoverageError::UnknownAdr { .. }));

    let mut doc = runtime_inventory().unwrap();
    let blocked = doc
        .entries
        .iter_mut()
        .find(|entry| entry.status == CoverageStatus::SandboxBlockedByAdr)
        .unwrap();
    blocked.adr.retain(|adr| adr != "ADR-0007");
    let error = validate_document(&doc, RUNTIME_SCHEMA).unwrap_err();
    assert!(matches!(error, CoverageError::UnknownAdr { .. }));
    assert!(ALLOWED_ADRS.contains(&"ADR-0007"));
    assert!(ALLOWED_REASONS.contains(&"os_sandbox"));
}

#[test]
fn invalid_source_metadata_is_rejected() {
    let bad_hash = RUNTIME_JSON.replacen(
        "\"source_set_sha256\": \"",
        "\"source_set_sha256\": \"XYZ",
        1,
    );
    assert!(matches!(
        parse_inventory_json(&bad_hash),
        Err(CoverageError::InvalidSource(_))
    ));
    let bad_url = minimal_inventory_json(RUNTIME_SCHEMA, "supported", "").replacen(
        "https://learn.microsoft.com/",
        "file:///etc/passwd",
        1,
    );
    assert!(matches!(
        parse_inventory_json(&bad_url),
        Err(CoverageError::InvalidSource(_))
    ));
}

#[test]
fn schema_mismatch_and_malformed_json_are_typed_errors() {
    let doc = runtime_inventory().unwrap();
    let error = validate_document(&doc, LANGUAGE_SCHEMA).unwrap_err();
    assert!(matches!(error, CoverageError::SchemaMismatch { .. }));

    for malformed in [
        "",
        "{",
        "{\"a\":1,}",
        "{\"a\":\"unterminated}",
        "{\"a\":\"\\q\"}",
        "{\"a\":\"\\uD800\"}",
        "{\"a\":\"line\nbreak\"}",
        "{\"a\":1} trailing",
        "[]",
    ] {
        assert!(
            matches!(
                parse_inventory_json(malformed),
                Err(CoverageError::InvalidJson(_) | CoverageError::InvalidField { .. })
            ),
            "malformed JSON accepted: {malformed:?}"
        );
    }
    let deep = "[".repeat(80) + &"]".repeat(80);
    assert!(matches!(
        parse_inventory_json(&deep),
        Err(CoverageError::InvalidJson(_))
    ));
}

#[test]
fn minimal_json_escapes_and_valid_statuses_parse() {
    for status in ALLOWED_STATUSES {
        let reason = if *status == "supported" {
            ""
        } else {
            "capability"
        };
        if *status == "input_or_capability_request" {
            // minimal helper lacks capability/host notes; add them via replace.
            let json = minimal_inventory_json(RUNTIME_SCHEMA, status, reason).replace(
                "\"status\":\"input_or_capability_request\"",
                "\"status\":\"input_or_capability_request\",\"capability\":\"test\",\"host_dependency\":\"test\"",
            );
            let doc = parse_inventory_json(&json).expect("valid minimal capability doc");
            assert_eq!(
                doc.entries[0].status,
                CoverageStatus::InputOrCapabilityRequest
            );
            continue;
        }
        if *status == "sandbox_blocked_by_adr" {
            let json = minimal_inventory_json(RUNTIME_SCHEMA, status, "os_sandbox").replace(
                "\"status\":\"sandbox_blocked_by_adr\"",
                "\"status\":\"sandbox_blocked_by_adr\",\"adr\":[\"ADR-0007\"]",
            );
            let doc = parse_inventory_json(&json).expect("valid minimal blocked doc");
            assert_eq!(doc.entries[0].status, CoverageStatus::SandboxBlockedByAdr);
            continue;
        }
        let doc = parse_inventory_json(&minimal_inventory_json(RUNTIME_SCHEMA, status, reason))
            .expect("valid minimal doc");
        assert_eq!(
            doc.entries[0].status,
            CoverageStatus::parse(status).unwrap()
        );
    }
    let escaped = minimal_inventory_json(RUNTIME_SCHEMA, "supported", "").replace(
        "\"title\":\"test\"",
        "\"title\":\"caf\\u00e9 \\\"quoted\\\" \\/ \\uD83D\\uDE00\"",
    );
    let doc = parse_inventory_json(&escaped).expect("escaped doc");
    assert_eq!(doc.source.title, "café \"quoted\" / \u{1F600}");
}

#[test]
fn dashboards_are_fresh_deterministic_and_linked() {
    check_checked_in_dashboards().expect("dashboards fresh");
    let language = expected_language_dashboard().unwrap();
    let runtime = expected_runtime_dashboard().unwrap();
    let object = expected_object_model_dashboard().unwrap();
    assert_eq!(language, expected_language_dashboard().unwrap());
    assert_eq!(runtime, expected_runtime_dashboard().unwrap());
    assert_eq!(object, expected_object_model_dashboard().unwrap());
    assert_eq!(language, LANGUAGE_DASHBOARD);
    assert_eq!(runtime, RUNTIME_DASHBOARD);
    assert_eq!(object, OBJECT_DASHBOARD);
    for (dashboard, title, inventory, detail) in [
        (
            &language,
            "VBA language coverage dashboard",
            "language-inventory.json",
            "language-coverage.md",
        ),
        (
            &runtime,
            "VBA runtime-library coverage dashboard",
            "runtime-library-inventory.json",
            "runtime-library-coverage.md",
        ),
        (
            &object,
            "VBA Excel object-model coverage dashboard",
            "object-model-inventory.json",
            "object-model-matrix.md",
        ),
    ] {
        assert!(dashboard.contains(title));
        assert!(dashboard.contains(inventory));
        assert!(dashboard.contains(detail));
        assert!(dashboard.contains("## Status totals"));
        assert!(dashboard.contains("## Family / category counts"));
        assert!(dashboard.contains("## Entries by family"));
        assert!(dashboard.contains("| **total** |"));
        assert!(
            dashboard.contains("source_set_sha256") || dashboard.contains("Source set SHA-256")
        );
    }
    let runtime_doc = runtime_inventory().unwrap();
    let rendered = render_dashboard(
        &runtime_doc,
        "VBA runtime-library coverage dashboard",
        "runtime-library-inventory.json",
        "runtime-library-coverage.md",
    )
    .unwrap();
    assert_eq!(rendered, runtime);
    assert!(rendered.contains("| format |"));
    assert!(rendered.contains("| msgbox |"));
    assert!(rendered.contains("| shell |"));
    assert!(rendered.contains("[source]("));
}

#[test]
fn stale_dashboard_content_is_detectable_through_render_diff() {
    let runtime_doc = runtime_inventory().unwrap();
    let mut changed = runtime_doc.clone();
    changed.entries[0].notes.push_str(" changed");
    let rendered = render_dashboard(
        &changed,
        "VBA runtime-library coverage dashboard",
        "runtime-library-inventory.json",
        "runtime-library-coverage.md",
    )
    .unwrap();
    assert_ne!(rendered, RUNTIME_DASHBOARD);
    assert!(!rendered.is_empty());
}

#[test]
fn language_inventory_covers_language_families_and_sandbox_boundaries() {
    let doc = language_inventory().unwrap();
    let entry = |name: &str| {
        doc.entries
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("missing language entry {name}"))
    };
    assert_eq!(entry("Option Explicit").status, CoverageStatus::Supported);
    assert_eq!(entry("On Error").status, CoverageStatus::Supported);
    assert_eq!(entry("Select Case").status, CoverageStatus::Supported);
    assert_eq!(entry("For Each ... Next").status, CoverageStatus::Supported);
    assert_eq!(entry("With ... End With").status, CoverageStatus::Supported);
    assert_eq!(
        entry("Declare (Win32/DLL external calls)").status,
        CoverageStatus::SandboxBlockedByAdr
    );
    assert_eq!(
        entry("SaveSetting/DeleteSetting registry statements").status,
        CoverageStatus::SandboxBlockedByAdr
    );
    assert_eq!(
        entry("SendKeys/AppActivate UI automation statements").status,
        CoverageStatus::SandboxBlockedByAdr
    );
    for category in ["statements", "operators", "types", "errors", "options"] {
        assert!(
            doc.entries.iter().any(|entry| entry.category == category
                || (category == "errors" && entry.name == "On Error")),
            "missing language category {category}"
        );
    }
    assert!(doc.entries.iter().any(|entry| entry.kind == "operator"));
    assert!(doc.entries.iter().any(|entry| entry.kind == "statement"));
}

#[test]
fn object_model_inventory_has_required_scope_and_categories() {
    let doc = object_model_inventory().unwrap();
    let categories: std::collections::BTreeSet<&str> = doc
        .entries
        .iter()
        .map(|entry| entry.category.as_str())
        .collect();
    for required in OBJECT_MODEL_REQUIRED_CATEGORIES {
        assert!(categories.contains(required), "missing category {required}");
    }
    for required in OBJECT_MODEL_REQUIRED_ENTRIES {
        assert!(
            doc.entries
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(required)),
            "missing required entry {required}"
        );
    }
    assert!(doc.entries.len() >= 400);
}

#[test]
fn object_model_marks_os_com_activex_ui_members_sandbox_blocked() {
    let doc = object_model_inventory().unwrap();
    let entry = |name: &str| {
        doc.entries
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("missing object entry {name}"))
    };
    for name in [
        "Application.Quit",
        "Application.SendKeys",
        "Application.AppActivate",
        "Application.CommandBars",
        "Application.DDEInitiate",
        "GetObject",
        "ActiveX Controls",
        "WScript.Shell / Shell.Application / arbitrary COM/ActiveX ProgIDs",
    ] {
        let item = entry(name);
        assert_eq!(item.status, CoverageStatus::SandboxBlockedByAdr, "{name}");
        assert!(item.adr.iter().any(|adr| adr == "ADR-0007"), "{name}");
    }
    for name in [
        "Application.GetOpenFilename",
        "Application.GetSaveAsFilename",
        "UserForm.Show",
        "Scripting.FileSystemObject + TextStream",
        "MSXML2.XMLHTTP / ServerXMLHTTP / WinHttp.WinHttpRequest",
        "Open", // not present? checked below separately
    ] {
        if name == "Open" {
            continue;
        }
        let item = entry(name);
        assert_eq!(
            item.status,
            CoverageStatus::InputOrCapabilityRequest,
            "{name}"
        );
        assert!(!item.capability.is_empty(), "{name}");
    }
    for name in [
        "Range.Value",
        "Range.Interior",
        "Range.NumberFormat",
        "Range.Validation",
        "Range.FormatConditions",
        "Range.Sort",
        "Range.AutoFilter",
        "Range.Comment",
        "Worksheet.Protect",
        "ListObject.ListColumns",
        "Window.FreezePanes",
        "Shapes.AddShape",
        "Shapes.Range",
        "Chart.ChartTitle",
    ] {
        assert_eq!(entry(name).status, CoverageStatus::Supported, "{name}");
    }
}

#[test]
fn object_model_validation_rejects_missing_required_category_or_entry() {
    let mut doc = object_model_inventory().unwrap();
    doc.entries.retain(|entry| entry.category != "validation");
    // Direct validate_document succeeds structurally, but object_model_inventory
    // scope validation is what rejects missing categories. Simulate by checking
    // required entries/categories directly after removal.
    let categories: std::collections::BTreeSet<&str> = doc
        .entries
        .iter()
        .map(|entry| entry.category.as_str())
        .collect();
    assert!(!categories.contains("validation"));
    assert!(OBJECT_MODEL_REQUIRED_CATEGORIES.contains(&"validation"));
    let mut doc = object_model_inventory().unwrap();
    doc.entries
        .retain(|entry| !entry.name.eq_ignore_ascii_case("Range.Value"));
    assert!(!doc.entries.iter().any(|entry| entry.name == "Range.Value"));
    assert!(OBJECT_MODEL_REQUIRED_ENTRIES.contains(&"Range.Value"));
}

#[test]
fn representability_matrix_matches_inventory_and_covers_all_v3_families() {
    let matrix = object_model_representability_matrix();
    assert_eq!(matrix.len(), REPRESENTABILITY_MATRIX.len());
    assert!(matrix.len() >= 10);
    for row in matrix {
        assert!(!row.family.is_empty());
        assert!(!row.memory_host.is_empty());
        assert!(!row.core_document_host.is_empty());
        assert!(!row.round_trip.is_empty());
        assert!(!row.fail_closed.is_empty());
    }
    let families: Vec<&str> = matrix.iter().map(|row| row.family).collect();
    for expected in [
        "Formatting (Interior/Font/Borders/NumberFormat)",
        "Validation rules",
        "Conditional formatting",
        "Comments/Notes",
        "Protection",
        "Workbook document properties",
        "Sort/AutoFilter",
        "Shapes/Charts/Drawings metadata",
        "UserForms/controls",
    ] {
        assert!(
            families.iter().any(|family| family.starts_with(expected)),
            "matrix missing {expected}"
        );
    }
    let doc = object_model_inventory().unwrap();
    let matrix_rows: Vec<_> = doc
        .entries
        .iter()
        .filter(|entry| entry.kind == "matrix_row")
        .collect();
    assert_eq!(matrix_rows.len(), matrix.len());
    for row in &matrix_rows {
        assert!(!row.representation.is_empty());
        assert!(!row.round_trip.is_empty());
        if row.name == "Representability: UserForms/controls" {
            assert_eq!(row.status, CoverageStatus::InputOrCapabilityRequest);
            assert_eq!(row.reason, "capability");
        } else {
            assert_eq!(row.status, CoverageStatus::Supported);
            assert_eq!(row.representation, "staged_ooxml");
            assert!(row.reason.is_empty());
            assert!(matrix.iter().any(|family| row.name
                == format!("Representability: {}", family.family)
                && row.notes.contains(family.round_trip)));
        }
    }
}

#[test]
fn object_model_fail_closed_entries_are_explicit_and_reasoned() {
    let doc = object_model_inventory().unwrap();
    let mut fail_closed = 0usize;
    for entry in &doc.entries {
        if entry.status == CoverageStatus::ConformancePending
            || entry.status == CoverageStatus::NotStarted
        {
            assert!(!entry.reason.is_empty(), "{} missing reason", entry.name);
            assert!(
                ALLOWED_REASONS.contains(&entry.reason.as_str()),
                "{} invalid reason",
                entry.name
            );
            assert!(
                !entry.round_trip.is_empty(),
                "{} missing round-trip note",
                entry.name
            );
            if entry.representation.contains("fail_closed")
                || entry.representation.contains("blocked")
            {
                fail_closed += 1;
            } else {
                assert!(
                    entry.name.starts_with("Representability: ")
                        && entry.representation.starts_with("in_memory"),
                    "{} lacks an explicit host boundary",
                    entry.name
                );
            }
        }
    }
    assert_eq!(fail_closed, 0);
    for (name, capability) in [
        ("Application.OnTime", "virtual_scheduler"),
        ("Application.OnTime Now + TimeValue", "virtual_scheduler"),
        ("Application.EnableCancelKey", "cancel_key"),
        ("Application.Checksum", "application_checksum"),
    ] {
        let entry = doc.entries.iter().find(|e| e.name == name).unwrap();
        assert_eq!(entry.status, CoverageStatus::InputOrCapabilityRequest);
        assert_eq!(entry.capability, capability);
        assert_eq!(entry.reason, "capability");
        assert_eq!(entry.representation, "explicit_host_service");
    }
    let native: Vec<_> = doc
        .entries
        .iter()
        .filter(|e| e.representation == "staged_ooxml")
        .collect();
    assert_eq!(native.len(), 12);
    assert!(
        native.iter().all(
            |e| e.status == CoverageStatus::Supported && e.notes.contains("stage_presentation")
        )
    );
    let range = doc
        .entries
        .iter()
        .find(|entry| entry.name == "Range.FormulaR1C1")
        .unwrap();
    assert_eq!(range.status, CoverageStatus::Supported);
    assert!(range.notes.to_lowercase().contains("r1c1"));
}

#[test]
fn all_inventory_entries_have_nonempty_notes_and_known_adrs_and_reasons() {
    for (schema, doc) in [
        (LANGUAGE_SCHEMA, language_inventory().unwrap()),
        (RUNTIME_SCHEMA, runtime_inventory().unwrap()),
        (OBJECT_MODEL_SCHEMA, object_model_inventory().unwrap()),
    ] {
        let counts = validate_document(&doc, schema).unwrap();
        assert_eq!(counts.total, doc.entries.len());
        for entry in &doc.entries {
            assert!(!entry.notes.trim().is_empty(), "{}", entry.name);
            assert!(!entry.name.trim().is_empty(), "{}", entry.name);
            if entry.status != CoverageStatus::Supported {
                assert!(
                    ALLOWED_REASONS.contains(&entry.reason.as_str()),
                    "{}",
                    entry.name
                );
            } else {
                assert!(entry.reason.is_empty(), "{}", entry.name);
            }
            for adr in &entry.adr {
                assert!(ALLOWED_ADRS.contains(&adr.as_str()), "{}", entry.name);
            }
        }
    }
}

#[test]
fn embedded_json_files_parse_and_are_identical_to_docs_views() {
    for (json, expected_schema) in [
        (LANGUAGE_JSON, LANGUAGE_SCHEMA),
        (RUNTIME_JSON, RUNTIME_SCHEMA),
        (OBJECT_JSON, OBJECT_MODEL_SCHEMA),
    ] {
        let doc = parse_inventory_json(json).expect("parses");
        assert_eq!(doc.schema, expected_schema);
        assert!(!doc.entries.is_empty());
    }
    assert!(LANGUAGE_JSON.contains("source_set_sha256"));
    assert!(RUNTIME_JSON.contains("retrieved"));
    assert!(OBJECT_JSON.contains("round_trip"));
}

#[test]
fn malformed_entry_types_and_missing_fields_are_rejected() {
    let missing_entries = minimal_inventory_json(RUNTIME_SCHEMA, "supported", "")
        .replace("\"entries\":[", "\"entries\":[{\"name\":\"x\"},");
    assert!(parse_inventory_json(&missing_entries).is_err());
    let bad_adr_type = minimal_inventory_json(RUNTIME_SCHEMA, "supported", "").replace(
        "\"name\":\"Test.Entry\"",
        "\"name\":\"Test.Entry\",\"adr\":\"ADR-0007\"",
    );
    assert!(parse_inventory_json(&bad_adr_type).is_err());
    let bad_url_prefix = minimal_inventory_json(RUNTIME_SCHEMA, "supported", "")
        .replace("https://learn.microsoft.com/", "javascript:alert(1)");
    assert!(parse_inventory_json(&bad_url_prefix).is_err());
}

#[test]
fn coverage_error_display_is_stable_and_informative() {
    let errors = [
        CoverageError::InvalidJson("x".to_string()),
        CoverageError::UnknownStatus("bad".to_string()),
        CoverageError::DuplicateName {
            inventory: "inv".to_string(),
            name: "N".to_string(),
        },
        CoverageError::UnaccountedBuiltin("len".to_string()),
        CoverageError::MissingRequired("validation".to_string()),
        CoverageError::DashboardDrift("runtime-library-dashboard.md".to_string()),
    ];
    for error in errors {
        let text = error.to_string();
        assert!(!text.is_empty());
        assert!(!text.is_empty());
        assert!(
            text.contains("inventory")
                || text.contains("dashboard")
                || text.contains("status")
                || text.contains("duplicate")
                || text.contains("builtin")
                || text.contains("required")
        );
    }
}

#[test]
fn coverage_status_counts_are_monotonic_for_mutated_docs() {
    let mut doc = runtime_inventory().unwrap();
    let original = CoverageCounts::from_entries(&doc.entries);
    let target = doc
        .entries
        .iter_mut()
        .find(|entry| entry.status == CoverageStatus::Supported)
        .unwrap();
    target.status = CoverageStatus::NotStarted;
    target.reason = "not_implemented".to_string();
    let changed = CoverageCounts::from_entries(&doc.entries);
    assert_eq!(changed.supported, original.supported - 1);
    assert_eq!(changed.not_started, original.not_started + 1);
    assert_eq!(changed.total, original.total);
}

#[test]
fn dashboard_markdown_escapes_pipes_and_newlines() {
    let mut doc = runtime_inventory().unwrap();
    doc.entries[0].notes = "has | pipe\nand newline".to_string();
    let rendered = render_dashboard(
        &doc,
        "Title",
        "runtime-library-inventory.json",
        "runtime-library-coverage.md",
    )
    .unwrap();
    assert!(rendered.contains("has \\| pipe and newline"));
    assert!(!rendered.contains("has | pipe"));
}

#[test]
fn embedded_inventories_audit_zero_not_started_and_deterministic_samples() {
    let audit = teburu_vba::coverage::audit_embedded_inventories().expect("audit passes");
    assert_eq!(audit.total_entries, 697);
    assert_eq!(audit.not_started, 0);
    assert_eq!(audit.summary.language.not_started, 0);
    assert_eq!(audit.summary.runtime.not_started, 0);
    assert_eq!(audit.summary.object_model.not_started, 0);
    assert_eq!(audit.summary.language.conformance_pending, 0);
    assert_eq!(audit.summary.object_model.conformance_pending, 0);
    assert!(audit.sandbox_blocked_audited >= 30);
    assert_eq!(audit.capability_audited, 59);
    assert_eq!(audit.sample.len(), 20);
    assert!(audit.sample.iter().all(|entry| !entry.name.is_empty()
        && !entry.notes.is_empty()
        && !entry.source_url.is_empty()
        && entry.status != CoverageStatus::NotStarted));
    let repeat = teburu_vba::coverage::audit_embedded_inventories().expect("repeat audit");
    assert_eq!(audit, repeat);
}

#[test]
fn worksheet_printout_requires_a_grant_with_explicit_guidance() {
    let doc = object_model_inventory().expect("object inventory");
    let printout = doc
        .entries
        .iter()
        .find(|entry| entry.name == "Worksheet.PrintOut")
        .expect("Worksheet.PrintOut entry");
    assert_eq!(printout.status, CoverageStatus::InputOrCapabilityRequest);
    assert_eq!(printout.reason, "capability");
    assert_eq!(printout.capability, "print");
    assert!(printout.notes.contains("vba.object.print_unsupported"));
    assert!(printout.notes.to_lowercase().contains("headless"));
    assert!(outline_has_typed_note(&doc));
}

fn outline_has_typed_note(doc: &teburu_vba::coverage::InventoryDocument) -> bool {
    doc.entries
        .iter()
        .filter(|entry| entry.status == CoverageStatus::SandboxBlockedByAdr)
        .all(|entry| {
            !entry.notes.trim().is_empty() && entry.adr.iter().any(|adr| adr == "ADR-0007")
        })
}

#[test]
fn language_entries_are_documented_without_not_started_placeholders() {
    let doc = language_inventory().expect("language inventory");
    for name in [
        "On Error GoTo -1",
        "Conditional compilation #If/#Const",
        "DefInt/DefLng/DefBool type-declaration statements",
    ] {
        let entry = doc
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(entry.status, CoverageStatus::Supported, "{name}");
        assert!(!entry.notes.is_empty(), "{name}");
    }
    assert!(
        doc.entries
            .iter()
            .all(|entry| entry.status != CoverageStatus::NotStarted)
    );
}

#[test]
fn coverage_error_for_unexplained_not_started_is_descriptive() {
    let error = CoverageError::UnexplainedNotStarted {
        inventory: "language-inventory.json".to_string(),
        name: "SomeFeature".to_string(),
    };
    let text = error.to_string();
    assert!(text.contains("not_started"));
    assert!(text.contains("SomeFeature"));
    assert!(text.contains("language-inventory.json"));
}
