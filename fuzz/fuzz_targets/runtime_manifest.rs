#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = teburu_wire::runtime::decode_manifest_json_bytes(data);
    let _ = teburu_wire::runtime::decode_session_export_json_bytes(data);
    let _ = teburu_wire::runtime::decode_session_snapshot_json_bytes(data);
    let _ = teburu_wire::runtime::decode_session_summary_json_bytes(data);
    let _ = teburu_wire::runtime::decode_validation_report_json_bytes(data);
    let _ = teburu_wire::runtime::decode_diagnostics_json_bytes(data);
    let _ = teburu_wire::runtime::decode_error_analysis_json_bytes(data);
    let _ = teburu_wire::runtime::decode_error_explanation_json_bytes(data);
});
