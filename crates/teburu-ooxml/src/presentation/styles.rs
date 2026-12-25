//! Add new, deduplicated formats. Existing shared style records remain intact.
use super::{
    BTreeMap, CellAddr, Limits, Link, MAIN, OoxmlResult, Package, PartName, WorkbookDocument, attr,
    err, find_workbook_part, patch, resolve_worksheet_parts,
};
use crate::{
    lossless::{RawEditSet, replace_part_payload_preserving_metadata},
    styles::{CellStyles, Edge, Font, read_cell_styles},
    worksheet::{WorksheetChange, patch_worksheet_with_changes},
    xml::{XmlEncoding, attribute_value, visit_xml_events},
};
use quick_xml::events::Event;
use teburu_core::{Cell, CellValue, PartRole, Sheet};

/// Direct style additions. RGB values have red in bits 16 through 23.
#[derive(Clone, Debug, Default)]
pub struct DirectStyle {
    /// Solid foreground.
    pub fill: Option<u32>,
    /// Font record.
    pub font: Option<Font>,
    /// Left, right, top and bottom.
    pub edges: Option<[Edge; 4]>,
    /// Custom number format.
    pub number: Option<String>,
    /// Locked flag.
    pub locked: Option<bool>,
}
#[derive(Default)]
struct Records {
    start: usize,
    entries: BTreeMap<String, usize>,
}
impl Records {
    fn add(&mut self, xml: String) -> usize {
        let next = self.start + self.entries.len();
        *self.entries.entry(xml).or_insert(next)
    }
    fn xml(&self) -> String {
        let mut items: Vec<_> = self.entries.iter().collect();
        items.sort_by_key(|(_, id)| **id);
        items.into_iter().map(|(xml, _)| xml.as_str()).collect()
    }
}
pub(super) struct Catalog {
    original: Option<PartName>,
    formats: CellStyles,
    fonts: Records,
    fills: Records,
    borders: Records,
    numbers: Records,
    xfs: Records,
    dxfs: Records,
    bases: Vec<BaseFormat>,
}
fn records(start: usize) -> Records {
    Records {
        start,
        ..Default::default()
    }
}
fn font_xml(font: &Font) -> OoxmlResult<String> {
    let mut xml = String::from("<font>");
    for (enabled, key) in [
        (font.bold, "b"),
        (font.italic, "i"),
        (font.strike, "strike"),
        (font.underline, "u"),
    ] {
        if enabled {
            xml.push_str(&format!("<{key}/>"));
        }
    }
    if let Some(size) = font.size {
        if !size.is_finite() || !(0.1..=409.).contains(&size) {
            return Err(err("invalid font size"));
        }
        xml.push_str(&format!("<sz val=\"{size}\"/>"));
    }
    if let Some(color) = font.color.as_ref().and_then(|c| c.rgb) {
        xml.push_str(&format!("<color rgb=\"FF{color:06X}\"/>"));
    }
    if let Some(name) = &font.name {
        xml.push_str(&format!("<name val=\"{}\"/>", attr(name)?));
    }
    xml.push_str("</font>");
    Ok(xml)
}
// Keep unknown attributes and children such as alignment and protection
// when deriving a cell format. Other cells still reference the original.
struct BaseFormat {
    tag: String,
    body: String,
}
fn base_formats(p: &Package, key: &PartName, l: &Limits) -> OoxmlResult<(Vec<BaseFormat>, usize)> {
    let xml = patch::bytes(p, key)?;
    let source = patch::text(xml)?;
    let mut bases = Vec::new();
    let mut count = 0;
    let mut section = false;
    let mut start = 0;
    visit_xml_events(key.as_str(), xml, l, |event, depth, span| {
        match event {
            Event::Start(e) | Event::Empty(e) if depth == 2 => {
                section = e.name().into_inner() == "cellXfs";
            }
            Event::Start(e) | Event::Empty(e) if depth == 3 => {
                let name = e.name().into_inner();
                if name == "dxf" {
                    count += 1;
                }
                if section && name == "xf" {
                    start = span.raw_end;
                    let raw = &source[span.raw_start..start];
                    let tag = if matches!(event, Event::Empty(_)) {
                        crate::lossless::expand_self_closing_tag(raw)?
                    } else {
                        raw.to_owned()
                    };
                    bases.push(BaseFormat {
                        tag,
                        body: String::new(),
                    });
                }
            }
            Event::End(e) if section && depth == 3 && e.name().into_inner() == "xf" => {
                let record = bases
                    .last_mut()
                    .ok_or_else(|| err("missing format start"))?;
                record.body = source[start..span.raw_start].to_owned();
            }
            _ => {}
        }
        Ok(())
    })?;
    Ok((bases, count))
}

impl Catalog {
    pub(super) fn new(p: &Package, l: &Limits) -> OoxmlResult<Self> {
        let original = p
            .parts()
            .iter()
            .find(|p| p.role() == Some(&PartRole::Styles))
            .map(|p| p.name().clone());
        let formats = read_cell_styles(p, l)?;
        let next = formats
            .numbers
            .keys()
            .next_back()
            .copied()
            .unwrap_or(163)
            .max(163) as usize
            + 1;
        let (bases, count) = match &original {
            Some(key) => base_formats(p, key, l)?,
            None => Default::default(),
        };
        Ok(Self {
            bases,
            dxfs: records(count),
            original,
            fonts: records(formats.fonts.len().max(1)),
            fills: records(formats.fills.len().max(2)),
            borders: records(formats.borders.len().max(1)),
            numbers: records(next),
            xfs: records(formats.formats.len().max(1)),
            formats,
        })
    }

    pub(super) fn differential(&mut self, style: &DirectStyle) -> OoxmlResult<Option<usize>> {
        if style.edges.is_some() || style.locked.is_some() {
            return Err(err("unsupported conditional border or protection"));
        }
        let mut body = String::new();
        if let Some(f) = &style.font {
            body.push_str(&font_xml(f)?);
        }
        if let Some(code) = &style.number {
            let escaped = attr(code)?;
            let id = self.numbers.add(escaped.clone());
            if id > 65535 || code.len() > 1024 {
                return Err(err("unsupported conditional format"));
            }
            body.push_str(&format!(
                r#"<numFmt numFmtId="{id}" formatCode="{escaped}"/>"#
            ));
        }
        if let Some(rgb) = style.fill {
            body.push_str(&format!(
                r#"<fill><patternFill><bgColor rgb="FF{rgb:06X}"/></patternFill></fill>"#
            ));
        }
        Ok((!body.is_empty()).then(|| self.dxfs.add(format!("<dxf>{body}</dxf>"))))
    }

    fn register(&mut self, style: &DirectStyle, base: u32) -> OoxmlResult<u32> {
        if self.xfs.entries.len() >= 64000 {
            return Err(err("too many new styles"));
        }
        let mut xf = if base == 0 && self.formats.formats.is_empty() {
            Default::default()
        } else {
            self.formats
                .formats
                .get(base as usize)
                .cloned()
                .ok_or_else(|| err("unknown base format"))?
        };
        if let Some(rgb) = style.fill {
            xf.fill=self.fills.add(format!("<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{rgb:06X}\"/><bgColor indexed=\"64\"/></patternFill></fill>")) as u32;
        }
        if let Some(font) = &style.font {
            xf.font = self.fonts.add(font_xml(font)?) as u32;
        }
        if let Some(edges) = &style.edges {
            let mut xml = String::from("<border>");
            for (key, edge) in ["left", "right", "top", "bottom"].into_iter().zip(edges) {
                if let Some(line) = &edge.style {
                    xml.push_str(&format!("<{key} style=\"{}\">", attr(line)?));
                    if let Some(rgb) = edge.color.as_ref().and_then(|c| c.rgb) {
                        xml.push_str(&format!("<color rgb=\"FF{rgb:06X}\"/>"));
                    }
                    xml.push_str(&format!("</{key}>"));
                } else {
                    xml.push_str(&format!("<{key}/>"));
                }
            }
            xml.push_str("<diagonal/></border>");
            xf.border = self.borders.add(xml) as u32;
        }
        if let Some(code) = &style.number {
            if code.len() > 1024 {
                return Err(err("number format too long"));
            }
            xf.number = self.numbers.add(attr(code)?) as u32;
            if xf.number > 65535 {
                return Err(err("number format id out of range"));
            }
        }
        let (mut xml, body) = if self.original.is_none() {
            (
                r#"<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0">"#.to_owned(),
                "",
            )
        } else {
            let original = self
                .bases
                .get(base as usize)
                .ok_or_else(|| err("missing original cell format"))?;
            (original.tag.clone(), original.body.as_str())
        };
        for (changed, field, flag, index) in [
            (
                style.number.is_some(),
                "numFmtId",
                "applyNumberFormat",
                xf.number,
            ),
            (style.font.is_some(), "fontId", "applyFont", xf.font),
            (style.fill.is_some(), "fillId", "applyFill", xf.fill),
            (style.edges.is_some(), "borderId", "applyBorder", xf.border),
        ] {
            if changed {
                xml = patch::tag_attr(&xml, field, &index.to_string())?;
                xml = patch::tag_attr(&xml, flag, "1")?;
            }
        }
        if let Some(locked) = style.locked {
            if body.contains("<protection") || body.contains("<extLst") {
                return Err(err("existing protection or extensions"));
            }
            xml = patch::tag_attr(&xml, "applyProtection", "1")?;
            xml.push_str(body);
            xml.push_str(&format!(r#"<protection locked="{}"/>"#, u8::from(locked)));
        } else {
            xml.push_str(body);
        }
        xml.push_str("</xf>");
        Ok(self.xfs.add(xml) as u32)
    }

    pub(super) fn apply(
        &mut self,
        p: &mut Package,
        key: &PartName,
        l: &Limits,
        sheet: &Sheet,
        styles: &BTreeMap<CellAddr, DirectStyle>,
    ) -> OoxmlResult<()> {
        if styles.is_empty() {
            return Ok(());
        }
        if styles.len() as u64 > l.max_cells {
            return Err(err("too many formatted cells"));
        }
        let xml = patch::bytes(p, key)?;
        let source = patch::text(xml)?;
        let mut edits = RawEditSet::new(XmlEncoding::Utf8);
        let mut missing = styles.clone();
        let mut in_data = false;
        visit_xml_events(key.as_str(), xml, l, |event, depth, span| {
            if let Event::Start(e) | Event::Empty(e) = event {
                if depth == 2 {
                    in_data = e.name().into_inner() == "sheetData";
                }
                if in_data && depth == 4 && e.name().into_inner() == "c" {
                    let Some(a) = attribute_value(key.as_str(), e, "r", span.raw_start as u64)?
                    else {
                        return Err(err("cell address needed for style edit"));
                    };
                    let addr = CellAddr::parse_a1(&a).map_err(|_| err("invalid address"))?;
                    if let Some(style) = missing.remove(&addr) {
                        let base = sheet.cell(addr).and_then(Cell::style_index).unwrap_or(0);
                        let index = self.register(&style, base)?;
                        let tag = patch::tag_attr(
                            &source[span.raw_start..span.raw_end],
                            "s",
                            &index.to_string(),
                        )?;
                        edits.replace_utf8(span.raw_start, span.raw_end, &tag);
                    }
                }
            }
            Ok(())
        })?;
        let mut output = edits.finish(xml, key.as_str(), l)?;
        if !missing.is_empty() {
            let mut blanks = Vec::new();
            for (addr, style) in missing {
                if sheet.cell(addr).is_some() {
                    return Err(err("cannot locate styled cell"));
                }
                blanks.push((
                    addr,
                    Cell::from_value(CellValue::Empty).with_style_index(self.register(&style, 0)?),
                ));
            }
            let changes = blanks
                .iter()
                .map(|(addr, c)| WorksheetChange {
                    addr: *addr,
                    baseline: None,
                    current: Some(c),
                })
                .collect::<Vec<_>>();
            output = patch_worksheet_with_changes(
                key.as_str(),
                &output,
                &changes,
                &Default::default(),
                l,
            )?;
        }
        replace_part_payload_preserving_metadata(p, key, output).map(|_| ())
    }

    pub(super) fn finish(self, p: &mut Package, book: &PartName, l: &Limits) -> OoxmlResult<()> {
        if self.xfs.entries.is_empty() && self.dxfs.entries.is_empty() {
            return Ok(());
        }
        let mut numbers = String::new();
        for (code, id) in &self.numbers.entries {
            numbers.push_str(&format!(
                "<numFmt numFmtId=\"{id}\" formatCode=\"{code}\"/>"
            ));
        }
        let fresh = self.original.is_none();
        let mut sections = Vec::new();
        for (name, records, default) in [
            ("numFmts", &self.numbers, ""),
            (
                "fonts",
                &self.fonts,
                "<font><sz val=\"11\"/><name val=\"Calibri\"/></font>",
            ),
            (
                "fills",
                &self.fills,
                "<fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>",
            ),
            (
                "borders",
                &self.borders,
                "<border><left/><right/><top/><bottom/><diagonal/></border>",
            ),
            (
                "cellXfs",
                &self.xfs,
                "<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>",
            ),
        ] {
            if !fresh && records.entries.is_empty() {
                continue;
            }
            let mut body = if fresh {
                default.to_owned()
            } else {
                String::new()
            };
            if name == "numFmts" {
                body.push_str(&numbers);
            } else {
                body.push_str(&records.xml());
            }
            let start = if name == "numFmts" {
                self.formats.numbers.len()
            } else {
                records.start
            };
            sections.push((name, start + records.entries.len(), body));
        }
        if let Some(key) = self.original {
            if !self.dxfs.entries.is_empty() {
                sections.push((
                    "dxfs",
                    self.dxfs.start + self.dxfs.entries.len(),
                    self.dxfs.xml(),
                ));
            }
            return extend(p, &key, l, &sections);
        }
        let mut xml = format!("<styleSheet xmlns=\"{MAIN}\">");
        for (name, n, body) in sections {
            if name == "cellXfs" {
                xml.push_str("<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>");
            }
            xml.push_str(&format!("<{name} count=\"{n}\">{body}</{name}>"));
        }
        xml.push_str("<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>");
        xml.push_str(&format!(
            r#"<dxfs count="{}">{}</dxfs></styleSheet>"#,
            self.dxfs.entries.len(),
            self.dxfs.xml()
        ));
        Link {
            source: Some(book),
            path: "xl/styles.xml".into(),
            id: "rTeburuStyles".into(),
            kind: "styles",
            mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml",
        }
        .add(p, l, xml)?;
        Ok(())
    }
}

fn extend(
    p: &mut Package,
    key: &PartName,
    l: &Limits,
    sections: &[(&str, usize, String)],
) -> OoxmlResult<()> {
    let xml = patch::bytes(p, key)?;
    let source = patch::text(xml)?;
    let mut edits = RawEditSet::new(XmlEncoding::Utf8);
    let mut seen = std::collections::BTreeSet::new();
    let mut first = None;
    visit_xml_events(key.as_str(), xml, l, |event, depth, span| {
        if let Event::Start(e) | Event::Empty(e) = event {
            if depth == 1 {
                if attribute_value(key.as_str(), e, "xmlns", span.raw_start as u64)?.as_deref()
                    != Some(MAIN)
                {
                    return Err(err("unsupported style namespace"));
                }
                first = Some(span.raw_end);
            }
            if depth == 2
                && let Some((name, n, body)) = sections
                    .iter()
                    .find(|(k, _, _)| *k == e.name().into_inner())
            {
                if !seen.insert(*name) {
                    return Err(err("duplicate style section"));
                }
                let mut tag = patch::tag_attr(
                    &source[span.raw_start..span.raw_end],
                    "count",
                    &n.to_string(),
                )?;
                if matches!(event, Event::Empty(_)) {
                    tag = format!(
                        "{}{body}</{name}>",
                        crate::lossless::expand_self_closing_tag(&tag)?
                    );
                }
                edits.replace_utf8(span.raw_start, span.raw_end, &tag);
            }
        } else if let Event::End(e) = event
            && depth == 2
            && let Some((_, _, body)) = sections
                .iter()
                .find(|(k, _, _)| *k == e.name().into_inner())
        {
            edits.insert_utf8(span.raw_start, body);
        }
        Ok(())
    })?;
    for (name, n, body) in sections {
        if !seen.contains(name) {
            if *name != "numFmts" {
                return Err(err("incomplete style table"));
            }
            edits.insert_utf8(
                first.ok_or_else(|| err("no style root"))?,
                &format!("<numFmts count=\"{n}\">{body}</numFmts>"),
            );
        }
    }
    let output = edits.finish(xml, key.as_str(), l)?;
    replace_part_payload_preserving_metadata(p, key, output).map(|_| ())
}

/// Resolve the style and column properties used by CELL without expanding
/// columns into a dense grid.
#[derive(Debug, Default)]
pub struct DisplayProperties {
    styles: CellStyles,
    widths: BTreeMap<String, Vec<(u32, u32, u32)>>,
    unlocked: std::collections::BTreeSet<u32>,
}
/// Load direct cell styles, column widths and protection from workbook parts.
///
/// # Errors
/// Returns an error on malformed XML or an unresolved worksheet.
pub fn display_properties(doc: &WorkbookDocument) -> OoxmlResult<DisplayProperties> {
    let p = doc.package();
    let l = doc.limits();
    let mut result = DisplayProperties {
        styles: read_cell_styles(p, l)?,
        ..Default::default()
    };
    if let Some(style) = p
        .parts()
        .iter()
        .find(|p| p.role() == Some(&PartRole::Styles))
    {
        let mut section = false;
        let mut index = 0;
        let part = style.name().as_str();
        crate::xml::scan_xml(part, style.payload(), l, |e, depth, pos| {
            let name = e.local_name().into_inner();
            if depth == 2 {
                section = name == "cellXfs";
            }
            if section && depth == 3 && name == "xf" {
                index += 1;
            }
            if section
                && index > 0
                && depth == 4
                && name == "protection"
                && matches!(
                    attribute_value(part, e, "locked", pos)?.as_deref(),
                    Some("0" | "false")
                )
            {
                result.unlocked.insert(index - 1);
            }
            Ok(())
        })?;
    }
    let parts = resolve_worksheet_parts(p, &find_workbook_part(p, l)?, doc.workbook().sheets(), l)?;
    for sheet in doc.workbook().sheets() {
        let Some(k) = parts.get(sheet.id()) else {
            continue;
        };
        let widths = result
            .widths
            .entry(sheet.name().as_str().to_owned())
            .or_default();
        let mut in_cols = false;
        crate::xml::scan_xml(k.as_str(), patch::bytes(p, k)?, l, |e, depth, pos| {
            let name = e.local_name().into_inner();
            let get = |key| attribute_value(k.as_str(), e, key, pos);
            if depth == 2 {
                in_cols = name == "cols";
            }
            if depth == 2
                && name == "sheetFormatPr"
                && let Some(width) = get("defaultColWidth")?
            {
                widths.push((1, teburu_core::MAX_COLS, column_width(&width)?));
            }
            if depth == 3
                && in_cols
                && name == "col"
                && let Some(width) = get("width")?
            {
                let col = |key| {
                    get(key)?
                        .and_then(|s| s.parse::<u32>().ok())
                        .ok_or_else(|| err("invalid column range"))
                };
                widths.push((col("min")?, col("max")?, column_width(&width)?));
            }
            Ok(())
        })?;
    }
    Ok(result)
}
fn column_width(s: &str) -> OoxmlResult<u32> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (0.0..=256.).contains(v))
        .map(|v| v.round() as u32)
        .ok_or_else(|| err("invalid column width"))
}
impl DisplayProperties {
    /// Resolve a CELL capability key using a workbook and its original style table.
    #[must_use]
    pub fn lookup(&self, doc: &WorkbookDocument, key: &str) -> Option<String> {
        let (kind, target) = key.strip_prefix("CELL.")?.split_once('.')?;
        let (name, addr) = target.rsplit_once('!')?;
        let addr = CellAddr::parse_a1(addr).ok()?;
        let cell = doc.workbook().sheet_by_name(name)?.cell(addr);
        let id = cell.and_then(Cell::style_index).unwrap_or(0);
        let xf = self.styles.formats.get(id as usize);
        let number = xf.map_or(0, |f| f.number);
        let code = self.styles.numbers.get(&number).map_or("", String::as_str);
        let negative = code.split(';').nth(1).unwrap_or("");
        let color = negative.to_ascii_lowercase().contains("[red]") || matches!(number, 38 | 40);
        let parens =
            (negative.contains('(') && negative.contains(')')) || matches!(number, 37..=40);
        let result = match kind {
            "PROTECT" => u8::from(!self.unlocked.contains(&id)).to_string(),
            "WIDTH" => self
                .widths
                .get(name)?
                .iter()
                .rev()
                .find(|(min, max, _)| (*min..=*max).contains(&addr.col()))
                .map(|t| t.2.to_string())?,
            "COLOR" => u8::from(color).to_string(),
            "PARENTHESES" => u8::from(parens).to_string(),
            "PREFIX" => match xf.and_then(|f| f.horizontal.as_deref()) {
                Some("left") => "'",
                Some("right") => "\"",
                Some("center" | "centerContinuous") => "^",
                Some("fill") => "\\",
                _ => "",
            }
            .to_owned(),
            "FORMAT" => {
                let mut format = match number {
                    1 => "F0",
                    2 => "F2",
                    3 | 37 | 38 => ",0",
                    4 | 39 | 40 => ",2",
                    5 | 6 => "C0",
                    7 | 8 => "C2",
                    9 => "P0",
                    10 => "P2",
                    11 => "S2",
                    14 | 22 => "D4",
                    15 => "D1",
                    16 => "D2",
                    17 => "D3",
                    18 => "D7",
                    19 => "D6",
                    20 => "D9",
                    21 => "D8",
                    _ => match code.split(';').next().unwrap_or("") {
                        "0" => "F0",
                        "0.00" => "F2",
                        "#,##0" => ",0",
                        "#,##0.00" => ",2",
                        "0%" => "P0",
                        "0.00%" => "P2",
                        "0.00E+00" => "S2",
                        "m/d/yy" => "D4",
                        _ => "G",
                    },
                }
                .to_owned();
                if color {
                    format.push('-');
                }
                if parens {
                    format.push_str("()");
                }
                format
            }
            _ => return None,
        };
        Some(result)
    }
}
