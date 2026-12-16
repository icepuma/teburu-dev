//! Integration tests for formula binding, dependency extraction, and
//! shared-formula/reference translation.

use std::collections::BTreeMap;
use std::sync::Arc;

use teburu_calc::binder::{
    BindFailure, BindStatus, DIAG_DATA_TABLE_OPAQUE, DIAG_EXTERNAL_UNDECLARED, DIAG_FORMULA_OPAQUE,
    DIAG_FORMULA_PARSE, DIAG_FUNCTION_UNKNOWN, DIAG_LAMBDA_ARITY, DIAG_LAMBDA_PARAM,
    DIAG_LET_ARITY, DIAG_LET_BINDING, DIAG_NAME_OPAQUE, DIAG_NAME_TARGET_UNRESOLVED,
    DIAG_NAME_UNKNOWN, DIAG_REF_OUT_OF_BOUNDS, DIAG_REF_UNRESOLVED, DIAG_SHARED_MASTER_MISSING,
    DIAG_SHARED_TRANSLATION, DIAG_SPILL_INVALID, DIAG_SPILL_LEGACY_CONTEXT,
    DIAG_STRUCTURED_UNRESOLVED, bind_document, bind_formula, bind_formula_ast,
    bind_shared_formula_member, bind_workbook,
};
use teburu_calc::deps::{
    DIAG_DEPENDENCY_UNRESOLVED, Dependency, DependencyMode, extract_dependencies,
    extract_dependencies_with_mode, extract_result_dependencies,
};
use teburu_calc::functions::{
    FunctionOrigin, FunctionResolver, canonical_function_name, is_capability_function,
    is_dynamic_function, is_known_builtin_function, is_volatile_function,
};
use teburu_calc::ir::{
    BoundExpr, BoundExprKind, BoundFormula, BoundReference, CallTarget, DefinedNameDefinition,
    DefinedNameTarget, FormulaContext, NameResolution, ReferenceForm, ReferenceResolution,
    SheetTarget, StructuredStatus,
};
use teburu_calc::translate::{
    DIAG_TRANSLATE_ERROR, TranslateStatus, TranslationErrorKind, expand_shared_formula,
    translate_ast, translate_bound_formula, translate_formula,
};
use teburu_calc::{BindOptions, translate_formula_with_limits};
use teburu_core::address::{CellAddr, RangeRef};
use teburu_core::diagnostic::Severity;
use teburu_core::document::WorkbookDocument;
use teburu_core::ids::{SheetId, WorkbookId};
use teburu_core::limits::Limits;
use teburu_core::package::{Package, PackagePart, PartName};
use teburu_core::sheet::{Cell, Formula as CoreFormula, FormulaKind, Sheet, SheetKind};
use teburu_core::value::CellValue;
use teburu_core::workbook::{
    DefinedName, DefinedNameScope, ExternalBookRef, ExternalLink, Table, TableColumn, Workbook,
};
use teburu_formula::{
    BinaryOp, CellRef as AstCellRef, ColumnRef as AstColumnRef, ErrorLiteral, Expr, ExprKind,
    Name as AstName, ReferenceQualifier, RowRef as AstRowRef, SheetRange, Span, UnaryOp,
    parse_formula, parse_structured_reference,
};

struct Fixture {
    workbook: Workbook,
    sheets: BTreeMap<String, SheetId>,
}

impl Fixture {
    fn new(sheet_names: &[&str]) -> Self {
        let workbook_id = WorkbookId::derive(&[b"teburu-calc-tests"]);
        let mut workbook = Workbook::new(workbook_id);
        let mut sheets = BTreeMap::new();
        for name in sheet_names {
            let sheet_id = SheetId::derive_for_workbook(workbook.id(), name);
            let sheet = Sheet::from_name(sheet_id.clone(), *name, SheetKind::Worksheet)
                .expect("valid sheet name");
            workbook.add_sheet(sheet).expect("sheet added");
            sheets.insert((*name).to_owned(), sheet_id);
        }
        Self { workbook, sheets }
    }

    fn sheet(&self, name: &str) -> SheetId {
        self.sheets
            .get(name)
            .cloned()
            .expect("fixture sheet exists")
    }

    fn add_name(&mut self, name: &str, scope: DefinedNameScope, refers_to: &str) {
        let defined = DefinedName::new(name, scope, refers_to).expect("defined name valid");
        self.workbook
            .add_defined_name(defined)
            .expect("defined name added");
    }

    fn add_name_full(
        &mut self,
        name: &str,
        scope: DefinedNameScope,
        refers_to: &str,
        hidden: bool,
        builtin: bool,
    ) {
        let mut defined = DefinedName::new(name, scope, refers_to).expect("defined name valid");
        if hidden {
            defined = defined.with_hidden(true);
        }
        if builtin {
            defined = defined.with_builtin(true);
        }
        self.workbook
            .add_defined_name(defined)
            .expect("defined name added");
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature mirrors the underlying API/protocol shape"
    )]
    fn add_table(
        &mut self,
        id: u32,
        name: &str,
        sheet: &str,
        range: &str,
        columns: Vec<TableColumn>,
        header: bool,
        totals: bool,
    ) {
        let sheet_id = self.sheet(sheet);
        let table = Table::new(
            id,
            name,
            sheet_id,
            RangeRef::parse_a1(range).expect("table range"),
            columns,
        )
        .expect("table valid")
        .with_header_row(header)
        .with_totals_row(totals);
        self.workbook.add_table(table).expect("table added");
    }

    fn add_external(&mut self, index: u32, target: &str, sheets: &[&str]) {
        let book = ExternalBookRef::new(target)
            .expect("external target")
            .with_sheet_names(sheets.iter().copied());
        let link = ExternalLink::new(index, book).expect("external link");
        self.workbook
            .add_external_link(link)
            .expect("external link added");
    }

    fn set_value(&mut self, sheet: &str, a1: &str, value: CellValue) {
        let sheet_id = self.sheet(sheet);
        let addr = CellAddr::parse_a1(a1).expect("valid address");
        self.workbook
            .sheet_mut(&sheet_id)
            .expect("sheet exists")
            .data_mut()
            .set_value(addr, value);
    }

    fn set_formula(&mut self, sheet: &str, a1: &str, raw: &str, kind: FormulaKind) {
        let sheet_id = self.sheet(sheet);
        let addr = CellAddr::parse_a1(a1).expect("valid address");
        self.workbook
            .sheet_mut(&sheet_id)
            .expect("sheet exists")
            .data_mut()
            .insert(addr, Cell::from_formula(CoreFormula::new(raw, kind)));
    }

    fn bind(&self, sheet: &str, raw: &str) -> teburu_calc::BindResult {
        let sheet_id = self.sheet(sheet);
        bind_formula(&self.workbook, &sheet_id, raw, &BindOptions::default())
    }

    fn bind_with(&self, sheet: &str, raw: &str, options: &BindOptions) -> teburu_calc::BindResult {
        let sheet_id = self.sheet(sheet);
        bind_formula(&self.workbook, &sheet_id, raw, options)
    }

    fn bind_at(&self, sheet: &str, raw: &str, a1: &str) -> teburu_calc::BindResult {
        let options = BindOptions::new().with_anchor(CellAddr::parse_a1(a1).expect("anchor"));
        self.bind_with(sheet, raw, &options)
    }
}

fn column(id: u32, name: &str) -> TableColumn {
    TableColumn::new(id, name).expect("valid column")
}

fn bound_formula(result: &teburu_calc::BindResult) -> BoundFormula {
    assert_eq!(
        result.status,
        BindStatus::Bound,
        "expected bound formula; diagnostics: {:?}",
        result.diagnostics
    );
    result.bound.clone().expect("bound formula present")
}

fn bound_ref(expr: &BoundExpr) -> &BoundReference {
    match &expr.kind {
        BoundExprKind::Reference(reference) => reference,
        other => panic!("expected reference, found {other:?}"),
    }
}

fn diagnostic_codes(result: &teburu_calc::BindResult) -> Vec<&str> {
    result
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

fn has_note(result: &teburu_calc::BindResult, code: &str, note: &str) -> bool {
    result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == code && diagnostic.notes.iter().any(|n| n == note))
}

struct TestResolver;

impl FunctionResolver for TestResolver {
    fn resolve_function(&self, canonical_name: &str, _raw_name: &str) -> Option<FunctionOrigin> {
        match canonical_name {
            "MYVBA" => Some(FunctionOrigin::Vba),
            "MYHOST" => Some(FunctionOrigin::Host),
            _ => None,
        }
    }
}

#[test]
fn unqualified_name_prefers_sheet_scope_then_workbook_scope() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.add_name("Rate", DefinedNameScope::Workbook, "=Sheet1!$A$1");
    fixture.add_name(
        "Rate",
        DefinedNameScope::Sheet(fixture.sheet("Sheet1")),
        "=Sheet1!$B$2",
    );

    let result = fixture.bind("Sheet1", "=Rate");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined {
                scope,
                refers_to,
                definition,
                ..
            } => {
                assert_eq!(scope, &DefinedNameScope::Sheet(fixture.sheet("Sheet1")));
                assert_eq!(refers_to, "=Sheet1!$B$2");
                match definition {
                    DefinedNameDefinition::Reference { targets, .. } => {
                        assert_eq!(targets.len(), 1);
                        match &targets[0] {
                            DefinedNameTarget::Reference(reference) => {
                                assert_eq!(reference.bounds.to_string(), "$B$2");
                            }
                            other => panic!("expected reference target, found {other:?}"),
                        }
                    }
                    other => panic!("expected reference definition, found {other:?}"),
                }
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }

    let result_sheet2 = fixture.bind("Sheet2", "=Rate");
    let bound_sheet2 = bound_formula(&result_sheet2);
    match &bound_sheet2.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { scope, .. } => {
                assert_eq!(scope, &DefinedNameScope::Workbook);
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }
}

#[test]
fn sheet_qualified_name_searches_named_sheet_then_workbook() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.add_name(
        "LocalRate",
        DefinedNameScope::Sheet(fixture.sheet("Sheet2")),
        "=Sheet2!$A$1",
    );
    fixture.add_name("GlobalRate", DefinedNameScope::Workbook, "=Sheet1!$A$1");
    fixture.add_name(
        "GlobalRate",
        DefinedNameScope::Sheet(fixture.sheet("Sheet1")),
        "=Sheet1!$B$2",
    );

    let local = bound_formula(&fixture.bind("Sheet1", "=Sheet2!LocalRate"));
    match &local.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { scope, .. } => {
                assert_eq!(scope, &DefinedNameScope::Sheet(fixture.sheet("Sheet2")));
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }

    let global = bound_formula(&fixture.bind("Sheet1", "=Sheet2!GlobalRate"));
    match &global.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined {
                scope, refers_to, ..
            } => {
                assert_eq!(scope, &DefinedNameScope::Workbook);
                assert_eq!(refers_to, "=Sheet1!$A$1");
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name expression, found {other:?}"),
    }

    let missing = fixture.bind("Sheet1", "=Sheet2!NoSuch");
    assert!(diagnostic_codes(&missing).contains(&DIAG_NAME_UNKNOWN));
}

#[test]
fn let_local_shadows_defined_name_and_sequential_bindings_see_prior_locals() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("x", DefinedNameScope::Workbook, "=Sheet1!$A$1");

    let result = fixture.bind("Sheet1", "=LET(x,1,x+1)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Let { bindings, body } => {
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].name, "x");
            assert_eq!(bindings[0].normalized_name, "x");
            assert!(matches!(bindings[0].value.kind, BoundExprKind::Number(1.0)));
            match &body.kind {
                BoundExprKind::Binary { left, .. } => match &left.kind {
                    BoundExprKind::LocalRef(local) => {
                        assert_eq!(local.id, bindings[0].id);
                        assert_eq!(local.name, "x");
                    }
                    other => panic!("expected local ref, found {other:?}"),
                },
                other => panic!("expected binary body, found {other:?}"),
            }
        }
        other => panic!("expected let expression, found {other:?}"),
    }

    let deps = extract_dependencies(&bound);
    assert!(deps.dependencies.is_empty(), "locals excluded from deps");
    assert!(deps.diagnostics.is_empty());

    let nested = bound_formula(&fixture.bind("Sheet1", "=LET(x,10,LET(x,x+1,x))"));
    match &nested.root.kind {
        BoundExprKind::Let {
            bindings: outer,
            body,
        } => {
            assert_eq!(outer.len(), 1);
            match &body.kind {
                BoundExprKind::Let {
                    bindings: inner, ..
                } => {
                    assert_eq!(inner.len(), 1);
                    assert_ne!(inner[0].id, outer[0].id);
                    match &inner[0].value.kind {
                        BoundExprKind::Binary { left, .. } => match &left.kind {
                            BoundExprKind::LocalRef(local) => {
                                assert_eq!(local.id, outer[0].id, "value sees outer local");
                            }
                            other => panic!("expected outer local ref, found {other:?}"),
                        },
                        other => panic!("expected binary value, found {other:?}"),
                    }
                }
                other => panic!("expected nested let, found {other:?}"),
            }
        }
        other => panic!("expected let expression, found {other:?}"),
    }
}

#[test]
fn lambda_parameters_shadow_outer_locals_and_defined_names() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("y", DefinedNameScope::Workbook, "=Sheet1!$A$1");
    let result = fixture.bind("Sheet1", "=LET(y,5,LAMBDA(y,y+1)(2))");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Let { bindings, body } => {
            let outer_id = bindings[0].id;
            match &body.kind {
                BoundExprKind::Call {
                    callee,
                    target,
                    args,
                } => {
                    assert!(matches!(target, CallTarget::Expression));
                    assert_eq!(args.len(), 1);
                    let lambda = callee.as_ref().expect("callee present");
                    match &lambda.kind {
                        BoundExprKind::Lambda { params, body } => {
                            assert_eq!(params.len(), 1);
                            assert_ne!(params[0].id, outer_id);
                            match &body.kind {
                                BoundExprKind::Binary { left, .. } => match &left.kind {
                                    BoundExprKind::LocalRef(local) => {
                                        assert_eq!(local.id, params[0].id);
                                    }
                                    other => panic!("expected param local ref, found {other:?}"),
                                },
                                other => panic!("expected binary lambda body, found {other:?}"),
                            }
                        }
                        other => panic!("expected lambda, found {other:?}"),
                    }
                }
                other => panic!("expected call expression, found {other:?}"),
            }
        }
        other => panic!("expected let expression, found {other:?}"),
    }
    assert!(extract_dependencies(&bound).dependencies.is_empty());
}

#[test]
fn xlpm_hidden_local_names_match_case_insensitively_and_orphans_diagnose() {
    let fixture = Fixture::new(&["Sheet1"]);
    let ok = fixture.bind("Sheet1", "=LET(_xlpm.Total,1,_xlpm.total+2)");
    assert!(
        ok.diagnostics.is_empty(),
        "diagnostics: {:?}",
        ok.diagnostics
    );
    let ok_bound = bound_formula(&ok);
    assert!(extract_dependencies(&ok_bound).dependencies.is_empty());

    let orphan = fixture.bind("Sheet1", "=_xlpm.orphan+1");
    let bound = bound_formula(&orphan);
    assert!(diagnostic_codes(&orphan).contains(&DIAG_NAME_UNKNOWN));
    match &bound.root.kind {
        BoundExprKind::Binary { left, .. } => match &left.kind {
            BoundExprKind::Name(name) => match &name.resolution {
                NameResolution::Unresolved { reason, .. } => {
                    assert!(reason.contains("hidden local"));
                }
                other => panic!("expected unresolved name, found {other:?}"),
            },
            other => panic!("expected name, found {other:?}"),
        },
        other => panic!("expected binary, found {other:?}"),
    }
}

#[test]
fn hidden_and_builtin_defined_names_resolve() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name_full(
        "_xlnm.Print_Area",
        DefinedNameScope::Workbook,
        "=Sheet1!$A$1:$B$2",
        true,
        true,
    );
    let result = fixture.bind("Sheet1", "=_xlnm.Print_Area");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined {
                hidden, builtin, ..
            } => {
                assert!(hidden);
                assert!(builtin);
            }
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Name { name, .. } if name == "_xlnm.Print_Area"))
    );
    assert!(
        deps.dependencies.iter().any(
            |d| matches!(d, Dependency::Range { bounds, .. } if bounds.to_string() == "A1:B2")
        )
    );
}

#[test]
fn defined_name_classifies_ranges_values_and_formulas() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("DataRange", DefinedNameScope::Workbook, "=Sheet1!$A$1:$A$3");
    fixture.add_name("TaxRate", DefinedNameScope::Workbook, "=0.2");
    fixture.add_name(
        "TotalFormula",
        DefinedNameScope::Workbook,
        "=SUM(Sheet1!A1:A2)",
    );

    let range_bound = bound_formula(&fixture.bind("Sheet1", "=DataRange"));
    match &range_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Reference { targets, .. } => {
                    assert_eq!(targets.len(), 1);
                }
                other => panic!("expected range reference, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let value_bound = bound_formula(&fixture.bind("Sheet1", "=TaxRate"));
    match &value_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Value { targets, .. } => assert!(targets.is_empty()),
                other => panic!("expected value definition, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let formula_bound = bound_formula(&fixture.bind("Sheet1", "=TotalFormula"));
    match &formula_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Value { targets, .. } => {
                    assert_eq!(targets.len(), 1);
                }
                other => panic!("expected value formula with targets, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }
    let deps = extract_dependencies(&formula_bound);
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Name { name, .. } if name == "TotalFormula"))
    );
    assert!(
        deps.dependencies.iter().any(
            |d| matches!(d, Dependency::Range { bounds, .. } if bounds.to_string() == "A1:A2")
        )
    );
}

#[test]
fn defined_name_alias_chain_and_cycle_and_opaque_definition() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("BaseData", DefinedNameScope::Workbook, "=Sheet1!$A$1:$A$2");
    fixture.add_name("AliasData", DefinedNameScope::Workbook, "=BaseData");
    fixture.add_name("CycleA", DefinedNameScope::Workbook, "=CycleB");
    fixture.add_name("CycleB", DefinedNameScope::Workbook, "=CycleA");
    fixture.add_name("BrokenName", DefinedNameScope::Workbook, "=SUM(");

    let alias = bound_formula(&fixture.bind("Sheet1", "=AliasData"));
    match &alias.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Reference { targets, .. } => {
                    assert_eq!(targets.len(), 1);
                }
                other => panic!("expected aliased reference, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let cycle = fixture.bind("Sheet1", "=CycleA");
    assert!(diagnostic_codes(&cycle).contains(&DIAG_NAME_OPAQUE));
    let cycle_bound = bound_formula(&cycle);
    match &cycle_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Opaque { code, .. } => assert_eq!(code, "name.cycle"),
                other => panic!("expected opaque definition, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let broken = fixture.bind("Sheet1", "=BrokenName");
    assert!(diagnostic_codes(&broken).contains(&DIAG_NAME_OPAQUE));
    let broken_bound = bound_formula(&broken);
    match &broken_bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::Defined { definition, .. } => match definition {
                DefinedNameDefinition::Opaque { code, .. } => {
                    assert!(code.contains("parse") || code.contains("closing"));
                }
                other => panic!("expected opaque definition, found {other:?}"),
            },
            other => panic!("expected defined name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }

    let deps = extract_dependencies(&cycle_bound);
    assert!(
        deps.diagnostics
            .iter()
            .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
    );
}

#[test]
fn unqualified_qualified_and_absolute_refs_preserve_resolution_and_flags() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    let result = fixture.bind("Sheet1", "=A1+$B$2+Sheet2!C3");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Binary { left, .. } => match &left.kind {
            BoundExprKind::Binary {
                left: first,
                right: second,
                ..
            } => {
                let first_ref = bound_ref(first);
                assert_eq!(first_ref.form, ReferenceForm::Cell);
                match &first_ref.resolution {
                    ReferenceResolution::Local(SheetTarget::Single { sheet_name, .. }) => {
                        assert_eq!(sheet_name, "Sheet1");
                    }
                    other => panic!("expected local sheet resolution, found {other:?}"),
                }
                assert_eq!(first_ref.bounds.to_string(), "A1");

                let second_ref = bound_ref(second);
                match second_ref.bounds {
                    RangeRef::Cells { start, end } => {
                        assert_eq!(start.to_string(), "$B$2");
                        assert_eq!(end.to_string(), "$B$2");
                        assert!(start.col_absolute() && start.row_absolute());
                    }
                    other => panic!("expected cell range, found {other:?}"),
                }
            }
            other => panic!("expected binary, found {other:?}"),
        },
        other => panic!("expected binary root, found {other:?}"),
    }
    match &bound.root.kind {
        BoundExprKind::Binary { right, .. } => {
            let third_ref = bound_ref(right);
            match &third_ref.resolution {
                ReferenceResolution::Local(SheetTarget::Single { sheet_name, .. }) => {
                    assert_eq!(sheet_name, "Sheet2");
                }
                other => panic!("expected Sheet2 resolution, found {other:?}"),
            }
        }
        other => panic!("expected binary root, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert_eq!(deps.dependencies.len(), 3);
}

#[test]
fn missing_sheet_and_reversed_or_missing_3d_refs_diagnose_unresolved() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2", "Sheet3"]);
    let missing = fixture.bind("Sheet1", "=Missing!A1");
    assert!(diagnostic_codes(&missing).contains(&DIAG_REF_UNRESOLVED));
    let missing_bound = bound_formula(&missing);
    assert!(bound_ref(&missing_bound.root).is_unresolved());

    let reversed = fixture.bind("Sheet1", "=Sheet3:Sheet2!A1");
    assert!(diagnostic_codes(&reversed).contains(&DIAG_REF_UNRESOLVED));
    let reversed_bound = bound_formula(&reversed);
    match &bound_ref(&reversed_bound.root).resolution {
        ReferenceResolution::Unresolved(unresolved) => {
            assert!(unresolved.reason.contains("reversed"));
        }
        other => panic!("expected unresolved, found {other:?}"),
    }

    let missing_end = fixture.bind("Sheet1", "=Sheet1:Missing!A1");
    assert!(diagnostic_codes(&missing_end).contains(&DIAG_REF_UNRESOLVED));
    let missing_end_bound = bound_formula(&missing_end);
    assert!(bound_ref(&missing_end_bound.root).is_unresolved());

    let deps = extract_dependencies(&missing_bound);
    assert!(deps.dependencies.is_empty());
    assert!(
        deps.diagnostics
            .iter()
            .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
    );
}

#[test]
fn three_d_range_binds_ordered_sheet_span() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2", "Sheet3"]);
    let result = fixture.bind("Sheet2", "=SUM(Sheet1:Sheet3!A1:B2)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    let args = match &bound.root.kind {
        BoundExprKind::Call { args, .. } => args,
        other => panic!("expected call, found {other:?}"),
    };
    let reference = bound_ref(&args[0]);
    assert_eq!(reference.form, ReferenceForm::ThreeD);
    match &reference.resolution {
        ReferenceResolution::Local(SheetTarget::ThreeD {
            start_sheet_name,
            end_sheet_name,
            sheet_ids,
            sheet_names,
            ..
        }) => {
            assert_eq!(start_sheet_name, "Sheet1");
            assert_eq!(end_sheet_name, "Sheet3");
            assert_eq!(sheet_ids.len(), 3);
            assert_eq!(
                sheet_names,
                &vec![
                    "Sheet1".to_owned(),
                    "Sheet2".to_owned(),
                    "Sheet3".to_owned()
                ]
            );
        }
        other => panic!("expected 3D target, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    match &deps.dependencies[0] {
        Dependency::ThreeD {
            start_sheet_name,
            end_sheet_name,
            sheet_ids,
            bounds,
            ..
        } => {
            assert_eq!(start_sheet_name, "Sheet1");
            assert_eq!(end_sheet_name, "Sheet3");
            assert_eq!(sheet_ids.len(), 3);
            assert_eq!(bounds.to_string(), "A1:B2");
        }
        other => panic!("expected 3D dependency, found {other:?}"),
    }

    let single = bound_formula(&fixture.bind("Sheet1", "=SUM(Sheet2:Sheet2!A1)"));
    let single_args = match &single.root.kind {
        BoundExprKind::Call { args, .. } => args,
        other => panic!("expected call, found {other:?}"),
    };
    assert!(matches!(
        bound_ref(&single_args[0]).resolution,
        ReferenceResolution::Local(SheetTarget::ThreeD { ref sheet_ids, .. }) if sheet_ids.len() == 1
    ));
}

#[test]
fn whole_column_and_whole_row_refs_bind_with_forms_and_deps() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=SUM(A:C)+SUM($A:C)+SUM(2:4)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs.len(), 3);
    assert!(
        matches!(refs[0].bounds, RangeRef::WholeColumns { start, end } if start.to_string() == "A" && end.to_string() == "C")
    );
    assert_eq!(refs[0].form, ReferenceForm::WholeColumns);
    assert!(
        matches!(refs[1].bounds, RangeRef::WholeColumns { start, end } if start.to_string() == "$A" && end.to_string() == "C")
    );
    assert!(
        matches!(refs[2].bounds, RangeRef::WholeRows { start, end } if start.to_string() == "2" && end.to_string() == "4")
    );
    assert_eq!(refs[2].form, ReferenceForm::WholeRows);

    let deps = extract_dependencies(&bound);
    assert!(deps.dependencies.iter().any(|d| matches!(
        d,
        Dependency::WholeColumns {
            first_col: 1,
            last_col: 3,
            ..
        }
    )));
    assert!(deps.dependencies.iter().any(|d| matches!(
        d,
        Dependency::WholeRows {
            first_row: 2,
            last_row: 4,
            ..
        }
    )));
    assert_eq!(
        deps.dependencies
            .iter()
            .filter(|d| matches!(
                d,
                Dependency::WholeColumns {
                    first_col: 1,
                    last_col: 3,
                    ..
                }
            ))
            .count(),
        1,
        "$A:C and A:C dedupe to one dependency"
    );
}

fn collect_refs<'a>(expr: &'a BoundExpr, out: &mut Vec<&'a BoundReference>) {
    match &expr.kind {
        BoundExprKind::Reference(reference) => out.push(reference),
        BoundExprKind::Unary { operand, .. }
        | BoundExprKind::Percent(operand)
        | BoundExprKind::ImplicitIntersection(operand)
        | BoundExprKind::Spill { operand, .. } => collect_refs(operand, out),
        BoundExprKind::Binary { left, right, .. } => {
            collect_refs(left, out);
            collect_refs(right, out);
        }
        BoundExprKind::Call { callee, args, .. } => {
            if let Some(callee) = callee {
                collect_refs(callee, out);
            }
            for arg in args {
                collect_refs(arg, out);
            }
        }
        BoundExprKind::Array(array) => {
            for row in &array.rows {
                for item in row {
                    collect_refs(item, out);
                }
            }
        }
        BoundExprKind::Let { bindings, body } => {
            for binding in bindings {
                collect_refs(&binding.value, out);
            }
            collect_refs(body, out);
        }
        BoundExprKind::Lambda { body, .. } => collect_refs(body, out),
        _ => {}
    }
}

#[test]
fn external_refs_bind_declared_and_undeclared_targets() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_external(1, "https://example.invalid/Book.xlsx", &["Data"]);
    let result = fixture.bind(
        "Sheet1",
        "=[1]Data!A1+[Book.xlsx]Data!B2+[Other.xlsx]Sheet1!C3",
    );
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs.len(), 3);
    for reference in [refs[0], refs[1]] {
        assert_eq!(reference.form, ReferenceForm::External);
        match &reference.resolution {
            ReferenceResolution::External { target, sheets } => {
                assert!(target.declared);
                assert_eq!(target.link_index, Some(1));
                assert_eq!(target.target, "https://example.invalid/Book.xlsx");
                assert_eq!(sheets, "Data");
            }
            other => panic!("expected external target, found {other:?}"),
        }
    }
    match &refs[2].resolution {
        ReferenceResolution::External { target, .. } => {
            assert!(!target.declared);
            assert_eq!(target.target, "other.xlsx");
        }
        other => panic!("expected external target, found {other:?}"),
    }
    assert!(diagnostic_codes(&result).contains(&DIAG_EXTERNAL_UNDECLARED));
    assert_eq!(
        result
            .diagnostics
            .iter()
            .filter(|d| d.code == DIAG_EXTERNAL_UNDECLARED)
            .count(),
        1
    );

    let deps = extract_dependencies(&bound);
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::External { target, sheets, bounds: Some(b), .. } if target.declared && sheets == "Data" && b.to_string() == "A1"))
    );
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::External { target, .. } if !target.declared && target.target == "other.xlsx"))
    );
}

#[test]
fn external_defined_name_binds_typed_external_name() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_external(1, "Book.xlsx", &["Data"]);
    let result = fixture.bind("Sheet1", "=[Book.xlsx]Data!MyName");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Name(name) => match &name.resolution {
            NameResolution::External {
                target,
                sheets,
                name: external_name,
            } => {
                assert!(target.declared);
                assert_eq!(target.link_index, Some(1));
                assert_eq!(sheets, "Data");
                assert_eq!(external_name, "MyName");
            }
            other => panic!("expected external name, found {other:?}"),
        },
        other => panic!("expected name, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert!(
        deps.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::External { name: Some(name), bounds: None, .. } if name == "MyName"))
    );
}

#[test]
fn range_operator_collapses_to_single_range_dependency_and_normalizes_bounds() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    let result = fixture.bind("Sheet1", "=SUM(A1:B2)+SUM(B2:A1)+SUM(Sheet2!A1:B2)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs.len(), 3);
    assert_eq!(refs[0].form, ReferenceForm::Range);
    assert_eq!(refs[0].bounds.to_string(), "A1:B2");
    assert_eq!(refs[1].bounds.to_string(), "A1:B2");
    match &refs[2].resolution {
        ReferenceResolution::Local(SheetTarget::Single { sheet_name, .. }) => {
            assert_eq!(sheet_name, "Sheet2");
        }
        other => panic!("expected Sheet2, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert_eq!(deps.dependencies.len(), 2);
    assert!(deps.dependencies.iter().any(|d| matches!(d, Dependency::Range { bounds, sheet_name, .. } if sheet_name == "Sheet1" && bounds.to_string() == "A1:B2")));
    assert!(deps.dependencies.iter().any(|d| matches!(d, Dependency::Range { bounds, sheet_name, .. } if sheet_name == "Sheet2" && bounds.to_string() == "A1:B2")));
}

#[test]
fn out_of_bounds_hand_built_ast_reports_ref_error_without_panicking() {
    let fixture = Fixture::new(&["Sheet1"]);
    let sheet_id = fixture.sheet("Sheet1");
    let expr = Expr::new(
        ExprKind::CellRef(AstCellRef {
            qualifier: None,
            col: 16_385,
            row: 1,
            col_abs: false,
            row_abs: false,
        }),
        Span::new(0, 5),
    );
    let result = bind_formula_ast(
        &fixture.workbook,
        &sheet_id,
        "=XFE1",
        &expr,
        &BindOptions::default(),
    );
    assert_eq!(result.status, BindStatus::Bound);
    assert!(diagnostic_codes(&result).contains(&DIAG_REF_OUT_OF_BOUNDS));
    let bound = bound_formula(&result);
    assert!(matches!(
        bound.root.kind,
        BoundExprKind::Error(ErrorLiteral::Ref)
    ));

    let bad_col = Expr::new(
        ExprKind::ColumnRef(AstColumnRef {
            qualifier: None,
            col: 0,
            abs: false,
        }),
        Span::new(0, 1),
    );
    let col_result = bind_formula_ast(
        &fixture.workbook,
        &sheet_id,
        "A",
        &bad_col,
        &BindOptions::default(),
    );
    assert!(diagnostic_codes(&col_result).contains(&DIAG_REF_OUT_OF_BOUNDS));
    assert!(matches!(
        bound_formula(&col_result).root.kind,
        BoundExprKind::Error(ErrorLiteral::Ref)
    ));

    let bad_row = Expr::new(
        ExprKind::RowRef(AstRowRef {
            qualifier: None,
            row: 1_048_577,
            abs: false,
        }),
        Span::new(0, 1),
    );
    let row_result = bind_formula_ast(
        &fixture.workbook,
        &sheet_id,
        "1",
        &bad_row,
        &BindOptions::default(),
    );
    assert!(diagnostic_codes(&row_result).contains(&DIAG_REF_OUT_OF_BOUNDS));
}

#[test]
fn structured_column_and_keywords_resolve_to_expected_ranges() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:C5",
        vec![
            column(1, "Amount").with_totals_row_function("sum"),
            column(2, "Qty"),
            column(3, "Price"),
        ],
        true,
        true,
    );

    let column_bound = bound_formula(&fixture.bind("Sheet1", "=SUM(Sales[Amount])"));
    match &column_bound.root.kind {
        BoundExprKind::Call { args, .. } => match &args[0].kind {
            BoundExprKind::StructuredReference(structured) => {
                assert_eq!(structured.status, StructuredStatus::Resolved);
                assert_eq!(structured.table_id, Some(1));
                assert_eq!(structured.table_name.as_deref(), Some("Sales"));
                assert_eq!(structured.sheet_name.as_deref(), Some("Sheet1"));
                assert_eq!(structured.bounds.expect("bounds").to_string(), "A2:A4");
                assert_eq!(structured.columns.len(), 1);
                assert_eq!(structured.columns[0].name, "Amount");
                assert_eq!(structured.columns[0].col, 1);
                assert_eq!(
                    structured.columns[0].totals_row_function.as_deref(),
                    Some("sum")
                );
            }
            other => panic!("expected structured ref, found {other:?}"),
        },
        other => panic!("expected call, found {other:?}"),
    }

    let headers = bound_formula(&fixture.bind("Sheet1", "=Sales[[#Headers],[Amount]]"));
    match &headers.root.kind {
        BoundExprKind::StructuredReference(structured) => {
            assert_eq!(structured.bounds.expect("bounds").to_string(), "A1");
        }
        other => panic!("expected structured ref, found {other:?}"),
    }

    let totals = bound_formula(&fixture.bind("Sheet1", "=Sales[[#Totals],[Amount]]"));
    match &totals.root.kind {
        BoundExprKind::StructuredReference(structured) => {
            assert_eq!(structured.bounds.expect("bounds").to_string(), "A5");
        }
        other => panic!("expected structured ref, found {other:?}"),
    }

    let all = bound_formula(&fixture.bind("Sheet1", "=Sales[#All]"));
    match &all.root.kind {
        BoundExprKind::StructuredReference(structured) => {
            assert_eq!(structured.bounds.expect("bounds").to_string(), "A1:C5");
        }
        other => panic!("expected structured ref, found {other:?}"),
    }

    let data = bound_formula(&fixture.bind("Sheet1", "=Sales[#Data]"));
    match &data.root.kind {
        BoundExprKind::StructuredReference(structured) => {
            assert_eq!(structured.bounds.expect("bounds").to_string(), "A2:C4");
        }
        other => panic!("expected structured ref, found {other:?}"),
    }

    let deps = extract_dependencies(&column_bound);
    assert!(deps.dependencies.iter().any(|d| matches!(d, Dependency::Structured { table_id: 1, table_name, bounds, .. } if table_name == "Sales" && bounds.to_string() == "A2:A4")));
}

#[test]
fn structured_this_row_refs_use_formula_anchor_and_report_missing_anchor() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:B4",
        vec![column(1, "Amount"), column(2, "Qty")],
        true,
        false,
    );

    let result = fixture.bind_at("Sheet1", "=[@Amount]+Sales[@Qty]", "B2");
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_structured(&bound.root, &mut refs);
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0].table_name.as_deref(), Some("Sales"));
    assert!(refs[0].uses_this_row);
    assert_eq!(refs[0].anchor_row, Some(2));
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A2");
    assert_eq!(refs[1].bounds.expect("bounds").to_string(), "B2");

    let no_anchor = fixture.bind("Sheet1", "=Sales[@Amount]");
    assert!(diagnostic_codes(&no_anchor).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let no_anchor_bound = bound_formula(&no_anchor);
    let mut refs = Vec::new();
    collect_structured(&no_anchor_bound.root, &mut refs);
    assert!(matches!(
        refs[0].status,
        StructuredStatus::Unresolved { ref reason } if reason.contains("anchor")
    ));

    let outside = fixture.bind_at("Sheet1", "=Sales[@Amount]", "B10");
    assert!(diagnostic_codes(&outside).contains(&DIAG_STRUCTURED_UNRESOLVED));

    let tableless_outside = fixture.bind_at("Sheet1", "=[@Amount]", "B10");
    assert!(diagnostic_codes(&tableless_outside).contains(&DIAG_STRUCTURED_UNRESOLVED));

    let this_row_keyword =
        bound_formula(&fixture.bind_at("Sheet1", "=Sales[[#This Row],[Amount]]", "B3"));
    let mut refs = Vec::new();
    collect_structured(&this_row_keyword.root, &mut refs);
    assert!(refs[0].uses_this_row);
    assert_eq!(refs[0].anchor_row, Some(3));
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A3");

    let this_row_all = bound_formula(&fixture.bind_at("Sheet1", "=Sales[#This Row]", "B3"));
    let mut refs = Vec::new();
    collect_structured(&this_row_all.root, &mut refs);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A3:B3");
}

fn collect_structured<'a>(
    expr: &'a BoundExpr,
    out: &mut Vec<&'a teburu_calc::ir::BoundStructuredReference>,
) {
    match &expr.kind {
        BoundExprKind::StructuredReference(structured) => out.push(structured),
        BoundExprKind::Binary { left, right, .. } => {
            collect_structured(left, out);
            collect_structured(right, out);
        }
        BoundExprKind::Call { callee, args, .. } => {
            if let Some(callee) = callee {
                collect_structured(callee, out);
            }
            for arg in args {
                collect_structured(arg, out);
            }
        }
        BoundExprKind::Unary { operand, .. }
        | BoundExprKind::Percent(operand)
        | BoundExprKind::ImplicitIntersection(operand) => collect_structured(operand, out),
        _ => {}
    }
}

#[test]
fn structured_compound_and_column_ranges_and_discontiguous_errors() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:C5",
        vec![column(1, "Amount"), column(2, "Qty"), column(3, "Price")],
        true,
        true,
    );

    let col_range = bound_formula(&fixture.bind("Sheet1", "=SUM(Sales[[Amount]:[Price]])"));
    let mut refs = Vec::new();
    collect_structured(&col_range.root, &mut refs);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A2:C4");
    assert_eq!(refs[0].columns.len(), 3);

    let compound = bound_formula(&fixture.bind("Sheet1", "=SUM(Sales[[#Data],[Amount]])"));
    let mut refs = Vec::new();
    collect_structured(&compound.root, &mut refs);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A2:A4");

    let header_range = bound_formula(&fixture.bind("Sheet1", "=Sales[[#Headers],[Amount]:[Qty]]"));
    let mut refs = Vec::new();
    collect_structured(&header_range.root, &mut refs);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "A1:B1");

    let discontiguous = fixture.bind("Sheet1", "=SUM(Sales[[#Headers],[#Totals]])");
    assert!(diagnostic_codes(&discontiguous).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let discontiguous_bound = bound_formula(&discontiguous);
    let mut refs = Vec::new();
    collect_structured(&discontiguous_bound.root, &mut refs);
    assert!(matches!(
        refs[0].status,
        StructuredStatus::Unresolved { ref reason } if reason.contains("discontiguous")
    ));

    let inverted = fixture.bind("Sheet1", "=SUM(Sales[[Price]:[Amount]])");
    assert!(diagnostic_codes(&inverted).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let inverted_bound = bound_formula(&inverted);
    let mut refs = Vec::new();
    collect_structured(&inverted_bound.root, &mut refs);
    assert!(matches!(
        refs[0].status,
        StructuredStatus::Unresolved { ref reason } if reason.contains("inverted")
    ));
}

#[test]
fn structured_missing_table_column_and_tableless_refs_diagnose() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:B3",
        vec![column(1, "Amount"), column(2, "Qty")],
        true,
        false,
    );

    let missing_col = fixture.bind("Sheet1", "=SUM(Sales[NoSuchCol])");
    assert!(diagnostic_codes(&missing_col).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let missing_col_bound = bound_formula(&missing_col);
    let mut refs = Vec::new();
    collect_structured(&missing_col_bound.root, &mut refs);
    assert!(
        matches!(refs[0].status, StructuredStatus::Unresolved { ref reason } if reason.contains("NoSuchCol"))
    );

    let missing_table = fixture.bind("Sheet1", "=SUM(NoTable[Amount])");
    assert!(diagnostic_codes(&missing_table).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let missing_table_bound = bound_formula(&missing_table);
    let mut refs = Vec::new();
    collect_structured(&missing_table_bound.root, &mut refs);
    assert!(
        matches!(refs[0].status, StructuredStatus::Unresolved { ref reason } if reason.contains("not found"))
    );

    let tableless = fixture.bind_at("Sheet1", "=[@Qty]", "B2");
    assert!(
        tableless.diagnostics.is_empty(),
        "diagnostics: {:?}",
        tableless.diagnostics
    );
    let tableless_bound = bound_formula(&tableless);
    let mut refs = Vec::new();
    collect_structured(&tableless_bound.root, &mut refs);
    assert_eq!(refs[0].table_name.as_deref(), Some("Sales"));
    assert!(refs[0].uses_this_row);
    assert_eq!(refs[0].bounds.expect("bounds").to_string(), "B2");

    let deps = extract_dependencies(&missing_col_bound);
    assert!(deps.dependencies.is_empty());
    assert!(
        deps.diagnostics
            .iter()
            .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
    );
}

#[test]
fn structured_calculated_column_and_totals_metadata_capture() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    let amount = column(1, "Amount")
        .with_calculated_column_formula(CoreFormula::normal("=[@Qty]*[@Price]"))
        .with_totals_row_function("sum")
        .with_totals_row_label("Total");
    let qty = column(2, "Qty");
    let price = column(3, "Price");
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:C4",
        vec![amount, qty, price],
        true,
        true,
    );
    let result = fixture.bind("Sheet1", "=SUM(Sales[[#Data],[Amount]])");
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_structured(&bound.root, &mut refs);
    let structured = refs[0];
    assert_eq!(structured.columns.len(), 1);
    assert!(structured.columns[0].has_calculated_formula);
    assert_eq!(
        structured.columns[0].calculated_column_formula.as_deref(),
        Some("=[@Qty]*[@Price]")
    );
    assert_eq!(
        structured.columns[0].totals_row_function.as_deref(),
        Some("sum")
    );
    assert_eq!(
        structured.columns[0].totals_row_label.as_deref(),
        Some("Total")
    );
}

#[test]
fn structured_keywords_require_header_and_totals_rows() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "NoTotals",
        "Sheet1",
        "A1:B3",
        vec![column(1, "A"), column(2, "B")],
        true,
        false,
    );
    fixture.add_table(
        2,
        "NoHeader",
        "Sheet1",
        "D1:E2",
        vec![column(1, "A"), column(2, "B")],
        false,
        false,
    );
    let no_totals = fixture.bind("Sheet1", "=NoTotals[#Totals]");
    assert!(diagnostic_codes(&no_totals).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let bound = bound_formula(&no_totals);
    let mut refs = Vec::new();
    collect_structured(&bound.root, &mut refs);
    assert!(
        matches!(refs[0].status, StructuredStatus::Unresolved { ref reason } if reason.contains("totals"))
    );

    let no_header = fixture.bind("Sheet1", "=NoHeader[#Headers]");
    assert!(diagnostic_codes(&no_header).contains(&DIAG_STRUCTURED_UNRESOLVED));
    let bound = bound_formula(&no_header);
    let mut refs = Vec::new();
    collect_structured(&bound.root, &mut refs);
    assert!(
        matches!(refs[0].status, StructuredStatus::Unresolved { ref reason } if reason.contains("header"))
    );
}

#[test]
fn missing_arguments_and_array_constants_preserved() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=IF(A1,,B1)+SUM({1,2;3,4})");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Binary { left, right, .. } => {
            match &left.kind {
                BoundExprKind::Call { target, args, .. } => {
                    assert!(
                        matches!(target, CallTarget::Function(symbol) if symbol.canonical_name == "IF")
                    );
                    assert_eq!(args.len(), 3);
                    assert!(matches!(args[1].kind, BoundExprKind::Missing));
                }
                other => panic!("expected IF call, found {other:?}"),
            }
            match &right.kind {
                BoundExprKind::Call { args, .. } => match &args[0].kind {
                    BoundExprKind::Array(array) => {
                        assert_eq!(array.rows.len(), 2);
                        assert_eq!(array.rows[0].len(), 2);
                    }
                    other => panic!("expected array, found {other:?}"),
                },
                other => panic!("expected SUM call, found {other:?}"),
            }
        }
        other => panic!("expected binary, found {other:?}"),
    }
    let deps = extract_dependencies(&bound);
    assert_eq!(deps.dependencies.len(), 2);
}

#[test]
fn unknown_functions_remain_unresolved_with_diagnostics() {
    let fixture = Fixture::new(&["Sheet1"]);
    for raw in ["=FOOBAR(1)", "=_xlfn.NOPE(1)"] {
        let result = fixture.bind("Sheet1", raw);
        assert!(diagnostic_codes(&result).contains(&DIAG_FUNCTION_UNKNOWN));
        let bound = bound_formula(&result);
        match &bound.root.kind {
            BoundExprKind::Call { target, .. } => match target {
                CallTarget::Function(symbol) => {
                    assert_eq!(symbol.origin, FunctionOrigin::Unresolved);
                    assert_eq!(
                        symbol.canonical_name,
                        raw.trim_start_matches('=')
                            .trim_start_matches("_xlfn.")
                            .split('(')
                            .next()
                            .expect("callee")
                    );
                }
                other => panic!("expected function target, found {other:?}"),
            },
            other => panic!("expected call, found {other:?}"),
        }
        let deps = extract_dependencies(&bound);
        assert!(
            deps.diagnostics
                .iter()
                .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
        );
    }
}

#[test]
fn prefixed_known_functions_resolve_via_metadata_and_baseline() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind(
        "Sheet1",
        "=_xlfn.XLOOKUP(A1,B1:B3,C1:C3)+_xlfn._xlws.FILTER(A1:A3,B1:B3)+SUM(A1:A2)",
    );
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    let mut names = Vec::new();
    collect_function_names(&bound.root, &mut names);
    names.sort();
    assert_eq!(names, vec!["FILTER", "SUM", "XLOOKUP"]);
}

fn collect_function_names(expr: &BoundExpr, out: &mut Vec<String>) {
    match &expr.kind {
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            if let CallTarget::Function(symbol) = target {
                out.push(symbol.canonical_name.clone());
            }
            if let Some(callee) = callee {
                collect_function_names(callee, out);
            }
            for arg in args {
                collect_function_names(arg, out);
            }
        }
        BoundExprKind::Binary { left, right, .. } => {
            collect_function_names(left, out);
            collect_function_names(right, out);
        }
        BoundExprKind::Unary { operand, .. }
        | BoundExprKind::Percent(operand)
        | BoundExprKind::ImplicitIntersection(operand)
        | BoundExprKind::Spill { operand, .. } => collect_function_names(operand, out),
        BoundExprKind::Let { bindings, body } => {
            for binding in bindings {
                collect_function_names(&binding.value, out);
            }
            collect_function_names(body, out);
        }
        BoundExprKind::Lambda { body, .. } => collect_function_names(body, out),
        _ => {}
    }
}

#[test]
fn function_resolver_and_extra_functions_hooks_resolve_origins_and_deps() {
    let fixture = Fixture::new(&["Sheet1"]);
    let options = BindOptions::new()
        .with_extra_function("EXTRAFN")
        .with_function_resolver(Arc::new(TestResolver));
    let result = fixture.bind_with("Sheet1", "=MYVBA(1)+MYHOST(2)+EXTRAFN(3)", &options);
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    let mut symbols = Vec::new();
    collect_functions(&bound.root, &mut symbols);
    assert_eq!(symbols.len(), 3);
    assert_eq!(symbols[0].canonical_name, "MYVBA");
    assert_eq!(symbols[0].origin, FunctionOrigin::Vba);
    assert_eq!(symbols[1].canonical_name, "MYHOST");
    assert_eq!(symbols[1].origin, FunctionOrigin::Host);
    assert_eq!(symbols[2].canonical_name, "EXTRAFN");
    assert_eq!(symbols[2].origin, FunctionOrigin::Custom);

    let deps = extract_dependencies(&bound);
    let host_deps: Vec<_> = deps
        .dependencies
        .iter()
        .filter_map(|d| match d {
            Dependency::Host { function, origin } => Some((function.as_str(), *origin)),
            _ => None,
        })
        .collect();
    assert_eq!(
        host_deps,
        vec![
            ("EXTRAFN", FunctionOrigin::Custom),
            ("MYHOST", FunctionOrigin::Host),
            ("MYVBA", FunctionOrigin::Vba),
        ]
    );
}

fn collect_functions<'a>(expr: &'a BoundExpr, out: &mut Vec<&'a teburu_calc::ir::FunctionSymbol>) {
    match &expr.kind {
        BoundExprKind::Call {
            callee,
            target,
            args,
        } => {
            if let CallTarget::Function(symbol) = target {
                out.push(symbol);
            }
            if let Some(callee) = callee {
                collect_functions(callee, out);
            }
            for arg in args {
                collect_functions(arg, out);
            }
        }
        BoundExprKind::Binary { left, right, .. } => {
            collect_functions(left, out);
            collect_functions(right, out);
        }
        BoundExprKind::Unary { operand, .. }
        | BoundExprKind::Percent(operand)
        | BoundExprKind::ImplicitIntersection(operand)
        | BoundExprKind::Spill { operand, .. } => collect_functions(operand, out),
        BoundExprKind::Let { bindings, body } => {
            for binding in bindings {
                collect_functions(&binding.value, out);
            }
            collect_functions(body, out);
        }
        BoundExprKind::Lambda { body, .. } => collect_functions(body, out),
        _ => {}
    }
}

#[test]
fn malformed_let_and_lambda_syntax_diagnoses_without_panicking() {
    let fixture = Fixture::new(&["Sheet1"]);
    let bad_binding = fixture.bind("Sheet1", "=LET(A1,1,2)");
    assert!(diagnostic_codes(&bad_binding).contains(&DIAG_LET_BINDING));
    let bound = bound_formula(&bad_binding);
    match &bound.root.kind {
        BoundExprKind::Let { bindings, .. } => {
            assert!(bindings[0].name.contains("__invalid"));
        }
        other => panic!("expected let, found {other:?}"),
    }

    let bad_arity = fixture.bind("Sheet1", "=LET(x,1)");
    assert!(diagnostic_codes(&bad_arity).contains(&DIAG_LET_ARITY));

    let bad_param = fixture.bind("Sheet1", "=LAMBDA(A1,A1)");
    assert!(diagnostic_codes(&bad_param).contains(&DIAG_LAMBDA_PARAM));
    let bound = bound_formula(&bad_param);
    match &bound.root.kind {
        BoundExprKind::Lambda { params, .. } => assert!(params.is_empty()),
        other => panic!("expected lambda, found {other:?}"),
    }

    let bad_lambda_arity = fixture.bind("Sheet1", "=LAMBDA()");
    assert!(diagnostic_codes(&bad_lambda_arity).contains(&DIAG_LAMBDA_ARITY));
}

#[test]
fn let_bound_lambda_callable_resolves_locally() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=LET(f,LAMBDA(x,x+1),f(2))");
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Let { bindings, body } => match &body.kind {
            BoundExprKind::Call {
                target,
                args,
                callee,
            } => {
                assert!(callee.is_none());
                match target {
                    CallTarget::Local(local) => {
                        assert_eq!(local.id, bindings[0].id);
                        assert!(local.name.eq_ignore_ascii_case("f"));
                    }
                    other => panic!("expected local callable, found {other:?}"),
                }
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected call body, found {other:?}"),
        },
        other => panic!("expected let, found {other:?}"),
    }
    assert!(extract_dependencies(&bound).dependencies.is_empty());
}

#[test]
fn spill_reference_validates_anchor_and_context() {
    let fixture = Fixture::new(&["Sheet1"]);
    let ok = fixture.bind("Sheet1", "=A1#");
    assert!(ok.diagnostics.is_empty());
    let bound = bound_formula(&ok);
    assert!(bound.uses_spill);
    match &bound.root.kind {
        BoundExprKind::Spill { anchor, valid, .. } => {
            assert_eq!(anchor, &Some(CellAddr::parse_a1("A1").expect("A1")));
            assert!(valid);
        }
        other => panic!("expected spill, found {other:?}"),
    }

    let multi = fixture.bind("Sheet1", "=SUM(A1:B2)#");
    assert!(diagnostic_codes(&multi).contains(&DIAG_SPILL_INVALID));
    let multi_bound = bound_formula(&multi);
    match &multi_bound.root.kind {
        BoundExprKind::Spill {
            anchor,
            valid,
            reason,
            ..
        } => {
            assert!(anchor.is_none());
            assert!(!valid);
            assert!(reason.is_some());
        }
        other => panic!("expected spill, found {other:?}"),
    }

    let legacy = BindOptions::new().with_formula_context(FormulaContext::Legacy);
    let legacy_result = fixture.bind_with("Sheet1", "=A1#", &legacy);
    assert!(diagnostic_codes(&legacy_result).contains(&DIAG_SPILL_LEGACY_CONTEXT));
    assert!(
        legacy_result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SPILL_LEGACY_CONTEXT && d.severity == Severity::Warning)
    );

    let external = fixture.bind("Sheet1", "=[1]Sheet1!A1#");
    assert!(diagnostic_codes(&external).contains(&DIAG_SPILL_INVALID));
}

#[test]
fn implicit_intersection_and_array_context_are_exposed() {
    let fixture = Fixture::new(&["Sheet1"]);
    let array_range = RangeRef::parse_a1("A1:A3").expect("range");
    let options = BindOptions::new()
        .with_formula_context(FormulaContext::Legacy)
        .with_anchor(CellAddr::parse_a1("C3").expect("C3"))
        .with_array_formula_range(array_range)
        .with_spill_range(array_range);
    let result = fixture.bind_with("Sheet1", "=@A1:A3+1", &options);
    let bound = bound_formula(&result);
    assert!(bound.uses_implicit_intersection);
    assert_eq!(bound.context, FormulaContext::Legacy);
    assert_eq!(bound.anchor, Some(CellAddr::parse_a1("C3").expect("C3")));
    assert_eq!(bound.array_formula_range, Some(array_range));
    assert_eq!(bound.spill_range, Some(array_range));
    match &bound.root.kind {
        BoundExprKind::Binary { left, .. } => match &left.kind {
            BoundExprKind::ImplicitIntersection(inner) => {
                assert!(matches!(inner.kind, BoundExprKind::Reference(_)));
            }
            other => panic!("expected implicit intersection, found {other:?}"),
        },
        other => panic!("expected binary, found {other:?}"),
    }
}

#[test]
fn opaque_and_malformed_formulas_are_classified_with_spans() {
    let fixture = Fixture::new(&["Sheet1"]);
    for raw in ["", "   ", "=", "=SUM(", "=1 2", "=R1C1", "={1,2;3}"] {
        let result = fixture.bind("Sheet1", raw);
        assert_eq!(result.status, BindStatus::Opaque, "raw {raw:?}");
        assert!(result.bound.is_none());
        assert!(result.failure.is_some());
        assert!(!result.diagnostics.is_empty());
        assert_eq!(result.raw_formula, raw);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| { matches!(d.code.as_str(), DIAG_FORMULA_OPAQUE | DIAG_FORMULA_PARSE) }),
            "raw {raw:?} diagnostics: {:?}",
            result.diagnostics
        );
    }
    let empty = fixture.bind("Sheet1", "");
    assert_eq!(empty.failure, Some(BindFailure::EmptyFormula));
    assert!(diagnostic_codes(&empty).contains(&DIAG_FORMULA_OPAQUE));

    let r1c1 = fixture.bind("Sheet1", "=R1C1");
    match &r1c1.failure {
        Some(BindFailure::Parse { kind, .. }) => {
            assert_eq!(*kind, teburu_formula::ParseErrorKind::UnsupportedR1C1);
        }
        other => panic!("expected R1C1 parse failure, found {other:?}"),
    }
    assert!(has_note(
        &r1c1,
        DIAG_FORMULA_PARSE,
        "parse.unsupported_r1c1"
    ));
    let parse_error = fixture.bind("Sheet1", "=1 2");
    let parse_diag = parse_error
        .diagnostics
        .iter()
        .find(|d| d.code == DIAG_FORMULA_PARSE)
        .expect("parse diagnostic");
    match &parse_diag.primary {
        teburu_core::diagnostic::DiagnosticLocation::FormulaSpan { start, end, .. } => {
            assert!(start < end);
        }
        other => panic!("expected formula span, found {other:?}"),
    }

    let sheet_missing = bind_formula(
        &fixture.workbook,
        &SheetId::derive(&[b"no-such-sheet"]),
        "=1",
        &BindOptions::default(),
    );
    assert_eq!(sheet_missing.status, BindStatus::Opaque);
    assert!(matches!(
        sheet_missing.failure,
        Some(BindFailure::SheetNotFound { .. })
    ));
}

#[test]
fn workbook_binding_leaves_numeric_columns_compact() {
    let mut fixture = Fixture::new(&["Data"]);
    let id = fixture.sheet("Data");
    let mut builder = teburu_core::sheet::SheetDataBuilder::new(Default::default());
    for row in 1..=300 {
        assert!(builder.push_number(CellAddr::new(row, 1).unwrap(), f64::from(row), None));
    }
    let anchor = CellAddr::new(300, 2).unwrap();
    assert!(builder.push(
        anchor,
        Cell::from_formula(CoreFormula::normal("SUM(A1:A300)")),
        None
    ));
    *fixture.workbook.sheet_mut(&id).unwrap().data_mut() = builder.finish();
    let data = fixture.workbook.sheet(&id).unwrap().data();
    let before = data.memory_estimate_bytes();
    let bound = bind_workbook(&fixture.workbook, &BindOptions::default());
    assert_eq!(bound.len(), 1);
    assert_eq!(bound.formulas[0].address, anchor);
    assert!(bound.formulas[0].result.bound.is_some());
    assert_eq!(data.memory_estimate_bytes(), before);
}

#[test]
fn workbook_batch_binds_normal_shared_array_dynamic_and_data_table_formulas() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    for (a1, value) in [("A1", 1.0), ("A2", 2.0), ("A3", 3.0)] {
        fixture.set_value("Sheet1", a1, CellValue::number(value).expect("finite"));
    }
    let shared_range = RangeRef::parse_a1("B1:B3").expect("range");
    let master = CellAddr::parse_a1("B1").expect("B1");
    fixture.set_formula(
        "Sheet1",
        "B1",
        "=A1*$C$1",
        FormulaKind::shared(1, Some(master), Some(shared_range)),
    );
    fixture.set_formula(
        "Sheet1",
        "B2",
        "",
        FormulaKind::shared(1, Some(master), Some(shared_range)),
    );
    fixture.set_formula(
        "Sheet1",
        "B3",
        "",
        FormulaKind::shared(1, Some(master), Some(shared_range)),
    );
    fixture.set_formula("Sheet1", "C1", "=SUM(A1:A3)", FormulaKind::Normal);
    let array_range = RangeRef::parse_a1("D1:D3").expect("range");
    fixture.set_formula(
        "Sheet1",
        "D1",
        "=A1:A3",
        FormulaKind::array(Some(array_range)),
    );
    let spill_range = RangeRef::parse_a1("E1:E3").expect("range");
    fixture.set_formula(
        "Sheet1",
        "E1",
        "=UNIQUE(A1:A3)",
        FormulaKind::dynamic_array(Some(spill_range)),
    );
    fixture.set_formula(
        "Sheet1",
        "F1",
        "",
        FormulaKind::data_table(
            Some(RangeRef::parse_a1("F1:F2").expect("range")),
            false,
            false,
        ),
    );
    fixture.set_formula("Sheet1", "G2", "", FormulaKind::shared(99, None, None));
    fixture.set_formula("Sheet2", "A1", "=Sheet1!A1", FormulaKind::Normal);

    let bound = bind_workbook(&fixture.workbook, &BindOptions::default());
    assert_eq!(bound.len(), 9);
    assert!(bound.has_opaque());
    let addresses: Vec<String> = bound
        .formulas
        .iter()
        .map(|entry| format!("{}!{}", entry.sheet_name, entry.address.to_a1()))
        .collect();
    assert_eq!(
        addresses,
        vec![
            "Sheet1!B1",
            "Sheet1!C1",
            "Sheet1!D1",
            "Sheet1!E1",
            "Sheet1!F1",
            "Sheet1!B2",
            "Sheet1!G2",
            "Sheet1!B3",
            "Sheet2!A1",
        ]
    );

    let b1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("B1").expect("B1"),
        )
        .expect("B1 bound");
    assert!(b1.result.diagnostics.is_empty());
    let b2 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("B2").expect("B2"),
        )
        .expect("B2 bound");
    assert_eq!(b2.raw_formula, "");
    assert_eq!(b2.effective_formula, "A2*$C$1");
    assert_eq!(b2.result.raw_formula, "A2*$C$1");
    let b2_bound = bound_formula(&b2.result);
    let mut refs = Vec::new();
    collect_refs(&b2_bound.root, &mut refs);
    assert_eq!(refs[0].bounds.to_string(), "A2");
    let b3 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("B3").expect("B3"),
        )
        .expect("B3 bound");
    assert_eq!(b3.effective_formula, "A3*$C$1");

    let c1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("C1").expect("C1"),
        )
        .expect("C1 bound");
    assert!(c1.result.diagnostics.is_empty());

    let d1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("D1").expect("D1"),
        )
        .expect("D1 bound");
    let d1_bound = bound_formula(&d1.result);
    assert_eq!(d1_bound.context, FormulaContext::Legacy);
    assert_eq!(d1_bound.array_formula_range, Some(array_range));

    let e1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("E1").expect("E1"),
        )
        .expect("E1 bound");
    let e1_bound = bound_formula(&e1.result);
    assert_eq!(e1_bound.context, FormulaContext::DynamicArray);
    assert_eq!(e1_bound.spill_range, Some(spill_range));

    let f1 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("F1").expect("F1"),
        )
        .expect("F1 bound");
    assert_eq!(f1.result.status, BindStatus::Opaque);
    assert_eq!(f1.result.failure, Some(BindFailure::DataTableUnsupported));
    assert!(
        f1.result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_DATA_TABLE_OPAQUE)
    );

    let g2 = bound
        .formula(
            &fixture.sheet("Sheet1"),
            CellAddr::parse_a1("G2").expect("G2"),
        )
        .expect("G2 bound");
    assert_eq!(g2.result.status, BindStatus::Opaque);
    assert_eq!(
        g2.result.failure,
        Some(BindFailure::SharedFormulaMasterMissing {
            shared_index: Some(99)
        })
    );
    assert!(
        g2.result
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SHARED_MASTER_MISSING)
    );

    let sheet2 = bound
        .formula(
            &fixture.sheet("Sheet2"),
            CellAddr::parse_a1("A1").expect("A1"),
        )
        .expect("Sheet2 A1 bound");
    assert!(sheet2.result.diagnostics.is_empty());
    assert!(bound.diagnostics.windows(2).all(|pair| pair[0] <= pair[1]));
    assert_eq!(bound.bound_formulas().count(), 7);
}

#[test]
fn shared_formula_member_helper_expands_and_handles_failures() {
    let fixture = Fixture::new(&["Sheet1"]);
    let options = BindOptions::default();
    let master = CellAddr::parse_a1("A1").expect("A1");
    let member = CellAddr::parse_a1("B2").expect("B2");
    let expanded = bind_shared_formula_member(
        &fixture.workbook,
        &fixture.sheet("Sheet1"),
        member,
        master,
        "=A1+$B$2",
        &options,
    );
    assert_eq!(expanded.status, BindStatus::Bound);
    assert_eq!(expanded.raw_formula, "B2+$B$2");
    let bound = bound_formula(&expanded);
    assert_eq!(bound.anchor, Some(member));
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs[0].bounds.to_string(), "B2");
    assert_eq!(refs[1].bounds.to_string(), "$B$2");

    let empty = bind_shared_formula_member(
        &fixture.workbook,
        &fixture.sheet("Sheet1"),
        member,
        master,
        "",
        &options,
    );
    assert_eq!(empty.status, BindStatus::Opaque);
    assert!(matches!(
        empty.failure,
        Some(BindFailure::SharedFormulaMasterMissing { .. })
    ));
    assert!(
        empty
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SHARED_MASTER_MISSING)
    );

    let out_of_bounds = bind_shared_formula_member(
        &fixture.workbook,
        &fixture.sheet("Sheet1"),
        CellAddr::parse_a1("A1").expect("A1"),
        CellAddr::parse_a1("B2").expect("B2"),
        "=A1",
        &options,
    );
    assert_eq!(out_of_bounds.status, BindStatus::Opaque);
    assert!(matches!(
        out_of_bounds.failure,
        Some(BindFailure::SharedFormulaTranslation { .. })
    ));
    assert!(
        out_of_bounds
            .diagnostics
            .iter()
            .any(|d| d.code == DIAG_SHARED_TRANSLATION)
    );
}

#[test]
fn bind_document_matches_bind_workbook() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.set_formula("Sheet1", "A1", "=1+2", FormulaKind::Normal);
    let package = Package::from_parts(
        vec![PackagePart::new(
            PartName::new("xl/workbook.xml").expect("part name"),
            b"<workbook/>".to_vec(),
        )],
        Some(b"original".to_vec()),
    )
    .expect("package");
    let document = WorkbookDocument::new(package, fixture.workbook.clone(), Limits::default())
        .expect("document");
    let via_document = bind_document(&document, &BindOptions::default());
    let via_workbook = bind_workbook(&fixture.workbook, &BindOptions::default());
    assert_eq!(via_document, via_workbook);
    assert_eq!(via_document.len(), 1);
}

#[test]
fn dependency_extraction_dedupes_orders_excludes_locals_and_honors_modes() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    fixture.add_name("NamedInput", DefinedNameScope::Workbook, "=Sheet1!$D$1");
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:B3",
        vec![column(1, "Amount"), column(2, "Qty")],
        true,
        false,
    );
    fixture.add_external(1, "Book.xlsx", &["Data"]);
    let options = BindOptions::new().with_extra_function("MYUDF");
    let result = fixture.bind_with(
        "Sheet1",
        "=LET(x,A1,x+$A$1)+A1+SUM(B1:B3)+B1:B3+Sheet2!A1+Sheet1:Sheet2!A2+SUM(1:2)+SUM(A:C)+NamedInput+Sales[Amount]+[Book.xlsx]Data!A1+INDIRECT(\"A1\")+OFFSET(A1,1,1)+NOW()+WEBSERVICE(\"x\")+MYUDF(1)",
        &options,
    );
    let bound = bound_formula(&result);
    let all = extract_dependencies(&bound);
    assert!(
        all.diagnostics.is_empty(),
        "diagnostics: {:?}",
        all.diagnostics
    );
    assert!(all.dependencies.windows(2).all(|pair| pair[0] <= pair[1]));
    let deduped = {
        let mut copy = all.dependencies.clone();
        copy.dedup();
        copy
    };
    assert_eq!(deduped, all.dependencies);

    let a1_count = all
        .dependencies
        .iter()
        .filter(|d| matches!(d, Dependency::Cell { sheet_name, address, .. } if sheet_name == "Sheet1" && *address == CellAddr::parse_a1("A1").expect("A1")))
        .count();
    assert_eq!(
        a1_count, 1,
        "A1, $A$1, and OFFSET base dedupe to one cell dependency"
    );
    assert!(
        all.dependencies.iter().any(
            |d| matches!(d, Dependency::Range { bounds, .. } if bounds.to_string() == "B1:B3")
        )
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::ThreeD { bounds, .. } if bounds.to_string() == "A2"))
    );
    assert!(all.dependencies.iter().any(|d| matches!(
        d,
        Dependency::WholeRows {
            first_row: 1,
            last_row: 2,
            ..
        }
    )));
    assert!(all.dependencies.iter().any(|d| matches!(
        d,
        Dependency::WholeColumns {
            first_col: 1,
            last_col: 3,
            ..
        }
    )));
    assert!(all.dependencies.iter().any(|d| matches!(d, Dependency::Structured { table_name, bounds, .. } if table_name == "Sales" && bounds.to_string() == "A2:A3")));
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Name { name, .. } if name == "NamedInput"))
    );
    assert!(all.dependencies.iter().any(|d| matches!(d, Dependency::Cell { address, .. } if *address == CellAddr::parse_a1("D1").expect("D1"))));
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::External { name: None, .. }))
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Dynamic { function, .. } if function == "INDIRECT"))
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Dynamic { function, .. } if function == "OFFSET"))
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Volatile { function } if function == "NOW"))
    );
    assert!(
        all.dependencies
            .iter()
            .any(|d| matches!(d, Dependency::Capability { function } if function == "WEBSERVICE"))
    );
    assert!(all.dependencies.iter().any(|d| matches!(d, Dependency::Host { function, origin: FunctionOrigin::Custom } if function == "MYUDF")));

    let functions = all.function_names();
    assert!(functions.contains(&"INDIRECT".to_owned()));
    assert!(functions.contains(&"OFFSET".to_owned()));
    assert!(functions.contains(&"NOW".to_owned()));
    assert!(functions.contains(&"WEBSERVICE".to_owned()));
    assert!(functions.contains(&"MYUDF".to_owned()));
    assert!(all.has_dynamic_markers());

    let static_only = extract_dependencies_with_mode(&bound, DependencyMode::StaticOnly);
    assert!(static_only.dependencies.iter().all(Dependency::is_static));
    assert!(!static_only.dependencies.iter().any(|d| matches!(
        d,
        Dependency::Dynamic { .. }
            | Dependency::Volatile { .. }
            | Dependency::Capability { .. }
            | Dependency::Host { .. }
    )));
    assert!(static_only.dependencies.iter().any(|d| matches!(d, Dependency::Cell { address, .. } if *address == CellAddr::parse_a1("A1").expect("A1"))));
    assert!(
        all.dependencies
            .iter()
            .all(|d| !matches!(d, Dependency::Cell { address, .. } if address.to_a1() == "X"))
    );

    let result_deps = extract_result_dependencies(&result, DependencyMode::All);
    assert_eq!(result_deps, all);
}

#[test]
fn dependency_extraction_reports_unresolved_targets() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=Missing!A1+NoName+NoTable[Col]+FOO(1)");
    let bound = bound_formula(&result);
    let deps = extract_dependencies(&bound);
    assert!(deps.dependencies.iter().all(|d| !matches!(
        d,
        Dependency::Cell { .. } | Dependency::Name { .. } | Dependency::Structured { .. }
    )));
    let unresolved = deps
        .diagnostics
        .iter()
        .filter(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
        .count();
    assert!(unresolved >= 4, "diagnostics: {:?}", deps.diagnostics);
    assert!(deps.diagnostics.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn dependency_extraction_is_independent_of_name_and_table_insertion_order() {
    fn build(reverse: bool) -> (Fixture, teburu_calc::BindResult) {
        let mut fixture = Fixture::new(&["Sheet1"]);
        let names = [
            ("Alpha", "=Sheet1!$A$1"),
            ("Beta", "=Sheet1!$A$2"),
            ("Gamma", "=Sheet1!$A$3"),
        ];
        if reverse {
            for (name, refers) in names.iter().rev() {
                fixture.add_name(name, DefinedNameScope::Workbook, refers);
            }
        } else {
            for (name, refers) in names {
                fixture.add_name(name, DefinedNameScope::Workbook, refers);
            }
        }
        let result = fixture.bind("Sheet1", "=Alpha+Beta+Gamma+Alpha");
        (fixture, result)
    }
    let (fixture_a, result_a) = build(false);
    let (_fixture_b, result_b) = build(true);
    let deps_a = extract_dependencies(&bound_formula(&result_a));
    let deps_b = extract_dependencies(&bound_formula(&result_b));
    assert_eq!(deps_a, deps_b);
    assert_eq!(deps_a.dependencies.len(), 6);
    let _ = fixture_a;
}

#[test]
fn deterministic_repeated_binds_and_diagnostics_sorting() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_table(
        1,
        "Sales",
        "Sheet1",
        "A1:B3",
        vec![column(1, "Amount"), column(2, "Qty")],
        true,
        false,
    );
    let options = BindOptions::new().with_anchor(CellAddr::parse_a1("B2").expect("B2"));
    let raw = "=Missing!A1+NoName+FOO(1)+Sales[Amount]+[@Qty]";
    let first = fixture.bind_with("Sheet1", raw, &options);
    let second = fixture.bind_with("Sheet1", raw, &options);
    assert_eq!(first, second);
    assert!(first.diagnostics.windows(2).all(|pair| pair[0] <= pair[1]));
    let deps_first = extract_dependencies(&bound_formula(&first));
    let deps_second = extract_dependencies(&bound_formula(&second));
    assert_eq!(deps_first, deps_second);

    let bound = bind_workbook(&fixture.workbook, &options);
    let bound_again = bind_workbook(&fixture.workbook, &options);
    assert_eq!(bound, bound_again);
}

#[test]
fn function_classification_helpers_are_case_and_prefix_insensitive() {
    assert!(is_volatile_function("NOW"));
    assert!(is_volatile_function("_xlfn.RANDARRAY"));
    assert!(is_volatile_function("offset"));
    assert!(!is_volatile_function("SUM"));
    assert!(is_capability_function("WEBSERVICE"));
    assert!(is_capability_function("CUBEVALUE"));
    assert!(is_capability_function("_xlfn.STOCKHISTORY"));
    assert!(!is_capability_function("SUM"));
    assert!(is_dynamic_function("INDIRECT"));
    assert!(is_dynamic_function("_xlfn.OFFSET"));
    assert!(!is_dynamic_function("INDEX"));
    assert!(is_known_builtin_function("sum"));
    assert!(is_known_builtin_function("_xlfn.XLOOKUP"));
    assert!(is_known_builtin_function("STDEVP"));
    assert!(!is_known_builtin_function("NO_SUCH_FUNCTION"));
    assert_eq!(canonical_function_name("_xlfn._xlws.filter"), "FILTER");
    assert_eq!(FunctionOrigin::Vba.as_str(), "vba");
}

#[test]
fn translation_offsets_relative_refs_and_preserves_absolute_flags() {
    let result = translate_formula("=A1+$B$2", 1, 1);
    assert_eq!(result.status, TranslateStatus::Translated);
    let translated = result.translated.expect("translated");
    assert_eq!(translated.canonical, "B2+$B$2");
    assert_eq!(translated.with_equals, "=B2+$B$2");

    let negative = translate_formula("=C3-$A$1", -1, -1);
    let translated = negative.translated.expect("translated");
    assert_eq!(translated.canonical, "B2-$A$1");

    let mixed = translate_formula("=$A1+A$1", 2, 3);
    assert_eq!(mixed.translated.expect("translated").canonical, "$A3+D$1");

    let absolute_large = translate_formula("=$A$1", i64::MIN, i64::MIN);
    assert_eq!(
        absolute_large.translated.expect("translated").canonical,
        "$A$1"
    );
}

#[test]
fn translation_shifts_ranges_whole_columns_rows_3d_external_and_leaves_names() {
    let cases = [
        ("=SUM(A1:B2)", 2, 2, "SUM(C3:D4)"),
        ("=SUM(A:C)", 0, 2, "SUM(C:E)"),
        ("=SUM($A:C)", 0, 2, "SUM($A:E)"),
        ("=SUM(1:2)", 2, 0, "SUM(3:4)"),
        ("=SUM($1:2)", 2, 0, "SUM($1:4)"),
        ("=SUM(Sheet2!A1:B2)", 1, 1, "SUM(Sheet2!B2:C3)"),
        ("=SUM(Sheet1:Sheet3!A1)", 1, 1, "SUM(Sheet1:Sheet3!B2)"),
        (
            "=SUM([Book.xlsx]Sheet1!A1)",
            1,
            1,
            "SUM([Book.xlsx]Sheet1!B2)",
        ),
        ("=Sheet2!NamedRange", 3, 3, "Sheet2!NamedRange"),
        (
            "=NamedRange+Table1[Col]+Sales[@Amount]",
            3,
            3,
            "NamedRange+Table1[Col]+Sales[@Amount]",
        ),
    ];
    for (raw, row_delta, col_delta, expected) in cases {
        let result = translate_formula(raw, row_delta, col_delta);
        assert_eq!(result.status, TranslateStatus::Translated, "raw {raw}");
        let translated = result.translated.expect("translated");
        assert_eq!(translated.canonical, expected, "raw {raw}");
    }
}

#[test]
fn translation_reports_out_of_bounds_parse_and_overflow_failures() {
    let row_oob = translate_formula("=A1", -1, 0);
    assert_eq!(row_oob.status, TranslateStatus::Failed);
    assert!(row_oob.translated.is_none());
    assert_eq!(row_oob.diagnostics.len(), 1);
    assert_eq!(row_oob.diagnostics[0].code, DIAG_TRANSLATE_ERROR);
    assert!(
        row_oob.diagnostics[0]
            .notes
            .iter()
            .any(|n| n == "translation.row_out_of_bounds")
    );

    let col_oob = translate_formula("=XFD1", 0, 1);
    assert_eq!(col_oob.status, TranslateStatus::Failed);
    assert!(
        col_oob.diagnostics[0]
            .notes
            .iter()
            .any(|n| n == "translation.column_out_of_bounds")
    );

    let overflow = translate_formula("=A1", i64::MAX, 0);
    assert_eq!(overflow.status, TranslateStatus::Failed);
    assert!(
        overflow.diagnostics[0]
            .notes
            .iter()
            .any(|n| n == "translation.delta_overflow")
    );

    let parse_failure = translate_formula("=SUM(", 1, 1);
    assert_eq!(parse_failure.status, TranslateStatus::Failed);
    assert_eq!(parse_failure.diagnostics[0].code, DIAG_FORMULA_PARSE);

    let range_oob = translate_formula("=SUM(A1:B2)", -1, 0);
    assert_eq!(range_oob.status, TranslateStatus::Failed);
    assert_eq!(range_oob.diagnostics[0].code, DIAG_TRANSLATE_ERROR);

    let whole_col_oob = translate_formula("=SUM(A:B)", 0, -1);
    assert_eq!(whole_col_oob.status, TranslateStatus::Failed);
}

#[test]
fn shared_formula_expansion_helper_applies_member_offset() {
    let master = CellAddr::parse_a1("A1").expect("A1");
    let member = CellAddr::parse_a1("B2").expect("B2");
    let expanded = expand_shared_formula("=A1+$B$2", master, member);
    assert_eq!(expanded.status, TranslateStatus::Translated);
    assert_eq!(
        expanded.translated.expect("translated").canonical,
        "B2+$B$2"
    );

    let far_member = CellAddr::parse_a1("C3").expect("C3");
    let far = expand_shared_formula("=A1+$B$2", master, far_member);
    assert_eq!(far.translated.expect("translated").canonical, "C3+$B$2");

    let failure = expand_shared_formula("=A1", CellAddr::parse_a1("B2").expect("B2"), master);
    assert_eq!(failure.status, TranslateStatus::Failed);
    assert_eq!(failure.diagnostics[0].code, DIAG_TRANSLATE_ERROR);

    let limits = teburu_formula::Limits {
        max_nesting_depth: 2,
        ..teburu_formula::Limits::default()
    };
    let limited = translate_formula_with_limits("=A1", 1, 1, &limits);
    assert_eq!(limited.status, TranslateStatus::Translated);
}

#[test]
fn bound_formula_translation_shifts_reference_geometry() {
    let fixture = Fixture::new(&["Sheet1"]);
    let result = fixture.bind("Sheet1", "=A1+$B$2+SUM(C1:D2)");
    let bound = bound_formula(&result);
    let translated = translate_bound_formula(&bound, 1, 1);
    assert_eq!(translated.status, TranslateStatus::Translated);
    let shifted = translated.translated.expect("translated");
    assert_eq!(shifted.raw, "=A1+$B$2+SUM(C1:D2)");
    let mut refs = Vec::new();
    collect_refs(&shifted.root, &mut refs);
    assert_eq!(refs[0].bounds.to_string(), "B2");
    assert_eq!(refs[1].bounds.to_string(), "$B$2");
    assert_eq!(refs[2].bounds.to_string(), "D2:E3");

    let spilled = bound_formula(&fixture.bind("Sheet1", "=A1#"));
    let shifted_spill = translate_bound_formula(&spilled, 2, 3);
    let shifted_spill_bound = shifted_spill.translated.expect("translated spill");
    match &shifted_spill_bound.root.kind {
        BoundExprKind::Spill { anchor, valid, .. } => {
            assert!(valid);
            assert_eq!(anchor, &Some(CellAddr::parse_a1("D3").expect("D3")));
        }
        other => panic!("expected spill, found {other:?}"),
    }

    let out_of_bounds =
        translate_bound_formula(&bound_formula(&fixture.bind("Sheet1", "=A1")), -1, 0);
    assert_eq!(out_of_bounds.status, TranslateStatus::Failed);
    assert_eq!(out_of_bounds.diagnostics[0].code, DIAG_TRANSLATE_ERROR);
}

#[test]
fn translate_ast_preserves_spans_and_reports_typed_errors() {
    let parsed = parse_formula("=A1+$B$2").expect("parsed");
    let translated = translate_ast(parsed.expr(), 2, 3).expect("translated");
    assert_eq!(translated.to_string(), "D3+$B$2");
    assert_eq!(translated.span, parsed.expr().span);

    let error = translate_ast(parsed.expr(), -1, 0).expect_err("out of bounds");
    assert!(
        matches!(error.kind, TranslationErrorKind::RowOutOfBounds { .. })
            || matches!(error.kind, TranslationErrorKind::ColumnOutOfBounds { .. })
    );
    assert!(!error.to_string().is_empty());
}

fn synthetic_ast(state: &mut u64, depth: usize) -> Expr {
    fn next(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        *state >> 16
    }
    let span = Span::new(0, 1);
    let base = match next(state) % 11 {
        0 => ExprKind::Number(1.5),
        1 => ExprKind::Text("x".to_owned()),
        2 => ExprKind::Boolean(true),
        3 => ExprKind::Error(ErrorLiteral::Div0),
        4 => ExprKind::CellRef(AstCellRef {
            qualifier: if next(state).is_multiple_of(3) {
                Some(ReferenceQualifier {
                    workbook: None,
                    sheets: SheetRange::Single("Sheet1".to_owned()),
                })
            } else {
                None
            },
            col: u32::try_from(next(state) % 16_388).unwrap_or(1),
            row: u32::try_from(next(state) % 1_048_580).unwrap_or(1),
            col_abs: next(state).is_multiple_of(2),
            row_abs: next(state).is_multiple_of(2),
        }),
        5 => ExprKind::ColumnRef(AstColumnRef {
            qualifier: None,
            col: u32::try_from(next(state) % 16_387).unwrap_or(1),
            abs: next(state).is_multiple_of(2),
        }),
        6 => ExprKind::RowRef(AstRowRef {
            qualifier: None,
            row: u32::try_from(next(state) % 1_048_579).unwrap_or(1),
            abs: next(state).is_multiple_of(2),
        }),
        7 => ExprKind::Name(AstName {
            qualifier: None,
            text: format!("Name{}", next(state) % 5),
        }),
        8 => ExprKind::Missing,
        9 => ExprKind::StructuredRef(
            parse_structured_reference("[@Col]").expect("valid structured ref"),
        ),
        _ => ExprKind::Number(0.0),
    };
    if depth == 0 {
        return Expr::new(base, span);
    }
    match next(state) % 8 {
        0 => Expr::new(
            ExprKind::Unary {
                op: if next(state).is_multiple_of(2) {
                    UnaryOp::Plus
                } else {
                    UnaryOp::Minus
                },
                operand: Box::new(synthetic_ast(state, depth - 1)),
            },
            span,
        ),
        1 => Expr::new(
            ExprKind::Binary {
                op: if next(state).is_multiple_of(2) {
                    BinaryOp::Range
                } else {
                    BinaryOp::Add
                },
                left: Box::new(synthetic_ast(state, depth - 1)),
                right: Box::new(synthetic_ast(state, depth - 1)),
            },
            span,
        ),
        2 => Expr::new(
            ExprKind::Call {
                callee: Box::new(Expr::new(
                    ExprKind::Name(AstName {
                        qualifier: None,
                        text: if next(state).is_multiple_of(2) {
                            "SUM".to_owned()
                        } else {
                            format!("UNKNOWN{}", next(state) % 3)
                        },
                    }),
                    span,
                )),
                args: vec![synthetic_ast(state, depth - 1)],
            },
            span,
        ),
        3 => Expr::new(
            ExprKind::Array(teburu_formula::ArrayConstant {
                rows: vec![vec![synthetic_ast(state, depth - 1)]],
            }),
            span,
        ),
        4 => Expr::new(
            ExprKind::Spill(Box::new(synthetic_ast(state, depth - 1))),
            span,
        ),
        5 => Expr::new(
            ExprKind::ImplicitIntersection(Box::new(synthetic_ast(state, depth - 1))),
            span,
        ),
        _ => Expr::new(base, span),
    }
}

#[test]
fn pseudo_fuzz_binder_and_translator_never_panic() {
    let mut fixture = Fixture::new(&["Sheet1", "Sheet2", "Sheet3"]);
    fixture.add_name(
        "NamedRange",
        DefinedNameScope::Workbook,
        "=Sheet1!$A$1:$A$3",
    );
    fixture.add_table(
        1,
        "Table1",
        "Sheet1",
        "A1:B3",
        vec![column(1, "Col"), column(2, "Other")],
        true,
        false,
    );
    let fragments = [
        "A1",
        "$B$2",
        "Sheet1!A1",
        "Sheet2:Sheet3!B2",
        "SUM(",
        "IF(",
        "LET(",
        "LAMBDA(",
        ")",
        "+",
        ",",
        "[",
        "]",
        "[@Col]",
        "Table1[Col]",
        "#",
        "@",
        "\"x\"",
        "{}",
        "1",
        ":",
        "!",
        "NoName",
        "_xlfn.XLOOKUP",
        "R1C1",
        "-",
        "^",
        "%",
        "&",
        "<=",
        "{1,2}",
        "Missing",
        "Sales",
        "!",
        "'Sheet 2'!",
    ];
    let mut state: u64 = 0x1234_5678_9abc_def0;
    for case in 0..160u64 {
        let mut raw = String::from("=");
        let token_count = (case % 7 + 1) as usize;
        for _ in 0..token_count {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let index = usize::try_from((state >> 16) % fragments.len() as u64).unwrap_or(0);
            raw.push_str(fragments.get(index).copied().unwrap_or(""));
        }
        let options = BindOptions::new()
            .with_anchor(CellAddr::parse_a1("B2").expect("B2"))
            .with_extra_function("EXTRAFN");
        let _ = fixture.bind_with("Sheet1", &raw, &options);
        let _ = translate_formula(
            &raw,
            i64::try_from(case % 7).unwrap_or(0) - 3,
            i64::try_from(case % 5).unwrap_or(0) - 2,
        );

        let mut ast_state = state;
        let ast = synthetic_ast(&mut ast_state, 3);
        let sheet_id = fixture.sheet("Sheet1");
        let _ = bind_formula_ast(&fixture.workbook, &sheet_id, "=synthetic", &ast, &options);
        let _ = translate_ast(&ast, -2, 2);
        let _ = translate_ast(&ast, 3, -1);
    }
}

#[test]
fn unknown_name_and_qualified_missing_sheet_diagnostics_have_spans() {
    let fixture = Fixture::new(&["Sheet1"]);
    let unknown = fixture.bind_at("Sheet1", "=NoSuchName", "C4");
    assert!(diagnostic_codes(&unknown).contains(&DIAG_NAME_UNKNOWN));
    let diagnostic = unknown
        .diagnostics
        .iter()
        .find(|d| d.code == DIAG_NAME_UNKNOWN)
        .expect("unknown name diagnostic");
    match &diagnostic.primary {
        teburu_core::diagnostic::DiagnosticLocation::FormulaSpan {
            sheet,
            cell,
            start,
            end,
        } => {
            assert_eq!(sheet.as_deref(), Some("Sheet1"));
            assert_eq!(*cell, Some(CellAddr::parse_a1("C4").expect("C4")));
            assert!(*start < *end);
        }
        other => panic!("expected formula span, found {other:?}"),
    }

    let missing = fixture.bind("Sheet1", "=NoSheet!A1");
    assert!(diagnostic_codes(&missing).contains(&DIAG_REF_UNRESOLVED));

    let out_of_grid = fixture.bind("Sheet1", "=XFE1");
    assert!(diagnostic_codes(&out_of_grid).contains(&DIAG_NAME_UNKNOWN));
}

#[test]
fn defined_name_unresolved_target_diagnoses_when_referenced() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("BrokenTarget", DefinedNameScope::Workbook, "=NoSheet!A1");
    let result = fixture.bind("Sheet1", "=BrokenTarget");
    assert!(diagnostic_codes(&result).contains(&DIAG_NAME_TARGET_UNRESOLVED));
    let bound = bound_formula(&result);
    let deps = extract_dependencies(&bound);
    assert!(
        deps.diagnostics
            .iter()
            .any(|d| d.code == DIAG_DEPENDENCY_UNRESOLVED)
    );
}

#[test]
fn spill_through_defined_single_cell_name_is_valid() {
    let mut fixture = Fixture::new(&["Sheet1"]);
    fixture.add_name("AnchorCell", DefinedNameScope::Workbook, "=Sheet1!$A$1");
    let result = fixture.bind("Sheet1", "=AnchorCell#");
    assert!(
        result.diagnostics.is_empty(),
        "diagnostics: {:?}",
        result.diagnostics
    );
    let bound = bound_formula(&result);
    match &bound.root.kind {
        BoundExprKind::Spill { anchor, valid, .. } => {
            assert!(valid);
            assert_eq!(anchor, &Some(CellAddr::parse_a1("A1").expect("A1")));
        }
        other => panic!("expected spill, found {other:?}"),
    }
}

#[test]
fn range_reference_forms_cover_single_and_qualified_3d_whole_columns() {
    let fixture = Fixture::new(&["Sheet1", "Sheet2"]);
    let result = fixture.bind("Sheet1", "=SUM(Sheet1:Sheet2!A:C)");
    assert!(result.diagnostics.is_empty());
    let bound = bound_formula(&result);
    let mut refs = Vec::new();
    collect_refs(&bound.root, &mut refs);
    assert_eq!(refs[0].form, ReferenceForm::ThreeD);
    assert!(matches!(refs[0].bounds, RangeRef::WholeColumns { .. }));
    let deps = extract_dependencies(&bound);
    assert!(matches!(
        deps.dependencies.first(),
        Some(Dependency::ThreeD { bounds, .. }) if matches!(bounds, RangeRef::WholeColumns { .. })
    ));
}
