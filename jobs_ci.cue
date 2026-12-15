package cuenv

let t = tasks

ci: pipelines: ci: #Pipeline & {
	when:        {branch: ["main"], pullRequest: {branches: ["**"]}, manual: true, mergeGroup: true}
	concurrency: {group: "ci-${{ github.workflow }}-${{ github.ref }}", cancelInProgress: true}
	provider: github: {name: "CI", file: "ci"}
	tasks: [t.changes, t.validation, t.nextest, t."bench-smoke", t.msrv, t.clippy, t.coverage, t."feature-matrix", t."api-semver", t.checks]
}

tasks: changes: #Job & {
	command: "python3"
	args:    ["scripts/ci_changes.py"]
	ci: github: {
		permissions: contents: "read"
		timeoutMinutes: 5
		checkout: fetchDepth: 2
		outputs: ["plan"]
		steps: before: [
			{
				name: "Install cuenv"
				env: {
					CUENV_VERSION: _cuenvVersion
					CUENV_SHA256:  "f5fa749f39d1da773adff50c2adb46a2f7cf6e7f092df21db0fee10e76eafa45"
				}
				run: #"""
					cd "$RUNNER_TEMP"
					curl -fsSL --retry 3 "https://github.com/cuenv/cuenv/releases/download/$CUENV_VERSION/cuenv-linux-x64" -o cuenv
					echo "$CUENV_SHA256  cuenv" | sha256sum --check
					install -D -m 755 cuenv "$RUNNER_TEMP/bin/cuenv"
					echo "$RUNNER_TEMP/bin" >> "$GITHUB_PATH"
					"""#
			},
			{name: "Check generated workflows", run: "cuenv sync ci --check"},
			{run: "python3 -m unittest discover -s scripts -p test_ci_changes.py"},
		]
	}
}

tasks: checks: #Job & {
	dependsOn: [t.changes, t.validation, t.nextest, t."bench-smoke", t.msrv, t.clippy, t.coverage, t."feature-matrix", t."api-semver"]
	command:   "python3"
	args:      ["scripts/ci_changes.py", "--check"]
	env: JOB_RESULTS: "${{ toJSON(needs) }}"
	ci: github:       {jobName: "Teburu CI", permissions: contents: "read", timeoutMinutes: 5, if: "always()"}
}

// These checks use the same host xtask. Build it once, including for browser-only changes.
let metadata = "contains(fromJSON(needs.changes.outputs.plan), 'metadata')"
let browser = "contains(fromJSON(needs.changes.outputs.plan), 'wasm-package')"

tasks: validation: #Job & {
	dependsOn: [t.changes]
	command:   "cargo"
	args:      ["build", "--locked", "-p", "xtask"]
	ci: github: {
		jobName:        "Repository and browser checks"
		timeoutMinutes: 75
		permissions: contents: "read"
		if: "\(metadata) || \(browser)"
		steps: before: [
			_buildEnv,
			_stable & {with: components: "rustfmt"},
			{if: browser, run: "rustup target add wasm32-unknown-unknown"},
			{uses: "Swatinem/rust-cache@v2.9.3", with: key: "validation"},
			_python,
			{if: metadata, run: "cargo fmt --all -- --check"},
		]
		steps: after: [
			{name: "Check release metadata", run: "python3 scripts/release_artifacts.py check"},
			for step in _metadataSteps {step & {if: metadata}},
			for step in _browserSteps {step & {if: browser}},
		]
	}
}

_metadataSteps: [
	{name: "Check workspace dependency rules", run: "target/debug/xtask deps check"},
	{name: "Check worksheet-function inventory and dashboard", run: "target/debug/xtask functions check"},
	{name: "Check synthetic conformance evidence and parity-register coverage", run: "target/debug/xtask conformance check"},
	{name: "Check stress-campaign evidence and wild-corpus counts", run: "target/debug/xtask stress check"},
	{name: "Check VBA coverage inventories and dashboards", run: "cargo run --locked --package teburu-vba --bin vba-inventory -- check"},
	{name: "Check schema docs, JSON Schemas, and TypeScript codegen", run: "target/debug/xtask schema check"},
	{name: "Check dependency duplicates and license metadata", run: "python3 scripts/dependency_review.py"},
	_deny,
	{name: "Verify AGPL license metadata and file for Cargo and npm", run: #"""
		grep -q 'license = "AGPL-3.0-or-later"' Cargo.toml
		test -s LICENSE
		"""#},
	{run: "python3 -B fixtures/wild/test_fetch_demo_set_1.py"},
	{run: "python3 -m py_compile fixtures/wild/fetch_demo_set_1.py fixtures/wild/verify_demo_set_1.py"},
	{run: "target/debug/xtask fixtures verify"},
	{run: "target/debug/xtask wild verify"},
	{name: "Quick benchmark smoke (sanity digests + noise-aware thresholds)", run: "target/debug/xtask bench --quick --check"},
]

_browserSteps: [
	_wasmPack,
	{name: "Install binaryen (wasm-opt) and brotli", run: "sudo apt-get update && sudo apt-get install -y binaryen brotli"},
	_bun,
	{name: "Install Bun dev dependencies", run: "bun install --frozen-lockfile", workingDirectory: "packages/teburu-wasm"},
	{name: "Build feature packs and verify package", run: "bun run ci", workingDirectory: "packages/teburu-wasm"},

	{name: "Verify npm package AGPL license copy", run: #"""
		test -s packages/teburu-wasm/LICENSE
		cmp LICENSE packages/teburu-wasm/LICENSE
		"""#},
	{name: "Check WASM package sizes", run: "target/debug/xtask wasm size --check"},
	{name: "Playwright browser e2e", run: #"""
		bunx playwright install --with-deps chromium
		bun run test:e2e
		"""#, workingDirectory: "packages/teburu-wasm"},
	{name: "wasm-bindgen boundary tests (Node)", run: "wasm-pack test --node crates/teburu-wasm --locked"},
]

tasks: "nextest": #Job & {
	dependsOn: [t.changes]
	command:   "cargo"
	args:      ["nextest", "run", "--workspace", "--all-features", "--profile", "ci", "--locked"]
	ci: github: {
		jobName:        "nextest (${{ matrix.os }})"
		timeoutMinutes: 45
		permissions:    {contents: "read"}
		matrix:         {include: [{"os": "ubuntu-latest"}, {"os": "macos-latest"}, {"os": "windows-latest"}], failFast: false, runsOn: "${{ matrix.os }}"}
		if:             "contains(fromJSON(needs.changes.outputs.plan), 'nextest')"
		steps: before: [_buildEnv,
			_stable,
			{uses: "Swatinem/rust-cache@v2.9.3"},
			_nextest,
		]
		steps: after: [
			{name: "Run doctests", run: "cargo test --workspace --all-features --doc --locked"},
		]
	}
}

tasks: "bench-smoke": #Job & {
	dependsOn: [t.changes]
	command:   "cargo"
	args:      ["bench", "--locked", "-p", "teburu-bench", "--bench", "criterion_benches", "--", "--test"]
	ci: github: {
		jobName:        "Criterion smoke"
		timeoutMinutes: 45
		permissions:    {contents: "read"}
		if:             "contains(fromJSON(needs.changes.outputs.plan), 'bench-smoke')"
		steps: before: [_buildEnv,
			_stable,
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "bench-smoke"}},
		]
	}
}

tasks: "msrv": #Job & {
	dependsOn: [t.changes]
	command:   "cargo"
	args:      ["nextest", "run", "--workspace", "--all-features", "--profile", "ci", "--locked"]
	ci: github: {
		jobName:        "msrv (1.89.0)"
		timeoutMinutes: 45
		permissions:    {contents: "read"}
		if:             "contains(fromJSON(needs.changes.outputs.plan), 'msrv')"
		steps: before: [_buildEnv,
			{run: "echo \"RUSTUP_TOOLCHAIN=1.89.0\" >> \"$GITHUB_ENV\""},
			_rust & {with: {toolchain: "1.89.0"}},
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "msrv-1.89.0"}},
			_nextest,
			{name: "Confirm active Rust toolchain is 1.89.0", run: "rustc --version | grep '^rustc 1.89\\.0 '"},
		]
	}
}

tasks: "clippy": #Job & {
	command:   t.lint.command
	args:      t.lint.args
	dependsOn: [t.changes]
	ci: github: {
		jobName:        "Clippy and rustdoc"
		timeoutMinutes: 45
		permissions:    {contents: "read"}
		if:             "contains(fromJSON(needs.changes.outputs.plan), 'clippy')"
		steps: before: [_buildEnv,
			_stable & {with: {components: "clippy"}},
			{uses: "Swatinem/rust-cache@v2.9.3"},
		]
		steps: after: [
			{run: "cargo doc --workspace --all-features --no-deps --locked", env: {RUSTDOCFLAGS: "-D warnings"}},
		]
	}
}

tasks: "coverage": #Job & {
	dependsOn: [t.changes]
	command:   "cargo"
	args:      ["llvm-cov", "nextest", "--workspace", "--all-features", "--locked", "--lcov", "--output-path", "lcov.info"]
	ci: github: {
		jobName:        "coverage (nextest)"
		timeoutMinutes: 45
		permissions:    {contents: "read"}
		if:             "contains(fromJSON(needs.changes.outputs.plan), 'coverage')"
		steps: before: [_buildEnv,
			_stable & {with: {components: "llvm-tools-preview"}},
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "coverage"}},
			{uses: "taiki-e/install-action@v2.91.1", with: {tool: "cargo-llvm-cov,nextest"}},
		]
		steps: after: [
			{name: "Enforce critical-crate coverage thresholds and ratchet", run: "python3 scripts/coverage_gate.py --lcov lcov.info --baseline docs/coverage/baseline.json --markdown coverage-summary.md"},
			{uses: "actions/upload-artifact@v7.0.2", with: {name: "coverage-lcov", path: #"""
				lcov.info
				coverage-summary.md
				"""#, "if-no-files-found": "error"}},
		]
	}
}

tasks: "feature-matrix": #Job & {
	dependsOn: [t.changes]
	command:   "cargo"
	args:      ["check", "--workspace", "--all-features", "--locked", "--target", "wasm32-unknown-unknown"]
	ci: github: {
		jobName:        "feature combinations and wasm32"
		timeoutMinutes: 60
		permissions:    {contents: "read"}
		if:             "contains(fromJSON(needs.changes.outputs.plan), 'feature-matrix')"
		steps: before: [_buildEnv,
			_wasmRust,
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "feature-matrix"}},
			{uses: "taiki-e/install-action@v2.91.1", with: {tool: "cargo-hack"}},
		]
		steps: after: [
			{name: "Facade feature-pack trimmed and full checks", run: #"""
				cargo check --locked -p teburu --lib --no-default-features --features logical
				cargo check --locked -p teburu --lib --no-default-features --features "logical,math,text"
				cargo check --locked -p teburu --all-features
				"""#},
			{name: "Feature-powerset and feature-matrix builds", run: "bash scripts/feature_powerset.sh"},
		]
	}
}

tasks: "api-semver": #Job & {
	dependsOn: [t.changes]
	command:   "bash"
	args:      ["scripts/semver_gate.sh"]
	env:       {PUBLIC_API_TOOLCHAIN: "nightly-2026-12-14"}
	ci: github: {
		jobName:        "public API snapshot + semver gate"
		timeoutMinutes: 45
		permissions:    {contents: "read"}
		checkout:       {fetchDepth: 0}
		if:             "contains(fromJSON(needs.changes.outputs.plan), 'api-semver')"
		steps: before: [_buildEnv,
			_stable,
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "api-semver"}},
			{name: "Install pinned nightly toolchain for rustdoc JSON", run: "rustup toolchain install nightly-2026-12-14 --profile minimal"},
			{uses: "taiki-e/install-action@v2.91.1", with: {tool: "cargo-public-api@0.53.0,cargo-semver-checks@0.52.0"}},
		]
		steps: after: [
			{uses: "actions/upload-artifact@v7.0.2", with: {name: "public-api-snapshot", path: "target/public-api/public-api.txt", "if-no-files-found": "error"}},
		]
	}
}
