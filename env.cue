package cuenv

import "github.com/cuenv/cuenv/schema"

// Rustup, Cargo and Bun use the developer's toolchains and caches.
// Run in the checkout so build products remain available to later commands.
#cargo: schema.#Task & {
	hermetic: false
	command:  "cargo"
}

#bun: schema.#Task & {
	hermetic: false
	command:  "bun"
	dir: path: "packages/teburu-wasm"
}

#siteBun: schema.#Task & {
	hermetic: false
	command:  "bun"
	dir: path: "packages/site"
}

schema.#Project & {
	name: "teburu"
	config: ci: cuenv: {
		source:  "release"
		version: _cuenvVersion
	}

	tasks: {
		build: #cargo & {
			description: "Build the Rust workspace"
			args:        ["build", "--workspace", "--locked"]
		}
		fmt: #cargo & {
			description: "Check Rust formatting"
			args:        ["fmt", "--all", "--", "--check"]
		}
		lint: #cargo & {
			description: "Run Clippy on all targets and features"
			args:        ["clippy", "--workspace", "--all-targets", "--all-features", "--locked", "--", "-D", "warnings"]
		}
		test: schema.#TaskSequence & [
			#cargo & {args: _nextestArgs},
			#cargo & {args: ["test", "--workspace", "--all-features", "--doc", "--locked"]},
		]
		docs: #cargo & {
			description: "Build Rust documentation and reject warnings"
			env: RUSTDOCFLAGS: "-D warnings"
			args: ["doc", "--workspace", "--all-features", "--no-deps", "--locked"]
		}
		ci: #cargo & {
			description: "Run the full local xtask checks"
			args:        ["run", "--locked", "-p", "xtask", "--", "ci"]
		}
		for action in ["dev", "build", "check"] {
			"site-\(action)": schema.#TaskSequence & [
				#bun & {args: ["install", "--frozen-lockfile"]},
				#bun & {args: ["run", "build:packs", "full"]},
				#siteBun & {args: ["install", "--frozen-lockfile"]},
				#siteBun & {args: ["run", action]},
			]
		}
		wasm: schema.#TaskSequence & [
			#bun & {args: ["install", "--frozen-lockfile"]},
			#bun & {args: ["run", "ci"]},
		]
	}
}
_cuenvVersion: "0.89.0"

_nextestArgs: ["nextest", "run", "--workspace", "--all-features", "--profile", "ci", "--locked"]
