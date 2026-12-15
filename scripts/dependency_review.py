#!/usr/bin/env python3
"""Dependency duplicate and size review gate (standard library only).

Runs `cargo metadata --locked`, fails on unexpected duplicate crate versions,
and prints a deterministic summary of package counts, direct dependencies,
and license coverage for review evidence.
"""

from __future__ import annotations

import json
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ALLOWED_DUPLICATES = {
    # Proc-macro-only split: criterion 0.8 pulls syn 2 while workspace derives
    # and wasm-bindgen-test pull syn 3. No runtime crate is duplicated.
    "syn",
}


def main() -> int:
    output = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    metadata = json.loads(output)
    packages = metadata["packages"]
    workspace_ids = set(metadata["workspace_members"])
    versions: dict[str, list[str]] = defaultdict(list)
    missing_license = []
    for package in packages:
        versions[package["name"]].append(package["version"])
        if not package.get("license") and not package.get("license_file"):
            missing_license.append(f"{package['name']} {package['version']}")
    duplicates = {
        name: sorted(found)
        for name, found in sorted(versions.items())
        if len(found) > 1
    }
    unexpected = sorted(set(duplicates) - ALLOWED_DUPLICATES)
    direct_counts = []
    for package in sorted(packages, key=lambda item: item["name"]):
        if package["id"] not in workspace_ids:
            continue
        normal = [dep for dep in package["dependencies"] if dep["kind"] is None]
        direct_counts.append((package["name"], len(normal)))
    print(f"dependency review: {len(packages)} resolved packages, {len(workspace_ids)} workspace crates")
    print("direct normal dependencies:")
    for name, count in direct_counts:
        print(f"  {name}: {count}")
    print(f"duplicate crate names: {len(duplicates)}")
    for name, found in duplicates.items():
        marker = "allowed" if name in ALLOWED_DUPLICATES else "UNEXPECTED"
        print(f"  {name}: {', '.join(found)} ({marker})")
    if unexpected:
        print(f"dependency review: error: unexpected duplicate crates: {', '.join(unexpected)}", file=sys.stderr)
        return 1
    if missing_license:
        print(f"dependency review: error: packages without license metadata: {', '.join(missing_license)}", file=sys.stderr)
        return 1
    print("dependency review: OK (only allowed proc-macro duplicate syn; all packages declare licenses)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
