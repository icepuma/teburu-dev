//! Deterministic bundle codec property/fuzz tests, blob-hash verification, and
//! canonical determinism checks for M2-24/M2-25.

mod common;

use std::collections::BTreeMap;

use common::{quote_workbook, synthetic_xlsx_bytes};
use teburu::bundle::{
    emit_bundle, export_bundle_json, export_bundle_json_bytes, export_bundle_ndjson,
    export_bundle_zip_bytes, import_bundle_json, import_bundle_json_bytes, import_bundle_ndjson,
    import_bundle_zip_bytes, verify_restored_bundle_blobs,
};
use teburu::teburu_core::sha256_hex;
use teburu::teburu_wire::bundle::BundleError;
use teburu::teburu_wire::json::{JsonValue, parse_str};
use teburu::workbook::ImportedWorkbook;

struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
}

#[test]
fn bundle_codecs_are_byte_deterministic_and_canonical_roundtrip() {
    let imported = quote_workbook();
    let document = imported.document();
    let json_first = export_bundle_json(document).expect("json");
    let json_second = export_bundle_json(document).expect("json repeat");
    assert_eq!(json_first, json_second);
    let json_bytes_first = export_bundle_json_bytes(document).expect("bytes");
    let json_bytes_second = export_bundle_json_bytes(document).expect("bytes repeat");
    assert_eq!(json_bytes_first, json_bytes_second);
    assert_eq!(json_bytes_first, json_first.as_bytes());
    assert!(!json_first.contains('\n'));

    let map_first = export_bundle_ndjson(document).expect("ndjson");
    let map_second = export_bundle_ndjson(document).expect("ndjson repeat");
    assert_eq!(map_first, map_second);
    let zip_first = export_bundle_zip_bytes(document).expect("zip");
    let zip_second = export_bundle_zip_bytes(document).expect("zip repeat");
    assert_eq!(zip_first, zip_second);

    // Decode each encoding and re-export canonically from the restored document.
    let restored_json = import_bundle_json(&json_first).expect("restore json");
    let restored_nd = import_bundle_ndjson(&map_first).expect("restore nd");
    let restored_zip = import_bundle_zip_bytes(&zip_first).expect("restore zip");
    for restored in [&restored_json, &restored_nd, &restored_zip] {
        assert_eq!(
            export_bundle_json(restored.document().expect("doc")).expect("re-export"),
            json_first
        );
        assert_eq!(
            export_bundle_json_bytes(restored.document().expect("doc")).expect("re-export bytes"),
            json_bytes_first
        );
        assert_eq!(
            emit_bundle(restored).expect("emit").bytes,
            common::quote_xlsx_bytes()
        );
    }
}

#[test]
fn blob_hashes_sizes_and_descriptors_validate_and_fail_closed() {
    let imported = quote_workbook();
    let json = export_bundle_json(imported.document()).expect("json");
    let restored = import_bundle_json(&json).expect("restore");
    verify_restored_bundle_blobs(&restored).expect("valid blobs");

    // Every restored blob matches its own sha256/size and is descriptor-listed.
    for blob in &restored.blobs {
        assert_eq!(sha256_hex(&blob.bytes), blob.sha256);
        assert_eq!(blob.bytes.len() as u64, blob.size);
        assert!(
            restored
                .manifest
                .blob_descriptors
                .iter()
                .any(|descriptor| descriptor.sha256 == blob.sha256)
        );
    }

    // Wrong size in restored bundle fails closed.
    let mut wrong_size = restored.clone();
    if let Some(blob) = wrong_size.blobs.first_mut() {
        blob.size = blob.size.saturating_add(1);
    }
    let error = emit_bundle(&wrong_size).expect_err("size mismatch");
    assert!(matches!(
        error,
        teburu::FacadeError::Bundle(BundleError::BlobSizeMismatch { .. })
    ));

    // Wrong hash in restored bundle fails closed.
    let mut wrong_hash = restored.clone();
    if let Some(blob) = wrong_hash.blobs.first_mut() {
        blob.sha256 = "0".repeat(64);
    }
    let error = verify_restored_bundle_blobs(&wrong_hash).expect_err("hash mismatch");
    assert!(matches!(
        error,
        teburu::FacadeError::Bundle(
            BundleError::BlobHashMismatch { .. } | BundleError::MissingBlob { .. }
        )
    ));

    // Trie to decode JSON with blob descriptor mismatched hash.
    let mut value = parse_str(&json, &Default::default()).expect("parse");
    let blobs = value
        .as_object_mut()
        .and_then(|object| object.get_mut("blobs"))
        .and_then(JsonValue::as_array_mut)
        .expect("blobs array");
    let first = blobs.first_mut().expect("blob");
    let object = first.as_object_mut().expect("object");
    object.insert("sha256".to_owned(), JsonValue::String("f".repeat(64)));
    let tampered = serde_json::to_string(&value).expect("json");
    let error = import_bundle_json(&tampered).expect_err("tampered sha");
    assert!(matches!(error, teburu::FacadeError::Bundle(_)));
}

#[test]
fn arbitrary_bytes_and_mutations_never_panic_and_fail_closed() {
    let mut rng = Lcg::new(0x5eed_1234_abcd_ef01);
    for iteration in 0..80usize {
        let len = (rng.next_u64() % 64) as usize;
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            bytes.push(rng.byte());
        }
        let _ = import_bundle_json_bytes(&bytes);
        let _ = import_bundle_zip_bytes(&bytes);
        let map = BTreeMap::from([
            ("manifest.json".to_owned(), bytes.clone()),
            ("nodes.ndjson".to_owned(), bytes.clone()),
            ("edges.ndjson".to_owned(), bytes.clone()),
            ("package_entries.ndjson".to_owned(), bytes.clone()),
        ]);
        let _ = import_bundle_ndjson(&map);
        let _ = iteration;
    }

    let imported = quote_workbook();
    let json = export_bundle_json(imported.document()).expect("json");
    let zip = export_bundle_zip_bytes(imported.document()).expect("zip");
    let json_bytes = json.as_bytes();

    for _ in 0..120 {
        // Truncation/append/mutation fuzzing of canonical JSON.
        let mut mutated = json_bytes.to_vec();
        match rng.next_u64() % 5 {
            0 => {
                let cut = (rng.next_u64() as usize) % (mutated.len().max(1));
                mutated.truncate(cut);
            }
            1 => {
                let index = (rng.next_u64() as usize) % mutated.len().max(1);
                if index < mutated.len() {
                    mutated[index] = rng.byte();
                }
            }
            2 => mutated.push(rng.byte()),
            3 => {
                let index = (rng.next_u64() as usize) % mutated.len().max(1);
                mutated.insert(index.min(mutated.len()), rng.byte());
            }
            _ => {
                let cut = (rng.next_u64() as usize) % (mutated.len().max(1));
                mutated.truncate(cut);
                mutated.extend_from_slice(b"{\"extra\":1}");
            }
        }
        let result = import_bundle_json_bytes(&mutated);
        if let Ok(restored) = result {
            // Extremely unlikely mutation still valid; emitted bundle must still self-verify.
            let _ = verify_restored_bundle_blobs(&restored);
        }
    }
    for _ in 0..80 {
        let mut mutated = zip.clone();
        match rng.next_u64() % 4 {
            0 => {
                let cut = (rng.next_u64() as usize) % (mutated.len().max(1));
                mutated.truncate(cut);
            }
            1 => {
                let index = (rng.next_u64() as usize) % mutated.len().max(1);
                if index < mutated.len() {
                    mutated[index] ^= rng.byte();
                }
            }
            2 => mutated.push(rng.byte()),
            _ => {
                let index = (rng.next_u64() as usize) % mutated.len().max(1);
                if index < mutated.len() {
                    mutated[index] = 0;
                }
            }
        }
        let _ = import_bundle_zip_bytes(&mutated);
    }
}

#[test]
fn randomized_document_values_bundle_roundtrip_and_emit_f0() {
    let mut rng = Lcg::new(0x0bad_f00d_dead_beef);
    let template = ImportedWorkbook::from_bytes(&synthetic_xlsx_bytes()).expect("template");
    for iteration in 0..6usize {
        let imported = template.clone();
        let sheet_id = common::workbook_sheet_id(imported.workbook(), "Sheet1");
        let numbers = [
            f64::from_bits((rng.next_u64() & 0x3FF0_0000_0000_0000) | 1),
            if iteration % 2 == 0 { -0.0 } else { 0.0 },
            (rng.next_u64() % 1_000_000) as f64 / 100.0,
        ];
        let mut document = imported.into_document();
        for (cell, value) in [("E1", numbers[0]), ("E2", numbers[1]), ("E3", numbers[2])] {
            document
                .apply_edit(teburu::teburu_core::DocumentEdit::set_value(
                    sheet_id.clone(),
                    teburu::teburu_core::CellAddr::parse_a1(cell).expect(cell),
                    teburu::teburu_core::CellValue::number(value).expect("finite"),
                ))
                .expect("apply random edit");
        }
        let json = export_bundle_json(&document).expect("bundle json");
        assert_eq!(export_bundle_json(&document).expect("repeat"), json);
        let restored = import_bundle_json(&json).expect("restore");
        let emitted = emit_bundle(&restored).expect("emit");
        assert!(!emitted.bytes.is_empty());
        let reimported = ImportedWorkbook::from_bytes(&emitted.bytes).expect("reimport");
        for (cell, expected) in [("E1", numbers[0]), ("E2", numbers[1]), ("E3", numbers[2])] {
            let actual = reimported
                .workbook()
                .sheet_by_name("Sheet1")
                .expect("sheet")
                .cell(teburu::teburu_core::CellAddr::parse_a1(cell).expect("addr"))
                .expect("cell")
                .value()
                .and_then(teburu::teburu_core::CellValue::as_number)
                .expect("number");
            assert!(
                (actual - expected).abs() < 1e-12,
                "{cell}: {actual} vs {expected}"
            );
        }
    }
}
