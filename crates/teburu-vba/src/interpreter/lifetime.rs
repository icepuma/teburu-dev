use super::{Frame, Interpreter, ObjectRef, ObjectSlot, RuntimeError, Value, error_number};

impl Interpreter {
    fn is_object_referenced(&self, target: &ObjectRef, frame: &Frame) -> bool {
        let matches_ref = |value: &Value| -> bool {
            matches!(value, Value::Object(Some(reference)) if reference == target)
        };
        for state in &self.module_state {
            for cell in state.vars.values() {
                if matches_ref(&cell.borrow()) {
                    return true;
                }
            }
        }
        for cell in self.static_locals.values() {
            if matches_ref(&cell.borrow()) {
                return true;
            }
        }
        for cell in frame.locals.values() {
            if matches_ref(&cell.borrow()) {
                return true;
            }
        }
        for (value, _) in &frame.with_stack {
            if matches_ref(value) {
                return true;
            }
        }
        for value in &frame.temps {
            if matches_ref(value) {
                return true;
            }
        }
        for slot in &self.objects {
            match slot {
                ObjectSlot::Class(instance) => {
                    for cell in instance.fields.values() {
                        if matches_ref(&cell.borrow()) {
                            return true;
                        }
                    }
                }
                ObjectSlot::Collection(collection) => {
                    for entry in &collection.entries {
                        if matches_ref(&entry.item) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    pub(super) fn maybe_terminate_object(
        &mut self,
        object_ref: &ObjectRef,
        frame: &Frame,
    ) -> Result<(), RuntimeError> {
        let ObjectRef::Class(id) = object_ref else {
            return Ok(());
        };
        let (module_idx, already_terminated) = match self.objects.get(*id) {
            Some(ObjectSlot::Class(instance)) => (instance.module_idx, instance.terminated),
            _ => return Ok(()),
        };
        if already_terminated || self.is_object_referenced(&ObjectRef::Class(*id), frame) {
            return Ok(());
        }
        if let Some(ObjectSlot::Class(instance)) = self.objects.get_mut(*id) {
            instance.terminated = true;
            self.event_sinks
                .retain(|sink| sink.owner_instance != Some(*id) && sink.object_id != *id);
        }
        let group = self.program.modules[module_idx]
            .methods
            .get("class_terminate")
            .cloned();
        if let Some(group) = group
            && let Some(index) = group.sub().or_else(|| group.function())
        {
            let _ = self.invoke_procedure(index, &[], Some(ObjectRef::Class(*id)))?;
        }
        Ok(())
    }

    pub(super) fn collect_iterable(&mut self, value: &Value) -> Result<Vec<Value>, RuntimeError> {
        match value {
            Value::Array(array) => Ok(array.borrow().elements.clone()),
            Value::Object(Some(ObjectRef::Collection(id))) => {
                let Some(ObjectSlot::Collection(collection)) = self.objects.get(*id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                Ok(collection
                    .entries
                    .iter()
                    .map(|entry| entry.item.clone())
                    .collect())
            }
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: host.clone(),
                detail: "For Each over host placeholders is not implemented".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let Some(object) = self.model.object(*id).cloned() else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                crate::object_model::collect_items(&mut self.model, &object)
                    .map_err(crate::object_model::ObjectError::into_runtime)
            }
            Value::Null => Err(RuntimeError::vba_error(error_number::INVALID_USE_OF_NULL)),
            Value::Empty | Value::Missing => Ok(Vec::new()),
            Value::Error(_) => Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "cannot iterate over error value",
            )),
            _ => Err(RuntimeError::vba(
                error_number::TYPE_MISMATCH,
                "For Each requires an array or Collection",
            )),
        }
    }
}
