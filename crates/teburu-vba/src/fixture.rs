//! Synthetic `vbaProject.bin` (and optional minimal `.xlsm`) fixture builder.
//!
//! The builder creates spec-shaped MS-CFB containers with compressed
//! MS-OVBA `VBA/dir` and module streams, `PROJECT`, `PROJECTwm`, references,
//! protection fields, class/document/form modules, and alternate code pages.
//! It is intended for tests and never required by the read-only parser.

use std::fmt;
use std::io::{Cursor, Write};

use crate::compression::compress;
use crate::encoding::{encode_mbcs, encode_utf16le};
use crate::module::ModuleKind;
use crate::protection::{
    ProjectProtection, ProtectionFlags, encode_obfuscated, encode_password_hash,
};

/// Error returned while synthesizing a fixture project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixtureError {
    /// A text field cannot be represented in the configured code page.
    Encode {
        /// Code page identifier.
        codepage: u16,
        /// Field/context description.
        detail: String,
    },
    /// The builder configuration or a module definition is invalid.
    InvalidDefinition {
        /// Human-readable reason.
        detail: String,
    },
    /// The CFB writer failed.
    Cfb {
        /// Underlying I/O error text.
        detail: String,
    },
    /// The ZIP writer failed while building a minimal `.xlsm` fixture.
    Zip {
        /// Underlying ZIP error text.
        detail: String,
    },
}

impl fmt::Display for FixtureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Encode { codepage, detail } => {
                write!(
                    formatter,
                    "cannot encode fixture text in code page {codepage}: {detail}"
                )
            }
            Self::InvalidDefinition { detail } => {
                write!(formatter, "invalid fixture definition: {detail}")
            }
            Self::Cfb { detail } => write!(formatter, "failed to write CFB fixture: {detail}"),
            Self::Zip { detail } => write!(formatter, "failed to write ZIP fixture: {detail}"),
        }
    }
}

impl std::error::Error for FixtureError {}

/// Protection configuration for a synthetic fixture project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixtureProtection {
    /// Decodable `CMG=0`, `DPB=0x00`, `GC=0xFF` (visible and unprotected).
    Unprotected,
    /// Visible project with a `DPB` password value and `fVBEProtected` state.
    PasswordProtected,
    /// Protected flags plus password and visible state.
    Locked,
    /// Protected `GC` hidden state (`0x00`).
    Hidden,
    /// Explicit protection flags, visibility, and password presence.
    Custom {
        /// Protection flag bits (user/host/VBE).
        flags: ProtectionFlags,
        /// Whether the project is visible (`GC` `0xFF` vs `0x00`).
        visible: bool,
        /// Whether `DPB` carries a password rather than the no-password `0x00`.
        password_protected: bool,
    },
}

impl FixtureProtection {
    fn components(self) -> (ProtectionFlags, bool, bool) {
        match self {
            Self::Unprotected => (ProtectionFlags::default(), true, false),
            Self::PasswordProtected => (
                ProtectionFlags {
                    vbe_protected: true,
                    ..ProtectionFlags::default()
                },
                true,
                true,
            ),
            Self::Locked => (
                ProtectionFlags {
                    user_protected: true,
                    host_protected: false,
                    vbe_protected: true,
                },
                true,
                true,
            ),
            Self::Hidden => (
                ProtectionFlags {
                    vbe_protected: true,
                    ..ProtectionFlags::default()
                },
                false,
                true,
            ),
            Self::Custom {
                flags,
                visible,
                password_protected,
            } => (flags, visible, password_protected),
        }
    }
}

/// One module in a synthetic fixture project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureModule {
    /// Module name (identifier in `VBA/dir` and `PROJECT`).
    pub name: String,
    /// Stream name under the `VBA` storage (often equal to `name`).
    pub stream_name: String,
    /// Module kind.
    pub kind: ModuleKind,
    /// Module source text (encoded with the project code page).
    pub source: String,
    /// Optional module description.
    pub doc_string: Option<String>,
    /// Optional help context identifier.
    pub help_context: u32,
    /// `MODULEREADONLY` flag.
    pub read_only: bool,
    /// `MODULEPRIVATE` flag.
    pub private: bool,
    /// Optional synthetic textual UserForm designer stream (`<Form>/f`).
    pub designer: Option<String>,
    /// Leading performance-cache bytes placed before the compressed source.
    pub performance_cache: Vec<u8>,
}

impl FixtureModule {
    /// Creates a standard procedural module.
    #[must_use]
    pub fn standard(name: impl Into<String>, source: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            stream_name: name.clone(),
            name,
            kind: ModuleKind::Standard,
            source: source.into(),
            doc_string: None,
            help_context: 0,
            read_only: false,
            private: false,
            designer: None,
            performance_cache: Vec::new(),
        }
    }

    /// Creates a class module.
    #[must_use]
    pub fn class(name: impl Into<String>, source: impl Into<String>) -> Self {
        let mut module = Self::standard(name, source);
        module.kind = ModuleKind::Class;
        module
    }

    /// Creates a document module (workbook/worksheet).
    #[must_use]
    pub fn document(name: impl Into<String>, source: impl Into<String>) -> Self {
        let mut module = Self::standard(name, source);
        module.kind = ModuleKind::Document;
        module
    }

    /// Creates a UserForm/designer module with a placeholder designer storage.
    #[must_use]
    pub fn form(name: impl Into<String>, source: impl Into<String>) -> Self {
        let mut module = Self::standard(name, source);
        module.kind = ModuleKind::Form;
        module
    }

    /// Sets the module description.
    #[must_use]
    pub fn with_doc_string(mut self, doc_string: impl Into<String>) -> Self {
        self.doc_string = Some(doc_string.into());
        self
    }

    /// Sets the module help context.
    #[must_use]
    pub const fn with_help_context(mut self, help_context: u32) -> Self {
        self.help_context = help_context;
        self
    }

    /// Sets `MODULEREADONLY`.
    #[must_use]
    pub const fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Sets `MODULEPRIVATE`.
    #[must_use]
    pub const fn with_private(mut self, private: bool) -> Self {
        self.private = private;
        self
    }

    /// Sets the synthetic textual UserForm designer stream content stored in
    /// the form's `<Form>/f` CFB stream.
    #[must_use]
    pub fn with_designer(mut self, designer: impl Into<String>) -> Self {
        self.designer = Some(designer.into());
        self
    }

    /// Sets performance-cache bytes emitted before the compressed source.
    #[must_use]
    pub fn with_performance_cache(mut self, cache: impl Into<Vec<u8>>) -> Self {
        self.performance_cache = cache.into();
        self
    }

    /// Overrides the module stream name.
    #[must_use]
    pub fn with_stream_name(mut self, stream_name: impl Into<String>) -> Self {
        self.stream_name = stream_name.into();
        self
    }
}

/// Reference definition for synthetic fixtures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixtureReference {
    /// `REFERENCEREGISTERED` reference to an Automation type library.
    Registered {
        /// Reference name (written as `REFERENCENAME` when non-empty).
        name: String,
        /// LIBID string.
        libid: String,
    },
    /// `REFERENCEPROJECT` reference to another VBA project.
    Project {
        /// Referenced project name.
        name: String,
        /// Absolute project LIBID/path.
        libid_absolute: String,
        /// Relative project LIBID/path.
        libid_relative: String,
        /// Referenced project major version.
        major: u32,
        /// Referenced project minor version.
        minor: u16,
    },
    /// `REFERENCECONTROL` reference with twiddled and extended type libraries.
    Control {
        /// Reference name.
        name: String,
        /// Twiddled LIBID.
        libid_twiddled: String,
        /// Extended LIBID.
        libid_extended: String,
        /// Optional extended type library name.
        extended_name: Option<String>,
        /// Original type library GUID bytes.
        original_type_lib: [u8; 16],
        /// Extended type library cookie.
        cookie: u32,
    },
}

impl FixtureReference {
    /// Returns a standard `stdole` registered reference.
    #[must_use]
    pub fn stdole() -> Self {
        Self::Registered {
            name: "stdole".to_string(),
            libid: "*\\G{00020430-0000-0000-C000-000000000046}#2.0#0#C:\\Windows\\system32\\stdole2.tlb#OLE Automation"
                .to_string(),
        }
    }
}

/// Builder for a synthetic `vbaProject.bin`.
#[derive(Debug, Clone)]
pub struct VbaProjectBuilder {
    project_name: String,
    project_id: String,
    codepage: u16,
    sys_kind: u32,
    lcid: u32,
    lcid_invoke: u32,
    compat_version: Option<u32>,
    doc_string: Option<String>,
    help_file: Option<String>,
    help_context: u32,
    lib_flags: u32,
    version_major: u32,
    version_minor: u16,
    constants: Option<String>,
    modules: Vec<FixtureModule>,
    references: Vec<FixtureReference>,
    protection: FixtureProtection,
    password: Option<String>,
    include_protection_fields: bool,
    include_project_wm: bool,
    seed: u8,
}

impl Default for VbaProjectBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl VbaProjectBuilder {
    /// Creates a builder with project name `VBAProject`, code page 1252,
    /// Win64 syskind, and standard metadata.
    #[must_use]
    pub fn new() -> Self {
        Self {
            project_name: "VBAProject".to_string(),
            project_id: "{11111111-2222-3333-4444-555555555555}".to_string(),
            codepage: 1252,
            sys_kind: 3,
            lcid: 0x0409,
            lcid_invoke: 0x0409,
            compat_version: None,
            doc_string: None,
            help_file: None,
            help_context: 0,
            lib_flags: 0,
            version_major: 0x49B5_196B,
            version_minor: 6,
            constants: None,
            modules: Vec::new(),
            references: Vec::new(),
            protection: FixtureProtection::Unprotected,
            password: None,
            include_protection_fields: true,
            include_project_wm: true,
            seed: 2,
        }
    }

    /// Sets the project name.
    #[must_use]
    pub fn with_project_name(mut self, name: impl Into<String>) -> Self {
        self.project_name = name.into();
        self
    }

    /// Sets the project CLSID string (including braces).
    #[must_use]
    pub fn with_project_id(mut self, id: impl Into<String>) -> Self {
        self.project_id = id.into();
        self
    }

    /// Sets the project code page identifier.
    #[must_use]
    pub const fn with_codepage(mut self, codepage: u16) -> Self {
        self.codepage = codepage;
        self
    }

    /// Sets `PROJECTSYSKIND` (`0` Win16, `1` Win32, `2` Mac, `3` Win64).
    #[must_use]
    pub const fn with_sys_kind(mut self, sys_kind: u32) -> Self {
        self.sys_kind = sys_kind;
        self
    }

    /// Sets `PROJECTLCID` and `PROJECTLCIDINVOKE`.
    #[must_use]
    pub const fn with_lcid(mut self, lcid: u32) -> Self {
        self.lcid = lcid;
        self.lcid_invoke = lcid;
        self
    }

    /// Sets the optional `PROJECTCOMPATVERSION` value.
    #[must_use]
    pub const fn with_compat_version(mut self, compat_version: u32) -> Self {
        self.compat_version = Some(compat_version);
        self
    }

    /// Sets the project description.
    #[must_use]
    pub fn with_doc_string(mut self, doc_string: impl Into<String>) -> Self {
        self.doc_string = Some(doc_string.into());
        self
    }

    /// Sets `PROJECTHELPFILEPATH`.
    #[must_use]
    pub fn with_help_file(mut self, path: impl Into<String>) -> Self {
        self.help_file = Some(path.into());
        self
    }

    /// Sets `PROJECTHELPCONTEXT`.
    #[must_use]
    pub const fn with_help_context(mut self, help_context: u32) -> Self {
        self.help_context = help_context;
        self
    }

    /// Sets `PROJECTCONSTANTS` compilation constants.
    #[must_use]
    pub fn with_constants(mut self, constants: impl Into<String>) -> Self {
        self.constants = Some(constants.into());
        self
    }

    /// Sets project protection state.
    #[must_use]
    pub const fn with_protection(mut self, protection: FixtureProtection) -> Self {
        self.protection = protection;
        self
    }

    /// Supplies the password used to build a real MS-OVBA password hash
    /// (`DPB`) in synthetic fixture projects.
    #[must_use]
    pub fn with_password(mut self, password: impl Into<String>) -> Self {
        self.password = Some(password.into());
        self
    }

    /// Omits CMG/DPB/GC lines from `PROJECT` (parser treats this as
    /// unprotected with default visibility).
    #[must_use]
    pub const fn without_protection_fields(mut self) -> Self {
        self.include_protection_fields = false;
        self
    }

    /// Omits the optional `PROJECTwm` stream.
    #[must_use]
    pub const fn without_project_wm(mut self) -> Self {
        self.include_project_wm = false;
        self
    }

    /// Sets the obfuscation seed used for protection fields.
    #[must_use]
    pub const fn with_seed(mut self, seed: u8) -> Self {
        self.seed = seed;
        self
    }

    /// Adds a module definition.
    #[must_use]
    pub fn with_module(mut self, module: FixtureModule) -> Self {
        self.modules.push(module);
        self
    }

    /// Adds a module definition by mutable reference.
    pub fn add_module(&mut self, module: FixtureModule) -> &mut Self {
        self.modules.push(module);
        self
    }

    /// Adds a project reference.
    #[must_use]
    pub fn with_reference(mut self, reference: FixtureReference) -> Self {
        self.references.push(reference);
        self
    }

    /// Adds a standard `stdole` registered reference.
    #[must_use]
    pub fn with_stdole_reference(self) -> Self {
        self.with_reference(FixtureReference::stdole())
    }

    /// Builds the synthetic `vbaProject.bin` bytes.
    ///
    /// # Errors
    ///
    /// Returns [`FixtureError`] for invalid names, unencodable text, or CFB
    /// writer failures.
    pub fn build(&self) -> Result<Vec<u8>, FixtureError> {
        if self.modules.len() > usize::from(u16::MAX) {
            return Err(FixtureError::InvalidDefinition {
                detail: "too many modules for PROJECTMODULES count".to_string(),
            });
        }
        if self.project_id.is_empty() {
            return Err(FixtureError::InvalidDefinition {
                detail: "project ID must not be empty".to_string(),
            });
        }
        if self.project_name.is_empty() {
            return Err(FixtureError::InvalidDefinition {
                detail: "project name must not be empty".to_string(),
            });
        }
        let mut stream_names = std::collections::BTreeSet::new();
        stream_names.insert("dir".to_string());
        for module in &self.modules {
            validate_name("module name", &module.name)?;
            validate_name("module stream name", &module.stream_name)?;
            if !stream_names.insert(module.stream_name.to_ascii_lowercase()) {
                return Err(FixtureError::InvalidDefinition {
                    detail: format!("duplicate module stream name '{}'", module.stream_name),
                });
            }
        }

        let codepage = self.codepage;
        let dir_bytes = self.build_dir()?;
        let dir_compressed = compress(&dir_bytes);
        let project_bytes =
            encode_mbcs(codepage, &self.build_project_text()?).map_err(|error| {
                FixtureError::Encode {
                    codepage,
                    detail: format!("PROJECT: {error}"),
                }
            })?;
        let project_wm_bytes = if self.include_project_wm {
            Some(self.build_project_wm()?)
        } else {
            None
        };

        let mut module_streams = Vec::with_capacity(self.modules.len());
        for module in &self.modules {
            let source_bytes =
                encode_mbcs(codepage, &module.source).map_err(|error| FixtureError::Encode {
                    codepage,
                    detail: format!("module '{}' source: {error}", module.name),
                })?;
            let compressed_source = compress(&source_bytes);
            let mut stream =
                Vec::with_capacity(module.performance_cache.len() + compressed_source.len());
            stream.extend_from_slice(&module.performance_cache);
            stream.extend_from_slice(&compressed_source);
            module_streams.push((module.stream_name.clone(), stream));
        }

        let mut compound =
            cfb::CompoundFile::create_with_version(cfb::Version::V3, Cursor::new(Vec::new()))
                .map_err(|error| FixtureError::Cfb {
                    detail: error.to_string(),
                })?;
        write_cfb_stream(&mut compound, "/PROJECT", &project_bytes)?;
        if let Some(wm) = project_wm_bytes.as_deref() {
            write_cfb_stream(&mut compound, "/PROJECTwm", wm)?;
        }
        compound
            .create_storage("/VBA")
            .map_err(|error| FixtureError::Cfb {
                detail: error.to_string(),
            })?;
        write_cfb_stream(&mut compound, "/VBA/dir", &dir_compressed)?;
        for (stream_name, bytes) in &module_streams {
            let path = format!("/VBA/{stream_name}");
            write_cfb_stream(&mut compound, &path, bytes)?;
        }
        for module in &self.modules {
            if module.kind == ModuleKind::Form {
                let storage_path = format!("/{}", module.name);
                compound
                    .create_storage(&storage_path)
                    .map_err(|error| FixtureError::Cfb {
                        detail: error.to_string(),
                    })?;
                let stream_path = format!("/{}/f", module.name);
                let stream_bytes = module.designer.as_deref().map_or_else(
                    || b"UserForm designer placeholder (fixture)".to_vec(),
                    |designer| designer.as_bytes().to_vec(),
                );
                write_cfb_stream(&mut compound, &stream_path, &stream_bytes)?;
            }
        }
        compound.flush().map_err(|error| FixtureError::Cfb {
            detail: error.to_string(),
        })?;
        let cursor = compound.into_inner();
        let mut bytes = cursor.into_inner();
        normalize_cfb_timestamps(&mut bytes)?;
        Ok(bytes)
    }

    /// Builds a minimal valid macro-enabled `.xlsm` package containing this
    /// project's `xl/vbaProject.bin` part.
    ///
    /// Requires the crate's `fixtures` feature.
    ///
    /// # Errors
    ///
    /// Returns [`FixtureError`] if the project or ZIP package cannot be built.
    #[cfg(feature = "fixtures")]
    pub fn build_xlsm(&self) -> Result<Vec<u8>, FixtureError> {
        let project = self.build()?;
        build_minimal_xlsm(&project)
    }

    fn build_project_text(&self) -> Result<String, FixtureError> {
        let mut lines = Vec::new();
        lines.push(format!("ID=\"{}\"", self.project_id));
        for module in &self.modules {
            if module.kind == ModuleKind::Document {
                lines.push(format!("Document={}/&H00000000", module.name));
            }
        }
        for module in &self.modules {
            if module.kind != ModuleKind::Document {
                lines.push(format!("Module={}", module.name));
            }
        }
        for module in &self.modules {
            if module.kind == ModuleKind::Form {
                lines.push("Package=\"{AC9F2F90-E877-11CE-9F68-00AA00574A4F}\"".to_string());
                lines.push(format!("BaseClass={}", module.name));
            }
        }
        if let Some(help_file) = &self.help_file {
            lines.push(format!("HelpFile=\"{}\"", escape_project_value(help_file)));
        }
        lines.push(format!(
            "Name=\"{}\"",
            escape_project_value(&self.project_name)
        ));
        lines.push(format!("HelpContextID=\"{}\"", self.help_context));
        if let Some(doc_string) = &self.doc_string {
            lines.push(format!(
                "Description=\"{}\"",
                escape_project_value(doc_string)
            ));
        }
        lines.push("VersionCompatible32=\"393222000\"".to_string());
        if self.include_protection_fields {
            let (flags, visible, password_protected) = self.protection.components();
            let cmg =
                encode_obfuscated(&flags.to_word().to_le_bytes(), &self.project_id, self.seed);
            let dpb_data: Vec<u8> = if password_protected {
                if let Some(password) = &self.password {
                    let password_bytes = encode_mbcs(self.codepage, password).map_err(|error| {
                        FixtureError::Encode {
                            codepage: self.codepage,
                            detail: format!("project password: {error}"),
                        }
                    })?;
                    let key = [0x11, 0x22, 0x33, self.seed];
                    encode_password_hash(&password_bytes, key).to_vec()
                } else {
                    b"fixture-password\0".to_vec()
                }
            } else {
                vec![0]
            };
            let dpb = encode_obfuscated(&dpb_data, &self.project_id, self.seed);
            let gc = encode_obfuscated(
                &[if visible { 0xFF } else { 0x00 }],
                &self.project_id,
                self.seed,
            );
            lines.push(format!("CMG=\"{cmg}\""));
            lines.push(format!("DPB=\"{dpb}\""));
            lines.push(format!("GC=\"{gc}\""));
        }
        lines.push(String::new());
        lines.push("[Host Extender Info]".to_string());
        lines.push("&H00000001={3832D640-CF90-11CF-8E43-00A0C911005A};VBE;&H00000000".to_string());
        lines.push(String::new());
        lines.push("[Workspace]".to_string());
        for module in &self.modules {
            lines.push(format!("{}=0, 0, 0, 0, C", module.name));
        }
        Ok(lines.join("\r\n"))
    }

    fn build_project_wm(&self) -> Result<Vec<u8>, FixtureError> {
        let mut bytes = Vec::new();
        for module in &self.modules {
            let mbcs =
                encode_mbcs(self.codepage, &module.name).map_err(|error| FixtureError::Encode {
                    codepage: self.codepage,
                    detail: format!("PROJECTwm name '{}': {error}", module.name),
                })?;
            bytes.extend_from_slice(&mbcs);
            bytes.push(0);
            bytes.extend_from_slice(&encode_utf16le(&module.name));
            bytes.extend_from_slice(&0u16.to_le_bytes());
        }
        Ok(bytes)
    }

    fn build_dir(&self) -> Result<Vec<u8>, FixtureError> {
        let mut bytes = Vec::new();
        write_fixed_u32_record(&mut bytes, 0x0001, self.sys_kind);
        if let Some(compat) = self.compat_version {
            write_fixed_u32_record(&mut bytes, 0x004A, compat);
        }
        write_fixed_u32_record(&mut bytes, 0x0002, self.lcid);
        write_fixed_u32_record(&mut bytes, 0x0014, self.lcid_invoke);
        write_fixed_record(&mut bytes, 0x0003, &self.codepage.to_le_bytes());
        write_mbcs_string_record(&mut bytes, 0x0004, &self.project_name, self.codepage)?;
        write_text_pair_record(
            &mut bytes,
            0x0005,
            0x0040,
            self.doc_string.as_deref().unwrap_or(""),
            self.codepage,
        )?;
        write_help_file_record(
            &mut bytes,
            self.help_file.as_deref().unwrap_or(""),
            self.codepage,
        )?;
        write_fixed_u32_record(&mut bytes, 0x0007, self.help_context);
        write_fixed_u32_record(&mut bytes, 0x0008, self.lib_flags);
        bytes.extend_from_slice(&0x0009u16.to_le_bytes());
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&self.version_major.to_le_bytes());
        bytes.extend_from_slice(&self.version_minor.to_le_bytes());
        if let Some(constants) = &self.constants {
            write_text_pair_record(&mut bytes, 0x000C, 0x003C, constants, self.codepage)?;
        }

        for reference in &self.references {
            write_reference(&mut bytes, reference, self.codepage)?;
        }

        bytes.extend_from_slice(&0x000Fu16.to_le_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(
            &u16::try_from(self.modules.len())
                .unwrap_or(u16::MAX)
                .to_le_bytes(),
        );
        write_fixed_record(&mut bytes, 0x0013, &0xFFFFu16.to_le_bytes());

        for module in &self.modules {
            write_mbcs_string_record(&mut bytes, 0x0019, &module.name, self.codepage)?;
            write_unicode_string_record(&mut bytes, 0x0047, &module.name)?;
            let stream_mbcs = encode_mbcs(self.codepage, &module.stream_name).map_err(|error| {
                FixtureError::Encode {
                    codepage: self.codepage,
                    detail: format!("stream name '{}': {error}", module.stream_name),
                }
            })?;
            bytes.extend_from_slice(&0x001Au16.to_le_bytes());
            bytes.extend_from_slice(&(stream_mbcs.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&stream_mbcs);
            bytes.extend_from_slice(&0x0032u16.to_le_bytes());
            let stream_unicode = encode_utf16le(&module.stream_name);
            bytes.extend_from_slice(&(stream_unicode.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&stream_unicode);
            write_text_pair_record(
                &mut bytes,
                0x001C,
                0x0048,
                module.doc_string.as_deref().unwrap_or(""),
                self.codepage,
            )?;
            write_fixed_u32_record(
                &mut bytes,
                0x0031,
                u32::try_from(module.performance_cache.len()).unwrap_or(u32::MAX),
            );
            write_fixed_u32_record(&mut bytes, 0x001E, module.help_context);
            write_fixed_record(&mut bytes, 0x002C, &0xFFFFu16.to_le_bytes());
            let type_id: u16 = if module.kind == ModuleKind::Standard {
                0x0021
            } else {
                0x0022
            };
            bytes.extend_from_slice(&type_id.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
            if module.read_only {
                bytes.extend_from_slice(&0x0025u16.to_le_bytes());
                bytes.extend_from_slice(&0u32.to_le_bytes());
            }
            if module.private {
                bytes.extend_from_slice(&0x0028u16.to_le_bytes());
                bytes.extend_from_slice(&0u32.to_le_bytes());
            }
            bytes.extend_from_slice(&0x002Bu16.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        bytes.extend_from_slice(&0x0010u16.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        Ok(bytes)
    }
}

fn validate_name(kind: &str, name: &str) -> Result<(), FixtureError> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name == "."
        || name == ".."
    {
        return Err(FixtureError::InvalidDefinition {
            detail: format!("invalid {kind} {name:?}"),
        });
    }
    Ok(())
}

fn escape_project_value(value: &str) -> String {
    value.replace('"', "\"\"")
}

/// Rewrites CFB directory-entry creation/modified timestamps to a fixed value
/// so synthetic fixture bytes are deterministic across runs and platforms.
///
/// The `cfb` writer stamps root/storage entries with `SystemTime::now()`;
/// normalization happens after serialization so no clock value survives in the
/// fixture. Only directory-entry timestamps are touched.
fn normalize_cfb_timestamps(bytes: &mut [u8]) -> Result<(), FixtureError> {
    const FREESECT: u32 = 0xFFFF_FFFF;
    const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
    const FIXED_FILETIME: u64 = 116_444_736_000_000_000; // 1970-01-01T00:00:00Z

    let cfb_err = |detail: &str| FixtureError::Cfb {
        detail: detail.to_owned(),
    };
    if bytes.len() < 512 {
        return Err(cfb_err("CFB output is shorter than a header"));
    }
    let sector_shift = u16::from_le_bytes([bytes[30], bytes[31]]) as usize;
    if !(9..=12).contains(&sector_shift) {
        return Err(cfb_err("unsupported CFB sector shift"));
    }
    let sector_size = 1usize << sector_shift;
    let sector_count = (bytes.len() - sector_size) / sector_size;
    let sector_offset = |sector: u32| -> Result<usize, FixtureError> {
        let index = sector as usize;
        if index >= sector_count {
            return Err(cfb_err("CFB sector index out of range"));
        }
        Ok((index + 1) * sector_size)
    };
    let num_fat_sectors = u32::from_le_bytes([bytes[44], bytes[45], bytes[46], bytes[47]]) as usize;
    let first_dir_sector = u32::from_le_bytes([bytes[48], bytes[49], bytes[50], bytes[51]]);
    let mut fat_sectors = Vec::with_capacity(num_fat_sectors);
    for index in 0..109 {
        if fat_sectors.len() >= num_fat_sectors {
            break;
        }
        let offset = 76 + index * 4;
        let sector = u32::from_le_bytes([
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ]);
        if sector != FREESECT {
            fat_sectors.push(sector);
        }
    }
    if fat_sectors.len() < num_fat_sectors {
        return Err(cfb_err("CFB header DIFAT is missing FAT sectors"));
    }
    let mut fat = Vec::with_capacity(num_fat_sectors * (sector_size / 4));
    for sector in fat_sectors {
        let offset = sector_offset(sector)?;
        let chunk = &bytes[offset..offset + sector_size];
        for entry in chunk.as_chunks::<4>().0 {
            fat.push(u32::from_le_bytes(*entry));
        }
    }
    let mut directory_sector = first_dir_sector;
    let mut visited = 0usize;
    while directory_sector != ENDOFCHAIN && directory_sector != FREESECT {
        if visited > sector_count {
            return Err(cfb_err("CFB directory chain contains a cycle"));
        }
        visited += 1;
        let offset = sector_offset(directory_sector)?;
        let chunk = &mut bytes[offset..offset + sector_size];
        for entry in chunk.as_chunks_mut::<128>().0 {
            if entry.iter().all(|byte| *byte == 0) {
                continue;
            }
            entry[100..108].copy_from_slice(&FIXED_FILETIME.to_le_bytes());
            entry[108..116].copy_from_slice(&FIXED_FILETIME.to_le_bytes());
        }
        let next = fat
            .get(directory_sector as usize)
            .copied()
            .ok_or_else(|| cfb_err("CFB FAT entry missing for directory sector"))?;
        directory_sector = next;
    }
    Ok(())
}

fn write_cfb_stream(
    compound: &mut cfb::CompoundFile<Cursor<Vec<u8>>>,
    path: &str,
    bytes: &[u8],
) -> Result<(), FixtureError> {
    let parent = parent_path(path);
    if parent != "/" {
        compound
            .create_storage_all(parent)
            .map_err(|error| FixtureError::Cfb {
                detail: error.to_string(),
            })?;
    }
    let mut stream = compound
        .create_stream(path)
        .map_err(|error| FixtureError::Cfb {
            detail: error.to_string(),
        })?;
    stream.write_all(bytes).map_err(|error| FixtureError::Cfb {
        detail: error.to_string(),
    })?;
    stream.flush().map_err(|error| FixtureError::Cfb {
        detail: error.to_string(),
    })?;
    Ok(())
}

fn parent_path(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(index) => &path[..index],
    }
}

fn write_fixed_record(bytes: &mut Vec<u8>, id: u16, data: &[u8]) {
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(data);
}

fn write_fixed_u32_record(bytes: &mut Vec<u8>, id: u16, value: u32) {
    write_fixed_record(bytes, id, &value.to_le_bytes());
}

fn write_mbcs_string_record(
    bytes: &mut Vec<u8>,
    id: u16,
    text: &str,
    codepage: u16,
) -> Result<(), FixtureError> {
    let encoded = encode_mbcs(codepage, text).map_err(|error| FixtureError::Encode {
        codepage,
        detail: format!("{text:?}: {error}"),
    })?;
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&encoded);
    Ok(())
}

fn write_unicode_string_record(
    bytes: &mut Vec<u8>,
    id: u16,
    text: &str,
) -> Result<(), FixtureError> {
    let encoded = encode_utf16le(text);
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&encoded);
    Ok(())
}

fn write_text_pair_record(
    bytes: &mut Vec<u8>,
    id: u16,
    reserved: u16,
    text: &str,
    codepage: u16,
) -> Result<(), FixtureError> {
    let mbcs = encode_mbcs(codepage, text).map_err(|error| FixtureError::Encode {
        codepage,
        detail: format!("{text:?}: {error}"),
    })?;
    let unicode = encode_utf16le(text);
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(&(mbcs.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&mbcs);
    bytes.extend_from_slice(&reserved.to_le_bytes());
    bytes.extend_from_slice(&(unicode.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&unicode);
    Ok(())
}

fn write_help_file_record(
    bytes: &mut Vec<u8>,
    text: &str,
    codepage: u16,
) -> Result<(), FixtureError> {
    let mbcs = encode_mbcs(codepage, text).map_err(|error| FixtureError::Encode {
        codepage,
        detail: format!("help file {text:?}: {error}"),
    })?;
    bytes.extend_from_slice(&0x0006u16.to_le_bytes());
    bytes.extend_from_slice(&(mbcs.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&mbcs);
    bytes.extend_from_slice(&0x003Du16.to_le_bytes());
    bytes.extend_from_slice(&(mbcs.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&mbcs);
    Ok(())
}

fn write_reference(
    bytes: &mut Vec<u8>,
    reference: &FixtureReference,
    codepage: u16,
) -> Result<(), FixtureError> {
    let name = match reference {
        FixtureReference::Registered { name, .. }
        | FixtureReference::Project { name, .. }
        | FixtureReference::Control { name, .. } => name,
    };
    if !name.is_empty() {
        write_reference_name(bytes, name, codepage)?;
    }
    match reference {
        FixtureReference::Registered { libid, .. } => {
            let libid = encode_mbcs(codepage, libid).map_err(|error| FixtureError::Encode {
                codepage,
                detail: format!("libid {libid:?}: {error}"),
            })?;
            let mut body = Vec::new();
            body.extend_from_slice(&(libid.len() as u32).to_le_bytes());
            body.extend_from_slice(&libid);
            body.extend_from_slice(&0u32.to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes());
            bytes.extend_from_slice(&0x000Du16.to_le_bytes());
            bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&body);
        }
        FixtureReference::Project {
            libid_absolute,
            libid_relative,
            major,
            minor,
            ..
        } => {
            let absolute =
                encode_mbcs(codepage, libid_absolute).map_err(|error| FixtureError::Encode {
                    codepage,
                    detail: format!("absolute libid {libid_absolute:?}: {error}"),
                })?;
            let relative =
                encode_mbcs(codepage, libid_relative).map_err(|error| FixtureError::Encode {
                    codepage,
                    detail: format!("relative libid {libid_relative:?}: {error}"),
                })?;
            let mut body = Vec::new();
            body.extend_from_slice(&(absolute.len() as u32).to_le_bytes());
            body.extend_from_slice(&absolute);
            body.extend_from_slice(&(relative.len() as u32).to_le_bytes());
            body.extend_from_slice(&relative);
            body.extend_from_slice(&major.to_le_bytes());
            body.extend_from_slice(&minor.to_le_bytes());
            bytes.extend_from_slice(&0x000Eu16.to_le_bytes());
            bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&body);
        }
        FixtureReference::Control {
            libid_twiddled,
            libid_extended,
            extended_name,
            original_type_lib,
            cookie,
            ..
        } => {
            let twiddled =
                encode_mbcs(codepage, libid_twiddled).map_err(|error| FixtureError::Encode {
                    codepage,
                    detail: format!("twiddled libid {libid_twiddled:?}: {error}"),
                })?;
            let mut twiddled_body = Vec::new();
            twiddled_body.extend_from_slice(&(twiddled.len() as u32).to_le_bytes());
            twiddled_body.extend_from_slice(&twiddled);
            twiddled_body.extend_from_slice(&0u32.to_le_bytes());
            twiddled_body.extend_from_slice(&0u16.to_le_bytes());
            bytes.extend_from_slice(&0x002Fu16.to_le_bytes());
            bytes.extend_from_slice(&(twiddled_body.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&twiddled_body);
            if let Some(extended_name) = extended_name {
                write_reference_name(bytes, extended_name, codepage)?;
            }
            bytes.extend_from_slice(&0x0030u16.to_le_bytes());
            let extended =
                encode_mbcs(codepage, libid_extended).map_err(|error| FixtureError::Encode {
                    codepage,
                    detail: format!("extended libid {libid_extended:?}: {error}"),
                })?;
            let mut extended_body = Vec::new();
            extended_body.extend_from_slice(&(extended.len() as u32).to_le_bytes());
            extended_body.extend_from_slice(&extended);
            extended_body.extend_from_slice(&0u32.to_le_bytes());
            extended_body.extend_from_slice(&0u16.to_le_bytes());
            extended_body.extend_from_slice(original_type_lib);
            extended_body.extend_from_slice(&cookie.to_le_bytes());
            bytes.extend_from_slice(&(extended_body.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&extended_body);
        }
    }
    Ok(())
}

fn write_reference_name(
    bytes: &mut Vec<u8>,
    name: &str,
    codepage: u16,
) -> Result<(), FixtureError> {
    write_text_pair_record(bytes, 0x0016, 0x003E, name, codepage)
}

/// Builds a minimal macro-enabled `.xlsm` package wrapping `vbaProject.bin`.
///
/// The package includes `[Content_Types].xml`, root and workbook
/// relationships, `xl/workbook.xml`, a minimal worksheet, and
/// `xl/vbaProject.bin` stored verbatim. Requires the crate's `fixtures`
/// feature.
///
/// # Errors
///
/// Returns [`FixtureError`] if the ZIP writer fails.
#[cfg(feature = "fixtures")]
pub fn build_minimal_xlsm(vba_project: &[u8]) -> Result<Vec<u8>, FixtureError> {
    use zip::write::SimpleFileOptions;

    let content_types = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
        "<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>",
        "<Default Extension=\"xml\" ContentType=\"application/xml\"/>",
        "<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.ms-excel.sheet.macroEnabled.main+xml\"/>",
        "<Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>",
        "<Override PartName=\"/xl/vbaProject.bin\" ContentType=\"application/vnd.ms-office.vbaProject\"/>",
        "</Types>"
    );
    let root_rels = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
        "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>",
        "</Relationships>"
    );
    let workbook = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" ",
        "xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">",
        "<sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>",
        "</workbook>"
    );
    let workbook_rels = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
        "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>",
        "<Relationship Id=\"rId2\" Type=\"http://schemas.microsoft.com/office/2006/relationships/vbaProject\" Target=\"vbaProject.bin\"/>",
        "</Relationships>"
    );
    let worksheet = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>",
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
        "<sheetData/></worksheet>"
    );

    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let cursor = Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(cursor);
    let entries: [(&str, &[u8]); 6] = [
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", worksheet.as_bytes()),
        ("xl/vbaProject.bin", vba_project),
    ];
    for (name, bytes) in entries {
        writer
            .start_file(name, options)
            .map_err(|error| FixtureError::Zip {
                detail: error.to_string(),
            })?;
        writer.write_all(bytes).map_err(|error| FixtureError::Zip {
            detail: error.to_string(),
        })?;
    }
    let cursor = writer.finish().map_err(|error| FixtureError::Zip {
        detail: error.to_string(),
    })?;
    Ok(cursor.into_inner())
}

/// Returns a default unprotected `ProjectProtection` used for fixture tests.
#[must_use]
pub fn unprotected_state() -> ProjectProtection {
    ProjectProtection::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::VbaProject;

    #[test]
    fn minimal_project_roundtrips() {
        let bytes = VbaProjectBuilder::new()
            .with_module(FixtureModule::standard(
                "Module1",
                "Attribute VB_Name = \"Module1\"\r\nOption Explicit\r\nPublic Sub Hello()\r\nEnd Sub\r\n",
            ))
            .build()
            .expect("fixture builds");
        let project = VbaProject::parse(&bytes).expect("fixture parses");
        assert_eq!(project.metadata().name.as_deref(), Some("VBAProject"));
        assert_eq!(project.metadata().codepage, 1252);
        assert_eq!(project.modules().len(), 1);
        let module = project.module("Module1").expect("module");
        assert_eq!(module.kind, ModuleKind::Standard);
        assert_eq!(module.header.vb_name.as_deref(), Some("Module1"));
        assert!(module.header.options.explicit);
        assert_eq!(module.procedures.len(), 1);
        assert_eq!(module.procedures[0].name, "Hello");
        assert_eq!(project.name_maps().len(), 1);
        assert!(!project.is_protected());
        assert!(project.ensure_executable().is_ok());
    }
}
