//! Initialize module globals and typed values.

use super::{
    ArrayDim, BTreeMap, GlobalDef, Interpreter, ModuleKind, ModuleState, Rc, RefCell,
    UdtFieldValue, UdtValue, Value, VbaArray, VbaType, constants::fixed_bounds_cells,
};

impl Interpreter {
    pub(super) fn initialize_module_state(&mut self) {
        let module_count = self.program.modules.len();
        self.module_state = (0..module_count)
            .map(|_| ModuleState {
                vars: BTreeMap::new(),
            })
            .collect();
        for module_idx in 0..module_count {
            if self.program.modules[module_idx].kind == ModuleKind::Class {
                continue;
            }
            let globals = self.program.modules[module_idx].globals.clone();
            for global in globals {
                let value = self.initial_value_for_global(&global);
                let cell = Rc::new(RefCell::new(value));
                self.module_state[module_idx]
                    .vars
                    .insert(global.name_lower, cell);
            }
        }
    }

    fn initial_value_for_global(&self, global: &GlobalDef) -> Value {
        if global.is_array {
            return self.initial_array(global.fixed_bounds.as_deref(), &global.ty);
        }
        self.default_value_for_type(&global.ty)
    }

    fn initial_array(&self, bounds: Option<&[ArrayDim]>, ty: &VbaType) -> Value {
        let array = bounds
            .filter(|bounds| self.memory.count_initial_cells(fixed_bounds_cells(bounds)))
            .and_then(|bounds| VbaArray::new(bounds.to_vec(), ty.clone()).ok())
            .unwrap_or_else(|| VbaArray::unallocated(ty.clone()));
        Value::Array(Rc::new(RefCell::new(array)))
    }

    pub(crate) fn default_value_for_type(&self, ty: &VbaType) -> Value {
        match ty {
            VbaType::UserDefined(name) => {
                let lower = name.to_ascii_lowercase();
                if let Some(def) = self.program.udt_defs.get(&lower)
                    && self.memory.count_initial_fields(def.fields.len())
                {
                    let mut udt = UdtValue::empty(&def.name);
                    for field in &def.fields {
                        let value = if field.is_array {
                            self.initial_array(field.fixed_bounds.as_deref(), &field.ty)
                        } else {
                            self.default_value_for_type(&field.ty)
                        };
                        udt.fields.insert(
                            field.name_lower.clone(),
                            UdtFieldValue {
                                name: field.name.clone(),
                                field_type: field.ty.clone(),
                                value,
                            },
                        );
                    }
                    Value::Udt(Rc::new(RefCell::new(udt)))
                } else {
                    ty.default_value()
                }
            }
            other => other.default_value(),
        }
    }
}
