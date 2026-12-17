use super::parse_form_designer;

#[test]
fn binary_form_sites_decode_names_and_reject_truncation() {
    let mut bytes = vec![
        0, 4, 12, 0, 0, 0, 8, 0, 4, 0, 0, 128, b'T', b'e', b's', b't', 0, 0, 1, 0, 0, 0, 28, 0, 0,
        0, 0, 1, 0, 0, 0, 0, 20, 0, 129, 0, 0, 0, 8, 0, 0, 0, 23, 0, 0, 0,
    ];
    for w in "Rate".encode_utf16() {
        bytes.extend(w.to_le_bytes());
    }
    let definition = parse_form_designer("Form1", &bytes).unwrap();
    assert_eq!(definition.spec.title, "Test");
    assert!(definition.spec.field("Rate").is_some());
    for end in 0..bytes.len() {
        assert!(parse_form_designer("Form1", &bytes[..end]).is_err());
    }
    bytes[27] = 0x82;
    assert!(parse_form_designer("Form1", &bytes).is_err());
}

#[test]
fn compressed_site_run_preserves_order_and_rejects_unknown_classes() {
    let mut bytes = vec![
        0, 4, 4, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 44, 0, 0, 0, 0, 130, 1, 0,
    ];
    for name in [b"From", b"Dest"] {
        bytes.extend([0, 0, 16, 0, 129, 0, 0, 0, 4, 0, 0, 128, 23, 0, 0, 0]);
        bytes.extend(name);
    }
    let form = parse_form_designer("Route", &bytes).unwrap();
    assert!(form.spec.field("From").is_some());
    assert!(form.spec.field("Dest").is_some());
    bytes[34] = 255;
    assert_eq!(
        parse_form_designer("Route", &bytes).unwrap_err().code,
        "vba.forms.binary_designer_unsupported"
    );
    bytes[34] = 23;
    bytes[18] = 1;
    assert!(parse_form_designer("Route", &bytes).is_err());
}
