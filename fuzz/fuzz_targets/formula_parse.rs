#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = teburu_formula::lex(&text);
    let _ = teburu_formula::parse_formula(&text);
});
