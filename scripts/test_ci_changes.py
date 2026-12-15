"""Tests for CI job selection and the required status check."""

import json
import subprocess
import unittest
from unittest.mock import patch

from ci_changes import ALL, NATIVE, plan, select, verify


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

    def test_isolated_changes(self):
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

    def test_combined_job_and_full_run(self):
        for plan in [[], ["metadata"], ["wasm-package"], sorted(ALL)]:
            results = {job: {"result": "success" if job in plan else "skipped"} for job in NATIVE}
            results["validation"] = {"result": "success" if plan else "skipped"}
            results["changes"] = {"result": "success", "outputs": {"plan": json.dumps(plan)}}
            verify(results)
            results["changes"]["result"] = "failure"
            with self.assertRaises(SystemExit):
                verify(results)

    def test_shared_or_unknown_input_runs_everything(self):
        for path in ["Cargo.lock", "crates/teburu/src/lib.rs", "docs/CLI.md",
                     "docs/schema/bundle-v1.md", "jobs_ci.cue", "new-file"]:
            self.assertEqual(select(["AGENTS.md", path]), ALL)

    def test_only_planned_skips_pass(self):
        results = {job: {"result": "skipped"} for job in NATIVE | {"validation"}}
        results["changes"] = {"result": "success", "outputs": {"plan": json.dumps(["nextest"])}}
        results["nextest"]["result"] = "success"
        verify(results)
        for status in ["failure", "cancelled", "skipped"]:
            results["nextest"]["result"] = status
            with self.assertRaises(SystemExit):
                verify(results)
        del results["nextest"]
        with self.assertRaises(SystemExit):
            verify(results)
