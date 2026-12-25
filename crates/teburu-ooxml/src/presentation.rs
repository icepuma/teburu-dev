//! Opt-in native SpreadsheetML presentation export. All writes operate on a
//! private package. Unsupported existing sections abort the whole export.
mod objects;
mod patch;
mod rules;
mod styles;

use crate::{
    OoxmlError, OoxmlResult,
    emit::find_workbook_part,
    lossless::{escape_xml_attr, escape_xml_text},
    worksheet::{resolve_worksheet_parts, worksheet_child_order},
};
pub use objects::{Drawing, Note, Table, View};
use patch::{Link, MAIN, REL, insert};
pub use rules::{Condition, Filter, Validation};
use std::collections::BTreeMap;
pub use styles::{DirectStyle, DisplayProperties, display_properties};
use teburu_core::{CellAddr, Limits, Package, PartName, WorkbookDocument};

fn err(msg: &str) -> OoxmlError {
    OoxmlError::UnsupportedEdit {
        detail: msg.to_owned(),
    }
}
fn attr(s: &str) -> OoxmlResult<String> {
    escape_xml_attr(s, b'"')
}
fn text(s: &str) -> OoxmlResult<String> {
    escape_xml_text(s, "presentation")
}
fn formula(s: &str) -> OoxmlResult<String> {
    text(s.strip_prefix('=').unwrap_or(s))
}

/// Additions to an existing worksheet. Existing native sections are protected.
#[derive(Clone, Debug, Default)]
pub struct SheetEdits {
    /// Direct styles by address.
    pub styles: BTreeMap<CellAddr, DirectStyle>,
    /// Native validation rules.
    pub validations: Vec<Validation>,
    /// Native conditional rules.
    pub conditions: Vec<Condition>,
    /// Legacy comments.
    pub notes: Vec<Note>,
    /// DrawingML shapes and charts.
    pub drawings: Vec<Drawing>,
    /// New tables.
    pub tables: Vec<Table>,
    /// Sheet protection attributes.
    pub protection: BTreeMap<&'static str, bool>,
    /// Native filter.
    pub filter: Option<Filter>,
    /// View and frozen panes.
    pub view: Option<View>,
    /// Sheet visibility.
    pub visibility: Option<teburu_core::SheetVisibility>,
    /// Tab color in RGB.
    pub tab: Option<u32>,
}

/// Transactional file additions, indexed by exact worksheet names.
#[derive(Clone, Debug, Default)]
pub struct Presentation {
    /// Worksheet changes.
    pub sheets: BTreeMap<String, SheetEdits>,
    /// Core and extended document properties.
    pub properties: BTreeMap<String, String>,
    /// Protect workbook structure and windows.
    pub protection: Option<(bool, bool)>,
}
impl Presentation {
    /// Apply native XML edits after regular cell and defined name emission.
    ///
    /// # Errors
    /// Rejects protected inputs, missing sheets, conflicts and invalid XML.
    pub fn emit(&self, doc: &WorkbookDocument, limits: &Limits) -> OoxmlResult<Vec<u8>> {
        if doc.edits_blocked() {
            return Err(err("document edits blocked"));
        }
        let base = crate::emit_document_with_default_options(doc, limits)?.into_bytes();
        let mut package = crate::read_package_owned(base, limits)?.into_package();
        let book = find_workbook_part(&package, limits)?;
        let parts = resolve_worksheet_parts(&package, &book, doc.workbook().sheets(), limits)?;
        if let Some((structure, windows)) = self.protection {
            let tag = format!(
                "<workbookProtection lockStructure=\"{}\" lockWindows=\"{}\"/>",
                u8::from(structure),
                u8::from(windows)
            );
            insert(
                &mut package,
                &book,
                limits,
                "workbookProtection",
                &tag,
                crate::calc::workbook_child_order,
            )?;
        }
        patch::visibility(&mut package, &book, limits, &self.sheets)?;
        objects::properties(&mut package, limits, &self.properties)?;
        let mut styles = styles::Catalog::new(&package, limits)?;
        let mut table_id = doc.workbook().tables().len();
        for (index, (name, edits)) in self.sheets.iter().enumerate() {
            let sheet = doc
                .workbook()
                .sheet_by_name(name)
                .filter(|s| s.name().as_str() == name)
                .ok_or_else(|| err("unknown sheet"))?;
            let key = parts
                .get(sheet.id())
                .ok_or_else(|| err("unknown worksheet part"))?;
            styles.apply(&mut package, key, limits, sheet, &edits.styles)?;
            edits.write_rules(&mut package, key, limits, &mut styles)?;
            edits.write_objects(&mut package, key, limits, index + 1, &mut table_id)?;
        }
        styles.finish(&mut package, &book, limits)?;
        let bytes = crate::writer::emit_package(&package, limits)?;
        crate::read_document_owned(bytes.clone(), limits)?;
        Ok(bytes)
    }
}
