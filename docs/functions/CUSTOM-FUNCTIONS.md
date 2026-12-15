# Host custom-function API

Teburu's calculation engine exposes a metadata-driven custom-function boundary in `teburu-calc::registry` (shared by native Rust, future WASM/TS host callbacks, and VBA UDF bridges). Custom functions register through the same ABI as built-ins; there is no eval/FFI shortcut.

## Registration

```rust
use teburu_calc::{
    ArgMode, ArrayBehavior, CallArg, FunctionCategory, FunctionContext, FunctionMetadata,
    FunctionRegistry, FunctionResult, Value, Volatility,
};
use teburu_calc::helpers::{arg_number, number_value};

fn double(ctx: &mut dyn FunctionContext, args: &[CallArg<'_>]) -> FunctionResult<Value> {
    let x = arg_number(ctx, args, 0, "DOUBLE")?;
    number_value(x * 2.0, "DOUBLE")
}

let mut registry = FunctionRegistry::with_builtins();
let meta = FunctionMetadata::new("MYDOUBLE", 1, Some(1), FunctionCategory::Math)
    .with_arg_mode(ArgMode::Value)
    .with_array_behavior(ArrayBehavior::ArrayAware)
    .with_volatility(Volatility::Deterministic);
registry.register_native(meta, "MYDOUBLE", double)?;
```

- `FunctionRegistry::register_native(metadata, canonical_name, fn)` registers a static/native function; `register_closure`/`register_factory`/host custom closures/factories support captured or runtime-constructed functions (see `teburu-calc` engine test `custom_closure_factory_and_lazy_argument_registration_evaluate_end_to_end`).
- Duplicate names/alias collisions, invalid arity, or malformed metadata are rejected by the registry at registration.
- Namespacing: use a stable canonical name; aliases/prefixes are metadata (`_xlfn`/`_xlws`, aliases). Host functions must not shadow built-ins unless explicitly intended; collisions fail closed.
- Metadata includes canonical name, arity (including omitted arguments), category, volatility, argument modes (`Value`/`Reference`/`Lazy`/array-aware), array strategy, capability requirements, version/prefix/origin metadata, and docs.
- The binder/function resolver hook (`FunctionResolver`) can classify unknown host/VBA UDF names as user functions instead of emitting `#NAME?`; unresolved names stay `#NAME?` with diagnostics.

## Invocation and arguments

- Arguments arrive as `CallArg` with omitted-vs-missing distinction; use `teburu-calc::helpers` (`arg_value`, `arg_raw`, `arg_number`, `arg_text`, `arg_bool`, `lift_unary`, `value_to_array`, `reference_populated_values`, etc.) for coercion, array lifting, sparse reference iteration, and lazy lambda invocation.
- Lazy/special-form functions can request raw unevaluated arguments (`ArgMode::Lazy`/`Reference`) and evaluate through the context; errors remain Excel `Value::Error` values while engine resource/limit diagnostics stay separate.
- Functions must be pure/deterministic unless marked `Volatility::Volatile`; clock/RNG/locale/capabilities come from injected `CalcEnvironment`/`FunctionContext` (never ambient host state). Capabilities are named and diagnostic-checked when absent.
- Resource limits: fuel/steps, array cells, recursion depth, dynamic passes/regex limits apply to custom functions; return typed `FunctionError`/`EvalError` on limits/invalid args rather than panicking.

## Errors and limits

- Use helpers/`FunctionError` for arity/type/domain failures mapping to Excel `#VALUE!`, `#NUM!`, `#DIV/0!`, `#N/A`, `#NAME?` as appropriate; preserve cell errors as values.
- Never `unwrap`/`expect`/panic on untrusted arguments, arrays, or strings. Enforce input size/step limits in custom code; return diagnostics where possible.
- No ambient I/O, filesystem, network, clock, RNG, locale, environment, or UI access inside custom functions; route through explicit engine capability hooks.

## Native, WASM/JS, and VBA bridges

- **Native Rust:** register directly on `FunctionRegistry`/engine builder; tests exercise closure/factory/lazy/array/error behavior (`crates/teburu-calc/tests/engine.rs`).
- **Browser/WASM:** JS host callbacks are synchronous at the wasm-bindgen boundary (no blocking promises); closure errors/limits map to typed JS errors/outputs, and capability-dependent functions use host bridge providers rather than ambient browser fetch. Results/values transfer as typed JSON/JS values; heavy arrays use batch boundaries (avoid JSON on calculation hot paths where APIs allow).
- **VBA UDFs:** VBA `Function` procedures are callable through the function resolver/bridge with variant conversion and Excel error mapping (`CVErr` ↔ error values); they run under the VBA interpreter sandbox/capability/fuel rules, not as native callbacks.
- **Doc/coverage gate:** custom functions are host-registered and not part of the built-in worksheet-function inventory; if a custom function mirrors a catalog name, inventory/registry consistency checks still apply to built-ins. Document metadata/tests for every shipped function per `docs/functions/DEFINITION-OF-DONE.md`.
