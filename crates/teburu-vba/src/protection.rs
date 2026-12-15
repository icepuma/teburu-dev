//! VBA project protection-state tracking (CMG/DPB/GC fields).
//!
//! `PROJECT` stream fields `CMG` (protection state), `DPB` (password), and
//! `GC` (visibility state) are obfuscated with the MS-OVBA data encryption
//! scheme (sections 2.4.3/2.4.4). Parsing decodes and records the state without
//! ever modifying the project; execution remains rejected for any protected or
//! hidden project until a host password verifier approves it.

use std::fmt;

/// Protection flags from the decoded `CMG` protection-state field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ProtectionFlags {
    /// User elected to protect the project (`fUserProtected`).
    pub user_protected: bool,
    /// Host application elected to protect the project (`fHostProtected`).
    pub host_protected: bool,
    /// VBA editor elected to protect the project (`fVBEProtected`).
    pub vbe_protected: bool,
}

impl ProtectionFlags {
    /// Returns whether any protection bit is set.
    #[must_use]
    pub const fn any(self) -> bool {
        self.user_protected || self.host_protected || self.vbe_protected
    }

    /// Decodes the little-endian protection-state word.
    #[must_use]
    pub const fn from_word(word: u32) -> Self {
        Self {
            user_protected: word & 1 != 0,
            host_protected: word & 2 != 0,
            vbe_protected: word & 4 != 0,
        }
    }

    /// Encodes the flags into the little-endian protection-state word.
    #[must_use]
    pub const fn to_word(self) -> u32 {
        let mut word = 0u32;
        if self.user_protected {
            word |= 1;
        }
        if self.host_protected {
            word |= 2;
        }
        if self.vbe_protected {
            word |= 4;
        }
        word
    }
}

/// Decoded protection state from the `CMG` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProtectionState {
    /// No protection flags are set, or protection fields were absent.
    Unprotected,
    /// One or more protection flags are set.
    Protected(ProtectionFlags),
    /// Protection fields were present but could not be decoded reliably.
    Unknown,
}

/// Decoded project visibility from the `GC` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectVisibility {
    /// Project is visible (`GC` data byte `0xFF`, the default).
    Visible,
    /// Project is hidden (`GC` data byte `0x00`).
    Hidden,
    /// Visibility could not be decoded.
    Unknown,
}

/// Decoded MS-OVBA Password Hash Data Structure (29 bytes decrypted `DPB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordHashData {
    /// 4-byte `Key` salt used by the password hash algorithm.
    pub key: [u8; 4],
    /// 20-byte SHA-1 password hash (`PasswordHash`).
    pub hash: [u8; 20],
}

/// Parsed protection and visibility state of a VBA project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectProtection {
    /// Protection flags decoded from `CMG`.
    pub state: ProtectionState,
    /// Visibility decoded from `GC`.
    pub visibility: ProjectVisibility,
    /// Whether `DPB` indicates a password is set, if `DPB` was decodable.
    pub password_protected: Option<bool>,
    /// Raw hexadecimal `CMG` value when present.
    pub raw_cmg: Option<String>,
    /// Raw hexadecimal `DPB` value when present.
    pub raw_dpb: Option<String>,
    /// Raw hexadecimal `GC` value when present.
    pub raw_gc: Option<String>,
    /// Decode failure description when any protection field was malformed.
    pub decode_error: Option<String>,
    /// Decoded password hash when `DPB` contains the MS-OVBA password hash
    /// data structure (29 bytes). Synthetic/nonstandard `DPB` payloads leave
    /// this `None` and remain unverifiable.
    pub password_hash: Option<PasswordHashData>,
}

impl Default for ProjectProtection {
    fn default() -> Self {
        Self {
            state: ProtectionState::Unprotected,
            visibility: ProjectVisibility::Visible,
            password_protected: None,
            raw_cmg: None,
            raw_dpb: None,
            raw_gc: None,
            decode_error: None,
            password_hash: None,
        }
    }
}

impl ProjectProtection {
    /// Returns whether execution must be rejected unless a password verifier
    /// explicitly approves the project.
    ///
    /// Missing protection fields are treated as unprotected (matching the
    /// spec default). Protected flags, a password hash/plain password, hidden
    /// visibility, unknown visibility, or malformed obfuscation fields all
    /// require verification. Parsing itself always succeeds regardless of this
    /// state.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        if self.decode_error.is_some() {
            return true;
        }
        match self.state {
            ProtectionState::Protected(flags) if flags.any() => return true,
            ProtectionState::Unknown => return true,
            ProtectionState::Unprotected | ProtectionState::Protected(_) => {}
        }
        if self.password_protected == Some(true) {
            return true;
        }
        !matches!(self.visibility, ProjectVisibility::Visible)
    }

    /// Returns a short description of why the project is locked.
    #[must_use]
    pub fn lock_reason(&self) -> Option<String> {
        if self.decode_error.is_some() {
            return Some("protection fields could not be decoded".to_string());
        }
        if let ProtectionState::Protected(flags) = self.state
            && flags.any()
        {
            let mut parts = Vec::new();
            if flags.user_protected {
                parts.push("user");
            }
            if flags.host_protected {
                parts.push("host");
            }
            if flags.vbe_protected {
                parts.push("vbe");
            }
            return Some(format!("protected by {}", parts.join(", ")));
        }
        if self.password_protected == Some(true) {
            return Some("password-protected".to_string());
        }
        match self.visibility {
            ProjectVisibility::Visible => None,
            ProjectVisibility::Hidden => Some("hidden project".to_string()),
            ProjectVisibility::Unknown => Some("unknown project visibility".to_string()),
        }
    }
}

impl fmt::Display for ProjectProtection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.lock_reason() {
            Some(reason) => formatter.write_str(&reason),
            None => formatter.write_str("unprotected"),
        }
    }
}

/// Decodes obfuscated `CMG`/`DPB`/`GC` values into a [`ProjectProtection`].
///
/// `project_id` is the `ID` value from the `PROJECT` stream including quotes
/// stripped (for example `{GUID}`); it is used to validate the encryption
/// checksum when available. Malformed fields are recorded in
/// [`ProjectProtection::decode_error`] and never fail project parsing.
pub(crate) fn decode_protection(
    project_id: Option<&str>,
    raw_cmg: Option<&str>,
    raw_dpb: Option<&str>,
    raw_gc: Option<&str>,
) -> ProjectProtection {
    let mut protection = ProjectProtection {
        raw_cmg: raw_cmg.map(str::to_owned),
        raw_dpb: raw_dpb.map(str::to_owned),
        raw_gc: raw_gc.map(str::to_owned),
        ..ProjectProtection::default()
    };

    let mut error: Option<String> = None;
    if let Some(hex) = raw_cmg {
        match decode_obfuscated(hex, project_id) {
            Ok(data) if data.len() == 4 => {
                let word = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                let flags = ProtectionFlags::from_word(word);
                protection.state = if flags.any() {
                    ProtectionState::Protected(flags)
                } else {
                    ProtectionState::Unprotected
                };
            }
            Ok(data) => {
                error = Some(format!("CMG decoded to {} bytes, expected 4", data.len()));
                protection.state = ProtectionState::Unknown;
            }
            Err(detail) => {
                error = Some(format!("CMG: {detail}"));
                protection.state = ProtectionState::Unknown;
            }
        }
    }

    if let Some(hex) = raw_dpb {
        match decode_obfuscated(hex, project_id) {
            Ok(data) if data.len() == 1 && data[0] == 0 => {
                protection.password_protected = Some(false);
            }
            Ok(data) => {
                protection.password_protected = Some(true);
                if data.len() == 29 {
                    match parse_password_hash(&data) {
                        Ok(hash) => protection.password_hash = Some(hash),
                        Err(detail) => {
                            if error.is_none() {
                                error = Some(format!("DPB password hash: {detail}"));
                            }
                        }
                    }
                }
            }
            Err(detail) => {
                if error.is_none() {
                    error = Some(format!("DPB: {detail}"));
                }
                protection.password_protected = None;
            }
        }
    }

    if let Some(hex) = raw_gc {
        match decode_obfuscated(hex, project_id) {
            Ok(data) if data.len() == 1 && data[0] == 0xFF => {
                protection.visibility = ProjectVisibility::Visible;
            }
            Ok(data) if data.len() == 1 && data[0] == 0x00 => {
                protection.visibility = ProjectVisibility::Hidden;
            }
            Ok(data) => {
                if error.is_none() {
                    error = Some(format!("GC decoded to unexpected data {data:02X?}"));
                }
                protection.visibility = ProjectVisibility::Unknown;
            }
            Err(detail) => {
                if error.is_none() {
                    error = Some(format!("GC: {detail}"));
                }
                protection.visibility = ProjectVisibility::Unknown;
            }
        }
    }

    protection.decode_error = error;
    protection
}

fn checksum_project_id(project_id: &str) -> u8 {
    let mut checksum = 0u8;
    for byte in project_id.as_bytes() {
        checksum = checksum.wrapping_add(*byte);
    }
    checksum
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_hex(hex: &str) -> Result<Vec<u8>, String> {
    let bytes = hex.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("odd number of hexadecimal digits".to_string());
    }
    let pairs = bytes.as_chunks::<2>().0;
    let mut out = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let high = hex_value(pair[0]).ok_or_else(|| "invalid hexadecimal digit".to_string())?;
        let low = hex_value(pair[1]).ok_or_else(|| "invalid hexadecimal digit".to_string())?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    out
}

/// Decodes an MS-OVBA Encrypted Data Structure value.
pub(crate) fn decode_obfuscated(hex: &str, project_id: Option<&str>) -> Result<Vec<u8>, String> {
    let bytes = decode_hex(hex)?;
    if bytes.len() < 3 {
        return Err("encrypted value is shorter than 3 bytes".to_string());
    }
    let seed = bytes[0];
    let version_enc = bytes[1];
    let proj_key_enc = bytes[2];
    let version = version_enc ^ seed;
    if version != 2 {
        return Err(format!("unsupported encryption version {version}"));
    }
    let proj_key = proj_key_enc ^ seed;
    if let Some(project_id) = project_id {
        let expected = checksum_project_id(project_id);
        if proj_key != expected {
            return Err(format!(
                "project key checksum mismatch (found 0x{proj_key:02X}, expected 0x{expected:02X})"
            ));
        }
    }
    let ignored_len = usize::from((seed & 6) / 2);
    let needed = 3 + ignored_len + 4;
    if bytes.len() < needed {
        return Err("encrypted value is truncated".to_string());
    }
    let mut unencrypted_byte1 = proj_key;
    let mut encrypted_byte1 = proj_key_enc;
    let mut encrypted_byte2 = version_enc;
    let mut position = 3;
    for _ in 0..ignored_len {
        let byte_enc = bytes[position];
        position += 1;
        let byte = byte_enc ^ encrypted_byte2.wrapping_add(unencrypted_byte1);
        encrypted_byte2 = encrypted_byte1;
        encrypted_byte1 = byte_enc;
        unencrypted_byte1 = byte;
    }
    let mut length = 0usize;
    for index in 0..4 {
        let byte_enc = bytes[position];
        position += 1;
        let byte = byte_enc ^ encrypted_byte2.wrapping_add(unencrypted_byte1);
        length |= usize::from(byte) << (index * 8);
        encrypted_byte2 = encrypted_byte1;
        encrypted_byte1 = byte_enc;
        unencrypted_byte1 = byte;
    }
    if length != bytes.len() - position {
        return Err(format!(
            "declared data length {length} does not match {} remaining bytes",
            bytes.len() - position
        ));
    }
    let mut data = Vec::with_capacity(length);
    for _ in 0..length {
        let byte_enc = bytes[position];
        position += 1;
        let byte = byte_enc ^ encrypted_byte2.wrapping_add(unencrypted_byte1);
        data.push(byte);
        encrypted_byte2 = encrypted_byte1;
        encrypted_byte1 = byte_enc;
        unencrypted_byte1 = byte;
    }
    Ok(data)
}

/// Parses a decrypted MS-OVBA Password Hash Data Structure (29 bytes).
///
/// # Errors
///
/// Returns a description when the length, terminator, or structure is invalid.
pub fn parse_password_hash(data: &[u8]) -> Result<PasswordHashData, String> {
    if data.len() != 29 {
        return Err(format!(
            "password hash data structure must be 29 bytes, found {}",
            data.len()
        ));
    }
    if data[28] != 0 {
        return Err("password hash data structure terminator is not 0x00".to_string());
    }
    let bitfield = [data[1], data[2], data[3]];
    let mut key = [0u8; 4];
    let mut hash = [0u8; 20];
    let key_no_nulls = &data[4..8];
    let hash_no_nulls = &data[8..28];
    for (index, slot) in key.iter_mut().enumerate() {
        let used = bitfield[0] & (0x80 >> index) != 0;
        *slot = if used { key_no_nulls[index] } else { 0 };
    }
    for (index, slot) in hash.iter_mut().enumerate() {
        let used = if index < 4 {
            bitfield[0] & (0x08 >> index) != 0
        } else if index < 12 {
            bitfield[1] & (1 << (index - 4)) != 0
        } else {
            bitfield[2] & (1 << (index - 12)) != 0
        };
        *slot = if used { hash_no_nulls[index] } else { 0 };
    }
    Ok(PasswordHashData { key, hash })
}

/// Encodes a Password Hash Data Structure (29 bytes) for the given password
/// MBCS bytes and key salt.
#[must_use]
pub fn encode_password_hash(password_mbcs: &[u8], key: [u8; 4]) -> [u8; 29] {
    let mut buffer = Vec::with_capacity(password_mbcs.len() + 4);
    buffer.extend_from_slice(password_mbcs);
    buffer.extend_from_slice(&key);
    let digest = sha1(&buffer);
    let mut out = [0u8; 29];
    out[0] = 0xFF;
    let mut bitfield = [0u8; 3];
    for (index, byte) in key.iter().enumerate() {
        if *byte != 0 {
            bitfield[0] |= 0x80 >> index;
            out[4 + index] = *byte;
        } else {
            out[4 + index] = 0x01;
        }
    }
    for (index, byte) in digest.iter().enumerate() {
        if *byte != 0 {
            if index < 4 {
                bitfield[0] |= 0x08 >> index;
            } else if index < 12 {
                bitfield[1] |= 1 << (index - 4);
            } else {
                bitfield[2] |= 1 << (index - 12);
            }
            out[8 + index] = *byte;
        } else {
            out[8 + index] = 0x01;
        }
    }
    out[1] = bitfield[0];
    out[2] = bitfield[1];
    out[3] = bitfield[2];
    out[28] = 0;
    out
}

/// Verifies a password against decoded MS-OVBA password hash data.
///
/// The hash algorithm is `SHA-1(password_mbcs || Key)` per MS-OVBA 2.4.4.4.
#[must_use]
pub fn verify_password_hash(data: &PasswordHashData, password_mbcs: &[u8]) -> bool {
    let mut buffer = Vec::with_capacity(password_mbcs.len() + 4);
    buffer.extend_from_slice(password_mbcs);
    buffer.extend_from_slice(&data.key);
    let digest = sha1(&buffer);
    let mut difference = 0u8;
    for (left, right) in digest.iter().zip(data.hash.iter()) {
        difference |= left ^ right;
    }
    difference == 0
}

/// In-house SHA-1 (RFC 3174) used by the MS-OVBA password hash verifier.
#[must_use]
pub fn sha1(input: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut message = input.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0u32; 80];
    for chunk in message.as_chunks::<64>().0 {
        for (index, word) in w.iter_mut().take(16).enumerate() {
            let offset = index * 4;
            *word = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        for index in 16..80 {
            w[index] = (w[index - 3] ^ w[index - 8] ^ w[index - 14] ^ w[index - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (index, word) in w.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (index, word) in [h0, h1, h2, h3, h4].iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Encrypts data per MS-OVBA section 2.4.3.2 for synthetic fixtures.
pub(crate) fn encode_obfuscated(data: &[u8], project_id: &str, seed: u8) -> String {
    let version_enc = seed ^ 2;
    let proj_key = checksum_project_id(project_id);
    let proj_key_enc = seed ^ proj_key;
    let mut unencrypted_byte1 = proj_key;
    let mut encrypted_byte1 = proj_key_enc;
    let mut encrypted_byte2 = version_enc;
    let mut out = vec![seed, version_enc, proj_key_enc];
    let ignored_len = usize::from((seed & 6) / 2);
    for index in 0..ignored_len {
        let plain = 0xA5u8.wrapping_add(index as u8);
        let byte_enc = plain ^ encrypted_byte2.wrapping_add(unencrypted_byte1);
        out.push(byte_enc);
        encrypted_byte2 = encrypted_byte1;
        encrypted_byte1 = byte_enc;
        unencrypted_byte1 = plain;
    }
    let length_bytes = (data.len() as u32).to_le_bytes();
    for plain in length_bytes {
        let byte_enc = plain ^ encrypted_byte2.wrapping_add(unencrypted_byte1);
        out.push(byte_enc);
        encrypted_byte2 = encrypted_byte1;
        encrypted_byte1 = byte_enc;
        unencrypted_byte1 = plain;
    }
    for &plain in data {
        let byte_enc = plain ^ encrypted_byte2.wrapping_add(unencrypted_byte1);
        out.push(byte_enc);
        encrypted_byte2 = encrypted_byte1;
        encrypted_byte1 = byte_enc;
        unencrypted_byte1 = plain;
    }
    encode_hex(&out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::decode_mbcs;

    #[test]
    fn encryption_roundtrips_all_seeds() {
        let project_id = "{C812BC5D-3DF7-4BA1-922A-65CF6CDF45FB}";
        for seed in 0..=255u8 {
            for data in [&b"\x00"[..], &[0xFF], &[0, 0, 0, 0], &[1, 2, 3, 4, 5]] {
                let encoded = encode_obfuscated(data, project_id, seed);
                let decoded = decode_obfuscated(&encoded, Some(project_id))
                    .expect("fixture encryption decodes");
                assert_eq!(decoded, data, "seed {seed}");
            }
        }
    }

    #[test]
    fn wild_vector_decodes_as_unprotected_visible() {
        let project_id = "{C812BC5D-3DF7-4BA1-922A-65CF6CDF45FB}";
        let protection = decode_protection(
            Some(project_id),
            Some("00022A282E282E282E282E"),
            Some("00022A2D2B2D2B2D"),
            Some("00022A2D2B2D2BD2"),
        );
        assert_eq!(protection.state, ProtectionState::Unprotected);
        assert_eq!(protection.visibility, ProjectVisibility::Visible);
        assert_eq!(protection.password_protected, Some(false));
        assert!(protection.decode_error.is_none());
        assert!(!protection.is_locked());
    }

    #[test]
    fn hidden_and_protected_projects_are_locked() {
        let project_id = "{11111111-2222-3333-4444-555555555555}";
        let cmg = encode_obfuscated(
            &ProtectionFlags {
                user_protected: true,
                host_protected: false,
                vbe_protected: true,
            }
            .to_word()
            .to_le_bytes(),
            project_id,
            2,
        );
        let dpb = encode_obfuscated(&[0u8; 29], project_id, 4);
        let gc = encode_obfuscated(&[0xFF], project_id, 6);
        let protection = decode_protection(
            Some(project_id),
            Some(cmg.as_str()),
            Some(dpb.as_str()),
            Some(gc.as_str()),
        );
        assert!(matches!(protection.state, ProtectionState::Protected(_)));
        assert_eq!(protection.password_protected, Some(true));
        assert!(protection.is_locked());

        let hidden_gc = encode_obfuscated(&[0x00], project_id, 2);
        let hidden = decode_protection(
            Some(project_id),
            Some(encode_obfuscated(&[0, 0, 0, 0], project_id, 2).as_str()),
            Some(encode_obfuscated(&[0], project_id, 2).as_str()),
            Some(hidden_gc.as_str()),
        );
        assert_eq!(hidden.visibility, ProjectVisibility::Hidden);
        assert!(hidden.is_locked());
    }

    #[test]
    fn malformed_protection_preserves_raw_values_and_marks_unknown() {
        let protection = decode_protection(None, Some("not-hex"), None, None);
        assert_eq!(protection.state, ProtectionState::Unknown);
        assert_eq!(protection.raw_cmg.as_deref(), Some("not-hex"));
        assert!(protection.is_locked());
        assert!(protection.decode_error.is_some());
    }

    #[test]
    fn mbcs_encoding_helpers_roundtrip_shift_jis() {
        let encoded = crate::encoding::encode_mbcs(932, "日本語").expect("shift-jis encodable");
        let (decoded, had_errors) = decode_mbcs(932, &encoded).expect("supported");
        assert!(!had_errors);
        assert_eq!(decoded, "日本語");
    }
}
