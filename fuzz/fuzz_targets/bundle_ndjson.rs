#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use teburu_wire::bundle::BundleNdjsonReader;

fuzz_target!(|data: &[u8]| {
    let mut reader = BundleNdjsonReader::new(Cursor::new(data));
    for _ in 0..64 {
        if !matches!(reader.read_node(), Ok(Some(_))) {
            break;
        }
    }
    let mut reader = BundleNdjsonReader::new(Cursor::new(data));
    for _ in 0..64 {
        if !matches!(reader.read_edge(), Ok(Some(_))) {
            break;
        }
    }
    let mut reader = BundleNdjsonReader::new(Cursor::new(data));
    for _ in 0..64 {
        if !matches!(reader.read_package_entry(), Ok(Some(_))) {
            break;
        }
    }
});
