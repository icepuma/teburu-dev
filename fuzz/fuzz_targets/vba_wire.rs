#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let limits = teburu_wire::RuntimeWireLimits::DEFAULT;
    let _ = teburu_wire::vba::decode_vba_pending_interaction_json(&text, &limits);
    let _ = teburu_wire::vba::decode_vba_interaction_reply_json(&text, &limits);
    let _ = teburu_wire::vba::decode_vba_capability_request_json(&text, &limits);
    let _ = teburu_wire::vba::decode_vba_capability_result_json(&text, &limits);
    let _ = teburu_wire::vba::decode_vba_form_spec_json(&text, &limits);
    let _ = teburu_wire::vba::decode_vba_form_spec_domain_json(&text, &limits);
    let _ = teburu_wire::vba::decode_vba_message_json(&text, &limits);
    let _ = teburu_wire::vba::decode_vba_session_snapshot_json(&text);
    let _ = teburu_wire::vba::decode_vba_session_state_json(&text, &limits);
    let _ = teburu_wire::vba::decode_vba_execution_report_json(&text);
    let _ = teburu_wire::vba::decode_vba_inventory_json(&text);
});
