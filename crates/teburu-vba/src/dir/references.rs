use super::{
    DirModuleType, RawBytes, RawModule, RawReference, RawText, Reader, ReferenceKind, VbaResult,
    VbaWarning, dir_error, push_warning, read_text_pair,
};

pub(super) fn parse_reference(
    reader: &mut Reader<'_>,
    id: u16,
    name: Option<RawText>,
    record_offset: usize,
    warnings: &mut Vec<VbaWarning>,
) -> VbaResult<RawReference> {
    let mut reference = RawReference::default();
    match id {
        0x000D => {
            reference.kind = Some(ReferenceKind::Registered);
            let size = reader.read_u32()?;
            let size = usize::try_from(size)
                .map_err(|_| dir_error(record_offset, "reference size too large"))?;
            let body_offset = reader.offset();
            let body = reader.read_bytes(size)?;
            let mut sub = Reader::sub(body, body_offset);
            let (libid, offset) = sub.read_len_vec()?;
            reference.libid = Some(RawBytes {
                bytes: libid,
                offset,
            });
            let _reserved1 = sub.read_u32()?;
            let _reserved2 = sub.read_u16()?;
            if sub.remaining() > 0 {
                push_warning(
                    warnings,
                    VbaWarning::new(
                        "vba.dir.reference_trailing_bytes",
                        "trailing bytes in REFERENCEREGISTERED ignored",
                        Some(sub.offset()),
                    ),
                );
            }
        }
        0x000E => {
            reference.kind = Some(ReferenceKind::Project);
            let size = reader.read_u32()?;
            let size = usize::try_from(size)
                .map_err(|_| dir_error(record_offset, "reference size too large"))?;
            let body_offset = reader.offset();
            let body = reader.read_bytes(size)?;
            let mut sub = Reader::sub(body, body_offset);
            let (absolute, abs_offset) = sub.read_len_vec()?;
            reference.project_absolute = Some(RawBytes {
                bytes: absolute,
                offset: abs_offset,
            });
            let (relative, rel_offset) = sub.read_len_vec()?;
            reference.project_relative = Some(RawBytes {
                bytes: relative,
                offset: rel_offset,
            });
            reference.major_version = Some(sub.read_u32()?);
            reference.minor_version = Some(sub.read_u16()?);
            if sub.remaining() > 0 {
                push_warning(
                    warnings,
                    VbaWarning::new(
                        "vba.dir.reference_trailing_bytes",
                        "trailing bytes in REFERENCEPROJECT ignored",
                        Some(sub.offset()),
                    ),
                );
            }
        }
        0x002F => {
            reference.kind = Some(ReferenceKind::Control);
            let twiddled_size = reader.read_u32()?;
            let twiddled_size = usize::try_from(twiddled_size)
                .map_err(|_| dir_error(record_offset, "reference size too large"))?;
            let twiddled_offset = reader.offset();
            let twiddled = reader.read_bytes(twiddled_size)?;
            let mut sub = Reader::sub(twiddled, twiddled_offset);
            let (twiddled_libid, offset) = sub.read_len_vec()?;
            reference.libid = Some(RawBytes {
                bytes: twiddled_libid,
                offset,
            });
            let _reserved1 = sub.read_u32()?;
            let _reserved2 = sub.read_u16()?;
            if sub.remaining() > 0 {
                push_warning(
                    warnings,
                    VbaWarning::new(
                        "vba.dir.reference_trailing_bytes",
                        "trailing bytes in REFERENCECONTROL twiddled data ignored",
                        Some(sub.offset()),
                    ),
                );
            }
            if reader.peek_u16() == Some(0x0016) {
                let name_offset = reader.offset();
                let _name_id = reader.read_u16()?;
                let (mbcs, _) = reader.read_len_vec()?;
                let _reserved = reader.read_u16()?;
                let (unicode, _) = reader.read_len_vec()?;
                reference.extended_name = Some(RawText {
                    mbcs,
                    unicode: Some(unicode),
                    offset: name_offset,
                });
            }
            let reserved3_offset = reader.offset();
            let reserved3 = reader.read_u16()?;
            if reserved3 != 0x0030 {
                return Err(dir_error(
                    reserved3_offset,
                    format!("expected REFERENCECONTROL reserved 0x0030, found 0x{reserved3:04X}"),
                ));
            }
            let extended_size = reader.read_u32()?;
            let extended_size = usize::try_from(extended_size)
                .map_err(|_| dir_error(record_offset, "reference size too large"))?;
            let extended_offset = reader.offset();
            let extended = reader.read_bytes(extended_size)?;
            let mut ext = Reader::sub(extended, extended_offset);
            let (extended_libid, offset) = ext.read_len_vec()?;
            reference.libid_extended = Some(RawBytes {
                bytes: extended_libid,
                offset,
            });
            let _reserved4 = ext.read_u32()?;
            let _reserved5 = ext.read_u16()?;
            let guid_bytes = ext.read_bytes(16)?;
            let mut original = [0u8; 16];
            original.copy_from_slice(guid_bytes);
            reference.original_type_lib = Some(original);
            reference.cookie = Some(ext.read_u32()?);
            if ext.remaining() > 0 {
                push_warning(
                    warnings,
                    VbaWarning::new(
                        "vba.dir.reference_trailing_bytes",
                        "trailing bytes in REFERENCECONTROL extended data ignored",
                        Some(ext.offset()),
                    ),
                );
            }
        }
        0x0033 => {
            let (original_libid, offset) = reader.read_len_vec()?;
            let original = RawBytes {
                bytes: original_libid,
                offset,
            };
            let inner_offset = reader.offset();
            let inner_id = reader.read_u16()?;
            if !matches!(inner_id, 0x000D | 0x000E | 0x002F) {
                return Err(dir_error(
                    inner_offset,
                    format!("REFERENCEORIGINAL contains unsupported reference id 0x{inner_id:04X}"),
                ));
            }
            let mut inner = parse_reference(reader, inner_id, name, inner_offset, warnings)?;
            inner.libid_original = Some(original);
            return Ok(inner);
        }
        other => {
            return Err(dir_error(
                record_offset,
                format!("unsupported reference record id 0x{other:04X}"),
            ));
        }
    }
    reference.name = name;
    Ok(reference)
}

pub(super) fn parse_modules(
    reader: &mut Reader<'_>,
    record_offset: usize,
    warnings: &mut Vec<VbaWarning>,
) -> VbaResult<Vec<RawModule>> {
    let size = reader.read_u32()?;
    if size != 2 {
        return Err(dir_error(
            record_offset,
            format!("PROJECTMODULES size is {size}, expected 2"),
        ));
    }
    let count = usize::from(reader.read_u16()?);
    let cookie_offset = reader.offset();
    let cookie_id = reader.read_u16()?;
    if cookie_id != 0x0013 {
        return Err(dir_error(
            cookie_offset,
            format!("expected PROJECTCOOKIE id 0x0013, found 0x{cookie_id:04X}"),
        ));
    }
    let cookie_size = reader.read_u32()?;
    if cookie_size != 2 {
        return Err(dir_error(
            cookie_offset,
            format!("PROJECTCOOKIE size is {cookie_size}, expected 2"),
        ));
    }
    let _cookie = reader.read_u16()?;

    let mut modules = Vec::new();
    for _ in 0..count {
        modules.push(parse_module(reader, warnings)?);
    }
    Ok(modules)
}

fn parse_module(reader: &mut Reader<'_>, warnings: &mut Vec<VbaWarning>) -> VbaResult<RawModule> {
    let record_offset = reader.offset();
    let mut module = RawModule {
        offset: record_offset,
        ..RawModule::default()
    };
    let mut name_mbcs: Option<RawText> = None;
    let mut name_unicode: Option<RawText> = None;

    loop {
        let sub_offset = reader.offset();
        if reader.remaining() == 0 {
            return Err(dir_error(sub_offset, "unterminated MODULE record"));
        }
        let id = reader.read_u16()?;
        match id {
            0x0019 => {
                let (mbcs, offset) = reader.read_len_vec()?;
                name_mbcs = Some(RawText {
                    mbcs,
                    unicode: None,
                    offset,
                });
            }
            0x0047 => {
                let (unicode, offset) = reader.read_len_vec()?;
                name_unicode = Some(RawText {
                    mbcs: Vec::new(),
                    unicode: Some(unicode),
                    offset,
                });
            }
            0x001A => {
                let text = read_text_pair(reader, sub_offset)?;
                module.stream_name = Some(text);
            }
            0x001C => {
                let text = read_text_pair(reader, sub_offset)?;
                module.doc_string = Some(text);
            }
            0x0031 => {
                let size = reader.read_u32()?;
                if size != 4 {
                    return Err(dir_error(
                        sub_offset,
                        format!("MODULEOFFSET size is {size}, expected 4"),
                    ));
                }
                module.text_offset = Some(reader.read_u32()?);
            }
            0x001E => {
                let size = reader.read_u32()?;
                if size != 4 {
                    return Err(dir_error(
                        sub_offset,
                        format!("MODULEHELPCONTEXT size is {size}, expected 4"),
                    ));
                }
                module.help_context = Some(reader.read_u32()?);
            }
            0x002C => {
                let size = reader.read_u32()?;
                if size != 2 {
                    return Err(dir_error(
                        sub_offset,
                        format!("MODULECOOKIE size is {size}, expected 2"),
                    ));
                }
                module.cookie = Some(reader.read_u16()?);
            }
            0x0021 => {
                let _reserved = reader.read_bytes(4)?;
                module.module_type = Some(DirModuleType::Procedural);
            }
            0x0022 => {
                let _reserved = reader.read_bytes(4)?;
                module.module_type = Some(DirModuleType::DocumentClassDesigner);
            }
            0x0025 => {
                let _reserved = reader.read_bytes(4)?;
                module.read_only = true;
            }
            0x0028 => {
                let _reserved = reader.read_bytes(4)?;
                module.private = true;
            }
            0x002B => {
                let _reserved = reader.read_bytes(4)?;
                break;
            }
            _ => {
                let size_u32 = reader.read_u32()?;
                let size = usize::try_from(size_u32)
                    .map_err(|_| dir_error(sub_offset, "module record size too large"))?;
                let _ = reader.read_bytes(size)?;
                push_warning(
                    warnings,
                    VbaWarning::new(
                        "vba.dir.unknown_module_record",
                        format!("unknown module record 0x{id:04X} skipped"),
                        Some(sub_offset),
                    ),
                );
            }
        }
    }

    if let Some(mbcs) = name_mbcs {
        let unicode = name_unicode.and_then(|mut text| text.unicode.take());
        module.name = Some(RawText {
            mbcs: mbcs.mbcs,
            unicode,
            offset: mbcs.offset,
        });
    } else if let Some(unicode) = name_unicode {
        module.name = Some(unicode);
    }

    Ok(module)
}
