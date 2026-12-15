#!/usr/bin/env python3
"""Restore demo-set-1 files from the reviewed manifest and upstream notices.

Check each workbook against the pinned URL, size and SHA-256 before writing.
Never rewrite the manifest, extract packages or execute macros.
"""
from __future__ import annotations

import hashlib
import json
import sys
import urllib.parse
import urllib.request
from pathlib import Path

from verify_demo_set_1 import fixture_path

OUT = Path(__file__).resolve().parent / "demo-set-1"
UA = {"User-Agent": "teburu-wild-corpus-fetch/1"}

SOURCES = {
    "formualizer": {
        "repo": "psu3d0/formualizer",
        "commit": "25c6c7714246e5d2ae406ba0725060ddf27c07b8",
        "license": "Apache-2.0 OR MIT",
        "license_files": {
            "formualizer-LICENSE-APACHE.txt": "LICENSE-APACHE",
            "formualizer-LICENSE-MIT.txt": "LICENSE-MIT",
        },
    },
    "ironcalc": {
        "repo": "ironcalc/ironcalc",
        "commit": "26d173ac6440cf13190dddd8f6ee4efac3488088",
        "license": "MIT OR Apache-2.0",
        "license_files": {
            "ironcalc-LICENSE-MIT.txt": "LICENSE-MIT",
            "ironcalc-LICENSE-APACHE-2.0.txt": "LICENSE-Apache-2.0",
        },
    },
    "opencalc": {
        "repo": "CasualOffice/opencalc",
        "commit": "c6e2c05205ee50fe6abf2e3886ece1aa13157452",
        "license": "Apache-2.0",
        "license_files": {"opencalc-LICENSE.txt": "LICENSE"},
    },
    "elixcee": {
        "repo": "kent-tokyo/elixcee",
        "commit": "941802e97d34c32a60a590a857a6cb668e3b1e95",
        "license": "MIT",
        "license_files": {
            "elixcee-LICENSE.txt": "LICENSE",
            "elixcee-THIRD_PARTY_NOTICES.md": "THIRD_PARTY_NOTICES.md",
        },
    },
    "wolfxl": {
        "repo": "SynthGL/wolfxl-oss",
        "commit": "cd640cf7817f7f03d358acd3a0046865c6706a13",
        "license": "MIT",
        "license_files": {"wolfxl-LICENSE.txt": "LICENSE"},
    },
    "umya": {
        "repo": "MathNya/umya-spreadsheet",
        "commit": "bbf7beb71e8037881d23aa89aaa00e15581a4992",
        "license": "MIT",
        "license_files": {"umya-LICENSE.txt": "LICENSE"},
    },
    "calamine": {
        "repo": "tafia/calamine",
        "commit": "89850f232f0128fb886dc82201f9bb2c7c53dfbf",
        "license": "MIT",
        "license_files": {},
    },
    "poi": {
        "repo": "apache/poi",
        "commit": "e56daf4109779d371917656b162d995bc8d495ea",
        "license": "Apache-2.0",
        "license_files": {},
        "license_urls": {
            "poi-APACHE-2.0.txt": "https://www.apache.org/licenses/LICENSE-2.0.txt"
        },
    },
    "excelize": {
        "repo": "qax-os/excelize",
        "commit": "4c1b45a910bc5c40ea289846ea59401897813e61",
        "license": "BSD-3-Clause",
        "license_files": {"excelize-LICENSE.txt": "LICENSE"},
    },
}

CALAMINE_NOTICE = """calamine — MIT License

Source: https://github.com/tafia/calamine (commit 89850f232f0128fb886dc82201f9bb2c7c53dfbf)
License declared in Cargo.toml: license = "MIT"
Author listed in Cargo.toml: Johann Tuffe <tafia973@gmail.com>

Copyright (c) Johann Tuffe and contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""

MAX_BYTES = 2_000_000


def fetch(url: str, limit: int = MAX_BYTES) -> bytes:
    req = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(req, timeout=60) as resp:
        data = resp.read(limit + 1)
    if len(data) > limit:
        raise RuntimeError(f"file exceeds {limit} bytes: {url}")
    return data


def raw_url(source: dict, repo_path: str) -> str:
    base = f"https://raw.githubusercontent.com/{source['repo']}/{source['commit']}/"
    return base + urllib.parse.quote(repo_path, safe="/")


def restore_fixture(entry: dict) -> None:
    source = SOURCES[entry["source"]]
    dest = fixture_path(OUT, entry)
    local = entry["local_path"]
    url = raw_url(source, entry["repo_path"])
    if entry["url"] != url or any(entry[key] != source[key] for key in ("commit", "license")):
        raise ValueError(f"source mismatch: {local}")
    if (
        entry.get("fetch_policy", "committed") != "committed"
        or entry.get("redistribution", "redistributable") != "redistributable"
    ):
        raise ValueError(f"not a committed fixture: {local}")
    data = fetch(url)
    if len(data) != entry["bytes"] or hashlib.sha256(data).hexdigest() != entry["sha256"]:
        raise ValueError(f"fixture integrity check failed: {local}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(data)
    print(entry["id"], len(data), local)


def main() -> int:
    manifest = json.loads((OUT / "manifest.json").read_text())
    (OUT / "LICENSES").mkdir(exist_ok=True)
    # Fetch license/notice files.
    lic_dir = OUT / "LICENSES"
    for src in SOURCES.values():
        for out_name, repo_path in src.get("license_files", {}).items():
            url = raw_url(src, repo_path)
            data = fetch(url, 100_000)
            (lic_dir / out_name).write_bytes(data)
        for out_name, url in src.get("license_urls", {}).items():
            data = fetch(url, 100_000)
            (lic_dir / out_name).write_bytes(data)
    (OUT / "LICENSES" / "calamine-LICENSE.txt").write_text(CALAMINE_NOTICE)

    for entry in manifest["files"]:
        restore_fixture(entry)
    return 0


if __name__ == "__main__":
    sys.exit(main())
