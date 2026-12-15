//! Synthetic OOXML builder access and re-exports from `teburu-ooxml`.
//!
//! Builders produce deterministic `.xlsx`/`.xlsm`/`.xltx`/`.xltm` packages
//! (transitional or strict) and adversarial fixtures without any external
//! spreadsheet engine.

pub use teburu_ooxml::fixtures::adversarial::{
    absolute_name_zip_fixture, billion_laughs_sheet_fixture, case_conflict_zip_fixture,
    corrupt_content_types_fixture, corrupt_entry_count_zip_fixture, corrupt_relationships_fixture,
    crc_mismatch_zip_fixture, dtd_workbook_fixture, duplicate_entry_zip_fixture,
    duplicate_relationship_id_fixture, encrypted_entry_zip_fixture, encrypted_ole_fixture,
    invalid_name_zip_fixture, malformed_sheet_xml_fixture, many_entries_zip_fixture,
    minimal_xlsx_fixture, path_traversal_zip_fixture, signed_package_fixture,
    truncated_minimal_package_fixture, unsupported_compression_zip_fixture, xxe_workbook_fixture,
    zip_bomb_fixture,
};
pub use teburu_ooxml::fixtures::workbook::{
    CalcSettingsFixture, ConditionalFormattingFixture, DataValidationFixture, DefinedNameFixture,
    RichTextRun, SharedStringFixture, SheetFixtureBuilder, TableColumnFixture, TableFixture,
    WorkbookFixtureBuilder,
};
pub use teburu_ooxml::fixtures::zip::{
    DEFAULT_DOS_DATE, DEFAULT_DOS_TIME, FixtureCompression, RawZipBuilder, RawZipEntry,
    ZipFixtureEntry, ZipPackageBuilder,
};
pub use teburu_ooxml::{NamespaceFlavor, OoxmlWorkbookKind};

/// Re-exported fixtures module path alias for callers that prefer namespaced
/// imports.
pub use teburu_ooxml::fixtures as builders;

/// Builds a minimal deterministic transitional `.xlsx` package.
///
/// # Errors
///
/// Returns [`teburu_ooxml::OoxmlError`] if fixture generation fails.
pub fn minimal_xlsx() -> Result<Vec<u8>, teburu_ooxml::OoxmlError> {
    WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional).build()
}

/// Builds a deterministic `.xlsx` package from `(address, value)` and
/// `(address, formula)` cell lists on `Sheet1`.
///
/// # Errors
///
/// Returns [`teburu_ooxml::OoxmlError`] when an address/formula/payload cannot
/// be encoded or the package cannot be built.
pub fn workbook_with_cells(
    values: &[(&str, teburu_core::CellValue)],
    formulas: &[(&str, &str)],
) -> Result<Vec<u8>, teburu_ooxml::OoxmlError> {
    let mut builder =
        WorkbookFixtureBuilder::new(OoxmlWorkbookKind::Xlsx, NamespaceFlavor::Transitional);
    {
        let sheet =
            builder
                .sheet_mut(0)
                .ok_or_else(|| teburu_ooxml::OoxmlError::InvalidWorkbook {
                    part: "xl/workbook.xml".to_owned(),
                    detail: "default fixture sheet missing".to_owned(),
                })?;
        for (address, value) in values {
            sheet.set_value(address, value.clone())?;
        }
        for (address, formula) in formulas {
            sheet.set_formula(address, *formula)?;
        }
    }
    builder.build()
}
