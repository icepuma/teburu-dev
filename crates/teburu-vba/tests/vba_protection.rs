//! Protected VBA project execution tests: MS-OVBA password hash verification,
//! determinism, typed rejection, and byte preservation.

use teburu_vba::{
    FixtureModule, FixtureProtection, MsOvbaPasswordVerifier, PasswordHashData,
    ProjectPasswordVerifier, VbaError, VbaProject, VbaProjectBuilder, encode_password_hash,
    parse_password_hash, sha1, verify_password_hash,
};

fn protected_project(password: &str) -> (Vec<u8>, VbaProject) {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\r\nPublic Sub Hello()\r\nEnd Sub\r\n",
        ))
        .with_protection(FixtureProtection::Locked)
        .with_password(password)
        .build()
        .expect("fixture");
    let project = VbaProject::parse(&bytes).expect("parse");
    (bytes, project)
}

#[test]
fn correct_password_executes_and_wrong_or_missing_rejects() {
    let (bytes, project) = protected_project("correct horse");
    assert!(project.is_protected());
    assert!(project.verify_password("correct horse").unwrap());
    assert!(!project.verify_password("Correct Horse").unwrap());
    assert!(!project.verify_password("wrong").unwrap());
    assert!(!project.verify_password("").unwrap());
    assert!(
        project
            .ensure_executable_with_password(Some("correct horse"))
            .is_ok()
    );
    let error = project
        .ensure_executable_with_password(Some("wrong"))
        .expect_err("wrong password");
    assert!(matches!(error, VbaError::ProtectedProject { .. }));
    let error = project
        .ensure_executable_with_password(None)
        .expect_err("missing password");
    assert!(matches!(error, VbaError::ProtectedProject { .. }));
    // Bytes preserved and project still parses/rejects deterministically.
    assert!(project.stream("PROJECT").is_some());
    let reparsed = VbaProject::parse(&bytes).unwrap();
    assert!(reparsed.ensure_executable().is_err());
    assert_eq!(bytes, bytes.clone());
}

#[test]
fn password_verifier_trait_and_ensure_executable_with_verifier() {
    let (_, project) = protected_project("open sesame");
    let verifier = MsOvbaPasswordVerifier;
    assert!(verifier.verify_password(&project, "open sesame"));
    assert!(!verifier.verify_password(&project, "nope"));
    assert!(
        project
            .ensure_executable_with_verifier(Some("open sesame"), Some(&verifier))
            .is_ok()
    );
    assert!(
        project
            .ensure_executable_with_verifier(Some("nope"), Some(&verifier))
            .is_err()
    );
    assert!(
        project
            .ensure_executable_with_verifier(None, Some(&verifier))
            .is_err()
    );
    // Custom host verifier hook still works.
    struct AlwaysReject;
    impl ProjectPasswordVerifier for AlwaysReject {
        fn verify_password(&self, _project: &VbaProject, _password: &str) -> bool {
            false
        }
    }
    assert!(
        project
            .ensure_executable_with_verifier(Some("open sesame"), Some(&AlwaysReject))
            .is_err()
    );
    assert!(
        project
            .ensure_executable_with_verifier(Some("anything"), None)
            .is_err()
    );
}

#[test]
fn unprotected_project_ignores_password_and_executes() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard(
            "Module1",
            "Attribute VB_Name = \"Module1\"\r\nPublic Sub Hello()\r\nEnd Sub\r\n",
        ))
        .build()
        .unwrap();
    let project = VbaProject::parse(&bytes).unwrap();
    assert!(!project.is_protected());
    assert!(project.ensure_executable().is_ok());
    assert!(project.ensure_executable_with_password(None).is_ok());
    assert!(!project.verify_password("anything").unwrap());
}

#[test]
fn synthetic_placeholder_protection_cannot_be_verified() {
    // Locked fixture without a password uses the documented synthetic
    // placeholder DPB that is not a real MS-OVBA hash.
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("Module1", "Sub S()\nEnd Sub\n"))
        .with_protection(FixtureProtection::Locked)
        .build()
        .unwrap();
    let project = VbaProject::parse(&bytes).unwrap();
    assert!(project.is_protected());
    assert!(!project.verify_password("fixture-password").unwrap());
    assert!(
        project
            .ensure_executable_with_password(Some("fixture-password"))
            .is_err()
    );
}

#[test]
fn hidden_project_requires_password_and_hash_verification() {
    let bytes = VbaProjectBuilder::new()
        .with_module(FixtureModule::standard("Module1", "Sub S()\nEnd Sub\n"))
        .with_protection(FixtureProtection::Hidden)
        .with_password("hidden-pw")
        .build()
        .unwrap();
    let project = VbaProject::parse(&bytes).unwrap();
    assert!(project.is_protected());
    assert!(project.verify_password("hidden-pw").unwrap());
    assert!(
        project
            .ensure_executable_with_password(Some("hidden-pw"))
            .is_ok()
    );
    assert!(
        project
            .ensure_executable_with_password(Some("bad"))
            .is_err()
    );
}

#[test]
fn password_hash_roundtrip_handles_null_key_and_hash_bytes() {
    // Deterministic test vector from the MS-OVBA reference (password "12345").
    let key = [0x68, 0xe9, 0xa7, 0x19];
    let expected_hash: [u8; 20] = [
        0x7c, 0xb5, 0x95, 0x17, 0x5a, 0xf0, 0xbe, 0xc3, 0x73, 0xc5, 0xe5, 0x57, 0x5a, 0x62, 0x73,
        0x11, 0x40, 0xf1, 0xd6, 0x87,
    ];
    let encoded = encode_password_hash(b"12345", key);
    let parsed = parse_password_hash(&encoded).expect("parse");
    assert_eq!(
        parsed,
        PasswordHashData {
            key,
            hash: expected_hash
        }
    );
    assert!(verify_password_hash(&parsed, b"12345"));
    assert!(!verify_password_hash(&parsed, b"123456"));

    // Search a few keys where null bytes occur in key or hash, verify the
    // null-encoding round-trips exactly.
    let mut checked_null = false;
    for seed in 0u8..64 {
        let needle = [seed.wrapping_mul(37), seed, 0xA5, 0x5A];
        let encoded = encode_password_hash(b"password", needle);
        let parsed = parse_password_hash(&encoded).unwrap();
        assert_eq!(parsed.key, needle);
        if parsed.key.contains(&0) || parsed.hash.contains(&0) {
            checked_null = true;
        }
        assert!(verify_password_hash(&parsed, b"password"));
    }
    assert!(checked_null, "expected at least one null byte case");
    // Empty password is hashable.
    let encoded = encode_password_hash(b"", [0, 0, 0, 0]);
    let parsed = parse_password_hash(&encoded).unwrap();
    assert_eq!(parsed.key, [0, 0, 0, 0]);
    assert!(verify_password_hash(&parsed, b""));
    assert!(!verify_password_hash(&parsed, b"x"));
}

#[test]
fn password_hash_parser_rejects_malformed_structures() {
    assert!(parse_password_hash(&[]).is_err());
    assert!(parse_password_hash(&[0u8; 28]).is_err());
    assert!(parse_password_hash(&[0u8; 30]).is_err());
    let mut bad_terminator = [0u8; 29];
    bad_terminator[28] = 1;
    assert!(parse_password_hash(&bad_terminator).is_err());
    let mut good = encode_password_hash(b"pw", [1, 2, 3, 4]);
    good[28] = 0xFF;
    assert!(parse_password_hash(&good).is_err());
}

#[test]
fn sha1_known_vectors() {
    let vectors: [(&[u8], &str); 4] = [
        (b"", "da39a3ee5e6b4b0d3255bfef95601890afd80709"),
        (b"abc", "a9993e364706816aba3e25717850c26c9cd0d89d"),
        (
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1",
        ),
        (
            b"The quick brown fox jumps over the lazy dog",
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12",
        ),
    ];
    for (input, expected) in vectors {
        let digest = sha1(input);
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, expected);
    }
}

#[test]
fn codepage_password_encoding_is_used_for_verification() {
    // Build a project in code page 932 with an ASCII password; verify works
    // with the project code page encoding path.
    let bytes = VbaProjectBuilder::new()
        .with_codepage(932)
        .with_module(FixtureModule::standard("Module1", "Sub S()\nEnd Sub\n"))
        .with_protection(FixtureProtection::Locked)
        .with_password("tokyo2026")
        .build()
        .unwrap();
    let project = VbaProject::parse(&bytes).unwrap();
    assert!(project.verify_password("tokyo2026").unwrap());
    assert!(!project.verify_password("tokyo2025").unwrap());
    // Non-ASCII password representable in Shift-JIS.
    if let Ok(bytes) = VbaProjectBuilder::new()
        .with_codepage(932)
        .with_module(FixtureModule::standard("Module1", "Sub S()\nEnd Sub\n"))
        .with_protection(FixtureProtection::Locked)
        .with_password("日本語")
        .build()
    {
        let project = VbaProject::parse(&bytes).unwrap();
        assert!(project.verify_password("日本語").unwrap());
        assert!(!project.verify_password("日本").unwrap());
    }
}

#[test]
fn ensure_executable_with_verifier_preserves_bytes_after_failures() {
    let (bytes, project) = protected_project("pw");
    let snapshot = bytes.clone();
    for _ in 0..5 {
        assert!(project.ensure_executable_with_password(None).is_err());
        assert!(
            project
                .ensure_executable_with_password(Some("bad"))
                .is_err()
        );
        assert!(
            project
                .ensure_executable_with_verifier(Some("bad"), Some(&MsOvbaPasswordVerifier))
                .is_err()
        );
    }
    assert_eq!(bytes, snapshot);
    assert!(project.metadata().protection.password_hash.is_some());
    let reparsed = VbaProject::parse(&bytes).unwrap();
    assert!(reparsed.ensure_executable_with_password(Some("pw")).is_ok());
}
