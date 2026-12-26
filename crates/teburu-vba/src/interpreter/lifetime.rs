use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::rc::{Rc, Weak};

use crate::object_model::{HostObject, ObjectModelState};

use super::{
    Frame, Interpreter, ObjectRef, ObjectSlot, RuntimeError, UdtValue, Value, VbaArray,
    error_number,
};

struct RefFinder<'a> {
    target: &'a ObjectRef,
    visited_cells: HashSet<*const ()>,
    visited_arrays: HashSet<*const ()>,
    visited_udts: HashSet<*const ()>,
    array_work: Vec<Rc<RefCell<VbaArray>>>,
    udt_work: Vec<Rc<RefCell<UdtValue>>>,
}

impl<'a> RefFinder<'a> {
    fn new(target: &'a ObjectRef) -> Self {
        Self {
            target,
            visited_cells: HashSet::new(),
            visited_arrays: HashSet::new(),
            visited_udts: HashSet::new(),
            array_work: Vec::new(),
            udt_work: Vec::new(),
        }
    }

    fn visit_value(&mut self, value: &Value) -> bool {
        match value {
            Value::Object(Some(reference)) if reference == self.target => true,
            Value::Array(array) => {
                if self.visited_arrays.insert(Rc::as_ptr(array).cast()) {
                    self.array_work.push(Rc::clone(array));
                }
                false
            }
            Value::Udt(udt) => {
                if self.visited_udts.insert(Rc::as_ptr(udt).cast()) {
                    self.udt_work.push(Rc::clone(udt));
                }
                false
            }
            _ => false,
        }
    }

    fn visit_cell(&mut self, cell: &Rc<RefCell<Value>>) -> bool {
        if self.visited_cells.insert(Rc::as_ptr(cell).cast())
            && let Ok(value) = cell.try_borrow()
        {
            return self.visit_value(&value);
        }
        false
    }

    fn drain(&mut self) -> bool {
        loop {
            let mut progressed = false;
            while let Some(array) = self.array_work.pop() {
                progressed = true;
                if let Ok(array) = array.try_borrow() {
                    for element in &array.elements {
                        if self.visit_value(element) {
                            return true;
                        }
                    }
                }
            }
            while let Some(udt) = self.udt_work.pop() {
                progressed = true;
                if let Ok(udt) = udt.try_borrow() {
                    for field in udt.fields.values() {
                        if self.visit_value(&field.value) {
                            return true;
                        }
                    }
                }
            }
            if !progressed {
                return false;
            }
        }
    }
}

#[derive(Default)]
struct GcScanner {
    reachable: BTreeSet<usize>,
    visited_cells: HashSet<*const ()>,
    visited_arrays: HashSet<*const ()>,
    visited_udts: HashSet<*const ()>,
    dict_work: Vec<usize>,
    array_work: Vec<Rc<RefCell<VbaArray>>>,
    udt_work: Vec<Rc<RefCell<UdtValue>>>,
}

impl GcScanner {
    fn visit_value(&mut self, value: &Value) {
        match value {
            Value::Object(Some(ObjectRef::HostObject(id))) if self.reachable.insert(*id) => {
                self.dict_work.push(*id);
            }
            Value::Array(array) if self.visited_arrays.insert(Rc::as_ptr(array).cast()) => {
                self.array_work.push(Rc::clone(array));
            }
            Value::Udt(udt) if self.visited_udts.insert(Rc::as_ptr(udt).cast()) => {
                self.udt_work.push(Rc::clone(udt));
            }
            _ => {}
        }
    }

    fn visit_cell(&mut self, cell: &Rc<RefCell<Value>>) {
        if self.visited_cells.insert(Rc::as_ptr(cell).cast())
            && let Ok(value) = cell.try_borrow()
        {
            self.visit_value(&value);
        }
    }

    fn drain(&mut self, model: &ObjectModelState) {
        loop {
            let mut progressed = false;
            while let Some(array) = self.array_work.pop() {
                progressed = true;
                if let Ok(array) = array.try_borrow() {
                    for element in &array.elements {
                        self.visit_value(element);
                    }
                }
            }
            while let Some(udt) = self.udt_work.pop() {
                progressed = true;
                if let Ok(udt) = udt.try_borrow() {
                    for field in udt.fields.values() {
                        self.visit_value(&field.value);
                    }
                }
            }
            while let Some(id) = self.dict_work.pop() {
                progressed = true;
                if let Some(HostObject::Dictionary(dict)) = model.object(id) {
                    for (_, entry_value) in &dict.entries {
                        self.visit_value(entry_value);
                    }
                }
            }
            if !progressed {
                break;
            }
        }
    }
}

impl Interpreter {
    fn is_object_referenced(&self, target: &ObjectRef, _frame: &Frame) -> bool {
        let mut finder = RefFinder::new(target);
        for state in &self.module_state {
            for cell in state.vars.values() {
                if finder.visit_cell(cell) {
                    return true;
                }
            }
        }
        for cell in self.static_locals.values() {
            if finder.visit_cell(cell) {
                return true;
            }
        }
        for slot in &self.objects {
            match slot {
                ObjectSlot::Class(instance) => {
                    for cell in instance.fields.values() {
                        if finder.visit_cell(cell) {
                            return true;
                        }
                    }
                }
                ObjectSlot::Collection(collection) => {
                    for item in collection.items() {
                        if finder.visit_value(item) {
                            return true;
                        }
                    }
                }
            }
        }
        for object in self.model.objects() {
            if let HostObject::Dictionary(dict) = object {
                for (_, entry_value) in &dict.entries {
                    if finder.visit_value(entry_value) {
                        return true;
                    }
                }
            }
        }
        {
            let roots = self.memory.roots();
            for cell in roots.locals.iter().filter_map(Weak::upgrade) {
                if finder.visit_cell(&cell) {
                    return true;
                }
            }
            for items in roots.loops.iter().filter_map(Weak::upgrade) {
                for item in items.iter() {
                    if finder.visit_value(item) {
                        return true;
                    }
                }
            }
            for value in roots.values.iter().filter_map(Weak::upgrade) {
                if finder.visit_value(&value) {
                    return true;
                }
            }
            for array in roots.arrays.iter().filter_map(Weak::upgrade) {
                if finder.visit_value(&Value::Array(array)) {
                    return true;
                }
            }
            for udt in roots.udts.iter().filter_map(Weak::upgrade) {
                if finder.visit_value(&Value::Udt(udt)) {
                    return true;
                }
            }
            for value in &roots.pinned {
                if finder.visit_value(value) {
                    return true;
                }
            }
        }
        finder.drain()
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

    pub(super) fn reclaim_host_objects(&mut self) {
        let mut scanner = GcScanner::default();

        for module in &self.module_state {
            for cell in module.vars.values() {
                scanner.visit_cell(cell);
            }
        }
        for cell in self.static_locals.values() {
            scanner.visit_cell(cell);
        }
        for slot in &self.objects {
            match slot {
                ObjectSlot::Class(instance) => {
                    for cell in instance.fields.values() {
                        scanner.visit_cell(cell);
                    }
                }
                ObjectSlot::Collection(collection) => {
                    for item in collection.items() {
                        scanner.visit_value(item);
                    }
                }
            }
        }
        {
            let roots = self.memory.roots();
            for cell in roots.locals.iter().filter_map(Weak::upgrade) {
                scanner.visit_cell(&cell);
            }
            for items in roots.loops.iter().filter_map(Weak::upgrade) {
                for item in items.iter() {
                    scanner.visit_value(item);
                }
            }
            for value in roots.values.iter().filter_map(Weak::upgrade) {
                scanner.visit_value(&value);
            }
            for array in roots.arrays.iter().filter_map(Weak::upgrade) {
                scanner.visit_value(&Value::Array(array));
            }
            for udt in roots.udts.iter().filter_map(Weak::upgrade) {
                scanner.visit_value(&Value::Udt(udt));
            }
            for value in &roots.pinned {
                scanner.visit_value(value);
            }
        }

        scanner.drain(&self.model);
        self.model.reclaim_unreachable(&scanner.reachable);
    }
}
