use super::{
    EventSink, Frame, Interpreter, ModuleDecl, ObjectRef, RuntimeError, Span, Value, error_number,
};

impl Interpreter {
    #[inline(never)]
    pub(super) fn raise_custom_event(
        &mut self,
        frame: &mut Frame,
        name: &str,
        args: &[crate::ast::Arg],
        span: Span,
    ) -> Result<(), RuntimeError> {
        let _ = span;
        let lower = name.to_ascii_lowercase();
        let declared = self.program.parsed[frame.module_idx]
            .module
            .declarations
            .iter()
            .any(|decl| {
                matches!(decl, ModuleDecl::Event(event) if event.name.eq_ignore_ascii_case(&lower))
            });
        if !declared {
            return Err(RuntimeError::vba(
                error_number::INVALID_CALL,
                format!("RaiseEvent: event '{name}' is not declared in this module"),
            ));
        }
        let Some(ObjectRef::Class(object_id)) = frame.this_obj.clone() else {
            return Err(RuntimeError::vba(
                error_number::OBJECT_REQUIRED,
                "RaiseEvent is only valid inside a class module instance",
            ));
        };
        let mut values = Vec::with_capacity(args.len());
        let mut pin = None;
        for arg in args {
            match &arg.value {
                Some(expr) => {
                    let value = self.eval_expr(frame, expr)?;
                    self.memory.pin_into(&mut pin, &value);
                    values.push(value);
                }
                None => values.push(Value::Missing),
            }
        }
        if self.event_depth >= self.event_limits.max_depth {
            return Err(RuntimeError::Unsupported {
                code: "vba.events.depth_limit",
                feature: format!("RaiseEvent {name}"),
                detail: format!(
                    "event nesting depth {} reached limit {}",
                    self.event_depth, self.event_limits.max_depth
                ),
            });
        }
        let mut targets = Vec::new();
        for sink in self
            .event_sinks
            .iter()
            .filter(|sink| sink.object_id == object_id)
        {
            let handler = format!("{}_{}", sink.variable_lower, lower);
            let proc_index = self
                .program
                .modules
                .get(sink.owner_module)
                .and_then(|module| module.methods.get(&handler))
                .and_then(|group| {
                    group
                        .sub_indices
                        .first()
                        .or_else(|| group.function_indices.first())
                        .copied()
                });
            if let Some(proc_index) = proc_index {
                self.event_limits.check_handlers(targets.len() + 1)?;
                if let Some(owner) = sink.owner_instance {
                    self.memory
                        .pin_into(&mut pin, &Value::Object(Some(ObjectRef::Class(owner))));
                }
                targets.push((proc_index, sink.owner_instance));
            }
        }
        self.event_depth += 1;
        let result = targets.into_iter().try_for_each(|(proc_index, owner)| {
            self.invoke_bound_event(proc_index, &values, owner)
                .map(|_| ())
        });
        drop(pin);
        self.event_depth = self.event_depth.saturating_sub(1);
        result
    }

    pub(super) fn update_event_sink_for_variable(
        &mut self,
        owner_instance: Option<usize>,
        module_idx: usize,
        variable_lower: &str,
        value: &Value,
    ) -> Result<(), RuntimeError> {
        let Some(global) = self.program.modules[module_idx]
            .globals
            .iter()
            .find(|global| global.name_lower == variable_lower)
        else {
            return Ok(());
        };
        self.check_class(global.declared_class.as_deref(), value)?;
        if !global.is_with_events {
            return Ok(());
        }
        // Implements supplies methods and properties only. Check the source
        // before disconnecting the current handler or replacing its variable.
        if let Some(expected) = &global.declared_class
            && let Value::Object(Some(ObjectRef::Class(id))) = value
            && let Some(super::ObjectSlot::Class(instance)) = self.objects.get(*id)
            && self.program.modules[instance.module_idx].name_lower != *expected
        {
            return Err(RuntimeError::vba(
                459,
                "This component doesn't support this set of events",
            ));
        }
        self.event_sinks.retain(|sink| {
            !(sink.owner_module == module_idx
                && sink.owner_instance == owner_instance
                && sink.variable_lower == variable_lower)
        });
        if let Value::Object(Some(ObjectRef::Class(object_id))) = value {
            self.event_sinks.push(EventSink {
                owner_module: module_idx,
                owner_instance,
                variable_lower: variable_lower.to_string(),
                object_id: *object_id,
            });
        }
        Ok(())
    }
}
