package cuenv

import "github.com/cuenv/cuenv/schema"

ci: {
	providers: ["github"]
	provider: github: {
		token:                false
		requirePinnedActions: true
		checkout:             {persistCredentials: false, fetchDepth: 1}
		pins: {
			"EmbarkStudios/cargo-deny-action": {ref: "bb119f768ea239e765aeaef5769558d4f21213aa", tag: "v2.1.5"}
			"Swatinem/rust-cache":             {ref: "d1527c8f67ef9af357290475d4af4b0fab8f12e0", tag: "v2.9.3"}
			"actions/attest-build-provenance": {ref: "4d101475d8b20a2381f78447822ac1eab6504dd8", tag: "v4.2.2"}
			"actions/checkout":                {ref: "3d3c42e5aac5ba805825da76410c181273ba90b1", tag: "v7.0.1"}
			"actions/download-artifact":       {ref: "9000827ccba6bdab643e8b6fd33ac0654aef8333", tag: "v8.0.2"}
			"actions/setup-node":              {ref: "8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce", tag: "v7.2.0"}
			"actions/setup-python":            {ref: "6d4fd22b20465ccc0f7354476588e8df7c9ca0e0", tag: "v7.1.0"}
			"actions/upload-artifact":         {ref: "cf430e030ddbb5b0abf93d22962f4752f3646cd9", tag: "v7.0.2"}
			"dtolnay/rust-toolchain":          {ref: "e3de266d830a87de7ef0d2a8fd0427848d6e58f1"}
			"oven-sh/setup-bun":               {ref: "0c5077e51419868618aeaa5fe8019c62421857d6", tag: "v2.2.0"}
			"rust-lang/crates-io-auth-action": {ref: "3268eb413133e2960fa4ae0e963ca76380c54cd9", tag: "v1.0.6"}
			"taiki-e/install-action":          {ref: "062d82859d20a0f57c83c675991076a8024f2d02", tag: "v2.91.1"}

		}
	}
}

// Keep build settings on the runner, including the setup and verification steps.
_buildEnv: {
	name:  "Set Cargo build options"
	shell: "bash"
	run: """
		{
		  echo "CARGO_TERM_COLOR=always"
		  echo "CARGO_INCREMENTAL=0"
		  echo "RUST_BACKTRACE=1"
		} >> "$GITHUB_ENV"
		"""
}

#Job: schema.#Task & {
	hermetic: false
	ci: github: execution: "direct"
}

#Pipeline: schema.#Pipeline & {
	mode:        "expanded"
	derivePaths: false
}

// cargo-deny defaults to "check". Pass its checks as command arguments.
_deny:     {uses: "EmbarkStudios/cargo-deny-action@v2.1.5", with: {"command-arguments": "bans licenses sources advisories"}}
_rust:     {uses: "dtolnay/rust-toolchain@" + ci.provider.github.pins["dtolnay/rust-toolchain"].ref}
_stable:   _rust & {with: toolchain: "1.100.1"}
_wasmRust: _stable & {with: targets: "wasm32-unknown-unknown"}
_python:   {uses: "actions/setup-python@v7.1.0", with: "python-version": "3.12"}
_bun:      {uses: "oven-sh/setup-bun@v2.2.0", with: "bun-version": "1.4.5"}
_wasmPack: {uses: "taiki-e/install-action@v2.91.1", with: tool: "wasm-pack@0.15.0"}
_nextest:  {uses: "taiki-e/install-action@v2.91.1", with: tool: "nextest"}

_rustCache: {uses: "Swatinem/rust-cache@v2.9.3"}
_binaryen:  {name: "Install binaryen (wasm-opt)", run: "sudo apt-get update && sudo apt-get install -y binaryen"}
_testProfile: {
	name:  "Omit test debug symbols"
	shell: "bash"
	run:   "echo 'CARGO_PROFILE_TEST_DEBUG=0' >> \"$GITHUB_ENV\""
}
