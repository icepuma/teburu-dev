#!/usr/bin/env python3
"""Coverage gate for Teburu critical crates.

Reads an LCOV report (from `cargo llvm-cov`), computes line coverage per
workspace crate, and enforces:

1. each critical crate is at or above its configured minimum percentage;
2. overall line coverage (excluding benchmark/WASM-harness crates that are
   exercised by separate jobs) is at or above the overall minimum;
3. no critical crate or the overall total drops more than the ratchet
   tolerance (percentage points) below the checked-in baseline.

With `--update-baseline`, writes the measured values into the baseline file
while preserving configured minimum thresholds. The script is dependency-free
(Python 3 standard library only) so it runs on any CI runner.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from collections import defaultdict
from pathlib import Path

EXCLUDED_CRATES = {"teburu-bench", "teburu-wasm"}


def parse_lcov(path: Path) -> dict[str, tuple[int, int]]:
    """Return crate -> (hit_lines, total_lines) from an LCOV file."""
    counts: dict[str, list[int]] = defaultdict(lambda: [0, 0])
    current: str | None = None
    with path.open(encoding="utf-8") as handle:
        for raw in handle:
            line = raw.strip()
            if line.startswith("SF:"):
                source = line[3:]
                parts = Path(source).parts
                if "crates" in parts:
                    index = parts.index("crates")
                    current = parts[index + 1] if index + 1 < len(parts) else None
                else:
                    current = parts[0] if parts else None
            elif line.startswith("DA:") and current is not None:
                try:
                    _, count_text = line[3:].split(",", 1)
                    count = int(count_text.split(",", 1)[0])
                except ValueError:
                    continue
                counts[current][1] += 1
                if count > 0:
                    counts[current][0] += 1
            elif line == "end_of_record":
                current = None
    return {crate: (values[0], values[1]) for crate, values in counts.items()}


def percent(hit: int, total: int) -> float:
    return 0.0 if total == 0 else 100.0 * hit / total


def format_percent(value: float) -> str:
    return f"{value:.2f}%"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lcov", default="lcov.info", type=Path)
    parser.add_argument(
        "--baseline",
        default=Path("docs/coverage/baseline.json"),
        type=Path,
    )
    parser.add_argument("--update-baseline", action="store_true")
    parser.add_argument("--markdown", type=Path, default=None)
    parser.add_argument(
        "--docs",
        default=Path("docs/COVERAGE.md"),
        type=Path,
        help="Checked-in coverage table to verify against the baseline",
    )
    args = parser.parse_args()

    if not args.lcov.is_file():
        print(f"coverage gate: missing LCOV report at {args.lcov}", file=sys.stderr)
        return 2

    coverage = parse_lcov(args.lcov)
    if not coverage:
        print("coverage gate: no crate source records found in LCOV report", file=sys.stderr)
        return 2

    if args.baseline.is_file():
        baseline = json.loads(args.baseline.read_text(encoding="utf-8"))
    else:
        baseline = {
            "schema": "teburu.coverage.baseline.v1",
            "ratchet_tolerance_points": 0.5,
            "overall_min_percent": 0.0,
            "critical_crates": {},
        }

    tolerance = float(baseline.get("ratchet_tolerance_points", 0.5))
    overall_min = float(baseline.get("overall_min_percent", 0.0))
    critical: dict[str, dict[str, float]] = baseline.get("critical_crates", {})

    overall_hit = sum(hit for crate, (hit, _) in coverage.items() if crate not in EXCLUDED_CRATES)
    overall_total = sum(total for crate, (_, total) in coverage.items() if crate not in EXCLUDED_CRATES)
    overall_percent = percent(overall_hit, overall_total)

    failures: list[str] = []
    rows: list[tuple[str, float, float | None, float | None]] = []

    if overall_total == 0:
        failures.append("overall: no non-excluded source lines measured")
    else:
        if overall_percent < overall_min:
            failures.append(
                f"overall: {format_percent(overall_percent)} < minimum {format_percent(overall_min)}"
            )
        overall_baseline = baseline.get("overall_baseline_percent")
        if overall_baseline is not None and overall_percent + tolerance < float(overall_baseline):
            failures.append(
                f"overall: {format_percent(overall_percent)} regressed more than {tolerance:.2f}pp "
                f"below baseline {format_percent(float(overall_baseline))}"
            )
        rows.append(("overall", overall_percent, overall_min, overall_baseline))

    for crate in sorted(critical):
        config = critical[crate]
        min_percent = float(config.get("min_percent", 0.0))
        previous = config.get("baseline_percent")
        if crate not in coverage:
            failures.append(f"{crate}: missing from LCOV report")
            rows.append((crate, 0.0, min_percent, previous))
            continue
        hit, total = coverage[crate]
        value = percent(hit, total)
        if value < min_percent:
            failures.append(f"{crate}: {format_percent(value)} < minimum {format_percent(min_percent)}")
        if previous is not None and value + tolerance < float(previous):
            failures.append(
                f"{crate}: {format_percent(value)} regressed more than {tolerance:.2f}pp "
                f"below baseline {format_percent(float(previous))}"
            )
        rows.append((crate, value, min_percent, previous))

    if args.update_baseline:
        baseline["schema"] = "teburu.coverage.baseline.v1"
        baseline["updated"] = "2026-12-15"
        baseline["ratchet_tolerance_points"] = tolerance
        baseline["overall_min_percent"] = overall_min
        baseline["overall_baseline_percent"] = round(overall_percent, 2)
        for crate in critical:
            if crate in coverage:
                hit, total = coverage[crate]
                critical[crate]["baseline_percent"] = round(percent(hit, total), 2)
        baseline["critical_crates"] = critical
        args.baseline.parent.mkdir(parents=True, exist_ok=True)
        args.baseline.write_text(json.dumps(baseline, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(f"coverage gate: wrote baseline to {args.baseline}")

    if args.docs.is_file():
        doc_rows: dict[str, tuple[float, float]] = {}
        for line in args.docs.read_text(encoding="utf-8").splitlines():
            cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
            if len(cells) != 3 or not line.startswith("|"):
                continue
            scope = cells[0].strip("`").split()[0] if cells[0] else ""
            if not scope or scope == "Scope":
                continue
            try:
                doc_rows[scope] = (
                    float(cells[1].rstrip("%")),
                    float(cells[2].rstrip("%")),
                )
            except ValueError:
                continue
        expected_rows: list[tuple[str, float, float]] = []
        if baseline.get("overall_baseline_percent") is not None:
            expected_rows.append(
                (
                    "overall",
                    round(float(baseline["overall_baseline_percent"]), 2),
                    round(float(baseline.get("overall_min_percent", 0.0)), 2),
                )
            )
        for crate, config in sorted(critical.items()):
            if config.get("baseline_percent") is not None:
                expected_rows.append(
                    (
                        crate,
                        round(float(config["baseline_percent"]), 2),
                        round(float(config.get("min_percent", 0.0)), 2),
                    )
                )
        for name, baseline_value, min_value in expected_rows:
            documented = doc_rows.get(name)
            if documented is None:
                failures.append(f"docs/COVERAGE.md: missing threshold row for {name}")
            elif documented != (baseline_value, min_value):
                failures.append(
                    f"docs/COVERAGE.md: {name} row {documented} != baseline {(baseline_value, min_value)}"
                )

    lines = [
        "| Scope | Line coverage | Minimum | Baseline |",
        "|---|---:|---:|---:|",
    ]
    for name, value, minimum, previous in rows:
        lines.append(
            f"| `{name}` | {format_percent(value)} | "
            f"{format_percent(minimum) if minimum is not None else 'n/a'} | "
            f"{format_percent(float(previous)) if previous is not None else 'n/a'} |"
        )
    table = "\n".join(lines)
    print(table)

    if args.markdown is not None:
        args.markdown.parent.mkdir(parents=True, exist_ok=True)
        args.markdown.write_text(table + "\n", encoding="utf-8")
    step_summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if step_summary:
        with open(step_summary, "a", encoding="utf-8") as handle:
            handle.write("## Coverage\n\n" + table + "\n")

    if failures:
        print("\ncoverage gate failed:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print("\ncoverage gate: OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
