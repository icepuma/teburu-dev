"""Release PR selection, archive integrity and promotion checks."""

import contextlib
import hashlib
import io
import json
from pathlib import Path
import shutil
import tempfile
import tomllib
import unittest
from unittest.mock import patch
import zipfile

import ci_changes
import prepare_release
import release
from release_crates import CRATES
from release_artifacts import ROOT, load_versions, write_checksums

REPO = "owner/teburu"
VERSION = load_versions(ROOT)[0]


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.head = {"ref": f"release/v{VERSION}", "sha": "a" * 40, "repo": {"full_name": REPO}}
        self.pr = {"number": 41, "head": self.head, "base": {"ref": "main"}, "merged": True,
                   "merge_commit_sha": "b" * 40}
        self.run_info = {"event": "pull_request", "id": 13, "head_sha": self.head["sha"],
                         "path": ".github/workflows/ci.yml", "head_branch": self.head["ref"],
                         "head_repository": self.head["repo"], "conclusion": "success"}
        self.event = self.root / "event.json"
        self.event.write_text(json.dumps({"action": "closed", "pull_request": self.pr}))
        self.enterContext(patch.dict("os.environ", GITHUB_REPOSITORY=REPO,
                                    GITHUB_EVENT_NAME="pull_request", GITHUB_EVENT_PATH=str(self.event),
                                    GITHUB_OUTPUT=str(self.root / "output")))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))

    def test_release_plan(self):
        self.assertEqual(ci_changes.plan(), ci_changes.ALL | {"release"})
        for key, value in (("ref", "release/main"), ("repo", {"full_name": "fork/repo"})):
            with self.assertRaises(SystemExit):
                release.release_tag(dict(self.pr, head=dict(self.head, **{key: value})), REPO)

    def test_run_selection(self):
        for key, value in (("conclusion", "failure"), ("head_sha", "wrong"),
                           ("path", "other.yml"), ("event", "push"),
                           ("head_repository", {"full_name": "fork/repo"})):
            with self.assertRaises(SystemExit):
                release.select_run([dict(self.run_info, **{key: value})], REPO, self.head)
        with self.assertRaises(SystemExit):
            release.select_run([dict(self.run_info, conclusion="cancelled"), self.run_info],
                               REPO, self.head)

    def archive(self, corrupt=False):
        stage = self.root / "stage"
        stage.mkdir()
        for name in release.assets(VERSION):
            (stage / name).write_bytes(name.encode())
        write_checksums([stage], stage / "SHA256SUMS")
        if corrupt:
            (stage / "LICENSE").write_bytes(b"modified")
        stream = io.BytesIO()
        with zipfile.ZipFile(stream, "w") as archive:
            for path in stage.iterdir():
                archive.write(path, path.name)
        return stream.getvalue()

    def test_corruption(self):
        data = self.archive(corrupt=True)
        for digest in ("wrong", "sha256:" + hashlib.sha256(data).hexdigest()):
            with self.assertRaises(SystemExit):
                release.unpack(data, digest, self.root / "dist", VERSION)

    @patch("release.api")
    @patch("release.subprocess.check_output")
    def test_restore_exact_pr_tree(self, output, api):
        tree = "d" * 40
        name = f"release-41-{self.head['sha']}-{tree}"
        data = self.archive()
        artifact = {"name": name, "id": 7, "workflow_run": {"id": 13}, "expired": False,
                    "digest": "sha256:" + hashlib.sha256(data).hexdigest()}
        for mismatch in ({"expired": True}, {"name": name + "wrong-tree"}, {"workflow_run": {"id": 14}}, {}):
            output.side_effect = [tree, self.pr["merge_commit_sha"], data]
            api.side_effect = [
                {"commit": {"verification": {"verified": True}, "tree": {"sha": tree}}},
                {"workflow_runs": [self.run_info]},
                {"total_count": 1, "artifacts": [artifact | mismatch]},
            ]
            with patch("release.ROOT", self.root), patch("release.check"), patch(
                    "release.load_versions", return_value=(VERSION, VERSION)):
                if mismatch:
                    with self.assertRaises(SystemExit):
                        release.main("restore")
                else:
                    release.main("restore")
        self.assertEqual(output.call_args.args[0][-1], f"repos/{REPO}/actions/artifacts/7/zip")
        for path in (self.root / "stage").iterdir():
            self.assertEqual(path.read_bytes(), (self.root / "dist" / path.name).read_bytes())

    @patch("release.api")
    @patch("release.subprocess.check_output")
    def test_unmerged_and_unverified(self, output, api):
        api.return_value = {"commit": {"verification": {"verified": False}}}
        for merged in (False, True):
            self.pr["merged"] = merged
            self.event.write_text(json.dumps({"action": "closed", "pull_request": self.pr}))
            output.side_effect = ["tree", self.pr["merge_commit_sha"]]
            with self.assertRaises(SystemExit):
                release.main("restore")
        api.assert_called_once()

    @patch("release.restore")
    @patch("release.api")
    def test_crates_require_tag_and_published_bytes(self, api, restore):
        tag = f"v{VERSION}"
        merged = {"commit": {"tree": {"sha": "original"}, "verification": {"verified": True}}}
        assets = []
        for crate in CRATES:
            path = self.root / f"{crate}-{VERSION}.crate"
            path.write_bytes(b"verified")
            assets.append({"name": path.name, "digest": "sha256:" + release.sha256_file(path)})
        published = {"draft": False, "tag_name": tag, "assets": assets}
        ref = {"object": {"sha": self.pr["merge_commit_sha"]}}
        api.side_effect = [self.pr, {"object": {"sha": "other"}}]
        with self.assertRaises(SystemExit):
            release.restore_crates(REPO, "41", self.root)
        restore.assert_not_called()
        api.side_effect = [self.pr, ref, merged, published]
        release.restore_crates(REPO, "41", self.root)
        restore.assert_called_once_with(REPO, self.pr, f"release-41-{self.head['sha']}-original",
                                        self.root, VERSION)
        assets[0]["digest"] = "wrong"
        api.side_effect = [self.pr, ref, merged, published]
        with self.assertRaises(SystemExit):
            release.restore_crates(REPO, "41", self.root)

    @patch.dict("os.environ", GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_REF="refs/pull/41/merge")
    @patch("release.restore_crates")
    def test_crate_dispatch_rejects_pr_ref(self, restore):
        with self.assertRaises(SystemExit):
            release.main("restore-crates")
        restore.assert_not_called()

    def test_prepare(self):
        for path in ("Cargo.toml", "packages/teburu-wasm/package.json", "CHANGELOG.md"):
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / path, self.root / path)
        prepare_release.update_versions(self.root, "99.1.2")
        self.assertEqual(load_versions(self.root), ("99.1.2", "99.1.2"))
        self.assertIn('path = "crates/teburu", version = "99.1.2"', (self.root / "Cargo.toml").read_text())
        self.assertEqual((self.root / "CHANGELOG.md").read_text().count("## [99.1.2]"), 1)

    def test_generated_workflows(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        publish = (ROOT / ".github/workflows/release.yml").read_text()
        for target in release.TARGETS:
            self.assertIn(f"target: {target}", ci)
        self.assertNotIn("contents: write", ci)
        self.assertNotIn("npm publish", ci)
        self.assertIn("github.event.pull_request.merged == true", publish)
        self.assertIn("scripts/release.py restore", publish)
        expected = set()
        for manifest in (ROOT / "crates").glob("*/Cargo.toml"):
            pkg = tomllib.loads(manifest.read_text())["package"]
            if pkg.get("publish") is not False:
                expected.add(pkg["name"])
        self.assertCountEqual(expected, CRATES)
        self.assertIn("scripts/release_crates.py check", ci)
        self.assertNotIn("CRATES_IO_BOOTSTRAP_TOKEN", ci)
        crates = publish.split("  publish-crates:\n", 1)[1]
        self.assertNotIn("CRATES_IO_BOOTSTRAP_TOKEN", publish)
        self.assertNotIn("steps.publish-crates.outputs.tag", crates)
        self.assertIn("id-token: write", crates)
        self.assertEqual(crates.count("scripts/release_crates.py publish"), 1)
        self.assertEqual(crates.count("CARGO_REGISTRY_TOKEN:"), 1)
        self.assertIn("CARGO_REGISTRY_TOKEN: ${{ steps.auth.outputs.token }}", crates)
        auth = crates.index("uses: rust-lang/crates-io-auth-action@")
        self.assertLess(crates.index("scripts/release.py restore-crates"), auth)
        self.assertLess(auth, crates.index("scripts/release_crates.py publish"))
        self.assertIn("github.event_name == 'pull_request' && github.event.pull_request.merged == true", publish)
        self.assertIn("gh workflow run release.yml --ref main", publish)
        self.assertIn("github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main'", publish)
        self.assertIn("environment: crates-io", publish)
        self.assertIn("scripts/release.py restore-crates", publish)
        for command in ("cargo ", "bun pm pack", "dry_run"):
            self.assertNotIn(command, publish)
