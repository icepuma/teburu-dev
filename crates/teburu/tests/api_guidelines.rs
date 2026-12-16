//! M12-09 API guideline assertions for ownership and thread-safety contracts.

mod common;

use teburu::{FacadeError, ImportedWorkbook, WorkbookBundle};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn value_owned_facade_types_are_send_sync() {
    assert_send_sync::<ImportedWorkbook>();
    assert_send_sync::<WorkbookBundle>();
}

#[test]
fn facade_error_is_std_error_and_send_sync() {
    fn assert_error<T: std::error::Error + Send + Sync + 'static>() {}
    assert_error::<FacadeError>();
}

#[test]
fn owned_import_and_borrowed_emission_reuse_the_archive() {
    let bytes = common::synthetic_xlsx_bytes();
    let expected = ImportedWorkbook::from_bytes(&bytes)
        .unwrap()
        .emit()
        .unwrap();
    let input = bytes.as_ptr();
    let imported = ImportedWorkbook::from_owned_bytes(bytes).unwrap();
    let view = imported.emit_borrowed().unwrap();
    assert!(matches!(view.bytes, std::borrow::Cow::Borrowed(_)));
    assert_eq!(view.bytes.as_ptr(), input);
    assert_eq!(view.report, expected.report);
    let detached = view.into_owned();
    drop(imported);
    assert_eq!(detached, expected);
}

#[test]
fn owned_import_enforces_explicit_limits() {
    let limits = teburu::teburu_core::Limits::default().with_max_cells(1);
    assert!(matches!(
        ImportedWorkbook::from_owned_bytes_with_limits(common::synthetic_xlsx_bytes(), &limits),
        Err(FacadeError::Ooxml(
            teburu::teburu_ooxml::OoxmlError::CellLimitExceeded { limit: 1 }
        ))
    ));
}
