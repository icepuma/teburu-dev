"""Offline checks for the manifest-driven fixture downloads."""
import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import fetch_demo_set_1 as corpus


class RestoreFixtures(unittest.TestCase):
    def setUp(self):
        self.root = corpus.OUT
        self.entries = json.loads((self.root / "manifest.json").read_text())["files"]
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.out = Path(directory.name).resolve()
        target = patch.object(corpus, "OUT", self.out)
        target.start()
        self.addCleanup(target.stop)

    def test_restore_all_from_local_bytes(self):
        with contextlib.redirect_stdout(io.StringIO()):
            for entry in self.entries:
                local = entry["local_path"]
                data = (self.root / local).read_bytes()
                with patch.object(corpus, "fetch", return_value=data) as fetch:
                    corpus.restore_fixture(entry)
                    fetch.assert_called_once_with(entry["url"])
                self.assertEqual((self.out / local).read_bytes(), data)

    def test_reject_bad_metadata_before_download(self):
        entry = self.entries[0]
        with patch.object(corpus, "fetch") as fetch:
            for field, value in [
                ("url", "https://example.invalid/"),
                ("commit", "main"),
                ("license", "unknown"),
                ("fetch_policy", "local-only"),
                ("redistribution", "external"),
                ("local_path", "manifest.json"),
                ("local_path", entry["source"] + "/../escape.xlsx"),
            ]:
                with self.subTest(field=field), self.assertRaises(ValueError):
                    corpus.restore_fixture({**entry, field: value})
            fetch.assert_not_called()

    def test_bad_download_preserves_existing_file(self):
        entry = self.entries[0]
        dest = self.out / entry["local_path"]
        dest.parent.mkdir()
        dest.write_bytes(b"existing")
        for data in [b"", bytes(entry["bytes"])]:
            with patch.object(corpus, "fetch", return_value=data), self.assertRaises(ValueError):
                corpus.restore_fixture(entry)
            self.assertEqual(dest.read_bytes(), b"existing")


if __name__ == "__main__":
    unittest.main()
