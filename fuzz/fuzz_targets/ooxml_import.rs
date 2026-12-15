#![no_main]

use libfuzzer_sys::fuzz_target;
use teburu_core::Limits;

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default();
    let _ = teburu_ooxml::validate::validate_bytes(data, &limits);
    if let Ok(package) = teburu_ooxml::read_package(data, &limits) {
        let _ = teburu_ooxml::import_workbook(&package, &limits);
    }
});
