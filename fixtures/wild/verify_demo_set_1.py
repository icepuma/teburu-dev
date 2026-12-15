#!/usr/bin/env python3
"""Verify the pinned wild demo-set-1 corpus without network access.

Checks manifest structure, local path safety, byte sizes, SHA-256 hashes,
presence of referenced license files, category counts, and that no file was
modified. Never extracts archives or executes macros.
"""
from __future__ import annotations

import hashlib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent / "demo-set-1"
MANIFEST = ROOT / "manifest.json"
SHA_RE = re.compile(r"^[0-9a-f]{64}$")
CATEGORIES = {"demo", "vba", "adversarial", "raw"}


def fixture_path(root: Path, entry: dict) -> Path:
    """Reject paths outside the source directory before reading or writing."""
    local = Path(entry.get("local_path", ""))
    path = root / local
    if (
        len(local.parts) < 2
        or local.is_absolute()
        or local.parts[0] != entry.get("source")
        or ".." in local.parts
        or path.resolve() != path
    ):
        raise ValueError(f"unsafe fixture path: {local}")
    return path


def main() -> int:
    errors: list[str] = []

    def check(cond: bool, message: str) -> None:
        if not cond:
            errors.append(message)

    try:
        manifest = json.loads(MANIFEST.read_text())
    except Exception as exc:  # pragma: no cover - defensive
        print(f"error: cannot parse {MANIFEST}: {exc}", file=sys.stderr)
        return 1

    check(manifest.get("schema") == "teburu.wild-corpus.v1", "unexpected manifest schema")
    check(manifest.get("dataset") == "demo-set-1", "unexpected dataset name")

    sources = manifest.get("sources", {})
    check(isinstance(sources, dict) and len(sources) > 0, "missing sources")
    for sid, src in sources.items():
        check(bool(src.get("commit")), f"source {sid}: missing commit")
        check(bool(src.get("license")), f"source {sid}: missing license")
        for lic in src.get("license_files", []):
            check((ROOT / "LICENSES" / lic).is_file(), f"source {sid}: missing license file {lic}")

    files = manifest.get("files", [])
    check(isinstance(files, list) and len(files) > 0, "missing files list")
    seen_ids: set[str] = set()
    seen_paths: set[str] = set()
    total_bytes = 0
    by_source: dict[str, int] = {}
    by_category: dict[str, int] = {}

    for entry in files:
        fid = entry.get("id", "<missing-id>")
        check(fid not in seen_ids, f"duplicate id {fid}")
        seen_ids.add(fid)
        local = entry.get("local_path", "")
        try:
            path = fixture_path(ROOT, entry)
        except (ValueError, OSError, RuntimeError) as error:
            errors.append(f"{fid}: {error}")
            continue
        check(local not in seen_paths, f"{fid}: duplicate local_path {local}")
        seen_paths.add(local)
        sid = entry.get("source")
        if sid not in sources:
            errors.append(f"{fid}: unknown source {sid}")
            continue
        for field in ("commit", "license"):
            check(entry.get(field) == sources[sid].get(field), f"{fid}: {field} mismatch")
        category = entry.get("category")
        check(category in CATEGORIES, f"{fid}: unknown category {category}")
        sha = entry.get("sha256", "")
        check(bool(SHA_RE.match(sha)), f"{fid}: invalid sha256")
        if not path.is_file():
            errors.append(f"{fid}: missing file {local}")
            continue
        if path.stat().st_size != entry.get("bytes"):
            errors.append(f"{fid}: byte size mismatch")
            continue
        data = path.read_bytes()
        check(hashlib.sha256(data).hexdigest() == sha, f"{fid}: sha256 mismatch")
        check(bool(entry.get("url")), f"{fid}: missing source url")
        check(bool(entry.get("features")), f"{fid}: missing features")
        total_bytes += len(data)
        by_source[sid] = by_source.get(sid, 0) + 1
        by_category[category] = by_category.get(category, 0) + 1

    summary = manifest.get("summary", {})
    check(summary.get("file_count") == len(files), "summary.file_count mismatch")
    check(summary.get("total_bytes") == total_bytes, "summary.total_bytes mismatch")
    check(summary.get("by_source") == by_source, "summary.by_source mismatch")
    check(summary.get("by_category") == by_category, "summary.by_category mismatch")

    # Detect stray files that are not in the manifest (LICENSES, manifest, README are allowed).
    allowed = seen_paths
    for path in ROOT.rglob("*"):
        if not path.is_file():
            continue
        rel = path.relative_to(ROOT).as_posix()
        if rel in {"manifest.json", "README.md"} or rel.startswith("LICENSES/"):
            continue
        if rel not in allowed:
            errors.append(f"stray file not in manifest: {rel}")

    if errors:
        for err in errors:
            print(f"error: {err}", file=sys.stderr)
        print(f"FAILED: {len(errors)} error(s)", file=sys.stderr)
        return 1
    print(
        f"OK: demo-set-1 verified: {len(files)} files, {total_bytes} bytes, "
        f"{len(sources)} sources, categories={by_category}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
