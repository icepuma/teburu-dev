//! wasm-bindgen boundary tests (M11-17), runnable with
//! `wasm-pack test --node crates/teburu-wasm`. Covers options, errors, handle
//! lifecycle, byte transfer, runtime input API, workflow resume, and the VBA
//! invocation/suspend surface through the exported wasm-bindgen API.

#![cfg(target_arch = "wasm32")]

use serde::Serialize;
use serde_json::Value as JsonValue;
use teburu::teburu_wire::json::to_canonical_string;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

use teburu_wasm::{VbaProjectHandle, WorkbookHandle, WorkbookRuntimeHandle};

const QUOTE: &[u8] = include_bytes!("fixtures/quote.xlsx");
const MANIFEST: &str = include_str!("fixtures/quote-manifest.json");
const MACRO_VBA: &[u8] = include_bytes!("fixtures/macro-vba.bin");
const GOLDEN: &str = include_str!("fixtures/golden.json");

fn to_json(value: JsValue) -> JsonValue {
    serde_wasm_bindgen::from_value(value).expect("JS value converts to JSON")
}

fn to_js<T: Serialize>(value: &T) -> JsValue {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .expect("value serializes to JS")
}

fn json_eq(left: &JsonValue, right: &JsonValue) -> bool {
    match (left, right) {
        (JsonValue::Number(a), JsonValue::Number(b)) => a.as_f64() == b.as_f64(),
        (JsonValue::Array(a), JsonValue::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| json_eq(x, y))
        }
        (JsonValue::Object(a), JsonValue::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| json_eq(value, other)))
        }
        _ => left == right,
    }
}

fn assert_json_eq(actual: &JsonValue, expected: &JsonValue, context: &str) {
    assert!(
        json_eq(actual, expected),
        "{context}: actual {actual:?} != expected {expected:?}"
    );
}

fn golden() -> JsonValue {
    serde_json::from_str(GOLDEN).expect("golden JSON")
}

fn error_parts(error: JsValue) -> (String, String, bool) {
    let name = js_sys::Reflect::get(&error, &JsValue::from_str("name"))
        .ok()
        .and_then(|value| value.as_string())
        .unwrap_or_default();
    let code = js_sys::Reflect::get(&error, &JsValue::from_str("code"))
        .ok()
        .and_then(|value| value.as_string())
        .unwrap_or_default();
    let details = js_sys::Reflect::get(&error, &JsValue::from_str("details"))
        .ok()
        .map(|value| value.is_object())
        .unwrap_or(false);
    (name, code, details)
}

#[wasm_bindgen_test]
fn workbook_import_edit_emit_bundle_and_errors() {
    let expected = golden();
    let mut workbook = WorkbookHandle::from_bytes(QUOTE, None).expect("import quote");
    let info = to_json(workbook.info_js().expect("info"));
    assert_eq!(info["revision"], 0);
    assert_eq!(info["f0Eligible"], true);
    let graph = to_json(workbook.graph_js().expect("graph"));
    assert_eq!(
        graph["nodeCount"],
        expected["workbook"]["graph"]["nodeCount"]
    );
    assert_eq!(
        graph["edgeCount"],
        expected["workbook"]["graph"]["edgeCount"]
    );

    let recalc = to_json(workbook.recalculate(None).expect("recalc"));
    assert_eq!(recalc["evaluatedCells"], 4);
    let a3 = to_json(workbook.get_value("Sheet1", "A3").expect("A3"));
    assert_json_eq(&a3, &expected["workbook"]["recalc"]["A3"], "A3");
    let emitted_f0 = workbook.emit_workbook().expect("F0 emit");
    assert_eq!(emitted_f0, QUOTE);
    let report = to_json(workbook.emission_report().expect("report"));
    assert_eq!(report["f0ByteIdentical"], true);

    let edited = to_json(
        workbook
            .set_value("Sheet1", "A1", JsValue::from_f64(5.0))
            .expect("edit"),
    );
    assert_eq!(edited["applied"], true);
    assert_eq!(to_json(workbook.revision_js()), 1.0);
    let _ = workbook.recalculate(None).expect("recalc edited");
    let a3_edited = to_json(workbook.get_value("Sheet1", "A3").expect("A3 edited"));
    assert_json_eq(&a3_edited, &expected["workbook"]["edit"]["A3"], "edited A3");
    let emitted_edited = workbook.emit_workbook().expect("emit edited");
    assert_ne!(emitted_edited, QUOTE);

    let workbook = WorkbookHandle::from_bytes(QUOTE, None).expect("import quote again");
    let bundle = workbook.export_bundle_json().expect("bundle json");
    assert!(bundle.contains("teburu.bundle.v2"));
    let mut restored = WorkbookHandle::from_bundle_json(&bundle).expect("restore bundle");
    let restored_emit = restored.emit_workbook().expect("restored emit");
    assert_eq!(restored_emit, QUOTE);
    let restored_json = restored.export_bundle_json().expect("restored bundle");
    assert_eq!(
        to_canonical_string(
            &serde_json::from_str::<JsonValue>(&restored_json).expect("parse restored bundle")
        )
        .expect("canonical restored"),
        to_canonical_string(&serde_json::from_str::<JsonValue>(&bundle).expect("parse bundle"))
            .expect("canonical bundle")
    );

    let error = WorkbookHandle::from_bytes(&[1, 2, 3], None).expect_err("bad bytes");
    let (name, code, has_details) = error_parts(error);
    assert_eq!(name, "TeburuError");
    assert_eq!(code, "teburu.ooxml");
    assert!(has_details);
}

trait RevisionJs {
    fn revision_js(&self) -> JsValue;
}
impl RevisionJs for WorkbookHandle {
    fn revision_js(&self) -> JsValue {
        JsValue::from_f64(self.revision())
    }
}

#[wasm_bindgen_test]
fn runtime_inputs_outputs_validation_and_workflow_suspend_resume() {
    let expected = golden();
    let manifest = JsValue::from_str(MANIFEST);
    let mut runtime = WorkbookRuntimeHandle::from_bytes(QUOTE, manifest, None).expect("runtime");
    assert_eq!(runtime.session_state(), "ready");
    let batch = to_json(
        runtime
            .set_inputs(to_js(&serde_json::json!({
                "quantity": 5,
                "price": 4
            })))
            .expect("set inputs"),
    );
    assert_eq!(batch["applied"], 2);
    let _ = runtime.run().expect("run");
    let outputs = to_json(runtime.read_outputs().expect("outputs"));
    assert_json_eq(&outputs, &expected["runtime"]["base"]["outputs"], "outputs");
    let report = to_json(
        runtime
            .validate(Some(to_js(&serde_json::json!({
                "mode": "full",
                "policy": "lenient"
            }))))
            .expect("validate"),
    );
    assert_eq!(report["schema"], "teburu.runtime.validation.v1");
    let report_codes: Vec<&str> = report["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter_map(|item| item["code"].as_str())
        .collect();
    let golden_codes: Vec<&str> = expected["runtime"]["base"]["validation"]["codes"]
        .as_array()
        .expect("golden codes")
        .iter()
        .filter_map(JsonValue::as_str)
        .collect();
    assert_eq!(report_codes, golden_codes);
    let snapshot = to_json(runtime.snapshot().expect("snapshot"));
    assert_eq!(snapshot["schema"], "teburu.runtime.session-snapshot.v1");

    let step_fn = js_sys::Function::new_with_args(
        "ctx",
        "if (ctx.declined.includes('ask')) return {kind:'failed', code:'DECLINED', message:'declined'}; \
         if (!ctx.inputs.ask) return {kind:'suspend', messages:[{text:'start'}], inputs:[{id:'ask', spec:{name:'value', kind:{kind:'prompt', title:null, message:'Name?'}, value_type:{kind:'text'}, shape:{kind:'scalar'}, constraints:{min:null,max:null,min_length:null,max_length:null,allowed_values:[]}, default:null, required:true, description:''}, origin:null}]}; \
         return {kind:'completed', outputs:{greeting:{kind:'text', value:'Hi ' + ctx.inputs.ask.value}}, messages:[{text:'done'}]};",
    );
    runtime
        .register_workflow("prompt", to_js(&Vec::<JsonValue>::new()), step_fn.into())
        .expect("register workflow");
    let suspended = to_json(runtime.run_workflow("prompt").expect("run workflow"));
    assert_eq!(suspended["state"], "input_required");
    assert_eq!(
        suspended["pendingInputs"]
            .as_array()
            .expect("pending")
            .len(),
        1
    );
    assert_eq!(suspended["messages"][0]["text"].as_str(), Some("start"));
    let completed = to_json(
        runtime
            .provide_inputs(to_js(&serde_json::json!({"ask": "Ada"})))
            .expect("provide input"),
    );
    assert_eq!(completed["state"], "completed");
    assert_eq!(
        completed["workflowOutputs"]["greeting"]["value"].as_str(),
        Some("Hi Ada")
    );

    let error = WorkbookRuntimeHandle::from_bytes(QUOTE, JsValue::from_str("{}"), None)
        .expect_err("invalid manifest");
    let (name, code, has_details) = error_parts(error);
    assert_eq!(name, "TeburuError");
    assert_eq!(code, "teburu.runtime_wire");
    assert!(has_details);
}

#[wasm_bindgen_test]
fn vba_macro_input_resume_and_error_surface() {
    let expected = golden();
    let project = VbaProjectHandle::parse(MACRO_VBA).expect("parse VBA");
    let summary = to_json(project.summary().expect("summary"));
    assert_eq!(summary["name"], expected["vba"]["summary"]["name"]);
    let procedures = to_json(project.procedures().expect("procedures"));
    assert_eq!(procedures.as_array().expect("procedures array").len(), 6);

    let mut session = VbaProjectHandle::parse(MACRO_VBA)
        .expect("parse VBA again")
        .create_session(Some(to_js(&serde_json::json!({
            "host": {"deferInputs": true, "environment": {"MODE": "prod"}, "vfs": {}}
        }))))
        .expect("session");
    let add = to_json(
        session
            .run_macro("Add", Some(to_js(&serde_json::json!([2, 3]))))
            .expect("run Add"),
    );
    assert_json_eq(&add["result"], &expected["vba"]["macros"]["Add"], "Add");
    let env = to_json(session.run_macro("UseEnv", None).expect("run UseEnv"));
    assert_json_eq(
        &env["result"],
        &expected["vba"]["macros"]["UseEnv"],
        "UseEnv",
    );

    let mut ask = to_json(session.run_macro("Ask", None).expect("run Ask"));
    assert_eq!(ask["state"], "input_required");
    let request_id = ask["pending"]["id"]
        .as_str()
        .expect("pending id")
        .to_owned();
    ask = to_json(
        session
            .provide_input(&request_id, "Ada")
            .expect("provide input"),
    );
    assert_eq!(ask["state"], "completed");
    assert_eq!(ask["result"]["value"].as_str(), Some("Hello Ada"));

    let missing = to_json(session.run_macro("MissingProc", None).expect("missing"));
    assert_eq!(missing["state"], "failed");
    assert_eq!(
        missing["error"]["code"].as_str(),
        Some("vba.runtime.vba_error")
    );
    session.cancel();

    let error = VbaProjectHandle::parse(&[0, 1, 2]).expect_err("invalid vba");
    let (name, code, has_details) = error_parts(error);
    assert_eq!(name, "TeburuError");
    assert_eq!(code, "teburu.vba");
    assert!(has_details);
}

#[wasm_bindgen_test]
fn ndjson_byte_map_slices_views_and_rejects_invalid_bytes() {
    let workbook = WorkbookHandle::from_bytes(QUOTE, None).expect("import quote");
    let ndjson = workbook.export_bundle_ndjson().expect("export ndjson");
    let keys = js_sys::Object::keys(&js_sys::Object::from(ndjson.clone()));
    let views = js_sys::Object::new();
    let mut wrapped_dataview = false;
    let mut wrapped_u16 = false;
    for index in 0..keys.length() {
        let key = keys.get(index);
        let value = js_sys::Reflect::get(&ndjson, &key).expect("ndjson entry");
        let raw = js_sys::Uint8Array::new(&value).to_vec();
        if !wrapped_dataview && !raw.is_empty() {
            wrapped_dataview = true;
            let mut padded = vec![0xAA, 0xBB];
            padded.extend_from_slice(&raw);
            padded.push(0xCC);
            let buffer = js_sys::Uint8Array::from(padded.as_slice()).buffer();
            let view = js_sys::DataView::new(&buffer, 2, raw.len());
            js_sys::Reflect::set(&views, &key, &view).expect("set DataView entry");
        } else if !wrapped_u16 && !raw.is_empty() && raw.len() % 2 == 0 {
            wrapped_u16 = true;
            let mut padded = vec![0xAA, 0xBB];
            padded.extend_from_slice(&raw);
            padded.extend_from_slice(&[0xCC, 0xDD]);
            let buffer = js_sys::Uint8Array::from(padded.as_slice()).buffer();
            let u16_view = js_sys::Uint16Array::new_with_byte_offset_and_length(
                &buffer,
                2,
                (raw.len() / 2) as u32,
            );
            js_sys::Reflect::set(&views, &key, &u16_view).expect("set Uint16Array entry");
        } else {
            js_sys::Reflect::set(&views, &key, &value).expect("set Uint8Array entry");
        }
    }
    assert!(
        wrapped_dataview,
        "fixture ndjson must have at least one entry"
    );
    let mut restored =
        WorkbookHandle::from_bundle_ndjson(views.into()).expect("restore DataView/Uint16Array");
    assert_eq!(restored.emit_workbook().expect("emit"), QUOTE);

    let bad = js_sys::Object::new();
    let arr = js_sys::Array::of1(&JsValue::from_f64(256.0));
    js_sys::Reflect::set(&bad, &JsValue::from_str("manifest.json"), &arr).expect("set bad");
    let error = WorkbookHandle::from_bundle_ndjson(bad.into()).expect_err("byte 256 must fail");
    let (_, code, _) = error_parts(error);
    assert_eq!(code, "teburu.invalid_argument");

    // Sparse huge JS array must fail with invalid_argument instead of OOM-trapping WASM.
    let sparse_map = js_sys::Object::new();
    let sparse = js_sys::Array::new_with_length(1_000_000_000);
    js_sys::Reflect::set(&sparse_map, &JsValue::from_str("manifest.json"), &sparse)
        .expect("set sparse");
    let sparse_err =
        WorkbookHandle::from_bundle_ndjson(sparse_map.into()).expect_err("sparse array must fail");
    let (_, sparse_code, _) = error_parts(sparse_err);
    assert_eq!(sparse_code, "teburu.invalid_argument");
}
