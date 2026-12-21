//! Optional display data. Keep the original parts intact for lossless emission.

use crate::{
    OoxmlError, OoxmlResult,
    import::parse_xsd_bool,
    xml::{exact_attributes, scan_xml},
};
use quick_xml::events::BytesStart;
use std::borrow::Cow;
use std::collections::BTreeMap;
use teburu_core::{Limits, Package, PartRole};

/// Shared tables indexed by the cell's style index and the component IDs in each format.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellStyles {
    /// Cell XFs in document order.
    pub formats: Vec<CellFormat>,
    /// Font records.
    pub fonts: Vec<Font>,
    /// Solid foreground fills.
    pub fills: Vec<Option<Color>>,
    /// Top, right, bottom and left edges.
    pub borders: Vec<[Edge; 4]>,
    /// Custom number formats by ID.
    pub numbers: BTreeMap<u32, String>,
    /// Spreadsheet theme palette in RGB order, indexed by theme ID.
    pub theme: [Option<u32>; 12],
}

/// Direct cell formatting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CellFormat {
    /// Font ID.
    pub font: u32,
    /// Fill ID.
    pub fill: u32,
    /// Border ID.
    pub border: u32,
    /// Number format ID.
    pub number: u32,
    /// Horizontal alignment token.
    pub horizontal: Option<String>,
    /// Vertical alignment token.
    pub vertical: Option<String>,
    /// Wrap text within the cell.
    pub wrap: bool,
}

/// Cell font properties.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Font {
    /// Typeface name.
    pub name: Option<String>,
    /// Point size.
    pub size: Option<f64>,
    /// Text color.
    pub color: Option<Color>,
    /// Bold face.
    pub bold: bool,
    /// Italic face.
    pub italic: bool,
    /// Underline.
    pub underline: bool,
    /// Strike through.
    pub strike: bool,
}

/// Border edge.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Edge {
    /// Line style token.
    pub style: Option<String>,
    /// Line color.
    pub color: Option<Color>,
}

/// Spreadsheet color reference.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Color {
    /// Direct RGB value without alpha.
    pub rgb: Option<u32>,
    /// Theme palette index.
    pub theme: Option<u32>,
    /// Legacy palette index.
    pub indexed: Option<u32>,
    /// Luminance adjustment.
    pub tint: Option<f64>,
}

/// Read style tables on demand without expanding references into cells.
///
/// # Errors
/// Returns an error for malformed XML or a display table above the size limits.
pub fn read_cell_styles(package: &Package, limits: &Limits) -> OoxmlResult<CellStyles> {
    let mut styles = CellStyles::default();
    if let Some(part) = package
        .parts()
        .iter()
        .find(|p| p.role() == Some(&PartRole::Styles))
    {
        styles.parse(part.name().as_str(), part.payload(), limits)?;
        if let Some(theme) = package
            .parts()
            .iter()
            .find(|p| p.role() == Some(&PartRole::Theme))
        {
            styles.parse_theme(theme.name().as_str(), theme.payload(), limits)?;
        }
    }
    Ok(styles)
}

impl CellStyles {
    /// Resolve only the requested formats in input order. Component IDs refer
    /// to the returned tables. Missing IDs have no style components.
    #[must_use]
    pub fn select(&self, indices: &[u32]) -> Self {
        fn component<T: Clone>(source: &[T], output: &mut Vec<T>, id: u32) -> u32 {
            let Some(value) = source.get(id as usize) else {
                return u32::MAX;
            };
            let index = u32::try_from(output.len()).unwrap_or(u32::MAX);
            output.push(value.clone());
            index
        }
        let mut out = Self {
            theme: self.theme,
            ..Self::default()
        };
        if self.formats.is_empty() {
            return out;
        }
        for &idx in indices {
            let Some(format) = self.formats.get(idx as usize) else {
                out.formats.push(CellFormat {
                    font: u32::MAX,
                    fill: u32::MAX,
                    border: u32::MAX,
                    number: u32::MAX,
                    ..Default::default()
                });
                continue;
            };
            let mut f = format.clone();
            f.font = component(&self.fonts, &mut out.fonts, f.font);
            f.fill = component(&self.fills, &mut out.fills, f.fill);
            f.border = component(&self.borders, &mut out.borders, f.border);
            if let Some(code) = self.numbers.get(&f.number) {
                out.numbers.entry(f.number).or_insert_with(|| code.clone());
            }
            out.formats.push(f);
        }
        out
    }

    fn parse_theme(&mut self, part: &str, bytes: &[u8], limits: &Limits) -> OoxmlResult<()> {
        const KEYS: [&str; 12] = [
            "lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5",
            "accent6", "hlink", "folHlink",
        ];
        let mut scheme = false;
        let mut slot = None;
        scan_xml(part, bytes, limits, |e, depth, pos| {
            let name = e.local_name().into_inner();
            match (depth, slot) {
                (3, _) => scheme = name == "clrScheme",
                (4, _) => slot = KEYS.iter().position(|k| *k == name),
                (5, Some(index)) if scheme => {
                    let key = match name {
                        "srgbClr" => "val",
                        "sysClr" => "lastClr",
                        _ => return Ok(()),
                    };
                    self.theme[index] = rgb(exact_attributes(part, e, [key], pos)?
                        .into_iter()
                        .flatten()
                        .next());
                }
                _ => {}
            }
            Ok(())
        })
    }

    fn parse(&mut self, part: &str, bytes: &[u8], limits: &Limits) -> OoxmlResult<()> {
        let mut section = String::new();
        let mut edge = None;
        let mut solid = false;
        let mut apply_alignment = false;
        let mut records = 0;
        scan_xml(part, bytes, limits, |e, depth, pos| {
            let name = e.local_name().into_inner();
            let error = |detail: &str| OoxmlError::Xml {
                part: part.into(),
                offset: pos,
                detail: detail.into(),
            };
            let attr = |key: &str| {
                let [value] = attributes(part, e, [key], pos)?;
                OoxmlResult::Ok(value)
            };
            let color = || -> OoxmlResult<_> {
                let [direct, theme, indexed, tint] =
                    attributes(part, e, ["rgb", "theme", "indexed", "tint"], pos)?;
                Ok(Some(Color {
                    rgb: rgb(direct),
                    theme: id(theme),
                    indexed: id(indexed),
                    tint: tint
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| (-1.0..=1.0).contains(v)),
                }))
            };
            if depth == 2 {
                section.clear();
                section.push_str(name);
            }
            if depth == 3 {
                apply_alignment = false;
                records += 1;
                if records > 262_144 {
                    return Err(error("too many style records"));
                }
            }
            match (section.as_str(), depth, name) {
                ("numFmts", 3, "numFmt") => {
                    let [key, code] = attributes(part, e, ["numFmtId", "formatCode"], pos)?;
                    if let (Some(key), Some(code)) = (id(key), code) {
                        self.numbers.insert(key, code.into_owned());
                    }
                }
                ("fonts", 3, "font") => self.fonts.push(Font::default()),
                ("fonts", 4, _) => {
                    if let Some(font) = self.fonts.last_mut() {
                        let enabled = || -> OoxmlResult<_> {
                            Ok(attr("val")?
                                .as_deref()
                                .is_none_or(|v| parse_xsd_bool(v) == Some(true)))
                        };
                        match name {
                            "name" => font.name = attr("val")?.map(Cow::into_owned),
                            "sz" => {
                                font.size = attr("val")?
                                    .and_then(|s| s.parse::<f64>().ok())
                                    .filter(|v| v.is_finite());
                            }
                            "color" => font.color = color()?,
                            "b" => font.bold = enabled()?,
                            "i" => font.italic = enabled()?,
                            "strike" => font.strike = enabled()?,
                            "u" => font.underline = attr("val")?.as_deref() != Some("none"),
                            _ => {}
                        }
                    }
                }
                ("fills", 3, "fill") => self.fills.push(None),
                ("fills", 4, _) => {
                    solid =
                        name == "patternFill" && attr("patternType")?.as_deref() == Some("solid");
                }
                ("fills", 5, "fgColor") if solid => {
                    if let Some(fill) = self.fills.last_mut() {
                        *fill = color()?;
                    }
                }
                ("borders", 3, "border") => self.borders.push(Default::default()),
                ("borders", 4, _) => {
                    edge = ["top", "right", "bottom", "left"]
                        .iter()
                        .position(|k| *k == name);
                    if let (Some(border), Some(i)) = (self.borders.last_mut(), edge) {
                        border[i].style = attr("style")?.map(Cow::into_owned);
                    }
                }
                ("borders", 5, "color") => {
                    if let (Some(border), Some(i)) = (self.borders.last_mut(), edge) {
                        border[i].color = color()?;
                    }
                }
                ("cellXfs", 3, "xf") => {
                    let [
                        font,
                        fill,
                        border,
                        number,
                        on_font,
                        on_fill,
                        on_border,
                        on_number,
                        on_align,
                    ] = attributes(
                        part,
                        e,
                        [
                            "fontId",
                            "fillId",
                            "borderId",
                            "numFmtId",
                            "applyFont",
                            "applyFill",
                            "applyBorder",
                            "applyNumberFormat",
                            "applyAlignment",
                        ],
                        pos,
                    )?;
                    let applies = |flag: Option<Cow<'_, str>>| {
                        flag.as_deref().and_then(parse_xsd_bool) != Some(false)
                    };
                    apply_alignment = applies(on_align);
                    let component = |key, flag| {
                        if applies(flag) {
                            id(key).unwrap_or(0)
                        } else {
                            0
                        }
                    };
                    self.formats.push(CellFormat {
                        font: component(font, on_font),
                        fill: component(fill, on_fill),
                        border: component(border, on_border),
                        number: component(number, on_number),
                        ..Default::default()
                    });
                }
                ("cellXfs", 4, "alignment") if apply_alignment => {
                    if let Some(xf) = self.formats.last_mut() {
                        let [horizontal, vertical, wrap] =
                            attributes(part, e, ["horizontal", "vertical", "wrapText"], pos)?;
                        xf.horizontal = horizontal.map(Cow::into_owned);
                        xf.vertical = vertical.map(Cow::into_owned);
                        xf.wrap = wrap.as_deref().and_then(parse_xsd_bool) == Some(true);
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }
}

/// Reads attributes by full name in one pass and rejects oversized values.
fn attributes<'a, const N: usize>(
    part: &str,
    element: &'a BytesStart<'_>,
    names: [&str; N],
    position: u64,
) -> OoxmlResult<[Option<Cow<'a, str>>; N]> {
    let values = exact_attributes(part, element, names, position)?;
    if values.iter().flatten().any(|value| value.len() > 1024) {
        return Err(OoxmlError::Xml {
            part: part.into(),
            offset: position,
            detail: "style attribute too long".into(),
        });
    }
    Ok(values)
}

fn id(value: Option<Cow<'_, str>>) -> Option<u32> {
    value?.parse().ok()
}

fn rgb(value: Option<Cow<'_, str>>) -> Option<u32> {
    let s = value?;
    matches!(s.len(), 6 | 8).then(|| u32::from_str_radix(&s, 16).ok().map(|v| v & 0xffffff))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cell_xfs_separately_from_named_styles() -> OoxmlResult<()> {
        let limits = Limits::default();
        let mut styles = CellStyles::default();
        styles.parse_theme(
            "theme",
            br#"<a:theme xmlns:a="urn:a"><a:themeElements><a:clrScheme>
            <a:dk1><a:sysClr val="windowText" lastClr="112233"/></a:dk1>
            <a:accent1><a:srgbClr val="AABBCC"/></a:accent1>
        </a:clrScheme></a:themeElements></a:theme>"#,
            &limits,
        )?;
        styles.parse("styles",br#"<styleSheet>
            <numFmts><numFmt numFmtId="164" formatCode="&quot;$&quot;0.00"/></numFmts>
            <fonts><font/><font><b/><i val="0"/><color theme="4" tint="0.5"/></font></fonts>
            <fills><fill/><fill><patternFill patternType="solid"><fgColor rgb="FF112233"/></patternFill></fill></fills>
            <borders><border><bottom style="thin"><color indexed="8"/></bottom></border></borders>
            <cellStyleXfs><xf fontId="1"/></cellStyleXfs>
            <cellXfs><xf/><xf fontId="1" fillId="1" numFmtId="164"><alignment horizontal="right" wrapText="1"/></xf></cellXfs>
        </styleSheet>"#, &limits)?;
        assert_eq!(styles.theme[1], Some(0x112233));
        assert_eq!(styles.theme[4], Some(0xaabbcc));
        assert_eq!(styles.formats.len(), 2);
        let subset = styles.select(&[1, u32::MAX]);
        assert_eq!(subset.formats.len(), 2);
        assert_eq!(subset.formats[0].font, 0);
        assert_eq!(subset.fonts, [styles.fonts[1].clone()]);
        assert_eq!(subset.fills, [styles.fills[1].clone()]);
        assert_eq!(subset.numbers, styles.numbers);
        assert_eq!(subset.formats[1].font, u32::MAX);
        let xf = &styles.formats[1];
        assert_eq!(xf.font, 1);
        assert!(xf.wrap);
        assert_eq!(styles.numbers[&xf.number], r#""$"0.00"#);
        assert!(styles.fonts[1].bold && !styles.fonts[1].italic);
        assert_eq!(
            styles.fonts[1].color.as_ref().and_then(|c| c.theme),
            Some(4)
        );
        assert_eq!(styles.fills[1].as_ref().and_then(|c| c.rgb), Some(0x112233));
        assert_eq!(styles.borders[0][2].style.as_deref(), Some("thin"));
        Ok(())
    }

    #[test]
    fn alignment_flags_apply_only_to_their_own_format() -> OoxmlResult<()> {
        let mut styles = CellStyles::default();
        styles.parse(
            "styles",
            br#"<styleSheet><cellXfs>
            <xf applyAlignment="1"><alignment horizontal="right" wrapText="1"/></xf>
            <xf applyAlignment="0"><alignment horizontal="left" vertical="top" wrapText="1"/></xf>
            <xf applyAlignment="false"><alignment wrapText="1"/></xf>
            <xf><alignment vertical="bottom" wrapText="1"/></xf>
        </cellXfs></styleSheet>"#,
            &Limits::default(),
        )?;
        assert!(styles.formats[0].wrap);
        assert_eq!(styles.formats[1], CellFormat::default());
        assert_eq!(styles.formats[2], CellFormat::default());
        assert_eq!(styles.formats[3].vertical.as_deref(), Some("bottom"));
        assert!(styles.formats[3].wrap);
        Ok(())
    }

    #[test]
    fn style_attributes_match_by_full_name() -> OoxmlResult<()> {
        let parse = |xf: &str| {
            let mut styles = CellStyles::default();
            let xml = format!("<styleSheet><cellXfs>{xf}</cellXfs></styleSheet>");
            styles.parse("styles", xml.as_bytes(), &Limits::default())?;
            Ok::<_, OoxmlError>(styles.formats)
        };
        let formats = parse(
            r#"<xf xmlns:x="u" x:fontId="9" fontId=" 1" fillId="2" applyFill="0" borderId="3"
                numFmtId="4" x:applyBorder="0"><alignment x:wrapText="1" vertical="a&amp;b"/></xf>"#,
        )?;
        assert_eq!(
            formats,
            [CellFormat {
                border: 3,
                number: 4,
                vertical: Some("a&b".into()),
                ..Default::default()
            }]
        );
        for bad in [
            r#"<xf fontId="1" fontId="1"/>"#.to_owned(),
            format!(r#"<xf numFmtId="{}"/>"#, "1".repeat(1025)),
            r#"<xf fontId="&nope;"/>"#.to_owned(),
        ] {
            assert!(matches!(parse(&bad), Err(OoxmlError::Xml { .. })));
        }
        Ok(())
    }

    #[test]
    fn rejects_dtd_and_oversized_attributes() {
        for xml in [
            "<!DOCTYPE styleSheet><styleSheet/>".to_owned(),
            format!(
                r#"<styleSheet><fonts><font><name val="{}"/></font></fonts></styleSheet>"#,
                "x".repeat(1025)
            ),
        ] {
            assert!(
                CellStyles::default()
                    .parse("styles", xml.as_bytes(), &Limits::default())
                    .is_err()
            );
        }
    }
}
