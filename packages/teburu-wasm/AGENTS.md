# AGENTS.md — `@teburu/wasm` package

Scope: `packages/teburu-wasm` and the Rust crate `crates/teburu-wasm`. The root [AGENTS.md](../../AGENTS.md) still applies for project-wide rules.

## Layout

- `index.ts`, `worker.ts`, `schema.generated.d.ts`: TypeScript sources/declarations for the package entry points.
- `index.js`, `worker.js`, `index.d.ts`, `worker.d.ts`: generated build outputs checked into the package for publishing; regenerate with `bun run build` rather than editing by hand.
- `scripts/`: build, feature-pack, smoke, pack, bundler, reproducibility, browser e2e, and browser benchmark scripts.
- `tests/`: TypeScript tests and fixtures.
- `pkg*/`: generated WASM packs (`pkg` full, `pkg-core`, `pkg-functions`, `pkg-runtime`); do not edit generated files.
- `crates/teburu-wasm`: Rust WASM bindings and fixtures.

## Commands

```bash
cd packages/teburu-wasm
bun install --frozen-lockfile
bun run ci          # build:packs + typecheck + smoke/worker/pack/bundler/repro checks
bun run build       # default full pack
bun run typecheck
bun test
bun run test:pack
bun run test:bundler
bun run test:repro
bun run test:e2e    # Playwright; requires Chromium/Chrome
bun run bench:browser -- --check
```

Run `bun run ci` for any change that affects the package or `crates/teburu-wasm`. Run `bun run test:e2e` when the browser facade, Worker protocol, or demo changes if Chromium is available; report it if not.

## Rules

- Use Bun 1.4.5 and keep tooling in TypeScript/Bun. Use npm only for `npm publish --provenance` in release automation.
- Keep `package.json` `files` allowlist, AGPL-3.0-or-later metadata, `LICENSE`, and the repository/source-offer URL intact.
- Keep TypeScript strict. Update `schema.generated.d.ts` through `python3 scripts/schema_check.py write-ts` when JSON Schemas change, not manually.
- Generated outputs (`index.js`, `worker.js`, `*.d.ts`, `pkg*/`) must stay in sync with sources; do not hand-edit generated artifacts.
- WASM builds must stay reproducible (`bun run test:repro` compares two build hashes) and within size baselines (`cargo run --locked -p xtask -- wasm size --check` from the repository root).
- Update the package [README.md](README.md) and [docs/WASM.md](../../docs/WASM.md) when public API, build commands, or package contents change.
