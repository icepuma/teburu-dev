#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    let _ = teburu_vba::parse_module(&source);
    let _ = teburu_vba::Program::from_source(&source);
});
