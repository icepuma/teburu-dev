"""Plan GitHub jobs for a merge diff and validate their results."""

import json
import os
from pathlib import Path
import subprocess
import sys

NATIVE = {"nextest", "msrv", "coverage", "bench-smoke", "clippy", "feature-matrix", "api-semver"}
BROWSER = {"wasm-variants", "wasm-package", "wasm-node", "wasm-size", "playwright"}
JOBS = NATIVE | BROWSER | {"validation"}
ALL = NATIVE | {"metadata", "wasm-package"}
RELEASE = {"release-cli", "release-packages", "release-artifacts"}
PROSE = {
    "AGENTS.md", "CHANGELOG.md", "CODE_OF_CONDUCT.md", "CONTRIBUTING.md",
    "SECURITY.md", "SUPPORT.md", "llms.txt", "docs/ARCHITECTURE.md",
    "docs/BRANCH-PROTECTION.md", "docs/MAINTENANCE.md", "docs/README.md",
}


def select(paths):
    jobs = set()
    for path in paths:
        if path in PROSE or path.startswith(".github/ISSUE_TEMPLATE/"):
            continue
        if path.startswith(("packages/site/", "packages/teburu-wasm/", "examples/wasm-worker/")):
            jobs.add("wasm-package")
            if path == "packages/teburu-wasm/schema.generated.d.ts":
                jobs.add("metadata")
        elif path in {"README.md", "docs/GOVERNANCE.md", "docs/RELEASE.md", "deny.toml"}:
            jobs.add("metadata")
        elif path == "docs/benchmarks/wasm-sizes.json":
            jobs.add("wasm-package")
        elif path in {"docs/coverage/baseline.json", "docs/COVERAGE.md", "scripts/coverage_gate.py"}:
            jobs.add("coverage")
        elif path in {"docs/api/public-api-1.0.0.txt", "scripts/semver_gate.sh"}:
            jobs.add("api-semver")
        elif path == "scripts/feature_powerset.sh":
            jobs.add("feature-matrix")
        elif path.startswith(("crates/teburu-cli/src/", "crates/teburu-webservice/src/")):
            # Both crates are native leaf consumers. The feature job still
            # checks the whole workspace for wasm32 compatibility.
            jobs.update({"metadata", "nextest", "msrv", "coverage", "clippy", "feature-matrix"})
        else:
            # Unknown paths, toolchains and shared sources require every check.
            return ALL
    return jobs


def plan():
    if os.getenv("GITHUB_EVENT_NAME") not in {"pull_request", "merge_group", "push"}:
        return ALL
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    pr = event.get("pull_request", {})
    head = pr.get("head", {})
    if (head.get("ref", "").startswith("release/")
            and (head.get("repo") or {}).get("full_name") == os.environ.get("GITHUB_REPOSITORY")
            and pr["base"].get("ref") == "main"):
        from release import release_tag
        from release_artifacts import ROOT, check
        check(ROOT, release_tag(pr, os.environ["GITHUB_REPOSITORY"]))
        return ALL | {"release"}
    base = (event.get("pull_request", {}).get("base", {}).get("sha")
            or event.get("merge_group", {}).get("base_sha") or event.get("before"))
    # Compare the checked-out merge result to its base. A shallow checkout can
    # lack the base of a multi-commit push. In that case run all jobs.
    if not base:
        return ALL
    diff = subprocess.run(
        ["git", "diff", "--no-renames", "--name-only", "-z", base, "HEAD", "--"],
        stdout=subprocess.PIPE, check=False,
    )
    if diff.returncode:
        return ALL
    return select(os.fsdecode(path) for path in diff.stdout.split(b"\0") if path)


def verify(results):
    if set(results) != JOBS | RELEASE | {"changes"} or results["changes"]["result"] != "success":
        raise SystemExit("Missing CI results or failed change detection")
    selected = json.loads(results["changes"]["outputs"]["plan"])
    if not isinstance(selected, list) or not set(selected) <= ALL | {"release"}:
        raise SystemExit("Unknown CI job")
    expected = set(selected) & NATIVE
    if "wasm-package" in selected:
        expected.update(BROWSER)
    if "metadata" in selected or "wasm-package" in selected:
        expected.add("validation")
    if "release" in selected:
        if set(selected) != ALL | {"release"}:
            raise SystemExit("Release PR requires full CI")
        expected.update(RELEASE)
    for job in sorted(JOBS | RELEASE):
        wanted = "success" if job in expected else "skipped"
        actual = results[job]["result"]
        if actual != wanted:
            raise SystemExit(f"{job}: expected {wanted}, got {actual}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--check"]:
        verify(json.loads(os.environ["JOB_RESULTS"]))
    else:
        output = "plan=" + json.dumps(sorted(plan()))
        print(output)
        if "GITHUB_OUTPUT" in os.environ:
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
                print(output, file=stream)
