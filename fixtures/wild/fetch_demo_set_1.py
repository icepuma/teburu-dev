#!/usr/bin/env python3
"""Fetch the pinned teburu wild-corpus demo-set-1 dataset.

Stdlib-only and reproducible: every source file is pinned to a git commit,
downloaded from raw.githubusercontent.com (or the recorded URL), hashed, and
recorded in manifest.json. Nothing is extracted; archives are only inspected for
central-directory names/counts, and macro-enabled/adversarial files are never
executed.
"""
from __future__ import annotations

import hashlib
import json
import re
import sys
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

OUT = Path(__file__).resolve().parent / "demo-set-1"
CREATED = "2026-12-14"
UA = {"User-Agent": "teburu-wild-corpus-fetch/1"}

SOURCES = {
    "formualizer": {
        "repo": "psu3d0/formualizer",
        "commit": "25c6c7714246e5d2ae406ba0725060ddf27c07b8",
        "license": "Apache-2.0 OR MIT",
        "base": "https://raw.githubusercontent.com/psu3d0/formualizer/25c6c7714246e5d2ae406ba0725060ddf27c07b8/",
        "license_files": {
            "formualizer-LICENSE-APACHE.txt": "LICENSE-APACHE",
            "formualizer-LICENSE-MIT.txt": "LICENSE-MIT",
        },
    },
    "ironcalc": {
        "repo": "ironcalc/ironcalc",
        "commit": "26d173ac6440cf13190dddd8f6ee4efac3488088",
        "license": "MIT OR Apache-2.0",
        "base": "https://raw.githubusercontent.com/ironcalc/ironcalc/26d173ac6440cf13190dddd8f6ee4efac3488088/",
        "license_files": {
            "ironcalc-LICENSE-MIT.txt": "LICENSE-MIT",
            "ironcalc-LICENSE-APACHE-2.0.txt": "LICENSE-Apache-2.0",
        },
    },
    "opencalc": {
        "repo": "CasualOffice/opencalc",
        "commit": "c6e2c05205ee50fe6abf2e3886ece1aa13157452",
        "license": "Apache-2.0",
        "base": "https://raw.githubusercontent.com/CasualOffice/opencalc/c6e2c05205ee50fe6abf2e3886ece1aa13157452/",
        "license_files": {"opencalc-LICENSE.txt": "LICENSE"},
    },
    "elixcee": {
        "repo": "kent-tokyo/elixcee",
        "commit": "941802e97d34c32a60a590a857a6cb668e3b1e95",
        "license": "MIT",
        "base": "https://raw.githubusercontent.com/kent-tokyo/elixcee/941802e97d34c32a60a590a857a6cb668e3b1e95/",
        "license_files": {
            "elixcee-LICENSE.txt": "LICENSE",
            "elixcee-THIRD_PARTY_NOTICES.md": "THIRD_PARTY_NOTICES.md",
        },
    },
    "wolfxl": {
        "repo": "SynthGL/wolfxl-oss",
        "commit": "cd640cf7817f7f03d358acd3a0046865c6706a13",
        "license": "MIT",
        "base": "https://raw.githubusercontent.com/SynthGL/wolfxl-oss/cd640cf7817f7f03d358acd3a0046865c6706a13/",
        "license_files": {"wolfxl-LICENSE.txt": "LICENSE"},
    },
    "umya": {
        "repo": "MathNya/umya-spreadsheet",
        "commit": "bbf7beb71e8037881d23aa89aaa00e15581a4992",
        "license": "MIT",
        "base": "https://raw.githubusercontent.com/MathNya/umya-spreadsheet/bbf7beb71e8037881d23aa89aaa00e15581a4992/",
        "license_files": {"umya-LICENSE.txt": "LICENSE"},
    },
    "calamine": {
        "repo": "tafia/calamine",
        "commit": "89850f232f0128fb886dc82201f9bb2c7c53dfbf",
        "license": "MIT",
        "base": "https://raw.githubusercontent.com/tafia/calamine/89850f232f0128fb886dc82201f9bb2c7c53dfbf/",
        "license_files": {},
    },
    "poi": {
        "repo": "apache/poi",
        "commit": "e56daf4109779d371917656b162d995bc8d495ea",
        "license": "Apache-2.0",
        "base": "https://raw.githubusercontent.com/apache/poi/e56daf4109779d371917656b162d995bc8d495ea/",
        "license_files": {},
        "license_urls": {
            "poi-APACHE-2.0.txt": "https://www.apache.org/licenses/LICENSE-2.0.txt"
        },
    },
    "excelize": {
        "repo": "qax-os/excelize",
        "commit": "4c1b45a910bc5c40ea289846ea59401897813e61",
        "license": "BSD-3-Clause",
        "base": "https://raw.githubusercontent.com/qax-os/excelize/4c1b45a910bc5c40ea289846ea59401897813e61/",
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

# (source, repo_path, local_path, category, features)
FILES = [
    # Formualizer (Apache-2.0 OR MIT)
    ("formualizer", "crates/formualizer-workbook/tests/fixtures/excel_extensions/date1904_x15.xlsx", "formualizer/date1904_x15.xlsx", "demo", ["1904-date-system", "x15-extensions"]),
    ("formualizer", "crates/formualizer-workbook/tests/fixtures/excel_extensions/tables_xr.xlsx", "formualizer/tables_xr.xlsx", "demo", ["tables", "xr-extensions"]),
    ("formualizer", "crates/formualizer-workbook/tests/fixtures/zip_containers/descriptor_unsigned.xlsx", "formualizer/descriptor_unsigned.xlsx", "demo", ["zip-data-descriptor"]),
    ("formualizer", "crates/formualizer-workbook/tests/fixtures/zip_containers/libreoffice.xlsx", "formualizer/zip_libreoffice.xlsx", "demo", ["zip-container", "libreoffice-produced"]),
    ("formualizer", "crates/formualizer-workbook/tests/fixtures/golden/excel_text_comparison.xlsx", "formualizer/excel_text_comparison.xlsx", "demo", ["formulas", "text-comparison"]),
    ("formualizer", "crates/formualizer-workbook/tests/fixtures/golden/shared_formula_loading.xlsx", "formualizer/shared_formula_loading.xlsx", "demo", ["shared-formulas"]),
    # IronCalc (MIT OR Apache-2.0)
    ("ironcalc", "xlsx/tests/DynamicArrays.xlsx", "ironcalc/DynamicArrays.xlsx", "demo", ["dynamic-arrays", "spills"]),
    ("ironcalc", "xlsx/tests/templates/invoice.xlsx", "ironcalc/template_invoice.xlsx", "demo", ["template", "formulas"]),
    ("ironcalc", "xlsx/tests/templates/gantt_project_tracker.xlsx", "ironcalc/template_gantt_project_tracker.xlsx", "demo", ["template", "formatting"]),
    ("ironcalc", "xlsx/tests/calc_tests/LOOKUP_AND_REFERENCE/XLOOKUP.xlsx", "ironcalc/calc_XLOOKUP.xlsx", "demo", ["lookup", "xlookup"]),
    ("ironcalc", "xlsx/tests/calc_tests/FINANCIAL/IRR.xlsx", "ironcalc/calc_IRR.xlsx", "demo", ["financial", "irr"]),
    ("ironcalc", "xlsx/tests/calc_tests/TEXT/REGEX.xlsx", "ironcalc/calc_REGEX.xlsx", "demo", ["text", "regex"]),
    ("ironcalc", "xlsx/tests/calc_tests/LOGICAL/LAMBDA.xlsx", "ironcalc/calc_LAMBDA.xlsx", "demo", ["lambda", "logical"]),
    ("ironcalc", "xlsx/tests/calc_tests/DATE_AND_TIME/DATE_excel_1904.xlsx", "ironcalc/calc_DATE_1904.xlsx", "demo", ["dates", "1904-date-system"]),
    ("ironcalc", "xlsx/tests/calc_tests/arithmetic.xlsx", "ironcalc/calc_arithmetic.xlsx", "demo", ["operators", "arithmetic"]),
    # OpenCalc (Apache-2.0)
    ("opencalc", "fixtures/generated/minimal.xlsx", "opencalc/minimal.xlsx", "demo", ["minimal", "generated"]),
    ("opencalc", "fixtures/corpus/libreoffice-formulas.xlsx", "opencalc/libreoffice-formulas.xlsx", "demo", ["formulas", "libreoffice-produced"]),
    ("opencalc", "fixtures/corpus/openpyxl-formulas.xlsx", "opencalc/openpyxl-formulas.xlsx", "demo", ["formulas", "openpyxl-produced"]),
    ("opencalc", "fixtures/corpus/xlsxwriter-array.xlsx", "opencalc/xlsxwriter-array.xlsx", "demo", ["array-formulas"]),
    ("opencalc", "fixtures/corpus/xlsxwriter-1904.xlsx", "opencalc/xlsxwriter-1904.xlsx", "demo", ["1904-date-system"]),
    ("opencalc", "fixtures/corpus/xlsxwriter-formulas.xlsx", "opencalc/xlsxwriter-formulas.xlsx", "demo", ["formulas"]),
    ("opencalc", "fixtures/generated/cjk-east-asian.xlsx", "opencalc/cjk-east-asian.xlsx", "demo", ["unicode", "cjk"]),
    ("opencalc", "tests/fixtures/vba-hello.xlsm", "opencalc/vba-hello.xlsm", "vba", ["vba", "macro"]),
    ("opencalc", "tests/fixtures/vba-broken.xlsm", "opencalc/vba-broken.xlsm", "vba", ["vba", "malformed-macro"]),
    ("opencalc", "fixtures/generated/hostile-names.xlsx", "opencalc/hostile-names.xlsx", "adversarial", ["hostile-names"]),
    ("opencalc", "fixtures/corpus/malformed/content-type-wrong.xlsx", "opencalc/adversarial/content-type-wrong.xlsx", "adversarial", ["malformed", "content-types"]),
    ("opencalc", "fixtures/corpus/malformed/content-types-missing.xlsx", "opencalc/adversarial/content-types-missing.xlsx", "adversarial", ["malformed", "content-types"]),
    ("opencalc", "fixtures/corpus/malformed/dimension-lies.xlsx", "opencalc/adversarial/dimension-lies.xlsx", "adversarial", ["malformed", "dimension"]),
    ("opencalc", "fixtures/corpus/malformed/part-truncated.xlsx", "opencalc/adversarial/part-truncated.xlsx", "adversarial", ["malformed", "truncated-part"]),
    ("opencalc", "fixtures/corpus/malformed/path-traversal.xlsx", "opencalc/adversarial/path-traversal.xlsx", "adversarial", ["malformed", "path-traversal"]),
    ("opencalc", "fixtures/corpus/malformed/rel-target-missing.xlsx", "opencalc/adversarial/rel-target-missing.xlsx", "adversarial", ["malformed", "relationships"]),
    ("opencalc", "fixtures/corpus/malformed/shared-string-out-of-range.xlsx", "opencalc/adversarial/shared-string-out-of-range.xlsx", "adversarial", ["malformed", "shared-strings"]),
    # Elixcee (MIT)
    ("elixcee", "compat/corpus/workbooks/mixed_types.xlsx", "elixcee/mixed_types.xlsx", "demo", ["mixed-types"]),
    ("elixcee", "compat/corpus/workbooks/numeric_grid.xlsx", "elixcee/numeric_grid.xlsx", "demo", ["numeric-grid"]),
    ("elixcee", "compat/oracle-excel-com/fixtures/pristine/fixture1_values_styles_merge_hidden.xlsm", "elixcee/fixture1_values_styles_merge_hidden.xlsm", "vba", ["vba", "styles", "merged-cells", "hidden-sheets"]),
    ("elixcee", "compat/oracle-excel-com/fixtures/pristine/fixture2_vba_macro.xlsm", "elixcee/fixture2_vba_macro.xlsm", "vba", ["vba", "macro"]),
    ("elixcee", "compat/oracle-excel-com/fixtures/pristine/fixture3_table_validation_conditional.xlsm", "elixcee/fixture3_table_validation_conditional.xlsm", "vba", ["vba", "tables", "data-validation", "conditional-formatting"]),
    ("elixcee", "compat/oracle-excel-com/fixtures/pristine/fixture4_hyperlink_comment_name.xlsm", "elixcee/fixture4_hyperlink_comment_name.xlsm", "vba", ["vba", "hyperlinks", "comments", "defined-names"]),
    ("elixcee", "compat/oracle-excel-mac/vba/oracle-host.xlsm", "elixcee/oracle-host.xlsm", "vba", ["vba", "macro"]),
    ("elixcee", "tests/fixtures/e2e/source.xlsx", "elixcee/e2e_source.xlsx", "demo", ["e2e", "formulas"]),
    # WolfXL (MIT)
    ("wolfxl", "tests/fixtures/calc/sum_chain.xlsx", "wolfxl/calc_sum_chain.xlsx", "demo", ["formulas", "sum-chain"]),
    ("wolfxl", "tests/fixtures/calc/cross_sheet.xlsx", "wolfxl/calc_cross_sheet.xlsx", "demo", ["formulas", "cross-sheet"]),
    ("wolfxl", "tests/fixtures/charts/line_chart_with_trendline.xlsx", "wolfxl/chart_line_trendline.xlsx", "demo", ["charts", "trendline"]),
    ("wolfxl", "tests/fixtures/macro_basic.xlsm", "wolfxl/macro_basic.xlsm", "vba", ["vba", "macro"]),
    ("wolfxl", "tests/fixtures/external_links_basic.xlsx", "wolfxl/external_links_basic.xlsx", "demo", ["external-links"]),
    ("wolfxl", "tests/fixtures/tier1/09_multiple_sheets.xlsx", "wolfxl/tier1_multiple_sheets.xlsx", "demo", ["multiple-sheets"]),
    ("wolfxl", "tests/fixtures/external_oracle/real-excel-normalized-pivot-cf-table.xlsx", "wolfxl/pivot_cf_table.xlsx", "demo", ["pivot", "conditional-formatting", "tables"]),
    ("wolfxl", "tests/fixtures/external_oracle/real-excel-table-slicers.xlsx", "wolfxl/table_slicers.xlsx", "demo", ["tables", "slicers"]),
    ("wolfxl", "tests/fixtures/external_oracle/real-excel-pivot-chart-slicers.xlsx", "wolfxl/pivot_chart_slicers.xlsx", "demo", ["pivots", "charts", "slicers"]),
    # umya-spreadsheet (MIT)
    ("umya", "tests/test_files/table.xlsx", "umya/table.xlsx", "demo", ["tables"]),
    ("umya", "tests/test_files/functions-excel-2010.xlsx", "umya/functions-excel-2010.xlsx", "demo", ["formulas", "functions"]),
    ("umya", "tests/test_files/openpyxl.xlsx", "umya/openpyxl.xlsx", "demo", ["openpyxl-produced"]),
    ("umya", "tests/test_files/tdf121887.xlsx", "umya/tdf121887.xlsx", "demo", ["rendering", "formatting"]),
    ("umya", "tests/test_files/59021.xlsx", "umya/59021.xlsx", "demo", ["regression"]),
    ("umya", "tests/test_files/libre.xlsm", "umya/libre.xlsm", "vba", ["vba", "macro"]),
    # calamine (MIT)
    ("calamine", "tests/vba.xlsm", "calamine/vba.xlsm", "vba", ["vba", "macro"]),
    ("calamine", "tests/vba_shift_jis.xlsm", "calamine/vba_shift_jis.xlsm", "vba", ["vba", "shift-jis"]),
    ("calamine", "tests/macro_sheets.xlsm", "calamine/macro_sheets.xlsm", "vba", ["vba", "macro-sheets"]),
    ("calamine", "tests/pivots.xlsx", "calamine/pivots.xlsx", "demo", ["pivots"]),
    ("calamine", "tests/shared_formulas.xlsx", "calamine/shared_formulas.xlsx", "demo", ["shared-formulas"]),
    ("calamine", "tests/non_ascii_shared_formula.xlsx", "calamine/non_ascii_shared_formula.xlsx", "demo", ["shared-formulas", "unicode"]),
    ("calamine", "tests/table-multiple.xlsx", "calamine/table-multiple.xlsx", "demo", ["tables"]),
    ("calamine", "tests/date_1904.xlsx", "calamine/date_1904.xlsx", "demo", ["1904-date-system"]),
    ("calamine", "tests/rich_text_shared_strings.xlsx", "calamine/rich_text_shared_strings.xlsx", "demo", ["rich-text", "shared-strings"]),
    ("calamine", "tests/errors.xlsx", "calamine/errors.xlsx", "demo", ["errors"]),
    ("calamine", "tests/new_error_values.xlsx", "calamine/new_error_values.xlsx", "demo", ["errors", "modern-errors"]),
    ("calamine", "tests/backward_slash_part_name.xlsx", "calamine/backward_slash_part_name.xlsx", "demo", ["opc-edge", "part-names"]),
    ("calamine", "tests/nonstandard-xml-ns-prefix.xlsx", "calamine/nonstandard-xml-ns-prefix.xlsx", "demo", ["namespaces"]),
    ("calamine", "tests/strict_iso_paths.xlsx", "calamine/strict_iso_paths.xlsx", "demo", ["strict-ooxml"]),
    ("calamine", "tests/oversized_sparse_range.xlsx", "calamine/oversized_sparse_range.xlsx", "adversarial", ["sparse-range", "limits"]),
    ("calamine", "tests/password_protected.xlsx", "calamine/password_protected.xlsx", "adversarial", ["encrypted", "password-protected"]),
    # Apache POI (Apache-2.0)
    ("poi", "test-data/spreadsheet/SimpleMacro.xlsm", "poi/SimpleMacro.xlsm", "vba", ["vba", "macro"]),
    ("poi", "test-data/spreadsheet/mv-calculator-final-2-20-2013.xlsm", "poi/mv-calculator-final-2-20-2013.xlsm", "vba", ["vba", "macro", "real-world-model"]),
    ("poi", "test-data/spreadsheet/test.xltx", "poi/test.xltx", "demo", ["template"]),
    ("poi", "test-data/spreadsheet/ExcelPivotTableSample.xlsx", "poi/ExcelPivotTableSample.xlsx", "demo", ["pivots"]),
    ("poi", "test-data/spreadsheet/WithThreeCharts.xlsx", "poi/WithThreeCharts.xlsx", "demo", ["charts"]),
    ("poi", "test-data/spreadsheet/StructuredReferences.xlsx", "poi/StructuredReferences.xlsx", "demo", ["tables", "structured-references"]),
    ("poi", "test-data/spreadsheet/MatrixFormulaEvalTestData.xlsx", "poi/MatrixFormulaEvalTestData.xlsx", "demo", ["matrix-formulas", "dynamic-arrays"]),
    ("poi", "test-data/spreadsheet/xlookup.xlsx", "poi/xlookup.xlsx", "demo", ["xlookup", "lookup"]),
    ("poi", "test-data/spreadsheet/SampleSS.strict.xlsx", "poi/SampleSS.strict.xlsx", "demo", ["strict-ooxml"]),
    ("poi", "test-data/spreadsheet/TestShiftRowSharedFormula.xlsx", "poi/TestShiftRowSharedFormula.xlsx", "demo", ["shared-formulas", "row-shift"]),
    ("poi", "test-data/spreadsheet/simple-monthly-budget.xlsx", "poi/simple-monthly-budget.xlsx", "demo", ["budget-model", "formulas"]),
    ("poi", "test-data/spreadsheet/WithDrawing.xlsx", "poi/WithDrawing.xlsx", "demo", ["drawings"]),
    ("poi", "test-data/spreadsheet/comments.xlsx", "poi/comments.xlsx", "demo", ["comments"]),
    ("poi", "test-data/spreadsheet/poc-xmlbomb.xlsx", "poi/adversarial/poc-xmlbomb.xlsx", "adversarial", ["xml-bomb", "entity-expansion"]),
    ("poi", "test-data/spreadsheet/xxe_in_schema.xlsx", "poi/adversarial/xxe_in_schema.xlsx", "adversarial", ["xxe"]),
    ("poi", "test-data/spreadsheet/xlsx-corrupted.xlsx", "poi/adversarial/xlsx-corrupted.xlsx", "adversarial", ["corrupted"]),
    # excelize (BSD-3-Clause)
    ("excelize", "test/CalcChain.xlsx", "excelize/CalcChain.xlsx", "demo", ["calc-chain"]),
    ("excelize", "test/SharedStrings.xlsx", "excelize/SharedStrings.xlsx", "demo", ["shared-strings"]),
    ("excelize", "test/MergeCell.xlsx", "excelize/MergeCell.xlsx", "demo", ["merged-cells"]),
    ("excelize", "test/encryptAES.xlsx", "excelize/adversarial/encryptAES.xlsx", "adversarial", ["encrypted", "aes"]),
    ("excelize", "test/encryptSHA1.xlsx", "excelize/adversarial/encryptSHA1.xlsx", "adversarial", ["encrypted", "sha1"]),
    ("excelize", "test/vbaProject.bin", "excelize/raw/vbaProject.bin", "raw", ["vba-project", "cfb"]),
]

MAX_BYTES = 2_000_000


def fetch(url: str, limit: int = MAX_BYTES) -> bytes:
    req = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(req, timeout=60) as resp:
        data = resp.read(limit + 1)
    if len(data) > limit:
        raise RuntimeError(f"file exceeds {limit} bytes: {url}")
    return data


def raw_url(base: str, repo_path: str) -> str:
    return base + urllib.parse.quote(repo_path, safe="/")


def inspect_bytes(local_path: str, data: bytes) -> dict:
    info: dict = {}
    suffix = Path(local_path).suffix.lower()
    if suffix == ".bin":
        info["magic"] = "cfb" if data.startswith(bytes.fromhex("D0CF11E0A1B11AE1")) else "unknown"
        return info
    if data[:4] not in (b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"):
        info["container"] = "not-zip"
        return info
    info["container"] = "zip"
    try:
        with zipfile.ZipFile(__import__("io").BytesIO(data)) as zf:
            infos = zf.infolist()
            info["zip_entries"] = len(infos)
            info["zip_uncompressed_bytes"] = sum(i.file_size for i in infos)
            names = [i.filename for i in infos]
            info["suspicious_names"] = [
                n for n in names
                if n.startswith("/") or ".." in n.replace("\\", "/").split("/")
            ]
            info["has_vba_project"] = any(
                n.lower() == "xl/vbaproject.bin" for n in names
            )
    except Exception as exc:  # malformed/adversarial fixtures are expected
        info["zip_error"] = type(exc).__name__
    return info


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "LICENSES").mkdir(exist_ok=True)
    manifest = {
        "schema": "teburu.wild-corpus.v1",
        "dataset": "demo-set-1",
        "created": CREATED,
        "description": (
            "First wild-corpus demo dataset assembled from pinned OOXML fixtures of "
            "Formualizer, IronCalc, OpenCalc, Elixcee, WolfXL, umya-spreadsheet, "
            "calamine, Apache POI, and excelize. See docs/plan/PRIOR-ART.md and "
            "docs/WILD-CORPUS-HOWTO.md."
        ),
        "usage_policy": [
            "Own validators first; wild files are robustness/round-trip fixtures, not a semantic oracle.",
            "Macro-enabled files are parse/preserve-only unless explicitly invoked in the sandbox; never auto-run macros.",
            "Adversarial files are parse-only under strict limits; never open them in Excel/desktop apps.",
            "Files remain under their upstream licenses; see LICENSES/ and the manifest source records.",
        ],
        "sources": {},
        "excluded_sources": [
            {"name": "HyperFormula", "reason": "No OOXML workbook fixtures found in repository at pinned commit; tests use inline data. License file also requires legal review before any reuse."},
            {"name": "formulas (vinci1it2000/formulas)", "reason": "Test fixtures exist but repository is EUPL-1.1; omitted from committed dataset pending license review."},
            {"name": "xlcalculator (bradbase/xlcalculator)", "reason": "Test fixtures exist but repository license was not detected by GitHub API (NOASSERTION); omitted pending license verification."},
            {"name": "pycel", "reason": "Repository URL used in research (dgilland/pycel) was not found on GitHub at access time."},
        ],
        "files": [],
    }

    # Fetch license/notice files.
    for sid, src in SOURCES.items():
        lic_dir = OUT / "LICENSES"
        for out_name, repo_path in src.get("license_files", {}).items():
            url = raw_url(src["base"], repo_path)
            data = fetch(url, 100_000)
            (lic_dir / out_name).write_bytes(data)
        for out_name, url in src.get("license_urls", {}).items():
            data = fetch(url, 100_000)
            (lic_dir / out_name).write_bytes(data)
    (OUT / "LICENSES" / "calamine-LICENSE.txt").write_text(CALAMINE_NOTICE)

    manifest["sources"] = {
        sid: {
            "repo": f"https://github.com/{src['repo']}",
            "commit": src["commit"],
            "license": src["license"],
            "license_files": sorted(
                list(src.get("license_files", {}).keys())
                + list(src.get("license_urls", {}).keys())
                + (["calamine-LICENSE.txt"] if sid == "calamine" else [])
            ),
        }
        for sid, src in SOURCES.items()
    }

    seen = set()
    total = 0
    for idx, (sid, repo_path, local_path, category, features) in enumerate(FILES, 1):
        if local_path in seen:
            raise RuntimeError(f"duplicate local path {local_path}")
        seen.add(local_path)
        src = SOURCES[sid]
        url = raw_url(src["base"], repo_path)
        data = fetch(url)
        dest = OUT / local_path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(data)
        sha = hashlib.sha256(data).hexdigest()
        info = inspect_bytes(local_path, data)
        entry = {
            "id": f"ds1-{idx:03d}",
            "source": sid,
            "category": category,
            "local_path": local_path,
            "repo_path": repo_path,
            "url": url,
            "bytes": len(data),
            "sha256": sha,
            "license": src["license"],
            "commit": src["commit"],
            "features": features,
            "inspection": info,
        }
        manifest["files"].append(entry)
        total += len(data)
        print(f"{entry['id']} {len(data):>8} {sha[:12]} {local_path} {info}")

    manifest["summary"] = {
        "file_count": len(manifest["files"]),
        "total_bytes": total,
        "by_source": {
            sid: sum(1 for f in manifest["files"] if f["source"] == sid)
            for sid in SOURCES
        },
        "by_category": {
            c: sum(1 for f in manifest["files"] if f["category"] == c)
            for c in sorted({f["category"] for f in manifest["files"]})
        },
    }
    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n")
    print("TOTAL", manifest["summary"])
    return 0


if __name__ == "__main__":
    sys.exit(main())
