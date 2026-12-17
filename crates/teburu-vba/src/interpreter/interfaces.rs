//! Resolve a typed interface view without changing object identity.
use super::{
    Expr, ExprKind, Frame, Interpreter, MethodGroup, ObjectRef, ObjectSlot, RuntimeError, Value,
    Visibility,
};

impl Interpreter {
    pub(super) fn declared_class<'a>(&'a self, frame: &'a Frame, lower: &str) -> Option<&'a str> {
        if let Some(param) = frame.code.params.iter().find(|p| p.name_lower == lower) {
            return param.declared_class.as_deref();
        }
        if let Some(local) = frame.code.locals.iter().find(|p| p.name_lower == lower) {
            return local.declared_class.as_deref();
        }
        self.program.modules[frame.module_idx]
            .globals
            .iter()
            .find(|p| p.name_lower == lower)?
            .declared_class
            .as_deref()
    }

    pub(super) fn check_class(
        &self,
        declared: Option<&str>,
        value: &Value,
    ) -> Result<(), RuntimeError> {
        let Some(expected) = declared else {
            return Ok(());
        };
        if matches!(value, Value::Object(None))
            || !self
                .program
                .modules
                .iter()
                .any(|m| m.name_lower == expected && m.kind == super::ModuleKind::Class)
        {
            return Ok(());
        }
        if let Value::Object(Some(ObjectRef::Class(id))) = value
            && let Some(ObjectSlot::Class(instance)) = self.objects.get(*id)
        {
            let module = &self.program.modules[instance.module_idx];
            if module.name_lower == expected || module.interfaces.iter().any(|i| i == expected) {
                return Ok(());
            }
        }
        Err(RuntimeError::vba(
            13,
            format!("Object does not implement {expected}"),
        ))
    }

    pub(super) fn receiver_class<'a>(
        &'a self,
        frame: &'a Frame,
        receiver: &Expr,
    ) -> Option<&'a str> {
        match &receiver.kind {
            ExprKind::Name { name, .. } => self.declared_class(frame, &name.to_ascii_lowercase()),
            ExprKind::Paren(inner) => self.receiver_class(frame, inner),
            ExprKind::WithMember { .. } => frame.with_stack.last()?.1.as_deref(),
            _ => None,
        }
    }

    pub(super) fn write_interface_property(
        &mut self,
        frame: &mut Frame,
        index: usize,
        this: ObjectRef,
        args: &[crate::ast::Arg],
        value: Value,
        span: super::Span,
    ) -> Result<(), RuntimeError> {
        let mut prepared = self.prepare_args(frame, args)?;
        prepared.push(super::PreparedArg {
            name: None,
            value: Some(value),
            lvalue: None,
            span,
        });
        self.invoke_procedure(index, &prepared, Some(this))?;
        Ok(())
    }

    pub(super) fn interface_member(
        &self,
        frame: &Frame,
        receiver: &Expr,
        value: &Value,
        name: &str,
        select: impl Fn(&MethodGroup) -> Option<usize>,
    ) -> Result<Option<(usize, ObjectRef)>, RuntimeError> {
        let Some(interface) = self.receiver_class(frame, receiver) else {
            return Ok(None);
        };
        let Value::Object(Some(ObjectRef::Class(id))) = value else {
            return Ok(None);
        };
        let Some(ObjectSlot::Class(instance)) = self.objects.get(*id) else {
            return Ok(None);
        };
        let class = &self.program.modules[instance.module_idx];
        if !class.interfaces.iter().any(|i| i == interface) {
            return Ok(None);
        }
        let missing =
            || RuntimeError::vba(438, format!("Invalid interface member {interface}.{name}"));
        let lower = name.to_ascii_lowercase();
        let contract = self
            .program
            .modules
            .iter()
            .find(|m| m.name_lower == interface)
            .and_then(|m| m.methods.get(&lower))
            .and_then(&select)
            .ok_or_else(missing)?;
        let implementation = class
            .methods
            .get(&format!("{interface}_{lower}"))
            .and_then(select)
            .ok_or_else(missing)?;
        let expected = &self.program.procedures[contract];
        let actual = &self.program.procedures[implementation];
        if expected.visibility == Visibility::Private
            || expected.kind != actual.kind
            || expected.return_type != actual.return_type
            || expected.params.len() != actual.params.len()
            || expected.params.iter().zip(&actual.params).any(|(a, b)| {
                a.ty != b.ty
                    || a.pass_mode != b.pass_mode
                    || a.is_array != b.is_array
                    || a.optional != b.optional
                    || a.param_array != b.param_array
            })
        {
            return Err(missing());
        }
        Ok(Some((implementation, ObjectRef::Class(*id))))
    }
}
