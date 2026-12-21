//! Integration tests for the VBA parser, symbol index, value system,
//! interpreter, and runtime library slice.

#[path = "vba_language/classes.rs"]
mod classes;
#[path = "vba_language/control_flow.rs"]
mod control_flow;
#[path = "vba_language/copying.rs"]
mod copying;
#[path = "vba_language/library.rs"]
mod library;
#[path = "vba_language/memory.rs"]
mod memory;
#[path = "vba_language/nesting.rs"]
mod nesting;
#[path = "vba_language/parser.rs"]
mod parser;
#[path = "vba_language/procedures.rs"]
mod procedures;
#[path = "vba_language/semantics.rs"]
mod semantics;
#[path = "vba_language/symbols.rs"]
mod symbols;
#[path = "vba_language/values.rs"]
mod values;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use teburu_vba::{
    ExecutionLimits, FixedHost, FixtureModule, HostReply, HostServices, Interpreter, ModuleKind,
    ParserLimits, Program, RuntimeError, SymbolIndex, SymbolSeverity, Value, VbaInputRequest,
    VbaMessage, VbaProject, VbaProjectBuilder, parse_module, parse_module_with_limits,
    parse_project_modules,
};

fn program(source: &str) -> Program {
    match Program::from_source(source) {
        Ok(program) => program,
        Err(error) => panic!("parse failed: {error}\nsource:\n{source}"),
    }
}

fn run(source: &str, procedure: &str, args: &[Value]) -> Value {
    let program = program(source);
    let mut interpreter = Interpreter::new(program);
    match interpreter.run(procedure, args) {
        Ok(value) => value,
        Err(error) => panic!(
            "run failed: {error}\ndiagnostics: {:?}\nsource:\n{source}",
            interpreter.program().diagnostics()
        ),
    }
}

fn run_err(source: &str, procedure: &str, args: &[Value]) -> RuntimeError {
    let program = program(source);
    let mut interpreter = Interpreter::new(program);
    interpreter
        .run(procedure, args)
        .expect_err("expected runtime error")
}

fn run_host(source: &str, procedure: &str, args: &[Value], host: Box<dyn HostServices>) -> Value {
    let program = program(source);
    let mut interpreter = Interpreter::with_host(program, ExecutionLimits::default(), host);
    interpreter.run(procedure, args).expect("run with host")
}

fn run_host_err(
    source: &str,
    procedure: &str,
    args: &[Value],
    host: Box<dyn HostServices>,
) -> RuntimeError {
    let program = program(source);
    let mut interpreter = Interpreter::with_host(program, ExecutionLimits::default(), host);
    interpreter
        .run(procedure, args)
        .expect_err("expected runtime error")
}

fn num(value: &Value) -> f64 {
    match value {
        Value::Byte(v) => f64::from(*v),
        Value::Integer(v) => f64::from(*v),
        Value::Long(v) => f64::from(*v),
        Value::LongLong(v) | Value::LongPtr(v) => *v as f64,
        Value::Single(v) => f64::from(*v),
        Value::Double(v) => *v,
        Value::Currency(v) => *v as f64 / 10_000.0,
        Value::Decimal(v) => v.to_f64(),
        Value::Bool(v) => {
            if *v {
                -1.0
            } else {
                0.0
            }
        }
        other => panic!("not numeric: {other:?}"),
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text,
        other => panic!("not string: {other:?}"),
    }
}

fn assert_close(value: &Value, expected: f64) {
    let actual = num(value);
    assert!(
        (actual - expected).abs() < 1e-8,
        "expected {expected}, got {actual} ({value:?})"
    );
}

#[derive(Clone)]
struct CaptureHost {
    now: Option<f64>,
    timer: Option<f64>,
    seed: u64,
    env: BTreeMap<String, String>,
    messages: Rc<RefCell<Vec<VbaMessage>>>,
    inputs: Rc<RefCell<Vec<String>>>,
    accept_messages: bool,
}

impl CaptureHost {
    fn new() -> Self {
        Self {
            now: Some(43831.5), // 2020-01-01 12:00:00
            timer: Some(43_200.0),
            seed: 12345,
            env: BTreeMap::new(),
            messages: Rc::new(RefCell::new(Vec::new())),
            inputs: Rc::new(RefCell::new(Vec::new())),
            accept_messages: true,
        }
    }
}

impl HostServices for CaptureHost {
    fn now_serial(&mut self) -> Option<f64> {
        self.now
    }

    fn timer_seconds(&mut self) -> Option<f64> {
        self.timer
    }

    fn random_seed(&mut self) -> Option<u64> {
        Some(self.seed)
    }

    fn emit_message(&mut self, message: &VbaMessage) -> bool {
        self.messages.borrow_mut().push(message.clone());
        self.accept_messages
    }

    fn request_input(&mut self, _request: &VbaInputRequest) -> HostReply<String> {
        let mut inputs = self.inputs.borrow_mut();
        if inputs.is_empty() {
            HostReply::Denied {
                code: "test.no_input".to_string(),
                detail: "no queued input".to_string(),
            }
        } else {
            HostReply::Ready(inputs.remove(0))
        }
    }

    fn environ(&mut self, name: &str) -> Option<String> {
        self.env.get(name).cloned()
    }
}
