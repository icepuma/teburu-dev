#![no_main]

use libfuzzer_sys::fuzz_target;
use teburu_vba::{ExecutionLimits, Interpreter, Program, SandboxHost, VbaSession};

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    let Ok(program) = Program::from_source(&source) else {
        return;
    };
    let Some(procedure) = program.procedure_names().into_iter().next() else {
        return;
    };
    let limits = ExecutionLimits {
        max_steps: 100_000,
        max_call_depth: 64,
        max_array_cells: 10_000,
        max_string_bytes: 64 * 1024,
        max_collection_items: 1_000,
        max_objects: 1_000,
    };
    let host = SandboxHost::new().with_default_vfs();
    let mut interpreter = Interpreter::with_host(program, limits, Box::new(host));
    interpreter.enable_object_model();
    interpreter.enable_default_object_factories();
    let mut session = VbaSession::new(interpreter);
    let _ = session.start(&procedure, &[]);
});
