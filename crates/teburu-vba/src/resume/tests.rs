use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::{Interpreter, RuntimeSnapshot};
use crate::interpreter::Program;
use crate::value::{UdtFieldValue, UdtValue, Value, VbaArray, VbaType};

#[test]
fn runtime_snapshot_captures_and_restores_cyclic_cells_arrays_and_udts() {
    let program = Program::from_source("Sub Noop()\nEnd Sub\n").expect("compiles");
    let mut interpreter = Interpreter::new(program);

    let array = Rc::new(RefCell::new(VbaArray::from_elements(
        vec![Value::Empty],
        VbaType::Variant,
    )));
    let udt = Rc::new(RefCell::new(UdtValue {
        type_name: "Node".to_string(),
        fields: BTreeMap::from([(
            "next".to_string(),
            UdtFieldValue {
                name: "Next".to_string(),
                field_type: VbaType::Variant,
                value: Value::Array(Rc::clone(&array)),
            },
        )]),
    }));
    array.borrow_mut().elements[0] = Value::Udt(Rc::clone(&udt));

    let cyclic_cell = Rc::new(RefCell::new(Value::Array(Rc::clone(&array))));
    interpreter
        .static_locals
        .insert("cycle".to_string(), Rc::clone(&cyclic_cell));

    let snapshot = RuntimeSnapshot::capture(&interpreter);
    // Mutating the live graph must not affect the captured snapshot.
    array.borrow_mut().elements[0] = Value::Long(99);
    snapshot.restore(&mut interpreter);

    let restored = interpreter
        .static_locals
        .get("cycle")
        .expect("restored static")
        .borrow()
        .clone();
    let Value::Array(restored_array) = restored else {
        panic!("expected array");
    };
    let Value::Udt(restored_udt) = restored_array.borrow().elements[0].clone() else {
        panic!("expected udt");
    };
    let Value::Array(back_ref) = restored_udt.borrow().fields["next"].value.clone() else {
        panic!("expected cyclic back-reference");
    };
    assert!(Rc::ptr_eq(&restored_array, &back_ref));
}
