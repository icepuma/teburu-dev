package cuenv

let t = tasks

ci: pipelines: site: #Pipeline & {
	when:        {branch: ["main"], manual: true}
	concurrency: {group: "teburu-dev-production", cancelInProgress: false}
	provider: github: {name: "Deploy teburu.dev", file: "site"}
	tasks: [t."site-production"]
}

tasks: "site-production": #Job & {
	command: "bun"
	args:    ["run", "--cwd", "packages/site", "check"]
	ci: github: {
		if:             "github.ref == 'refs/heads/main' && (github.event_name == 'push' || github.event_name == 'workflow_dispatch')"
		jobName:        "Check and publish teburu.dev"
		timeoutMinutes: 45
		permissions: contents: "read"
		steps: before: [
			_buildEnv, _wasmRust, _wasmPack, _binaryen, _bun, _installBunDeps,
			{run: "bun run build:packs full", workingDirectory: "packages/teburu-wasm"},
			_siteNode, _siteInstall,
			{run: "bunx playwright install --with-deps chromium", workingDirectory: "packages/site"},
		]
		steps: after: [{
			name:             "Publish the tested site"
			workingDirectory: "packages/site"
			run:              "bunx --no-install cf deploy ./dist"
			env: {
				CLOUDFLARE_API_TOKEN:  "${{ secrets.CLOUDFLARE_API_TOKEN }}"
				CLOUDFLARE_ACCOUNT_ID: "${{ secrets.CLOUDFLARE_ACCOUNT_ID }}"
			}
		}]
	}
}

_siteNode:    {uses: "actions/setup-node@v7.2.0", with: "node-version": "24"}
_siteInstall: {run: "bun install --frozen-lockfile", workingDirectory: "packages/site"}
