use super::{BTreeMap, BTreeSet, Package, sha256_hex};

/// SHA-256 digest and byte length of one package part payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartHash {
    /// Canonical part name.
    pub name: String,
    /// Payload byte length.
    pub size: u64,
    /// Lowercase SHA-256 hex digest of the raw payload bytes.
    pub sha256: String,
}

/// One added, removed, or changed part between two package snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartChange {
    /// Canonical part name.
    pub part: String,
    /// Hash before the change, if the part existed.
    pub before_sha256: Option<String>,
    /// Hash after the change, if the part still exists.
    pub after_sha256: Option<String>,
    /// Byte length before the change, if known.
    pub before_size: Option<u64>,
    /// Byte length after the change, if known.
    pub after_size: Option<u64>,
}

/// Deterministic payload-hash diff between two core [`Package`] snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartHashDiff {
    /// Parts present only in the after package.
    pub added: Vec<PartChange>,
    /// Parts present only in the before package.
    pub removed: Vec<PartChange>,
    /// Parts present in both with different payload bytes.
    pub changed: Vec<PartChange>,
    /// Parts present in both with identical payload bytes, sorted by name.
    pub unchanged: Vec<String>,
}

impl PartHashDiff {
    /// Returns whether the two packages have identical part sets and payloads.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    /// Returns all added, removed, and changed part names in sorted order.
    #[must_use]
    pub fn changed_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .added
            .iter()
            .chain(self.removed.iter())
            .chain(self.changed.iter())
            .map(|change| change.part.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Returns all changes whose part name is not in `allowed`.
    #[must_use]
    pub fn unexpected_changes(&self, allowed: &[&str]) -> Vec<PartChange> {
        self.added
            .iter()
            .chain(self.removed.iter())
            .chain(self.changed.iter())
            .filter(|change| !allowed.contains(&change.part.as_str()))
            .cloned()
            .collect()
    }
}

/// Computes SHA-256 digests for every part payload in package order.
#[must_use]
pub fn package_part_hashes(package: &Package) -> Vec<PartHash> {
    package
        .parts()
        .iter()
        .map(|part| PartHash {
            name: part.name().to_string(),
            size: part.payload().len() as u64,
            sha256: sha256_hex(part.payload()),
        })
        .collect()
}

/// Compares raw part payload bytes between two packages using SHA-256 hashes.
///
/// Results are sorted by part name for deterministic reports.
#[must_use]
pub fn diff_package_parts(before: &Package, after: &Package) -> PartHashDiff {
    let before_map: BTreeMap<String, (u64, String)> = before
        .parts()
        .iter()
        .map(|part| {
            (
                part.name().to_string(),
                (part.payload().len() as u64, sha256_hex(part.payload())),
            )
        })
        .collect();
    let after_map: BTreeMap<String, (u64, String)> = after
        .parts()
        .iter()
        .map(|part| {
            (
                part.name().to_string(),
                (part.payload().len() as u64, sha256_hex(part.payload())),
            )
        })
        .collect();

    let mut diff = PartHashDiff::default();
    let mut names: BTreeSet<&str> = BTreeSet::new();
    names.extend(before_map.keys().map(String::as_str));
    names.extend(after_map.keys().map(String::as_str));
    for name in names {
        match (before_map.get(name), after_map.get(name)) {
            (None, Some((after_size, after_sha))) => diff.added.push(PartChange {
                part: name.to_owned(),
                before_sha256: None,
                after_sha256: Some(after_sha.clone()),
                before_size: None,
                after_size: Some(*after_size),
            }),
            (Some((before_size, before_sha)), None) => diff.removed.push(PartChange {
                part: name.to_owned(),
                before_sha256: Some(before_sha.clone()),
                after_sha256: None,
                before_size: Some(*before_size),
                after_size: None,
            }),
            (Some((before_size, before_sha)), Some((after_size, after_sha))) => {
                if before_sha == after_sha {
                    diff.unchanged.push(name.to_owned());
                } else {
                    diff.changed.push(PartChange {
                        part: name.to_owned(),
                        before_sha256: Some(before_sha.clone()),
                        after_sha256: Some(after_sha.clone()),
                        before_size: Some(*before_size),
                        after_size: Some(*after_size),
                    });
                }
            }
            (None, None) => {}
        }
    }
    diff
}

/// Verifies that only `allowed_changed_parts` changed between two packages.
///
/// Returns `Ok(diff)` when every added/removed/changed part is allowlisted;
/// otherwise returns `Err(diff)` describing all changes for the caller.
///
/// # Errors
///
/// Returns the [`PartHashDiff`] as the error value when an unexpected part
/// payload change is detected.
pub fn verify_untouched_parts(
    before: &Package,
    after: &Package,
    allowed_changed_parts: &[&str],
) -> Result<PartHashDiff, PartHashDiff> {
    let diff = diff_package_parts(before, after);
    if diff.unexpected_changes(allowed_changed_parts).is_empty() {
        Ok(diff)
    } else {
        Err(diff)
    }
}
