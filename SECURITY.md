# Security Policy

## Supported versions

Teburu is **pre-1.0** and under active development. Security fixes are made on the `main` branch and, once releases exist, on the latest published pre-1.0 release line. Older pre-release snapshots, forks, and unmaintained branches are not supported.

## Reporting a vulnerability

**Do not open a public issue, discussion, or pull request for a vulnerability.**

Report privately through GitHub’s **private vulnerability reporting** for this repository:

<https://github.com/icepuma/teburu-dev/security/advisories/new>

(On GitHub, this is also available from the repository’s **Security** tab → **Report a vulnerability**.)

Please include:

- affected component/crate and version or commit;
- a description of the issue and its impact;
- minimal reproduction steps or a proof-of-concept input (workbook, formula, macro project, bundle, manifest, or capability setup);
- any known mitigations or related checklist items.

Do **not** attach real confidential workbooks, personal data, or live credentials. Sanitize samples or describe how to construct them synthetically.

## Coordinated disclosure

We will acknowledge your report as promptly as we can, investigate, and keep you updated on remediation and a disclosure timeline. Please give us a reasonable opportunity to fix the issue before public disclosure. Once a fix or mitigation is available we will coordinate disclosure and credit unless you prefer to remain anonymous. By default, use GitHub’s private advisory workflow for communication.

## Scope

In scope:

- **VBA sandbox and capability escapes:** bypassing read-only `vbaProject.bin`, auto-running macros, escaping the VFS root (path traversal, device paths, symlink/root confusion), bypassing network transport allowlists/limits, spawning processes/shell, registry or arbitrary COM/ActiveX access, UI automation, or reaching ambient filesystem/network/environment/clipboard.
- **Resource exhaustion and denial of service:** ZIP/OPC bombs, XML DTD/entity/expansion bombs, deeply nested or oversized XML, formula/AST bombs, huge ranges/arrays, recursive lambdas, regex complexity, VBA infinite loops/allocation/recursion, event re-entrancy, and unbounded input-request/capability state.
- **Input and parsing vulnerabilities:** malicious OOXML parts, corrupt ZIP/ZIP64/data descriptors, duplicate or path-traversal entries, malformed `.xlsm`/CFB/MS-OVBA projects, hostile bundles/blobs, malformed binding manifests and input/capability responses; panics, hangs, or unbounded memory on untrusted input.
- **Lossless/fidelity safety:** silent dropping or corruption of workbook parts/XML, signature/encryption protection bypass or silent stripping, writing `vbaProject.bin`, or non-fail-closed edits.
- **Wild corpus:** malware, PII, license violations, or unsafe samples in committed fixtures, and any path that auto-executes wild macros.
- **Supply chain and licensing:** AGPL-3.0-or-later compliance issues, dependency/license violations, leaked secrets or credentials, CI/release compromise.

Out of scope:

- Vulnerabilities in Excel, browsers, host applications, or upstream infrastructure outside Teburu’s control (report them to the responsible vendor).
- Missing features or known unsupported Excel behaviors (for example Win32/COM `Declare`, `.xlsb`/`.xls`, structural F3 edits) that already fail with typed diagnostics — unless they escape the sandbox or crash.
- Social engineering or physical access attacks.

## AGPL and secrets

Teburu is licensed **AGPL-3.0-or-later**. Do not include secrets, API keys, tokens, private workbooks, or personal data in issues, fixtures, or commits. If you find a committed secret or a licensing/source-availability problem, report it privately through the same channel. When deploying Teburu or a derivative as a network service, expose the Corresponding Source per AGPL section 13 as described in [docs/adr/0008-license-and-webservice.md](docs/adr/0008-license-and-webservice.md).

## Safe harbor

We support good-faith security research on Teburu. We will not pursue legal action or ask GitHub to take action against researchers who:

- test only against their own installations or copies of the project,
- avoid privacy violations, data destruction, and disruption of services or other users’ systems,
- do not access or exfiltrate data they do not own,
- provide reasonable time for remediation before public disclosure, and
- follow this policy and applicable law.

If you are unsure whether a test is within scope, ask privately first via the reporting link above.

## Related documents

- [Architecture and delivery plan](docs/plan/README.md)
- [Threat model task and risk register](docs/plan/CHECKLIST.md) (`M0-14`)
- [VBA sandbox ADRs](docs/adr/0007-vba-sandbox-and-coverage.md) and [VBA capability sandbox](docs/adr/0014-vba-capability-sandbox.md)
- [Wild-corpus governance](docs/adr/0010-wild-corpus-governance.md)
