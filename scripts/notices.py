"""Refresh THIRD-PARTY.txt from the locked, locally cached crates."""

import argparse
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
NOTICES = ROOT / "THIRD-PARTY.txt"
SEPARATOR = "-" * 78 + "\n"

# These crate archives omit their licence files. Retain the reviewed texts
# for these versions only. A new version without a licence needs review.
MANUAL = {
    "flatbuffers 25.12.19",
    "seahash 4.1.0",
    "webview2-com 0.39.1",
    "webview2-com-macros 0.8.1",
    "webview2-com-sys 0.39.1",
}


def render(previous):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--frozen", "--format-version=1"], cwd=ROOT
    ))
    root = metadata["resolve"]["root"]
    packages = metadata["packages"]
    version = next(p["version"] for p in packages if p["id"] == root)
    version = re.sub(r"^(\d+\.\d+)\.0-preview\.(\d+)$", r"\1 preview \2", version)

    header, rust = previous.split("Rust dependencies\n\n")
    loader = header.split("\n\n", 1)[1]
    manual = {}
    for block in rust.split("Licence texts\n\n")[1].split(SEPARATOR)[1:]:
        names, text = block.strip().split("\n\n", 1)
        for name in names.split(", "):
            if name in MANUAL:
                manual[name] = text

    parts = [
        f"Sub Search {version}  |  Third-party software",
        loader.rstrip("\n"),
        "Rust dependencies",
        "Cargo.lock includes dependencies for optional features and other platforms. "
        "The links below provide the source of each unmodified crate, including "
        "adblock under the MPL-2.0. Microsoft supplies and updates the WebView2 "
        "runtime separately from Sub Search.",
    ]
    texts = {}
    for pkg in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if pkg["id"] == root:
            continue
        name, version = pkg["name"], pkg["version"]
        label = f"{name} {version}"
        if not pkg["license"] or pkg["source"] != "registry+https://github.com/rust-lang/crates.io-index":
            raise SystemExit(f"Review licence and source for {label}")
        parts.append(f"{label}   {pkg['license']}\n"
                     f"https://crates.io/api/v1/crates/{name}/{version}/download")
        directory = Path(pkg["manifest_path"]).parent
        licences = [
            file.read_text(encoding="utf-8").strip()
            for file in sorted(directory.iterdir())
            if file.is_file() and file.name.lower().startswith(
                ("license", "licence", "copying", "copyright", "notice", "unlicense")
            )
        ]
        if not licences and label in manual:
            licences = [manual[label]]
        if not licences or not all(licences):
            raise SystemExit(f"Review missing licence text for {label}")
        for text in dict.fromkeys(licences):
            texts.setdefault(text, []).append(label)

    parts.append("Licence texts")
    for text, labels in texts.items():
        parts.append(SEPARATOR + ", ".join(labels) + "\n\n" + text)
    return "\n\n".join(parts) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the notices are stale")
    args = parser.parse_args()
    previous = NOTICES.read_text(encoding="utf-8")
    updated = render(previous)
    if updated != previous:
        if args.check:
            raise SystemExit("THIRD-PARTY.txt is stale. Run python scripts/notices.py")
        NOTICES.write_text(updated, encoding="utf-8", newline="\n")
