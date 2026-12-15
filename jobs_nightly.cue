package cuenv

let t = tasks

ci: pipelines: nightly: #Pipeline & {
	when:        {scheduled: "17 3 * * *", manual: true}
	concurrency: {group: "nightly-${{ github.workflow }}-${{ github.ref }}", cancelInProgress: true}
	provider: github: {name: "Nightly", file: "nightly"}
	tasks: [t.miri, t.sanitizers, t.fuzz, t.benchmarks, t."browser-bench", t."conformance-wild"]
}

tasks: "miri": #Job & {
	command: "cargo"
	args:    ["+nightly", "miri", "test", "-p", "teburu-core", "--locked"]
	env:     {MIRIFLAGS: "-Zmiri-disable-isolation"}
	ci: github: {
		jobName:        "miri (safe core/formula/runtime/vba)"
		timeoutMinutes: 90
		permissions:    {contents: "read"}
		steps: before: [_buildEnv,
			_rust & {with: {toolchain: "nightly", components: "miri"}},
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "nightly-miri"}},
		]
		steps: after: [
			{name: "Run Miri on safe core/formula/runtime/VBA crates", env: {MIRIFLAGS: "-Zmiri-disable-isolation"}, run: #"""
				cargo +nightly miri test -p teburu-formula --locked
				cargo +nightly miri test -p teburu-runtime --lib --locked
				cargo +nightly miri test -p teburu-vba --lib --locked
				"""#},
		]
	}
}

tasks: "sanitizers": #Job & {
	command: "cargo"
	args:    ["+nightly", "test", "-Zbuild-std", "--target", "x86_64-unknown-linux-gnu", "--locked", "-p", "teburu-core", "-p", "teburu-formula", "-p", "teburu-graph", "-p", "teburu-calc", "-p", "teburu-runtime", "-p", "teburu-vba", "-p", "teburu-ooxml", "-p", "teburu-wire", "--lib", "--tests"]
	env:     {RUSTFLAGS: "-Zsanitizer=address -C overflow-checks=on", ASAN_OPTIONS: "detect_leaks=0:halt_on_error=1:abort_on_error=1:detect_stack_use_after_return=1"}
	ci: github: {
		jobName:        "sanitizer (ASan + overflow checks)"
		timeoutMinutes: 120
		permissions:    {contents: "read"}
		steps: before: [_buildEnv,
			_rust & {with: {toolchain: "nightly", components: "rust-src"}},
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "nightly-sanitizers"}},
		]
	}
}

tasks: "fuzz": #Job & {
	command: "bash"
	args:    ["scripts/seed_fuzz_corpus.sh"]
	ci: github: {
		jobName:        "coverage-guided fuzz (cargo-fuzz)"
		timeoutMinutes: 120
		permissions:    {contents: "read"}
		steps: before: [_buildEnv,
			_rust & {with: {toolchain: "nightly"}},
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "nightly-cargo-fuzz"}},
			{name: "Install cargo-fuzz", run: "cargo install cargo-fuzz --version 0.13.2 --locked"},
		]
		steps: after: [
			{name: "Run bounded fuzz campaign per target", env: {RUSTUP_TOOLCHAIN: "nightly"}, run: #"""
				for target in ooxml_import ooxml_emit formula_parse formula_eval runtime_manifest runtime_protocol bundle_json bundle_zip bundle_ndjson vba_project vba_source vba_runtime vba_wire; do
				  echo "::group::fuzz $target"
				  cargo fuzz run "$target" -- -max_total_time=120 -rss_limit_mb=2048 -timeout=10
				  echo "::endgroup::"
				done
				"""#},
			{uses: "actions/upload-artifact@v7.0.2", if: "always()", with: {name: "fuzz-artifacts", path: "fuzz/artifacts", "if-no-files-found": "ignore"}},
		]
	}
}

tasks: "benchmarks": #Job & {
	command: "cargo"
	args:    ["run", "--locked", "--profile", "bench", "--package", "xtask", "--", "bench", "--full", "--check", "--output", "nightly-bench.json"]
	ci: github: {
		jobName:        "full benchmark regression run"
		timeoutMinutes: 60
		permissions:    {contents: "read"}
		steps: before: [_buildEnv,
			_stable,
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "nightly-bench"}},
		]
		steps: after: [
			{uses: "actions/upload-artifact@v7.0.2", with: {name: "nightly-bench-results", path: "nightly-bench.json", "if-no-files-found": "error"}},
		]
	}
}

tasks: "browser-bench": #Job & {
	command: "bun"
	args:    ["run", "--cwd", "packages/teburu-wasm", "build"]
	ci: github: {
		jobName:        "browser/WASM timing regression"
		timeoutMinutes: 60
		permissions:    {contents: "read"}
		steps: before: [_buildEnv,
			_wasmRust,
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "nightly-browser-bench"}},
			_wasmPack,
			{name: "Install binaryen (wasm-opt)", run: "sudo apt-get update && sudo apt-get install -y binaryen"},
			_bun,
			{name: "Install Bun dev dependencies and Chromium", run: #"""
				bun install --frozen-lockfile
				bunx playwright install --with-deps chromium
				"""#, workingDirectory: "packages/teburu-wasm"},
		]
		steps: after: [
			{name: "Browser/Worker timing check against baseline", env: {PLAYWRIGHT_CHANNEL: ""}, run: "bun run bench:browser -- --iterations 5 --check --output ../../browser-bench-nightly.json", workingDirectory: "packages/teburu-wasm"},
			{uses: "actions/upload-artifact@v7.0.2", with: {name: "nightly-browser-bench-results", path: "browser-bench-nightly.json", "if-no-files-found": "error"}},
		]
	}
}

tasks: "conformance-wild": #Job & {
	command: "python3"
	args:    ["fixtures/wild/verify_demo_set_1.py"]
	ci: github: {
		jobName:        "conformance, wild corpus, fuzz smoke and security"
		timeoutMinutes: 60
		permissions:    {contents: "read"}
		steps: before: [_buildEnv,
			_stable,
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "nightly-conformance"}},
			_python,
			_nextest,
			_deny,
		]
		steps: after: [
			{name: "Dependency-direction, function, conformance, and VBA coverage gates", run: #"""
				cargo run --locked --package xtask -- deps check
				cargo run --locked --package xtask -- functions check
				cargo run --locked --package xtask -- conformance check
				cargo run --locked --package xtask -- stress check
				cargo run --locked --package teburu-vba --bin vba-inventory -- check
				"""#},
			{name: "Conformance, wild corpus, properties and limits", run: "cargo nextest run --workspace --all-features --locked --profile ci -E 'test(/fuzz|property|malformed|adversarial|limit|exhaust|quota|torture/) | (package(teburu-ooxml) & binary(matrix_conformance)) | (package(teburu-testkit) & binary(wild_corpus)) | (package(teburu) & (binary(e2e_scenarios) | binary(stress_campaign)))'"},
		]
	}
}
