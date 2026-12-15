# Support

Teburu 1.0 is maintained on a best-effort basis by volunteer maintainers. There is no commercial support or guaranteed response time.

## Where to ask

- **Questions, bug reports, and feature requests:** open an issue in the repository using the issue templates:
  - Bugs: <https://github.com/icepuma/teburu-dev/issues/new?template=bug_report.yml>
  - Features: <https://github.com/icepuma/teburu-dev/issues/new?template=feature_request.yml>
  - All issues: <https://github.com/icepuma/teburu-dev/issues>
- **Security vulnerabilities:** **do not open a public issue.** Use GitHub private vulnerability reporting as described in [SECURITY.md](SECURITY.md).
- **Code of conduct concerns:** follow [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

Before opening an issue, search existing issues and read the planning docs so reports are aligned with current scope.

## Documentation

- [Architecture and delivery plan](docs/plan/README.md) — scope, fidelity contract, runtime/VBA/export design, milestones, risks.
- [Detailed delivery checklist](docs/plan/CHECKLIST.md) — tasks and exit gates across M0–M12.
- [Prior art](docs/plan/PRIOR-ART.md) — comparable projects and lessons.
- [Wild-corpus notes](docs/plan/WILD-CORPUS.md) and [demo-set-1 dataset](fixtures/wild/demo-set-1/README.md).
- [Architecture Decision Records](docs/adr/README.md) — accepted design decisions.
- [Contributing guide](CONTRIBUTING.md) — build, test, and commit conventions.
- [Documentation index](../README.md) — product brief, FAQ, runtime/VBA/WASM/CLI/export guides, error codes, governance, threat model, and parity/acceptance registers.

## Support and deprecation

The latest `main` branch and latest published release line are supported on a best-effort basis; older snapshots/forks are not. After 1.0, public APIs are deprecated for at least one minor release before removal, with `#[deprecated]`/`@deprecated` annotations and changelog/migration notes; wire schema versions follow the fail-closed evolution policy in [docs/schema/README.md](docs/schema/README.md) and [docs/GOVERNANCE.md](docs/GOVERNANCE.md). Security issues follow [SECURITY.md](SECURITY.md).

## Scope notes

Teburu 1.0 is delivered with the documented scope; see the [checklist](docs/plan/CHECKLIST.md), [1.0 release notes](docs/RELEASE-NOTES-1.0.md), [CHANGELOG.md](CHANGELOG.md), [post-1.0 roadmap](docs/ROADMAP.md), [maintenance workflow](docs/MAINTENANCE.md), and [release procedure](docs/RELEASE.md) for delivered scope and release status. Confirmed non-goals for 1.0 include MCU/`no_std`, native FFI bindings, `.xlsb`/`.xls`/ODS/CSV, structural row/column/sheet edits (F3, post-1.0), OS-specific VBA calls (Win32/DLL `Declare`, arbitrary COM/ActiveX, shell/process/registry, UI automation), real Excel validation as an oracle, and database/storage adapters. Wild-corpus macros are never auto-executed.

## Repository

<https://github.com/icepuma/teburu-dev>
