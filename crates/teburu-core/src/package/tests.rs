use super::{
    CONTENT_TYPES_PART_NAME, CompressionMethod, Package, PackageError, PackagePart, PartName,
    PartNameError, PartRole, ROOT_RELATIONSHIPS_PART_NAME, VBA_PROJECT_PART_NAME, ZipEntryMetadata,
};

fn name(value: &str) -> PartName {
    PartName::new(value).expect("valid part name")
}

fn part(path: &str, payload: &[u8]) -> PackagePart {
    PackagePart::new(name(path), payload.to_vec())
}

#[test]
fn part_name_normalizes_leading_slash_and_round_trips() {
    let plain = PartName::new("xl/workbook.xml").expect("plain");
    let slashed = PartName::new("/xl/workbook.xml").expect("slashed");
    assert_eq!(plain, slashed);
    assert_eq!(plain.as_str(), "xl/workbook.xml");
    assert_eq!(plain.opc_name(), "/xl/workbook.xml");
    assert_eq!(plain.to_string(), "xl/workbook.xml");
    assert_eq!(plain.as_ref(), "xl/workbook.xml");
    assert_eq!(
        "xl/workbook.xml".parse::<PartName>().expect("fromstr"),
        plain
    );
    assert_eq!(
        PartName::try_from("/xl/workbook.xml").expect("tryfrom"),
        plain
    );
    assert_eq!(
        PartName::try_from(String::from("xl/workbook.xml")).expect("tryfrom string"),
        plain
    );
    assert_eq!(plain.clone().into_string(), "xl/workbook.xml");
    assert!(PartName::new("[Content_Types].xml").is_ok());
    assert!(PartName::new("_rels/.rels").is_ok());
    assert!(PartName::new("xl/worksheets/sheet1.xml").is_ok());
}

#[test]
fn part_name_rejects_empty_traversal_and_absolute_paths() {
    assert_eq!(PartName::new(""), Err(PartNameError::Empty));
    assert_eq!(PartName::new("/"), Err(PartNameError::Empty));
    assert_eq!(
        PartName::new("//xl/workbook.xml"),
        Err(PartNameError::MultipleLeadingSlashes)
    );
    assert_eq!(
        PartName::new("xl/workbook.xml/"),
        Err(PartNameError::TrailingSlash)
    );
    assert_eq!(
        PartName::new("xl//workbook.xml"),
        Err(PartNameError::EmptySegment)
    );
    assert_eq!(
        PartName::new("../escape.xml"),
        Err(PartNameError::Traversal)
    );
    assert_eq!(
        PartName::new("xl/./workbook.xml"),
        Err(PartNameError::Traversal)
    );
    assert_eq!(
        PartName::new("xl/%2e%2e/workbook.xml"),
        Err(PartNameError::Traversal)
    );
    assert_eq!(
        PartName::new("xl/%2e%2e%2fsecret.xml"),
        Err(PartNameError::Traversal)
    );
    assert_eq!(
        PartName::new("xl/..%5csecret.xml"),
        Err(PartNameError::Traversal)
    );
    assert_eq!(
        PartName::new("xl\\workbook.xml"),
        Err(PartNameError::Backslash)
    );
    assert_eq!(
        PartName::new("C:/temp/workbook.xml"),
        Err(PartNameError::Colon)
    );
    assert_eq!(
        PartName::new("file:///tmp/workbook.xml"),
        Err(PartNameError::Colon)
    );
    assert_eq!(
        PartName::new("\\\\server\\share\\book.xml"),
        Err(PartNameError::Backslash)
    );
    assert!(matches!(
        PartName::new("xl/worksheets/bad name.xml"),
        Err(PartNameError::ForbiddenCharacter(' '))
    ));
    assert!(matches!(
        PartName::new("xl/workbook.xml?query"),
        Err(PartNameError::ForbiddenCharacter('?'))
    ));
    assert!(matches!(
        PartName::new("xl/workbook.xml#frag"),
        Err(PartNameError::ForbiddenCharacter('#'))
    ));
    assert!(matches!(
        PartName::new("xl/\0bad"),
        Err(PartNameError::ForbiddenCharacter('\0'))
    ));
    assert!(!PartNameError::Traversal.to_string().is_empty());
    assert!(!PartNameError::Colon.to_string().is_empty());
}

#[test]
fn compression_method_round_trips_codes() {
    assert_eq!(CompressionMethod::from_u16(0), CompressionMethod::Stored);
    assert_eq!(CompressionMethod::from_u16(8), CompressionMethod::Deflated);
    assert_eq!(
        CompressionMethod::from_u16(99),
        CompressionMethod::Other(99)
    );
    assert_eq!(CompressionMethod::Stored.to_u16(), 0);
    assert_eq!(CompressionMethod::Deflated.to_u16(), 8);
    assert_eq!(CompressionMethod::Other(99).to_u16(), 99);
    assert_eq!(CompressionMethod::default(), CompressionMethod::Stored);
    assert!(CompressionMethod::Stored.is_stored());
    assert!(CompressionMethod::Deflated.is_deflated());
    assert!(!CompressionMethod::Other(12).is_deflated());
}

#[test]
fn zip_metadata_has_defaults_and_preserves_optional_bytes() {
    let metadata = ZipEntryMetadata::default();
    assert_eq!(metadata.crc32, 0);
    assert_eq!(metadata.compression_method, CompressionMethod::Stored);
    assert_eq!(metadata.comment, None);
    assert_eq!(metadata.extra, None);
    let custom = ZipEntryMetadata {
        crc32: 0xdead_beef,
        compressed_size: 10,
        uncompressed_size: 42,
        compression_method: CompressionMethod::Deflated,
        dos_time: 0x6c20,
        dos_date: 0x5a21,
        flags: 0x0800,
        comment: Some(b"note".to_vec()),
        extra: Some(vec![1, 2, 3]),
    };
    let mut part = part("xl/workbook.xml", b"<workbook/>").with_metadata(custom.clone());
    assert_eq!(part.metadata(), &custom);
    assert!(part.metadata().comment.as_deref() == Some(b"note".as_slice()));
    assert!(!part.set_metadata(custom));
}

#[test]
fn package_preserves_part_order_and_lookup() {
    let parts = vec![
        part("xl/workbook.xml", b"workbook"),
        part("xl/worksheets/sheet1.xml", b"sheet"),
        part("[Content_Types].xml", b"types"),
    ];
    let package = Package::from_parts(parts, Some(b"PK-archive".to_vec())).expect("package");
    let names: Vec<&str> = package.parts().iter().map(|p| p.name().as_str()).collect();
    assert_eq!(
        names,
        [
            "xl/workbook.xml",
            "xl/worksheets/sheet1.xml",
            "[Content_Types].xml"
        ]
    );
    assert_eq!(package.len(), 3);
    assert!(!package.is_empty());
    assert_eq!(
        package
            .part(&name("xl/workbook.xml"))
            .expect("part")
            .payload(),
        b"workbook"
    );
    assert_eq!(
        package
            .part_by_name("/xl/worksheets/sheet1.xml")
            .expect("part")
            .payload(),
        b"sheet"
    );
    assert!(package.part_by_name("../bad").is_none());
    assert!(package.part_by_name("missing.xml").is_none());
    assert!(package.contains(&name("xl/workbook.xml")));
    assert!(package.contains_name("/xl/workbook.xml"));
    assert!(!package.contains_name(""));
    assert_eq!(package.part_index(&name("[Content_Types].xml")), Some(2));
    assert_eq!(package.part_index(&name("missing")), None);
}

#[test]
fn from_parts_rejects_duplicates_and_case_conflicts() {
    let duplicate =
        Package::from_parts(vec![part("xl/a.xml", b"1"), part("/xl/a.xml", b"2")], None);
    assert_eq!(
        duplicate,
        Err(PackageError::DuplicatePart {
            name: name("xl/a.xml")
        })
    );
    let conflict = Package::from_parts(vec![part("xl/A.xml", b"1"), part("xl/a.xml", b"2")], None);
    assert_eq!(
        conflict,
        Err(PackageError::CaseConflict {
            existing: name("xl/A.xml"),
            incoming: name("xl/a.xml")
        })
    );
    assert!(
        !PackageError::PartNotFound { name: name("x") }
            .to_string()
            .is_empty()
    );
}

#[test]
fn insert_part_marks_dirty_and_rejects_conflicts() {
    let mut package = Package::new();
    assert!(!package.is_dirty());
    assert!(!package.is_pristine());
    package
        .insert_part(part("xl/workbook.xml", b"wb"))
        .expect("insert");
    assert!(package.is_dirty());
    assert!(
        package
            .part(&name("xl/workbook.xml"))
            .expect("part")
            .is_dirty()
    );
    assert_eq!(
        package.insert_part(part("xl/workbook.xml", b"other")),
        Err(PackageError::DuplicatePart {
            name: name("xl/workbook.xml")
        })
    );
    assert_eq!(
        package.insert_part(part("xl/Workbook.xml", b"case")),
        Err(PackageError::CaseConflict {
            existing: name("xl/workbook.xml"),
            incoming: name("xl/Workbook.xml")
        })
    );
    assert_eq!(package.len(), 1);
}

#[test]
fn replace_part_is_noop_on_identical_content_and_dirty_otherwise() {
    let original = Package::from_parts(
        vec![
            part("xl/workbook.xml", b"old"),
            part("xl/styles.xml", b"styles"),
        ],
        Some(b"archive".to_vec()),
    )
    .expect("package");
    let mut package = original.clone();
    assert!(package.is_pristine());
    let same = part("xl/workbook.xml", b"old");
    assert_eq!(package.replace_part(same).expect("replace"), None);
    assert!(package.is_pristine());
    assert!(package.parts().iter().all(|p| !p.is_dirty()));

    let replacement = part("xl/workbook.xml", b"new");
    let previous = package
        .replace_part(replacement)
        .expect("replace")
        .expect("previous");
    assert_eq!(previous.payload(), b"old");
    assert_eq!(
        package
            .part(&name("xl/workbook.xml"))
            .expect("part")
            .payload(),
        b"new"
    );
    assert!(package.parts()[0].is_dirty());
    assert!(!package.parts()[1].is_dirty());
    assert!(package.is_dirty());
    assert!(!package.is_pristine());
    // Original part order is preserved after replacement.
    let names: Vec<&str> = package.parts().iter().map(|p| p.name().as_str()).collect();
    assert_eq!(names, ["xl/workbook.xml", "xl/styles.xml"]);
    assert_eq!(
        package.replace_part(part("xl/missing.xml", b"x")),
        Err(PackageError::PartNotFound {
            name: name("xl/missing.xml")
        })
    );
}

#[test]
fn remove_part_marks_dirty_and_tracks_removed_names() {
    let mut package = Package::from_parts(
        vec![
            part("a.xml", b"a"),
            part("b.xml", b"b"),
            part("c.xml", b"c"),
        ],
        Some(b"archive".to_vec()),
    )
    .expect("package");
    let removed = package.remove_part(&name("b.xml")).expect("removed");
    assert_eq!(removed.payload(), b"b");
    assert_eq!(package.removed_parts(), &[name("b.xml")]);
    assert!(package.is_dirty());
    assert!(!package.is_pristine());
    let names: Vec<&str> = package.parts().iter().map(|p| p.name().as_str()).collect();
    assert_eq!(names, ["a.xml", "c.xml"]);
    assert_eq!(package.part(&name("c.xml")).expect("c").payload(), b"c");
    assert_eq!(package.part_index(&name("c.xml")), Some(1));
    assert!(package.remove_part(&name("b.xml")).is_none());
    let removed_by_name = package.remove_part_by_name("/c.xml").expect("removed c");
    assert_eq!(removed_by_name.payload(), b"c");
    assert!(package.remove_part_by_name("bad/../name").is_none());
    assert_eq!(package.removed_parts().len(), 2);
}

#[test]
fn original_archive_accessor_and_with_original_archive() {
    let package = Package::from_parts(vec![part("a.xml", b"a")], None).expect("package");
    assert_eq!(package.original_archive(), None);
    assert!(!package.has_original_archive());
    assert!(!package.is_pristine());
    let package = package.with_original_archive(b"bytes".to_vec());
    assert_eq!(package.original_archive(), Some(b"bytes".as_slice()));
    assert!(package.has_original_archive());
    assert!(package.is_pristine());
    assert!(!package.is_dirty());
}

#[test]
fn replay_cache_is_independent_of_clones_and_mutations() {
    let path = name("xl/worksheets/sheet1.xml");
    let part =
        PackagePart::new(path.clone(), b"abc".to_vec()).with_payload_replay(|| b"abc".to_vec());
    let mut package = Package::from_parts(vec![part], None).expect("package");
    let original = package.clone();
    package.release_part_payload(&path);
    assert_eq!(package, original);
    let part = package.part(&path).expect("part");
    assert_eq!(part.payload_len(), 3);
    assert!(!part.is_payload_resident());
    let mut edited = part.clone();
    edited.payload_mut().push(b'd');
    assert_eq!(edited.payload_len(), 4);
    package.replace_part(edited).expect("replace");
    package.release_part_payload(&path);
    assert_eq!(package.part(&path).expect("changed").payload(), b"abcd");
    assert_eq!(original.part(&path).expect("unchanged").payload(), b"abc");
}

#[test]
fn part_mutation_helpers_mark_dirty_only_on_change() {
    let mut part = PackagePart::new(name("xl/sheet.xml"), b"abc".to_vec())
        .with_content_type("application/xml")
        .with_role(PartRole::Worksheet);
    assert!(!part.is_dirty());
    assert!(!part.set_payload(b"abc".to_vec()));
    assert!(!part.is_dirty());
    assert!(!part.set_content_type(Some("application/xml".to_owned())));
    assert!(!part.set_role(Some(PartRole::Worksheet)));
    assert!(!part.is_dirty());

    assert!(part.set_payload(b"xyz".to_vec()));
    assert!(part.is_dirty());
    assert_eq!(part.payload(), b"xyz");
    assert_eq!(part.payload_len(), 3);

    let mut clean = PackagePart::new(name("xl/other.xml"), Vec::new());
    clean.payload_mut().extend_from_slice(b"data");
    assert!(clean.is_dirty());
    clean.set_content_type(Some("text/xml".to_owned()));
    assert_eq!(clean.content_type(), Some("text/xml"));
    clean.set_role(Some(PartRole::Other("custom".to_owned())));
    assert_eq!(clean.role().expect("role").as_str(), "custom");
    assert_eq!(clean.role().expect("role").to_string(), "custom");
    clean.set_role(None);
    assert_eq!(clean.role(), None);
    clean.set_content_type(None);
    clean.mark_dirty();
}

#[test]
fn vba_project_and_content_type_relationship_helpers() {
    let metadata = ZipEntryMetadata {
        compression_method: CompressionMethod::Deflated,
        crc32: 7,
        ..ZipEntryMetadata::default()
    };
    let parts = vec![
        part(CONTENT_TYPES_PART_NAME, b"<Types/>")
            .with_role(PartRole::ContentTypes)
            .with_content_type("application/xml"),
        part(ROOT_RELATIONSHIPS_PART_NAME, b"<Relationships/>").with_role(PartRole::Relationships),
        part("xl/workbook.xml", b"<workbook/>").with_role(PartRole::Workbook),
        PackagePart::new(name(VBA_PROJECT_PART_NAME), b"OLE-PROJECT".to_vec())
            .with_metadata(metadata)
            .with_role(PartRole::VbaProject),
    ];
    let package = Package::from_parts(parts, Some(b"zip".to_vec())).expect("package");
    assert_eq!(package.content_types_bytes(), Some(b"<Types/>".as_slice()));
    assert_eq!(
        package.root_relationships_bytes(),
        Some(b"<Relationships/>".as_slice())
    );
    assert_eq!(
        package.content_type_for(&name(CONTENT_TYPES_PART_NAME)),
        Some("application/xml")
    );
    assert_eq!(package.content_type_for(&name("xl/workbook.xml")), None);
    assert_eq!(package.vba_project_bytes(), Some(b"OLE-PROJECT".as_slice()));
    assert_eq!(
        package.vba_project_part().expect("vba").name().as_str(),
        VBA_PROJECT_PART_NAME
    );
    let no_vba = Package::from_parts(vec![part("xl/workbook.xml", b"x")], None).expect("pkg");
    assert_eq!(no_vba.vba_project_bytes(), None);
    assert_eq!(no_vba.content_types_bytes(), None);
    assert_eq!(no_vba.root_relationships_bytes(), None);
    assert_eq!(PartRole::Styles.as_str(), "styles");
    assert_eq!(PartRole::SharedStrings.to_string(), "shared_strings");
}

#[test]
fn vba_lookup_matches_by_canonical_name_case_insensitively() {
    let package =
        Package::from_parts(vec![part("xl/VBAPROJECT.BIN", b"macro")], None).expect("package");
    assert_eq!(package.vba_project_bytes(), Some(b"macro".as_slice()));
}

#[test]
fn dirty_parts_iterator_is_deterministic() {
    let mut package = Package::from_parts(
        vec![part("a", b"a"), part("b", b"b"), part("c", b"c")],
        Some(b"z".to_vec()),
    )
    .expect("pkg");
    package.replace_part(part("c", b"cc")).expect("replace c");
    package.replace_part(part("a", b"aa")).expect("replace a");
    let dirty: Vec<&str> = package.dirty_parts().map(|p| p.name().as_str()).collect();
    assert_eq!(dirty, ["a", "c"]);
    assert_eq!(
        package.remove_part(&name("a")).expect("removed").payload(),
        b"aa"
    );
    let dirty: Vec<&str> = package.dirty_parts().map(|p| p.name().as_str()).collect();
    assert_eq!(dirty, ["c"]);
    assert!(package.is_dirty());
}

#[test]
fn package_default_is_empty_clean_and_not_pristine() {
    let package = Package::default();
    assert_eq!(package, Package::new());
    assert!(package.is_empty());
    assert_eq!(package.len(), 0);
    assert!(!package.is_dirty());
    assert!(!package.is_pristine());
    assert_eq!(package.original_archive(), None);
    assert_eq!(package.removed_parts(), &[]);
}

#[test]
fn replace_part_replaces_exact_name_and_insert_rejects_case_conflict() {
    let mut package =
        Package::from_parts(vec![part("xl/A.xml", b"a"), part("xl/b.xml", b"b")], None)
            .expect("pkg");
    let incoming = PackagePart::new(name("xl/b.xml"), b"new".to_vec());
    assert_eq!(
        package.replace_part(incoming),
        Ok(Some(part("xl/b.xml", b"b")))
    );
    assert_eq!(
        package.part(&name("xl/b.xml")).expect("b").payload(),
        b"new"
    );
    assert_eq!(
        package.insert_part(PackagePart::new(name("xl/B.xml"), b"x".to_vec())),
        Err(PackageError::CaseConflict {
            existing: name("xl/b.xml"),
            incoming: name("xl/B.xml")
        })
    );
}

#[test]
fn replayed_payload_is_lazy_and_edits_do_not_mutate_a_clone() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = reads.clone();
    let mut entry = PackagePart::from_payload_replay(name("xl/test.xml"), 3, move || {
        counter.fetch_add(1, Ordering::Relaxed);
        b"abc".to_vec()
    });
    assert_eq!(entry.payload_len(), 3);
    assert!(!entry.is_payload_resident());
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    assert_eq!(entry.payload(), b"abc");
    assert!(entry.is_payload_resident());
    let original = entry.clone();
    entry.payload_mut().push(b'd');
    assert_eq!(entry.payload(), b"abcd");
    assert_eq!(original.payload(), b"abc");
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert!(entry.is_dirty());
    assert!(!original.is_dirty());
}

#[test]
fn folded_index_tracks_case_conflicts_and_removals() {
    let mut pkg = Package::from_parts(vec![part("xl/Alpha.xml", b"1")], None).expect("package");
    assert_eq!(
        pkg.insert_part(part("xl/alpha.xml", b"2")),
        Err(PackageError::CaseConflict {
            existing: name("xl/Alpha.xml"),
            incoming: name("xl/alpha.xml"),
        })
    );
    assert_eq!(
        pkg.insert_part(part("xl/Alpha.xml", b"2")),
        Err(PackageError::DuplicatePart {
            name: name("xl/Alpha.xml"),
        })
    );
    pkg.insert_part(part("xl/Beta.xml", b"3")).expect("beta");
    assert!(pkg.remove_part(&name("xl/Alpha.xml")).is_some());
    // After removal, lowercase Alpha is allowed and Beta remains indexed.
    assert_eq!(
        pkg.insert_part(part("xl/beta.xml", b"4")),
        Err(PackageError::CaseConflict {
            existing: name("xl/Beta.xml"),
            incoming: name("xl/beta.xml"),
        })
    );
    pkg.insert_part(part("xl/alpha.xml", b"5"))
        .expect("reinsert folded");
    assert_eq!(
        pkg.replace_part(part("xl/alpha.xml", b"6"))
            .expect("replace")
            .map(|p| p.payload().to_vec()),
        Some(b"5".to_vec())
    );
}
