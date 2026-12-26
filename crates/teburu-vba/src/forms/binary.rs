//! MS-OFORMS 2.2.10. Decode the parent f stream only. Object data in
//! companion streams is never executed or used as a source of default values.
use super::{FormDesignerError, MAX_FORM_CONTROLS, RawControl, is_valid_control_name};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, FormDesignerError>;

fn bad() -> FormDesignerError {
    FormDesignerError {
        code: "vba.forms.malformed_designer",
        line: None,
        message: "invalid binary form record or length".into(),
    }
}

fn unsupported() -> FormDesignerError {
    FormDesignerError {
        code: "vba.forms.binary_designer_unsupported",
        line: None,
        message: "unsupported binary form layout or control class".into(),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }
    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(len).ok_or_else(bad)?;
        let bytes = self.bytes.get(self.pos..end).ok_or_else(bad)?;
        self.pos = end;
        Ok(bytes)
    }
    fn align(&mut self, n: usize) -> Result<()> {
        self.take((n - self.pos % n) % n)?;
        Ok(())
    }
    fn num(&mut self, n: usize) -> Result<u32> {
        let mut b = [0; 4];
        b.get_mut(..n)
            .ok_or_else(bad)?
            .copy_from_slice(self.take(n)?);
        Ok(u32::from_le_bytes(b))
    }
    fn record(&mut self, version: u32) -> Result<Self> {
        if self.num(2)? != version {
            return Err(unsupported());
        }
        let len = self.num(2)? as usize;
        Ok(Self::new(self.take(len)?))
    }
    fn string(&mut self, header: u32) -> Result<String> {
        let bytes = self.take((header & 0x7fff_ffff) as usize)?;
        let s = if header >> 31 == 1 {
            bytes.iter().copied().map(char::from).collect()
        } else {
            if !bytes.len().is_multiple_of(2) {
                return Err(bad());
            }
            let words = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>();
            String::from_utf16(&words).map_err(|_| bad())?
        };
        if s.contains('\0') {
            return Err(bad());
        }
        Ok(s)
    }
    fn fields(&mut self, mask: u32, widths: &[usize]) -> Result<[u32; 32]> {
        let mut fields = [0; 32];
        for (i, &n) in widths.iter().enumerate() {
            if n != 0 && mask & (1 << i) != 0 {
                self.align(n)?;
                fields[i] = self.num(n)?;
            }
        }
        self.align(4)?;
        Ok(fields)
    }
    fn finish(&self) -> Result<()> {
        if self.pos != self.bytes.len() {
            return Err(bad());
        }
        Ok(())
    }
}

fn site(data: &mut Reader<'_>) -> Result<RawControl> {
    let mut r = data.record(0)?;
    let mask = r.num(4)?;
    if mask & !0x7bff != 0 || mask & 0x81 != 0x81 {
        return Err(unsupported());
    }
    let f = r.fields(mask, &[4, 4, 4, 4, 4, 4, 2, 2, 0, 2, 0, 4, 4, 4, 4])?;
    let name = r.string(f[0])?;
    if !is_valid_control_name(&name) {
        return Err(bad());
    }
    let control_type = match f[7] {
        12 => "Image",
        16 => "SpinButton",
        17 => "CommandButton",
        18 => "TabStrip",
        21 => "Label",
        23 => "TextBox",
        24 => "ListBox",
        25 => "ComboBox",
        26 => "CheckBox",
        27 => "OptionButton",
        28 => "ToggleButton",
        47 => "ScrollBar",
        _ => return Err(unsupported()),
    };
    let mut properties = BTreeMap::new();
    if mask & 2 != 0 {
        r.align(4)?;
        properties.insert("tag".into(), r.string(f[1])?);
    }
    if mask & 0x100 != 0 {
        r.align(4)?;
        properties.insert("left".into(), (r.num(4)? as i32).to_string());
        properties.insert("top".into(), (r.num(4)? as i32).to_string());
    }
    for (i, key) in [
        (11, "controltiptext"),
        (12, "runtimelickey"),
        (13, "controlsource"),
        (14, "rowsource"),
    ] {
        if mask & (1 << i) != 0 {
            r.align(4)?;
            let value = r.string(f[i])?;
            if i == 12 {
                return Err(unsupported());
            }
            properties.insert(key.into(), value);
        }
    }
    if r.pos < r.bytes.len() {
        r.align(4)?;
    }
    r.finish()?;
    Ok(RawControl {
        control_type: control_type.into(),
        name,
        properties,
        children: Vec::new(),
    })
}

pub(super) fn parse(name: &str, bytes: &[u8]) -> Result<RawControl> {
    let mut stream = Reader::new(bytes);
    let mut form = stream.record(0x0400)?;
    let mask = form.num(4)?;
    if mask & 0xf020_8031 != 0 {
        return Err(unsupported());
    }
    let f = form.fields(
        mask,
        &[
            0, 4, 4, 4, 0, 0, 4, 1, 1, 1, 0, 0, 0, 4, 0, 2, 1, 1, 4, 4, 2, 2, 4, 1, 0, 1, 4, 4,
        ],
    )?;
    form.take(((mask >> 10) & 7).count_ones() as usize * 8)?;
    let mut properties = BTreeMap::new();
    if mask & (1 << 19) != 0 {
        properties.insert("caption".into(), form.string(f[19])?);
    }
    if form.pos < form.bytes.len() {
        form.align(4)?;
    }
    form.finish()?;
    if mask & (1 << 20) != 0 {
        // StdFont, MS-OFORMS 2.4.12.
        if f[20] != 0xffff
            || stream.take(16)?
                != [
                    3, 0x52, 0xe3, 0x0b, 0x91, 0x8f, 0xce, 0x11, 0x9d, 0xe3, 0, 0xaa, 0, 0x4b,
                    0xb8, 0x51,
                ]
        {
            return Err(unsupported());
        }
        if stream.num(1)? != 1 {
            return Err(bad());
        }
        stream.take(9)?;
        let len = stream.num(1)? as usize;
        stream.take(len)?;
    }
    if f[6] & 0x8000 == 0 && stream.num(2)? != 0 {
        return Err(unsupported());
    }
    let count = stream.num(4)? as usize;
    if count > MAX_FORM_CONTROLS {
        return Err(FormDesignerError {
            code: "vba.forms.too_many_controls",
            line: None,
            message: "binary form exceeds control limit".into(),
        });
    }
    let size = stream.num(4)? as usize;
    let mut data = Reader::new(stream.take(size)?);
    stream.finish()?;
    let mut remaining = count;
    while remaining > 0 {
        if data.num(1)? != 0 {
            return Err(unsupported());
        }
        let tag = data.num(1)?;
        let (run, kind) = if tag & 128 != 0 {
            (tag & 127, data.num(1)?)
        } else {
            (1, tag)
        };
        if kind != 1 || run == 0 {
            return Err(bad());
        }
        remaining = remaining.checked_sub(run as usize).ok_or_else(bad)?;
    }
    data.align(4)?;
    let children = (0..count)
        .map(|_| site(&mut data))
        .collect::<Result<Vec<_>>>()?;
    data.finish()?;
    Ok(RawControl {
        name: name.to_owned(),
        control_type: "UserForm".into(),
        properties,
        children,
    })
}
