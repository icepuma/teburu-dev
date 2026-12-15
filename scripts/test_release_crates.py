"""Registry tests use local archives and simulated responses only."""

import hashlib
import io
import json
from pathlib import Path
import struct
import tarfile
import tempfile
import unittest
from unittest.mock import Mock, patch

import release_crates as crates


class CrateTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.directory = Path(temp.name)
        self.enterContext(patch("release_crates.time.sleep"))
        self.enterContext(patch.dict("os.environ", CARGO_REGISTRY_TOKEN="test"))
        self.enterContext(patch("sys.stderr", io.StringIO()))

    def package(self, name):
        path = self.directory / f"{name}-0.1.0.crate"
        with tarfile.open(path, "w:gz") as archive:
            manifest = (f'[package]\nname="{name}"\nversion="0.1.0"\n'
                        f'repository="{crates.REPO_URL}"\nreadme="README.md"\n')
            for filename, data in [("Cargo.toml", manifest.encode()), ("README.md", b"sample")]:
                info = tarfile.TarInfo(f"{name}-0.1.0/{filename}")
                info.size = len(data)
                archive.addfile(info, io.BytesIO(data))
        return path.read_bytes()

    def record(self, name, data):
        return {"crate": {"name": name, "repository": crates.REPO_URL},
                "versions": [{"num": "0.1.0", "yanked": False,
                              "checksum": hashlib.sha256(data).hexdigest()}]}

    @patch("release_crates.CRATES", ("first", "second"))
    @patch("release_crates.registry")
    def test_conflict_blocks_every_upload(self, registry):
        self.package("first")
        self.package("second")
        registry.side_effect = [None, self.record("second", b"other")]
        with self.assertRaises(SystemExit):
            crates.publish(self.directory, "0.1.0", True)
        self.assertEqual([call.args for call in registry.call_args_list], [("first",), ("second",)])

    @patch("release_crates.CRATES", ("first", "second"))
    @patch("release_crates.registry")
    def test_resume_exact_archive(self, registry):
        first = self.package("first")
        second = self.package("second")
        registry.side_effect = [self.record("first", first), None, {}, None, self.record("second", second)]
        crates.publish(self.directory, "0.1.0", True)
        uploads = [c.args for c in registry.call_args_list if c.args[0] == "new"]
        self.assertEqual(len(uploads), 1)
        body = uploads[0][1]
        end = 4 + struct.unpack("<I", body[:4])[0]
        self.assertEqual(json.loads(body[4:end]), {"name": "second", "vers": "0.1.0",
                                                  "readme": "sample", "readme_file": "README.md"})
        self.assertEqual(body[end:], struct.pack("<I", len(second)) + second)

    @patch("release_crates.CRATES", ("first",))
    @patch("release_crates.registry", return_value=None)
    def test_dry_run_never_uploads(self, registry):
        self.package("first")
        crates.publish(self.directory, "0.1.0", False)
        registry.assert_called_once_with("first")

    @patch("release_crates.http.client.HTTPSConnection")
    def test_throttled_upload_waits_then_retries(self, connection):
        response = Mock(status=200)
        throttled = Mock(status=429)
        throttled.getheader.return_value = "605"
        response.read.return_value = b"{}"
        connection.return_value.getresponse.side_effect = [throttled, response]
        crates.registry("new", b"bytes")
        crates.time.sleep.assert_called_once_with(605)
