//! Integration tests for the lazy OPC part store (M3-04).

use std::borrow::Cow;

use teburu_core::{CellValue, Limits, PartName};
use teburu_ooxml::fixtures::{
    WorkbookFixtureBuilder, ZipPackageBuilder, crc_mismatch_zip_fixture,
    encrypted_entry_zip_fixture, many_entries_zip_fixture, unsupported_compression_zip_fixture,
};
use teburu_ooxml::{NamespaceFlavor, OoxmlError, OoxmlWorkbookKind, PartStore};

fn part(name: &str) -> PartName {
    PartName::new(name).expect("valid part name")
}

#[test]
fn lazy_store_borrows_stored_parts_and_decompresses_deflated_on_demand() {
    let stored_payload = b"stored payload bytes".to_vec();
    let deflated_payload =
        b"deflated payload repeated repeated repeated repeated repeated".to_vec();
    let bytes = ZipPackageBuilder::new()
        .add_stored_entry("stored.txt", stored_payload.clone())
        .add_entry("deflated.txt", deflated_payload.clone())
        .archive_comment("lazy-store-comment")
        .build()
        .expect("archive builds");

    let store = PartStore::from_bytes(&bytes, &Limits::default()).expect("lazy store");
    assert_eq!(store.len(), 2);
    assert_eq!(store.original_archive(), bytes.as_slice());
    assert_eq!(
        store.archive_comment(),
        Some(b"lazy-store-comment".as_slice())
    );
    assert_eq!(
        store.declared_uncompressed_bytes(),
        (stored_payload.len() + deflated_payload.len()) as u64
    );
    assert!(store.entry_by_name("stored.txt").is_some());
    assert!(store.contains(&part("deflated.txt")));

    let stored = store.part_bytes(&part("stored.txt")).expect("stored part");
    assert!(matches!(stored, Cow::Borrowed(_)));
    assert_eq!(stored.as_ref(), stored_payload.as_slice());

    let deflated = store
        .part_bytes(&part("deflated.txt"))
        .expect("deflated part");
    assert!(matches!(deflated, Cow::Owned(_)));
    assert_eq!(deflated.as_ref(), deflated_payload.as_slice());
    assert_eq!(
        store.read_part(&part("deflated.txt")).expect("read part"),
        deflated_payload
    );

    let mut streamed = Vec::new();
    let written = store
        .write_part_streaming(&part("deflated.txt"), &mut streamed)
        .expect("stream part");
    assert_eq!(written, deflated_payload.len() as u64);
    assert_eq!(streamed, deflated_payload);

    let mut stored_streamed = Vec::new();
    assert_eq!(
        store
            .write_part_streaming(&part("stored.txt"), &mut stored_streamed)
            .expect("stream stored"),
        stored_payload.len() as u64
    );
    assert_eq!(stored_streamed, stored_payload);

    let estimate = store.memory_estimate_bytes();
    assert!(estimate >= bytes.len());
    assert_eq!(estimate, store.memory_estimate_bytes());
    assert!(store.metadata_memory_estimate_bytes() > 0);
    assert!(store.metadata_memory_estimate_bytes() < 16 * 1024);

    assert_eq!(
        store.part_bytes(&part("missing.txt")).expect_err("missing"),
        OoxmlError::PartNotFound {
            name: "missing.txt".to_owned()
        }
    );
}

#[test]
fn construction_defers_payload_crc_verification() {
    let bytes = crc_mismatch_zip_fixture().expect("fixture");
    let store = PartStore::from_archive(bytes, &Limits::default()).expect("metadata-only store");
    let entry = store.entry_by_name("xl/data.xml").expect("entry");
    assert_eq!(entry.uncompressed_size(), 5);
    assert_eq!(entry.crc32(), 0);
    assert!(matches!(
        store.part_bytes(&part("xl/data.xml")),
        Err(OoxmlError::CrcMismatch { .. })
    ));
    let mut sink = Vec::new();
    assert!(matches!(
        store.write_part_streaming(&part("xl/data.xml"), &mut sink),
        Err(OoxmlError::CrcMismatch { .. })
    ));
}

#[test]
fn sparse_synthetic_workbook_stays_compact_until_parts_are_requested() {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    let sheet = builder.sheet_mut(0).expect("default sheet");
    sheet
        .set_value("A1", CellValue::number(1.0).expect("finite"))
        .expect("A1");
    sheet
        .set_value("XFD1048576", CellValue::number(2.0).expect("finite"))
        .expect("extreme cell");
    let bytes = builder.build().expect("sparse workbook");

    let store = PartStore::from_bytes(&bytes, &Limits::default()).expect("lazy store");
    let sheet_part = part("xl/worksheets/sheet1.xml");
    let entry = store.entry(&sheet_part).expect("worksheet entry");
    assert!(entry.uncompressed_size() > 0);
    assert_eq!(
        entry.compression_method(),
        teburu_core::CompressionMethod::Deflated
    );
    assert!(
        store.memory_estimate_bytes() < bytes.len() + 32 * 1024,
        "lazy store metadata should stay small: estimate={} archive={}",
        store.memory_estimate_bytes(),
        bytes.len()
    );

    let sheet_bytes = store.part_bytes(&sheet_part).expect("worksheet bytes");
    let sheet_xml = std::str::from_utf8(sheet_bytes.as_ref()).expect("utf8");
    assert!(sheet_xml.contains("XFD1048576"));
    assert!(sheet_xml.contains("dimension"));

    let mut streamed = Vec::new();
    store
        .write_part_streaming(&sheet_part, &mut streamed)
        .expect("stream worksheet");
    assert_eq!(streamed, sheet_bytes.as_ref());

    let tight = Limits::default().with_max_entry_bytes(32);
    assert!(matches!(
        PartStore::from_bytes(&bytes, &tight),
        Err(OoxmlError::PartTooLarge { .. })
    ));
}

#[test]
fn lazy_store_rejects_invalid_archives_and_limits() {
    assert!(matches!(
        PartStore::from_bytes(b"not a zip", &Limits::default()),
        Err(OoxmlError::NotZip)
    ));
    assert!(matches!(
        PartStore::from_bytes(&[], &Limits::default()),
        Err(OoxmlError::NotZip)
    ));

    let unsupported = unsupported_compression_zip_fixture().expect("fixture");
    assert!(matches!(
        PartStore::from_bytes(&unsupported, &Limits::default()),
        Err(OoxmlError::UnsupportedCompression { .. })
    ));

    let encrypted = encrypted_entry_zip_fixture().expect("fixture");
    assert!(matches!(
        PartStore::from_bytes(&encrypted, &Limits::default()),
        Err(OoxmlError::EncryptedEntry { .. })
    ));

    let many = many_entries_zip_fixture(8).expect("fixture");
    let limits = Limits::default().with_max_archive_entries(4);
    assert!(matches!(
        PartStore::from_bytes(&many, &limits),
        Err(OoxmlError::TooManyEntries { .. })
    ));

    let invalid = Limits::default().with_max_entry_bytes(0);
    assert!(matches!(
        PartStore::from_bytes(&many, &invalid),
        Err(OoxmlError::InvalidLimits {
            field: "max_entry_bytes"
        })
    ));
}

#[test]
fn cached_archive_preserves_traits_and_supports_repeated_deflated_reads() {
    fn assert_sync_send<T: Send + Sync>() {}
    assert_sync_send::<PartStore>();

    let payload_a = b"alpha ".repeat(64);
    let payload_b = b"beta ".repeat(64);
    let bytes = ZipPackageBuilder::new()
        .add_entry("xl/a.xml", payload_a.clone())
        .add_entry("xl/b.xml", payload_b.clone())
        .build()
        .expect("archive");

    let store = PartStore::from_bytes(&bytes, &Limits::default()).expect("store");
    let cloned = store.clone();
    assert_eq!(store, cloned);
    assert!(format!("{store:?}").contains("CachedArchive"));

    assert_eq!(store.read_part(&part("xl/a.xml")).expect("a"), payload_a);
    assert_eq!(cloned.read_part(&part("xl/b.xml")).expect("b"), payload_b);
    let mut streamed = Vec::new();
    assert_eq!(
        store
            .write_part_streaming(&part("xl/a.xml"), &mut streamed)
            .expect("stream a"),
        payload_a.len() as u64
    );
    assert_eq!(streamed, payload_a);
}
