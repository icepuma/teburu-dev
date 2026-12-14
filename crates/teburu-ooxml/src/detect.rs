//! Input signature detection and OOXML format descriptors.
//!
//! Detection is deliberately split in two layers:
//!
//! - [`detect_format`] performs an infallible magic-byte sniff that classifies
//!   non-ZIP input, OLE/CFB containers (legacy `.xls` or encrypted/IRM Office
//!   wrappers), and ZIP-based OOXML candidates without allocating.
//! - Full workbook validation (content types, relationships, strict vs
//!   transitional SpreadsheetML namespace, macro/template flavor) happens in
//!   [`crate::read_package`] and is exposed as [`OoxmlWorkbookKind`],
//!   [`NamespaceFlavor`], and [`OoxmlFormat`].

use std::fmt;

/// OLE Compound File Binary (CFB) magic used by `.xls` and encrypted OOXML
/// wrappers.
pub const OLE_CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Content type for a transitional/strict SpreadsheetML `.xlsx` workbook main
/// part.
pub const CONTENT_TYPE_WORKBOOK_XLSX: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
/// Content type for a macro-enabled SpreadsheetML `.xlsm` workbook main part.
pub const CONTENT_TYPE_WORKBOOK_XLSM: &str = "application/vnd.ms-excel.sheet.macroEnabled.main+xml";
/// Content type for a SpreadsheetML `.xltx` template main part.
pub const CONTENT_TYPE_WORKBOOK_XLTX: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml";
/// Content type for a macro-enabled SpreadsheetML `.xltm` template main part.
pub const CONTENT_TYPE_WORKBOOK_XLTM: &str =
    "application/vnd.ms-excel.template.macroEnabled.main+xml";
/// Content type for a binary `.xlsb` workbook main part (rejected in 1.0).
pub const CONTENT_TYPE_WORKBOOK_XLSB: &str =
    "application/vnd.ms-excel.sheet.binary.macroEnabled.main";

/// Transitional SpreadsheetML main namespace.
pub const NAMESPACE_SPREADSHEETML_TRANSITIONAL: &str =
    "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
/// Strict SpreadsheetML main namespace.
pub const NAMESPACE_SPREADSHEETML_STRICT: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";

/// Coarse signature classification returned by [`detect_format`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatDetection {
    /// Input begins with a ZIP signature and may be an OPC/OOXML package.
    Ooxml,
    /// Input begins with the OLE/CFB magic (legacy `.xls` or encrypted Office
    /// container).
    OleOrEncrypted,
    /// Input is neither a recognized ZIP nor an OLE/CFB container.
    NotZip,
}

impl FormatDetection {
    /// Classifies the leading bytes of an input buffer.
    #[must_use]
    pub fn detect(bytes: &[u8]) -> Self {
        if bytes.starts_with(&OLE_CFB_MAGIC) {
            return Self::OleOrEncrypted;
        }
        if bytes.starts_with(b"PK\x03\x04")
            || bytes.starts_with(b"PK\x05\x06")
            || bytes.starts_with(b"PK\x07\x08")
        {
            return Self::Ooxml;
        }
        Self::NotZip
    }

    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ooxml => "ooxml",
            Self::OleOrEncrypted => "ole_encrypted",
            Self::NotZip => "not_zip",
        }
    }

    /// Returns whether the input is a ZIP-based OOXML candidate.
    #[must_use]
    pub const fn is_ooxml(self) -> bool {
        matches!(self, Self::Ooxml)
    }
}

impl fmt::Display for FormatDetection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Sniffs the input format from its magic bytes.
///
/// This only classifies the container signature; it does not validate OPC
/// structure or SpreadsheetML content. Use [`crate::read_package`] for full
/// validation with typed errors.
///
/// # Examples
///
/// ```
/// use teburu_ooxml::{FormatDetection, detect_format};
///
/// assert_eq!(detect_format(b"plain text"), FormatDetection::NotZip);
/// assert_eq!(
///     detect_format(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]),
///     FormatDetection::OleOrEncrypted
/// );
/// ```
#[must_use]
pub fn detect_format(bytes: &[u8]) -> FormatDetection {
    FormatDetection::detect(bytes)
}

/// SpreadsheetML workbook flavor derived from the main part content type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OoxmlWorkbookKind {
    /// `.xlsx` workbook.
    Xlsx,
    /// Macro-enabled `.xlsm` workbook.
    Xlsm,
    /// `.xltx` template.
    Xltx,
    /// Macro-enabled `.xltm` template.
    Xltm,
}

impl OoxmlWorkbookKind {
    /// Resolves the workbook flavor from a main-part content type.
    #[must_use]
    pub fn from_content_type(content_type: &str) -> Option<Self> {
        match content_type {
            CONTENT_TYPE_WORKBOOK_XLSX => Some(Self::Xlsx),
            CONTENT_TYPE_WORKBOOK_XLSM => Some(Self::Xlsm),
            CONTENT_TYPE_WORKBOOK_XLTX => Some(Self::Xltx),
            CONTENT_TYPE_WORKBOOK_XLTM => Some(Self::Xltm),
            _ => None,
        }
    }

    /// Returns the canonical main-part content type for this flavor.
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Xlsx => CONTENT_TYPE_WORKBOOK_XLSX,
            Self::Xlsm => CONTENT_TYPE_WORKBOOK_XLSM,
            Self::Xltx => CONTENT_TYPE_WORKBOOK_XLTX,
            Self::Xltm => CONTENT_TYPE_WORKBOOK_XLTM,
        }
    }

    /// Returns the conventional file extension hint (without a leading dot).
    #[must_use]
    pub const fn extension_hint(self) -> &'static str {
        match self {
            Self::Xlsx => "xlsx",
            Self::Xlsm => "xlsm",
            Self::Xltx => "xltx",
            Self::Xltm => "xltm",
        }
    }

    /// Returns the stable lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.extension_hint()
    }

    /// Returns whether the flavor is macro-enabled (`.xlsm` or `.xltm`).
    #[must_use]
    pub const fn is_macro_enabled(self) -> bool {
        matches!(self, Self::Xlsm | Self::Xltm)
    }

    /// Returns whether the flavor is a template (`.xltx` or `.xltm`).
    #[must_use]
    pub const fn is_template(self) -> bool {
        matches!(self, Self::Xltx | Self::Xltm)
    }
}

impl fmt::Display for OoxmlWorkbookKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// SpreadsheetML namespace flavor of the workbook main part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum NamespaceFlavor {
    /// ECMA-376 transitional namespace (`http://schemas.openxmlformats.org/...`).
    Transitional,
    /// ISO/IEC 29500 strict namespace (`http://purl.oclc.org/ooxml/...`).
    Strict,
    /// Namespace was absent or not recognized as SpreadsheetML.
    #[default]
    Unknown,
}

impl NamespaceFlavor {
    /// Classifies a namespace IRI.
    #[must_use]
    pub fn from_namespace(namespace: Option<&str>) -> Self {
        match namespace {
            Some(NAMESPACE_SPREADSHEETML_TRANSITIONAL) => Self::Transitional,
            Some(NAMESPACE_SPREADSHEETML_STRICT) => Self::Strict,
            _ => Self::Unknown,
        }
    }

    /// Returns the stable lowercase identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Transitional => "transitional",
            Self::Strict => "strict",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for NamespaceFlavor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Compact descriptor of a validated OOXML workbook package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OoxmlFormat {
    /// Workbook flavor/template/macro status.
    pub kind: OoxmlWorkbookKind,
    /// Transitional vs strict SpreadsheetML namespace.
    pub namespace_flavor: NamespaceFlavor,
    /// Conventional extension hint inferred from the workbook content type.
    pub extension_hint: &'static str,
}

impl OoxmlFormat {
    /// Creates a format descriptor for a workbook kind and namespace flavor.
    #[must_use]
    pub const fn new(kind: OoxmlWorkbookKind, namespace_flavor: NamespaceFlavor) -> Self {
        Self {
            kind,
            namespace_flavor,
            extension_hint: kind.extension_hint(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CONTENT_TYPE_WORKBOOK_XLSB, FormatDetection, NamespaceFlavor, OoxmlWorkbookKind,
        detect_format,
    };

    #[test]
    fn detect_format_classifies_magic_signatures() {
        assert_eq!(detect_format(b""), FormatDetection::NotZip);
        assert_eq!(detect_format(b"hello"), FormatDetection::NotZip);
        assert_eq!(
            detect_format(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0]),
            FormatDetection::OleOrEncrypted
        );
        assert_eq!(detect_format(b"PK\x03\x04rest"), FormatDetection::Ooxml);
        assert_eq!(detect_format(b"PK\x05\x06"), FormatDetection::Ooxml);
        assert_eq!(detect_format(b"PK\x07\x08"), FormatDetection::Ooxml);
        assert_eq!(detect_format(b"\xD0\xCF\x11\xE0"), FormatDetection::NotZip);
        assert_eq!(FormatDetection::Ooxml.as_str(), "ooxml");
        assert_eq!(FormatDetection::OleOrEncrypted.as_str(), "ole_encrypted");
        assert_eq!(FormatDetection::NotZip.as_str(), "not_zip");
        assert!(FormatDetection::Ooxml.is_ooxml());
        assert!(!FormatDetection::NotZip.is_ooxml());
        assert_eq!(FormatDetection::Ooxml.to_string(), "ooxml");
    }

    #[test]
    fn workbook_kind_maps_content_types_and_hints() {
        for (kind, ext, macro_enabled, template) in [
            (OoxmlWorkbookKind::Xlsx, "xlsx", false, false),
            (OoxmlWorkbookKind::Xlsm, "xlsm", true, false),
            (OoxmlWorkbookKind::Xltx, "xltx", false, true),
            (OoxmlWorkbookKind::Xltm, "xltm", true, true),
        ] {
            assert_eq!(
                OoxmlWorkbookKind::from_content_type(kind.content_type()),
                Some(kind)
            );
            assert_eq!(kind.extension_hint(), ext);
            assert_eq!(kind.as_str(), ext);
            assert_eq!(kind.is_macro_enabled(), macro_enabled);
            assert_eq!(kind.is_template(), template);
            assert_eq!(kind.to_string(), ext);
        }
        assert_eq!(
            OoxmlWorkbookKind::from_content_type(CONTENT_TYPE_WORKBOOK_XLSB),
            None
        );
        assert_eq!(
            OoxmlWorkbookKind::from_content_type("application/xml"),
            None
        );
    }

    #[test]
    fn namespace_flavor_classifies_strict_and_transitional() {
        assert_eq!(
            NamespaceFlavor::from_namespace(Some(
                "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
            )),
            NamespaceFlavor::Transitional
        );
        assert_eq!(
            NamespaceFlavor::from_namespace(Some("http://purl.oclc.org/ooxml/spreadsheetml/main")),
            NamespaceFlavor::Strict
        );
        assert_eq!(
            NamespaceFlavor::from_namespace(None),
            NamespaceFlavor::Unknown
        );
        assert_eq!(
            NamespaceFlavor::from_namespace(Some("urn:other")),
            NamespaceFlavor::Unknown
        );
        assert_eq!(NamespaceFlavor::Strict.as_str(), "strict");
        assert_eq!(NamespaceFlavor::Transitional.as_str(), "transitional");
        assert_eq!(NamespaceFlavor::Unknown.as_str(), "unknown");
        assert_eq!(NamespaceFlavor::Strict.to_string(), "strict");
        assert_eq!(NamespaceFlavor::default(), NamespaceFlavor::Unknown);
    }
}
