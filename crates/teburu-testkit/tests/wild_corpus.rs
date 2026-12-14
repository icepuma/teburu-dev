//! Integration tests for the wild-corpus manifest model, loader, and verifier.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use teburu_core::sha256_hex;
use teburu_testkit::{
    WILD_MANIFEST_SCHEMA, WildCategory, WildCorpus, WildCorpusError, WildFetchPolicy, WildManifest,
    WildRedistributionPolicy, automatic_macro_execution_allowed, demo_set_1_root, load_demo_set_1,
};
use teburu_wire::json::{JsonLimits, JsonValue, parse_str, to_canonical_string};

const ONE_BYTES: &[u8] = b"hello";
const ONE_SHA256: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
const SAMPLE_COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path =
            std::env::temp_dir().join(format!("teburu-testkit-wild-{label}-{pid}-{id}-{nanos}"));
        fs::create_dir_all(&path).expect("create unique temp corpus root");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.path.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        fs::write(path, bytes).expect("write fixture file");
    }

    fn remove(&self, relative: &str) {
        fs::remove_file(self.path.join(relative)).expect("remove fixture file");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn source_entry(repo: &str, commit: &str, license: &str, license_files: &str) -> String {
    format!(
        r#"{{"repo": "{repo}", "commit": "{commit}", "license": "{license}", "license_files": {license_files}}}"#
    )
}

fn valid_sources() -> String {
    format!(
        r#"{{"upstream": {}}}"#,
        source_entry(
            "https://example.com/upstream",
            SAMPLE_COMMIT,
            "MIT",
            r#"["upstream-LICENSE.txt"]"#
        )
    )
}

fn file_entry(
    id: &str,
    source: &str,
    category: &str,
    local_path: &str,
    bytes: u64,
    sha256: &str,
) -> String {
    format!(
        r#"{{
  "id": "{id}",
  "source": "{source}",
  "category": "{category}",
  "local_path": "{local_path}",
  "repo_path": "tests/{local_path}",
  "url": "https://example.com/{local_path}",
  "bytes": {bytes},
  "sha256": "{sha256}",
  "license": "MIT",
  "commit": "{SAMPLE_COMMIT}",
  "features": ["test"],
  "inspection": {{
    "container": "zip",
    "zip_entries": 2,
    "zip_uncompressed_bytes": {bytes},
    "suspicious_names": [],
    "has_vba_project": false
  }}
}}"#
    )
}

fn default_file_entry() -> String {
    file_entry(
        "test-001",
        "upstream",
        "demo",
        "upstream/one.xlsx",
        ONE_BYTES.len() as u64,
        ONE_SHA256,
    )
}

fn summary_entry(
    file_count: usize,
    total_bytes: u64,
    by_source: &str,
    by_category: &str,
) -> String {
    format!(
        r#"{{"file_count": {file_count}, "total_bytes": {total_bytes}, "by_source": {by_source}, "by_category": {by_category}}}"#
    )
}

fn manifest_with(sources: &str, files: &str, summary: &str, top_extra: &str) -> String {
    format!(
        r#"{{
  "schema": "{WILD_MANIFEST_SCHEMA}",
  "dataset": "test-set",
  "created": "2026-12-14",
  "description": "Unit-test wild corpus",
  "usage_policy": ["Own validators first; never auto-run macros."],
  "sources": {sources},
  "excluded_sources": [{{"name": "excluded", "reason": "license review"}}],
  "files": [{files}],
  "summary": {summary}{top_extra}
}}"#
    )
}

fn default_manifest() -> String {
    manifest_with(
        &valid_sources(),
        &default_file_entry(),
        &summary_entry(
            1,
            ONE_BYTES.len() as u64,
            r#"{"upstream": 1}"#,
            r#"{"demo": 1}"#,
        ),
        "",
    )
}

fn write_corpus(label: &str, manifest: &str) -> TempDir {
    let temp = TempDir::new(label);
    temp.write("manifest.json", manifest.as_bytes());
    temp.write("README.md", b"# Test corpus\n");
    temp.write("LICENSES/upstream-LICENSE.txt", b"MIT License\n");
    temp.write("LICENSES/extra-notice.txt", b"Extra notice\n");
    temp.write("upstream/one.xlsx", ONE_BYTES);
    temp
}

fn write_valid_corpus(label: &str) -> TempDir {
    write_corpus(label, &default_manifest())
}

#[test]
fn demo_set_1_loads_and_verifies_all_pinned_files_and_licenses() {
    let root = demo_set_1_root();
    assert!(root.is_dir(), "demo-set-1 root must exist at {root:?}");
    assert!(root.ends_with(Path::new("fixtures/wild/demo-set-1")));

    let corpus = WildCorpus::load(&root).expect("load demo-set-1 manifest");
    assert_eq!(corpus.schema, WILD_MANIFEST_SCHEMA);
    assert_eq!(corpus.dataset, "demo-set-1");
    assert_eq!(corpus.files().len(), 93);
    assert_eq!(corpus.summary.file_count, 93);
    assert_eq!(corpus.summary.total_bytes, 2_076_373);
    assert_eq!(corpus.sources.len(), 9);
    assert_eq!(corpus.excluded_sources.len(), 4);

    assert_eq!(
        corpus.summary.by_category.get(&WildCategory::Demo),
        Some(&63)
    );
    assert_eq!(
        corpus.summary.by_category.get(&WildCategory::Vba),
        Some(&14)
    );
    assert_eq!(
        corpus.summary.by_category.get(&WildCategory::Adversarial),
        Some(&15)
    );
    assert_eq!(corpus.summary.by_category.get(&WildCategory::Raw), Some(&1));
    assert_eq!(corpus.summary.by_category.values().sum::<usize>(), 93);

    let report = corpus.verify().expect("verify demo-set-1 bytes and hashes");
    assert_eq!(report.dataset, "demo-set-1");
    assert_eq!(report.file_count, 93);
    assert_eq!(report.total_bytes, 2_076_373);
    assert_eq!(report.source_count, 9);
    assert_eq!(report.license_file_count, 12);
    assert_eq!(report.by_source, corpus.summary.by_source);
    assert_eq!(report.by_category, corpus.summary.by_category);
    assert_eq!(report.category_count(WildCategory::Demo), 63);
    assert_eq!(report.category_count(WildCategory::Vba), 14);
    assert_eq!(report.category_count(WildCategory::Adversarial), 15);
    assert_eq!(report.category_count(WildCategory::Raw), 1);
    assert_eq!(report.verified_files.len(), 93);
    assert_eq!(report.verified_files[0], "ds1-001");
    assert_eq!(report.verified_files[92], "ds1-093");

    let mut seen_ids = std::collections::BTreeSet::new();
    for file in corpus.files() {
        assert!(seen_ids.insert(file.id.clone()), "duplicate id {}", file.id);
        assert_eq!(corpus.file(&file.id), Some(file));
        assert_eq!(file.sha256.len(), 64);
        assert!(
            file.sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        let path = root.join(&file.local_path);
        let data = fs::read(&path).expect("read fixture bytes");
        assert_eq!(data.len() as u64, file.bytes, "{}", file.id);
        assert_eq!(sha256_hex(&data), file.sha256, "{}", file.id);
        assert!(corpus.sources.contains_key(&file.source));
    }

    for (source_id, source) in &corpus.sources {
        assert!(!source.commit.is_empty(), "{source_id}");
        assert!(!source.license.is_empty(), "{source_id}");
        assert!(!source.license_files.is_empty(), "{source_id}");
        for license_file in &source.license_files {
            let path = root.join("LICENSES").join(license_file);
            assert!(path.is_file(), "missing license file {}", path.display());
        }
    }

    let loaded = load_demo_set_1().expect("load_demo_set_1 helper");
    assert_eq!(loaded.root(), root);
    assert_eq!(loaded.files().len(), 93);
    let helper_report = loaded.verify().expect("helper corpus verifies");
    assert_eq!(helper_report, report);
    assert_eq!(loaded.manifest(), corpus.manifest());
}

#[test]
fn category_parse_display_and_safety_helpers() {
    for (token, category) in [
        ("demo", WildCategory::Demo),
        ("vba", WildCategory::Vba),
        ("adversarial", WildCategory::Adversarial),
        ("raw", WildCategory::Raw),
    ] {
        assert_eq!(category.as_str(), token);
        assert_eq!(category.to_string(), token);
        assert_eq!(WildCategory::parse(token), Ok(category));
        assert_eq!(token.parse::<WildCategory>(), Ok(category));
    }
    let error = WildCategory::parse("unknown").expect_err("strict category rejection");
    assert_eq!(error.value(), "unknown");
    assert!(error.to_string().contains("unknown"));
    assert!("Demo".parse::<WildCategory>().is_err());
    assert!(WildCategory::parse("").is_err());

    assert!(WildCategory::Demo.is_demo());
    assert!(WildCategory::Vba.is_vba());
    assert!(WildCategory::Vba.is_macro_related());
    assert!(WildCategory::Adversarial.is_adversarial());
    assert!(WildCategory::Adversarial.is_quarantined());
    assert!(WildCategory::Raw.is_raw());
    assert!(!WildCategory::Demo.automatic_macro_execution_allowed());
    assert!(!automatic_macro_execution_allowed());

    let corpus = load_demo_set_1().expect("load demo-set-1");
    assert!(!corpus.automatic_macro_execution_allowed());
    let adversarial = corpus.adversarial_files();
    assert_eq!(adversarial.len(), 15);
    assert!(adversarial.iter().all(|file| file.is_adversarial()));
    assert!(
        adversarial
            .iter()
            .all(|file| !file.automatic_macro_execution_allowed())
    );
    let traversal = corpus.file("ds1-030").expect("path-traversal fixture");
    assert!(traversal.is_adversarial());
    assert!(
        traversal
            .inspection
            .suspicious_names
            .iter()
            .any(|name| name == "../../escaped.xml")
    );

    let vba = corpus.vba_files();
    assert_eq!(vba.len(), 14);
    assert!(vba.iter().all(|file| file.is_vba()));
    assert!(vba.iter().all(|file| file.may_contain_macros()));
    assert!(!corpus.macro_containing_files().is_empty());
    assert!(
        corpus
            .macro_containing_files()
            .iter()
            .all(|file| file.has_vba_project())
    );
    assert!(
        corpus
            .parse_only_macro_files()
            .iter()
            .all(|file| file.may_contain_macros() && !file.automatic_macro_execution_allowed())
    );

    let raw = corpus.file("ds1-093").expect("raw cfb fixture");
    assert!(raw.is_raw());
    assert_eq!(raw.inspection.magic.as_deref(), Some("cfb"));

    let zip_demo = corpus.file("ds1-001").expect("demo fixture");
    assert!(zip_demo.inspection.is_zip());
    assert!(!zip_demo.is_adversarial());
    assert!(!zip_demo.is_vba());
    assert!(!zip_demo.has_vba_project());
    assert!(!zip_demo.may_contain_macros());
}

#[test]
fn valid_minimal_manifest_loads_and_verifies() {
    let temp = write_valid_corpus("valid");
    let corpus = WildCorpus::load(temp.path()).expect("valid manifest loads");
    assert_eq!(corpus.dataset, "test-set");
    assert_eq!(corpus.files().len(), 1);
    assert_eq!(corpus.summary.file_count, 1);
    assert_eq!(corpus.summary.total_bytes, ONE_BYTES.len() as u64);
    assert_eq!(corpus.excluded_sources.len(), 1);
    assert_eq!(corpus.excluded_sources[0].name, "excluded");

    let file = corpus.file("test-001").expect("fixture lookup by id");
    assert_eq!(file.id, "test-001");
    assert_eq!(file.source, "upstream");
    assert_eq!(file.category, WildCategory::Demo);
    assert_eq!(file.local_path, "upstream/one.xlsx");
    assert_eq!(file.bytes, ONE_BYTES.len() as u64);
    assert_eq!(file.sha256, ONE_SHA256);
    assert_eq!(file.features, vec!["test".to_owned()]);
    assert_eq!(file.inspection.zip_entries, Some(2));
    assert_eq!(file.inspection.zip_uncompressed_bytes, Some(5));
    assert_eq!(file.inspection.has_vba_project, Some(false));
    assert_eq!(file.redistribution, None);
    assert_eq!(file.fetch_policy, None);
    assert_eq!(corpus.file("missing"), None);

    let report = corpus.verify().expect("valid corpus verifies");
    assert_eq!(report.file_count, 1);
    assert_eq!(report.total_bytes, 5);
    assert_eq!(report.source_count, 1);
    assert_eq!(report.license_file_count, 1);
    assert_eq!(report.by_source.get("upstream"), Some(&1));
    assert_eq!(report.by_category.get(&WildCategory::Demo), Some(&1));
    assert_eq!(report.source_file_count("upstream"), 1);
    assert_eq!(report.source_file_count("none"), 0);
    assert_eq!(report.verified_files, vec!["test-001".to_owned()]);

    let manifest = WildManifest::load(temp.path()).expect("manifest load");
    assert_eq!(manifest, *corpus.manifest());
    assert_eq!(WildCorpus::load_manifest(temp.path()).unwrap(), manifest);
    let text = default_manifest();
    assert_eq!(WildManifest::parse_str(&text).unwrap(), manifest);
    assert_eq!(
        WildManifest::parse_bytes(text.as_bytes()).unwrap(),
        manifest
    );
}

#[test]
fn optional_redistribution_and_fetch_policies_parse() {
    let manifest = default_manifest()
        .replace(
            r#""features": ["test"],"#,
            r#""features": ["test"], "redistribution": "redistributable", "fetch_policy": "on-demand","#,
        )
        .replace(
            r#""summary": {"#,
            r#""redistribution": {"policy": "redistributable"}, "fetch_policy": {"mode": "committed"}, "summary": {"#,
        );
    let temp = write_corpus("policies", &manifest);
    let corpus = WildCorpus::load(temp.path()).expect("manifest with policies loads");
    let file = corpus.file("test-001").expect("fixture");
    assert_eq!(
        file.redistribution,
        Some(WildRedistributionPolicy::Redistributable)
    );
    assert_eq!(file.fetch_policy, Some(WildFetchPolicy::OnDemand));
    assert!(file.redistribution.as_ref().unwrap().is_redistributable());
    assert_eq!(
        corpus.redistribution,
        Some(WildRedistributionPolicy::Redistributable)
    );
    assert_eq!(corpus.fetch_policy, Some(WildFetchPolicy::Committed));
    assert_eq!(WildRedistributionPolicy::External.to_string(), "external");
    assert_eq!(WildFetchPolicy::LocalOnly.as_str(), "local-only");
    assert_eq!(
        WildRedistributionPolicy::parse("local_only").unwrap(),
        WildRedistributionPolicy::LocalOnly
    );
    assert!(WildRedistributionPolicy::parse(" ").is_err());
    assert!(WildFetchPolicy::parse("").is_err());
    corpus
        .verify()
        .expect("policy metadata does not affect verification");
}

#[test]
fn rejects_duplicate_ids_and_duplicate_paths() {
    let files = format!(
        "{},{}",
        file_entry(
            "test-001",
            "upstream",
            "demo",
            "upstream/one.xlsx",
            5,
            ONE_SHA256
        ),
        file_entry(
            "test-001",
            "upstream",
            "demo",
            "upstream/two.xlsx",
            5,
            ONE_SHA256
        )
    );
    let manifest = manifest_with(
        &valid_sources(),
        &files,
        &summary_entry(2, 10, r#"{"upstream": 2}"#, r#"{"demo": 2}"#),
        "",
    );
    let temp = write_corpus("dup-id", &manifest);
    let error = WildCorpus::load(temp.path()).expect_err("duplicate id rejected");
    assert!(
        matches!(error, WildCorpusError::DuplicateId { ref id } if id == "test-001"),
        "unexpected error: {error}"
    );
    assert!(error.to_string().contains("test-001"));

    let files = format!(
        "{},{}",
        file_entry(
            "test-001",
            "upstream",
            "demo",
            "upstream/one.xlsx",
            5,
            ONE_SHA256
        ),
        file_entry(
            "test-002",
            "upstream",
            "demo",
            "upstream/one.xlsx",
            5,
            ONE_SHA256
        )
    );
    let manifest = manifest_with(
        &valid_sources(),
        &files,
        &summary_entry(2, 10, r#"{"upstream": 2}"#, r#"{"demo": 2}"#),
        "",
    );
    let temp = write_corpus("dup-path", &manifest);
    let error = WildCorpus::load(temp.path()).expect_err("duplicate path rejected");
    assert!(
        matches!(
            error,
            WildCorpusError::DuplicatePath {
                ref id,
                ref local_path
            } if id == "test-002" && local_path == "upstream/one.xlsx"
        ),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_bad_categories_strictly() {
    let files = file_entry(
        "test-001",
        "upstream",
        "demo-extra",
        "upstream/one.xlsx",
        5,
        ONE_SHA256,
    );
    let manifest = manifest_with(
        &valid_sources(),
        &files,
        &summary_entry(1, 5, r#"{"upstream": 1}"#, r#"{"demo": 1}"#),
        "",
    );
    let temp = write_corpus("bad-category", &manifest);
    let error = WildCorpus::load(temp.path()).expect_err("unknown category rejected");
    assert!(
        matches!(
            error,
            WildCorpusError::UnknownCategory {
                ref context,
                ref category
            } if context == "files.test-001" && category == "demo-extra"
        ),
        "unexpected error: {error}"
    );

    let manifest = manifest_with(
        &valid_sources(),
        &default_file_entry(),
        &summary_entry(1, 5, r#"{"upstream": 1}"#, r#"{"bogus": 1}"#),
        "",
    );
    let temp = write_corpus("bad-summary-category", &manifest);
    let error = WildCorpus::load(temp.path()).expect_err("unknown summary category rejected");
    assert!(
        matches!(error, WildCorpusError::UnknownCategory { .. }),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_unsafe_local_paths() {
    for (index, (local_path, decoded_path)) in [
        ("../escape.xlsx", "../escape.xlsx"),
        ("/absolute.xlsx", "/absolute.xlsx"),
        ("upstream/../escape.xlsx", "upstream/../escape.xlsx"),
        ("upstream//one.xlsx", "upstream//one.xlsx"),
        ("./one.xlsx", "./one.xlsx"),
        ("C:/windows.xlsx", "C:/windows.xlsx"),
        (r"upstream\\one.xlsx", r"upstream\one.xlsx"),
    ]
    .into_iter()
    .enumerate()
    {
        let files = file_entry("test-001", "upstream", "demo", local_path, 5, ONE_SHA256);
        let manifest = manifest_with(
            &valid_sources(),
            &files,
            &summary_entry(1, 5, r#"{"upstream": 1}"#, r#"{"demo": 1}"#),
            "",
        );
        let temp = write_corpus(&format!("unsafe-path-{index}"), &manifest);
        let error = WildCorpus::load(temp.path()).expect_err("unsafe path rejected");
        match error {
            WildCorpusError::UnsafePath {
                local_path: rejected,
                ..
            } => assert_eq!(rejected, decoded_path),
            other => panic!("unexpected error for {local_path:?}: {other}"),
        }
    }
}

#[test]
fn rejects_digest_and_size_mismatches_in_manifest_and_on_disk() {
    let bad_sha_manifest = default_manifest().replace(
        ONE_SHA256,
        "0000000000000000000000000000000000000000000000000000000000000000",
    );
    let temp = write_corpus("digest-mismatch", &bad_sha_manifest);
    let corpus = WildCorpus::load(temp.path()).expect("well-formed digest mismatch loads");
    let error = corpus.verify().expect_err("digest mismatch detected");
    assert!(
        matches!(
            error,
            WildCorpusError::DigestMismatch {
                ref id,
                ref local_path,
                ..
            } if id == "test-001" && local_path == "upstream/one.xlsx"
        ),
        "unexpected error: {error}"
    );
    assert!(error.to_string().contains("SHA-256"));

    let invalid_sha_manifest = default_manifest().replace(ONE_SHA256, "ABC123");
    let temp = write_corpus("invalid-sha", &invalid_sha_manifest);
    let error = WildCorpus::load(temp.path()).expect_err("invalid digest syntax rejected");
    assert!(
        matches!(
            error,
            WildCorpusError::InvalidField { ref field, .. } if field == "sha256"
        ),
        "unexpected error: {error}"
    );

    let size_manifest = manifest_with(
        &valid_sources(),
        &file_entry(
            "test-001",
            "upstream",
            "demo",
            "upstream/one.xlsx",
            6,
            ONE_SHA256,
        ),
        &summary_entry(1, 6, r#"{"upstream": 1}"#, r#"{"demo": 1}"#),
        "",
    );
    let temp = write_corpus("size-mismatch", &size_manifest);
    let corpus = WildCorpus::load(temp.path()).expect("size mismatch manifest loads");
    let error = corpus.verify().expect_err("size mismatch detected");
    assert!(
        matches!(
            error,
            WildCorpusError::SizeMismatch {
                expected: 6,
                actual: 5,
                ..
            }
        ),
        "unexpected error: {error}"
    );

    let temp = write_valid_corpus("missing-file");
    temp.remove("upstream/one.xlsx");
    let corpus = WildCorpus::load(temp.path()).expect("manifest loads without file");
    let error = corpus.verify().expect_err("missing fixture file detected");
    assert!(
        matches!(error, WildCorpusError::MissingFile { ref id, .. } if id == "test-001"),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_stray_files_but_allows_documented_files() {
    let temp = write_valid_corpus("stray");
    let corpus = WildCorpus::load(temp.path()).expect("load valid corpus");
    corpus
        .verify()
        .expect("README.md and LICENSES/** are allowed");
    temp.write("stray.txt", b"unlisted");
    let error = corpus.verify().expect_err("stray file detected");
    assert!(
        matches!(error, WildCorpusError::StrayFile { ref path } if path == "stray.txt"),
        "unexpected error: {error}"
    );

    let temp = write_valid_corpus("stray-nested");
    temp.write("upstream/extra.xlsx", b"nope");
    let corpus = WildCorpus::load(temp.path()).expect("load valid corpus");
    let error = corpus.verify().expect_err("nested stray file detected");
    assert!(
        matches!(error, WildCorpusError::StrayFile { ref path } if path == "upstream/extra.xlsx"),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_missing_license_file() {
    let temp = write_valid_corpus("missing-license");
    temp.remove("LICENSES/upstream-LICENSE.txt");
    let corpus = WildCorpus::load(temp.path()).expect("manifest loads without license file");
    let error = corpus.verify().expect_err("missing license file detected");
    assert!(
        matches!(
            error,
            WildCorpusError::MissingLicenseFile {
                ref source,
                ref file
            } if source == "upstream" && file == "upstream-LICENSE.txt"
        ),
        "unexpected error: {error}"
    );
    assert!(error.to_string().contains("LICENSES/upstream-LICENSE.txt"));
}

#[test]
fn rejects_bad_json_schema_and_missing_manifest() {
    let temp = TempDir::new("bad-json");
    temp.write("manifest.json", b"{ not json");
    let error = WildCorpus::load(temp.path()).expect_err("bad JSON rejected");
    assert!(matches!(error, WildCorpusError::Json { .. }), "{error}");

    let manifest = default_manifest().replace(WILD_MANIFEST_SCHEMA, "teburu.wild-corpus.v2");
    let temp = write_corpus("bad-schema", &manifest);
    let error = WildCorpus::load(temp.path()).expect_err("bad schema rejected");
    assert!(
        matches!(
            error,
            WildCorpusError::Schema {
                expected: WILD_MANIFEST_SCHEMA,
                ..
            }
        ),
        "unexpected error: {error}"
    );

    let temp = TempDir::new("missing-manifest");
    let error = WildCorpus::load(temp.path()).expect_err("missing manifest rejected");
    assert!(matches!(error, WildCorpusError::Io { .. }), "{error}");
}

#[test]
fn rejects_unknown_source_and_missing_provenance_fields() {
    let files = file_entry(
        "test-001",
        "missing-source",
        "demo",
        "upstream/one.xlsx",
        5,
        ONE_SHA256,
    );
    let manifest = manifest_with(
        &valid_sources(),
        &files,
        &summary_entry(1, 5, r#"{"missing-source": 1}"#, r#"{"demo": 1}"#),
        "",
    );
    let temp = write_corpus("unknown-source", &manifest);
    let error = WildCorpus::load(temp.path()).expect_err("unknown source rejected");
    assert!(
        matches!(
            error,
            WildCorpusError::UnknownSource { ref id, ref source }
                if id == "test-001" && source == "missing-source"
        ),
        "unexpected error: {error}"
    );

    for (label, sources) in [
        (
            "source-no-commit",
            format!(
                r#"{{"upstream": {}}}"#,
                source_entry(
                    "https://example.com/upstream",
                    "",
                    "MIT",
                    r#"["upstream-LICENSE.txt"]"#
                )
            ),
        ),
        (
            "source-no-license",
            r#"{"upstream": {"repo": "https://example.com/upstream", "commit": "0123456789abcdef0123456789abcdef01234567", "license": "", "license_files": ["upstream-LICENSE.txt"]}}"#.to_owned(),
        ),
        (
            "source-no-license-files",
            r#"{"upstream": {"repo": "https://example.com/upstream", "commit": "0123456789abcdef0123456789abcdef01234567", "license": "MIT", "license_files": []}}"#.to_owned(),
        ),
        (
            "source-missing-license-files",
            r#"{"upstream": {"repo": "https://example.com/upstream", "commit": "0123456789abcdef0123456789abcdef01234567", "license": "MIT"}}"#.to_owned(),
        ),
        (
            "source-missing-commit-field",
            r#"{"upstream": {"repo": "https://example.com/upstream", "license": "MIT", "license_files": ["upstream-LICENSE.txt"]}}"#.to_owned(),
        ),
    ] {
        let manifest = manifest_with(
            &sources,
            &default_file_entry(),
            &summary_entry(1, 5, r#"{"upstream": 1}"#, r#"{"demo": 1}"#),
            "",
        );
        let temp = write_corpus(label, &manifest);
        let error = WildCorpus::load(temp.path()).expect_err("missing/empty provenance rejected");
        assert!(
            matches!(
                error,
                WildCorpusError::MissingField { .. } | WildCorpusError::InvalidField { .. }
            ),
            "unexpected error for {label}: {error}"
        );
    }
}

#[test]
fn rejects_summary_mismatches() {
    for (label, summary, expected_field) in [
        (
            "count",
            summary_entry(2, 5, r#"{"upstream": 1}"#, r#"{"demo": 1}"#),
            "file_count",
        ),
        (
            "bytes",
            summary_entry(1, 6, r#"{"upstream": 1}"#, r#"{"demo": 1}"#),
            "total_bytes",
        ),
        (
            "by-source",
            summary_entry(1, 5, r#"{"upstream": 2}"#, r#"{"demo": 1}"#),
            "by_source",
        ),
        (
            "by-category",
            summary_entry(1, 5, r#"{"upstream": 1}"#, r#"{"demo": 2}"#),
            "by_category",
        ),
    ] {
        let manifest = manifest_with(&valid_sources(), &default_file_entry(), &summary, "");
        let temp = write_corpus(label, &manifest);
        let error = WildCorpus::load(temp.path()).expect_err("summary mismatch rejected");
        assert!(
            matches!(
                error,
                WildCorpusError::SummaryMismatch { field, .. } if field == expected_field
            ),
            "unexpected error for {label}: {error}"
        );
    }
}

fn remove_json_field(json: &str, field: &str) -> String {
    let mut value = parse_str(json, &JsonLimits::DEFAULT).expect("parse test JSON fragment");
    if let JsonValue::Object(map) = &mut value {
        map.remove(field);
    }
    to_canonical_string(&value).expect("canonicalize test JSON fragment")
}

#[test]
fn rejects_missing_required_fields_in_files() {
    for (label, field) in [
        ("file-no-id", "id"),
        ("file-no-source", "source"),
        ("file-no-category", "category"),
        ("file-no-path", "local_path"),
        ("file-no-url", "url"),
        ("file-no-bytes", "bytes"),
        ("file-no-sha", "sha256"),
        ("file-no-features", "features"),
        ("file-no-inspection", "inspection"),
    ] {
        let manifest_text = remove_json_field(&default_file_entry(), field);
        let manifest = manifest_with(
            &valid_sources(),
            &manifest_text,
            &summary_entry(1, 5, r#"{"upstream": 1}"#, r#"{"demo": 1}"#),
            "",
        );
        let temp = write_corpus(label, &manifest);
        let result = WildCorpus::load(temp.path());
        assert!(result.is_err(), "{label}: expected rejection");
        let error = result.expect_err("error");
        match error {
            WildCorpusError::MissingField { field: missing, .. } => {
                assert_eq!(missing, field, "{label}")
            }
            other => panic!("{label}: unexpected error: {other}"),
        }
    }
}

#[test]
fn rejects_missing_required_top_level_fields() {
    for field in [
        "schema",
        "dataset",
        "created",
        "description",
        "usage_policy",
        "sources",
        "files",
        "summary",
    ] {
        let manifest = remove_json_field(&default_manifest(), field);
        let error = WildManifest::parse_str(&manifest)
            .expect_err("missing top-level field must be rejected");
        assert!(
            matches!(
                error,
                WildCorpusError::MissingField { field: ref missing, .. } if missing == field
            ),
            "unexpected error for missing {field}: {error}"
        );
    }
}

#[test]
fn hostile_and_malformed_inputs_never_panic() {
    let deep_nesting = "[".repeat(2_000);
    let hostile_inputs: Vec<String> = vec![
        String::new(),
        "null".to_owned(),
        "true".to_owned(),
        "42".to_owned(),
        "\"string\"".to_owned(),
        "[]".to_owned(),
        "{}".to_owned(),
        "{".to_owned(),
        "[".to_owned(),
        deep_nesting,
        "{\"a\": 1e309}".to_owned(),
        "{\"a\": 1, \"a\": 2}".to_owned(),
        "{\"a\": \"\\ud800\"}".to_owned(),
        "{\"schema\": 1}".to_owned(),
        "{\"schema\": \"teburu.wild-corpus.v1\"}".to_owned(),
        r#"{"schema":"teburu.wild-corpus.v1","dataset":"x","created":"2026-12-14","description":"d","usage_policy":["p"],"sources":{},"files":[],"summary":{}}"#.to_owned(),
        r#"{"schema":"teburu.wild-corpus.v1","dataset":"x","created":"2026-12-14","description":"d","usage_policy":["p"],"sources":{"s":42},"files":[],"summary":{}}"#.to_owned(),
        r#"{"schema":"teburu.wild-corpus.v1","dataset":"x","created":"2026-12-14","description":"d","usage_policy":["p"],"sources":{},"files":42,"summary":{}}"#.to_owned(),
    ];
    for input in &hostile_inputs {
        let result = WildManifest::parse_str(input);
        assert!(
            result.is_err(),
            "expected error for hostile input {input:?}"
        );
    }

    assert!(WildManifest::parse_bytes(&[0xff, 0xfe, 0x00, 0x80]).is_err());
    assert!(WildManifest::parse_bytes(&[]).is_err());

    let huge_number = r#"{"schema":"teburu.wild-corpus.v1","dataset":"x","created":"2026-12-14","description":"d","usage_policy":["p"],"sources":{"s":{"repo":"r","commit":"c","license":"l","license_files":["f"]}},"files":[{"id":"i","source":"s","category":"demo","local_path":"a","repo_path":"b","url":"https://e","bytes":1e300,"sha256":"0000000000000000000000000000000000000000000000000000000000000000","license":"l","commit":"c","features":["f"],"inspection":{}}],"summary":{"file_count":1,"total_bytes":0,"by_source":{"s":1},"by_category":{"demo":1}}}"#;
    assert!(WildManifest::parse_str(huge_number).is_err());
}
