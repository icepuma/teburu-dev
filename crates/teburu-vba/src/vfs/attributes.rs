//! Attribute changes stay on the mounted file and obey mount permissions.
use super::{FileEffect, FileEffectKind, VfsError, VfsMetadata, VirtualFileSystem};

impl VirtualFileSystem {
    /// Set read-only, hidden, system and archive flags for a file.
    ///
    /// # Errors
    /// Fails on unknown bits, invalid paths, directories and read-only mounts.
    pub fn set_attributes(&mut self, path: &str, attributes: u8) -> Result<(), VfsError> {
        let target = self.resolve(path)?;
        if attributes & !39 != 0 {
            return Err(VfsError::InvalidPath("Invalid file attributes".into()));
        }
        let mount = &mut self.mounts[target.mount_idx];
        if mount.config.read_only {
            return Err(VfsError::ReadOnly(target.display));
        }
        if mount.dirs.contains_key(&target.relative_key) {
            return Err(VfsError::NotAFile(target.display));
        }
        let entry = mount
            .files
            .get_mut(&target.relative_key)
            .ok_or_else(|| VfsError::NotFound(target.display.clone()))?;
        entry.attributes = attributes;
        self.effects.push(FileEffect {
            kind: FileEffectKind::SetAttributes,
            path: target.display,
            source: None,
            bytes: 0,
        });
        Ok(())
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
                attributes: file.attributes,
                len: file.data.len() as u64,
                modified: file.modified,
                path: resolved.display,
            });
        }
        if mount.dirs.contains_key(&resolved.relative_key) {
            return Ok(VfsMetadata {
                is_dir: true,
                attributes: 16,
                len: 0,
                modified: self.clock,
                path: resolved.display,
            });
        }
        Err(VfsError::NotFound(resolved.display))
    }
}
