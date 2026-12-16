//! Top-level read-only VBA project parser and metadata model.

use std::collections::BTreeSet;
use std::fmt;

use teburu_core::Limits;

use crate::compression::decompress;
use crate::container::{
    DIR_STREAM, PROJECT_STREAM, PROJECT_WM_STREAM, StreamInfo, VBA_STORAGE, VbaContainer,
};
use crate::dir::{DirModuleType, ProjectVersion, Reference, parse_dir_stream};
use crate::encoding::{decode_mbcs, encode_mbcs};
use crate::error::{VbaError, VbaResult};
use crate::module::{
    ModuleKind, ModuleMetadata, parse_module_header, parse_procedure_declarations,
};
use crate::project_text::{NameMap, ProjectDocument, parse_project_text, parse_project_wm};
use crate::protection::{ProjectProtection, decode_protection};
use crate::warning::{VbaWarning, push_warning};

/// Project-level metadata assembled from `PROJECT`, `PROJECTwm`, and `VBA/dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectMetadata {
    /// Project name (`PROJECTNAME`/`Name=`).
    pub name: Option<String>,
    /// Project code page used to decode all MBCS text.
    pub codepage: u16,
    /// Platform code from `PROJECTSYSKIND`.
    pub sys_kind: Option<u32>,
    /// Locale identifier from `PROJECTLCID`.
    pub lcid: Option<u32>,
    /// Locale identifier from `PROJECTLCIDINVOKE`.
    pub lcid_invoke: Option<u32>,
    /// Optional compatibility version from `PROJECTCOMPATVERSION`.
    pub compat_version: Option<u32>,
    /// Help context identifier from `PROJECTHELPCONTEXT`.
    pub help_context: Option<u32>,
    /// Help file path from `PROJECTHELPFILEPATH`.
    pub help_file_path: Option<String>,
    /// Library flags from `PROJECTLIBFLAGS`.
    pub lib_flags: Option<u32>,
    /// Project major/minor version from `PROJECTVERSION`.
    pub version: Option<ProjectVersion>,
    /// Conditional compilation constants from `PROJECTCONSTANTS`.
    pub constants: Option<String>,
    /// Project CLSID from `PROJECT` `ID=`.
    pub id: Option<String>,
    /// Optional `Package=` value from `PROJECT`.
    pub package: Option<String>,
    /// Optional `BaseClass=` value from `PROJECT` (for example a UserForm).
    pub base_class: Option<String>,
    /// Optional long project description from `PROJECT`.
    pub description: Option<String>,
    /// `VersionCompatible32` value from `PROJECT`.
    pub version_compatible32: Option<String>,
    /// Document module entries from `PROJECT`.
    pub documents: Vec<ProjectDocument>,
    /// `Module=` entries from `PROJECT`.
    pub project_modules: Vec<String>,
    /// Decoded protection and visibility state.
    pub protection: ProjectProtection,
    /// Project references from `VBA/dir`.
    pub references: Vec<Reference>,
}

/// A fully parsed, read-only VBA project.
///
/// Retains the raw stream container for read-only extraction, decoded module
/// sources and metadata, and non-fatal parse warnings. No API mutates or
/// rewrites the project bytes.
#[derive(Debug, Clone)]
pub struct VbaProject {
    metadata: ProjectMetadata,
    modules: Vec<ModuleMetadata>,
    name_maps: Vec<NameMap>,
    warnings: Vec<VbaWarning>,
    container: VbaContainer,
}

/// Hook for future host-supplied project password verification.
///
/// The current slice never attempts to crack or brute-force passwords. A host
/// that implements verification can authorize execution of a protected project
/// through [`VbaProject::ensure_executable_with_verifier`]; without a
/// verifier that returns `true`, execution is rejected with
/// [`VbaError::ProtectedProject`] while parsing remains available.
pub trait ProjectPasswordVerifier {
    /// Returns whether `password` is accepted for `project`.
    fn verify_password(&self, project: &VbaProject, password: &str) -> bool;
}

impl VbaProject {
    /// Parses a `vbaProject.bin` byte slice using default [`Limits`].
    ///
    /// # Errors
    ///
    /// Returns [`VbaError`] if the CFB container, compressed streams,
    /// directory records, or `PROJECT` metadata are malformed or exceed
    /// limits.
    pub fn parse(bytes: &[u8]) -> VbaResult<Self> {
        Self::parse_with_limits(bytes, &Limits::default())
    }

    /// Parses a `vbaProject.bin` byte slice with explicit resource limits.
    ///
    /// Parsing is read-only and succeeds for protected or hidden projects;
    /// callers must invoke [`VbaProject::ensure_executable`] before executing
    /// any macro.
    ///
    /// # Errors
    ///
    /// Returns [`VbaError`] on invalid limits, malformed CFB/compressed/dir
    /// data, missing required streams, unsupported code pages, malformed
    /// module offsets, or exceeded size limits.
    pub fn parse_with_limits(bytes: &[u8], limits: &Limits) -> VbaResult<Self> {
        limits.validate()?;
        let container = VbaContainer::open(bytes, limits)?;
        let mut warnings = Vec::new();

        let dir_compressed = container
            .stream(DIR_STREAM)
            .ok_or(VbaError::MissingDirStream)?;
        let max_stream = usize::try_from(limits.max_entry_bytes).unwrap_or(usize::MAX);
        let dir_decompressed =
            decompress(dir_compressed, max_stream).map_err(|source| VbaError::Compression {
                stream: DIR_STREAM.to_string(),
                source,
            })?;
        let dir_stream = parse_dir_stream(&dir_decompressed, &mut warnings)?;
        let codepage = dir_stream.info.codepage;

        let project_bytes = container
            .stream(PROJECT_STREAM)
            .ok_or(VbaError::MissingProjectStream)?;
        let (project_raw, project_decode_errors) = decode_mbcs(codepage, project_bytes)?;
        if project_decode_errors {
            push_warning(
                &mut warnings,
                VbaWarning::new(
                    "vba.project.mbcs_decode",
                    format!(
                        "replacement characters while decoding PROJECT with code page {codepage}"
                    ),
                    None,
                ),
            );
        }
        let (project_text, project_warnings) = parse_project_text(&project_raw);
        for warning in project_warnings {
            push_warning(&mut warnings, warning);
        }

        let name_maps = match container.stream(PROJECT_WM_STREAM) {
            Some(wm_bytes) => {
                let (maps, wm_warnings) = parse_project_wm(wm_bytes, codepage)?;
                for warning in wm_warnings {
                    push_warning(&mut warnings, warning);
                }
                maps
            }
            None => Vec::new(),
        };

        let protection = decode_protection(
            project_text.id.as_deref(),
            project_text.cmg.as_deref(),
            project_text.dpb.as_deref(),
            project_text.gc.as_deref(),
        );

        let mut total_decompressed = u64::try_from(dir_decompressed.len()).unwrap_or(u64::MAX);
        check_total(total_decompressed, limits)?;

        let mut modules = Vec::with_capacity(dir_stream.modules.len());
        let mut seen_module_names = BTreeSet::new();
        for dir_module in dir_stream.modules {
            if !seen_module_names.insert(dir_module.name.to_ascii_lowercase()) {
                push_warning(
                    &mut warnings,
                    VbaWarning::new(
                        "vba.dir.duplicate_module",
                        format!("duplicate module name '{}' in VBA/dir", dir_module.name),
                        None,
                    ),
                );
            }
            let kind = classify_module(
                &dir_module.name,
                dir_module.module_type,
                &project_text,
                &container,
            );
            let stream_path = format!("{VBA_STORAGE}/{}", dir_module.stream_name);
            let compressed =
                container
                    .stream(&stream_path)
                    .ok_or_else(|| VbaError::ModuleStreamNotFound {
                        module: dir_module.name.clone(),
                        stream: dir_module.stream_name.clone(),
                    })?;
            let offset = usize::try_from(dir_module.text_offset).map_err(|_| {
                VbaError::ModuleOffsetOutOfRange {
                    module: dir_module.name.clone(),
                    offset: dir_module.text_offset,
                    len: compressed.len(),
                }
            })?;
            if offset > compressed.len() {
                return Err(VbaError::ModuleOffsetOutOfRange {
                    module: dir_module.name.clone(),
                    offset: dir_module.text_offset,
                    len: compressed.len(),
                });
            }
            let source_compressed = &compressed[offset..];
            let source_bytes = decompress(source_compressed, max_stream).map_err(|source| {
                VbaError::Compression {
                    stream: stream_path.clone(),
                    source,
                }
            })?;
            total_decompressed = total_decompressed
                .saturating_add(u64::try_from(source_bytes.len()).unwrap_or(u64::MAX));
            check_total(total_decompressed, limits)?;
            let (source, had_errors) = decode_mbcs(codepage, &source_bytes)?;
            if had_errors {
                push_warning(
                    &mut warnings,
                    VbaWarning::new(
                        "vba.module.mbcs_decode",
                        format!(
                            "replacement characters while decoding module '{}' with code page {codepage}",
                            dir_module.name
                        ),
                        None,
                    ),
                );
            }
            let header = parse_module_header(&source);
            let procedures = parse_procedure_declarations(&source);
            modules.push(ModuleMetadata {
                name: dir_module.name,
                stream_name: dir_module.stream_name,
                kind,
                doc_string: dir_module.doc_string,
                help_context: dir_module.help_context,
                text_offset: dir_module.text_offset,
                read_only: dir_module.read_only,
                private: dir_module.private,
                source,
                header,
                procedures,
            });
        }

        let metadata = ProjectMetadata {
            name: dir_stream.info.name.clone().or(project_text.name.clone()),
            codepage,
            sys_kind: dir_stream.info.sys_kind,
            lcid: dir_stream.info.lcid,
            lcid_invoke: dir_stream.info.lcid_invoke,
            compat_version: dir_stream.info.compat_version,
            help_context: dir_stream
                .info
                .help_context
                .or(project_text.help_context_id),
            help_file_path: dir_stream.info.help_file_path.clone(),
            lib_flags: dir_stream.info.lib_flags,
            version: dir_stream.info.version,
            constants: dir_stream.info.constants.clone(),
            id: project_text.id.clone(),
            package: project_text.package.clone(),
            base_class: project_text.base_class.clone(),
            description: project_text
                .description
                .clone()
                .filter(|text| !text.is_empty())
                .or_else(|| dir_stream.info.doc_string.clone()),
            version_compatible32: project_text.version_compatible32.clone(),
            documents: project_text.documents.clone(),
            project_modules: project_text.modules.clone(),
            protection,
            references: dir_stream.references,
        };

        Ok(Self {
            metadata,
            modules,
            name_maps,
            warnings,
            container,
        })
    }

    /// Returns project-level metadata.
    #[must_use]
    pub const fn metadata(&self) -> &ProjectMetadata {
        &self.metadata
    }

    /// Returns parsed modules in `VBA/dir` order.
    #[must_use]
    pub fn modules(&self) -> &[ModuleMetadata] {
        &self.modules
    }

    /// Looks up a module by name, exact match first then ASCII
    /// case-insensitive.
    #[must_use]
    pub fn module(&self, name: &str) -> Option<&ModuleMetadata> {
        self.module_index(name).and_then(|i| self.modules.get(i))
    }

    fn module_index(&self, name: &str) -> Option<usize> {
        self.modules
            .iter()
            .position(|m| m.name == name)
            .or_else(|| {
                self.modules
                    .iter()
                    .position(|m| m.name.eq_ignore_ascii_case(name))
            })
    }

    /// Returns a sandbox copy with new decoded text for an existing module.
    /// The module identity, kind and original container bytes stay unchanged.
    ///
    /// # Errors
    ///
    /// Returns an error for a locked project, missing module or excessive source size.
    pub fn with_module_source(
        &self,
        name: &str,
        source: String,
        password: Option<&str>,
    ) -> VbaResult<Self> {
        self.ensure_executable_with_password(password)?;
        let index = self
            .module_index(name)
            .ok_or_else(|| VbaError::MissingStream {
                name: format!("VBA/{name}"),
            })?;
        let limit = crate::ParserLimits::default().max_source_bytes;
        if source.len() > limit {
            return Err(VbaError::StreamTooLarge {
                name: name.to_owned(),
                size: source.len() as u64,
                limit: limit as u64,
            });
        }
        let total = self
            .modules
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .fold(source.len() as u64, |sum, (_, m)| {
                sum.saturating_add(m.source.len() as u64)
            });
        check_total(total, &Limits::default())?;
        let mut copy = self.clone();
        let module = &mut copy.modules[index];
        module.header = parse_module_header(&source);
        module.procedures = parse_procedure_declarations(&source);
        module.source = source;
        Ok(copy)
    }

    /// Returns MBCS/UTF-16 module name mappings from `PROJECTwm`.
    #[must_use]
    pub fn name_maps(&self) -> &[NameMap] {
        &self.name_maps
    }

    /// Returns non-fatal parse warnings in deterministic order.
    #[must_use]
    pub fn warnings(&self) -> &[VbaWarning] {
        &self.warnings
    }

    /// Returns the read-only stream container view.
    #[must_use]
    pub const fn container(&self) -> &VbaContainer {
        &self.container
    }

    /// Returns metadata for all streams sorted by normalized name.
    #[must_use]
    pub fn streams(&self) -> &[StreamInfo] {
        self.container.streams()
    }

    /// Returns raw bytes of a stream by name (exact or unique
    /// ASCII-case-insensitive match).
    #[must_use]
    pub fn stream(&self, name: &str) -> Option<&[u8]> {
        self.container.stream(name)
    }

    /// Returns whether the project is protected, password-protected, hidden,
    /// or has undecodable protection fields.
    #[must_use]
    pub fn is_protected(&self) -> bool {
        self.metadata.protection.is_locked()
    }

    /// Returns `Ok(())` only when the project is visibly unprotected.
    ///
    /// # Errors
    ///
    /// Returns [`VbaError::ProtectedProject`] for protected, hidden, or
    /// undecodable-protection projects. No password cracking is attempted.
    pub fn ensure_executable(&self) -> VbaResult<()> {
        match self.metadata.protection.lock_reason() {
            Some(detail) => Err(VbaError::ProtectedProject { detail }),
            None => Ok(()),
        }
    }

    /// Verifies `password` against the project's MS-OVBA password hash using
    /// the project code page for MBCS password bytes.
    ///
    /// Returns `Ok(false)` for passwords that do not match or when the project
    /// carries no decodable password hash (for example synthetic placeholder
    /// protection fields). Never mutates project bytes and performs no
    /// cracking/brute force.
    ///
    /// # Errors
    ///
    /// Returns [`VbaError`] only for an unsupported project code page.
    pub fn verify_password(&self, password: &str) -> VbaResult<bool> {
        let Some(hash) = self.metadata.protection.password_hash.as_ref() else {
            return Ok(false);
        };
        let password_bytes = encode_mbcs(self.metadata.codepage, password)?;
        Ok(crate::protection::verify_password_hash(
            hash,
            &password_bytes,
        ))
    }

    /// Ensures execution permission using the built-in MS-OVBA password
    /// verifier. Unprotected visible projects succeed without a password; a
    /// locked project requires a matching password. Wrong/missing passwords
    /// return [`VbaError::ProtectedProject`] while preserving project bytes.
    ///
    /// # Errors
    ///
    /// Returns [`VbaError::ProtectedProject`] when the project is locked and
    /// the supplied password is absent or does not verify.
    pub fn ensure_executable_with_password(&self, password: Option<&str>) -> VbaResult<()> {
        let Some(reason) = self.metadata.protection.lock_reason() else {
            return Ok(());
        };
        if let Some(password) = password
            && self.verify_password(password)?
        {
            // A password hash alone verifies the password; visibility/protection
            // flag restrictions still apply only when no password hash exists.
            if self.metadata.protection.password_hash.is_some() {
                return Ok(());
            }
        }
        let detail = match password {
            Some(_) => format!("{reason}; password verification failed"),
            None => reason,
        };
        Err(VbaError::ProtectedProject { detail })
    }

    /// Checks execution permission using an optional host password verifier.
    ///
    /// Unprotected visible projects always succeed. For a locked project, a
    /// host-provided verifier must return `true` for the supplied password;
    /// otherwise [`VbaError::ProtectedProject`] is returned and project bytes
    /// remain untouched.
    ///
    /// # Errors
    ///
    /// Returns [`VbaError::ProtectedProject`] when the project is locked and
    /// no supplied verifier approves the supplied password.
    pub fn ensure_executable_with_verifier(
        &self,
        password: Option<&str>,
        verifier: Option<&dyn ProjectPasswordVerifier>,
    ) -> VbaResult<()> {
        let Some(reason) = self.metadata.protection.lock_reason() else {
            return Ok(());
        };
        if let (Some(password), Some(verifier)) = (password, verifier)
            && verifier.verify_password(self, password)
        {
            return Ok(());
        }
        let detail = match password {
            Some(_) => format!("{reason}; password verification failed"),
            None => reason,
        };
        Err(VbaError::ProtectedProject { detail })
    }
}

/// Built-in MS-OVBA password verifier implementing [`ProjectPasswordVerifier`].
#[derive(Debug, Clone, Copy, Default)]
pub struct MsOvbaPasswordVerifier;

impl ProjectPasswordVerifier for MsOvbaPasswordVerifier {
    fn verify_password(&self, project: &VbaProject, password: &str) -> bool {
        project.verify_password(password).unwrap_or(false)
    }
}

impl fmt::Display for VbaProject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "VBA project {:?} ({} modules, code page {})",
            self.metadata.name.as_deref().unwrap_or("VBAProject"),
            self.modules.len(),
            self.metadata.codepage
        )
    }
}

fn check_total(total: u64, limits: &Limits) -> VbaResult<()> {
    if total > limits.max_uncompressed_bytes {
        return Err(VbaError::TotalSizeExceeded {
            size: total,
            limit: limits.max_uncompressed_bytes,
        });
    }
    Ok(())
}

fn classify_module(
    name: &str,
    module_type: DirModuleType,
    project_text: &crate::project_text::ProjectText,
    container: &VbaContainer,
) -> ModuleKind {
    let is_form = project_text
        .base_class
        .as_deref()
        .is_some_and(|base| base.eq_ignore_ascii_case(name))
        || container.has_storage(name)
        || container.has_storage(&format!("{VBA_STORAGE}/{name}"));
    let is_document = project_text
        .documents
        .iter()
        .any(|document| document.name.eq_ignore_ascii_case(name));
    match module_type {
        DirModuleType::Procedural => ModuleKind::Standard,
        DirModuleType::DocumentClassDesigner => {
            if is_form {
                ModuleKind::Form
            } else if is_document {
                ModuleKind::Document
            } else {
                ModuleKind::Class
            }
        }
        DirModuleType::Unknown => {
            if is_form {
                ModuleKind::Form
            } else if is_document {
                ModuleKind::Document
            } else {
                ModuleKind::Standard
            }
        }
    }
}
