//! VBA module header, option, and procedure-declaration metadata.
//!
//! This is a tolerant, line-oriented index of module attributes, module-level
//! options, and declared procedures. It is intentionally not a full parser or
//! interpreter: statement bodies are retained as raw source text and only
//! declaration headers are indexed.

/// Kind of VBA module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModuleKind {
    /// Standard procedural module (`Sub`/`Function` library).
    Standard,
    /// Class module.
    Class,
    /// Workbook or worksheet document module.
    Document,
    /// UserForm/designer module.
    Form,
}

impl ModuleKind {
    /// Returns a stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Class => "class",
            Self::Document => "document",
            Self::Form => "form",
        }
    }
}

/// `Option Compare` mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptionCompare {
    /// Binary comparison (VBA default).
    Binary,
    /// Locale-aware text comparison.
    Text,
    /// Database comparison order.
    Database,
}

/// Module-level VBA options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModuleOptions {
    /// `Option Explicit` was present.
    pub explicit: bool,
    /// `Option Base` value (`0` by default, or `1`).
    pub base: u8,
    /// `Option Compare` mode.
    pub compare: OptionCompare,
    /// `Option Private Module` was present.
    pub private_module: bool,
}

impl Default for ModuleOptions {
    fn default() -> Self {
        Self {
            explicit: false,
            base: 0,
            compare: OptionCompare::Binary,
            private_module: false,
        }
    }
}

/// Parsed module header attributes and module-level options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleHeader {
    /// Value of the `Attribute VB_Name` entry, if present.
    pub vb_name: Option<String>,
    /// Value of the `Attribute VB_Base` entry, if present.
    pub vb_base: Option<String>,
    /// All `Attribute <name> = <value>` entries in source order.
    pub attributes: Vec<(String, String)>,
    /// Parsed module-level `Option` statements.
    pub options: ModuleOptions,
}

impl ModuleHeader {
    /// Looks up an attribute by ASCII case-insensitive name.
    #[must_use]
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Procedure visibility modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Visibility {
    /// `Public` (also the default when omitted).
    Public,
    /// `Private`.
    Private,
    /// `Friend`.
    Friend,
}

/// Parameter passing mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PassMode {
    /// `ByVal`.
    ByVal,
    /// `ByRef`.
    ByRef,
}

/// Rough parameter declaration metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamDecl {
    /// Parameter name with original spelling.
    pub name: String,
    /// Explicit `ByVal`/`ByRef` mode, if specified.
    pub pass_mode: Option<PassMode>,
    /// `Optional` parameter flag.
    pub optional: bool,
    /// `ParamArray` parameter flag.
    pub param_array: bool,
    /// Whether the parameter was declared as an array.
    pub is_array: bool,
    /// Declared `As` type text, if any.
    pub type_name: Option<String>,
    /// Default value expression for an optional parameter, if any.
    pub default_value: Option<String>,
}

/// Kind of procedure declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcedureKind {
    /// `Sub`.
    Sub,
    /// `Function`.
    Function,
    /// `Property Get`.
    PropertyGet,
    /// `Property Let`.
    PropertyLet,
    /// `Property Set`.
    PropertySet,
    /// `Event`.
    Event,
}

impl ProcedureKind {
    /// Returns a stable identifier for the procedure kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sub => "sub",
            Self::Function => "function",
            Self::PropertyGet => "property_get",
            Self::PropertyLet => "property_let",
            Self::PropertySet => "property_set",
            Self::Event => "event",
        }
    }
}

/// Indexed procedure declaration (header only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcedureDecl {
    /// Procedure kind.
    pub kind: ProcedureKind,
    /// Declared visibility (defaults to `Public`).
    pub visibility: Visibility,
    /// Procedure name with original spelling.
    pub name: String,
    /// 1-based source line where the declaration starts.
    pub line: u32,
    /// `Static` modifier flag.
    pub is_static: bool,
    /// Parsed parameter declarations.
    pub params: Vec<ParamDecl>,
    /// Return type text for `Function` and `Property Get`, if declared.
    pub return_type: Option<String>,
}

/// Source metadata retained for a parsed VBA module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleMetadata {
    /// Module name from `VBA/dir` (and header `VB_Name` when present).
    pub name: String,
    /// Stream name within the `VBA` storage.
    pub stream_name: String,
    /// Resolved module kind.
    pub kind: ModuleKind,
    /// Optional module description from `VBA/dir`.
    pub doc_string: Option<String>,
    /// Optional help context identifier from `VBA/dir`.
    pub help_context: Option<u32>,
    /// Source text byte offset (`MODULEOFFSET`).
    pub text_offset: u32,
    /// `MODULEREADONLY` flag from `VBA/dir`.
    pub read_only: bool,
    /// `MODULEPRIVATE` flag from `VBA/dir`.
    pub private: bool,
    /// Raw decoded module source text (attributes and code).
    pub source: String,
    /// Parsed module header and options.
    pub header: ModuleHeader,
    /// Declared procedures/functions/properties/events in source order.
    pub procedures: Vec<ProcedureDecl>,
}

#[derive(Debug, Clone)]
struct LogicalLine {
    text: String,
    line: u32,
}

fn logical_lines(source: &str) -> Vec<LogicalLine> {
    let mut result = Vec::new();
    let mut pending = String::new();
    let mut pending_line = 1u32;
    for (index, raw_line) in source.lines().enumerate() {
        let line_number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let line = if index == 0 {
            line.strip_prefix('\u{FEFF}').unwrap_or(line)
        } else {
            line
        };
        let continuation = line_continuation_prefix(line);
        if let Some(prefix) = continuation {
            if pending.is_empty() {
                pending_line = line_number;
            }
            pending.push_str(prefix);
            pending.push(' ');
        } else {
            if pending.is_empty() {
                pending_line = line_number;
            }
            pending.push_str(line);
            result.push(LogicalLine {
                text: std::mem::take(&mut pending),
                line: pending_line,
            });
        }
    }
    if !pending.is_empty() {
        result.push(LogicalLine {
            text: pending,
            line: pending_line,
        });
    }
    result
}

fn line_continuation_prefix(line: &str) -> Option<&str> {
    let trimmed = line.trim_end_matches([' ', '\t']);
    let without_underscore = trimmed.strip_suffix('_')?;
    if without_underscore.is_empty()
        || without_underscore
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    {
        Some(without_underscore)
    } else {
        None
    }
}

fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    for (index, ch) in line.char_indices() {
        if ch == '"' {
            in_string = !in_string;
        } else if ch == '\'' && !in_string {
            return &line[..index];
        }
    }
    line
}

fn is_rem_comment(trimmed: &str) -> bool {
    let bytes = trimmed.as_bytes();
    if bytes.len() < 3 || !bytes[..3].eq_ignore_ascii_case(b"rem") {
        return false;
    }
    bytes
        .get(3)
        .is_none_or(|byte| byte.is_ascii_whitespace() || *byte == b'\'')
}

fn unquote_value(raw: &str) -> String {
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

fn next_word<'a>(input: &'a str, position: &mut usize) -> Option<&'a str> {
    let bytes = input.as_bytes();
    while *position < bytes.len() && bytes[*position].is_ascii_whitespace() {
        *position += 1;
    }
    if *position >= bytes.len() {
        return None;
    }
    let start = *position;
    while *position < bytes.len()
        && !bytes[*position].is_ascii_whitespace()
        && !matches!(bytes[*position], b'(' | b')' | b',' | b'=')
    {
        *position += 1;
    }
    if *position == start {
        return None;
    }
    Some(&input[start..*position])
}

fn skip_whitespace(input: &str, position: &mut usize) {
    let bytes = input.as_bytes();
    while *position < bytes.len() && bytes[*position].is_ascii_whitespace() {
        *position += 1;
    }
}

/// Parses module header attributes and module options from source text.
#[must_use]
pub fn parse_module_header(source: &str) -> ModuleHeader {
    let mut header = ModuleHeader {
        vb_name: None,
        vb_base: None,
        attributes: Vec::new(),
        options: ModuleOptions::default(),
    };

    for logical in logical_lines(source) {
        let line = strip_comment(&logical.text);
        let trimmed = line.trim();
        if trimmed.is_empty() || is_rem_comment(trimmed) {
            continue;
        }
        let mut position = 0usize;
        let Some(first) = next_word(trimmed, &mut position) else {
            continue;
        };
        if first.eq_ignore_ascii_case("Attribute") {
            if let Some((name, value)) = trimmed[position..].split_once('=') {
                let name = name.trim();
                if !name.is_empty() {
                    let value = unquote_value(value);
                    if name.eq_ignore_ascii_case("VB_Name") {
                        header.vb_name = Some(value.clone());
                    } else if name.eq_ignore_ascii_case("VB_Base") {
                        header.vb_base = Some(value.clone());
                    }
                    header.attributes.push((name.to_string(), value));
                }
            }
            continue;
        }
        if first.eq_ignore_ascii_case("Option") {
            let Some(second) = next_word(trimmed, &mut position) else {
                continue;
            };
            if second.eq_ignore_ascii_case("Explicit") {
                header.options.explicit = true;
            } else if second.eq_ignore_ascii_case("Base") {
                if let Some(value) = next_word(trimmed, &mut position) {
                    if value == "1" {
                        header.options.base = 1;
                    } else if value == "0" {
                        header.options.base = 0;
                    }
                }
            } else if second.eq_ignore_ascii_case("Compare") {
                if let Some(value) = next_word(trimmed, &mut position) {
                    if value.eq_ignore_ascii_case("Text") {
                        header.options.compare = OptionCompare::Text;
                    } else if value.eq_ignore_ascii_case("Binary") {
                        header.options.compare = OptionCompare::Binary;
                    } else if value.eq_ignore_ascii_case("Database") {
                        header.options.compare = OptionCompare::Database;
                    }
                }
            } else if second.eq_ignore_ascii_case("Private")
                && next_word(trimmed, &mut position)
                    .is_some_and(|word| word.eq_ignore_ascii_case("Module"))
            {
                header.options.private_module = true;
            }
        }
    }

    header
}

fn parse_procedure_at(line: &str, line_number: u32) -> Option<ProcedureDecl> {
    let stripped = strip_comment(line);
    let trimmed = stripped.trim_start();
    if trimmed.is_empty() || is_rem_comment(trimmed) {
        return None;
    }
    let mut position = 0usize;
    let mut visibility = None;
    let mut is_static = false;

    let keyword = loop {
        let word = next_word(trimmed, &mut position)?;
        if word.eq_ignore_ascii_case("Public") {
            visibility = Some(Visibility::Public);
        } else if word.eq_ignore_ascii_case("Private") {
            visibility = Some(Visibility::Private);
        } else if word.eq_ignore_ascii_case("Friend") {
            visibility = Some(Visibility::Friend);
        } else if word.eq_ignore_ascii_case("Static") {
            is_static = true;
        } else if word.eq_ignore_ascii_case("Default") {
            // Default property modifier; retained as part of the declaration.
        } else if word.eq_ignore_ascii_case("Declare") {
            return None;
        } else {
            break word;
        }
    };
    let kind = if keyword.eq_ignore_ascii_case("Sub") {
        ProcedureKind::Sub
    } else if keyword.eq_ignore_ascii_case("Function") {
        ProcedureKind::Function
    } else if keyword.eq_ignore_ascii_case("Event") {
        ProcedureKind::Event
    } else if keyword.eq_ignore_ascii_case("Property") {
        let accessor = next_word(trimmed, &mut position)?;
        if accessor.eq_ignore_ascii_case("Get") {
            ProcedureKind::PropertyGet
        } else if accessor.eq_ignore_ascii_case("Let") {
            ProcedureKind::PropertyLet
        } else if accessor.eq_ignore_ascii_case("Set") {
            ProcedureKind::PropertySet
        } else {
            return None;
        }
    } else {
        return None;
    };

    skip_whitespace(trimmed, &mut position);
    if position >= trimmed.len() {
        return None;
    }
    let name_start = position;
    while position < trimmed.len() {
        let ch = trimmed[position..].chars().next()?;
        if ch.is_alphanumeric() || ch == '_' {
            position += ch.len_utf8();
        } else {
            break;
        }
    }
    if position == name_start {
        return None;
    }
    let name = trimmed[name_start..position].to_string();

    skip_whitespace(trimmed, &mut position);
    let mut params = Vec::new();
    let mut return_type = None;

    if trimmed[position..].starts_with('(') {
        let content_start = position + 1;
        let mut depth = 1usize;
        let mut in_string = false;
        let mut content_end = None;
        for (offset, ch) in trimmed[content_start..].char_indices() {
            if ch == '"' {
                in_string = !in_string;
            } else if !in_string {
                if ch == '(' {
                    depth += 1;
                } else if ch == ')' {
                    depth -= 1;
                    if depth == 0 {
                        content_end = Some(content_start + offset);
                        position = content_start + offset + 1;
                        break;
                    }
                }
            }
        }
        let content_end = content_end?;
        params = parse_params(&trimmed[content_start..content_end]);
    }

    let tail = trimmed[position..].trim();
    if !tail.is_empty() {
        let mut tail_position = 0usize;
        if let Some(word) = next_word(tail, &mut tail_position)
            && word.eq_ignore_ascii_case("As")
        {
            let type_text = tail[tail_position..].trim();
            if !type_text.is_empty() {
                return_type = Some(type_text.to_string());
            }
        }
    }

    Some(ProcedureDecl {
        kind,
        visibility: visibility.unwrap_or(Visibility::Public),
        name,
        line: line_number,
        is_static,
        params,
        return_type,
    })
}

fn split_top_level(text: &str, separator: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut in_string = false;
    for ch in text.chars() {
        if ch == '"' {
            in_string = !in_string;
            current.push(ch);
        } else if !in_string {
            if ch == '(' {
                depth += 1;
                current.push(ch);
            } else if ch == ')' {
                depth = depth.saturating_sub(1);
                current.push(ch);
            } else if ch == separator && depth == 0 {
                parts.push(std::mem::take(&mut current));
            } else {
                current.push(ch);
            }
        } else {
            current.push(ch);
        }
    }
    if !current.trim().is_empty() || !parts.is_empty() {
        parts.push(current);
    }
    parts
}

fn parse_params(content: &str) -> Vec<ParamDecl> {
    let mut params = Vec::new();
    for part in split_top_level(content, ',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (before_default, default_value) = split_top_level_once(part, '=');
        let before_default = before_default.trim();
        let default_value = default_value.map(|value| value.trim().to_string());

        let (head, type_name) = split_top_level_as(before_default);
        let head = head.trim();
        let type_name = type_name
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());

        let mut position = 0usize;
        let mut pass_mode = None;
        let mut optional = false;
        let mut param_array = false;
        let mut name = String::new();
        while let Some(word) = next_word(head, &mut position) {
            if word.eq_ignore_ascii_case("Optional") {
                optional = true;
            } else if word.eq_ignore_ascii_case("ByVal") {
                pass_mode = Some(PassMode::ByVal);
            } else if word.eq_ignore_ascii_case("ByRef") {
                pass_mode = Some(PassMode::ByRef);
            } else if word.eq_ignore_ascii_case("ParamArray") {
                param_array = true;
            } else {
                name = word.trim_end_matches("()").to_string();
                break;
            }
        }
        if name.is_empty() {
            continue;
        }
        let is_array = name.ends_with("()")
            || head.contains(&format!("{name}()"))
            || type_name
                .as_deref()
                .is_some_and(|value| value.trim_end().ends_with("()"));
        let name = name.trim_end_matches("()").to_string();
        params.push(ParamDecl {
            name,
            pass_mode,
            optional,
            param_array,
            is_array,
            type_name,
            default_value,
        });
    }
    params
}

fn split_top_level_once(text: &str, separator: char) -> (&str, Option<&str>) {
    let mut depth = 0usize;
    let mut in_string = false;
    for (index, ch) in text.char_indices() {
        if ch == '"' {
            in_string = !in_string;
        } else if !in_string {
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth = depth.saturating_sub(1);
            } else if ch == separator && depth == 0 {
                return (&text[..index], Some(&text[index + 1..]));
            }
        }
    }
    (text, None)
}

fn split_top_level_as(text: &str) -> (&str, Option<&str>) {
    let mut depth = 0usize;
    let mut in_string = false;
    for (index, ch) in text.char_indices() {
        if ch == '"' {
            in_string = !in_string;
        } else if !in_string {
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth = depth.saturating_sub(1);
            } else if depth == 0
                && (ch == 'A' || ch == 'a')
                && text[index..]
                    .get(..2)
                    .is_some_and(|word| word.eq_ignore_ascii_case("As"))
            {
                let before_ok = index == 0
                    || text[..index]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_whitespace);
                let after_ok = text[index + 2..]
                    .chars()
                    .next()
                    .is_some_and(char::is_whitespace);
                if before_ok && after_ok {
                    return (&text[..index], Some(&text[index + 2..]));
                }
            }
        }
    }
    (text, None)
}

/// Parses procedure declarations from module source text in source order.
#[must_use]
pub fn parse_procedure_declarations(source: &str) -> Vec<ProcedureDecl> {
    let mut procedures = Vec::new();
    for logical in logical_lines(source) {
        if let Some(procedure) = parse_procedure_at(&logical.text, logical.line) {
            procedures.push(procedure);
        }
    }
    procedures
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = concat!(
        "Attribute VB_Name = \"Module1\"\r\n",
        "Attribute VB_Base = \"0{00020820-0000-0000-C000-000000000046}\"\r\n",
        "Option Explicit\r\n",
        "Option Base 1\r\n",
        "Option Compare Text\r\n",
        "Option Private Module\r\n",
        "' comment\r\n",
        "Rem another comment\r\n",
        "Public Sub Hello(ByVal name As String, Optional count As Long = 3)\r\n",
        "End Sub\r\n",
        "Private Function Add( _\r\n",
        "    ByRef a As Long, ByRef b As Long) As Long\r\n",
        "End Function\r\n",
        "Friend Property Get Value() As Double\r\n",
        "End Property\r\n",
        "Public Property Let Value(ByVal newValue As Double)\r\n",
        "End Property\r\n",
        "Public Property Set Ref(ByVal obj As Object)\r\n",
        "End Property\r\n",
        "Public Event Changed(ByVal source As Object, ByVal code As Long)\r\n",
        "Private Declare PtrSafe Sub Sleep Lib \"kernel32\" (ByVal ms As Long)\r\n",
        "Sub Params(ByVal arr() As Long, ParamArray rest() As Variant)\r\n",
        "End Sub\r\n",
    );

    #[test]
    fn parses_header_and_options() {
        let header = parse_module_header(SOURCE);
        assert_eq!(header.vb_name.as_deref(), Some("Module1"));
        assert_eq!(
            header.vb_base.as_deref(),
            Some("0{00020820-0000-0000-C000-000000000046}")
        );
        assert!(header.options.explicit);
        assert_eq!(header.options.base, 1);
        assert_eq!(header.options.compare, OptionCompare::Text);
        assert!(header.options.private_module);
        assert!(header.attribute("vb_name").is_some());
    }

    #[test]
    fn indexes_procedure_declarations() {
        let procedures = parse_procedure_declarations(SOURCE);
        let names: Vec<(ProcedureKind, Visibility, &str, u32)> = procedures
            .iter()
            .map(|p| (p.kind, p.visibility, p.name.as_str(), p.line))
            .collect();
        assert_eq!(
            names,
            vec![
                (ProcedureKind::Sub, Visibility::Public, "Hello", 9),
                (ProcedureKind::Function, Visibility::Private, "Add", 11),
                (ProcedureKind::PropertyGet, Visibility::Friend, "Value", 14),
                (ProcedureKind::PropertyLet, Visibility::Public, "Value", 16),
                (ProcedureKind::PropertySet, Visibility::Public, "Ref", 18),
                (ProcedureKind::Event, Visibility::Public, "Changed", 20),
                (ProcedureKind::Sub, Visibility::Public, "Params", 22),
            ]
        );
        let hello = &procedures[0];
        assert_eq!(hello.params.len(), 2);
        assert_eq!(hello.params[0].name, "name");
        assert_eq!(hello.params[0].pass_mode, Some(PassMode::ByVal));
        assert_eq!(hello.params[0].type_name.as_deref(), Some("String"));
        assert!(hello.params[1].optional);
        assert_eq!(hello.params[1].default_value.as_deref(), Some("3"));
        let add = &procedures[1];
        assert_eq!(add.return_type.as_deref(), Some("Long"));
        assert_eq!(add.params[0].pass_mode, Some(PassMode::ByRef));
        let params = procedures.last().expect("params procedure");
        assert!(params.params[0].is_array);
        assert!(params.params[1].param_array);
    }

    #[test]
    fn tolerates_unicode_and_comments() {
        let source =
            "Attribute VB_Name = \"日本語\"\n' Option Explicit\nSub S() ' comment\nEnd Sub";
        let header = parse_module_header(source);
        assert_eq!(header.vb_name.as_deref(), Some("日本語"));
        assert!(!header.options.explicit);
        let procedures = parse_procedure_declarations(source);
        assert_eq!(procedures.len(), 1);
        assert_eq!(procedures[0].line, 3);
    }

    #[test]
    fn rem_comment_check_does_not_slice_inside_multibyte_char() {
        assert!(!is_rem_comment("ˆ"));
        assert!(!is_rem_comment("ˆabc"));
        assert!(!is_rem_comment("remove"));
        assert!(is_rem_comment("rem"));
        assert!(is_rem_comment("Rem comment"));
        assert!(is_rem_comment("rem'comment"));
        let _ = parse_module_header("ˆabc\nRem ok\n");
    }
}
