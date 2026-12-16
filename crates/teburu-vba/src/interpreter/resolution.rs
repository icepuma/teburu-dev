use super::{
    BTreeMap, CompiledModule, CompiledProcedure, ConstSpec, MethodGroup, Rc, Span,
    SymbolDiagnostic, SymbolSeverity, TypeRef, UdtDef, VariableSpec, VbaType,
};

pub(super) fn pick_procedure(
    group: &MethodGroup,
    procedures: &[Rc<CompiledProcedure>],
) -> Option<usize> {
    if let Some(index) = group.function().or_else(|| group.sub()) {
        return Some(index);
    }
    if let Some(index) = group.getter() {
        return Some(index);
    }
    group
        .property_let_indices
        .first()
        .or_else(|| group.property_set_indices.first())
        .copied()
        .filter(|index| procedures.get(*index).is_some())
}

pub(super) fn compile_diag(
    code: &str,
    message: impl Into<String>,
    module: &str,
    procedure: Option<&str>,
    span: Option<Span>,
) -> SymbolDiagnostic {
    SymbolDiagnostic {
        code: code.to_string(),
        severity: SymbolSeverity::Error,
        message: message.into(),
        module: module.to_string(),
        procedure: procedure.map(str::to_string),
        span,
    }
}

pub(super) fn resolve_const_type(spec: &ConstSpec, _module: &CompiledModule) -> Option<VbaType> {
    if let Some(type_ref) = &spec.type_name {
        return Some(resolve_type_ref_simple(type_ref));
    }
    spec.suffix.and_then(VbaType::from_suffix)
}

pub(super) fn resolve_type_ref_simple(type_ref: &TypeRef) -> VbaType {
    if let Some(suffix) = type_ref.suffix
        && let Some(ty) = VbaType::from_suffix(suffix)
    {
        return ty;
    }
    VbaType::from_name(&type_ref.name, None).unwrap_or(VbaType::Variant)
}

pub(super) fn auto_new_class(spec: &VariableSpec) -> Option<String> {
    spec.type_name
        .as_ref()
        .filter(|ty| ty.is_new)
        .map(|ty| ty.name.clone())
}

pub(super) fn resolve_variable_type(
    spec: &VariableSpec,
    module_name: &str,
    module: &CompiledModule,
    udt_defs: &BTreeMap<String, Rc<UdtDef>>,
) -> VbaType {
    resolve_type_from_parts(
        spec.type_name.as_ref(),
        spec.suffix,
        &spec.name,
        module_name,
        module_name,
        module,
        udt_defs,
    )
    .unwrap_or(VbaType::Variant)
}

pub(super) fn resolve_type_from_parts(
    type_ref: Option<&TypeRef>,
    suffix: Option<char>,
    _field_name: &str,
    udt_name: &str,
    module_name: &str,
    module: &CompiledModule,
    udt_defs: &BTreeMap<String, Rc<UdtDef>>,
) -> Option<VbaType> {
    if let Some(type_ref) = type_ref {
        if let Some(suffix) = type_ref.suffix
            && let Some(ty) = VbaType::from_suffix(suffix)
        {
            return Some(ty);
        }
        let lower = type_ref.name.to_ascii_lowercase();
        if lower != udt_name.to_ascii_lowercase()
            && let Some(ty) = VbaType::from_name(&type_ref.name, None)
        {
            match ty {
                VbaType::UserDefined(name) => {
                    let lower = name.to_ascii_lowercase();
                    if module.udts.contains_key(&lower) || udt_defs.contains_key(&lower) {
                        return Some(VbaType::UserDefined(name));
                    }
                    let _ = module_name;
                    return Some(VbaType::Object);
                }
                other => return Some(other),
            }
        }
    }
    if let Some(suffix) = suffix {
        return VbaType::from_suffix(suffix);
    }
    Some(VbaType::Variant)
}
