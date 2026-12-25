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
                    for item in collection.items() {
                        if matches_ref(item) {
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
                Ok(collection.items().cloned().collect())
            }
            Value::Object(None) => Err(RuntimeError::vba_error(error_number::OBJECT_NOT_SET)),
            Value::Object(Some(ObjectRef::Host(host))) => Err(RuntimeError::Unsupported {
                code: "vba.runtime.unsupported_object_member",
                feature: host.clone(),
                detail: "For Each over host placeholders is not implemented".to_string(),
            }),
            Value::Object(Some(ObjectRef::HostObject(id))) => {
                let id = *id;
                let Some(object) = self.model.take_object(id) else {
                    return Err(RuntimeError::vba_error(error_number::OBJECT_REQUIRED));
                };
                let prev = self.model.enter_dict_slot(id);
                let result = crate::object_model::collect_items(&mut self.model, &object)
                    .map_err(crate::object_model::ObjectError::into_runtime);
                self.model.leave_dict_slot(prev);
                self.model.put_object(id, object);
                result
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

    pub(super) fn reclaim_host_objects(&mut self, frame: &super::Frame) {
        use std::collections::BTreeSet;
        use std::rc::Rc;

        let mut reachable = BTreeSet::new();
        let mut work = Vec::new();
        let mut visited_cells = BTreeSet::new();
        let mut visited_arrays = BTreeSet::new();
        let mut visited_udts = BTreeSet::new();

        let push_cell = |cell: &Rc<std::cell::RefCell<Value>>,
                         visited: &mut BTreeSet<usize>,
                         work: &mut Vec<Value>| {
            let key = Rc::as_ptr(cell) as usize;
            if visited.insert(key) {
                work.push(cell.borrow().clone());
            }
        };

        for module in &self.module_state {
            for cell in module.vars.values() {
                push_cell(cell, &mut visited_cells, &mut work);
            }
        }
        for cell in self.static_locals.values() {
            push_cell(cell, &mut visited_cells, &mut work);
        }
        for slot in &self.objects {
            match slot {
                ObjectSlot::Class(instance) => {
                    for cell in instance.fields.values() {
                        push_cell(cell, &mut visited_cells, &mut work);
                    }
                }
                ObjectSlot::Collection(collection) => {
                    for item in collection.items() {
                        work.push(item.clone());
                    }
                }
            }
        }
        for cell in frame.locals.values() {
            push_cell(cell, &mut visited_cells, &mut work);
        }
        for (with_val, _) in &frame.with_stack {
            work.push(with_val.clone());
        }
        for temp in &frame.temps {
            work.push(temp.clone());
        }
        for loop_state in &frame.for_stack {
            if let super::LoopState::ForEach { items, .. } = loop_state {
                for item in items.iter() {
                    work.push(item.clone());
                }
            }
        }
        for (lvalue, cell) in &frame.copy_out {
            push_cell(cell, &mut visited_cells, &mut work);
            match lvalue {
                super::LValue::Cell { cell: target, .. } => {
                    push_cell(target, &mut visited_cells, &mut work);
                }
                super::LValue::ArrayElem { array, .. } => {
                    work.push(Value::Array(Rc::clone(array)));
                }
                super::LValue::UdtField { udt, .. } => {
                    work.push(Value::Udt(Rc::clone(udt)));
                }
            }
        }

        while let Some(value) = work.pop() {
            match value {
                Value::Object(Some(ObjectRef::HostObject(id))) => {
                    if reachable.insert(id)
                        && let Some(crate::object_model::HostObject::Dictionary(dict)) =
                            self.model.object(id)
                    {
                        for (_, entry_value) in &dict.entries {
                            work.push(entry_value.clone());
                        }
                    }
                }
                Value::Array(array) => {
                    let key = Rc::as_ptr(&array) as usize;
                    if visited_arrays.insert(key) {
                        for element in &array.borrow().elements {
                            work.push(element.clone());
                        }
                    }
                }
                Value::Udt(udt) => {
                    let key = Rc::as_ptr(&udt) as usize;
                    if visited_udts.insert(key) {
                        for field in udt.borrow().fields.values() {
                            work.push(field.value.clone());
                        }
                    }
                }
                _ => {}
            }
        }
        self.model.reclaim_unreachable(&reachable);
    }
}
