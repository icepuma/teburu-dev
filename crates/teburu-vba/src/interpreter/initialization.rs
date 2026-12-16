//! Initialize module globals and typed values.

use super::{
    BTreeMap, GlobalDef, Interpreter, ModuleKind, ModuleState, Rc, RefCell, UdtFieldValue,
    UdtValue, Value, VbaArray, VbaType,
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
            if let Some(bounds) = &global.fixed_bounds
                && let Ok(array) = VbaArray::new(bounds.clone(), global.ty.clone())
            {
                return Value::Array(Rc::new(RefCell::new(array)));
            }
            return Value::Array(Rc::new(RefCell::new(VbaArray::unallocated(
                global.ty.clone(),
            ))));
        }
        self.default_value_for_type(&global.ty)
    }

    pub(crate) fn default_value_for_type(&self, ty: &VbaType) -> Value {
        match ty {
            VbaType::UserDefined(name) => {
                let lower = name.to_ascii_lowercase();
                if let Some(def) = self.program.udt_defs.get(&lower) {
                    let mut udt = UdtValue::empty(&def.name);
                    for field in &def.fields {
                        let value = if field.is_array {
                            match &field.fixed_bounds {
                                Some(bounds) => VbaArray::new(bounds.clone(), field.ty.clone())
                                    .map_or_else(
                                        |_| {
                                            Value::Array(Rc::new(RefCell::new(
                                                VbaArray::unallocated(field.ty.clone()),
                                            )))
                                        },
                                        |array| Value::Array(Rc::new(RefCell::new(array))),
                                    ),
                                None => Value::Array(Rc::new(RefCell::new(VbaArray::unallocated(
                                    field.ty.clone(),
                                )))),
                            }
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
