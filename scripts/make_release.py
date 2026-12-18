"""Prepare the three Windows x64 release assets offline. Requires cryptography."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import re

from cryptography.exceptions import UnsupportedAlgorithm
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


def signing_key(private_path, public_path):
    try:
        key = serialization.load_pem_private_key(private_path.read_bytes(), password=None)
    except (TypeError, ValueError, UnsupportedAlgorithm):
        raise ValueError("Expected an unencrypted Ed25519 PEM signing key") from None
    if not isinstance(key, Ed25519PrivateKey):
        raise ValueError("Expected an Ed25519 signing key")
    public = key.public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw
    )
    if public != public_path.read_bytes():
        raise ValueError("Signing key does not match the expected public key")
    return key


def read_binary(path, limit):
    with path.open("rb") as file:
        data = file.read(limit + 1)
    if not data.startswith(b"MZ") or len(data) > limit:
        raise ValueError(f"Expected a Windows binary up to {limit} bytes")
    return data


def json_bytes(value):
    return json.dumps(value, separators=(",", ":"), sort_keys=True).encode("utf-8")


def make_release(args):
    if not re.fullmatch(r"[0-9][0-9a-zA-Z.+-]{0,63}", args.version):
        raise ValueError("Invalid version label")
    if not 1 <= args.build <= 2**32 - 1:
        raise ValueError("Build must be a positive 32-bit integer")
    key = signing_key(args.key, args.public_key)
    for asset in (args.exe, args.dll):
        if asset.samefile(args.key) or asset.samefile(args.public_key):
            raise ValueError("A key cannot be packaged as a binary")

    # Hash and publish the same in-memory bytes even if the source files change.
    exe = read_binary(args.exe, 32 * 1024 * 1024)
    dll = read_binary(args.dll, 4 * 1024 * 1024)
    payload = json_bytes({
        "product": "sub-search-windows-x64",
        "version": args.version,
        "build": args.build,
        "exe_bytes": len(exe),
        "exe_sha256": hashlib.sha256(exe).hexdigest(),
        "dll_bytes": len(dll),
        "dll_sha256": hashlib.sha256(dll).hexdigest(),
    })
    envelope = json_bytes({
        "payload": base64.b64encode(payload).decode("ascii"),
        "signature": base64.b64encode(key.sign(payload)).decode("ascii"),
    })

    args.out.mkdir()
    created = []
    try:
        for name, data in [
            ("Sub-Search.exe", exe),
            ("WebView2Loader.dll", dll),
            ("update.json", envelope),
        ]:
            path = args.out / name
            with path.open("xb") as output:
                created.append(path)
                output.write(data)
    except OSError:
        # Remove only files this run created; never delete anything else.
        for path in created:
            try:
                path.unlink()
            except OSError:
                pass
        try:
            args.out.rmdir()
        except OSError:
            pass
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--key", type=Path, required=True, help="Ed25519 PEM private key")
    parser.add_argument("--public-key", type=Path, required=True, help="Pinned raw 32-byte public key")
    parser.add_argument("--version", required=True, help="Display version, e.g. 0.9.0-preview.1")
    parser.add_argument("--build", type=int, required=True, help="Increasing build number")
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--dll", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="New output directory")
    args = parser.parse_args()
    try:
        make_release(args)
    except ValueError as error:
        parser.error(str(error))
    except OSError as error:
        parser.error(error.strerror or "Could not read inputs or write release files")


if __name__ == "__main__":
    main()
