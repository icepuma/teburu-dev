//! M12-09 API guideline assertions for ownership and thread-safety contracts.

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
