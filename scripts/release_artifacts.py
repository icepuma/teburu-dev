#!/usr/bin/env python3
"""Deterministic release helpers for Teburu.

Subcommands:
  check          Verify workspace/npm version alignment, license metadata,
                 source-offer URL, and optional tag alignment.
  sbom           Generate a deterministic CycloneDX 1.5 JSON SBOM from
                 `cargo metadata --locked`.
  source-offer   Write an AGPL-3.0-or-later source-offer/notice artifact.
  checksums      Write SHA-256 checksums for files/directories.
  all            Run check + generate all artifacts into --output-dir.

Standard library only (Python 3.11+). No publishing or network access occurs.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from datetime import datetime, timezone
from pathlib import Path

REPO_URL = "https://github.com/icepuma/teburu-dev"
LICENSE_ID = "AGPL-3.0-or-later"
ROOT = Path(__file__).resolve().parent.parent


def fail(message: str) -> None:
    print(f"release: error: {message}", file=sys.stderr)
    raise SystemExit(1)


def load_versions(root: Path) -> tuple[str, str]:
    cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    workspace_version = cargo.get("workspace", {}).get("package", {}).get("version")
    if not isinstance(workspace_version, str):
        fail("Cargo.toml is missing [workspace.package] version")
    package_json = json.loads((root / "packages/teburu-wasm/package.json").read_text(encoding="utf-8"))
    npm_version = package_json.get("version")
    if not isinstance(npm_version, str):
        fail("packages/teburu-wasm/package.json is missing version")
    return workspace_version, npm_version


def check(root: Path, tag: str | None) -> None:
    cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    workspace_version, npm_version = load_versions(root)
    if workspace_version != npm_version:
        fail(
            f"version mismatch: Cargo workspace {workspace_version} != npm {npm_version}"
        )
    package_json = json.loads((root / "packages/teburu-wasm/package.json").read_text(encoding="utf-8"))
    if package_json.get("license") != LICENSE_ID:
        fail(f"npm package license must be {LICENSE_ID}")
    if package_json.get("repository", {}).get("url", "").find(REPO_URL) == -1:
        fail("npm package repository URL does not point at the confirmed repository")
    workspace_license = cargo.get("workspace", {}).get("package", {}).get("license")
    if workspace_license != LICENSE_ID:
        fail(f"workspace license must be {LICENSE_ID}")
    workspace_repo = cargo.get("workspace", {}).get("package", {}).get("repository")
    if workspace_repo != REPO_URL:
        fail(f"workspace repository must be {REPO_URL}")
    license_path = root / "LICENSE"
    if not license_path.is_file() or license_path.stat().st_size == 0:
        fail("LICENSE file is missing or empty")
    license_text = license_path.read_text(encoding="utf-8")
    if "GNU AFFERO GENERAL PUBLIC LICENSE" not in license_text or "Version 3" not in license_text:
        fail("LICENSE file must contain the GNU AGPL v3 text")
    # The npm package LICENSE is a generated copy of the root LICENSE created by
    # packages/teburu-wasm/scripts/build.ts and is gitignored, so clean checkouts
    # may not have it yet. If present, verify it matches the root license.
    npm_license = root / "packages/teburu-wasm/LICENSE"
    if npm_license.is_file() and npm_license.read_bytes() != license_path.read_bytes():
        fail("packages/teburu-wasm/LICENSE does not match root LICENSE")
    build_script = (root / "packages/teburu-wasm/scripts/build.ts").read_text(encoding="utf-8")
    if "copyFileSync" not in build_script or "'LICENSE'" not in build_script:
        fail("packages/teburu-wasm/scripts/build.ts must copy LICENSE into the npm package")
    for doc in [
        "docs/GOVERNANCE.md",
        "docs/RELEASE.md",
        "docs/adr/0008-license-and-webservice.md",
        "crates/teburu-webservice/README.md",
        "crates/teburu-webservice/src/lib.rs",
    ]:
        path = root / doc
        if not path.is_file() or REPO_URL not in path.read_text(encoding="utf-8"):
            fail(f"{doc} must reference the AGPL source-offer repository URL")
    if tag is not None:
        expected = f"v{workspace_version}"
        if tag != expected:
            fail(f"tag {tag} does not match workspace version {expected}")
    # Check every crate inherits or explicitly matches the workspace version/license/repository.
    expected_fields = {
        "version": workspace_version,
        "license": LICENSE_ID,
        "repository": REPO_URL,
    }
    for manifest in sorted((root / "crates").glob("*/Cargo.toml")):
        data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        package = data.get("package", {})
        for field, expected in expected_fields.items():
            if field not in package:
                fail(f"{manifest.relative_to(root)} missing package.{field}")
            value = package[field]
            if isinstance(value, dict):
                if value.get("workspace") is not True:
                    fail(
                        f"{manifest.relative_to(root)} package.{field} must use workspace inheritance"
                    )
            elif value != expected:
                fail(
                    f"{manifest.relative_to(root)} package.{field} {value!r} != {expected!r}"
                )
    npm_files = set(package_json.get("files", []))
    for required_file in (
        "LICENSE",
        "README.md",
        "index.d.ts",
        "schema.generated.d.ts",
        "pkg/teburu_wasm_bg.wasm",
    ):
        if required_file not in npm_files:
            fail(f"npm package files allowlist is missing {required_file}")
    print(
        f"release check: OK (version {workspace_version}, npm {npm_version}, "
        f"license {LICENSE_ID}, tag {tag or 'none'})"
    )


def cargo_metadata(root: Path) -> dict:
    output = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=root,
        check=True,
        capture_output=True,
        text=True,
    )
    return json.loads(output.stdout)


def generate_sbom(root: Path, output: Path) -> None:
    metadata = cargo_metadata(root)
    workspace_version, _ = load_versions(root)
    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    if epoch is not None:
        timestamp = datetime.fromtimestamp(int(epoch), tz=timezone.utc)
    else:
        timestamp = datetime.now(tz=timezone.utc)
    components = []
    for package in sorted(metadata["packages"], key=lambda p: (p["name"], p["version"])):
        licenses = []
        if package.get("license"):
            # Keep the raw SPDX expression; CycloneDX expression form is safe.
            licenses = [{"expression": package["license"]}]
        component = {
            "type": "library",
            "bom-ref": f"pkg:cargo/{package['name']}@{package['version']}",
            "name": package["name"],
            "version": package["version"],
            "purl": f"pkg:cargo/{package['name']}@{package['version']}",
            "properties": [
                {"name": "teburu:source", "value": package.get("source") or "workspace"}
            ],
        }
        if licenses:
            component["licenses"] = licenses
        components.append(component)
    sbom = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "timestamp": timestamp.strftime("%Y-%m-%dT%H:%M:%SZ"),
            "tools": {
                "components": [
                    {
                        "type": "application",
                        "name": "teburu-release-artifacts",
                        "version": workspace_version,
                    }
                ]
            },
            "component": {
                "type": "application",
                "bom-ref": f"pkg:cargo/teburu@{workspace_version}",
                "name": "teburu",
                "version": workspace_version,
                "licenses": [{"expression": LICENSE_ID}],
            },
        },
        "components": components,
    }
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(sbom, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"release: wrote SBOM with {len(components)} components to {output}")


def git_revision(root: Path) -> str:
    result = subprocess.run(
        ["git", "rev-parse", "HEAD"], cwd=root, capture_output=True, text=True
    )
    return result.stdout.strip() if result.returncode == 0 else "unknown"


def generate_source_offer(root: Path, output: Path, version: str | None = None) -> None:
    workspace_version, npm_version = load_versions(root)
    version = version or workspace_version
    revision = git_revision(root)
    text = f"""# Teburu AGPL-3.0-or-later source offer and notices

Teburu is licensed under the **GNU Affero General Public License v3.0 or later**
(`AGPL-3.0-or-later`). See `LICENSE` for the full license text.

## Corresponding Source

- Repository: {REPO_URL}
- Release version: {version} (npm `@teburu/wasm` {npm_version})
- Source revision: {revision}
- Source archive: `teburu-{version}-source.tar.gz` (attached to the release)

If you interact with Teburu or a modified version over a network (for example
the example HTTP wrapper or a hosted service), section 13 of the AGPL requires
that users be offered the Corresponding Source. Publish a visible link to the
source repository above (or your modified fork's repository) and include the
license and notice files with any distributed binaries or packages.

## Distributed artifacts

- Native Teburu CLI archives for Linux, macOS and Windows
- Rust workspace crates (`teburu*`, AGPL-3.0-or-later)
- Browser package `@teburu/wasm` (npm tarball, AGPL-3.0-or-later)
- WebAssembly speed/size packs generated by `packages/teburu-wasm/scripts/build.ts`
- SBOM (`sbom.cdx.json`), checksums (`SHA256SUMS`), and this notice

## Third-party dependencies

Dependency licenses are checked with `cargo-deny` against an AGPL-compatible
allowlist (`deny.toml`). The SBOM lists resolved crates and their SPDX license
expressions. npm development dependencies are listed in
`packages/teburu-wasm/bun.lock` and are not bundled into the runtime
artifact.

## Warranty

Teburu is provided WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See `LICENSE` for details.
"""
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(text, encoding="utf-8")
    print(f"release: wrote source offer/notices to {output}")


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_checksums(paths: list[Path], output: Path) -> None:
    files: list[Path] = []
    for path in paths:
        if path.is_dir():
            files.extend(p for p in sorted(path.rglob("*")) if p.is_file())
        elif path.is_file():
            files.append(path)
        else:
            fail(f"checksum input does not exist: {path}")
    files = sorted(set(files), key=lambda p: str(p))
    lines = [f"{sha256_file(path)}  {path.name}" for path in files]
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(lines) + ("\n" if lines else ""), encoding="utf-8")
    print(f"release: wrote {len(lines)} checksums to {output}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    sub = parser.add_subparsers(dest="command", required=True)

    check_parser = sub.add_parser("check")
    check_parser.add_argument("--tag", default=None)

    sbom_parser = sub.add_parser("sbom")
    sbom_parser.add_argument("--output", type=Path, required=True)

    offer_parser = sub.add_parser("source-offer")
    offer_parser.add_argument("--output", type=Path, required=True)
    offer_parser.add_argument("--version", default=None)

    checksum_parser = sub.add_parser("checksums")
    checksum_parser.add_argument("--output", type=Path, required=True)
    checksum_parser.add_argument("paths", nargs="+", type=Path)

    all_parser = sub.add_parser("all")
    all_parser.add_argument("--output-dir", type=Path, default=Path("dist"))
    all_parser.add_argument("--tag", default=None)

    args = parser.parse_args()
    root = args.root.resolve()
    if args.command == "check":
        check(root, args.tag)
    elif args.command == "sbom":
        generate_sbom(root, args.output)
    elif args.command == "source-offer":
        generate_source_offer(root, args.output, args.version)
    elif args.command == "checksums":
        write_checksums([p if p.is_absolute() else root / p for p in args.paths], args.output)
    elif args.command == "all":
        check(root, args.tag)
        out = args.output_dir
        out.mkdir(parents=True, exist_ok=True)
        generate_sbom(root, out / "sbom.cdx.json")
        generate_source_offer(root, out / "SOURCE-OFFER.md")
        shutil.copyfile(root / "LICENSE", out / "LICENSE")
        shutil.copyfile(root / "packages/teburu-wasm/LICENSE", out / "LICENSE.npm")
        write_checksums([p for p in out.iterdir() if p.name != "SHA256SUMS"], out / "SHA256SUMS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
