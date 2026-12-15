#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = teburu_wire::runtime::decode_input_spec_json(&text);
    let _ = teburu_wire::runtime::decode_input_request_json(&text);
    let _ = teburu_wire::runtime::decode_input_response_json(&text);
    let _ = teburu_wire::runtime::decode_capability_request_json(&text);
    let _ = teburu_wire::runtime::decode_capability_result_json(&text);
    let _ = teburu_wire::runtime::decode_message_event_json(&text);
    let _ = teburu_wire::runtime::decode_form_spec_json(&text);
    let _ = teburu_wire::runtime::decode_input_value_json(&text);
    let _ = teburu_wire::runtime::decode_output_value_json(&text);
});
