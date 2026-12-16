use super::*;

#[test]
fn error_kind_maps_all_excel_errors() {
    for error in ExcelError::ALL {
        let kind = ErrorKind::from_excel(error);
        assert!(!kind.as_str().is_empty());
    }
    assert_eq!(
        ErrorKind::from_excel(ExcelError::Div0),
        ErrorKind::DivisionByZero
    );
    assert_eq!(ErrorKind::from_excel(ExcelError::Spill), ErrorKind::Spill);
}
