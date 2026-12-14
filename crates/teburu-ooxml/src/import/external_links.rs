//! External-link part parsing (`xl/externalLinks/externalLink*.xml`).
//!
//! Resolves each `<externalBook r:id="...">` through the external-link part's
//! relationships stream to capture the external target and target mode, plus
//! cached `<sheetName val="..."/>` names. Cached sheet data, DDE links, and
//! other unmodeled XML remain raw in the package.

use quick_xml::events::Event;
use teburu_core::{ExternalBookRef, ExternalTargetMode, Limits};

use crate::error::{OoxmlError, OoxmlResult};
use crate::opc::RelationshipTarget;
use crate::package::OoxmlPackage;
use crate::xml::{attribute_local_value, read_xml_events};

#[derive(Debug)]
struct BookBuilder {
    relationship_id: Option<String>,
    sheet_names: Vec<String>,
}

pub(crate) fn parse_external_link_part(
    part: &str,
    xml: &[u8],
    package: &OoxmlPackage,
    limits: &Limits,
) -> OoxmlResult<Option<ExternalBookRef>> {
    let invalid = |detail: String| OoxmlError::InvalidExternalLink {
        part: part.to_owned(),
        detail,
    };
    let mut root_checked = false;
    let mut book: Option<BookBuilder> = None;
    let mut book_depth: Option<u32> = None;
    let mut result: Option<ExternalBookRef> = None;

    read_xml_events(part, xml, limits, |event, depth, position| match event {
        Event::Start(element) | Event::Empty(element) => {
            let is_empty = matches!(event, Event::Empty(_));
            let local = element.local_name().into_inner();
            if depth == 1 {
                if root_checked {
                    return Err(invalid("multiple root elements".to_owned()));
                }
                root_checked = true;
                if local != "externalLink" {
                    return Err(invalid(format!(
                        "expected <externalLink> root element, found <{local}>"
                    )));
                }
                return Ok(());
            }
            if local == "externalBook" {
                if book.is_some() {
                    return Err(invalid("multiple <externalBook> elements".to_owned()));
                }
                let builder = BookBuilder {
                    relationship_id: attribute_local_value(part, element, "id", position)?
                        .filter(|value| !value.is_empty()),
                    sheet_names: Vec::new(),
                };
                if is_empty {
                    result = Some(resolve_book(part, builder, package, &invalid)?);
                } else {
                    book = Some(builder);
                    book_depth = Some(depth);
                }
                return Ok(());
            }
            if local == "sheetName"
                && let Some(builder) = book.as_mut()
            {
                let value = attribute_local_value(part, element, "val", position)?
                    .ok_or_else(|| invalid("<sheetName> is missing val".to_owned()))?;
                builder.sheet_names.push(value);
            }
            Ok(())
        }
        Event::End(element) => {
            let local = element.local_name().into_inner();
            if local == "externalBook" && book_depth == Some(depth) {
                if let Some(builder) = book.take() {
                    result = Some(resolve_book(part, builder, package, &invalid)?);
                }
                book_depth = None;
            }
            Ok(())
        }
        _ => Ok(()),
    })?;

    if !root_checked {
        return Err(invalid("missing <externalLink> root element".to_owned()));
    }
    Ok(result)
}

fn resolve_book(
    part: &str,
    builder: BookBuilder,
    package: &OoxmlPackage,
    invalid: &impl Fn(String) -> OoxmlError,
) -> OoxmlResult<ExternalBookRef> {
    let relationship_id = builder
        .relationship_id
        .ok_or_else(|| invalid("<externalBook> is missing r:id".to_owned()))?;
    let relationship = package
        .metadata()
        .relationships_for_part_name(part)
        .and_then(|relationships| relationships.by_id(&relationship_id))
        .ok_or_else(|| {
            invalid(format!(
                "externalBook references unknown relationship {relationship_id:?}"
            ))
        })?;
    let (target, mode) = match relationship.target() {
        RelationshipTarget::Internal(target) => (target.to_string(), ExternalTargetMode::Internal),
        RelationshipTarget::External(target) => (target.clone(), ExternalTargetMode::External),
    };
    let mut book = ExternalBookRef::new(target).map_err(|error| OoxmlError::Workbook { error })?;
    book = book
        .with_relationship_id(relationship_id)
        .with_target_mode(mode);
    if !builder.sheet_names.is_empty() {
        book = book.with_sheet_names(builder.sheet_names);
    }
    book.validate()
        .map_err(|error| OoxmlError::Workbook { error })?;
    Ok(book)
}
