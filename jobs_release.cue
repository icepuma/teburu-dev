package cuenv

let t = tasks

// Release builds are part of the required CI check on the PR.
_isRelease: "contains(fromJSON(needs.changes.outputs.plan), 'release')"

tasks: "release-cli": #Job & {
	dependsOn: [t.changes]
	command:   "cargo"
	args:      ["build", "--release", "--locked", "-p", "teburu-cli", "--bin", "teburu", "--target", "${{ matrix.target }}", "--target-dir", "target"]
	ci: github: {
		if:      _isRelease
		jobName: "Release CLI (${{ matrix.target }})"
		permissions: contents: "read"
		timeoutMinutes: 45
		matrix: {
			failFast: false
			runsOn:   "${{ matrix.os }}"
			include: [
				{os: "ubuntu-24.04", target: "x86_64-unknown-linux-musl"},
				{os: "ubuntu-24.04-arm", target: "aarch64-unknown-linux-musl"},
				{os: "macos-15-intel", target: "x86_64-apple-darwin"},
				{os: "macos-15", target: "aarch64-apple-darwin"},
				{os: "windows-2025", target: "x86_64-pc-windows-msvc"},
				{os: "windows-11-arm", target: "aarch64-pc-windows-msvc"},
			]
		}
		steps: before: [
			_buildEnv, _stable & {with: targets: "${{ matrix.target }}"}, _python,
			{if: "runner.os == 'Linux'", run: "sudo apt-get update && sudo apt-get install -y musl-tools"},
		]
		steps: after: [
			{name: "Test extracted CLI", run: "python scripts/release_cli.py ${{ matrix.target }}"},
			_upload & {with: {name: "candidate-${{ matrix.target }}", path: "dist/"}},
		]
	}
}

tasks: "release-packages": #Job & {
	dependsOn: [t.changes]
	command:   "cargo"
	args:      ["publish", "--dry-run", "--workspace", "--locked", "--target-dir", "target"]
	ci: github: {
		if:      _isRelease
		jobName: "Check Rust packages without uploading"
		permissions: contents: "read"
		timeoutMinutes: 60
		checkout: fetchDepth: 0
		steps: before: [_buildEnv, _stable, _python,
			{run: "python3 fixtures/wild/verify_demo_set_1.py"},
		]
		steps: after: [
			{name: "Check crate names and packaged manifests", run: "python3 scripts/release_crates.py check"},
			_upload & {with: {name: "candidate-crates", path: "target/package/tmp-registry/*.crate"}},
			{name: "Check release documentation", env: {RUSTDOCFLAGS: "-D warnings"}, run: "cargo doc --workspace --all-features --no-deps --locked"},
		]
	}
}

tasks: "release-artifacts": #Job & {
	dependsOn: [t.changes, t."release-cli", t."release-packages", t."wasm-package"]
	command:   "python3"
	args:      ["scripts/release.py", "assemble"]
	ci: github: {
		if:      _isRelease
		jobName: "Assemble tested release files"
		permissions: contents: "read"
		timeoutMinutes: 20
		outputs:        ["artifact"]
		steps: before: [
			_python, _stable,
			_download & {with: {pattern: "candidate-*", "merge-multiple": "true", path: "dist"}},
			{run: "cp LICENSE packages/teburu-wasm/LICENSE"},
		]
		steps: after: [
			{uses: "actions/upload-artifact@v7.0.2", with: {
				name:                "${{ steps.release-artifacts.outputs.artifact }}"
				path:                "dist/"
				"if-no-files-found": "error"
				overwrite:           "true"
			}},
		]
	}
}

// Only the merged commit can publish. No build steps run with write access.
ci: pipelines: release: #Pipeline & {
	when: {
		pullRequest: {branches: ["main"], types: ["closed"]}
		manual: pr: {description: "Merged release PR for crates.io", type: "string", required: true}
	}
	concurrency: {group: "publish-${{ github.event_name }}-${{ github.event.pull_request.number || inputs.pr }}", cancelInProgress: false}
	provider: github: {name: "Publish", file: "release"}
	tasks: [t.publish, t."publish-crates"]
}

_publishNpm: "vars.TEBURU_ENABLE_NPM_PUBLISH == 'true'"

tasks: publish: #Job & {
	command: "python3"
	args:    ["scripts/release.py", "restore"]
	env: GH_TOKEN: "${{ secrets.GITHUB_TOKEN }}"
	ci: github: {
		if: "github.event_name == 'pull_request' && github.event.pull_request.merged == true && github.event.pull_request.head.repo.full_name == github.repository && startsWith(github.head_ref, 'release/')"
		checkout: ref: "${{ github.event.pull_request.merge_commit_sha }}"
		jobName:        "Publish verified release PR artifacts"
		permissions:    {actions: "write", contents: "write", "id-token": "write", attestations: "write"}
		timeoutMinutes: 30
		outputs:        ["tag"]
		steps: before: [_python]
		steps: after: [
			{name: "Attest verified release files", uses: "actions/attest-build-provenance@v4.2.2", with: {"subject-path": "dist/*"}},
			{name: "Create tag and GitHub release", env: {
				GH_TOKEN: "${{ secrets.GITHUB_TOKEN }}"
				TAG:      "${{ steps.publish.outputs.tag }}"
			}, run: #"""
				gh api --method POST "repos/$GITHUB_REPOSITORY/git/refs" -f ref="refs/tags/$TAG" -f sha="$(git rev-parse HEAD)"
				gh release create "$TAG" dist/* --verify-tag \
				  --title "Teburu $TAG" --generate-notes \
				  --notes "Desktop Excel and VBA acceptance tests remain unexecuted. See docs/UNVERIFIED-PARITY.md in the source archive."
				"""#},
			{name: "Start crates.io publication on main"
				if:   "vars.TEBURU_ENABLE_CRATE_PUBLISH == 'true'"
				env: GH_TOKEN: "${{ secrets.GITHUB_TOKEN }}"
				run: "gh workflow run release.yml --ref main -f pr=${{ github.event.pull_request.number }}"
			},
			_bun & {if: _publishNpm},
			{if: _publishNpm, uses: "actions/setup-node@v7.2.0", with: {"node-version": "24", "registry-url": "https://registry.npmjs.org"}},
			{if: _publishNpm, name: "Publish the tested npm tarball", env: {NODE_AUTH_TOKEN: "${{ secrets.NPM_TOKEN }}"}, run: "npm publish dist/teburu-wasm-*.tgz --ignore-scripts --provenance --access public"},
			{if: _publishNpm, name: "Check published npm package", env: {TAG: "${{ steps.publish.outputs.tag }}"}, run: #"bun packages/teburu-wasm/scripts/registry-smoke.ts "${TAG#v}""#},
		]
	}
}

// Rerun this job independently after a partial registry upload.
tasks: "publish-crates": #Job & {

	command: "python3"
	args:    ["scripts/release.py", "restore-crates"]
	env: GH_TOKEN: "${{ secrets.GITHUB_TOKEN }}"
	ci: github: {
		if:             "github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' && vars.TEBURU_ENABLE_CRATE_PUBLISH == 'true'"
		environment:    "crates-io"
		outputs:        ["tag"]
		jobName:        "Publish verified Cargo archives"
		permissions:    {actions: "read", "pull-requests": "read", contents: "read", "id-token": "write"}
		timeoutMinutes: 180
		steps: before: [_python]
		steps: after: [
			{if:   "steps.publish-crates.outputs.tag == 'v0.1.0'"
				name: "Publish first versions"
				env: CARGO_REGISTRY_TOKEN: "${{ secrets.CRATES_IO_BOOTSTRAP_TOKEN }}"
				run: "python3 scripts/release_crates.py publish"
			},
			{if: "steps.publish-crates.outputs.tag != 'v0.1.0'", id: "auth", uses: "rust-lang/crates-io-auth-action@v1.0.6"},
			{if:   "steps.publish-crates.outputs.tag != 'v0.1.0'"
				name: "Publish with trusted publishing"
				env: CARGO_REGISTRY_TOKEN: "${{ steps.auth.outputs.token }}"
				run: "python3 scripts/release_crates.py publish"
			},
		]
	}
}
