use super::{RawResolved, ResolvedPath, VfsError, VirtualFileSystem};

impl VirtualFileSystem {
    pub(super) fn resolve_cwd_components(&self) -> Result<RawResolved, VfsError> {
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

    pub(super) fn require_parent_dir(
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

pub(super) fn is_reserved_device_name(component: &str) -> bool {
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
