# Support

Teburu 1.0 is maintained on a best-effort basis by volunteer maintainers. There is no commercial support or guaranteed response time.

## Where to ask

- **Questions, bug reports, and feature requests:** open an issue in the repository using the issue templates:
  - Bugs: <https://github.com/icepuma/teburu-dev/issues/new?template=bug_report.yml>
  - Features: <https://github.com/icepuma/teburu-dev/issues/new?template=feature_request.yml>
  - All issues: <https://github.com/icepuma/teburu-dev/issues>
- **Security vulnerabilities:** **do not open a public issue.** Use GitHub private vulnerability reporting as described in [SECURITY.md](SECURITY.md).
- **Code of conduct concerns:** follow [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

Before opening an issue, search existing issues and read the [documentation index](docs/README.md) so reports match current scope.

## Documentation

- [Documentation index](docs/README.md) — guides, reference, design notes, validation, and release status.
- [Contributing guide](CONTRIBUTING.md) — build, test, and commit conventions.
- [Architecture Decision Records](docs/adr/README.md) — accepted design decisions.
- [1.0 readiness audit](docs/READINESS.md) and [release procedure](docs/RELEASE.md) — release status and process.
- [Unverified parity](docs/UNVERIFIED-PARITY.md) — behavior awaiting real Excel/VBA acceptance.

## Support and deprecation

The latest `main` branch and latest published release line are supported on a best-effort basis; older snapshots/forks are not. After 1.0, public APIs are deprecated for at least one minor release before removal, with `#[deprecated]`/`@deprecated` annotations and changelog/migration notes; wire schema versions follow the fail-closed evolution policy in [docs/schema/README.md](docs/schema/README.md) and [docs/GOVERNANCE.md](docs/GOVERNANCE.md). Security issues follow [SECURITY.md](SECURITY.md).

## Scope notes

Teburu 1.0 is delivered with the documented scope; see the [checklist](docs/plan/CHECKLIST.md), [1.0 release notes](docs/RELEASE-NOTES-1.0.md), [CHANGELOG.md](CHANGELOG.md), [post-1.0 roadmap](docs/ROADMAP.md), [maintenance workflow](docs/MAINTENANCE.md), and [release procedure](docs/RELEASE.md) for delivered scope and release status. Confirmed non-goals for 1.0 include MCU/`no_std`, native FFI bindings, `.xlsb`/`.xls`/ODS/CSV, structural row/column/sheet edits (F3, post-1.0), OS-specific VBA calls (Win32/DLL `Declare`, arbitrary COM/ActiveX, shell/process/registry, UI automation), real Excel validation as an oracle, and database/storage adapters. Wild-corpus macros are never auto-executed.

## Repository

<https://github.com/icepuma/teburu-dev>
