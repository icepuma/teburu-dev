//! Parsers for the MS-OVBA `PROJECT` text and `PROJECTwm` name-map streams.

use crate::encoding::decode_mbcs;
use crate::error::{VbaError, VbaResult};
use crate::warning::{VbaWarning, push_warning};

/// A document module entry from the `PROJECT` stream (`Document=...`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDocument {
    /// Document module name (before `/`).
    pub name: String,
    /// Optional host object identifier after `/` (for example `&H00000000`).
    pub host_id: Option<String>,
    /// Raw right-hand-side value from the `Document=` line.
    pub raw: String,
}

/// Parsed contents of the `PROJECT` property stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectText {
    /// Complete decoded stream text.
    pub raw: String,
    /// `ID="{...}"` project CLSID, with surrounding quotes removed.
    pub id: Option<String>,
    /// `Name="..."` project name.
    pub name: Option<String>,
    /// `Package="..."` (for example a UserForm package), quotes removed.
    pub package: Option<String>,
    /// `BaseClass=...` (for example a UserForm module name), quotes removed.
    pub base_class: Option<String>,
    /// `HelpFile="..."`.
    pub help_file: Option<String>,
    /// `HelpContextID`.
    pub help_context_id: Option<u32>,
    /// `Description="..."`.
    pub description: Option<String>,
    /// `VersionCompatible32="..."`.
    pub version_compatible32: Option<String>,
    /// `Document=...` entries in order.
    pub documents: Vec<ProjectDocument>,
    /// `Module=...` entries in order.
    pub modules: Vec<String>,
    /// Raw `CMG` hexadecimal protection-state field.
    pub cmg: Option<String>,
    /// Raw `DPB` hexadecimal password field.
    pub dpb: Option<String>,
    /// Raw `GC` hexadecimal visibility field.
    pub gc: Option<String>,
    /// Entries from `[Host Extender Info]`.
    pub host_extender_info: Vec<(String, String)>,
    /// Entries from `[Workspace]`.
    pub workspace: Vec<(String, String)>,
    /// Unrecognized top-level keys or unparsed lines.
    pub extra: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Top,
    HostExtenderInfo,
    Workspace,
    Other,
}

fn unquote(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut value = String::with_capacity(inner.len());
        let mut chars = inner.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                }
                value.push('"');
            } else {
                value.push(ch);
            }
        }
        return value;
    }
    trimmed.to_string()
}

fn parse_decimal_u32(raw: &str) -> Option<u32> {
    let value = unquote(raw);
    if let Some(hex) = value
        .strip_prefix("&H")
        .or_else(|| value.strip_prefix("&h"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        value.parse::<u32>().ok()
    }
}

fn handle_top_line(line: &str, project: &mut ProjectText, warnings: &mut Vec<VbaWarning>) {
    let trimmed = line.trim();
    let Some((raw_key, raw_value)) = trimmed.split_once('=') else {
        project.extra.push((String::new(), trimmed.to_string()));
        push_warning(
            warnings,
            VbaWarning::new(
                "vba.project.malformed_line",
                "PROJECT line without '=' was retained as extra data",
                None,
            ),
        );
        return;
    };
    let key = raw_key.trim();
    let value = raw_value.trim();
    if key.eq_ignore_ascii_case("ID") {
        project.id = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("Name") {
        project.name = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("Package") {
        project.package = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("BaseClass") {
        project.base_class = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("HelpFile") {
        project.help_file = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("HelpContextID") {
        match parse_decimal_u32(value) {
            Some(id) => project.help_context_id = Some(id),
            None => push_warning(
                warnings,
                VbaWarning::new(
                    "vba.project.invalid_help_context",
                    format!("invalid HelpContextID value {value:?}"),
                    None,
                ),
            ),
        }
    } else if key.eq_ignore_ascii_case("Description") {
        project.description = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("VersionCompatible32") {
        project.version_compatible32 = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("Module") {
        project.modules.push(unquote(value));
    } else if key.eq_ignore_ascii_case("Document") {
        let (name, host_id) = match value.split_once('/') {
            Some((name, host_id)) => (
                unquote(name),
                Some(host_id.trim().to_string()).filter(|id| !id.is_empty()),
            ),
            None => (unquote(value), None),
        };
        project.documents.push(ProjectDocument {
            name,
            host_id,
            raw: value.to_string(),
        });
    } else if key.eq_ignore_ascii_case("CMG") {
        project.cmg = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("DPB") {
        project.dpb = Some(unquote(value));
    } else if key.eq_ignore_ascii_case("GC") {
        project.gc = Some(unquote(value));
    } else {
        project.extra.push((key.to_string(), unquote(value)));
    }
}

/// Parses decoded `PROJECT` stream text.
///
/// Handles CRLF, LF, and lone CR line endings tolerantly, recognizes
/// `[Host Extender Info]` and `[Workspace]` sections, and retains unknown keys
/// in [`ProjectText::extra`].
#[must_use]
pub fn parse_project_text(text: &str) -> (ProjectText, Vec<VbaWarning>) {
    let mut project = ProjectText {
        raw: text.to_string(),
        ..ProjectText::default()
    };
    let mut warnings = Vec::new();
    let mut section = Section::Top;
    let mut first_line = true;
    for raw_line in text.split(['\r', '\n']) {
        let line = if first_line {
            first_line = false;
            raw_line.strip_prefix('\u{FEFF}').unwrap_or(raw_line)
        } else {
            raw_line
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let name = &trimmed[1..trimmed.len() - 1];
            section = if name.eq_ignore_ascii_case("Host Extender Info") {
                Section::HostExtenderInfo
            } else if name.eq_ignore_ascii_case("Workspace") {
                Section::Workspace
            } else {
                Section::Other
            };
            continue;
        }
        match section {
            Section::Top => handle_top_line(trimmed, &mut project, &mut warnings),
            Section::HostExtenderInfo => {
                if let Some((key, value)) = trimmed.split_once('=') {
                    project
                        .host_extender_info
                        .push((key.trim().to_string(), value.trim().to_string()));
                } else {
                    project
                        .host_extender_info
                        .push((String::new(), trimmed.to_string()));
                }
            }
            Section::Workspace => {
                if let Some((key, value)) = trimmed.split_once('=') {
                    project
                        .workspace
                        .push((key.trim().to_string(), value.trim().to_string()));
                } else {
                    project.workspace.push((String::new(), trimmed.to_string()));
                }
            }
            Section::Other => {
                if let Some((key, value)) = trimmed.split_once('=') {
                    project
                        .extra
                        .push((key.trim().to_string(), value.trim().to_string()));
                } else {
                    project.extra.push((String::new(), trimmed.to_string()));
                }
            }
        }
    }
    (project, warnings)
}

/// A single MBCS/UTF-16 module name mapping from `PROJECTwm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameMap {
    /// Module name decoded using the project code page.
    pub mbcs: String,
    /// UTF-16LE module name, decoded to Unicode.
    pub unicode: String,
}

/// Parses a raw `PROJECTwm` stream into ordered MBCS/Unicode name pairs.
///
/// # Errors
///
/// Returns [`VbaError::ProjectParse`] for an unterminated MBCS or UTF-16LE
/// name, odd-length UTF-16 data, or an unsupported code page.
pub fn parse_project_wm(bytes: &[u8], codepage: u16) -> VbaResult<(Vec<NameMap>, Vec<VbaWarning>)> {
    let mut maps = Vec::new();
    let mut warnings = Vec::new();
    let mut position = 0usize;

    while position < bytes.len() {
        if bytes[position..].iter().all(|&byte| byte == 0) {
            break;
        }
        let start = position;
        let zero_offset = bytes[position..]
            .iter()
            .position(|&byte| byte == 0)
            .ok_or_else(|| VbaError::ProjectParse {
                stream: "PROJECTwm".to_string(),
                detail: format!("unterminated MBCS module name at offset {start}"),
            })?;
        let mbcs_bytes = &bytes[position..position + zero_offset];
        position += zero_offset + 1;

        let mut units = Vec::new();
        loop {
            if bytes.len() - position < 2 {
                return Err(VbaError::ProjectParse {
                    stream: "PROJECTwm".to_string(),
                    detail: format!("unterminated UTF-16LE module name at offset {start}"),
                });
            }
            let unit = u16::from_le_bytes([bytes[position], bytes[position + 1]]);
            position += 2;
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        if mbcs_bytes.is_empty() && units.is_empty() {
            push_warning(
                &mut warnings,
                VbaWarning::new(
                    "vba.projectwm.empty_name",
                    "empty PROJECTwm name-map entry skipped",
                    Some(start),
                ),
            );
            continue;
        }
        let (mbcs_text, had_errors) = decode_mbcs(codepage, mbcs_bytes)?;
        if had_errors {
            push_warning(
                &mut warnings,
                VbaWarning::new(
                    "vba.projectwm.mbcs_decode",
                    "replacement characters while decoding PROJECTwm MBCS name",
                    Some(start),
                ),
            );
        }
        let unicode = char::decode_utf16(units)
            .map(|result| result.unwrap_or('\u{FFFD}'))
            .collect::<String>();
        maps.push(NameMap {
            mbcs: mbcs_text,
            unicode,
        });
    }
    Ok((maps, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_project_stream_with_lf_and_unknown_keys() {
        let text = concat!(
            "ID=\"{917DED54-440B-4FD1-A5C1-74ACF261E600}\"\n",
            "Document=ThisWorkbook/&H00000000\n",
            "Document=Sheet1/&H00000000\n",
            "Package=\"{AC9F2F90-E877-11CE-9F68-00AA00574A4F}\"\n",
            "BaseClass=UserForm1\n",
            "Name=\"VBAProject\"\n",
            "HelpContextID=\"1\"\n",
            "Description=\"A \"\"quoted\"\" project\"\n",
            "CMG=\"00\"\n",
            "DPB=\"01\"\n",
            "GC=\"02\"\n",
            "UnknownKey=value\n",
            "\n[Host Extender Info]\n",
            "&H00000001={3832D640-CF90-11CF-8E43-00A0C911005A};VBE;&H00000000\n",
            "\n[Workspace]\n",
            "Sheet1=69, 69, 724, 317, C\n",
        );
        let (project, warnings) = parse_project_text(text);
        assert!(warnings.is_empty());
        assert_eq!(
            project.id.as_deref(),
            Some("{917DED54-440B-4FD1-A5C1-74ACF261E600}")
        );
        assert_eq!(project.name.as_deref(), Some("VBAProject"));
        assert_eq!(project.base_class.as_deref(), Some("UserForm1"));
        assert_eq!(project.help_context_id, Some(1));
        assert_eq!(project.description.as_deref(), Some("A \"quoted\" project"));
        assert_eq!(project.documents.len(), 2);
        assert_eq!(project.documents[0].name, "ThisWorkbook");
        assert_eq!(project.documents[0].host_id.as_deref(), Some("&H00000000"));
        assert_eq!(project.host_extender_info.len(), 1);
        assert_eq!(project.workspace[0].0, "Sheet1");
        assert_eq!(
            project.extra,
            vec![("UnknownKey".to_string(), "value".to_string())]
        );
    }

    #[test]
    fn parses_project_wm_name_maps() {
        // "Module1" MBCS + NUL + UTF-16LE "Module1" + NUL.
        let mut bytes = b"Module1\0".to_vec();
        for unit in "Module1".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
        let (maps, warnings) = parse_project_wm(&bytes, 1252).expect("valid");
        assert!(warnings.is_empty());
        assert_eq!(
            maps,
            vec![NameMap {
                mbcs: "Module1".to_string(),
                unicode: "Module1".to_string()
            }]
        );
    }

    #[test]
    fn project_wm_rejects_unterminated_names() {
        let error = parse_project_wm(b"Module1", 1252).expect_err("unterminated");
        assert!(matches!(error, VbaError::ProjectParse { .. }));
        let error = parse_project_wm(b"Module1\0\x41", 1252).expect_err("odd utf16");
        assert!(matches!(error, VbaError::ProjectParse { .. }));
    }
}
