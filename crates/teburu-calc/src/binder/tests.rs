use super::{BindOptions, DIAG_NAME_AMBIGUOUS, ModelIndex, NameScopeKey, bind_formula_in_index};
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::sheet::{Sheet, SheetKind};
use teburu_core::workbook::{DefinedName, DefinedNameScope, Workbook};

#[test]
fn duplicate_defined_name_in_one_scope_is_reported_as_ambiguous() {
    let workbook_id = WorkbookId::derive(&[b"duplicate-name-test"]);
    let sheet_id = SheetId::derive_for_workbook(&workbook_id, "Sheet1");
    let mut workbook = Workbook::new(workbook_id);
    workbook
        .add_sheet(
            Sheet::from_name(sheet_id.clone(), "Sheet1", SheetKind::Worksheet).expect("sheet name"),
        )
        .expect("sheet added");
    workbook
        .add_defined_name(
            DefinedName::new("Rate", DefinedNameScope::Workbook, "=Sheet1!$A$1").expect("name"),
        )
        .expect("name added");
    let mut index = ModelIndex::new(&workbook);
    let key = (NameScopeKey::Workbook, "rate".to_owned());
    if let Some(entries) = index.names_by_scope.get_mut(&key)
        && let Some(&first) = entries.first()
    {
        entries.push(first);
    }
    let result = bind_formula_in_index(&index, &sheet_id, "=Rate", &BindOptions::default());
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DIAG_NAME_AMBIGUOUS)
    );
    let bound = result.bound.expect("bound");
    match &bound.root.kind {
        crate::ir::BoundExprKind::Name(name) => match &name.resolution {
            crate::ir::NameResolution::Unresolved { reason, .. } => {
                assert!(reason.contains("duplicated"));
            }
            other => panic!("expected unresolved name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }
}
