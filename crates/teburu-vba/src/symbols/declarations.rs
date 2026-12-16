//! Collect module declarations and diagnose duplicate symbols.

use super::{
    BTreeMap, BTreeSet, ConstSymbol, EnumMemberSymbol, EventDeclarationSymbol,
    EventProcedureSymbol, ModuleDecl, ModuleKind, ModuleSummary, ParsedModule, ProcedureKind,
    ProcedureSymbol, Span, SymbolDiagnostic, SymbolIndex, SymbolSeverity, TypeSymbol, UdfCandidate,
    VariableSymbol, Visibility, is_event_procedure_name, split_event_name, summarize_parameters,
};

impl SymbolIndex {
    pub(super) fn collect_symbols(&mut self, modules: &[ParsedModule]) {
        for parsed in modules {
            let module_name = parsed.name.clone();
            let mut summary = ModuleSummary {
                name: parsed.name.clone(),
                kind: parsed.kind,
                options: parsed.module.options,
                procedure_count: 0,
                variables: Vec::new(),
                constants: Vec::new(),
                types: Vec::new(),
                enums: Vec::new(),
                implements: Vec::new(),
                with_events: Vec::new(),
            };
            for decl in &parsed.module.declarations {
                match decl {
                    ModuleDecl::Variable(var) => {
                        let visibility = var.visibility.unwrap_or(Visibility::Private);
                        for spec in &var.decls {
                            summary.variables.push(spec.name.clone());
                            if var.is_with_events {
                                summary.with_events.push(spec.name.clone());
                            }
                            self.variables.push(VariableSymbol {
                                module: module_name.clone(),
                                name: spec.name.clone(),
                                visibility,
                                is_with_events: var.is_with_events,
                                is_array: spec.is_array,
                                type_name: spec.type_name.as_ref().map(|ty| ty.name.clone()),
                            });
                        }
                    }
                    ModuleDecl::Const(decl) => {
                        let visibility = decl.visibility.unwrap_or(Visibility::Private);
                        for spec in &decl.decls {
                            summary.constants.push(spec.name.clone());
                            self.constants.push(ConstSymbol {
                                module: module_name.clone(),
                                name: spec.name.clone(),
                                visibility,
                            });
                        }
                    }
                    ModuleDecl::Type(decl) => {
                        let visibility = decl.visibility.unwrap_or(Visibility::Private);
                        summary.types.push(decl.name.clone());
                        self.udts.push(TypeSymbol {
                            module: module_name.clone(),
                            name: decl.name.clone(),
                            visibility,
                        });
                    }
                    ModuleDecl::Enum(decl) => {
                        let visibility = decl.visibility.unwrap_or(Visibility::Private);
                        summary.enums.push(decl.name.clone());
                        self.enums.push(TypeSymbol {
                            module: module_name.clone(),
                            name: decl.name.clone(),
                            visibility,
                        });
                        for member in &decl.members {
                            self.enum_members.push(EnumMemberSymbol {
                                module: module_name.clone(),
                                enum_name: decl.name.clone(),
                                name: member.name.clone(),
                                span: member.span,
                            });
                        }
                    }
                    ModuleDecl::Procedure(proc) => {
                        summary.procedure_count += 1;
                        let parameters = summarize_parameters(&proc.params);
                        let is_event_procedure = is_event_procedure_name(parsed.kind, &proc.name);
                        let standard_like = matches!(
                            parsed.kind,
                            ModuleKind::Standard | ModuleKind::Document | ModuleKind::Form
                        );
                        let is_udf_candidate = parsed.kind == ModuleKind::Standard
                            && proc.kind == ProcedureKind::Function
                            && proc.visibility == Visibility::Public;
                        let is_macro_candidate = standard_like
                            && matches!(proc.kind, ProcedureKind::Sub | ProcedureKind::Function)
                            && proc.visibility == Visibility::Public;
                        self.procedures.push(ProcedureSymbol {
                            module: module_name.clone(),
                            module_kind: parsed.kind,
                            name: proc.name.clone(),
                            kind: proc.kind,
                            visibility: proc.visibility,
                            is_default: proc.is_default,
                            is_static: proc.is_static,
                            parameters,
                            return_type: proc.return_type.as_ref().map(|ty| ty.name.clone()),
                            span: proc.span,
                            is_event_procedure,
                            is_udf_candidate,
                            is_macro_candidate,
                        });
                        if is_udf_candidate || is_macro_candidate {
                            let candidate = UdfCandidate {
                                module: module_name.clone(),
                                name: proc.name.clone(),
                                kind: proc.kind,
                                visibility: proc.visibility,
                                span: proc.span,
                            };
                            if is_udf_candidate {
                                self.udfs.push(candidate.clone());
                            }
                            if is_macro_candidate {
                                self.macros.push(candidate);
                            }
                        }
                        if is_event_procedure {
                            let (object_name, event_name) = split_event_name(&proc.name);
                            self.event_procedures.push(EventProcedureSymbol {
                                module: module_name.clone(),
                                module_kind: parsed.kind,
                                name: proc.name.clone(),
                                object_name,
                                event_name,
                                parameters: summarize_parameters(&proc.params),
                                span: proc.span,
                            });
                        }
                    }
                    ModuleDecl::Event(event) => {
                        summary.procedure_count += 1;
                        self.event_declarations.push(EventDeclarationSymbol {
                            module: module_name.clone(),
                            name: event.name.clone(),
                            visibility: event.visibility,
                            parameters: summarize_parameters(&event.params),
                            span: event.span,
                        });
                    }
                    ModuleDecl::Declare(decl) => {
                        self.diagnostics.push(SymbolDiagnostic::new(
                            "vba.sandbox.declare_blocked",
                            SymbolSeverity::Error,
                            format!(
                                "external Declare '{}' (Lib \"{}\") is blocked in the sandbox",
                                decl.name, decl.lib
                            ),
                            &module_name,
                            None,
                            Some(decl.span),
                        ));
                    }
                    ModuleDecl::Implements { name, .. } => {
                        summary.implements.push(name.clone());
                    }
                }
            }
            self.modules.push(summary);
        }
    }

    pub(super) fn check_duplicates(&mut self, modules: &[ParsedModule]) {
        for (parsed, summary) in modules.iter().zip(&self.modules) {
            let module_name = &parsed.name;
            let mut proc_names: BTreeMap<String, Vec<ProcedureKind>> = BTreeMap::new();
            let mut all_top_level: BTreeMap<String, (String, Span)> = BTreeMap::new();
            let mut report = Vec::new();
            for decl in &parsed.module.declarations {
                match decl {
                    ModuleDecl::Procedure(proc) => {
                        let key = proc.name.to_ascii_lowercase();
                        let kinds = proc_names.entry(key.clone()).or_default();
                        let is_property = |kind: ProcedureKind| {
                            matches!(
                                kind,
                                ProcedureKind::PropertyGet
                                    | ProcedureKind::PropertyLet
                                    | ProcedureKind::PropertySet
                            )
                        };
                        let property_kind = is_property(proc.kind);
                        let conflict = if property_kind {
                            kinds
                                .iter()
                                .any(|kind| *kind == proc.kind || !is_property(*kind))
                        } else {
                            !kinds.is_empty()
                        };
                        if conflict {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_procedure",
                                SymbolSeverity::Error,
                                format!(
                                    "duplicate procedure '{}' in module '{module_name}'",
                                    proc.name
                                ),
                                module_name,
                                Some(&proc.name),
                                Some(proc.span),
                            ));
                        }
                        kinds.push(proc.kind);
                        if let Some((previous, _)) = all_top_level.get(&key) {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_name",
                                SymbolSeverity::Error,
                                format!(
                                    "procedure '{}' conflicts with {previous} '{}'",
                                    proc.name, proc.name
                                ),
                                module_name,
                                Some(&proc.name),
                                Some(proc.span),
                            ));
                        } else {
                            all_top_level.insert(key, ("procedure".to_string(), proc.span));
                        }
                    }
                    ModuleDecl::Variable(var) => {
                        for spec in &var.decls {
                            let key = spec.name.to_ascii_lowercase();
                            if let Some((previous, _)) = all_top_level.get(&key) {
                                report.push(SymbolDiagnostic::new(
                                    "vba.semantic.duplicate_variable",
                                    SymbolSeverity::Error,
                                    format!(
                                        "variable '{}' conflicts with {previous} of the same name",
                                        spec.name
                                    ),
                                    module_name,
                                    None,
                                    Some(spec.span),
                                ));
                            } else {
                                all_top_level.insert(key, ("variable".to_string(), spec.span));
                            }
                        }
                    }
                    ModuleDecl::Const(decl) => {
                        for spec in &decl.decls {
                            let key = spec.name.to_ascii_lowercase();
                            if let Some((previous, _)) = all_top_level.get(&key) {
                                report.push(SymbolDiagnostic::new(
                                    "vba.semantic.duplicate_variable",
                                    SymbolSeverity::Error,
                                    format!(
                                        "constant '{}' conflicts with {previous} of the same name",
                                        spec.name
                                    ),
                                    module_name,
                                    None,
                                    Some(spec.span),
                                ));
                            } else {
                                all_top_level.insert(key, ("constant".to_string(), spec.span));
                            }
                        }
                    }
                    ModuleDecl::Type(decl) => {
                        let key = decl.name.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            all_top_level.entry(key)
                        {
                            e.insert(("type".to_string(), decl.span));
                        } else {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_type",
                                SymbolSeverity::Error,
                                format!("duplicate type name '{}'", decl.name),
                                module_name,
                                None,
                                Some(decl.span),
                            ));
                        }
                    }
                    ModuleDecl::Enum(decl) => {
                        let key = decl.name.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            all_top_level.entry(key)
                        {
                            e.insert(("enum".to_string(), decl.span));
                        } else {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_type",
                                SymbolSeverity::Error,
                                format!("duplicate enum name '{}'", decl.name),
                                module_name,
                                None,
                                Some(decl.span),
                            ));
                        }
                        let mut members = BTreeSet::new();
                        for member in &decl.members {
                            if !members.insert(member.name.to_ascii_lowercase()) {
                                report.push(SymbolDiagnostic::new(
                                    "vba.semantic.duplicate_enum_member",
                                    SymbolSeverity::Error,
                                    format!(
                                        "duplicate enum member '{}' in '{}'",
                                        member.name, decl.name
                                    ),
                                    module_name,
                                    None,
                                    Some(member.span),
                                ));
                            }
                        }
                    }
                    ModuleDecl::Event(event) => {
                        let key = event.name.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            all_top_level.entry(key)
                        {
                            e.insert(("event".to_string(), event.span));
                        } else {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_name",
                                SymbolSeverity::Error,
                                format!("duplicate event name '{}'", event.name),
                                module_name,
                                None,
                                Some(event.span),
                            ));
                        }
                    }
                    ModuleDecl::Declare(decl) => {
                        let key = decl.name.to_ascii_lowercase();
                        if let std::collections::btree_map::Entry::Vacant(e) =
                            all_top_level.entry(key)
                        {
                            e.insert(("declare".to_string(), decl.span));
                        } else {
                            report.push(SymbolDiagnostic::new(
                                "vba.semantic.duplicate_name",
                                SymbolSeverity::Error,
                                format!("duplicate declare name '{}'", decl.name),
                                module_name,
                                None,
                                Some(decl.span),
                            ));
                        }
                    }
                    ModuleDecl::Implements { .. } => {}
                }
            }
            let _ = summary;
            self.diagnostics.extend(report);
        }
    }
}
