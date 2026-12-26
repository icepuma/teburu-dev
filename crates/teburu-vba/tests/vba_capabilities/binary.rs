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

#[test]
fn empty_binary_form_decodes_with_no_controls() {
    let bytes = vec![
        0x00, 0x04, 0x18, 0x00, 0x00, 0x0c, 0x00, 0x08, 0x00, 0x7d, 0x00, 0x00, 0x6b, 0x1f, 0x00,
        0x00, 0xc6, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    let form = parse_form_designer("frmFinanceBulk", &bytes).unwrap();
    assert_eq!(form.name, "frmFinanceBulk");
    assert!(form.controls.is_empty());
}

#[test]
fn unaligned_name_and_position_decode_and_reject_truncation() {
    let mut site = Vec::new();
    // mask = 0x1f5 (bits 0,2,4,5,6,7,8): name + id + tab/group + clsid + position.
    let mask: u32 = 0x1f5;
    site.extend(mask.to_le_bytes());
    let name = b"peFocus_add"; // 11 bytes -> 1 byte pad before Position
    site.extend(((name.len() as u32) | 0x8000_0000).to_le_bytes()); // f[0] name
    site.extend(1u32.to_le_bytes()); // f[2] id
    site.extend(0u32.to_le_bytes()); // f[4] bit_flags
    site.extend(0u32.to_le_bytes()); // f[5] object_stream_size
    site.extend(0u16.to_le_bytes()); // f[6] tab_index
    site.extend(23u16.to_le_bytes()); // f[7] clsid (TextBox)
    site.extend(name);
    site.push(0); // pad to 4 bytes
    site.extend(120i32.to_le_bytes()); // left
    site.extend(240i32.to_le_bytes()); // top

    let mut data = vec![0, 1, 0, 0]; // class table entry + align
    data.extend(0u16.to_le_bytes()); // site version
    data.extend((site.len() as u16).to_le_bytes());
    data.extend(&site);

    let mut bytes = vec![0, 4, 4, 0, 0, 0, 0, 0, 0, 0]; // empty form header + class table 0
    bytes.extend(1u32.to_le_bytes()); // count
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(&data);

    let form = parse_form_designer("frmFinanceActivities", &bytes).unwrap();
    let control = form.control("peFocus_add").expect("control decoded");
    assert_eq!(control.control_type, "TextBox");
    assert_eq!(
        control.properties.get("left").map(String::as_str),
        Some("120")
    );
    assert_eq!(
        control.properties.get("top").map(String::as_str),
        Some("240")
    );
    for end in 0..bytes.len() {
        assert!(parse_form_designer("frmFinanceActivities", &bytes[..end]).is_err());
    }
}

#[test]
fn unaligned_caption_tag_and_tip_strings_align_to_four_bytes() {
    // Form header with Caption = "Hello" (5 bytes + 3 pad bytes inside cbForm).
    let caption = b"Hello";
    let mut form_body = Vec::new();
    form_body.extend((1u32 << 19).to_le_bytes());
    form_body.extend(((caption.len() as u32) | 0x8000_0000).to_le_bytes());
    form_body.extend(caption);
    form_body.extend([0, 0, 0]);

    // Site with Name ("abc", 3B), Tag ("xy", 2B), Position, ControlTipText ("z", 1B).
    let mut site = Vec::new();
    let mask: u32 = 0x983; // bits 0, 1, 7, 8, 11
    site.extend(mask.to_le_bytes());
    site.extend((3u32 | 0x8000_0000).to_le_bytes()); // f[0] name
    site.extend((2u32 | 0x8000_0000).to_le_bytes()); // f[1] tag
    site.extend(23u16.to_le_bytes()); // f[7] TextBox
    site.extend(0u16.to_le_bytes()); // align after u16 before f[11]
    site.extend((1u32 | 0x8000_0000).to_le_bytes()); // f[11] controltiptext
    site.extend(b"abc");
    site.push(0); // pad name
    site.extend(b"xy");
    site.extend([0, 0]); // pad tag
    site.extend((-5i32).to_le_bytes()); // left
    site.extend(42i32.to_le_bytes()); // top
    site.extend(b"z");
    site.extend([0, 0, 0]); // trailing pad

    let mut data = vec![0, 1, 0, 0];
    data.extend(0u16.to_le_bytes());
    data.extend((site.len() as u16).to_le_bytes());
    data.extend(&site);

    let mut bytes = Vec::new();
    bytes.extend(0x0400u16.to_le_bytes());
    bytes.extend((form_body.len() as u16).to_le_bytes());
    bytes.extend(&form_body);
    bytes.extend(0u16.to_le_bytes()); // class table count
    bytes.extend(1u32.to_le_bytes()); // site count
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(&data);

    let form = parse_form_designer("UnalignedForm", &bytes).unwrap();
    assert_eq!(form.spec.title, "Hello");
    let control = form.control("abc").expect("control decoded");
    assert_eq!(
        control.properties.get("tag").map(String::as_str),
        Some("xy")
    );
    assert_eq!(
        control.properties.get("left").map(String::as_str),
        Some("-5")
    );
    assert_eq!(
        control.properties.get("top").map(String::as_str),
        Some("42")
    );
    assert_eq!(
        control.properties.get("controltiptext").map(String::as_str),
        Some("z")
    );
    // Extra 4 trailing bytes beyond padding must still fail.
    bytes.extend([0, 0, 0, 0]);
    assert!(parse_form_designer("UnalignedForm", &bytes).is_err());
}
