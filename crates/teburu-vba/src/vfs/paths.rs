use super::{MAX_PATH_BYTES, ResolvedPath, VfsError, VirtualFileSystem};

#[derive(Debug, Clone)]
pub(super) struct RawResolved {
    pub(super) mount_idx: usize,
    pub(super) joined_relative: String,
}

impl VirtualFileSystem {
    pub(super) fn resolve_raw(&self, path: &str) -> Result<RawResolved, VfsError> {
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
            return self.resolve_cwd_components();
        }
        // Try to resolve the first component as a mount name. If not found,
        // interpret the path relative to the current working directory.
        let first_lower = components[0].to_ascii_lowercase();
        let resolved = if let Some(mount_idx) = self
            .mounts
            .iter()
            .position(|mount| mount.name_key == first_lower)
        {
            RawResolved {
                mount_idx,
                joined_relative: components[1..].join("/"),
            }
        } else {
            let cwd = self.resolve_cwd_components()?;
            let mount_idx = cwd.mount_idx;
            let mut joined = cwd.joined_relative;
            for component in &components {
                if !joined.is_empty() {
                    joined.push('/');
                }
                joined.push_str(component);
            }
            RawResolved {
                mount_idx,
                joined_relative: joined,
            }
        };
        let mount_len = self.mounts[resolved.mount_idx].config.name.len();
        let full_len = if resolved.joined_relative.is_empty() {
            mount_len
        } else {
            mount_len
                .saturating_add(1)
                .saturating_add(resolved.joined_relative.len())
        };
        if full_len > MAX_PATH_BYTES {
            return Err(VfsError::InvalidPath("path is too long".to_string()));
        }
        Ok(resolved)
    }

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
