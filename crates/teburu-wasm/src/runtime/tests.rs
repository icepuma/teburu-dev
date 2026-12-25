use super::*;
use teburu::teburu_runtime::BindingManifest;

fn make_runtime() -> WorkbookRuntimeHandle {
    let imported = ImportedWorkbook::from_bytes(include_bytes!("../../tests/fixtures/quote.xlsx"))
        .expect("import quote fixture");
    let runtime = WorkbookRuntime::new(
        imported.into_document(),
        BindingManifest::new(),
        Default::default(),
    )
    .expect("create runtime");
    let host_state = Rc::new(RefCell::new(HostState {
        input_callback: None,
        capability_callback: None,
        error: None,
    }));
    WorkbookRuntimeHandle {
        runtime: Runtime::from_runtime(runtime),
        host_state: Some(host_state),
    }
}

#[test]
fn host_error_latch_clears_on_err_reset_and_cancel() {
    let mut handle = make_runtime();
    let latched = WasmError::new("teburu.host_callback_failed", "boom");
    let set_err = |h: &WorkbookRuntimeHandle| {
        h.host_state
            .as_ref()
            .expect("host state")
            .borrow_mut()
            .error = Some(latched.clone());
    };
    let has_err = |h: &WorkbookRuntimeHandle| {
        h.host_state
            .as_ref()
            .expect("host state")
            .borrow()
            .error
            .is_some()
    };

    set_err(&handle);
    let mapped = handle.map_host_runtime_err(RuntimeError::UnknownWorkflow {
        name: "missing".to_owned(),
    });
    assert_eq!(mapped.code, "teburu.host_callback_failed");
    assert!(!has_err(&handle));

    let fallback = handle.map_host_runtime_err(RuntimeError::UnknownWorkflow {
        name: "missing".to_owned(),
    });
    assert_eq!(fallback.code, "teburu.runtime.unknown_workflow");

    set_err(&handle);
    handle.reset();
    assert!(!has_err(&handle));
    assert!(handle.check_host_error().is_ok());

    set_err(&handle);
    let cancelled = handle.cancel_json();
    assert!(cancelled.is_ok());
    assert!(!has_err(&handle));
    assert!(handle.check_host_error().is_ok());
}
