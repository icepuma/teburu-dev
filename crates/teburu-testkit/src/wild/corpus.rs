//! Wild-corpus loader, local integrity verifier, report, and fixture locator.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};

use teburu_core::sha256_hex;

use super::manifest::{WILD_MANIFEST_FILE, WildCategory, WildCorpusError, WildFile, WildManifest};

/// Result of successfully verifying every fixture and license file in a corpus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WildCorpusReport {
    /// Dataset name from the manifest.
    pub dataset: String,
    /// Number of fixture files verified.
    pub file_count: usize,
    /// Total bytes hashed and verified across all fixtures.
    pub total_bytes: u64,
    /// Number of upstream sources declared in the manifest.
    pub source_count: usize,
    /// Number of license/notice files found under `LICENSES/`.
    pub license_file_count: usize,
    /// Verified fixture counts grouped by source key.
    pub by_source: BTreeMap<String, usize>,
    /// Verified fixture counts grouped by category.
    pub by_category: BTreeMap<WildCategory, usize>,
    /// Fixture IDs verified, in manifest order.
    pub verified_files: Vec<String>,
}

impl WildCorpusReport {
    /// Returns the verified fixture count for a category.
    #[must_use]
    pub fn category_count(&self, category: WildCategory) -> usize {
        self.by_category.get(&category).copied().unwrap_or(0)
    }

    /// Returns the verified fixture count for a source key.
    #[must_use]
    pub fn source_file_count(&self, source: &str) -> usize {
        self.by_source.get(source).copied().unwrap_or(0)
    }
}

/// Loaded wild-corpus root plus its validated manifest.
///
/// Loading parses and validates the manifest; call [`Self::verify`] to hash and check
/// every fixture file, license file, and stray-file invariant against the corpus root.
#[derive(Debug, Clone)]
pub struct WildCorpus {
    root: PathBuf,
    manifest: WildManifest,
}

impl WildCorpus {
    /// Loads and validates `<root>/manifest.json`.
    ///
    /// This does not hash or read fixture payloads; call [`Self::verify`] for local
    /// file integrity validation.
    ///
    /// # Errors
    ///
    /// Returns [`WildCorpusError::Io`] if the manifest cannot be read, or a typed
    /// manifest/JSON validation error otherwise.
    pub fn load(root: impl AsRef<Path>) -> Result<Self, WildCorpusError> {
        let root = root.as_ref().to_path_buf();
        let manifest = WildManifest::load(&root)?;
        Ok(Self { root, manifest })
    }

    /// Loads and validates only the manifest from a corpus root.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::load`].
    pub fn load_manifest(root: impl AsRef<Path>) -> Result<WildManifest, WildCorpusError> {
        WildManifest::load(root)
    }

    /// Builds a corpus from an explicit root and already-parsed manifest, revalidating
    /// the manifest's internal invariants.
    ///
    /// # Errors
    ///
    /// Returns a typed [`WildCorpusError`] if the manifest fails validation.
    pub fn from_manifest(
        root: impl AsRef<Path>,
        manifest: WildManifest,
    ) -> Result<Self, WildCorpusError> {
        manifest.validate()?;
        Ok(Self {
            root: root.as_ref().to_path_buf(),
            manifest,
        })
    }

    /// Returns the corpus root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the validated manifest.
    #[must_use]
    pub fn manifest(&self) -> &WildManifest {
        &self.manifest
    }

    /// Consumes the corpus and returns its manifest.
    #[must_use]
    pub fn into_manifest(self) -> WildManifest {
        self.manifest
    }

    /// Returns fixture entries in manifest order.
    #[must_use]
    pub fn files(&self) -> &[WildFile] {
        self.manifest.files()
    }

    /// Looks up a fixture by ID.
    #[must_use]
    pub fn file(&self, id: &str) -> Option<&WildFile> {
        self.manifest.file(id)
    }

    /// Verifies the corpus against its root directory.
    ///
    /// Checks that every fixture exists and is a regular file, matches its recorded
    /// byte length and SHA-256 digest, that every referenced license/notice file
    /// exists under `LICENSES/`, and that no unlisted files exist (only
    /// `manifest.json`, root `README.md`, `LICENSES/**`, and manifest-listed files
    /// are allowed). Only reads bytes for hashing; never extracts archives or executes
    /// fixture contents.
    ///
    /// # Errors
    ///
    /// Returns [`WildCorpusError::MissingFile`], [`WildCorpusError::SizeMismatch`],
    /// [`WildCorpusError::DigestMismatch`], [`WildCorpusError::MissingLicenseFile`],
    /// [`WildCorpusError::StrayFile`], [`WildCorpusError::Io`], or a manifest
    /// validation error on the first failed check.
    pub fn verify(&self) -> Result<WildCorpusReport, WildCorpusError> {
        self.manifest.validate()?;
        let canonical_root =
            fs::canonicalize(&self.root).map_err(|source| WildCorpusError::Io {
                path: self.root.clone(),
                source,
            })?;

        let mut allowed_paths = BTreeSet::new();
        let mut by_source = BTreeMap::new();
        let mut by_category = BTreeMap::new();
        let mut total_bytes: u64 = 0;
        let mut verified_files = Vec::with_capacity(self.manifest.files.len());

        for file in &self.manifest.files {
            validate_path(&file.id, &file.local_path)?;
            let path = self.root.join(&file.local_path);
            let metadata = fs::metadata(&path).map_err(|source| {
                if source.kind() == std::io::ErrorKind::NotFound {
                    WildCorpusError::MissingFile {
                        id: file.id.clone(),
                        local_path: file.local_path.clone(),
                    }
                } else {
                    WildCorpusError::Io {
                        path: path.clone(),
                        source,
                    }
                }
            })?;
            if !metadata.is_file() {
                return Err(WildCorpusError::MissingFile {
                    id: file.id.clone(),
                    local_path: file.local_path.clone(),
                });
            }
            ensure_confined(&canonical_root, &path, &file.id, &file.local_path)?;

            let bytes = fs::read(&path).map_err(|source| WildCorpusError::Io {
                path: path.clone(),
                source,
            })?;
            let actual_bytes =
                u64::try_from(bytes.len()).map_err(|_| WildCorpusError::SizeMismatch {
                    id: file.id.clone(),
                    local_path: file.local_path.clone(),
                    expected: file.bytes,
                    actual: u64::MAX,
                })?;
            if actual_bytes != file.bytes {
                return Err(WildCorpusError::SizeMismatch {
                    id: file.id.clone(),
                    local_path: file.local_path.clone(),
                    expected: file.bytes,
                    actual: actual_bytes,
                });
            }
            let actual_sha256 = sha256_hex(&bytes);
            if actual_sha256 != file.sha256 {
                return Err(WildCorpusError::DigestMismatch {
                    id: file.id.clone(),
                    local_path: file.local_path.clone(),
                    expected: file.sha256.clone(),
                    actual: actual_sha256,
                });
            }
            total_bytes = total_bytes.checked_add(actual_bytes).ok_or_else(|| {
                WildCorpusError::SummaryMismatch {
                    field: "total_bytes",
                    expected: "overflow".to_owned(),
                    actual: total_bytes.to_string(),
                }
            })?;
            *by_source.entry(file.source.clone()).or_insert(0) += 1;
            *by_category.entry(file.category).or_insert(0) += 1;
            verified_files.push(file.id.clone());
            allowed_paths.insert(file.local_path.clone());
        }

        let mut license_file_count = 0usize;
        for (source_id, source) in &self.manifest.sources {
            for license_file in &source.license_files {
                let path = self.root.join("LICENSES").join(license_file);
                let metadata = fs::metadata(&path).map_err(|source_err| {
                    if source_err.kind() == std::io::ErrorKind::NotFound {
                        WildCorpusError::MissingLicenseFile {
                            source: source_id.clone(),
                            file: license_file.clone(),
                        }
                    } else {
                        WildCorpusError::Io {
                            path: path.clone(),
                            source: source_err,
                        }
                    }
                })?;
                if !metadata.is_file() {
                    return Err(WildCorpusError::MissingLicenseFile {
                        source: source_id.clone(),
                        file: license_file.clone(),
                    });
                }
                license_file_count += 1;
            }
        }

        let mut stray_files = Vec::new();
        collect_stray_files(&self.root, &self.root, &allowed_paths, &mut stray_files)?;
        stray_files.sort();
        if let Some(path) = stray_files.into_iter().next() {
            return Err(WildCorpusError::StrayFile { path });
        }

        Ok(WildCorpusReport {
            dataset: self.manifest.dataset.clone(),
            file_count: self.manifest.files.len(),
            total_bytes,
            source_count: self.manifest.sources.len(),
            license_file_count,
            by_source,
            by_category,
            verified_files,
        })
    }
}

impl Deref for WildCorpus {
    type Target = WildManifest;

    fn deref(&self) -> &Self::Target {
        &self.manifest
    }
}

impl AsRef<WildManifest> for WildCorpus {
    fn as_ref(&self) -> &WildManifest {
        &self.manifest
    }
}

/// Returns the workspace path of `fixtures/wild/demo-set-1`.
///
/// Resolved at compile time from `CARGO_MANIFEST_DIR` (`crates/teburu-testkit`), so it
/// has no ambient current-directory assumptions. The path is not canonicalized and no
/// filesystem access occurs here.
#[must_use]
pub fn demo_set_1_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("wild")
        .join("demo-set-1")
}

/// Loads the workspace `fixtures/wild/demo-set-1` corpus manifest.
///
/// Call [`WildCorpus::verify`] on the returned corpus to hash and check all 100 fixture
/// files and their license/notice files.
///
/// # Errors
///
/// Returns a typed [`WildCorpusError`] if the manifest is missing, unreadable, or
/// fails validation.
pub fn load_demo_set_1() -> Result<WildCorpus, WildCorpusError> {
    WildCorpus::load(demo_set_1_root())
}

fn validate_path(id: &str, local_path: &str) -> Result<(), WildCorpusError> {
    if local_path.is_empty()
        || local_path.contains('\0')
        || local_path.contains('\\')
        || local_path.starts_with('/')
        || local_path.ends_with('/')
        || local_path.split('/').any(|segment| {
            segment.is_empty()
                || segment == "."
                || segment == ".."
                || segment.contains(':')
                || segment.chars().any(char::is_control)
        })
    {
        return Err(WildCorpusError::UnsafePath {
            id: id.to_owned(),
            local_path: local_path.to_owned(),
            reason: "path must be a safe relative file path".to_owned(),
        });
    }
    Ok(())
}

fn ensure_confined(
    canonical_root: &Path,
    path: &Path,
    id: &str,
    local_path: &str,
) -> Result<(), WildCorpusError> {
    let canonical_path = fs::canonicalize(path).map_err(|source| WildCorpusError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if !canonical_path.starts_with(canonical_root) {
        return Err(WildCorpusError::UnsafePath {
            id: id.to_owned(),
            local_path: local_path.to_owned(),
            reason: "path resolves outside the corpus root".to_owned(),
        });
    }
    Ok(())
}

fn collect_stray_files(
    root: &Path,
    directory: &Path,
    allowed_paths: &BTreeSet<String>,
    stray_files: &mut Vec<String>,
) -> Result<(), WildCorpusError> {
    let entries = fs::read_dir(directory).map_err(|source| WildCorpusError::Io {
        path: directory.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| WildCorpusError::Io {
            path: directory.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|source| WildCorpusError::Io {
            path: path.clone(),
            source,
        })?;
        if file_type.is_dir() {
            collect_stray_files(root, &path, allowed_paths, stray_files)?;
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|_| WildCorpusError::StrayFile {
                path: path.to_string_lossy().into_owned(),
            })?;
        let relative = relative_to_slash(relative);
        if relative == WILD_MANIFEST_FILE
            || relative == "README.md"
            || relative.starts_with("LICENSES/")
            || allowed_paths.contains(&relative)
        {
            continue;
        }
        stray_files.push(relative);
    }
    Ok(())
}

fn relative_to_slash(path: &Path) -> String {
    let mut parts = Vec::new();
    for component in path.components() {
        if let std::path::Component::Normal(part) = component {
            parts.push(part.to_string_lossy().into_owned());
        }
    }
    parts.join("/")
}
