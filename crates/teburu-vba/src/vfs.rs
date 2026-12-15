//! Sandboxed virtual filesystem (VFS) capability.
//!
//! The VFS is a deterministic, in-memory filesystem with an explicit mount
//! table. It never touches the host operating system filesystem. All paths are
//! normalized and confined to a mount root:
//!
//! - Backslash and forward slash are accepted as separators.
//! - Absolute paths (leading `/` or `\`), drive-letter/UNC/device prefixes
//!   (`C:`, `\\server\share`, `\\?\`, `\\.\`), NTFS alternate data streams
//!   (`:` inside a component), NUL bytes, reserved DOS device names (`CON`,
//!   `PRN`, `AUX`, `NUL`, `COM1`..`COM9`, `LPT1`..`LPT9`), and any `..`
//!   path component are rejected.
//! - `.` components and duplicate separators are normalized away.
//! - The first component selects a mount by name (ASCII case-insensitive).
//! - Each mount has a read-only flag, a case-sensitivity rule, and quotas for
//!   maximum file size, file count, and total bytes.
//!
//! Mutations produce [`FileEffect`] records for host visibility. A host can
//! keep the VFS state (commit) or restore a previously captured
//! [`VirtualFileSystem::snapshot`] (discard). Effects are not persisted outside
//! the in-memory sandbox; adapters that map a mount to durable storage are a
//! host concern.

use std::collections::BTreeMap;
use std::fmt;

/// Default maximum size of a single VFS file (8 MiB).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Default maximum number of files per mount.
pub const DEFAULT_MAX_FILES: usize = 1024;
/// Default maximum total bytes per mount (32 MiB).
pub const DEFAULT_MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum length of a normalized virtual path in bytes.
pub const MAX_PATH_BYTES: usize = 1024;

/// Typed VFS error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VfsError {
    /// No mount matches the path or no mounts are configured.
    MountNotFound(String),
    /// Path syntax is rejected (absolute, traversal, device, invalid byte).
    InvalidPath(String),
    /// File or directory does not exist.
    NotFound(String),
    /// A directory with the same name already exists.
    AlreadyExists(String),
    /// Operation targets the wrong kind (file vs directory).
    NotAFile(String),
    /// Operation targets the wrong kind (directory vs file).
    NotADirectory(String),
    /// Mount is read-only.
    ReadOnly(String),
    /// Per-file size quota exceeded.
    FileTooLarge {
        /// Target path.
        path: String,
        /// Attempted size in bytes.
        bytes: u64,
        /// Configured per-file limit.
        limit: u64,
    },
    /// Per-mount file count quota exceeded.
    TooManyFiles {
        /// Configured file count limit.
        limit: usize,
    },
    /// Per-mount total byte quota exceeded.
    QuotaExceeded {
        /// Attempted total bytes.
        bytes: u64,
        /// Configured total byte limit.
        limit: u64,
    },
    /// Directory is not empty.
    DirectoryNotEmpty(String),
    /// A file or directory cannot be removed (for example a mount root).
    ProtectedPath(String),
}

impl VfsError {
    /// Returns a stable diagnostic code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::MountNotFound(_) => "vba.vfs.mount_not_found",
            Self::InvalidPath(_) => "vba.vfs.invalid_path",
            Self::NotFound(_) => "vba.vfs.not_found",
            Self::AlreadyExists(_) => "vba.vfs.already_exists",
            Self::NotAFile(_) => "vba.vfs.not_a_file",
            Self::NotADirectory(_) => "vba.vfs.not_a_directory",
            Self::ReadOnly(_) => "vba.vfs.read_only",
            Self::FileTooLarge { .. } => "vba.vfs.file_too_large",
            Self::TooManyFiles { .. } => "vba.vfs.too_many_files",
            Self::QuotaExceeded { .. } => "vba.vfs.quota_exceeded",
            Self::DirectoryNotEmpty(_) => "vba.vfs.directory_not_empty",
            Self::ProtectedPath(_) => "vba.vfs.protected_path",
        }
    }

    /// Maps the error to the closest VBA file error number.
    #[must_use]
    pub const fn vba_number(&self) -> i32 {
        match self {
            Self::InvalidPath(_) => 52,
            Self::NotFound(_) | Self::MountNotFound(_) => 53,
            Self::AlreadyExists(_) => 58,
            Self::NotAFile(_) | Self::NotADirectory(_) => 54,
            Self::ReadOnly(_) => 70,
            Self::FileTooLarge { .. } | Self::QuotaExceeded { .. } => 61,
            Self::TooManyFiles { .. } => 67,
            Self::DirectoryNotEmpty(_) => 75,
            Self::ProtectedPath(_) => 70,
        }
    }
}

impl fmt::Display for VfsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MountNotFound(path) => write!(formatter, "no virtual mount for '{path}'"),
            Self::InvalidPath(detail) => write!(formatter, "invalid virtual path: {detail}"),
            Self::NotFound(path) => write!(formatter, "path not found: '{path}'"),
            Self::AlreadyExists(path) => write!(formatter, "path already exists: '{path}'"),
            Self::NotAFile(path) => write!(formatter, "not a file: '{path}'"),
            Self::NotADirectory(path) => write!(formatter, "not a directory: '{path}'"),
            Self::ReadOnly(path) => write!(formatter, "mount is read-only: '{path}'"),
            Self::FileTooLarge { path, bytes, limit } => write!(
                formatter,
                "file '{path}' is {bytes} bytes, exceeding limit {limit}"
            ),
            Self::TooManyFiles { limit } => write!(formatter, "file count limit {limit} reached"),
            Self::QuotaExceeded { bytes, limit } => {
                write!(formatter, "total bytes {bytes} exceeds limit {limit}")
            }
            Self::DirectoryNotEmpty(path) => write!(formatter, "directory not empty: '{path}'"),
            Self::ProtectedPath(path) => write!(formatter, "path cannot be modified: '{path}'"),
        }
    }
}

impl std::error::Error for VfsError {}

/// Quota configuration for one mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VfsQuotas {
    /// Maximum size of a single file in bytes.
    pub max_file_bytes: u64,
    /// Maximum number of files stored on the mount.
    pub max_files: usize,
    /// Maximum total bytes stored on the mount.
    pub max_total_bytes: u64,
}

impl Default for VfsQuotas {
    fn default() -> Self {
        Self {
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_files: DEFAULT_MAX_FILES,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
        }
    }
}

/// Mount configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VfsMountConfig {
    /// Mount name (first path component), matched ASCII case-insensitively.
    pub name: String,
    /// Whether mutations are rejected.
    pub read_only: bool,
    /// Whether lookups are ASCII case-insensitive.
    pub case_insensitive: bool,
    /// Quotas applied to writes on this mount.
    pub quotas: VfsQuotas,
}

impl VfsMountConfig {
    /// Creates a writable, case-sensitive mount with default quotas.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            read_only: false,
            case_insensitive: true,
            quotas: VfsQuotas::default(),
        }
    }

    /// Marks the mount read-only.
    #[must_use]
    pub const fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Sets case-insensitive lookup.
    #[must_use]
    pub const fn case_insensitive(mut self, case_insensitive: bool) -> Self {
        self.case_insensitive = case_insensitive;
        self
    }

    /// Sets the mount quotas.
    #[must_use]
    pub const fn with_quotas(mut self, quotas: VfsQuotas) -> Self {
        self.quotas = quotas;
        self
    }
}

/// File metadata returned by [`VirtualFileSystem::stat`].
#[derive(Debug, Clone, PartialEq)]
pub struct VfsMetadata {
    /// Whether this path is a directory.
    pub is_dir: bool,
    /// File size in bytes (0 for directories).
    pub len: u64,
    /// Deterministic VFS modification timestamp as a VBA date serial.
    pub modified: f64,
    /// Canonical virtual path.
    pub path: String,
}

/// Kinds of VFS effects reported to the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileEffectKind {
    /// File created or overwritten.
    Write,
    /// Directory created.
    CreateDir,
    /// File or directory removed.
    Remove,
    /// File copied.
    Copy,
    /// File or directory renamed.
    Rename,
}

/// Observable file mutation effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEffect {
    /// Effect kind.
    pub kind: FileEffectKind,
    /// Canonical virtual path of the primary target.
    pub path: String,
    /// Secondary path (copy source or rename source), if any.
    pub source: Option<String>,
    /// Bytes written/removed for file operations.
    pub bytes: u64,
}

#[derive(Debug, Clone)]
struct FileEntry {
    display: String,
    data: Vec<u8>,
    modified: f64,
}

#[derive(Debug, Clone)]
struct MountState {
    config: VfsMountConfig,
    name_key: String,
    dirs: BTreeMap<String, String>,
    files: BTreeMap<String, FileEntry>,
}

#[derive(Debug, Clone)]
struct ResolvedPath {
    mount_idx: usize,
    relative_key: String,
    relative_display: String,
    display: String,
}

/// Deterministic in-memory virtual filesystem.
#[derive(Debug, Clone)]
pub struct VirtualFileSystem {
    mounts: Vec<MountState>,
    cwd: String,
    clock: f64,
    effects: Vec<FileEffect>,
}

impl Default for VirtualFileSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualFileSystem {
    /// Creates an empty VFS with no mounts (all access is denied until a
    /// mount is added).
    #[must_use]
    pub fn new() -> Self {
        Self {
            mounts: Vec::new(),
            cwd: String::new(),
            clock: 1.0,
            effects: Vec::new(),
        }
    }

    /// Creates a VFS with a single writable mount named `sandbox`.
    #[must_use]
    pub fn sandbox() -> Self {
        Self::new().with_mount(VfsMountConfig::new("sandbox"))
    }

    /// Adds or replaces a mount. Root directory always exists.
    #[must_use]
    pub fn with_mount(mut self, config: VfsMountConfig) -> Self {
        let name_key = config.name.to_ascii_lowercase();
        let mut dirs = BTreeMap::new();
        dirs.insert(String::new(), String::new());
        let state = MountState {
            config,
            name_key: name_key.clone(),
            dirs,
            files: BTreeMap::new(),
        };
        if let Some(existing) = self
            .mounts
            .iter_mut()
            .find(|mount| mount.name_key == name_key)
        {
            *existing = state;
        } else {
            self.mounts.push(state);
        }
        if self.cwd.is_empty() {
            self.cwd = self
                .mounts
                .first()
                .map(|mount| mount.config.name.clone())
                .unwrap_or_default();
        }
        self
    }

    /// Sets the deterministic virtual clock (VBA date serial) used for file
    /// modification timestamps written after this call.
    pub fn set_clock(&mut self, clock: f64) {
        if clock.is_finite() {
            self.clock = clock;
        }
    }

    /// Captures a snapshot of the complete VFS state for commit/discard
    /// policies (restore with [`Self::restore_snapshot`]).
    #[must_use]
    pub fn snapshot(&self) -> Self {
        self.clone()
    }

    /// Restores a previously captured snapshot (discarding later mutations).
    pub fn restore_snapshot(&mut self, snapshot: Self) {
        *self = snapshot;
    }

    /// Returns recorded mutation effects in order.
    #[must_use]
    pub fn effects(&self) -> &[FileEffect] {
        &self.effects
    }

    /// Drains recorded mutation effects.
    pub fn take_effects(&mut self) -> Vec<FileEffect> {
        std::mem::take(&mut self.effects)
    }

    /// Returns the current working directory as a virtual path.
    #[must_use]
    pub fn current_dir(&self) -> &str {
        &self.cwd
    }

    /// Returns configured mount names in insertion order.
    #[must_use]
    pub fn mount_names(&self) -> Vec<String> {
        self.mounts
            .iter()
            .map(|mount| mount.config.name.clone())
            .collect()
    }

    /// Sets the working directory relative to the current directory (or as a
    /// mount-qualified virtual path).
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid, missing, or non-directory paths.
    pub fn chdir(&mut self, path: &str) -> Result<(), VfsError> {
        let (mount_idx, relative, display) = self.resolve_with_cwd(path)?;
        let key = self.normalize_key(mount_idx, &relative);
        if !self.mounts[mount_idx].dirs.contains_key(&key) {
            if self.mounts[mount_idx].files.contains_key(&key) {
                return Err(VfsError::NotADirectory(display));
            }
            return Err(VfsError::NotFound(display));
        }
        let mount_name = self.mounts[mount_idx].config.name.clone();
        self.cwd = if relative.is_empty() {
            mount_name
        } else {
            format!("{mount_name}/{relative}")
        };
        Ok(())
    }

    /// Returns whether `path` exists as a file or directory.
    pub fn exists(&self, path: &str) -> Result<bool, VfsError> {
        let resolved = self.resolve(path)?;
        let mount = &self.mounts[resolved.mount_idx];
        Ok(mount.files.contains_key(&resolved.relative_key)
            || mount.dirs.contains_key(&resolved.relative_key))
    }

    /// Returns file metadata for a file or directory.
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid or missing paths.
    pub fn stat(&self, path: &str) -> Result<VfsMetadata, VfsError> {
        let resolved = self.resolve(path)?;
        let mount = &self.mounts[resolved.mount_idx];
        if let Some(file) = mount.files.get(&resolved.relative_key) {
            return Ok(VfsMetadata {
                is_dir: false,
                len: file.data.len() as u64,
                modified: file.modified,
                path: resolved.display,
            });
        }
        if mount.dirs.contains_key(&resolved.relative_key) {
            return Ok(VfsMetadata {
                is_dir: true,
                len: 0,
                modified: self.clock,
                path: resolved.display,
            });
        }
        Err(VfsError::NotFound(resolved.display))
    }

    /// Reads an entire file.
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid or missing paths or directories.
    pub fn read(&self, path: &str) -> Result<Vec<u8>, VfsError> {
        let resolved = self.resolve(path)?;
        let mount = &self.mounts[resolved.mount_idx];
        if let Some(file) = mount.files.get(&resolved.relative_key) {
            Ok(file.data.clone())
        } else if mount.dirs.contains_key(&resolved.relative_key) {
            Err(VfsError::NotAFile(resolved.display))
        } else {
            Err(VfsError::NotFound(resolved.display))
        }
    }

    /// Reads a file as UTF-8 text (lossily decoding invalid sequences).
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid or missing paths.
    pub fn read_text(&self, path: &str) -> Result<String, VfsError> {
        self.read(path)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Writes `data` to a file, replacing or appending. Creates the file when
    /// missing; the parent directory must exist.
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid paths, read-only mounts, or quota
    /// violations. Quota checks happen before mutation, so writes are atomic.
    pub fn write(&mut self, path: &str, data: &[u8], append: bool) -> Result<u64, VfsError> {
        let resolved = self.resolve(path)?;
        let mount_idx = resolved.mount_idx;
        let display = resolved.display.clone();
        let relative_key = resolved.relative_key.clone();
        let mount = &self.mounts[mount_idx];
        if mount.config.read_only {
            return Err(VfsError::ReadOnly(display));
        }
        if mount.dirs.contains_key(&relative_key) {
            return Err(VfsError::NotAFile(display));
        }
        self.require_parent_dir(mount_idx, &resolved)?;
        let existing_len = mount
            .files
            .get(&relative_key)
            .map_or(0u64, |entry| entry.data.len() as u64);
        let new_len = if append {
            existing_len.saturating_add(data.len() as u64)
        } else {
            data.len() as u64
        };
        let limit = self.mounts[mount_idx].config.quotas;
        if new_len > limit.max_file_bytes {
            return Err(VfsError::FileTooLarge {
                path: display.clone(),
                bytes: new_len,
                limit: limit.max_file_bytes,
            });
        }
        let total = self.mounts[mount_idx]
            .files
            .values()
            .map(|entry| entry.data.len() as u64)
            .sum::<u64>();
        let new_total = total.saturating_sub(existing_len).saturating_add(new_len);
        if new_total > limit.max_total_bytes {
            return Err(VfsError::QuotaExceeded {
                bytes: new_total,
                limit: limit.max_total_bytes,
            });
        }
        let is_new = !self.mounts[mount_idx].files.contains_key(&relative_key);
        if is_new && self.mounts[mount_idx].files.len() >= limit.max_files {
            return Err(VfsError::TooManyFiles {
                limit: limit.max_files,
            });
        }
        let clock = self.clock;
        let mount = &mut self.mounts[mount_idx];
        let entry = mount
            .files
            .entry(relative_key)
            .or_insert_with(|| FileEntry {
                display: resolved.relative_display.clone(),
                data: Vec::new(),
                modified: clock,
            });
        if append {
            entry.data.extend_from_slice(data);
        } else {
            entry.data.clear();
            entry.data.extend_from_slice(data);
        }
        entry.modified = clock;
        entry.display = resolved.relative_display;
        self.effects.push(FileEffect {
            kind: FileEffectKind::Write,
            path: display,
            source: None,
            bytes: data.len() as u64,
        });
        Ok(new_len)
    }

    /// Creates a directory (single level; the parent must exist).
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid paths, read-only mounts, existing
    /// files/directories, or missing parents.
    pub fn create_dir(&mut self, path: &str) -> Result<(), VfsError> {
        let resolved = self.resolve(path)?;
        let mount_idx = resolved.mount_idx;
        if self.mounts[mount_idx].config.read_only {
            return Err(VfsError::ReadOnly(resolved.display));
        }
        if resolved.relative_key.is_empty() {
            return Err(VfsError::AlreadyExists(resolved.display));
        }
        if self.mounts[mount_idx]
            .dirs
            .contains_key(&resolved.relative_key)
            || self.mounts[mount_idx]
                .files
                .contains_key(&resolved.relative_key)
        {
            return Err(VfsError::AlreadyExists(resolved.display));
        }
        self.require_parent_dir(mount_idx, &resolved)?;
        self.mounts[mount_idx]
            .dirs
            .insert(resolved.relative_key, resolved.relative_display);
        self.effects.push(FileEffect {
            kind: FileEffectKind::CreateDir,
            path: resolved.display,
            source: None,
            bytes: 0,
        });
        Ok(())
    }

    /// Removes a file.
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid paths, read-only mounts, directories,
    /// or missing files.
    pub fn remove_file(&mut self, path: &str) -> Result<(), VfsError> {
        let resolved = self.resolve(path)?;
        let mount_idx = resolved.mount_idx;
        if self.mounts[mount_idx].config.read_only {
            return Err(VfsError::ReadOnly(resolved.display));
        }
        if self.mounts[mount_idx]
            .dirs
            .contains_key(&resolved.relative_key)
        {
            return Err(VfsError::NotAFile(resolved.display));
        }
        let Some(removed) = self.mounts[mount_idx].files.remove(&resolved.relative_key) else {
            return Err(VfsError::NotFound(resolved.display));
        };
        self.effects.push(FileEffect {
            kind: FileEffectKind::Remove,
            path: resolved.display,
            source: None,
            bytes: removed.data.len() as u64,
        });
        Ok(())
    }

    /// Removes an empty directory.
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid paths, read-only mounts, non-empty or
    /// missing directories, or mount roots.
    pub fn remove_dir(&mut self, path: &str) -> Result<(), VfsError> {
        let resolved = self.resolve(path)?;
        let mount_idx = resolved.mount_idx;
        if self.mounts[mount_idx].config.read_only {
            return Err(VfsError::ReadOnly(resolved.display));
        }
        if resolved.relative_key.is_empty() {
            return Err(VfsError::ProtectedPath(resolved.display));
        }
        if self.mounts[mount_idx]
            .files
            .contains_key(&resolved.relative_key)
        {
            return Err(VfsError::NotADirectory(resolved.display));
        }
        if !self.mounts[mount_idx]
            .dirs
            .contains_key(&resolved.relative_key)
        {
            return Err(VfsError::NotFound(resolved.display));
        }
        let prefix = format!("{}/", resolved.relative_key);
        let has_children = self.mounts[mount_idx]
            .dirs
            .keys()
            .any(|key| key.starts_with(&prefix))
            || self.mounts[mount_idx]
                .files
                .keys()
                .any(|key| key.starts_with(&prefix));
        if has_children {
            return Err(VfsError::DirectoryNotEmpty(resolved.display));
        }
        self.mounts[mount_idx].dirs.remove(&resolved.relative_key);
        self.effects.push(FileEffect {
            kind: FileEffectKind::Remove,
            path: resolved.display,
            source: None,
            bytes: 0,
        });
        Ok(())
    }

    /// Copies a file, optionally overwriting the destination.
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid paths, missing source, read-only
    /// destination mount, existing destination without `overwrite`, or quota
    /// violations.
    pub fn copy_file(
        &mut self,
        source: &str,
        destination: &str,
        overwrite: bool,
    ) -> Result<(), VfsError> {
        let data = self.read(source)?;
        let dest_resolved = self.resolve(destination)?;
        if !overwrite && self.exists(destination).unwrap_or(false) {
            return Err(VfsError::AlreadyExists(dest_resolved.display));
        }
        let before = self.mounts[dest_resolved.mount_idx]
            .files
            .contains_key(&dest_resolved.relative_key);
        if before && !overwrite {
            return Err(VfsError::AlreadyExists(dest_resolved.display));
        }
        let source_display = self.resolve(source)?.display;
        self.write(destination, &data, false)?;
        self.effects.push(FileEffect {
            kind: FileEffectKind::Copy,
            path: destination.to_string(),
            source: Some(source_display),
            bytes: data.len() as u64,
        });
        Ok(())
    }

    /// Renames/moves a file or directory.
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid paths, read-only mounts, missing source,
    /// existing destination, or quota violations.
    pub fn rename(&mut self, old_path: &str, new_path: &str) -> Result<(), VfsError> {
        let old = self.resolve(old_path)?;
        let new = self.resolve(new_path)?;
        if self.mounts[old.mount_idx].config.read_only
            || self.mounts[new.mount_idx].config.read_only
        {
            return Err(VfsError::ReadOnly(old.display));
        }
        if old.mount_idx != new.mount_idx {
            return Err(VfsError::InvalidPath(
                "cross-mount rename is not supported".to_string(),
            ));
        }
        if old.relative_key.is_empty() {
            return Err(VfsError::ProtectedPath(old.display));
        }
        let mount = &self.mounts[old.mount_idx];
        let is_file = mount.files.contains_key(&old.relative_key);
        let is_dir = mount.dirs.contains_key(&old.relative_key);
        if !is_file && !is_dir {
            return Err(VfsError::NotFound(old.display));
        }
        if mount.files.contains_key(&new.relative_key) || mount.dirs.contains_key(&new.relative_key)
        {
            return Err(VfsError::AlreadyExists(new.display));
        }
        self.require_parent_dir(new.mount_idx, &new)?;
        let mount_idx = old.mount_idx;
        if is_file {
            let mut file = self.mounts[mount_idx]
                .files
                .remove(&old.relative_key)
                .ok_or_else(|| VfsError::NotFound(old.display.clone()))?;
            file.display = new.relative_display.clone();
            self.mounts[mount_idx]
                .files
                .insert(new.relative_key.clone(), file);
        } else {
            let old_prefix = format!("{}/", old.relative_key);
            let moved_dirs: Vec<(String, String)> = self.mounts[mount_idx]
                .dirs
                .iter()
                .filter(|(key, _)| *key == &old.relative_key || key.starts_with(&old_prefix))
                .map(|(key, display)| (key.clone(), display.clone()))
                .collect();
            for (key, _display) in &moved_dirs {
                self.mounts[mount_idx].dirs.remove(key);
            }
            for (key, display) in moved_dirs {
                let suffix = key.strip_prefix(&old.relative_key).unwrap_or("");
                let new_key = format!("{}{}", new.relative_key, suffix);
                let new_display = if suffix.is_empty() {
                    new.relative_display.clone()
                } else {
                    format!("{}{}", new.relative_display, suffix)
                };
                let _ = display;
                self.mounts[mount_idx].dirs.insert(new_key, new_display);
            }
            let old_file_prefix = format!("{}/", old.relative_key);
            let moved_files: Vec<(String, FileEntry)> = self.mounts[mount_idx]
                .files
                .iter()
                .filter(|(key, _)| key.starts_with(&old_file_prefix))
                .map(|(key, file)| (key.clone(), file.clone()))
                .collect();
            for (key, _) in &moved_files {
                self.mounts[mount_idx].files.remove(key);
            }
            for (key, mut file) in moved_files {
                let suffix = key.strip_prefix(&old.relative_key).unwrap_or("");
                let new_key = format!("{}{}", new.relative_key, suffix);
                file.display = format!("{}{}", new.relative_display, suffix);
                self.mounts[mount_idx].files.insert(new_key, file);
            }
        }
        self.effects.push(FileEffect {
            kind: FileEffectKind::Rename,
            path: new.display,
            source: Some(old.display),
            bytes: 0,
        });
        Ok(())
    }

    /// Lists directory entry names (sorted, files and directories). The root
    /// of a mount lists top-level entries. Names are the last path components.
    ///
    /// # Errors
    ///
    /// Returns [`VfsError`] for invalid paths or missing/non-directory paths.
    pub fn list(&self, path: &str) -> Result<Vec<String>, VfsError> {
        let resolved = self.resolve(path)?;
        let mount = &self.mounts[resolved.mount_idx];
        if !resolved.relative_key.is_empty() && !mount.dirs.contains_key(&resolved.relative_key) {
            if mount.files.contains_key(&resolved.relative_key) {
                return Err(VfsError::NotADirectory(resolved.display));
            }
            return Err(VfsError::NotFound(resolved.display));
        }
        let prefix = if resolved.relative_key.is_empty() {
            String::new()
        } else {
            format!("{}/", resolved.relative_key)
        };
        let mut entries = Vec::new();
        for (key, display) in &mount.dirs {
            if key.is_empty() || !key.starts_with(&prefix) {
                continue;
            }
            let remainder = &key[prefix.len()..];
            if remainder.is_empty() || remainder.contains('/') {
                continue;
            }
            let name = display
                .rsplit('/')
                .next()
                .filter(|part| !part.is_empty())
                .unwrap_or(remainder);
            entries.push(name.to_string());
        }
        for (key, entry) in &mount.files {
            if !key.starts_with(&prefix) {
                continue;
            }
            let remainder = &key[prefix.len()..];
            if remainder.is_empty() || remainder.contains('/') {
                continue;
            }
            let name = entry
                .display
                .rsplit('/')
                .next()
                .filter(|part| !part.is_empty())
                .unwrap_or(remainder);
            entries.push(name.to_string());
        }
        entries.sort_by_key(|name| name.to_ascii_lowercase());
        entries.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
        Ok(entries)
    }

    fn normalize_key(&self, mount_idx: usize, relative: &str) -> String {
        if self.mounts[mount_idx].config.case_insensitive {
            relative.to_ascii_lowercase()
        } else {
            relative.to_string()
        }
    }

    fn resolve(&self, path: &str) -> Result<ResolvedPath, VfsError> {
        let resolved = self.resolve_raw(path)?;
        Ok(self.finish_resolved(resolved))
    }

    fn resolve_with_cwd(&self, path: &str) -> Result<(usize, String, String), VfsError> {
        let resolved = self.resolve_raw(path)?;
        let display = self.finish_resolved(resolved.clone()).display;
        Ok((resolved.mount_idx, resolved.joined_relative, display))
    }

    fn finish_resolved(&self, raw: RawResolved) -> ResolvedPath {
        let mount = &self.mounts[raw.mount_idx];
        let relative_key = self.normalize_key(raw.mount_idx, &raw.joined_relative);
        let display = if raw.joined_relative.is_empty() {
            mount.config.name.clone()
        } else {
            format!("{}/{}", mount.config.name, raw.joined_relative)
        };
        ResolvedPath {
            mount_idx: raw.mount_idx,
            relative_key,
            relative_display: raw.joined_relative,
            display,
        }
    }

    fn resolve_raw(&self, path: &str) -> Result<RawResolved, VfsError> {
        if path.is_empty() {
            return Err(VfsError::InvalidPath("empty path".to_string()));
        }
        if path.len() > MAX_PATH_BYTES {
            return Err(VfsError::InvalidPath("path is too long".to_string()));
        }
        if path.contains('\0') {
            return Err(VfsError::InvalidPath("NUL byte in path".to_string()));
        }
        let normalized = path.replace('\\', "/");
        if normalized.starts_with('/') {
            return Err(VfsError::InvalidPath(
                "absolute paths are not allowed".to_string(),
            ));
        }
        if normalized.starts_with("//")
            || normalized.starts_with("?/")
            || normalized.starts_with("./") && normalized.starts_with(".//")
        {
            return Err(VfsError::InvalidPath(
                "device/UNC paths are not allowed".to_string(),
            ));
        }
        if let Some((first, _)) = normalized.split_once('/')
            && first.contains(':')
        {
            return Err(VfsError::InvalidPath(
                "drive-letter paths are not allowed".to_string(),
            ));
        }
        if normalized.contains(':') {
            return Err(VfsError::InvalidPath(
                "colon (drive/stream) components are not allowed".to_string(),
            ));
        }
        let mut components = Vec::new();
        for component in normalized.split('/') {
            if component.is_empty() || component == "." {
                continue;
            }
            if component == ".." {
                return Err(VfsError::InvalidPath(
                    "'..' path traversal is not allowed".to_string(),
                ));
            }
            if component.ends_with('.') || component.ends_with(' ') {
                return Err(VfsError::InvalidPath(
                    "path components ending in '.' or space are not allowed".to_string(),
                ));
            }
            if component.chars().any(|ch| {
                ch.is_control()
                    || ('\u{202A}'..='\u{202E}').contains(&ch)
                    || ('\u{2066}'..='\u{2069}').contains(&ch)
            }) {
                return Err(VfsError::InvalidPath(
                    "control or bidirectional override characters are not allowed in paths"
                        .to_string(),
                ));
            }
            if is_reserved_device_name(component) {
                return Err(VfsError::InvalidPath(format!(
                    "reserved device name '{component}' is not allowed"
                )));
            }
            components.push(component.to_string());
        }
        if components.is_empty() {
            // Empty relative path resolves to cwd.
            let cwd = self.resolve_cwd_components()?;
            return Ok(cwd);
        }
        // Try to resolve the first component as a mount name. If not found,
        // interpret the path relative to the current working directory.
        let first_lower = components[0].to_ascii_lowercase();
        if let Some(mount_idx) = self
            .mounts
            .iter()
            .position(|mount| mount.name_key == first_lower)
        {
            let relative = components[1..].join("/");
            return Ok(RawResolved {
                mount_idx,
                joined_relative: relative,
            });
        }
        let cwd = self.resolve_cwd_components()?;
        let mount_idx = cwd.mount_idx;
        let mut joined = cwd.joined_relative;
        for component in &components {
            if !joined.is_empty() {
                joined.push('/');
            }
            joined.push_str(component);
        }
        Ok(RawResolved {
            mount_idx,
            joined_relative: joined,
        })
    }

    fn resolve_cwd_components(&self) -> Result<RawResolved, VfsError> {
        let cwd = self.cwd.replace('\\', "/");
        let mut parts = cwd.split('/').filter(|part| !part.is_empty());
        let Some(first) = parts.next() else {
            return if let Some(mount_idx) = self
                .mounts
                .iter()
                .position(|mount| mount.name_key == self.cwd.to_ascii_lowercase())
            {
                Ok(RawResolved {
                    mount_idx,
                    joined_relative: String::new(),
                })
            } else {
                Err(VfsError::MountNotFound(String::new()))
            };
        };
        let mount_idx = self
            .mounts
            .iter()
            .position(|mount| mount.name_key == first.to_ascii_lowercase())
            .ok_or_else(|| VfsError::MountNotFound(cwd.clone()))?;
        let rest: Vec<String> = parts.map(str::to_string).collect();
        let joined = rest.join("/");
        Ok(RawResolved {
            mount_idx,
            joined_relative: joined,
        })
    }

    fn require_parent_dir(
        &self,
        mount_idx: usize,
        resolved: &ResolvedPath,
    ) -> Result<(), VfsError> {
        let Some((parent, _)) = resolved.relative_display.rsplit_once('/') else {
            return Ok(());
        };
        let parent_key = self.normalize_key(mount_idx, parent);
        if self.mounts[mount_idx].dirs.contains_key(&parent_key) {
            Ok(())
        } else {
            Err(VfsError::NotFound(format!(
                "{}/{}",
                self.mounts[mount_idx].config.name, parent
            )))
        }
    }
}

#[derive(Debug, Clone)]
struct RawResolved {
    mount_idx: usize,
    joined_relative: String,
}

fn is_reserved_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}
