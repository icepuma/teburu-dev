//! Limits the total memory that macro values use.
//!
//! The per-value limits bound one string or array, not their number. The
//! interpreter counts new bytes. After each [`CHECK_BYTES`] of them, it adds up
//! all values that it can still reach and stops the macro if they use too much.
//! Sheet cells and virtual files are not included. They have their own limits.

use std::cell::{Cell, Ref, RefCell};
use std::collections::HashSet;
use std::mem::size_of;
use std::rc::Weak;

use crate::object_model::HostObject;

use super::{
    Frame, Interpreter, ObjectRef, ObjectSlot, Rc, RuntimeError, UdtFieldValue, UdtValue, Value,
    VbaArray,
};

/// Memory for all values, unless one permitted array or string needs more.
// ponytail: fixed cap, because a new `ExecutionLimits` field breaks struct
// literals. Move it there in the next breaking release.
const MAX_LIVE_BYTES: usize = 256 * 1024 * 1024;
/// New bytes between two checks. Memory can exceed the cap by this amount.
const CHECK_BYTES: usize = 32 * 1024 * 1024;
/// Approximate size of a named field with its map entry and handle.
const FIELD_BYTES: usize = 128;

/// Live root handles across all active procedure frames and in-flight
/// expression temporaries, shared with panic-safe RAII guards.
#[derive(Default)]
pub(super) struct ActiveRoots {
    pub(super) locals: Vec<Weak<RefCell<Value>>>,
    pub(super) loops: Vec<Weak<Vec<Value>>>,
    pub(super) values: Vec<Weak<Value>>,
    pub(super) arrays: Vec<Weak<RefCell<VbaArray>>>,
    pub(super) udts: Vec<Weak<RefCell<UdtValue>>>,
    pub(super) pinned: Vec<Value>,
}

/// Panic- and error-safe frame root registration guard.
pub(super) struct RootGuard {
    roots: Rc<RefCell<ActiveRoots>>,
    locals: usize,
    loops: usize,
    values: usize,
    arrays: usize,
    udts: usize,
    pinned: usize,
}

impl Drop for RootGuard {
    fn drop(&mut self) {
        let mut roots = self.roots.borrow_mut();
        roots.locals.truncate(self.locals);
        roots.loops.truncate(self.loops);
        roots.values.truncate(self.values);
        roots.arrays.truncate(self.arrays);
        roots.udts.truncate(self.udts);
        roots.pinned.truncate(self.pinned);
    }
}

/// Panic- and error-safe temporary value pin guard for values held on the Rust
/// stack across nested VBA calls.
pub(crate) struct PinGuard {
    roots: Rc<RefCell<ActiveRoots>>,
    pinned: usize,
}

impl Drop for PinGuard {
    fn drop(&mut self) {
        self.roots.borrow_mut().pinned.truncate(self.pinned);
    }
}

#[inline]
pub(super) fn may_hold_object(value: &Value) -> bool {
    matches!(
        value,
        Value::Object(Some(ObjectRef::HostObject(_) | ObjectRef::Class(_)))
            | Value::Array(_)
            | Value::Udt(_)
    )
}

/// Allocation counters and the values that procedures on the stack hold.
#[derive(Default)]
pub(crate) struct Memory {
    allocated: Cell<usize>,
    /// New bytes in initial values since the last step.
    initial: Cell<usize>,
    roots: Rc<RefCell<ActiveRoots>>,
}

impl Memory {
    pub(super) fn count(&self, bytes: usize) {
        self.allocated
            .set(self.allocated.get().saturating_add(bytes));
    }

    pub(super) fn count_cells(&self, cells: usize) {
        self.count(cells.saturating_mul(size_of::<Value>()));
    }

    /// Counts a value that the macro stores or copies.
    pub(super) fn count_value(&self, value: &Value) {
        match value {
            Value::String(text) => self.count(text.len()),
            Value::Array(_) | Value::Udt(_) => {
                let mut walk = Walk::default();
                walk.value(value);
                self.count(walk.bytes);
            }
            _ => {}
        }
    }

    pub(super) fn count_fields(&self, fields: usize) {
        self.count(fields.saturating_mul(FIELD_BYTES));
    }

    /// Counts cells of an initial value. Returns whether they fit. User-defined
    /// types can multiply their fields through nesting within one step. If they
    /// do not fit, the next step stops the macro.
    pub(super) fn count_initial_cells(&self, cells: usize) -> bool {
        self.count_initial(cells.saturating_mul(size_of::<Value>()))
    }

    pub(super) fn count_initial_fields(&self, fields: usize) -> bool {
        self.count_initial(fields.saturating_mul(FIELD_BYTES))
    }

    fn count_initial(&self, bytes: usize) -> bool {
        self.count(bytes);
        self.initial.set(self.initial.get().saturating_add(bytes));
        self.initial.get() <= MAX_LIVE_BYTES
    }

    pub(super) fn root_guard(&self) -> RootGuard {
        let roots = self.roots.borrow();
        RootGuard {
            roots: Rc::clone(&self.roots),
            locals: roots.locals.len(),
            loops: roots.loops.len(),
            values: roots.values.len(),
            arrays: roots.arrays.len(),
            udts: roots.udts.len(),
            pinned: roots.pinned.len(),
        }
    }

    pub(super) fn clear_roots(&self) {
        let mut roots = self.roots.borrow_mut();
        roots.locals.clear();
        roots.loops.clear();
        roots.values.clear();
        roots.arrays.clear();
        roots.udts.clear();
        roots.pinned.clear();
    }

    pub(super) fn roots(&self) -> Ref<'_, ActiveRoots> {
        self.roots.borrow()
    }

    pub(super) fn add_local(&self, cell: &Rc<RefCell<Value>>) {
        self.roots.borrow_mut().locals.push(Rc::downgrade(cell));
    }

    pub(super) fn add_value(&self, value: &Rc<Value>) {
        let mut roots = self.roots.borrow_mut();
        while roots.values.last().is_some_and(|v| v.strong_count() == 0) {
            roots.values.pop();
        }
        roots.values.push(Rc::downgrade(value));
    }

    pub(super) fn add_array(&self, array: &Rc<RefCell<VbaArray>>) {
        self.roots.borrow_mut().arrays.push(Rc::downgrade(array));
    }

    pub(super) fn add_udt(&self, udt: &Rc<RefCell<UdtValue>>) {
        self.roots.borrow_mut().udts.push(Rc::downgrade(udt));
    }

    #[inline]
    pub(super) fn pin_value(&self, value: &Value) -> Option<PinGuard> {
        if !may_hold_object(value) {
            return None;
        }
        let mut roots = self.roots.borrow_mut();
        let guard = PinGuard {
            roots: Rc::clone(&self.roots),
            pinned: roots.pinned.len(),
        };
        roots.pinned.push(value.clone());
        Some(guard)
    }

    #[inline]
    pub(super) fn pin_into(&self, guard: &mut Option<PinGuard>, value: &Value) {
        if !may_hold_object(value) {
            return;
        }
        let mut roots = self.roots.borrow_mut();
        if guard.is_none() {
            *guard = Some(PinGuard {
                roots: Rc::clone(&self.roots),
                pinned: roots.pinned.len(),
            });
        }
        roots.pinned.push(value.clone());
    }

    pub(super) fn add_loop(&self, items: &Rc<Vec<Value>>) {
        self.count_cells(items.len());
        items.iter().for_each(|item| self.count_value(item));
        let mut roots = self.roots.borrow_mut();
        // Loops end in reverse order.
        while roots
            .loops
            .last()
            .is_some_and(|items| items.strong_count() == 0)
        {
            roots.loops.pop();
        }
        roots.loops.push(Rc::downgrade(items));
    }
}

impl Interpreter {
    /// Runs `body` while the memory check and GC can see all roots of `frame`.
    pub(super) fn with_live_frame<T>(
        &mut self,
        frame: &mut Frame,
        body: impl FnOnce(&mut Self, &mut Frame) -> T,
    ) -> T {
        let _guard = self.memory.root_guard();
        if let Some(this_obj) = &frame.this_obj {
            self.memory
                .roots
                .borrow_mut()
                .pinned
                .push(Value::Object(Some(this_obj.clone())));
        }
        for cell in frame.locals.values() {
            self.memory.add_local(cell);
        }
        for temp in &frame.temps {
            self.memory.add_local(temp);
        }
        for (lvalue, _) in &frame.copy_out {
            match lvalue {
                super::LValue::Cell { cell, .. } => self.memory.add_local(cell),
                super::LValue::ArrayElem { array, .. } => self.memory.add_array(array),
                super::LValue::UdtField { udt, .. } => self.memory.add_udt(udt),
            }
        }
        body(self, frame)
    }

    /// # Errors
    ///
    /// Fails when the reachable values use too much memory. `On Error` cannot
    /// catch this error.
    #[inline]
    pub(super) fn check_memory(&self) -> Result<(), RuntimeError> {
        let initial = self.memory.initial.replace(0);
        if initial > MAX_LIVE_BYTES {
            self.memory.initial.set(initial);
            return Err(memory_error(initial, MAX_LIVE_BYTES));
        }
        if self.memory.allocated.get() < CHECK_BYTES {
            return Ok(());
        }
        self.check_live_bytes()
    }

    #[inline(never)]
    fn check_live_bytes(&self) -> Result<(), RuntimeError> {
        self.memory.allocated.set(0);
        let limit = MAX_LIVE_BYTES
            .max(self.limits.max_string_bytes.saturating_mul(2))
            .max(
                self.limits
                    .max_array_cells
                    .saturating_mul(2 * size_of::<Value>()),
            );
        let bytes = self.live_bytes();
        if bytes > limit {
            return Err(memory_error(bytes, limit));
        }
        Ok(())
    }

    fn live_bytes(&self) -> usize {
        let mut walk = Walk::default();
        for state in &self.module_state {
            state.vars.values().for_each(|cell| walk.cell(cell));
        }
        self.static_locals.values().for_each(|cell| walk.cell(cell));
        for slot in &self.objects {
            match slot {
                ObjectSlot::Class(instance) => {
                    instance.fields.values().for_each(|cell| walk.cell(cell));
                }
                ObjectSlot::Collection(collection) => {
                    collection.items().for_each(|item| walk.value(item));
                }
            }
        }
        for object in self.model.objects() {
            if let HostObject::Dictionary(dictionary) = object {
                for (key, item) in &dictionary.entries {
                    walk.bytes = walk.bytes.saturating_add(FIELD_BYTES + key.len());
                    walk.value(item);
                }
            }
            walk.bytes = walk.bytes.saturating_add(buffer_bytes(object));
        }
        for file in self.open_files.values() {
            walk.bytes = walk.bytes.saturating_add(file.content.len());
        }
        let roots = self.memory.roots();
        for cell in roots.locals.iter().filter_map(Weak::upgrade) {
            walk.cell(&cell);
        }
        for items in roots.loops.iter().filter_map(Weak::upgrade) {
            items.iter().for_each(|item| walk.value(item));
        }
        for value in roots.values.iter().filter_map(Weak::upgrade) {
            walk.value(&value);
        }
        for array in roots.arrays.iter().filter_map(Weak::upgrade) {
            walk.value(&Value::Array(array));
        }
        for udt in roots.udts.iter().filter_map(Weak::upgrade) {
            walk.value(&Value::Udt(udt));
        }
        for value in &roots.pinned {
            walk.value(value);
        }
        walk.bytes
    }
}

fn memory_error(bytes: usize, limit: usize) -> RuntimeError {
    RuntimeError::Unsupported {
        code: "vba.runtime.memory_limit_exceeded",
        feature: "macro memory".to_string(),
        detail: format!("macro values use {bytes} bytes, the limit is {limit}"),
    }
}

/// Returns the size of the data that a stream or HTTP object buffers.
pub(super) fn buffer_bytes(object: &HostObject) -> usize {
    match object {
        HostObject::TextStream(stream) => stream.content.len(),
        HostObject::AdoStream(stream) => stream.data.len(),
        HostObject::XmlHttp(http) => {
            http.body.as_ref().map_or(0, Vec::len) + http.response_body.len()
        }
        _ => 0,
    }
}

/// Adds up values. Counts a shared handle once, as `ByRef` parameters use the
/// variable of the caller. Value nesting is bounded, so recursion is safe.
#[derive(Default)]
struct Walk {
    seen: HashSet<*const ()>,
    bytes: usize,
}

impl Walk {
    fn cell(&mut self, cell: &Rc<RefCell<Value>>) {
        if self.seen.insert(Rc::as_ptr(cell).cast()) {
            self.bytes = self.bytes.saturating_add(FIELD_BYTES);
            if let Ok(value) = cell.try_borrow() {
                self.value(&value);
            }
        }
    }

    fn value(&mut self, value: &Value) {
        self.bytes = self.bytes.saturating_add(size_of::<Value>());
        match value {
            Value::String(text) => self.bytes = self.bytes.saturating_add(text.len()),
            Value::Array(array) if self.seen.insert(Rc::as_ptr(array).cast()) => {
                if let Ok(array) = array.try_borrow() {
                    array.elements.iter().for_each(|item| self.value(item));
                }
            }
            Value::Udt(udt) if self.seen.insert(Rc::as_ptr(udt).cast()) => {
                if let Ok(udt) = udt.try_borrow() {
                    for UdtFieldValue { value, .. } in udt.fields.values() {
                        self.bytes = self.bytes.saturating_add(FIELD_BYTES);
                        self.value(value);
                    }
                }
            }
            _ => {}
        }
    }
}
