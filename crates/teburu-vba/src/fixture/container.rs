use super::{
    Cursor, FixtureError, FixtureReference, ModuleKind, VbaProjectBuilder, Write, encode_mbcs,
    encode_utf16le,
};

impl VbaProjectBuilder {
    pub(super) fn build_project_wm(&self) -> Result<Vec<u8>, FixtureError> {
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

    pub(super) fn build_dir(&self) -> Result<Vec<u8>, FixtureError> {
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

pub(super) fn validate_name(kind: &str, name: &str) -> Result<(), FixtureError> {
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

pub(super) fn escape_project_value(value: &str) -> String {
    value.replace('"', "\"\"")
}

/// Rewrites CFB directory-entry creation/modified timestamps to a fixed value
/// so synthetic fixture bytes are deterministic across runs and platforms.
///
/// The `cfb` writer stamps root/storage entries with `SystemTime::now()`;
/// normalization happens after serialization so no clock value survives in the
/// fixture. Only directory-entry timestamps are touched.
pub(super) fn normalize_cfb_timestamps(bytes: &mut [u8]) -> Result<(), FixtureError> {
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

pub(super) fn write_cfb_stream(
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
