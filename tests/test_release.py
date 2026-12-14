"""Offline tests for the release packager. All keys and files are synthetic."""
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric import ed25519


SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "make_release.py"


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.out = self.root / "release"
        key = ed25519.Ed25519PrivateKey.generate()
        self.public = key.public_key()
        self.pem = key.private_bytes(
            serialization.Encoding.PEM,
            serialization.PrivateFormat.PKCS8,
            serialization.NoEncryption(),
        )
        (self.root / "key.pem").write_bytes(self.pem)
        (self.root / "public.bin").write_bytes(self.public.public_bytes(
            serialization.Encoding.Raw, serialization.PublicFormat.Raw
        ))
        (self.root / "browser.exe").write_bytes(b"MZ\x00synthetic executable")
        (self.root / "loader.dll").write_bytes(b"MZ\x00synthetic loader")

    def package(self, **overrides):
        options = {
            "key": "key.pem", "public-key": "public.bin",
            "version": "0.9.0-preview.1", "build": "9001",
            "exe": "browser.exe", "dll": "loader.dll", "out": "release",
        }
        options.update(overrides)
        command = [sys.executable, str(SCRIPT)]
        for name, value in options.items():
            command.extend(["--" + name, value])
        result = subprocess.run(command, cwd=self.root, capture_output=True)
        for line in self.pem.splitlines():
            self.assertNotIn(line, result.stdout + result.stderr)
        return result

    def test_only_signed_metadata_and_the_two_exact_binaries_are_packaged(self):
        result = self.package()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            {p.name for p in self.out.iterdir()},
            {"update.json", "Sub-Search.exe", "WebView2Loader.dll"},
        )
        raw = (self.out / "update.json").read_bytes()
        self.assertLessEqual(len(raw), 8192)
        envelope = json.loads(raw)
        self.assertEqual(set(envelope), {"payload", "signature"})
        payload = base64.b64decode(envelope["payload"], validate=True)
        self.public.verify(base64.b64decode(envelope["signature"], validate=True), payload)
        expected = {
            "product": "sub-search-windows-x64",
            "version": "0.9.0-preview.1",
            "build": 9001,
        }
        for name, source, target in [
            ("exe", "browser.exe", "Sub-Search.exe"),
            ("dll", "loader.dll", "WebView2Loader.dll"),
        ]:
            data = (self.root / source).read_bytes()
            self.assertEqual((self.out / target).read_bytes(), data)
            expected[name + "_bytes"] = len(data)
            expected[name + "_sha256"] = hashlib.sha256(data).hexdigest()
        self.assertEqual(json.loads(payload), expected)

    def test_does_not_reuse_an_existing_directory(self):
        self.out.mkdir()
        marker = self.out / "update.json"
        marker.write_bytes(b"keep")
        self.assertNotEqual(self.package().returncode, 0)
        self.assertEqual(list(self.out.iterdir()), [marker])
        self.assertEqual(marker.read_bytes(), b"keep")

    def test_rejects_wrong_public_key_or_invalid_private_key(self):
        (self.root / "other.bin").write_bytes(bytes(32))
        for options in [{"public-key": "other.bin"}, {"key": "other.bin"}]:
            with self.subTest(options=options):
                self.assertNotEqual(self.package(**options).returncode, 0)
                self.assertFalse(self.out.exists())

    def test_rejects_unusable_metadata_and_files_before_writing(self):
        (self.root / "empty.exe").touch()
        with (self.root / "large.dll").open("wb") as file:
            file.truncate(4 * 1024 * 1024 + 1)
        for options in [
            {"build": "0"}, {"build": str(2**32)}, {"version": "0.9\nupdate"},
            {"version": "1" * 65}, {"exe": "key.pem"}, {"dll": "public.bin"},
            {"exe": "empty.exe"}, {"dll": "large.dll"},
        ]:
            with self.subTest(options=options):
                self.assertNotEqual(self.package(**options).returncode, 0)
                self.assertFalse(self.out.exists())


if __name__ == "__main__":
    unittest.main()
