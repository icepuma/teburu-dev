package cuenv

let t = tasks

ci: pipelines: release: #Pipeline & {
	when:        {tag: ["v*"], manual: {dry_run: {description: "Build, verify and attest without publishing", type: "boolean", default: "true"}}}
	concurrency: {group: "release-${{ github.ref }}", cancelInProgress: false}
	provider: github: {name: "Release", file: "release"}
	tasks: [t.verify, t.artifacts, t."github-release", t."publish-crates", t."publish-npm"]
}

tasks: "verify": #Job & {
	command: "cargo"
	args:    ["fmt", "--all", "--", "--check"]
	ci: github: {
		jobName:        "release verification and dry-run gates"
		timeoutMinutes: 60
		permissions:    {contents: "read"}
		checkout:       {fetchDepth: 0}
		steps: before: [_buildEnv,
			_stable & {with: {components: "rustfmt, clippy"}},
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "release-verify"}},
			_nextest,
			_python,
			{name: "Version, tag, license, and source-offer alignment", run: #"""
				TAG=""
				if [ "${GITHUB_REF_TYPE}" = "tag" ]; then TAG="${GITHUB_REF_NAME}"; fi
				if [ -n "$TAG" ]; then
				  python3 scripts/release_artifacts.py check --tag "$TAG"
				else
				  python3 scripts/release_artifacts.py check
				fi
				"""#},
		]
		steps: after: [
			{run: "cargo clippy --workspace --all-targets --all-features --locked -- -D warnings"},
			{run: "cargo nextest run --workspace --all-features --profile ci --locked"},
			{run: "cargo test --workspace --all-features --doc --locked"},
			{run: #"""
				cargo run --locked --package xtask -- deps check
				cargo run --locked --package xtask -- functions check
				cargo run --locked --package teburu-vba --bin vba-inventory -- check
				python3 fixtures/wild/verify_demo_set_1.py
				"""#},
			_deny,
			{name: "Ordered crate publish dry-run (all publishable crates)", run: "cargo publish --dry-run --workspace --locked"},
			{name: "Docs.rs-style rustdoc build", env: {RUSTDOCFLAGS: "-D warnings"}, run: "cargo doc --workspace --all-features --no-deps --locked"},
		]
	}
}

tasks: "artifacts": #Job & {
	dependsOn: [t.verify]
	command:   "bun"
	args:      ["install", "--cwd", "packages/teburu-wasm", "--frozen-lockfile"]
	ci: github: {
		jobName:        "build release artifacts, SBOM, checksums, attestation"
		timeoutMinutes: 60
		permissions:    {contents: "read", "id-token": "write", attestations: "write"}
		checkout:       {fetchDepth: 0}
		steps: before: [_buildEnv,
			_wasmRust,
			{uses: "Swatinem/rust-cache@v2.9.3", with: {key: "release-artifacts"}},
			_wasmPack,
			_python,
			_bun,
			{name: "Install binaryen (wasm-opt)", run: "sudo apt-get update && sudo apt-get install -y binaryen"},
		]
		steps: after: [
			{name: "Build and smoke the WASM/npm package", run: #"""
				bun run build
				bun run verify
				"""#, workingDirectory: "packages/teburu-wasm"},
			{name: "Assemble source archive, npm tarball, SBOM, notices, checksums", run: #"""
				VERSION="$(python3 -c "import json; print(json.load(open('packages/teburu-wasm/package.json'))['version'])")"
				TAG=""
				if [ "${GITHUB_REF_TYPE}" = "tag" ]; then TAG="${GITHUB_REF_NAME}"; fi
				mkdir -p dist
				git archive --format=tar.gz --prefix="teburu-${VERSION}/" -o "dist/teburu-${VERSION}-source.tar.gz" HEAD
				(cd packages/teburu-wasm && bun pm pack --ignore-scripts --destination ../../dist)
				if [ -n "$TAG" ]; then
				  python3 scripts/release_artifacts.py all --output-dir dist --tag "$TAG"
				else
				  python3 scripts/release_artifacts.py all --output-dir dist
				fi
				ls -l dist
				"""#},
			{name: "Attest build provenance for release artifacts", uses: "actions/attest-build-provenance@v4.2.2", with: {"subject-path": "dist/*"}},
			{uses: "actions/upload-artifact@v7.0.2", with: {name: "release-artifacts", path: "dist/", "if-no-files-found": "error"}},
		]
	}
}

tasks: "github-release": #Job & {
	dependsOn: [t.artifacts]
	command:   "python3"
	args:      ["scripts/release_artifacts.py", "check"]
	ci: github: {
		jobName:        "publish GitHub release (non-dry-run tag only)"
		timeoutMinutes: 20
		permissions:    {contents: "write", "id-token": "write", attestations: "write"}
		if:             "github.ref_type == 'tag' && inputs.dry_run != true"
		steps: before: [_buildEnv,
			{uses: "actions/download-artifact@v8.0.2", with: {name: "release-artifacts", path: "dist"}},
		]
		steps: after: [
			{name: "Create GitHub release with checksums, SBOM, notices, provenance", env: {GH_TOKEN: "${{ secrets.GITHUB_TOKEN }}"}, run: #"""
				gh release create "${GITHUB_REF_NAME}" dist/* \
				  --title "Teburu ${GITHUB_REF_NAME}" \
				  --generate-notes \
				  --verify-tag
				"""#},
		]
	}
}

tasks: "publish-crates": #Job & {
	dependsOn: [t.artifacts]
	command:   "python3"
	args:      ["scripts/release_artifacts.py", "check"]
	ci: github: {
		jobName:        "publish crates in dependency order (opt-in)"
		timeoutMinutes: 60
		permissions:    {contents: "read", "id-token": "write"}
		if:             "github.ref_type == 'tag' && inputs.dry_run != true && vars.TEBURU_ENABLE_CRATE_PUBLISH == 'true'"
		steps: before: [_buildEnv,
			_stable,
		]
		steps: after: [
			{name: "Publish crates in documented order", env: {CARGO_REGISTRY_TOKEN: "${{ secrets.CARGO_REGISTRY_TOKEN }}"}, run: #"""
				set -euo pipefail
				for crate in teburu-core teburu-formula teburu-graph teburu-calc teburu-functions teburu-runtime teburu-vba teburu-wire teburu-ooxml teburu-testkit teburu teburu-cli teburu-wasm; do
				  echo "publishing $crate"
				  cargo publish --locked -p "$crate"
				done
				"""#},
		]
	}
}

tasks: "publish-npm": #Job & {
	dependsOn: [t.artifacts]
	command:   "python3"
	args:      ["scripts/release_artifacts.py", "check"]
	ci: github: {
		jobName:        "publish npm package with provenance (opt-in)"
		timeoutMinutes: 30
		permissions:    {contents: "read", "id-token": "write"}
		if:             "github.ref_type == 'tag' && inputs.dry_run != true && vars.TEBURU_ENABLE_NPM_PUBLISH == 'true'"
		steps: before: [_buildEnv,
			_bun,
			{uses: "actions/setup-node@v7.2.0", with: {"node-version": "22", "registry-url": "https://registry.npmjs.org"}},
			{uses: "actions/download-artifact@v8.0.2", with: {name: "release-artifacts", path: "dist"}},
		]
		steps: after: [
			{name: "Publish tarball with provenance", env: {NODE_AUTH_TOKEN: "${{ secrets.NPM_TOKEN }}"}, run: "npm publish dist/teburu-wasm-*.tgz --provenance --access public"},
			{name: "Post-publish registry smoke", run: #"""
				VERSION="$(python3 -c "import json; print(json.load(open('packages/teburu-wasm/package.json'))['version'])")"
				bun packages/teburu-wasm/scripts/registry-smoke.ts "$VERSION"
				"""#},
			{name: "Record rollback note", run: #"""
				echo "If post-publish smoke fails, deprecate/unpublish per docs/RELEASE.md rollback procedure and publish a patch release." >> "$GITHUB_STEP_SUMMARY"
				"""#},
		]
	}
}
