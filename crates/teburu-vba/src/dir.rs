//! Parser for the decompressed MS-OVBA `VBA/dir` record stream.
//!
//! The parser is structural first and decodes text afterwards, so the
//! `PROJECTCODEPAGE` record may appear in any position among the project
//! information records. Known project, reference, and module records are
//! decoded; unknown records with a standard `Id(2)/Size(4)/Data` framing are
//! skipped with a warning.

mod references;

use references::{parse_modules, parse_reference};

use crate::encoding::{decode_mbcs, decode_utf16le_lossy, encoding_for};
use crate::error::{VbaError, VbaResult};
use crate::warning::{VbaWarning, push_warning};

/// Parsed project version from `PROJECTVERSION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectVersion {
    /// Major version number.
    pub major: u32,
    /// Minor version number.
    pub minor: u16,
}

/// Version-independent project information from `VBA/dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectInfo {
    /// `PROJECTSYSKIND` platform code (`0` Win16, `1` Win32, `2` Mac, `3` Win64).
    pub sys_kind: Option<u32>,
    /// Optional `PROJECTCOMPATVERSION` value.
    pub compat_version: Option<u32>,
    /// `PROJECTLCID` locale identifier.
    pub lcid: Option<u32>,
    /// `PROJECTLCIDINVOKE` locale identifier.
    pub lcid_invoke: Option<u32>,
    /// Project code page (defaults to 1252 with a warning when absent).
    pub codepage: u16,
    /// Whether a `PROJECTCODEPAGE` record was present.
    pub codepage_present: bool,
    /// `PROJECTNAME` project name.
    pub name: Option<String>,
    /// `PROJECTDOCSTRING` description.
    pub doc_string: Option<String>,
    /// `PROJECTHELPFILEPATH` help file path.
    pub help_file_path: Option<String>,
    /// `PROJECTHELPCONTEXT` help topic identifier.
    pub help_context: Option<u32>,
    /// `PROJECTLIBFLAGS` flags.
    pub lib_flags: Option<u32>,
    /// `PROJECTVERSION` major/minor version.
    pub version: Option<ProjectVersion>,
    /// `PROJECTCONSTANTS` conditional compilation constants text.
    pub constants: Option<String>,
}

/// Module type recorded by `MODULETYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DirModuleType {
    /// `0x0021`: procedural/standard module.
    Procedural,
    /// `0x0022`: document, class, or designer module.
    DocumentClassDesigner,
    /// No valid `MODULETYPE` record was found (tolerated with a warning).
    Unknown,
}

/// Decoded `MODULE` record from `VBA/dir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirModule {
    /// Module name (Unicode field preferred when present).
    pub name: String,
    /// Module stream name within the `VBA` storage.
    pub stream_name: String,
    /// Optional module description.
    pub doc_string: Option<String>,
    /// Source byte offset within the compressed source portion
    /// (`MODULEOFFSET`, `TextOffset`).
    pub text_offset: u32,
    /// Optional help context identifier.
    pub help_context: Option<u32>,
    /// Optional module cookie.
    pub cookie: Option<u16>,
    /// Module type recorded in the directory.
    pub module_type: DirModuleType,
    /// `MODULEREADONLY` flag.
    pub read_only: bool,
    /// `MODULEPRIVATE` flag.
    pub private: bool,
}

/// Kind of reference record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReferenceKind {
    /// `REFERENCEREGISTERED` (`0x000D`): registered Automation type library.
    Registered,
    /// `REFERENCEPROJECT` (`0x000E`): external VBA project.
    Project,
    /// `REFERENCECONTROL` (`0x002F`, optionally wrapped in
    /// `REFERENCEORIGINAL` `0x0033`): twiddled/extended type library.
    Control,
}

/// Parsed LIBID reference string (`*\G{GUID}#major.minor#lcid#path#name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Libid {
    /// Complete decoded LIBID text.
    pub raw: String,
    /// GUID including braces, when parseable.
    pub guid: Option<String>,
    /// Major version, when parseable.
    pub major: Option<u32>,
    /// Minor version, when parseable.
    pub minor: Option<u32>,
    /// Locale identifier, when parseable.
    pub lcid: Option<u32>,
    /// Library path, when present and non-empty.
    pub path: Option<String>,
    /// Registered library name, when present and non-empty.
    pub reg_name: Option<String>,
}

/// Decoded project reference record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// Record kind.
    pub kind: ReferenceKind,
    /// Optional reference name from `REFERENCENAME` (`0x0016`).
    pub name: Option<String>,
    /// Optional extended type-library name inside `REFERENCECONTROL`.
    pub extended_name: Option<String>,
    /// Registered/twiddled LIBID.
    pub libid: Option<Libid>,
    /// Extended LIBID for `REFERENCECONTROL`.
    pub libid_extended: Option<Libid>,
    /// Original LIBID from an enclosing `REFERENCEORIGINAL` record.
    pub libid_original: Option<Libid>,
    /// Original type library GUID (`OriginalTypeLib`), formatted with braces.
    pub original_type_lib: Option<String>,
    /// Extended type library cookie.
    pub cookie: Option<u32>,
    /// Absolute LIBID/path for `REFERENCEPROJECT`.
    pub project_path_absolute: Option<String>,
    /// Relative LIBID/path for `REFERENCEPROJECT`.
    pub project_path_relative: Option<String>,
    /// Referenced project major version.
    pub major_version: Option<u32>,
    /// Referenced project minor version.
    pub minor_version: Option<u16>,
}

/// Complete decoded `VBA/dir` stream contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirStream {
    /// Project information records.
    pub info: ProjectInfo,
    /// Project references in stream order.
    pub references: Vec<Reference>,
    /// Module records in directory order.
    pub modules: Vec<DirModule>,
}

#[derive(Debug, Clone)]
struct RawText {
    mbcs: Vec<u8>,
    unicode: Option<Vec<u8>>,
    offset: usize,
}

#[derive(Debug, Clone, Default)]
struct RawInfo {
    sys_kind: Option<u32>,
    compat_version: Option<u32>,
    lcid: Option<u32>,
    lcid_invoke: Option<u32>,
    codepage: Option<u16>,
    name: Option<RawText>,
    doc_string: Option<RawText>,
    help_file: Option<RawText>,
    help_context: Option<u32>,
    lib_flags: Option<u32>,
    version: Option<ProjectVersion>,
    constants: Option<RawText>,
}

#[derive(Debug, Clone)]
struct RawBytes {
    bytes: Vec<u8>,
    offset: usize,
}

#[derive(Debug, Clone, Default)]
struct RawReference {
    kind: Option<ReferenceKind>,
    name: Option<RawText>,
    extended_name: Option<RawText>,
    libid: Option<RawBytes>,
    libid_extended: Option<RawBytes>,
    libid_original: Option<RawBytes>,
    original_type_lib: Option<[u8; 16]>,
    cookie: Option<u32>,
    project_absolute: Option<RawBytes>,
    project_relative: Option<RawBytes>,
    major_version: Option<u32>,
    minor_version: Option<u16>,
}

#[derive(Debug, Clone, Default)]
struct RawModule {
    offset: usize,
    name: Option<RawText>,
    stream_name: Option<RawText>,
    doc_string: Option<RawText>,
    text_offset: Option<u32>,
    help_context: Option<u32>,
    cookie: Option<u16>,
    module_type: Option<DirModuleType>,
    read_only: bool,
    private: bool,
}

fn dir_error(offset: usize, detail: impl Into<String>) -> VbaError {
    VbaError::DirParse {
        offset,
        detail: detail.into(),
    }
}

struct Reader<'a> {
    data: &'a [u8],
    position: usize,
    base: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            position: 0,
            base: 0,
        }
    }

    fn sub(data: &'a [u8], base: usize) -> Self {
        Self {
            data,
            position: 0,
            base,
        }
    }

    fn offset(&self) -> usize {
        self.base + self.position
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.position
    }

    fn peek_u16(&self) -> Option<u16> {
        if self.remaining() < 2 {
            return None;
        }
        Some(u16::from_le_bytes([
            self.data[self.position],
            self.data[self.position + 1],
        ]))
    }

    fn read_u16(&mut self) -> VbaResult<u16> {
        if self.remaining() < 2 {
            return Err(dir_error(self.offset(), "unexpected end of dir stream"));
        }
        let value = u16::from_le_bytes([self.data[self.position], self.data[self.position + 1]]);
        self.position += 2;
        Ok(value)
    }

    fn read_u32(&mut self) -> VbaResult<u32> {
        if self.remaining() < 4 {
            return Err(dir_error(self.offset(), "unexpected end of dir stream"));
        }
        let value = u32::from_le_bytes([
            self.data[self.position],
            self.data[self.position + 1],
            self.data[self.position + 2],
            self.data[self.position + 3],
        ]);
        self.position += 4;
        Ok(value)
    }

    fn read_bytes(&mut self, len: usize) -> VbaResult<&'a [u8]> {
        if len > self.remaining() {
            return Err(dir_error(
                self.offset(),
                format!(
                    "record declares {len} bytes but only {} remain",
                    self.remaining()
                ),
            ));
        }
        let start = self.position;
        self.position += len;
        Ok(&self.data[start..self.position])
    }

    fn read_vec(&mut self, len: usize) -> VbaResult<Vec<u8>> {
        Ok(self.read_bytes(len)?.to_vec())
    }

    fn read_len_vec(&mut self) -> VbaResult<(Vec<u8>, usize)> {
        let len_u32 = self.read_u32()?;
        let len = usize::try_from(len_u32)
            .map_err(|_| dir_error(self.offset(), "string length does not fit in memory"))?;
        let offset = self.offset();
        Ok((self.read_vec(len)?, offset))
    }
}

fn read_fixed_u32(reader: &mut Reader<'_>, record_offset: usize, field: &str) -> VbaResult<u32> {
    let size = reader.read_u32()?;
    if size != 4 {
        return Err(dir_error(
            record_offset,
            format!("{field} record size is {size}, expected 4"),
        ));
    }
    reader.read_u32()
}

fn read_text_pair(reader: &mut Reader<'_>, record_offset: usize) -> VbaResult<RawText> {
    let (mbcs, _) = reader.read_len_vec()?;
    let _reserved = reader.read_u16()?;
    let (unicode, _) = reader.read_len_vec()?;
    Ok(RawText {
        mbcs,
        unicode: Some(unicode),
        offset: record_offset,
    })
}

fn parse_dir_raw(
    data: &[u8],
    warnings: &mut Vec<VbaWarning>,
) -> VbaResult<(RawInfo, Vec<RawReference>, Vec<RawModule>)> {
    let mut reader = Reader::new(data);
    let mut info = RawInfo::default();
    let mut references = Vec::new();
    let mut modules = Vec::new();
    let mut pending_reference_name: Option<RawText> = None;
    let mut terminated = false;

    while reader.remaining() > 0 {
        let record_offset = reader.offset();
        let id = reader.read_u16()?;
        match id {
            0x0001 => {
                info.sys_kind = Some(read_fixed_u32(
                    &mut reader,
                    record_offset,
                    "PROJECTSYSKIND",
                )?);
            }
            0x004A => {
                info.compat_version = Some(read_fixed_u32(
                    &mut reader,
                    record_offset,
                    "PROJECTCOMPATVERSION",
                )?);
            }
            0x0002 => info.lcid = Some(read_fixed_u32(&mut reader, record_offset, "PROJECTLCID")?),
            0x0014 => {
                info.lcid_invoke = Some(read_fixed_u32(
                    &mut reader,
                    record_offset,
                    "PROJECTLCIDINVOKE",
                )?);
            }
            0x0003 => {
                let size = reader.read_u32()?;
                if size != 2 {
                    return Err(dir_error(
                        record_offset,
                        format!("PROJECTCODEPAGE size is {size}, expected 2"),
                    ));
                }
                info.codepage = Some(reader.read_u16()?);
            }
            0x0004 => {
                let (mbcs, offset) = reader.read_len_vec()?;
                info.name = Some(RawText {
                    mbcs,
                    unicode: None,
                    offset,
                });
            }
            0x0005 => info.doc_string = Some(read_text_pair(&mut reader, record_offset)?),
            0x0006 => {
                let (mbcs, offset) = reader.read_len_vec()?;
                let _reserved = reader.read_u16()?;
                let _second = reader.read_len_vec()?;
                info.help_file = Some(RawText {
                    mbcs,
                    unicode: None,
                    offset,
                });
            }
            0x0007 => {
                info.help_context = Some(read_fixed_u32(
                    &mut reader,
                    record_offset,
                    "PROJECTHELPCONTEXT",
                )?);
            }
            0x0008 => {
                info.lib_flags = Some(read_fixed_u32(
                    &mut reader,
                    record_offset,
                    "PROJECTLIBFLAGS",
                )?);
            }
            0x0009 => {
                let reserved = reader.read_u32()?;
                if reserved != 4 {
                    return Err(dir_error(
                        record_offset,
                        format!("PROJECTVERSION reserved field is {reserved}, expected 4"),
                    ));
                }
                let major = reader.read_u32()?;
                let minor = reader.read_u16()?;
                info.version = Some(ProjectVersion { major, minor });
            }
            0x000C => info.constants = Some(read_text_pair(&mut reader, record_offset)?),
            0x0016 => {
                if pending_reference_name.is_some() {
                    push_warning(
                        warnings,
                        VbaWarning::new(
                            "vba.dir.duplicate_reference_name",
                            "consecutive REFERENCENAME records; keeping the last",
                            Some(record_offset),
                        ),
                    );
                }
                let (mbcs, _) = reader.read_len_vec()?;
                let _reserved = reader.read_u16()?;
                let (unicode, _) = reader.read_len_vec()?;
                pending_reference_name = Some(RawText {
                    mbcs,
                    unicode: Some(unicode),
                    offset: record_offset,
                });
            }
            0x000D | 0x000E | 0x002F | 0x0033 => {
                let name = pending_reference_name.take();
                let reference = parse_reference(&mut reader, id, name, record_offset, warnings)?;
                references.push(reference);
            }
            0x000F => {
                if pending_reference_name.take().is_some() {
                    push_warning(
                        warnings,
                        VbaWarning::new(
                            "vba.dir.dangling_reference_name",
                            "REFERENCENAME was not followed by a reference record",
                            Some(record_offset),
                        ),
                    );
                }
                let mut parsed = parse_modules(&mut reader, record_offset, warnings)?;
                modules.append(&mut parsed);
            }
            0x0010 => {
                if pending_reference_name.take().is_some() {
                    push_warning(
                        warnings,
                        VbaWarning::new(
                            "vba.dir.dangling_reference_name",
                            "REFERENCENAME was not followed by a reference record",
                            Some(record_offset),
                        ),
                    );
                }
                let _reserved = reader.read_u32()?;
                terminated = true;
                if reader.remaining() > 0 {
                    push_warning(
                        warnings,
                        VbaWarning::new(
                            "vba.dir.trailing_bytes",
                            format!(
                                "{} trailing bytes after PROJECTTERMINATOR were ignored",
                                reader.remaining()
                            ),
                            Some(reader.offset()),
                        ),
                    );
                }
                break;
            }
            _ => {
                // Unknown records use the common Id(2)/Size(4)/Data framing.
                let size_u32 = reader.read_u32()?;
                let size = usize::try_from(size_u32)
                    .map_err(|_| dir_error(record_offset, "record size too large"))?;
                let _ = reader.read_bytes(size)?;
                push_warning(
                    warnings,
                    VbaWarning::new(
                        "vba.dir.unknown_record",
                        format!("unknown dir record 0x{id:04X} skipped"),
                        Some(record_offset),
                    ),
                );
            }
        }
    }
    if !terminated {
        return Err(dir_error(
            data.len(),
            "dir stream is missing PROJECTTERMINATOR (0x0010)",
        ));
    }
    Ok((info, references, modules))
}

struct TextDecoder {
    codepage: u16,
}

impl TextDecoder {
    fn mbcs(
        &self,
        bytes: &[u8],
        offset: usize,
        warnings: &mut Vec<VbaWarning>,
    ) -> VbaResult<String> {
        let (text, had_errors) = decode_mbcs(self.codepage, bytes)?;
        if had_errors {
            push_warning(
                warnings,
                VbaWarning::new(
                    "vba.dir.mbcs_decode",
                    format!(
                        "replacement characters while decoding MBCS text with code page {}",
                        self.codepage
                    ),
                    Some(offset),
                ),
            );
        }
        Ok(text)
    }

    fn text(&self, text: RawText, warnings: &mut Vec<VbaWarning>) -> VbaResult<String> {
        if let Some(unicode) = text.unicode {
            return decode_utf16le_lossy(&unicode)
                .ok_or_else(|| dir_error(text.offset, "UTF-16LE string has odd byte length"));
        }
        self.mbcs(&text.mbcs, text.offset, warnings)
    }

    fn raw_bytes(&self, raw: &RawBytes, warnings: &mut Vec<VbaWarning>) -> VbaResult<String> {
        self.mbcs(&raw.bytes, raw.offset, warnings)
    }
}

fn parse_libid(raw: &str) -> Libid {
    let mut parsed = Libid {
        raw: raw.to_owned(),
        guid: None,
        major: None,
        minor: None,
        lcid: None,
        path: None,
        reg_name: None,
    };
    let body = raw.strip_prefix("*\\").unwrap_or(raw);
    if let Some(hash_index) = body.find('#') {
        let head = &body[..hash_index];
        if let Some(open) = head.find('{')
            && let Some(close_rel) = head[open..].find('}')
        {
            let close = open + close_rel;
            parsed.guid = Some(head[open..=close].to_string());
        }
        let mut parts = body[hash_index + 1..].splitn(4, '#');
        if let Some(version) = parts.next()
            && let Some((major, minor)) = version.split_once('.')
        {
            parsed.major = major.parse().ok();
            parsed.minor = minor.parse().ok();
        }
        if let Some(lcid) = parts.next() {
            parsed.lcid = lcid.parse().ok();
        }
        if let Some(path) = parts.next()
            && !path.is_empty()
        {
            parsed.path = Some(path.to_string());
        }
        if let Some(reg_name) = parts.next()
            && !reg_name.is_empty()
        {
            parsed.reg_name = Some(reg_name.to_string());
        }
    }
    parsed
}

fn format_guid(bytes: [u8; 16]) -> String {
    let data1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let data2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let data3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        data1,
        data2,
        data3,
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

fn decode_reference(
    raw: RawReference,
    decoder: &TextDecoder,
    warnings: &mut Vec<VbaWarning>,
) -> VbaResult<Reference> {
    let name = raw
        .name
        .map(|text| decoder.text(text, warnings))
        .transpose()?;
    let extended_name = raw
        .extended_name
        .map(|text| decoder.text(text, warnings))
        .transpose()?;
    let libid = raw
        .libid
        .map(|raw| {
            let text = decoder.raw_bytes(&raw, warnings)?;
            Ok::<_, VbaError>(parse_libid(&text))
        })
        .transpose()?;
    let libid_extended = raw
        .libid_extended
        .map(|raw| {
            let text = decoder.raw_bytes(&raw, warnings)?;
            Ok::<_, VbaError>(parse_libid(&text))
        })
        .transpose()?;
    let libid_original = raw
        .libid_original
        .map(|raw| {
            let text = decoder.raw_bytes(&raw, warnings)?;
            Ok::<_, VbaError>(parse_libid(&text))
        })
        .transpose()?;
    let project_path_absolute = raw
        .project_absolute
        .map(|raw| decoder.raw_bytes(&raw, warnings))
        .transpose()?;
    let project_path_relative = raw
        .project_relative
        .map(|raw| decoder.raw_bytes(&raw, warnings))
        .transpose()?;
    Ok(Reference {
        kind: raw.kind.unwrap_or(ReferenceKind::Registered),
        name,
        extended_name,
        libid,
        libid_extended,
        libid_original,
        original_type_lib: raw.original_type_lib.map(format_guid),
        cookie: raw.cookie,
        project_path_absolute,
        project_path_relative,
        major_version: raw.major_version,
        minor_version: raw.minor_version,
    })
}

/// Parses a decompressed `VBA/dir` byte stream.
///
/// Unknown records using standard framing are skipped with warnings; missing
/// required terminators, truncated records, unsupported reference framing, or
/// malformed fixed record sizes return [`VbaError::DirParse`].
///
/// # Errors
///
/// Returns [`VbaError::DirParse`] for malformed directory records or
/// [`VbaError::UnsupportedCodepage`] when the code page cannot be decoded.
pub fn parse_dir_stream(data: &[u8], warnings: &mut Vec<VbaWarning>) -> VbaResult<DirStream> {
    let (raw_info, raw_references, raw_modules) = parse_dir_raw(data, warnings)?;
    let (codepage, codepage_present) = if let Some(codepage) = raw_info.codepage {
        (codepage, true)
    } else {
        push_warning(
            warnings,
            VbaWarning::new(
                "vba.dir.missing_codepage",
                "PROJECTCODEPAGE record missing; assuming code page 1252",
                None,
            ),
        );
        (1252, false)
    };
    let _encoding = encoding_for(codepage)?;
    let decoder = TextDecoder { codepage };

    let info = ProjectInfo {
        sys_kind: raw_info.sys_kind,
        compat_version: raw_info.compat_version,
        lcid: raw_info.lcid,
        lcid_invoke: raw_info.lcid_invoke,
        codepage,
        codepage_present,
        name: raw_info
            .name
            .map(|text| decoder.text(text, warnings))
            .transpose()?,
        doc_string: raw_info
            .doc_string
            .map(|text| decoder.text(text, warnings))
            .transpose()?
            .filter(|text| !text.is_empty()),
        help_file_path: raw_info
            .help_file
            .map(|text| decoder.text(text, warnings))
            .transpose()?
            .filter(|text| !text.is_empty()),
        help_context: raw_info.help_context,
        lib_flags: raw_info.lib_flags,
        version: raw_info.version,
        constants: raw_info
            .constants
            .map(|text| decoder.text(text, warnings))
            .transpose()?
            .filter(|text| !text.is_empty()),
    };

    let mut references = Vec::with_capacity(raw_references.len());
    for raw in raw_references {
        references.push(decode_reference(raw, &decoder, warnings)?);
    }

    let mut modules = Vec::with_capacity(raw_modules.len());
    for raw in raw_modules {
        let module_offset = raw.offset;
        let name = match raw.name {
            Some(text) => decoder.text(text, warnings)?,
            None => {
                return Err(dir_error(
                    module_offset,
                    "MODULE record is missing MODULENAME (0x0019)",
                ));
            }
        };
        let stream_name = match raw.stream_name {
            Some(text) => decoder.text(text, warnings)?,
            None => {
                return Err(dir_error(
                    module_offset,
                    "MODULE record is missing MODULESTREAMNAME (0x001A)",
                ));
            }
        };
        let doc_string = raw
            .doc_string
            .map(|text| decoder.text(text, warnings))
            .transpose()?
            .filter(|text| !text.is_empty());
        let text_offset = if let Some(offset) = raw.text_offset {
            offset
        } else {
            push_warning(
                warnings,
                VbaWarning::new(
                    "vba.dir.missing_module_offset",
                    "MODULEOFFSET missing; assuming source offset 0",
                    Some(module_offset),
                ),
            );
            0
        };
        let module_type = if let Some(module_type) = raw.module_type {
            module_type
        } else {
            push_warning(
                warnings,
                VbaWarning::new(
                    "vba.dir.missing_module_type",
                    "MODULETYPE missing; module kind will be inferred",
                    Some(module_offset),
                ),
            );
            DirModuleType::Unknown
        };
        modules.push(DirModule {
            name,
            stream_name,
            doc_string,
            text_offset,
            help_context: raw.help_context,
            cookie: raw.cookie,
            module_type,
            read_only: raw.read_only,
            private: raw.private,
        });
    }

    Ok(DirStream {
        info,
        references,
        modules,
    })
}

#[cfg(test)]
mod tests;
