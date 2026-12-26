//! Immutable text for labels, property keys and string property values.
//!
//! A large graph repeats the same strings in every record: property keys,
//! kind names, the sheet name and the sheet ID. [`Text`] stores a constant
//! without an allocation and lets records share one copy of other text.
//! Short text, such as a cell address, is stored inside the value.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

/// Immutable UTF-8 text. It compares, orders and hashes as its `str`.
///
/// Cloning never allocates.
#[derive(Clone)]
pub struct Text(Repr);

// The longest text that fits beside the tag and the length in 24 bytes.
const INLINE: usize = 22;

#[derive(Clone)]
enum Repr {
    Static(&'static str),
    Shared(Arc<str>),
    Inline(u8, [u8; INLINE]),
}

impl Text {
    /// Wraps a constant without an allocation.
    #[must_use]
    pub const fn from_static(text: &'static str) -> Self {
        Self(Repr::Static(text))
    }

    /// Formats a value. Short output needs no allocation.
    #[must_use]
    pub fn from_display(value: impl fmt::Display) -> Self {
        let mut writer = Writer {
            len: 0,
            bytes: [0; INLINE],
            long: String::new(),
        };
        // Writing to memory cannot fail. A failing `Display` leaves a prefix.
        let _ = fmt::Write::write_fmt(&mut writer, format_args!("{value}"));
        if writer.long.is_empty() {
            Self(Repr::Inline(writer.len, writer.bytes))
        } else {
            Self(Repr::Shared(writer.long.into()))
        }
    }

    /// Returns the text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            Repr::Static(text) => text,
            Repr::Shared(text) => text,
            // Only whole `str` values are copied in, so this is valid UTF-8.
            Repr::Inline(len, bytes) => {
                std::str::from_utf8(&bytes[..usize::from(*len)]).unwrap_or_default()
            }
        }
    }

    fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            Repr::Static(text) => text.as_bytes(),
            Repr::Shared(text) => text.as_bytes(),
            Repr::Inline(len, bytes) => &bytes[..usize::from(*len)],
        }
    }

    /// Formats a cell address into inline storage without `core::fmt`.
    pub(crate) fn from_cell_addr(addr: teburu_core::address::CellAddr) -> Self {
        let mut bytes = [0u8; INLINE];
        let mut len = 0usize;
        let mut col = addr.col();
        let mut letters = [0u8; 3];
        let mut letter_len = 0usize;
        while col > 0 {
            let rem = (col - 1) % 26;
            letters[letter_len] = b'A' + rem as u8;
            letter_len += 1;
            col = (col - 1) / 26;
        }
        while letter_len > 0 {
            letter_len -= 1;
            bytes[len] = letters[letter_len];
            len += 1;
        }
        let mut row = addr.row();
        let mut digits = [0u8; 10];
        let mut digit_len = 0usize;
        while row > 0 {
            digits[digit_len] = b'0' + (row % 10) as u8;
            digit_len += 1;
            row /= 10;
        }
        while digit_len > 0 {
            digit_len -= 1;
            bytes[len] = digits[digit_len];
            len += 1;
        }
        Self(Repr::Inline(len as u8, bytes))
    }

    /// Formats `{sheet}!{addr}` inline when it fits, or with a single allocation.
    pub(crate) fn from_sheet_cell(sheet: &str, addr: &str) -> Self {
        let total = sheet.len() + 1 + addr.len();
        if total <= INLINE {
            let mut bytes = [0u8; INLINE];
            bytes[..sheet.len()].copy_from_slice(sheet.as_bytes());
            bytes[sheet.len()] = b'!';
            bytes[sheet.len() + 1..total].copy_from_slice(addr.as_bytes());
            return Self(Repr::Inline(total as u8, bytes));
        }
        let mut out = String::with_capacity(total);
        out.push_str(sheet);
        out.push('!');
        out.push_str(addr);
        Self(Repr::Shared(out.into()))
    }

    /// Formats `cell|single:{sheet}|{addr}|-` inline or with a single allocation.
    pub(crate) fn from_point_range_key(sheet: &str, addr: &str) -> Self {
        const PREFIX: &str = "cell|single:";
        let total = PREFIX.len() + sheet.len() + 1 + addr.len() + 2;
        if total <= INLINE {
            let mut bytes = [0u8; INLINE];
            let mut pos = 0;
            bytes[pos..pos + PREFIX.len()].copy_from_slice(PREFIX.as_bytes());
            pos += PREFIX.len();
            bytes[pos..pos + sheet.len()].copy_from_slice(sheet.as_bytes());
            pos += sheet.len();
            bytes[pos] = b'|';
            pos += 1;
            bytes[pos..pos + addr.len()].copy_from_slice(addr.as_bytes());
            pos += addr.len();
            bytes[pos] = b'|';
            bytes[pos + 1] = b'-';
            return Self(Repr::Inline(total as u8, bytes));
        }
        let mut out = String::with_capacity(total);
        out.push_str(PREFIX);
        out.push_str(sheet);
        out.push('|');
        out.push_str(addr);
        out.push_str("|-");
        Self(Repr::Shared(out.into()))
    }

    // Bytes on the heap. Text that records share is counted for each record.
    pub(crate) fn heap_len(&self) -> usize {
        match &self.0 {
            Repr::Shared(text) => text.len(),
            Repr::Static(_) | Repr::Inline(..) => 0,
        }
    }

    fn inline(text: &str) -> Option<Self> {
        let mut bytes = [0; INLINE];
        bytes
            .get_mut(..text.len())?
            .copy_from_slice(text.as_bytes());
        Some(Self(Repr::Inline(u8::try_from(text.len()).ok()?, bytes)))
    }
}

// Collects formatted output inline and moves to the heap when it grows.
struct Writer {
    len: u8,
    bytes: [u8; INLINE],
    long: String,
}

impl fmt::Write for Writer {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let len = usize::from(self.len);
        if self.long.is_empty()
            && let Some(free) = self.bytes.get_mut(len..len + text.len())
        {
            free.copy_from_slice(text.as_bytes());
            self.len += u8::try_from(text.len()).map_err(|_| fmt::Error)?;
            return Ok(());
        }
        if self.long.is_empty() {
            self.long
                .push_str(std::str::from_utf8(&self.bytes[..len]).unwrap_or_default());
        }
        self.long.push_str(text);
        Ok(())
    }
}

impl Default for Text {
    fn default() -> Self {
        Self::from_static("")
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for Text {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self::inline(text).unwrap_or_else(|| Self(Repr::Shared(text.into())))
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self::inline(&text).unwrap_or_else(|| Self(Repr::Shared(text.into())))
    }
}

impl From<Arc<str>> for Text {
    fn from(text: Arc<str>) -> Self {
        Self(Repr::Shared(text))
    }
}

impl From<Text> for String {
    fn from(text: Text) -> Self {
        text.as_str().to_owned()
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl Eq for Text {}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialOrd for Text {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Text {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_bytes().cmp(other.as_bytes())
    }
}

impl Hash for Text {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), formatter)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::Text;
    use std::collections::BTreeMap;

    #[test]
    fn constant_and_shared_text_are_the_same_value() {
        let constant = Text::from_static("sheet_id");
        let shared = Text::from("sheet_id".to_owned());
        assert_eq!(constant, shared);
        assert_eq!(constant, "sheet_id");
        assert_eq!(format!("{constant} {shared:?}"), "sheet_id \"sheet_id\"");
        let (first, second) = (Text::from("a"), Text::from_static("b"));
        assert!(first < second);
        let map = BTreeMap::from([(constant, 1)]);
        assert_eq!(map.get("sheet_id"), Some(&1));
        assert_eq!(map.get(&shared), Some(&1));
        assert_eq!(String::from(shared), "sheet_id");
        assert_eq!(Text::default().as_str(), "");
        assert_eq!(size_of::<Text>(), 24);
    }

    #[test]
    fn short_and_long_text_keep_every_byte() {
        let short = "Däta!XFD1048576";
        let long = "a sheet name that is longer than the inline space!A1";
        for text in [short, long, "", "exactly twenty-two byt"] {
            assert_eq!(Text::from(text).as_str(), text);
            assert_eq!(Text::from(String::from(text)).as_str(), text);
            assert_eq!(Text::from_display(text).as_str(), text);
        }
        // Output that arrives in pieces crosses the inline limit mid-way.
        assert_eq!(
            Text::from_display(format_args!("{}!{}", "0123456789abcdefghij", "A1")),
            "0123456789abcdefghij!A1"
        );
        assert_eq!(
            Text::from_display(format_args!("{}!{}", "Data", "B12")),
            "Data!B12"
        );
        for spec in ["A1", "Z9", "AA10", "AZ99", "XFD1048576"] {
            let addr = teburu_core::address::CellAddr::parse_a1(spec).expect("addr");
            let text = Text::from_cell_addr(addr);
            assert_eq!(text.as_str(), spec);
            assert_eq!(
                Text::from_sheet_cell("Data", &text).as_str(),
                format!("Data!{spec}")
            );
            assert_eq!(
                Text::from_sheet_cell("VeryLongWorksheetNameForHeap", &text).as_str(),
                format!("VeryLongWorksheetNameForHeap!{spec}")
            );
            assert_eq!(
                Text::from_point_range_key("Data", &text).as_str(),
                format!("cell|single:Data|{spec}|-")
            );
            assert_eq!(
                Text::from_point_range_key("Sheet1", &text).as_str(),
                format!("cell|single:Sheet1|{spec}|-")
            );
        }
    }
}
