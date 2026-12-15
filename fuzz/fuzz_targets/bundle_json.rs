#![no_main]

use libfuzzer_sys::fuzz_target;
use teburu_wire::{BundleLimits, WorkbookBundle};

fuzz_target!(|data: &[u8]| {
    let _ = WorkbookBundle::from_json_bytes_with_limits(data, &BundleLimits::default());
});
