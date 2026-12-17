//! Additive edits to UTF-8 OOXML. Never rebuild a pre-existing section.
use super::{Limits, OoxmlError, OoxmlResult, Package, PartName, attr, err};
use crate::{
    lossless::{
        RawEditSet, apply_local_edits, attr_local_edits, expand_self_closing_tag, parse_start_tag,
        replace_part_payload_preserving_metadata,
    },
    xml::{XmlEncoding, attribute_value, visit_xml_events},
};
use quick_xml::events::Event;
use teburu_core::PackagePart;

pub(super) const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub(super) const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

pub(super) fn part(name: &str) -> OoxmlResult<PartName> {
    PartName::new(name).map_err(|_| err("invalid part name"))
}

pub(super) fn bytes<'a>(package: &'a Package, key: &PartName) -> OoxmlResult<&'a [u8]> {
    package
        .part(key)
        .map(PackagePart::payload)
        .ok_or_else(|| OoxmlError::PartNotFound {
            name: key.to_string(),
        })
}

pub(super) fn tag_attr(tag: &str, key: &str, value: &str) -> OoxmlResult<String> {
    let parsed = parse_start_tag(tag).map_err(|_| err("unsupported XML start tag"))?;
    apply_local_edits(tag, attr_local_edits(&parsed, key, Some(value))?)
}

pub(super) fn text(xml: &[u8]) -> OoxmlResult<&str> {
    std::str::from_utf8(xml).map_err(|_| err("presentation edits require UTF-8 XML"))
}

pub(super) fn insert(
    package: &mut Package,
    key: &PartName,
    limits: &Limits,
    section: &str,
    content: &str,
    order: fn(&str) -> Option<u8>,
) -> OoxmlResult<()> {
    let xml = bytes(package, key)?;
    let target = order(section).ok_or_else(|| err("unknown XML section"))?;
    let mut anchor = None;
    let mut replace = None;
    let mut root = false;
    visit_xml_events(key.as_str(), xml, limits, |event, depth, span| {
        match event {
            Event::Start(e) | Event::Empty(e) if depth <= 2 => {
                let name = e.name().into_inner();
                if name.contains(':') {
                    return Err(err("unsupported namespace prefix in edited part"));
                }
                let ns = attribute_value(key.as_str(), e, "xmlns", span.raw_start as u64)?;
                if depth == 1 {
                    if root || ns.as_deref() != Some(MAIN) || matches!(event, Event::Empty(_)) {
                        return Err(err("unsupported worksheet or workbook root"));
                    }
                    root = true;
                } else {
                    if ns.as_deref().is_some_and(|s| s != MAIN) {
                        return Err(err("foreign worksheet child"));
                    }
                    let rank = order(name).ok_or_else(|| err("unknown child order"))?;
                    if rank == target && section == "sheetViews" && replace.is_none() {
                        let default = r#"<sheetViews><sheetView workbookViewId="0"/></sheetViews>"#;
                        if xml[span.raw_start..].starts_with(default.as_bytes()) {
                            replace = Some((span.raw_start, span.raw_start + default.len()));
                            return Ok(());
                        }
                    }
                    if rank == target {
                        return Err(err(&format!("existing {section} would be overwritten")));
                    }
                    if rank > target {
                        anchor.get_or_insert(span.raw_start);
                    }
                }
            }
            Event::End(_) if depth == 1 => {
                anchor.get_or_insert(span.raw_start);
            }
            _ => {}
        }
        Ok(())
    })?;
    let mut edits = RawEditSet::new(XmlEncoding::Utf8);
    text(xml)?;
    if let Some((start, end)) = replace {
        edits.replace_utf8(start, end, content);
    } else {
        edits.insert_utf8(
            anchor.ok_or_else(|| err("missing insertion point"))?,
            content,
        );
    }
    let output = edits.finish(xml, key.as_str(), limits)?;
    replace_part_payload_preserving_metadata(package, key, output).map(|_| ())
}

fn append(
    package: &mut Package,
    key: &PartName,
    limits: &Limits,
    entry: &str,
    unique: (&str, &str),
) -> OoxmlResult<()> {
    let xml = bytes(package, key)?;
    let source = text(xml)?;
    let mut edits = RawEditSet::new(XmlEncoding::Utf8);
    let mut found = false;
    visit_xml_events(key.as_str(), xml, limits, |event, depth, span| {
        match event {
            Event::Start(e) | Event::Empty(e) if depth == 2 => {
                if attribute_value(key.as_str(), e, unique.0, span.raw_start as u64)?.as_deref()
                    == Some(unique.1)
                {
                    return Err(err("duplicate relationship or part override"));
                }
            }
            Event::Empty(e) if depth == 1 => {
                let tag = expand_self_closing_tag(&source[span.raw_start..span.raw_end])?;
                edits.replace_utf8(
                    span.raw_start,
                    span.raw_end,
                    &format!("{tag}{entry}</{}>", e.name().into_inner()),
                );
                found = true;
            }
            Event::End(_) if depth == 1 => {
                edits.insert_utf8(span.raw_start, entry);
                found = true;
            }
            _ => {}
        }
        Ok(())
    })?;
    if !found {
        return Err(err("missing package metadata root"));
    }
    let output = edits.finish(xml, key.as_str(), limits)?;
    replace_part_payload_preserving_metadata(package, key, output).map(|_| ())
}

pub(super) struct Link<'a> {
    pub source: Option<&'a PartName>,
    pub path: String,
    pub id: String,
    pub kind: &'a str,
    pub mime: &'a str,
}

impl Link<'_> {
    pub(super) fn add(
        &self,
        package: &mut Package,
        limits: &Limits,
        xml: String,
    ) -> OoxmlResult<PartName> {
        let target = part(&self.path)?;
        if package.contains(&target) {
            return Err(err("presentation part already exists"));
        }
        let rels = match self.source {
            Some(parent) => crate::opc::relationships_part_for_part(parent)
                .ok_or_else(|| err("missing relationship source"))?,
            None => part("_rels/.rels")?,
        };
        if !package.contains(&rels) {
            package.insert_part(PackagePart::new(
                rels.clone(),
                format!("<Relationships xmlns=\"{PKG}\"/>").into_bytes(),
            ))?;
        }
        let path = format!("/{}", self.path);
        let kind = if self.kind.starts_with("http:") {
            self.kind.into()
        } else {
            format!("{REL}/{}", self.kind)
        };
        append(
            package,
            &rels,
            limits,
            &format!(
                "<Relationship xmlns=\"{PKG}\" Id=\"{}\" Type=\"{kind}\" Target=\"{}\"/>",
                attr(&self.id)?,
                attr(&path)?
            ),
            ("Id", &self.id),
        )?;
        append(
            package,
            &part("[Content_Types].xml")?,
            limits,
            &format!(
                "<Override xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\" PartName=\"{}\" ContentType=\"{}\"/>",
                attr(&path)?,
                self.mime
            ),
            ("PartName", &path),
        )?;
        package.insert_part(PackagePart::new(target.clone(), xml.into_bytes()))?;
        Ok(target)
    }
}

pub(super) fn visibility(
    package: &mut Package,
    key: &PartName,
    limits: &Limits,
    sheets: &super::BTreeMap<String, super::SheetEdits>,
) -> OoxmlResult<()> {
    use teburu_core::SheetVisibility;
    let mut pending = sheets.values().filter(|v| v.visibility.is_some()).count();
    if pending == 0 {
        return Ok(());
    }
    let xml = bytes(package, key)?;
    let source = text(xml)?;
    let mut edits = RawEditSet::new(XmlEncoding::Utf8);
    let mut visible = false;
    visit_xml_events(key.as_str(), xml, limits, |event, depth, span| {
        if let Event::Start(e) | Event::Empty(e) = event
            && depth == 3
            && e.name().into_inner() == "sheet"
        {
            let read = |field| attribute_value(key.as_str(), e, field, span.raw_start as u64);
            let name = read("name")?.ok_or_else(|| err("missing sheet name"))?;
            if let Some(state) = sheets.get(&name).and_then(|v| v.visibility) {
                let value = match state {
                    SheetVisibility::Visible => "visible",
                    SheetVisibility::Hidden => "hidden",
                    SheetVisibility::VeryHidden => "veryHidden",
                };
                let tag = tag_attr(&source[span.raw_start..span.raw_end], "state", value)?;
                edits.replace_utf8(span.raw_start, span.raw_end, &tag);
                pending = pending
                    .checked_sub(1)
                    .ok_or_else(|| err("duplicate worksheet"))?;
                visible |= value == "visible";
            } else {
                visible |= read("state")?.as_deref().is_none_or(|v| v == "visible");
            }
        }
        Ok(())
    })?;
    if !visible || pending != 0 {
        return Err(err("missing worksheet or no visible sheet"));
    }
    let output = edits.finish(xml, key.as_str(), limits)?;
    replace_part_payload_preserving_metadata(package, key, output).map(|_| ())
}
