//! Deterministic identifiers for Teburu domain objects.
//!
//! # Identity and stability
//!
//! Teburu identifiers are content-derived: the same semantic inputs always derive
//! the same identifier, on every platform and across repeated imports. This makes
//! graph/bundle output deterministic (no randomized hash-map ordering or random
//! UUIDs leak into serialized artifacts) and keeps cell/node/edge IDs stable across
//! edits and revisions of the same bundle.
//!
//! Each ID type has a distinct domain string and a canonical prefixed lowercase
//! hexadecimal representation:
//!
//! | Type | Domain | Prefix | Display example |
//! |---|---|---|---|
//! | [`WorkbookId`] | `teburu.id.v1.workbook` | `wb_` | `wb_<64 hex>` |
//! | [`SheetId`] | `teburu.id.v1.sheet` | `sh_` | `sh_<64 hex>` |
//! | [`NodeId`] | `teburu.id.v1.node` | `nd_` | `nd_<64 hex>` |
//! | [`EdgeId`] | `teburu.id.v1.edge` | `ed_` | `ed_<64 hex>` |
//!
//! Derivation feeds a domain-separated, length-prefixed byte framing into SHA-256:
//!
//! ```text
//! sha256(
//!     u64_be(domain.len()) || domain
//!     || u64_be(parts.len())
//!     || for each part: u64_be(part.len()) || part
//! )
//! ```
//!
//! Length-prefixing makes the encoding unambiguous: `derive(&[b"ab", b"c"])` is
//! guaranteed to differ from `derive(&[b"a", b"bc"])`, `derive(&[b""])` differs
//! from `derive(&[])`, and the domain string prevents cross-kind collisions even
//! for identical input parts. IDs are opaque values: callers must not depend on
//! hash internals, only on stability for the same derivation inputs and version.
//!
//! [`Revision`] is the exception: it is a monotonically increasing `u64` counter
//! serialized as a canonical base-10 string, not a content-derived hash.
//!
//! # Parsing rules
//!
//! Parsing is strict and canonical: the prefix must match the ID type exactly and
//! the remaining 64 characters must be lowercase hexadecimal `[0-9a-f]`. Uppercase
//! hex, missing prefixes, wrong prefixes, and wrong lengths are rejected.
//!
//! # Storage
//!
//! An identifier stores its raw 32-byte digest. [`IdText`] is the canonical
//! text, built on demand. Ordering by digest equals ordering by text.

use std::fmt;
use std::str::FromStr;

use crate::sha256::Sha256;

/// Version tag included in every ID derivation domain string.
pub const ID_SCHEME_VERSION: &str = "teburu.id.v1";

/// Number of lowercase hexadecimal characters in the digest portion of an ID.
pub const ID_HEX_LEN: usize = 64;

/// Hash domain for deterministic identifier derivation.
///
/// Domains are part of the hashed input, so identical parts derive different
/// digests (and different prefixes) for different entity kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IdDomain {
    /// Domain for [`WorkbookId`] (`teburu.id.v1.workbook`, prefix `wb_`).
    Workbook,
    /// Domain for [`SheetId`] (`teburu.id.v1.sheet`, prefix `sh_`).
    Sheet,
    /// Domain for [`NodeId`] (`teburu.id.v1.node`, prefix `nd_`).
    Node,
    /// Domain for [`EdgeId`] (`teburu.id.v1.edge`, prefix `ed_`).
    Edge,
}

impl IdDomain {
    /// Returns the versioned domain string hashed during derivation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Workbook => "teburu.id.v1.workbook",
            Self::Sheet => "teburu.id.v1.sheet",
            Self::Node => "teburu.id.v1.node",
            Self::Edge => "teburu.id.v1.edge",
        }
    }

    /// Returns the canonical string prefix for identifiers in this domain.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Workbook => "wb_",
            Self::Sheet => "sh_",
            Self::Node => "nd_",
            Self::Edge => "ed_",
        }
    }
}

/// Derives a raw SHA-256 digest with Teburu's domain-separated, length-prefixed framing.
///
/// See the [module documentation](self) for the exact byte layout and stability
/// guarantees.
#[must_use]
pub fn derive_digest(domain: IdDomain, parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    let domain_bytes = domain.as_str().as_bytes();
    hasher.update(&(domain_bytes.len() as u64).to_be_bytes());
    hasher.update(domain_bytes);
    hasher.update(&(parts.len() as u64).to_be_bytes());
    for part in parts {
        hasher.update(&(part.len() as u64).to_be_bytes());
        hasher.update(part);
    }
    hasher.finalize()
}

/// Number of bytes in the canonical text of an identifier (prefix + hex).
pub const ID_TEXT_LEN: usize = 3 + ID_HEX_LEN;

/// Canonical prefixed lowercase hexadecimal text of an identifier, held inline.
///
/// Identifiers store the raw digest. This is their text form, built on demand
/// without a heap allocation. It dereferences to `str`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IdText([u8; ID_TEXT_LEN]);

impl IdText {
    fn new(prefix: &str, digest: &[u8; 32]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = [0; ID_TEXT_LEN];
        out[..3].copy_from_slice(prefix.as_bytes());
        for (pair, &byte) in out[3..].as_chunks_mut::<2>().0.iter_mut().zip(digest) {
            pair[0] = HEX[usize::from(byte >> 4)];
            pair[1] = HEX[usize::from(byte & 0x0f)];
        }
        Self(out)
    }

    /// Returns the canonical text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        // The buffer only ever holds an ASCII prefix and hex digits.
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl std::ops::Deref for IdText {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for IdText {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Debug for IdText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), formatter)
    }
}

impl fmt::Display for IdText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Error returned when parsing a canonical Teburu identifier string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdParseError {
    /// The input does not start with the prefix required by the target ID type.
    InvalidPrefix {
        /// Prefix expected for the target ID type.
        expected: &'static str,
    },
    /// The hexadecimal digest portion has the wrong length.
    InvalidLength {
        /// Expected number of hex characters (always [`ID_HEX_LEN`]).
        expected: usize,
        /// Actual number of hex characters after the prefix.
        actual: usize,
    },
    /// The digest portion contains a character outside lowercase `[0-9a-f]`.
    InvalidHexDigit {
        /// Zero-based byte index within the digest portion.
        index: usize,
        /// The offending byte.
        byte: u8,
    },
}

impl fmt::Display for IdParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPrefix { expected } => {
                write!(formatter, "identifier must start with prefix '{expected}'")
            }
            Self::InvalidLength { expected, actual } => write!(
                formatter,
                "identifier digest must contain {expected} hex characters, found {actual}"
            ),
            Self::InvalidHexDigit { index, byte } => write!(
                formatter,
                "invalid hex character at index {index} (byte 0x{byte:02x}); expected lowercase [0-9a-f]"
            ),
        }
    }
}

impl std::error::Error for IdParseError {}

fn parse_id(input: &str, expected_prefix: &'static str) -> Result<[u8; 32], IdParseError> {
    let Some(hex) = input.strip_prefix(expected_prefix) else {
        return Err(IdParseError::InvalidPrefix {
            expected: expected_prefix,
        });
    };

    if hex.len() != ID_HEX_LEN {
        return Err(IdParseError::InvalidLength {
            expected: ID_HEX_LEN,
            actual: hex.len(),
        });
    }

    let mut digest = [0; 32];
    for (index, byte) in hex.bytes().enumerate() {
        let nibble = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => return Err(IdParseError::InvalidHexDigit { index, byte }),
        };
        digest[index / 2] = digest[index / 2] << 4 | nibble;
    }
    Ok(digest)
}

macro_rules! define_id {
    (
        $(#[$meta:meta])*
        $name:ident, $domain:expr, $prefix:expr, $derive_doc:literal, $derive_str_doc:literal
    ) => {
        $(#[$meta])*
        // Digest byte order equals the order of the lowercase hex text.
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; 32]);

        impl fmt::Debug for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter
                    .debug_tuple(stringify!($name))
                    .field(&self.to_text())
                    .finish()
            }
        }

        impl $name {
            /// Canonical string prefix for this identifier type.
            pub const PREFIX: &'static str = $prefix;

            /// Hash domain used when deriving this identifier type.
            pub const DOMAIN: IdDomain = $domain;

            #[doc = $derive_doc]
            #[must_use]
            pub fn derive(parts: &[&[u8]]) -> Self {
                Self::from_digest(derive_digest(Self::DOMAIN, parts))
            }

            #[doc = $derive_str_doc]
            #[must_use]
            pub fn derive_str(parts: &[&str]) -> Self {
                let byte_parts: Vec<&[u8]> = parts.iter().map(|part| part.as_bytes()).collect();
                Self::derive(&byte_parts)
            }

            /// Builds an identifier from an already computed 32-byte digest.
            #[must_use]
            pub const fn from_digest(digest: [u8; 32]) -> Self {
                Self(digest)
            }

            /// Returns the raw 32-byte digest.
            #[must_use]
            pub const fn digest(&self) -> &[u8; 32] {
                &self.0
            }

            /// Parses a canonical identifier string, validating prefix, length, and lowercase hex.
            pub fn parse(input: &str) -> Result<Self, IdParseError> {
                parse_id(input, Self::PREFIX).map(Self)
            }

            /// Returns the canonical prefixed lowercase hexadecimal text.
            #[must_use]
            pub fn to_text(&self) -> IdText {
                IdText::new(Self::PREFIX, &self.0)
            }

            /// Consumes the identifier and returns its canonical string.
            #[must_use]
            pub fn into_string(self) -> String {
                self.to_string()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.to_text())
            }
        }

        impl FromStr for $name {
            type Err = IdParseError;

            fn from_str(input: &str) -> Result<Self, Self::Err> {
                Self::parse(input)
            }
        }

        impl TryFrom<&str> for $name {
            type Error = IdParseError;

            fn try_from(input: &str) -> Result<Self, Self::Error> {
                Self::parse(input)
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdParseError;

            fn try_from(input: String) -> Result<Self, Self::Error> {
                Self::parse(&input)
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> Self {
                id.into_string()
            }
        }
    };
}

define_id!(
    /// Stable identifier of a workbook, formatted as `wb_<64 lowercase hex>`.
    WorkbookId,
    IdDomain::Workbook,
    "wb_",
    "Derives a workbook identifier from byte parts using the `workbook` domain.",
    "Convenience wrapper around [`Self::derive`] for UTF-8 string parts."
);

define_id!(
    /// Stable identifier of a sheet, formatted as `sh_<64 lowercase hex>`.
    SheetId,
    IdDomain::Sheet,
    "sh_",
    "Derives a sheet identifier from byte parts using the `sheet` domain.",
    "Convenience wrapper around [`Self::derive`] for UTF-8 string parts."
);

define_id!(
    /// Stable identifier of a graph node, formatted as `nd_<64 lowercase hex>`.
    NodeId,
    IdDomain::Node,
    "nd_",
    "Derives a node identifier from byte parts using the `node` domain.",
    "Convenience wrapper around [`Self::derive`] for UTF-8 string parts."
);

define_id!(
    /// Stable identifier of a graph edge, formatted as `ed_<64 lowercase hex>`.
    EdgeId,
    IdDomain::Edge,
    "ed_",
    "Derives an edge identifier from byte parts using the `edge` domain.",
    "Convenience wrapper around [`Self::derive`] for UTF-8 string parts."
);

impl SheetId {
    /// Derives a sheet identifier from its owning workbook ID and sheet name.
    ///
    /// This is the canonical cross-crate helper for stable sheet IDs: the sheet
    /// name is the semantic identity within a workbook, and the workbook ID
    /// keeps sheets with identical names in different workbooks distinct.
    #[must_use]
    pub fn derive_for_workbook(workbook: &WorkbookId, sheet_name: &str) -> Self {
        Self::derive(&[workbook.to_text().as_bytes(), sheet_name.as_bytes()])
    }
}

impl NodeId {
    /// Derives a node identifier from a node kind tag and byte parts.
    ///
    /// The kind tag is included as the first length-prefixed part so callers can
    /// keep all node IDs in the `node` domain while separating node kinds.
    #[must_use]
    pub fn derive_typed(kind: &str, parts: &[&[u8]]) -> Self {
        let mut all_parts: Vec<&[u8]> = Vec::with_capacity(parts.len() + 1);
        all_parts.push(kind.as_bytes());
        all_parts.extend_from_slice(parts);
        Self::derive(&all_parts)
    }
}

impl EdgeId {
    /// Derives an edge identifier from an edge kind tag and byte parts.
    ///
    /// The kind tag is included as the first length-prefixed part so callers can
    /// keep all edge IDs in the `edge` domain while separating edge kinds.
    #[must_use]
    pub fn derive_typed(kind: &str, parts: &[&[u8]]) -> Self {
        let mut all_parts: Vec<&[u8]> = Vec::with_capacity(parts.len() + 1);
        all_parts.push(kind.as_bytes());
        all_parts.extend_from_slice(parts);
        Self::derive(&all_parts)
    }
}

/// Monotonically increasing workbook/document revision counter.
///
/// Revisions start at [`Revision::ZERO`], advance on every committed edit, and
/// round-trip through their canonical base-10 string representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Revision(u64);

impl Revision {
    /// The initial revision (`0`).
    pub const ZERO: Self = Self(0);

    /// Creates a revision from a raw counter value.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the raw counter value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Returns the next revision, or `None` if the counter would overflow `u64`.
    #[must_use]
    pub const fn checked_next(self) -> Option<Self> {
        match self.0.checked_add(1) {
            Some(next) => Some(Self(next)),
            None => None,
        }
    }

    /// Returns the next revision, saturating at `u64::MAX`.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

impl From<u64> for Revision {
    fn from(value: u64) -> Self {
        Self(value)
    }
}

impl From<Revision> for u64 {
    fn from(revision: Revision) -> Self {
        revision.0
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

/// Error returned when parsing a canonical revision string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RevisionParseError {
    /// The input was empty.
    Empty,
    /// The input contained a byte that is not an ASCII decimal digit.
    InvalidDigit {
        /// Zero-based byte index of the offending character.
        index: usize,
        /// The offending byte.
        byte: u8,
    },
    /// The decimal value does not fit in a `u64`.
    Overflow,
}

impl fmt::Display for RevisionParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("revision string is empty"),
            Self::InvalidDigit { index, byte } => write!(
                formatter,
                "invalid revision digit at index {index} (byte 0x{byte:02x}); expected ASCII decimal digits"
            ),
            Self::Overflow => formatter.write_str("revision value exceeds u64::MAX"),
        }
    }
}

impl std::error::Error for RevisionParseError {}

impl FromStr for Revision {
    type Err = RevisionParseError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        if input.is_empty() {
            return Err(RevisionParseError::Empty);
        }

        let mut value: u64 = 0;
        for (index, byte) in input.bytes().enumerate() {
            if !byte.is_ascii_digit() {
                return Err(RevisionParseError::InvalidDigit { index, byte });
            }
            let digit = u64::from(byte - b'0');
            value = value
                .checked_mul(10)
                .and_then(|current| current.checked_add(digit))
                .ok_or(RevisionParseError::Overflow)?;
        }
        Ok(Self(value))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EdgeId, IdDomain, IdParseError, NodeId, Revision, RevisionParseError, SheetId, WorkbookId,
        derive_digest,
    };
    use std::str::FromStr;

    #[test]
    fn domain_strings_and_prefixes_are_stable() {
        assert_eq!(IdDomain::Workbook.as_str(), "teburu.id.v1.workbook");
        assert_eq!(IdDomain::Sheet.as_str(), "teburu.id.v1.sheet");
        assert_eq!(IdDomain::Node.as_str(), "teburu.id.v1.node");
        assert_eq!(IdDomain::Edge.as_str(), "teburu.id.v1.edge");
        assert_eq!(WorkbookId::PREFIX, "wb_");
        assert_eq!(SheetId::PREFIX, "sh_");
        assert_eq!(NodeId::PREFIX, "nd_");
        assert_eq!(EdgeId::PREFIX, "ed_");
        assert_eq!(WorkbookId::DOMAIN.prefix(), "wb_");
    }

    #[test]
    fn workbook_derivation_matches_independent_reference_digest() {
        // Expected digest computed independently with Python's hashlib using the
        // documented framing: u64_be(domain.len)||domain||u64_be(parts)||...
        let id = WorkbookId::derive(&[b"hello", b"world"]);
        assert_eq!(
            id.to_text().as_str(),
            "wb_802a3018fa56b2bfac3573c709adcafb1c719996895c93f31bf77adf54127776"
        );
        assert_eq!(
            id,
            WorkbookId::derive_str(&["hello", "world"]),
            "byte and string derivation must agree"
        );
    }

    #[test]
    fn empty_parts_and_empty_part_are_unambiguous() {
        assert_eq!(
            WorkbookId::derive(&[]).to_text().as_str(),
            "wb_715805cc3690596d76d6e7a4a912f90772ebe85f79f6deb45d185d1b72a9d0f6"
        );
        assert_eq!(
            WorkbookId::derive(&[b""]).to_text().as_str(),
            "wb_16db48ad313847d26314fc8894466793eb67f14445b946d5d865622f5efb0112"
        );
        assert_ne!(WorkbookId::derive(&[]), WorkbookId::derive(&[b""]));
    }

    #[test]
    fn length_prefix_framing_distinguishes_part_boundaries() {
        // "ab" + "c" vs "a" + "bc" must not collide.
        let ab_c = SheetId::derive(&[b"ab", b"c"]);
        let a_bc = SheetId::derive(&[b"a", b"bc"]);
        assert_eq!(
            ab_c.to_text().as_str(),
            "sh_302e674ffcba3098a06c6a31a7ad735ba8158fa25f99a51b5a87ec445bb83c67"
        );
        assert_eq!(
            a_bc.to_text().as_str(),
            "sh_cb3492d1ba163aa97b23df180af6548ea53f59c605e16355fd5fe4851d0a19ca"
        );
        assert_ne!(ab_c, a_bc);
        // ["ab"] must not equal ["a", "b"] or ["ab", ""].
        assert_ne!(SheetId::derive(&[b"ab"]), SheetId::derive(&[b"a", b"b"]));
        assert_ne!(SheetId::derive(&[b"ab"]), SheetId::derive(&[b"ab", b""]));
    }

    #[test]
    fn domains_are_separated_for_identical_parts() {
        let parts: &[&[u8]] = &[b"x"];
        assert_eq!(
            NodeId::derive(parts).to_text().as_str(),
            "nd_2fb0b2783811a40a28d60e2d5a13bb00cea787623beb699094584ba6db8c669f"
        );
        assert_eq!(
            EdgeId::derive(parts).to_text().as_str(),
            "ed_6ac8a5680f7915d19ea0b36c54fcec047c57eeaada35d3208ffb5fb9cbfbecea"
        );
        // Raw digests differ because the domain is hashed.
        assert_ne!(
            derive_digest(IdDomain::Node, parts),
            derive_digest(IdDomain::Edge, parts)
        );
        assert_ne!(
            derive_digest(IdDomain::Workbook, parts),
            derive_digest(IdDomain::Sheet, parts)
        );
    }

    #[test]
    fn sheet_derivation_depends_on_workbook_and_name() {
        let workbook = WorkbookId::parse(
            "wb_0000000000000000000000000000000000000000000000000000000000000000",
        )
        .expect("valid workbook id");
        let sheet = SheetId::derive_for_workbook(&workbook, "Sheet1");
        assert_eq!(
            sheet.to_text().as_str(),
            "sh_cf28496b928129ba8dba1f232f64b4ff3ce385431451f48772a0e1e31b509e6a"
        );
        assert_ne!(sheet, SheetId::derive_for_workbook(&workbook, "Sheet2"));
        let other_workbook = WorkbookId::parse(
            "wb_1111111111111111111111111111111111111111111111111111111111111111",
        )
        .expect("valid workbook id");
        assert_ne!(
            sheet,
            SheetId::derive_for_workbook(&other_workbook, "Sheet1")
        );
        assert_eq!(sheet.to_text().as_str().len(), 3 + 64);
    }

    #[test]
    fn typed_node_and_edge_derivation_separates_kinds() {
        let node_cell = NodeId::derive_typed("cell", &[b"Sheet1", b"A1"]);
        let node_sheet = NodeId::derive_typed("sheet", &[b"Sheet1", b"A1"]);
        assert_ne!(node_cell, node_sheet);
        assert_eq!(node_cell, NodeId::derive(&[b"cell", b"Sheet1", b"A1"]));
        let edge_a = EdgeId::derive_typed("references", &[b"n1", b"n2"]);
        let edge_b = EdgeId::derive_typed("defines", &[b"n1", b"n2"]);
        assert_ne!(edge_a, edge_b);
        assert_eq!(edge_a, EdgeId::derive(&[b"references", b"n1", b"n2"]));
    }

    #[test]
    fn canonical_format_and_trait_impls() {
        let id = WorkbookId::derive(&[b"abc"]);
        let text = id.to_text();
        let text = text.as_str();
        assert_eq!(text.len(), 3 + 64);
        assert!(text.starts_with("wb_"));
        assert!(
            text[3..]
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        );
        assert_eq!(id.to_string(), text);
        assert_eq!(
            id.digest(),
            WorkbookId::parse(text).expect("parse").digest()
        );
        assert_eq!(WorkbookId::from_str(text), Ok(id.clone()));
        assert_eq!(WorkbookId::parse(text), Ok(id.clone()));
        assert_eq!(WorkbookId::try_from(text), Ok(id.clone()));
        assert_eq!(WorkbookId::try_from(text.to_owned()), Ok(id.clone()));
        assert_eq!(String::from(id.clone()), text);
        assert_eq!(id.clone().into_string(), text);
    }

    #[test]
    fn parsing_rejects_non_canonical_forms() {
        let valid = WorkbookId::derive(&[b"abc"]);
        let text = valid.to_text();
        let text = text.as_str();

        assert_eq!(
            WorkbookId::parse(
                "sh_0000000000000000000000000000000000000000000000000000000000000000"
            ),
            Err(IdParseError::InvalidPrefix { expected: "wb_" })
        );
        assert_eq!(
            WorkbookId::parse(&text[3..]),
            Err(IdParseError::InvalidPrefix { expected: "wb_" })
        );
        let short = format!("wb_{}", &text[3..66]);
        assert_eq!(
            WorkbookId::parse(&short),
            Err(IdParseError::InvalidLength {
                expected: 64,
                actual: 63
            })
        );
        let long = format!("{text}0");
        assert_eq!(
            WorkbookId::parse(&long),
            Err(IdParseError::InvalidLength {
                expected: 64,
                actual: 65
            })
        );
        let uppercase = format!("wb_{}", text[3..].to_uppercase());
        assert_eq!(
            WorkbookId::parse(&uppercase),
            Err(IdParseError::InvalidHexDigit {
                index: 0,
                byte: text.as_bytes()[3].to_ascii_uppercase()
            })
        );
        let mut bad = String::from("wb_");
        bad.push_str(&"0".repeat(63));
        bad.push('g');
        assert_eq!(
            WorkbookId::parse(&bad),
            Err(IdParseError::InvalidHexDigit {
                index: 63,
                byte: b'g'
            })
        );
        // Each ID type rejects another type's prefix.
        assert!(SheetId::parse(text).is_err());
        assert!(NodeId::parse(text).is_err());
        assert!(EdgeId::parse(text).is_err());
    }

    #[test]
    fn parse_errors_have_human_readable_messages() {
        let prefix_error = IdParseError::InvalidPrefix { expected: "wb_" };
        assert!(prefix_error.to_string().contains("wb_"));
        let length_error = IdParseError::InvalidLength {
            expected: 64,
            actual: 2,
        };
        assert!(length_error.to_string().contains("64"));
        let hex_error = IdParseError::InvalidHexDigit {
            index: 5,
            byte: b'Z',
        };
        assert!(hex_error.to_string().contains("index 5"));
        assert!(hex_error.to_string().contains("0x5a"));
    }

    #[test]
    fn ordering_and_hashing_are_deterministic() {
        use std::collections::HashSet;

        let ids: Vec<SheetId> = (0..32u32)
            .map(|n| SheetId::derive(&[&n.to_le_bytes()]))
            .collect();
        let mut sorted = ids.clone();
        sorted.sort();
        let mut resorted = sorted.clone();
        resorted.sort();
        assert_eq!(sorted, resorted, "sorting must be idempotent");

        let reversed: Vec<SheetId> = ids.iter().rev().cloned().collect();
        let mut sorted_reversed = reversed;
        sorted_reversed.sort();
        assert_eq!(
            sorted_reversed, sorted,
            "ordering independent of generation order"
        );

        let set: HashSet<SheetId> = ids.iter().cloned().collect();
        assert_eq!(
            set.len(),
            32,
            "digest collisions must not occur for distinct inputs"
        );
        let set_reversed: HashSet<SheetId> = reversed_set(&ids);
        assert_eq!(set, set_reversed);
    }

    fn reversed_set(ids: &[SheetId]) -> std::collections::HashSet<SheetId> {
        let mut set = std::collections::HashSet::new();
        for id in ids.iter().rev() {
            set.insert(id.clone());
        }
        set
    }

    #[test]
    fn property_derivation_is_stable_and_sensitive() {
        // Deterministic pseudo-random property loop with no external dependencies.
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            state >> 16
        };
        for case in 0..64u64 {
            let a = next().to_le_bytes();
            let b = next().to_le_bytes();
            let first = NodeId::derive(&[&a, &b]);
            let second = NodeId::derive(&[&a, &b]);
            assert_eq!(first, second, "case {case} must be deterministic");
            assert_eq!(
                NodeId::parse(first.to_text().as_str()).expect("parse derived id"),
                first
            );
            let changed = NodeId::derive(&[&a, &(b[0] ^ 1).to_le_bytes()]);
            assert_ne!(first, changed, "case {case} must react to part changes");
        }
    }

    #[test]
    fn revision_defaults_and_arithmetic() {
        assert_eq!(Revision::default(), Revision::ZERO);
        assert_eq!(Revision::new(5).get(), 5);
        assert_eq!(Revision::new(5).next(), Revision::new(6));
        assert_eq!(Revision::new(5).checked_next(), Some(Revision::new(6)));
        assert_eq!(Revision::new(u64::MAX).next(), Revision::new(u64::MAX));
        assert_eq!(Revision::new(u64::MAX).checked_next(), None);
        assert_eq!(u64::from(Revision::new(42)), 42);
        assert_eq!(Revision::from(42), Revision::new(42));
        assert!(Revision::ZERO < Revision::new(1));
    }

    #[test]
    fn revision_format_and_parse_round_trip() {
        for value in [0u64, 1, 9, 10, 42, 1_000_000, u64::MAX] {
            let revision = Revision::new(value);
            let text = revision.to_string();
            assert_eq!(text, value.to_string());
            assert_eq!(Revision::from_str(&text), Ok(revision));
        }
    }

    #[test]
    fn revision_parse_rejects_non_canonical_input() {
        assert_eq!(Revision::from_str(""), Err(RevisionParseError::Empty));
        assert_eq!(
            Revision::from_str("12a"),
            Err(RevisionParseError::InvalidDigit {
                index: 2,
                byte: b'a'
            })
        );
        assert_eq!(
            Revision::from_str("+1"),
            Err(RevisionParseError::InvalidDigit {
                index: 0,
                byte: b'+'
            })
        );
        assert_eq!(
            Revision::from_str("-1"),
            Err(RevisionParseError::InvalidDigit {
                index: 0,
                byte: b'-'
            })
        );
        assert_eq!(
            Revision::from_str("18446744073709551616"),
            Err(RevisionParseError::Overflow)
        );
        assert_eq!(
            Revision::from_str("18446744073709551615"),
            Ok(Revision::new(u64::MAX))
        );
        assert!(RevisionParseError::Empty.to_string().contains("empty"));
        assert!(RevisionParseError::Overflow.to_string().contains("u64"));
    }
}
