use super::*;

#[test]
fn reads_all_wild_corpus_workbooks_parse_only_or_fail_with_typed_errors() {
    let root = wild_path("");
    if !root.is_dir() {
        return;
    }
    let mut files = Vec::new();
    collect_wild_workbooks(&root, &mut files);
    assert!(!files.is_empty(), "wild corpus fixtures should be present");
    for path in files {
        let bytes = std::fs::read(&path).expect("read wild fixture");
        match read_package(&bytes, &Limits::default()) {
            Ok(package) => {
                assert_eq!(
                    package.emit().expect("F0 emit"),
                    bytes,
                    "{}",
                    path.display()
                );
                assert!(package.capabilities().part_count > 0, "{}", path.display());
            }
            Err(error) => {
                assert!(
                    !error.to_string().is_empty(),
                    "{}: typed error should have a message",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn dirty_emit_on_wild_strict_fixture_preserves_untouched_parts() {
    let Some(bytes) = read_wild("poi/SampleSS.strict.xlsx") else {
        return;
    };
    let mut package = read_package(&bytes, &Limits::default()).expect("strict fixture");
    let before: Vec<(String, Vec<u8>, ZipEntryMetadata)> = package
        .package()
        .parts()
        .iter()
        .map(|part| {
            (
                part.name().to_string(),
                part.payload().to_vec(),
                part.metadata().clone(),
            )
        })
        .collect();
    assert!(package
        .replace_part_payload(
            "xl/worksheets/sheet1.xml",
            r#"<?xml version="1.0"?><worksheet xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main"/>"#
                .as_bytes()
                .to_vec(),
        )
        .expect("replace sheet"));
    let emitted = package.emit().expect("emit dirty wild fixture");
    let reimported = read_package(&emitted, &Limits::default()).expect("reimport");
    assert_eq!(reimported.package().len(), before.len());
    for (index, part) in reimported.package().parts().iter().enumerate() {
        let (name, payload, metadata) = &before[index];
        assert_eq!(part.name().as_str(), name);
        if name == "xl/worksheets/sheet1.xml" {
            assert!(part.payload().starts_with(b"<?xml"));
        } else {
            assert_eq!(part.payload(), payload.as_slice());
            let actual = part.metadata();
            assert_eq!(actual.crc32, metadata.crc32);
            assert_eq!(actual.compressed_size, metadata.compressed_size);
            assert_eq!(actual.uncompressed_size, metadata.uncompressed_size);
            assert_eq!(actual.compression_method, metadata.compression_method);
            assert_eq!(actual.dos_time, metadata.dos_time);
            assert_eq!(actual.dos_date, metadata.dos_date);
            assert_eq!(actual.comment, metadata.comment);
            assert_eq!(actual.extra, metadata.extra);
        }
    }
}

#[test]
fn reads_wild_adversarial_xxe_fixture_safely_if_present() {
    let Some(bytes) = read_wild("poi/adversarial/xxe_in_schema.xlsx") else {
        return;
    };
    match read_package(&bytes, &Limits::default()) {
        Ok(package) => {
            assert_eq!(package.emit().expect("F0"), bytes);
        }
        Err(error) => {
            assert!(!error.to_string().is_empty());
        }
    }
}
