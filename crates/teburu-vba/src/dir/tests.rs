use super::*;

#[test]
fn parses_libid_components() {
    let libid = parse_libid(
        "*\\G{00020430-0000-0000-C000-000000000046}#2.0#0#C:\\Windows\\stdole2.tlb#OLE Automation",
    );
    assert_eq!(
        libid.guid.as_deref(),
        Some("{00020430-0000-0000-C000-000000000046}")
    );
    assert_eq!(libid.major, Some(2));
    assert_eq!(libid.minor, Some(0));
    assert_eq!(libid.lcid, Some(0));
    assert_eq!(libid.path.as_deref(), Some("C:\\Windows\\stdole2.tlb"));
    assert_eq!(libid.reg_name.as_deref(), Some("OLE Automation"));
}

#[test]
fn formats_guid_little_endian_layout() {
    let bytes = [
        0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF,
        0x00,
    ];
    assert_eq!(format_guid(bytes), "{44332211-6655-8877-99AA-BBCCDDEEFF00}");
}
