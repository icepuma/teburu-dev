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
        self.clock = self.enterContext(patch("release_crates.time.monotonic", return_value=10))
        self.enterContext(patch("release_crates._next_request", 0))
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
    def test_no_fixed_delays_between_confirmed_uploads(self, registry):
        first = self.record("first", self.package("first"))
        second = self.record("second", self.package("second"))
        registry.side_effect = [None, None, {}, first, {}, second]
        crates.publish(self.directory, "0.1.0", True)
        self.assertEqual([c.args[0] for c in registry.call_args_list],
                         ["first", "second", "new", "first", "new", "second"])
        crates.time.sleep.assert_not_called()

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

    @patch("release_crates.time.monotonic")
    def test_bursts_and_refills(self, clock):
        for burst, interval in ((5, 600), (30, 60)):
            with self.subTest(burst=burst):
                clock.return_value = 0
                crates.time.sleep.reset_mock()
                def advance(seconds):
                    clock.return_value += seconds
                crates.time.sleep.side_effect = advance
                limit = crates.UploadLimit(burst, interval)
                for _ in range(burst):
                    limit.wait()
                    limit.accepted()
                    advance(1)
                crates.time.sleep.assert_not_called()
                limit.wait()
                crates.time.sleep.assert_called_once_with(interval - burst)
                limit.accepted()
                advance(interval)
                limit.wait()
                self.assertEqual(crates.time.sleep.call_count, 1)
                advance(100 * interval)
                for _ in range(burst):
                    limit.wait()
                self.assertEqual(crates.time.sleep.call_count, 1)
                limit.wait()
                crates.time.sleep.assert_called_with(interval)

    @patch("release_crates.time.monotonic", return_value=100)
    def test_exhausted_account_does_not_repeat_burst(self, _clock):
        limit = crates.UploadLimit(5, 600)
        limit.wait()
        limit.throttled()
        limit.accepted()
        limit.wait()
        crates.time.sleep.assert_called_once_with(600)

    @patch("release_crates.time.time", return_value=10)
    def test_retry_after(self, _clock):
        self.assertEqual(crates.retry_delay(None, 60), 60)
        self.assertEqual(crates.retry_delay("0", 600), 0)
        self.assertEqual(crates.retry_delay("Thu, 01 Jan 1970 00:01:00 GMT", 600), 50)
        self.assertEqual(crates.retry_delay("invalid", 60), 60)

    @patch("release_crates.http.client.HTTPSConnection")
    def test_throttled_upload_waits_then_retries(self, connection):
        response = Mock(status=200)
        throttled = Mock(status=429)
        throttled.getheader.return_value = "605"
        response.read.return_value = b"{}"
        connection.return_value.getresponse.side_effect = [throttled, response]
        crates.registry("new", b"bytes")
        crates.time.sleep.assert_called_once_with(605)

    @patch("release_crates.http.client.HTTPSConnection")
    def test_no_sleep_after_last_throttled_attempt(self, connection):
        throttled = Mock(status=429)
        throttled.getheader.return_value = "20"
        connection.return_value.getresponse.return_value = throttled
        with self.assertRaises(SystemExit):
            crates.registry("new", b"bytes")
        self.assertEqual(crates.time.sleep.call_count, 4)

    @patch("release_crates.http.client.HTTPSConnection")
    def test_only_wait_for_remaining_request_interval(self, connection):
        connection.return_value.getresponse.return_value = Mock(status=404)
        crates.registry("first")
        self.clock.return_value = 10.75
        crates.registry("second")
        self.clock.return_value = 13
        crates.registry("third")
        crates.time.sleep.assert_called_once_with(0.25)

    @patch("release_crates.http.client.HTTPSConnection")
    def test_zero_retry_after_does_not_add_delay_to_slow_request(self, connection):
        throttled = Mock(status=429)
        throttled.getheader.return_value = "0"
        response = Mock(status=200)
        response.read.return_value = b"{}"
        connection.return_value.getresponse.side_effect = [throttled, response]
        self.clock.side_effect = [10, 10, 12, 12, 12]
        crates.registry("new", b"bytes")
        crates.time.sleep.assert_not_called()

    @patch("release_crates.CRATES", ("first", "second"))
    @patch("release_crates.registry")
    def test_confirmation_timeout_blocks_next_upload(self, registry):
        self.package("first")
        self.package("second")

        def unavailable(name, body=None, **kwargs):
            if name == "first" and registry.call_count > 2:
                self.clock.return_value += 150
            return None

        registry.side_effect = unavailable
        with self.assertRaises(SystemExit):
            crates.publish(self.directory, "0.1.0", True)
        self.assertEqual([c.args[0] for c in registry.call_args_list],
                         ["first", "second", "new", "first"])
