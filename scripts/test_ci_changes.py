"""Tests for CI job selection and the required status check."""

import json
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

from ci_changes import ALL, JOBS, RELEASE, plan, select, verify


class ChangesTest(unittest.TestCase):
    @patch.dict("os.environ", GITHUB_EVENT_NAME="pull_request", GITHUB_EVENT_PATH="event.json")
    @patch("ci_changes.Path.read_text", return_value='{"pull_request":{"base":{"sha":"abc"}}}')
    @patch("ci_changes.subprocess.run")
    def test_merge_diff_and_missing_base(self, run, _read):
        run.return_value = subprocess.CompletedProcess([], 0, stdout=b"AGENTS.md\0README.md\0")
        self.assertEqual(plan(), {"metadata"})
        self.assertEqual(run.call_args.args[0][-3:], ["abc", "HEAD", "--"])
        run.return_value = subprocess.CompletedProcess([], 128)
        self.assertEqual(plan(), ALL)

    @patch.dict("os.environ", GITHUB_EVENT_NAME="workflow_dispatch")
    def test_manual_runs_all_checks(self):
        self.assertEqual(plan(), ALL)

    def test_generated_pack_downloads(self):
        workflow = (Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml").read_text()
        for pack in ("core", "functions", "runtime"):
            self.assertIn(f"- pack: {pack}", workflow)
            self.assertIn(f"name: wasm-{pack}", workflow)
            self.assertIn(f"path: packages/teburu-wasm/pkg-{pack}", workflow)

    def test_isolated_changes(self):
        self.assertEqual(select(["packages/site/src/Inspector.vue"]), {"wasm-package"})
        self.assertEqual(select(["CONTRIBUTING.md"]), set())
        self.assertEqual(select(["packages/teburu-wasm/index.ts"]), {"wasm-package"})
        self.assertEqual(select(["docs/coverage/baseline.json"]), {"coverage"})
        self.assertEqual(select(["README.md", "packages/teburu-wasm/bun.lock"]),
                         {"metadata", "wasm-package"})
        self.assertEqual(select(["packages/teburu-wasm/schema.generated.d.ts"]),
                         {"metadata", "wasm-package"})

    def test_native_leaf_avoids_package_builds(self):
        self.assertEqual(select(["crates/teburu-cli/src/main.rs"]),
                         {"metadata", "nextest", "msrv", "coverage", "clippy", "feature-matrix"})

    def test_required_jobs_follow_the_plan(self):
        browser = {"validation", "wasm-variants", "wasm-package", "wasm-node", "wasm-size", "playwright"}
        for selected, required in [
            ([], set()),
            (["metadata"], {"validation"}),
            (["wasm-package"], browser),
            (["metadata", "wasm-package"], browser),
            (["coverage"], {"coverage"}),
            (sorted(ALL), JOBS),
            (sorted(ALL | {"release"}), JOBS | RELEASE),
        ]:
            with self.subTest(selected=selected):
                results = {job: {"result": "success" if job in required else "skipped"}
                           for job in JOBS | RELEASE}
                results["changes"] = {"result": "success", "outputs": {"plan": json.dumps(selected)}}
                verify(results)
                for job in required | {"changes"}:
                    for status in ("failure", "cancelled", "skipped"):
                        results[job]["result"] = status
                        with self.assertRaises(SystemExit):
                            verify(results)
                    results[job]["result"] = "success"

    def test_shared_or_unknown_input_runs_everything(self):
        for path in ["Cargo.lock", "crates/teburu/src/lib.rs", "docs/CLI.md",
                     "docs/schema/bundle-v1.md", "jobs_ci.cue", "new-file"]:
            self.assertEqual(select(["AGENTS.md", path]), ALL)

    def test_unplanned_or_missing_job_fails(self):
        results = {job: {"result": "skipped"} for job in JOBS | RELEASE}
        results["changes"] = {"result": "success", "outputs": {"plan": "[]"}}
        results["playwright"]["result"] = "success"
        with self.assertRaises(SystemExit):
            verify(results)
        del results["playwright"]
        with self.assertRaises(SystemExit):
            verify(results)
