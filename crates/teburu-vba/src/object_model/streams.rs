use super::{
    AdoStreamState, CallArg, DictionaryState, ObjectError, ObjectModelState, TextStreamState,
    Value, VbaArray, VbaType, arg_string, array_to_cells, bind_args, error_number, host_error_vba,
    method_unsupported, value_to_i64, value_to_string,
};

pub(crate) const MAX_STREAM_BYTES: usize = 1_048_576;

fn check_stream_growth(current: usize, added: usize, name: &str) -> Result<(), ObjectError> {
    let next = current.checked_add(added).ok_or_else(|| ObjectError::Vba {
        number: 7,
        description: format!("{name} payload exceeds 1 MiB"),
    })?;
    if next > MAX_STREAM_BYTES {
        return Err(ObjectError::Vba {
            number: 7,
            description: format!("{name} payload exceeds 1 MiB"),
        });
    }
    Ok(())
}

pub(super) fn call_fso(
    _state: &mut ObjectModelState,
    name: Option<&str>,
    _args: &[CallArg],
) -> Result<Value, ObjectError> {
    Err(ObjectError::Unsupported {
        code: "vba.object.fso_requires_interpreter",
        feature: format!("FileSystemObject.{}", name.unwrap_or("default")),
        detail: "FileSystemObject operations must be dispatched through the VFS capability bridge"
            .to_string(),
    })
}

pub(super) fn call_dictionary(
    state: &mut ObjectModelState,
    dictionary: &mut DictionaryState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("item") => {
            let key = arg_string(args, "Dictionary.Item", &["Key"], 0)?;
            let Some(index) = state.dict_position(dictionary, &key) else {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: format!("Dictionary key '{key}' not found"),
                });
            };
            Ok(dictionary.entries[index].1.clone())
        }
        Some("add") => {
            let bound = bind_args("Dictionary.Add", &["Key", "Item"], 2, args)?;
            let key = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Dictionary.Add requires Key".to_string(),
            })?)?;
            let item = bound[1].clone().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Dictionary.Add requires Item".to_string(),
            })?;
            if state.dict_position(dictionary, &key).is_some() {
                return Err(ObjectError::Vba {
                    number: 457,
                    description: format!("Dictionary key '{key}' already exists"),
                });
            }
            if dictionary.entries.len() >= dictionary.max_entries {
                return Err(ObjectError::Vba {
                    number: 7,
                    description: format!(
                        "Dictionary entry limit {} exceeded",
                        dictionary.max_entries
                    ),
                });
            }
            let pos = dictionary.entries.len();
            dictionary.entries.push((key.clone(), item));
            state.dict_record_insert(dictionary, &key, pos);
            Ok(Value::Empty)
        }
        Some("exists") => {
            let key = arg_string(args, "Dictionary.Exists", &["Key"], 0)?;
            Ok(Value::Bool(state.dict_position(dictionary, &key).is_some()))
        }
        Some("keys") => Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
            VbaArray::from_elements(
                dictionary
                    .entries
                    .iter()
                    .map(|(key, _)| Value::String(key.clone()))
                    .collect(),
                VbaType::Variant,
            ),
        )))),
        Some("items") => Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
            VbaArray::from_elements(
                dictionary
                    .entries
                    .iter()
                    .map(|(_, value)| value.clone())
                    .collect(),
                VbaType::Variant,
            ),
        )))),
        Some("remove") => {
            let key = arg_string(args, "Dictionary.Remove", &["Key"], 0)?;
            let Some(index) = state.dict_position(dictionary, &key) else {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: format!("Dictionary key '{key}' not found"),
                });
            };
            dictionary.entries.remove(index);
            state.dict_invalidate();
            Ok(Value::Empty)
        }
        Some("removeall") => {
            dictionary.entries.clear();
            state.dict_invalidate();
            Ok(Value::Empty)
        }
        Some("hashkey") => {
            let key = arg_string(args, "Dictionary.HashKey", &["Key"], 0)?;
            let hash = key.bytes().fold(0u32, |accumulator, byte| {
                accumulator.wrapping_mul(31).wrapping_add(u32::from(byte))
            });
            Ok(Value::Long(hash as i32))
        }
        Some(other) => {
            let _ = state;
            Err(method_unsupported("Dictionary", other))
        }
    }
}

pub(super) fn get_text_stream_member(
    stream: &TextStreamState,
    lower: &str,
) -> Result<Value, ObjectError> {
    match lower {
        "atendofstream" | "atendline" => {
            let content = String::from_utf8_lossy(&stream.content);
            let remaining = content.get(stream.position..).unwrap_or("");
            let at_end = if lower == "atendofstream" {
                remaining.is_empty()
            } else {
                remaining.is_empty() || remaining.starts_with('\n') || remaining.starts_with("\r\n")
            };
            Ok(Value::Bool(at_end))
        }
        "line" => {
            let content = String::from_utf8_lossy(&stream.content);
            let consumed = content
                .get(..stream.position.min(content.len()))
                .unwrap_or("")
                .matches('\n')
                .count();
            Ok(Value::Long(consumed as i32 + 1))
        }
        "column" => Ok(Value::Long(1)),
        _ => Err(method_unsupported("TextStream", lower)),
    }
}

pub(super) fn set_text_stream_member(
    stream: &mut TextStreamState,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    match lower {
        "line" => {
            let line = value_to_i64(value)?;
            let _ = line;
            Err(method_unsupported("TextStream", "Line (write)"))
        }
        "column" => {
            let _ = value;
            Err(method_unsupported("TextStream", "Column"))
        }
        _ => {
            let _ = stream;
            Err(method_unsupported("TextStream", lower))
        }
    }
}

pub(super) fn call_text_stream(
    stream: &mut TextStreamState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("readall") => {
            let content = String::from_utf8_lossy(&stream.content).into_owned();
            let remaining = content.get(stream.position..).unwrap_or("").to_string();
            stream.position = content.len();
            Ok(Value::String(remaining))
        }
        Some("readline") => {
            let content = String::from_utf8_lossy(&stream.content).into_owned();
            let remaining = content.get(stream.position..).unwrap_or("");
            if remaining.is_empty() {
                return Ok(Value::String(String::new()));
            }
            let (line, advance) = match remaining.find(['\r', '\n']) {
                Some(index) => {
                    let mut advance = index;
                    let bytes = remaining.as_bytes();
                    if bytes.get(index) == Some(&b'\r') && bytes.get(index + 1) == Some(&b'\n') {
                        advance += 2;
                    } else {
                        advance += 1;
                    }
                    (remaining[..index].to_string(), advance)
                }
                None => (remaining.to_string(), remaining.len()),
            };
            stream.position = stream.position.saturating_add(advance);
            Ok(Value::String(line))
        }
        Some("read") => {
            let count = args
                .first()
                .and_then(|arg| arg.value.as_ref())
                .map(value_to_i64)
                .transpose()?
                .unwrap_or(0);
            let count = usize::try_from(count.max(0)).unwrap_or(usize::MAX);
            let start = stream.position.min(stream.content.len());
            let end = start.saturating_add(count).min(stream.content.len());
            let slice = stream.content[start..end].to_vec();
            stream.position = end;
            Ok(Value::String(String::from_utf8_lossy(&slice).into_owned()))
        }
        Some("write" | "writeline") => {
            require_open_stream(stream)?;
            if stream.mode == 1 {
                return Err(ObjectError::Vba {
                    number: 54,
                    description: "TextStream is opened for reading".to_string(),
                });
            }
            let text = arg_string(args, "TextStream.Write", &["Text"], 0)?;
            let is_line = name.is_some_and(|n| n.eq_ignore_ascii_case("writeline"));
            let added = text.len().saturating_add(usize::from(is_line) * 2);
            check_stream_growth(stream.content.len(), added, "TextStream")?;
            stream.content.extend_from_slice(text.as_bytes());
            if is_line {
                stream.content.extend_from_slice(b"\r\n");
            }
            stream.dirty = true;
            Ok(Value::Empty)
        }
        Some("writeblanklines") => {
            require_open_stream(stream)?;
            if stream.mode == 1 {
                return Err(ObjectError::Vba {
                    number: 54,
                    description: "TextStream is opened for reading".to_string(),
                });
            }
            let count = args
                .first()
                .and_then(|arg| arg.value.as_ref())
                .map(value_to_i64)
                .transpose()?
                .unwrap_or(0);
            let count = usize::try_from(count.max(0)).unwrap_or(usize::MAX);
            if count > 1024 {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "too many blank lines".to_string(),
                });
            }
            let added = count.saturating_mul(2);
            check_stream_growth(stream.content.len(), added, "TextStream")?;
            for _ in 0..count {
                stream.content.extend_from_slice(b"\r\n");
            }
            stream.dirty = true;
            Ok(Value::Empty)
        }
        Some("skip" | "skipline" | "close") => {
            if name.is_some_and(|n| n.eq_ignore_ascii_case("close")) {
                stream.closed = true;
                Ok(Value::Empty)
            } else {
                let count = args
                    .first()
                    .and_then(|arg| arg.value.as_ref())
                    .map(value_to_i64)
                    .transpose()?
                    .unwrap_or(0);
                let count = usize::try_from(count.max(0)).unwrap_or(usize::MAX);
                let content = String::from_utf8_lossy(&stream.content).into_owned();
                for _ in 0..count {
                    let remaining = content.get(stream.position..).unwrap_or("");
                    if remaining.is_empty() {
                        break;
                    }
                    if let Some(index) = remaining.find(['\r', '\n']) {
                        let advance = index
                            + if remaining.as_bytes().get(index) == Some(&b'\r')
                                && remaining.as_bytes().get(index + 1) == Some(&b'\n')
                            {
                                2
                            } else {
                                1
                            };
                        stream.position = stream.position.saturating_add(advance);
                    } else {
                        stream.position = content.len();
                    }
                }
                Ok(Value::Empty)
            }
        }
        _ => Err(method_unsupported("TextStream", name.unwrap_or("default"))),
    }
}

fn require_open_stream(stream: &TextStreamState) -> Result<(), ObjectError> {
    if stream.closed {
        return Err(ObjectError::Vba {
            number: 55,
            description: "TextStream is closed".to_string(),
        });
    }
    Ok(())
}

pub(super) fn get_ado_stream_member(
    stream: &AdoStreamState,
    lower: &str,
) -> Result<Value, ObjectError> {
    match lower {
        "size" => Ok(Value::Double(stream.data.len() as f64)),
        "position" => Ok(Value::Double(stream.position as f64)),
        "type" => Ok(Value::Long(stream.stream_type)),
        "charset" => Ok(Value::String(stream.charset.clone())),
        "state" => Ok(Value::Long(if stream.open { 1 } else { 0 })),
        _ => Err(method_unsupported("ADODB.Stream", lower)),
    }
}

pub(super) fn set_ado_stream_member(
    stream: &mut AdoStreamState,
    lower: &str,
    value: &Value,
) -> Result<(), ObjectError> {
    match lower {
        "position" => {
            let position = value_to_i64(value)?;
            let Ok(pos) = usize::try_from(position) else {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream.Position out of range".to_string(),
                });
            };
            if pos > stream.data.len() {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream.Position out of range".to_string(),
                });
            }
            stream.position = pos;
            Ok(())
        }
        "type" => {
            let stream_type = value_to_i64(value)?;
            if stream_type != 1 && stream_type != 2 {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream.Type must be 1 (binary) or 2 (text)".to_string(),
                });
            }
            stream.stream_type = stream_type as i32;
            Ok(())
        }
        "charset" => {
            let charset = value_to_string(value)?.to_ascii_lowercase();
            if !matches!(
                charset.as_str(),
                "utf-8" | "utf8" | "us-ascii" | "ascii" | "unicode" | "utf-16"
            ) {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: format!("ADODB.Stream.Charset '{charset}' is not supported"),
                });
            }
            stream.charset = charset;
            Ok(())
        }
        _ => Err(method_unsupported("ADODB.Stream", lower)),
    }
}

pub(super) fn call_ado_stream(
    state: &mut ObjectModelState,
    stream: &mut AdoStreamState,
    name: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    match name.map(str::to_ascii_lowercase).as_deref() {
        Some("open") => {
            stream.open = true;
            Ok(Value::Empty)
        }
        Some("close") => {
            stream.open = false;
            Ok(Value::Empty)
        }
        Some("writetext") => {
            if !stream.open {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream is not open".to_string(),
                });
            }
            let bound = bind_args("ADODB.Stream.WriteText", &["Data", "Options"], 1, args)?;
            let text = value_to_string(bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "WriteText requires Data".to_string(),
            })?)?;
            if stream.stream_type == 2 {
                let bytes = encode_ado_text(&stream.charset, &text)?;
                check_stream_growth(stream.data.len(), bytes.len(), "ADODB.Stream")?;
                stream.data.extend_from_slice(&bytes);
            } else {
                check_stream_growth(stream.data.len(), text.len(), "ADODB.Stream")?;
                stream.data.extend_from_slice(text.as_bytes());
            }
            Ok(Value::Empty)
        }
        Some("readtext") => {
            if !stream.open {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream is not open".to_string(),
                });
            }
            let bound = bind_args("ADODB.Stream.ReadText", &["NumChars"], 0, args)?;
            let count = bound
                .first()
                .and_then(|value| value.as_ref())
                .map(value_to_i64)
                .transpose()?
                .unwrap_or(-1);
            let decoded = decode_ado_text(&stream.charset, &stream.data);
            let remaining = decoded.get(stream.position..).unwrap_or("");
            let requested = if count < 0 {
                usize::MAX
            } else {
                usize::try_from(count).unwrap_or(usize::MAX)
            };
            let (text, advance) = if requested >= remaining.len() {
                (remaining.to_string(), remaining.len())
            } else {
                let boundary = remaining
                    .char_indices()
                    .map(|(index, _)| index)
                    .find(|index| *index >= requested)
                    .unwrap_or(remaining.len());
                (remaining[..boundary].to_string(), boundary)
            };
            stream.position = stream.position.saturating_add(advance);
            Ok(Value::String(text))
        }
        Some("write") => {
            if !stream.open {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream is not open".to_string(),
                });
            }
            let bound = bind_args("ADODB.Stream.Write", &["Buffer"], 1, args)?;
            let value = bound[0].as_ref().ok_or_else(|| ObjectError::Vba {
                number: error_number::ARGUMENT_NOT_OPTIONAL,
                description: "Write requires Buffer".to_string(),
            })?;
            let bytes = match value {
                Value::String(text) => {
                    check_stream_growth(stream.data.len(), text.len(), "ADODB.Stream")?;
                    text.as_bytes().to_vec()
                }
                Value::Array(_) => {
                    let cells = array_to_cells(value)?;
                    let remaining = MAX_STREAM_BYTES.saturating_sub(stream.data.len());
                    let mut bytes = Vec::new();
                    for row in cells {
                        for cell in row {
                            if bytes.len() >= remaining {
                                return Err(ObjectError::Vba {
                                    number: 7,
                                    description: "ADODB.Stream payload exceeds 1 MiB".to_string(),
                                });
                            }
                            match cell {
                                Value::Byte(byte) => bytes.push(byte),
                                Value::Integer(number) => bytes.push(number as u8),
                                other => {
                                    bytes.push(value_to_i64(&other)? as u8);
                                }
                            }
                        }
                    }
                    bytes
                }
                _ => {
                    return Err(ObjectError::Vba {
                        number: error_number::TYPE_MISMATCH,
                        description: "Write requires a byte array or string".to_string(),
                    });
                }
            };
            check_stream_growth(stream.data.len(), bytes.len(), "ADODB.Stream")?;
            stream.data.extend_from_slice(&bytes);
            Ok(Value::Empty)
        }
        Some("read") => {
            if !stream.open {
                return Err(ObjectError::Vba {
                    number: 5,
                    description: "ADODB.Stream is not open".to_string(),
                });
            }
            let bound = bind_args("ADODB.Stream.Read", &["NumBytes"], 1, args)?;
            let count = bound[0]
                .as_ref()
                .map(value_to_i64)
                .transpose()?
                .unwrap_or(0);
            let count = usize::try_from(count.max(0)).unwrap_or(usize::MAX);
            let start = stream.position.min(stream.data.len());
            let end = start.saturating_add(count).min(stream.data.len());
            let slice = stream.data[start..end].to_vec();
            stream.position = end;
            let elements: Vec<Value> = slice.into_iter().map(Value::Byte).collect();
            Ok(Value::Array(std::rc::Rc::new(std::cell::RefCell::new(
                VbaArray::from_elements(elements, VbaType::Byte),
            ))))
        }
        Some("position" | "size" | "type" | "charset" | "state") => {
            get_ado_stream_member(stream, name.unwrap_or(""))
        }
        Some("savetofile") => {
            let path = arg_string(args, "ADODB.Stream.SaveToFile", &["FileName"], 0)?;
            state
                .write_vfs_file(&path, &stream.data, false)
                .map_err(host_error_vba)?;
            Ok(Value::Empty)
        }
        Some("loadfromfile") => {
            let path = arg_string(args, "ADODB.Stream.LoadFromFile", &["FileName"], 0)?;
            let data = state.read_vfs_file(&path).map_err(host_error_vba)?;
            check_stream_growth(0, data.len(), "ADODB.Stream")?;
            stream.data = data;
            stream.position = 0;
            Ok(Value::Empty)
        }
        _ => Err(method_unsupported(
            "ADODB.Stream",
            name.unwrap_or("default"),
        )),
    }
}

fn encode_ado_text(charset: &str, text: &str) -> Result<Vec<u8>, ObjectError> {
    match charset {
        "utf-8" | "utf8" => Ok(text.as_bytes().to_vec()),
        "us-ascii" | "ascii" => {
            if text.is_ascii() {
                Ok(text.as_bytes().to_vec())
            } else {
                Err(ObjectError::Vba {
                    number: 5,
                    description: "text is not representable in US-ASCII".to_string(),
                })
            }
        }
        "unicode" | "utf-16" => {
            let mut bytes = Vec::new();
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            Ok(bytes)
        }
        _ => Err(ObjectError::Vba {
            number: 5,
            description: format!("unsupported charset '{charset}'"),
        }),
    }
}

fn decode_ado_text(charset: &str, data: &[u8]) -> String {
    match charset {
        "unicode" | "utf-16" => {
            let units: Vec<u16> = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(data).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_model::MemoryWorkbook;

    #[test]
    fn stream_growth_and_clamped_read_bounds_hold() {
        let err = check_stream_growth(0, MAX_STREAM_BYTES + 1, "ADODB.Stream")
            .expect_err("must reject > 1 MiB");
        assert!(matches!(err, ObjectError::Vba { number: 7, .. }));

        let mut text = TextStreamState {
            path: "a.txt".to_string(),
            content: vec![0xFF, 0xFE],
            position: 0,
            mode: 1,
            dirty: false,
            closed: false,
        };
        let _ = call_text_stream(&mut text, Some("ReadAll"), &[]).expect("ReadAll succeeds");
        assert!(text.position > text.content.len());
        let tail = call_text_stream(
            &mut text,
            Some("Read"),
            &[CallArg::positional(Value::Long(10))],
        )
        .expect("Read after oversized position clamps safely");
        assert_eq!(tail, Value::String(String::new()));

        let mut state = ObjectModelState::new(Box::new(MemoryWorkbook::new("Book1")));
        let mut ado = AdoStreamState {
            open: true,
            stream_type: 2,
            charset: "utf-16".to_string(),
            data: vec![0xAC, 0x20], // U+20AC: 2 bytes UTF-16 -> 3 bytes UTF-8
            position: 0,
        };
        let _ = call_ado_stream(&mut state, &mut ado, Some("ReadText"), &[])
            .expect("ReadText succeeds");
        assert!(ado.position > ado.data.len());
        let bytes = call_ado_stream(
            &mut state,
            &mut ado,
            Some("Read"),
            &[CallArg::positional(Value::Long(4))],
        )
        .expect("Read after UTF-16 ReadText clamps safely");
        assert!(matches!(bytes, Value::Array(arr) if arr.borrow().elements.is_empty()));
    }
}
