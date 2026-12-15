#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    let _ = teburu_vba::parse_module(&source);
    let _ = teburu_vba::Program::from_source(&source);
    let _ = teburu_vba::parse_project_text(&source);
    let _ = teburu_vba::parse_http_url(&source);
    let _ = teburu_vba::parse_range_reference("Sheet1", &source);
    let _ = teburu_vba::parse_form_designer("Form1", data);
    let _ = teburu_vba::parse_project_wm(data, 65001);
});
