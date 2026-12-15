//! Runtime/facade VBA bridge tests: calculation-backed workbook host, protocol
//! translation, wire-snapshot state restore, and runtime workflow integration.

use std::collections::BTreeMap;

use teburu_core::{
    Cell, CellAddr, CellValue, ExcelError, Formula, Limits, Package, RangeRef, Sheet, SheetId,
    SheetKind, SheetName, Workbook, WorkbookDocument, WorkbookId, WorkbookMetadata,
};
use teburu_runtime::binding::BindingManifest;
use teburu_runtime::request::{
    CapabilityKind as RuntimeCapabilityKind, CapabilityResult as RuntimeCapabilityResult,
    FormSpec as RuntimeFormSpec, InputKind as RuntimeInputKind,
    InputResponse as RuntimeInputResponse, VfsOperation as RuntimeVfsOperation,
};
use teburu_runtime::runtime::{
    RuntimeOptions, SessionState as RuntimeSessionState, WorkbookRuntime,
};
use teburu_runtime::value::{InputValue, OutputValue};
use teburu_vba::WorkbookHost;
use teburu_vba::{
    CapabilityKind, CapabilityPolicy, CapabilityRequest, CapabilityResult, DeferAllHost,
    ExecutionLimits, ExecutionReport, FixtureModule, FormFieldSpec, FormFieldType,
    FormFieldValidation, FormSpec, HostControlOperation, HostError, HostServices, HttpRequest,
    InteractionReply, Interpreter, NetworkEffect, PendingInteraction, PendingInteractionKind,
    PendingRequest, Program, RequestKind, RuntimePendingRequest, RuntimeWorkbookHost,
    SessionOutcome, SessionState, SessionStateSnapshot, SessionTaskSnapshot, Value, VbaAttachError,
    VbaAttachOptions, VbaInputRequest, VbaMessage, VbaProjectBuilder, VbaRuntimeBridge, VbaSession,
    calc_value_to_cell_value, capability_request_to_runtime, capability_result_from_runtime,
    form_spec_to_runtime, input_response_to_reply, input_value_to_vba_value,
    pending_to_runtime_request, report_diagnostics, runtime_error_to_diagnostic,
    vba_message_to_event, vba_value_to_output,
};

fn addr(a1: &str) -> CellAddr {
    CellAddr::parse_a1(a1).expect("valid cell")
}

fn range(a1: &str) -> RangeRef {
    RangeRef::parse_a1(a1).expect("valid range")
}

fn sample_document() -> WorkbookDocument {
    let workbook_id = WorkbookId::derive(&[b"vba-runtime-host-test"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::new(
        sheet_id.clone(),
        SheetName::new("Sheet1").expect("sheet name"),
        SheetKind::Worksheet,
    );
    sheet
        .data_mut()
        .set_value(addr("A1"), CellValue::Number(10.0));
    sheet
        .data_mut()
        .set_value(addr("A2"), CellValue::Text("hello".to_string()));
    sheet
        .data_mut()
        .insert(addr("B1"), Cell::from_formula(Formula::normal("=A1*2")));
    let mut workbook =
        Workbook::new(workbook_id).with_metadata(WorkbookMetadata::new().with_title("RuntimeBook"));
    workbook.add_sheet(sheet).expect("add sheet");
    let package = Package::from_parts(Vec::new(), None).expect("package");
    WorkbookDocument::new(package, workbook, Limits::default()).expect("document")
}

fn host() -> RuntimeWorkbookHost {
    RuntimeWorkbookHost::new(sample_document())
}

#[test]
fn host_reads_cells_metadata_used_bounds_and_recalculates_formulas() {
    let mut host = host();
    assert_eq!(host.workbook_name(), "RuntimeBook");
    assert_eq!(host.sheet_names(), vec!["Sheet1"]);
    assert_eq!(host.sheet_visibility("Sheet1").unwrap(), "visible");
    assert_eq!(host.active_sheet(), "Sheet1");
    assert_eq!(
        host.used_bounds("Sheet1").unwrap(),
        Some((addr("A1"), addr("B2")))
    );
    let a1 = host.cell("Sheet1", addr("A1")).unwrap().unwrap();
    assert_eq!(a1.value, CellValue::Number(10.0));
    let b1 = host.cell("Sheet1", addr("B1")).unwrap().unwrap();
    assert_eq!(b1.formula.as_deref(), Some("=A1*2"));
    // Before recalculation, evaluation is absent and cached value is empty.
    assert_eq!(b1.value, CellValue::Empty);
    let generation = host.recalculate().expect("recalc");
    assert_eq!(generation, 1);
    let b1 = host.cell("Sheet1", addr("B1")).unwrap().unwrap();
    assert_eq!(b1.value, CellValue::Number(20.0));
    assert_eq!(host.recalc_generation(), 1);
    assert_eq!(host.calculation_mode(), "automatic");
    assert!(matches!(
        host.sheet_visibility("Nope"),
        Err(HostError::UnknownSheet(_))
    ));
}

#[test]
fn host_writes_values_formulas_clears_and_auto_recalculates() {
    let mut host = host();
    host.set_range_values(
        "Sheet1",
        addr("C1"),
        &[
            vec![CellValue::Number(1.0), CellValue::Number(2.0)],
            vec![CellValue::Number(3.0), CellValue::Number(4.0)],
        ],
    )
    .expect("write values");
    assert_eq!(
        host.cell("Sheet1", addr("D2")).unwrap().unwrap().value,
        CellValue::Number(4.0)
    );
    host.set_range_formulas("Sheet1", addr("E1"), &[vec!["=SUM(C1:D2)".to_string()]])
        .expect("write formula");
    // Automatic calculation refreshed all formulas.
    assert_eq!(
        host.cell("Sheet1", addr("E1")).unwrap().unwrap().value,
        CellValue::Number(10.0)
    );
    assert_eq!(
        host.cell("Sheet1", addr("B1")).unwrap().unwrap().value,
        CellValue::Number(20.0)
    );
    host.set_range_values("Sheet1", addr("A1"), &[vec![CellValue::Number(7.0)]])
        .expect("update A1");
    assert_eq!(
        host.cell("Sheet1", addr("B1")).unwrap().unwrap().value,
        CellValue::Number(14.0)
    );
    host.clear_range("Sheet1", range("C1:D2"), false)
        .expect("clear contents");
    assert!(host.cell("Sheet1", addr("C1")).unwrap().is_none());
    assert_eq!(
        host.cell("Sheet1", addr("E1")).unwrap().unwrap().value,
        CellValue::Number(0.0)
    );
    let error = host
        .clear_range("Sheet1", range("C1"), true)
        .expect_err("clear formats fail closed");
    assert!(matches!(error, HostError::Unrepresentable(_)));
    assert!(
        host.effect_log()
            .iter()
            .any(|effect| effect.kind == "cells.set")
    );
    assert!(
        host.effect_log()
            .iter()
            .any(|effect| effect.kind == "cells.formula")
    );
    // Document revisions advanced with committed edits.
    assert!(host.document().revision().get() > 0);
}

#[test]
fn host_manual_calculation_mode_defers_recalc_until_calculate() {
    let mut host = host();
    host.set_calculation_mode("manual").expect("manual mode");
    host.recalculate().expect("initial eval");
    host.set_range_values("Sheet1", addr("A1"), &[vec![CellValue::Number(5.0)]])
        .expect("write");
    // B1 still in evaluation cache reflects old A1 until explicit recalc.
    assert_eq!(
        host.cell("Sheet1", addr("B1")).unwrap().unwrap().value,
        CellValue::Number(20.0)
    );
    host.recalculate().expect("manual recalc");
    assert_eq!(
        host.cell("Sheet1", addr("B1")).unwrap().unwrap().value,
        CellValue::Number(10.0)
    );
    assert!(host.set_calculation_mode("bogus").is_err());
}

#[test]
fn host_evaluate_and_worksheet_function_bridge_use_calc_engine() {
    let mut host = host();
    assert_eq!(
        host.evaluate("A1+5").expect("evaluate"),
        CellValue::Number(15.0)
    );
    assert_eq!(
        host.evaluate("=SUM(A1,2)").expect("evaluate formula"),
        CellValue::Number(12.0)
    );
    assert_eq!(
        host.worksheet_function("SUM", &[CellValue::Number(1.0), CellValue::Number(2.0)])
            .expect("worksheet function"),
        CellValue::Number(3.0)
    );
    assert_eq!(
        host.worksheet_function("UPPER", &[CellValue::Text("abc".to_string())])
            .expect("upper"),
        CellValue::Text("ABC".to_string())
    );
    assert_eq!(
        host.worksheet_function("SUM", &[CellValue::Error(ExcelError::Div0)])
            .expect("error propagation"),
        CellValue::Error(ExcelError::Div0)
    );
    assert!(host.evaluate("").is_err());
    assert!(host.worksheet_function("1bad name", &[]).is_err());
}

#[test]
fn host_names_tables_read_and_mutations_fail_closed() {
    let workbook_id = WorkbookId::derive(&[b"vba-runtime-host-test"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut sheet = Sheet::new(
        sheet_id.clone(),
        SheetName::new("Sheet1").expect("sheet name"),
        SheetKind::Worksheet,
    );
    sheet
        .data_mut()
        .set_value(addr("A1"), CellValue::Number(1.0));
    let mut workbook = Workbook::new(workbook_id);
    workbook.add_sheet(sheet).expect("sheet");
    workbook
        .add_defined_name(
            teburu_core::DefinedName::new(
                "Rate",
                teburu_core::DefinedNameScope::Workbook,
                "=Sheet1!$A$1",
            )
            .expect("name")
            .with_hidden(true),
        )
        .expect("add name");
    let table = teburu_core::Table::new(
        1,
        "Sales",
        sheet_id.clone(),
        range("A1:B2"),
        vec![
            teburu_core::TableColumn::new(1, "Item").unwrap(),
            teburu_core::TableColumn::new(2, "Amount").unwrap(),
        ],
    )
    .expect("table");
    workbook.add_table(table).expect("add table");
    let package = Package::from_parts(Vec::new(), None).expect("package");
    let document = WorkbookDocument::new(package, workbook, Limits::default()).expect("doc");
    let mut host = RuntimeWorkbookHost::new(document);
    let names = host.names();
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].name, "Rate");
    assert!(names[0].hidden);
    let tables = host.tables();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].name, "Sales");
    assert_eq!(tables[0].columns.len(), 2);
    assert_eq!(tables[0].sheet, "Sheet1");
    assert!(matches!(
        host.define_name("Other", "=Sheet1!$A$1"),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.delete_name("Rate"),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.add_table("Sheet1", "Other", range("A1:B2"), true),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_sheet_visibility("Sheet1", "hidden"),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_number_format("Sheet1", range("A1"), "0.00"),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_validation("Sheet1", range("A1"), &Default::default()),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_interior("Sheet1", range("A1"), &Default::default()),
        Err(HostError::Unrepresentable(_))
    ));
    assert!(matches!(
        host.set_comment(
            "Sheet1",
            addr("A1"),
            &teburu_vba::CommentInfo {
                text: "x".to_string(),
                author: "a".to_string(),
                visible: false
            }
        ),
        Err(HostError::Unrepresentable(_))
    ));
}

#[test]
fn host_overlays_checkpoint_rollback_and_reload() {
    let document = sample_document();
    let workbook_id = document.workbook().sheets()[0].id().clone();
    let sheet_id = workbook_id.clone();
    let overlays = BTreeMap::from([(
        (sheet_id.clone(), addr("A1")),
        teburu_calc::Value::Number(100.0),
    )]);
    let mut host = RuntimeWorkbookHost::new(document).with_overlays(overlays);
    assert_eq!(
        host.cell("Sheet1", addr("A1")).unwrap().unwrap().value,
        CellValue::Number(100.0)
    );
    let checkpoint = host.checkpoint().expect("checkpoint");
    host.set_range_values("Sheet1", addr("C1"), &[vec![CellValue::Number(1.0)]])
        .expect("write C1");
    host.set_range_values("Sheet1", addr("A1"), &[vec![CellValue::Number(5.0)]])
        .expect("write A1");
    // Editing A1 removes the input overlay for that cell.
    assert_eq!(
        host.cell("Sheet1", addr("A1")).unwrap().unwrap().value,
        CellValue::Number(5.0)
    );
    assert!(host.document().cell(&sheet_id, addr("C1")).is_some());
    host.rollback(checkpoint).expect("rollback");
    assert!(host.document().cell(&sheet_id, addr("C1")).is_none());
    assert_eq!(
        host.cell("Sheet1", addr("A1")).unwrap().unwrap().value,
        CellValue::Number(100.0)
    );
    assert!(host.rollback(9999).is_err());
    let snapshot = host.document_snapshot().expect("document snapshot");
    assert_eq!(
        snapshot
            .workbook()
            .sheet_by_name("Sheet1")
            .unwrap()
            .name()
            .as_str(),
        "Sheet1"
    );
    let mut fresh = sample_document();
    fresh
        .apply_edit(teburu_core::DocumentEdit::set_value(
            sheet_id.clone(),
            addr("D1"),
            CellValue::Number(8.0),
        ))
        .expect("edit fresh");
    host.reload_document(fresh).expect("reload");
    assert_eq!(
        host.cell("Sheet1", addr("D1")).unwrap().unwrap().value,
        CellValue::Number(8.0)
    );
    assert!(host.effect_log().is_empty());
    let _ = workbook_id;
}

#[test]
fn host_cell_array_writes_are_atomic_on_errors_and_bounds() {
    let mut host = host();
    let big = vec![vec![CellValue::Number(1.0); 800]; 800];
    let error = host
        .set_range_values("Sheet1", addr("A1"), &big)
        .expect_err("range too large");
    assert!(matches!(error, HostError::RangeTooLarge { .. }));
    let error = host
        .set_range_values("Sheet1", addr("A1"), &[vec![CellValue::Number(1.0)]])
        .and_then(|_| host.set_range_values("Nope", addr("A1"), &[vec![CellValue::Empty]]))
        .expect_err("unknown sheet");
    assert!(matches!(error, HostError::UnknownSheet(_)));
    // Invalid coordinate overflow fails without mutation.
    let error = host
        .set_range_values(
            "Sheet1",
            addr("XFD1"),
            &[vec![CellValue::Number(1.0), CellValue::Number(2.0)]],
        )
        .expect_err("out of bounds");
    assert!(matches!(error, HostError::InvalidReference(_)));
    assert!(host.cell("Sheet1", addr("A1")).unwrap().is_some());
}

#[test]
fn host_clone_is_independent_for_transactional_snapshots() {
    let host = host();
    let mut cloned = host.clone();
    cloned
        .set_range_values("Sheet1", addr("C1"), &[vec![CellValue::Number(5.0)]])
        .expect("clone write");
    assert!(cloned.cell("Sheet1", addr("C1")).unwrap().is_some());
    assert!(host.cell("Sheet1", addr("C1")).unwrap().is_none());
    let boxed = host.clone_box();
    assert!(boxed.cell("Sheet1", addr("C1")).unwrap().is_none());
    // Trait-level reload default for non-document hosts fails closed.
    let memory = teburu_vba::MemoryWorkbook::new("M");
    assert!(memory.document_snapshot().is_none());
    let mut core_host = teburu_vba::CoreWorkbookHost::new(sample_document().workbook().clone());
    assert!(core_host.document_snapshot().is_none());
    assert!(core_host.reload_document(sample_document()).is_err());
    let _ = host;
}

#[test]
fn defer_host_defers_interactions_but_keeps_deterministic_environment() {
    let mut host = DeferAllHost {
        now_serial: Some(45000.5),
        timer_seconds: Some(3661.0),
        locale: "en-US".to_string(),
        code_page: 1252,
        rng_seed: 42,
    };
    assert_eq!(host.now_serial(), Some(45000.5));
    assert_eq!(host.timer_seconds(), Some(3661.0));
    assert_eq!(host.locale(), "en-US");
    assert_eq!(host.code_page(), 1252);
    assert_eq!(host.random_seed(), Some(42));
    assert!(matches!(
        host.request_input(&VbaInputRequest {
            prompt: "Q".to_string(),
            title: "T".to_string(),
            default_value: "d".to_string(),
            kind: 0,
        }),
        teburu_vba::HostReply::Pending(_)
    ));
    assert!(matches!(
        host.respond_message(&VbaMessage {
            prompt: "M".to_string(),
            buttons: 1,
            title: "T".to_string(),
            kind: 64,
        }),
        teburu_vba::HostReply::Pending(_)
    ));
    let request = CapabilityRequest::new(
        "req-1",
        CapabilityKind::EnvironmentLookup {
            name: "MODE".to_string(),
        },
    );
    assert!(matches!(
        host.resolve_capability(&request),
        teburu_vba::HostReply::Pending(_)
    ));
}

#[test]
fn pending_prompt_message_form_map_to_runtime_input_protocol() {
    let input_pending = PendingInteraction {
        id: "req-1".to_string(),
        kind: PendingInteractionKind::Input(VbaInputRequest {
            prompt: "Name?".to_string(),
            title: "Greeting".to_string(),
            default_value: "Ada".to_string(),
            kind: 0,
        }),
        summary: PendingRequest::new("req-1", RequestKind::Input, "Name?", "inputbox"),
    };
    let RuntimePendingRequest::Input(request) =
        pending_to_runtime_request(&input_pending, Some("Module.Main")).expect("prompt request")
    else {
        panic!("expected input request");
    };
    assert_eq!(request.id.as_str(), "req-1");
    let RuntimeInputKind::Prompt { title, message } = &request.spec.kind else {
        panic!("expected prompt");
    };
    assert_eq!(title.as_deref(), Some("Greeting"));
    assert_eq!(message, "Name?");
    assert_eq!(
        request.spec.default,
        Some(InputValue::Text("Ada".to_string()))
    );
    let reply = input_response_to_reply(
        &input_pending,
        &RuntimeInputResponse::new("req-1", InputValue::Text("Grace".to_string())),
    )
    .expect("reply");
    assert_eq!(reply, InteractionReply::Input("Grace".to_string()));

    let message_pending = PendingInteraction {
        id: "req-2".to_string(),
        kind: PendingInteractionKind::Message(VbaMessage {
            prompt: "Continue?".to_string(),
            buttons: 4,
            title: "Confirm".to_string(),
            kind: 48,
        }),
        summary: PendingRequest::new("req-2", RequestKind::Message, "Continue?", "msgbox"),
    };
    let RuntimePendingRequest::Input(message_request) =
        pending_to_runtime_request(&message_pending, None).expect("message request")
    else {
        panic!("expected message input request");
    };
    let RuntimeInputKind::MessageButton {
        buttons,
        title,
        icon,
        default_button,
        ..
    } = &message_request.spec.kind
    else {
        panic!("expected message button kind");
    };
    assert_eq!(buttons.len(), 2);
    assert_eq!(buttons[0].id, "yes");
    assert_eq!(buttons[1].id, "no");
    assert_eq!(title.as_deref(), Some("Confirm"));
    assert_eq!(*icon, teburu_runtime::request::MessageIcon::Warning);
    assert_eq!(default_button.as_deref(), Some("yes"));
    assert_eq!(
        input_response_to_reply(
            &message_pending,
            &RuntimeInputResponse::new("req-2", InputValue::Text("no".to_string()))
        )
        .expect("message reply"),
        InteractionReply::Message(7)
    );
    assert_eq!(
        input_response_to_reply(
            &message_pending,
            &RuntimeInputResponse::new("req-2", InputValue::Integer(1))
        )
        .expect("message index reply"),
        InteractionReply::Message(6)
    );
    assert!(
        input_response_to_reply(
            &message_pending,
            &RuntimeInputResponse::new("req-2", InputValue::Text("bogus".to_string()))
        )
        .is_err()
    );

    let spec = FormSpec {
        name: "OrderForm".to_string(),
        title: "Order".to_string(),
        description: "Enter".to_string(),
        fields: vec![
            FormFieldSpec {
                name: "Quantity".to_string(),
                label: "Quantity".to_string(),
                value_type: FormFieldType::Integer,
                default_value: Some("1".to_string()),
                required: true,
                validation: FormFieldValidation {
                    min: Some(1.0),
                    max: Some(10.0),
                    min_length: None,
                    max_length: None,
                    allowed_values: Vec::new(),
                    required_prefix: None,
                },
                options: Vec::new(),
                events: Vec::new(),
                control_type: "TextBox".to_string(),
            },
            FormFieldSpec {
                name: "Region".to_string(),
                label: "Region".to_string(),
                value_type: FormFieldType::Choice,
                default_value: Some("North".to_string()),
                required: true,
                validation: FormFieldValidation::default(),
                options: vec!["North".to_string(), "South".to_string()],
                events: Vec::new(),
                control_type: "ComboBox".to_string(),
            },
        ],
        submit_label: "OK".to_string(),
        cancel_label: "Cancel".to_string(),
        max_response_bytes: Some(1024),
    };
    let runtime_form: RuntimeFormSpec = form_spec_to_runtime(&spec);
    assert_eq!(runtime_form.title, "Order");
    assert_eq!(runtime_form.fields.len(), 2);
    assert_eq!(
        runtime_form.fields[0].value_type,
        teburu_runtime::BindingType::Integer
    );
    assert_eq!(runtime_form.fields[0].constraints.max, Some(10.0));
    assert_eq!(runtime_form.fields[1].options, vec!["North", "South"]);
    let form_pending = PendingInteraction {
        id: "req-3".to_string(),
        kind: PendingInteractionKind::Capability(CapabilityRequest::new(
            "req-3",
            CapabilityKind::FormShow {
                name: "OrderForm".to_string(),
                spec: spec.clone(),
            },
        )),
        summary: PendingRequest::new("req-3", RequestKind::Capability, "form", "form"),
    };
    let RuntimePendingRequest::Input(form_request) =
        pending_to_runtime_request(&form_pending, None).expect("form input request")
    else {
        panic!("expected form input request");
    };
    assert!(matches!(
        form_request.spec.kind,
        RuntimeInputKind::Form { .. }
    ));
    assert!(form_request.spec.default.is_some());
    let fields = BTreeMap::from([
        (
            "Quantity".to_string(),
            teburu_runtime::value::InputValue::Integer(5),
        ),
        (
            "Region".to_string(),
            teburu_runtime::value::InputValue::Text("South".to_string()),
        ),
    ]);
    let reply = input_response_to_reply(
        &form_pending,
        &RuntimeInputResponse::new("req-3", InputValue::Form(fields)),
    )
    .expect("form reply");
    let InteractionReply::Capability(CapabilityResult::Form(response)) = reply else {
        panic!("expected form capability reply");
    };
    assert_eq!(
        response.values.get("Quantity").map(String::as_str),
        Some("5")
    );
    assert_eq!(
        response.values.get("Region").map(String::as_str),
        Some("South")
    );
}

#[test]
fn capability_protocol_translation_handles_all_kinds_and_custom_extensions() {
    let cases = vec![
        CapabilityRequest::new(
            "vfs-write",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Write {
                path: "sandbox\\dir\\a.txt".to_string(),
                data: b"data".to_vec(),
            }),
        ),
        CapabilityRequest::new(
            "vfs-append",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Append {
                path: "sandbox\\a.txt".to_string(),
                data: vec![1, 255],
            }),
        ),
        CapabilityRequest::new(
            "vfs-stat",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Stat {
                path: "sandbox\\a.txt".to_string(),
            }),
        ),
        CapabilityRequest::new(
            "vfs-curdir",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::CurrentDir),
        ),
        CapabilityRequest::new(
            "vfs-rmdir",
            CapabilityKind::Vfs(teburu_vba::VfsOperation::RemoveDir {
                path: "sandbox\\empty".to_string(),
            }),
        ),
        CapabilityRequest::new(
            "http",
            CapabilityKind::Http(HttpRequest::post("https://example.com/x", b"body".to_vec())),
        ),
        CapabilityRequest::new(
            "env",
            CapabilityKind::EnvironmentLookup {
                name: "MODE".to_string(),
            },
        ),
        CapabilityRequest::new(
            "clip",
            CapabilityKind::Clipboard(teburu_vba::ClipboardOperation::WriteText(
                "copy".to_string(),
            )),
        ),
        CapabilityRequest::new(
            "picker",
            CapabilityKind::FilePicker(teburu_vba::FilePickerRequest {
                mode: teburu_vba::FilePickerMode::Save,
                title: "Save".to_string(),
                initial_dir: None,
                media_types: vec![".txt".to_string()],
                multi_select: false,
                max_bytes: None,
            }),
        ),
        CapabilityRequest::new(
            "hostobj",
            CapabilityKind::HostObject(teburu_vba::HostObjectRequest {
                prog_id: "Scripting.Dictionary".to_string(),
                arguments: vec!["arg".to_string()],
            }),
        ),
        CapabilityRequest::new(
            "ext",
            CapabilityKind::ExternalData {
                source: "prices".to_string(),
                query: Some("Q1".to_string()),
            },
        ),
        CapabilityRequest::new(
            "control",
            CapabilityKind::HostControl(HostControlOperation::Wait { milliseconds: 10 }),
        ),
    ];
    for request in cases {
        let runtime = capability_request_to_runtime(&request.id, &request, None)
            .unwrap_or_else(|error| panic!("translate {}: {error}", request.id));
        assert_eq!(runtime.id.as_str(), request.id);
        match &request.kind {
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Write { path, .. }) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Vfs(RuntimeVfsOperation::Write { path: p, .. })
                        if p == &path.replace('\\', "/")
                ));
            }
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Append { .. }) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, parameters }
                        if name == "vba.vfs.append" && parameters.get("data_hex").map(String::as_str) == Some("01ff")
                ));
            }
            CapabilityKind::Vfs(teburu_vba::VfsOperation::Stat { .. }) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.vfs.stat"
                ));
            }
            CapabilityKind::Vfs(teburu_vba::VfsOperation::CurrentDir) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.vfs.curdir"
                ));
            }
            CapabilityKind::Vfs(teburu_vba::VfsOperation::RemoveDir { .. }) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.vfs.rmdir"
                ));
            }
            CapabilityKind::Http(_) => {
                assert!(matches!(&runtime.kind, RuntimeCapabilityKind::Http(_)));
            }
            CapabilityKind::EnvironmentLookup { .. } => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::EnvironmentLookup { name } if name == "MODE"
                ));
            }
            CapabilityKind::Clipboard(_) => {
                assert!(matches!(&runtime.kind, RuntimeCapabilityKind::Clipboard(_)));
            }
            CapabilityKind::FilePicker(_) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.file_picker"
                ));
            }
            CapabilityKind::HostObject(_) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::HostObject { class, arguments }
                        if class == "Scripting.Dictionary" && arguments.len() == 1
                ));
            }
            CapabilityKind::ExternalData { .. } => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::ExternalData { source, .. } if source == "prices"
                ));
            }
            CapabilityKind::HostControl(_) => {
                assert!(matches!(
                    &runtime.kind,
                    RuntimeCapabilityKind::Custom { name, .. } if name == "vba.host_control"
                ));
            }
            _ => {}
        }
    }
    // Round-trip results including custom extension results.
    let append_request = CapabilityRequest::new(
        "a",
        CapabilityKind::Vfs(teburu_vba::VfsOperation::Append {
            path: "sandbox/a".to_string(),
            data: vec![1],
        }),
    );
    let result = capability_result_from_runtime(
        &append_request,
        &RuntimeCapabilityResult::Custom {
            value: InputValue::Integer(5),
        },
    )
    .expect("append result");
    assert_eq!(
        result,
        CapabilityResult::Vfs(teburu_vba::VfsResult::Written(5))
    );
    let stat_request = CapabilityRequest::new(
        "s",
        CapabilityKind::Vfs(teburu_vba::VfsOperation::Stat {
            path: "sandbox/a".to_string(),
        }),
    );
    let meta = capability_result_from_runtime(
        &stat_request,
        &RuntimeCapabilityResult::Custom {
            value: InputValue::Form(BTreeMap::from([
                ("is_dir".to_string(), InputValue::Bool(false)),
                ("len".to_string(), InputValue::Integer(12)),
                ("modified".to_string(), InputValue::Number(45000.5)),
            ])),
        },
    )
    .expect("stat result");
    assert_eq!(
        meta,
        CapabilityResult::Vfs(teburu_vba::VfsResult::Metadata {
            is_dir: false,
            len: 12,
            modified: 45000.5
        })
    );
    let picker_request = CapabilityRequest::new(
        "p",
        CapabilityKind::FilePicker(teburu_vba::FilePickerRequest {
            mode: teburu_vba::FilePickerMode::Open,
            title: "Open".to_string(),
            initial_dir: None,
            media_types: Vec::new(),
            multi_select: true,
            max_bytes: None,
        }),
    );
    assert_eq!(
        capability_result_from_runtime(
            &picker_request,
            &RuntimeCapabilityResult::Custom {
                value: InputValue::Text("sandbox/a\nsandbox/b".to_string())
            }
        )
        .expect("picker"),
        CapabilityResult::FilePicker(vec!["sandbox/a".to_string(), "sandbox/b".to_string()])
    );
    // Denied/failed/timeout mapping.
    let denied = capability_result_from_runtime(
        &picker_request,
        &RuntimeCapabilityResult::Denied {
            reason: "policy".to_string(),
        },
    )
    .expect("denied");
    assert!(matches!(denied, CapabilityResult::Denied { .. }));
    // Bad HTTP method fails translation.
    let bad_http = CapabilityRequest::new(
        "bad",
        CapabilityKind::Http(HttpRequest {
            method: "TRACE".to_string(),
            url: "https://example.com".to_string(),
            headers: BTreeMap::new(),
            body: None,
            timeout_ms: None,
            follow_redirects: false,
        }),
    );
    assert!(capability_request_to_runtime("bad", &bad_http, None).is_err());
}

#[test]
fn message_event_and_diagnostic_conversions_are_deterministic() {
    let message = VbaMessage {
        prompt: "Hi?".to_string(),
        buttons: 3, // Yes/No/Cancel
        title: "T".to_string(),
        kind: 16, // Critical
    };
    let event = vba_message_to_event(&message);
    assert_eq!(event.text, "Hi?");
    assert_eq!(event.title.as_deref(), Some("T"));
    assert_eq!(event.buttons.len(), 3);
    assert_eq!(event.buttons[2].id, "cancel");
    assert_eq!(event.severity, teburu_core::Severity::Error);
    assert_eq!(event.icon, teburu_runtime::request::MessageIcon::Error);

    let report = ExecutionReport {
        state: SessionState::Failed,
        result: None,
        error: Some(teburu_vba::RuntimeError::FuelExhausted { limit: 10 }),
        steps: 10,
        events: Vec::new(),
        pending: None,
        resumes: 0,
    };
    let diagnostics = report_diagnostics(&report);
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, "vba.runtime.fuel_exhausted");
    assert_eq!(
        diagnostics[0].category,
        teburu_core::DiagnosticCategory::Limit
    );
    let diagnostic = runtime_error_to_diagnostic(&teburu_vba::RuntimeError::Unsupported {
        code: "vba.capability.timeout",
        feature: "http".to_string(),
        detail: "timeout".to_string(),
    });
    assert_eq!(
        diagnostic.category,
        teburu_core::DiagnosticCategory::Capability
    );
}

#[test]
fn value_conversions_cover_scalars_dates_arrays_errors_and_objects() {
    let date = teburu_core::CivilDate::new(2024, 1, 2).expect("date");
    let serial =
        input_value_to_vba_value(&InputValue::Date(date), teburu_core::DateSystem::Date1900);
    let Value::Date(serial) = serial else {
        panic!("expected date");
    };
    assert!((serial - 45_293.0).abs() < 1e-9);
    assert_eq!(
        input_value_to_vba_value(&InputValue::Integer(7), teburu_core::DateSystem::Date1900),
        Value::LongLong(7)
    );
    assert_eq!(
        input_value_to_vba_value(
            &InputValue::Error(ExcelError::Div0),
            teburu_core::DateSystem::Date1900
        ),
        Value::Error(2007)
    );
    let matrix = InputValue::matrix_from_rows(vec![
        vec![InputValue::Integer(1), InputValue::Integer(2)],
        vec![InputValue::Integer(3), InputValue::Integer(4)],
    ])
    .expect("matrix");
    let Value::Array(array) = input_value_to_vba_value(&matrix, teburu_core::DateSystem::Date1900)
    else {
        panic!("expected array");
    };
    assert_eq!(array.borrow().elements.len(), 4);
    assert_eq!(
        vba_value_to_output(&Value::Long(5)),
        OutputValue::Integer(5)
    );
    assert_eq!(
        vba_value_to_output(&Value::String("x".to_string())),
        OutputValue::Text("x".to_string())
    );
    assert_eq!(
        vba_value_to_output(&Value::Error(2007)),
        OutputValue::Error(ExcelError::Div0)
    );
    assert_eq!(
        vba_value_to_output(&Value::Object(None)),
        OutputValue::Text("Nothing".to_string())
    );
    assert!(matches!(
        vba_value_to_output(&Value::Array(array)),
        OutputValue::Matrix(_)
    ));
    assert_eq!(
        calc_value_to_cell_value(&teburu_calc::Value::Number(2.0)),
        CellValue::Number(2.0)
    );
    assert_eq!(
        calc_value_to_cell_value(&teburu_calc::Value::Error(ExcelError::Na)),
        CellValue::Error(ExcelError::Na)
    );
}

#[test]
fn vba_session_state_snapshot_restore_resumes_from_journal() {
    let program = Program::from_source(concat!(
        "Function Ask() As String\n",
        "    Dim a As String, b As String\n",
        "    a = InputBox(\"first\")\n",
        "    b = InputBox(\"second\")\n",
        "    Ask = a & \":\" & b\n",
        "End Function\n",
    ))
    .expect("program");
    let build = || {
        let mut interpreter = Interpreter::with_host(
            program.clone(),
            ExecutionLimits::default(),
            Box::new(DeferAllHost::default()),
        );
        interpreter.enable_object_model();
        VbaSession::new(interpreter)
    };
    let mut original = build();
    let outcome = original.start("Ask", &[]);
    let first_id = match outcome {
        SessionOutcome::InputRequired { ref pending, .. } => pending.id.clone(),
        other => panic!("expected pending, got {other:?}"),
    };
    let outcome = original.provide_input(&first_id, "one").expect("resume 1");
    assert!(matches!(outcome, SessionOutcome::InputRequired { .. }));
    let snapshot: SessionStateSnapshot = original.export_state();
    assert_eq!(snapshot.journal.len(), 1);
    assert_eq!(snapshot.state, SessionState::InputRequired);
    assert_eq!(
        snapshot.task,
        Some(SessionTaskSnapshot::Procedure {
            name: "Ask".to_string(),
            args: Vec::new()
        })
    );
    // Restore into a fresh interpreter/session.
    let mut restored_interpreter = Interpreter::with_host(
        program.clone(),
        ExecutionLimits::default(),
        Box::new(DeferAllHost::default()),
    );
    restored_interpreter.enable_object_model();
    let mut restored = VbaSession::from_state(restored_interpreter, snapshot).expect("restore");
    assert_eq!(restored.state(), SessionState::InputRequired);
    let pending = restored.pending().expect("pending").clone();
    assert_eq!(pending.id, "req-2");
    let outcome = restored
        .provide_input(&pending.id, "two")
        .expect("resume 2");
    let report = match outcome {
        SessionOutcome::Completed(report) => report,
        other => panic!("expected completion, got {other:?}"),
    };
    assert_eq!(report.result, Some(Value::String("one:two".to_string())));
    // Original resumes identically.
    let id = original.pending().expect("original pending").id.clone();
    let original_report = match original.provide_input(&id, "two").expect("orig resume 2") {
        SessionOutcome::Completed(report) => report,
        other => panic!("expected original completion, got {other:?}"),
    };
    assert_eq!(original_report.result, report.result);
    assert_eq!(original_report.steps, report.steps);
    // Invalid snapshot shapes fail closed.
    assert!(
        VbaSession::from_state(
            restored_interpreter_for_invalid(&program),
            SessionStateSnapshot {
                state: SessionState::InputRequired,
                task: None,
                journal: Vec::new(),
                pending: None,
                recorded_steps: 0,
                resumes: 0,
                report: ExecutionReport {
                    state: SessionState::InputRequired,
                    result: None,
                    error: None,
                    steps: 0,
                    events: Vec::new(),
                    pending: None,
                    resumes: 0,
                },
            }
        )
        .is_err()
    );
}

fn restored_interpreter_for_invalid(program: &Program) -> Interpreter {
    let mut interpreter = Interpreter::with_host(
        program.clone(),
        ExecutionLimits::default(),
        Box::new(DeferAllHost::default()),
    );
    interpreter.enable_object_model();
    interpreter
}

#[test]
fn runtime_bridge_works_directly_with_workbook_runtime() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            concat!(
                "Attribute VB_Name = \"Module1\"\r\n",
                "Public Function Bump() As Long\r\n",
                "    Sheet1.Range(\"A1\").Value = Sheet1.Range(\"A1\").Value + 5\r\n",
                "    Bump = Sheet1.Range(\"A1\").Value\r\n",
                "End Function\r\n",
            ),
        ))
        .build()
        .expect("project");
    let document = sample_document();
    let manifest = BindingManifest::new().with_output(teburu_runtime::binding::OutputBinding::new(
        "out",
        teburu_runtime::binding::BindingTarget::cell("Sheet1", "A1").expect("target"),
        teburu_runtime::binding::BindingType::Number,
    ));
    let mut runtime =
        WorkbookRuntime::new(document, manifest, RuntimeOptions::default()).expect("runtime");
    let mut bridge = VbaRuntimeBridge::new(
        &project_bytes,
        runtime.base_document(),
        VbaAttachOptions::default(),
    )
    .expect("bridge");
    bridge
        .attach_to_runtime(&mut runtime)
        .expect("attach workflow");
    assert!(
        bridge
            .inventory()
            .macro_names()
            .contains(&"Module1.Bump".to_string())
    );
    assert_eq!(bridge.session_state(), Some(SessionState::Ready));
    assert!(bridge.session_state_snapshot().is_some());
    let outcome = bridge
        .run_procedure(&mut runtime, "Module1.Bump", &[])
        .expect("run macro");
    assert_eq!(outcome.state, RuntimeSessionState::Completed);
    assert_eq!(bridge.last_result(), Some(Value::Long(15)));
    assert_eq!(
        outcome.outputs.get("result"),
        Some(&OutputValue::Integer(15))
    );
    runtime.recalculate().expect("recalc");
    assert_eq!(
        runtime.read_output("out").expect("out"),
        OutputValue::Number(15.0)
    );
    // The bridge's document snapshot now matches the committed runtime base.
    assert_eq!(
        runtime
            .base_document()
            .workbook()
            .sheet_by_name("Sheet1")
            .and_then(|s| s.cell(addr("A1")))
            .and_then(|c| c.value().cloned()),
        Some(CellValue::Number(15.0))
    );
    assert!(bridge.last_report().is_some());
    // Invalid/unknown snapshot restore fails closed.
    let bad = SessionStateSnapshot {
        state: SessionState::InputRequired,
        task: None,
        journal: Vec::new(),
        pending: Some(PendingInteraction {
            id: "x".to_string(),
            kind: PendingInteractionKind::Input(VbaInputRequest {
                prompt: "Q".to_string(),
                title: String::new(),
                default_value: String::new(),
                kind: 0,
            }),
            summary: PendingRequest::new("y", RequestKind::Input, "Q", "d"),
        }),
        recorded_steps: 0,
        resumes: 0,
        report: ExecutionReport {
            state: SessionState::InputRequired,
            result: None,
            error: None,
            steps: 0,
            events: Vec::new(),
            pending: None,
            resumes: 0,
        },
    };
    assert!(bridge.restore_session_snapshot(&mut runtime, bad).is_err());
}

#[test]
fn attach_options_and_password_paths_are_typed_without_byte_mutation() {
    let project_bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\r\nPublic Function F() As Long\r\nF = 1\r\nEnd Function\r\n",
        ))
        .with_protection(teburu_vba::FixtureProtection::Locked)
        .with_password("pw")
        .build()
        .expect("project");
    let original = project_bytes.clone();
    let document = sample_document();
    let error = VbaRuntimeBridge::new(&project_bytes, &document, VbaAttachOptions::default())
        .expect_err("missing password");
    assert!(matches!(
        error,
        teburu_vba::VbaAttachError::Project(teburu_vba::VbaError::ProtectedProject { .. })
    ));
    let error = VbaRuntimeBridge::new(
        &project_bytes,
        &document,
        VbaAttachOptions::default().with_password("wrong"),
    )
    .expect_err("wrong password");
    assert!(matches!(
        error,
        teburu_vba::VbaAttachError::Project(teburu_vba::VbaError::ProtectedProject { .. })
    ));
    assert_eq!(project_bytes, original);
    let bridge = VbaRuntimeBridge::new(
        &project_bytes,
        &document,
        VbaAttachOptions::default().with_password("pw"),
    )
    .expect("correct password");
    assert!(bridge.inventory().protected);
    assert!(bridge.inventory().executable);
    assert_eq!(project_bytes, original);
    let malformed = VbaRuntimeBridge::new(&[0u8; 8], &document, VbaAttachOptions::default())
        .expect_err("malformed");
    assert!(matches!(malformed, VbaAttachError::Project(_)));
    let _ = (
        HostControlOperation::Beep,
        CapabilityPolicy::default(),
        NetworkEffect {
            method: "GET".to_string(),
            url: String::new(),
            final_url: None,
            status: 0,
            request_bytes: 0,
            response_bytes: 0,
            redirects: 0,
        },
    );
}
