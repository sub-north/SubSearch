# Sub Search release publisher guide

Keep the Rust project and signing material private. The public destination is `sub-north/sub-search-releases`. Create it once with a plain README and no project source. GitHub generates source archives from the tagged repository, so tag the README commit in that dedicated releases repository.

## Before publishing

1. Keep the original Ed25519 private key in a protected signing environment with a separate encrypted backup. The initial build trusts the raw 32-byte public key in `assets/update-public-key.bin` with SHA-256 `95cb00363f5ac63f2540d248cfcb1112f1ff2ee0791e7ae1eb019ad720e161a5`. Losing the key requires a new trusted installation for these clients. Do not store the private key in source, CI logs, chat or release files.
2. Increase `BUILD` in `src/updates/mod.rs` for each release, including fixes for a failed build. Build 9001 is version 0.9.0-preview.1. Keep Cargo manifests, lockfiles and version resources in sync. Future versions must retain the original launcher contract, including the manifest fields, file names, product, signature scheme, profile location, command flags and startup acknowledgement.
3. Build and test Windows x64. Run `python3 scripts/notices.py --check`. Keep the WebView2 loader and licence notices for the version used. Where applicable, apply Windows code signatures before generating the update manifest. Keep the final EXE and DLL in a private payload directory. Follow the installer README for making a separate, one-time setup program.
4. Use Python with `cryptography`. Set `SIGNING_KEY_PATH` to a private path outside the source tree, with the Ed25519 PEM accessible only to the publisher. The signing tool requires an unencrypted PEM while in use. Use a fresh destination each time.

```sh
python3 scripts/make_release.py --key "$SIGNING_KEY_PATH" --public-key assets/update-public-key.bin --version 0.9.0-preview.1 --build 9001 --exe "payload/Sub Search.exe" --dll payload/WebView2Loader.dll --out release
cp THIRD-PARTY.txt release/
```

Verify on Windows by setting `SUB_SEARCH_SIGNED_RELEASE` to the absolute release folder and running `cargo test --locked published_bytes_match_compiled_key_and_version -- --ignored`. The test must actually run and pass. Verify the release with an isolated Windows account before relying on it.

## Publish the four assets

The initial release archive supplied separately contains exactly the files for this step. Extract them first. Publish the three update files and the licence notices together. Do not attach the ZIP itself, setup program, project, browser data, private keys or diagnostic logs.

```sh
gh release create build-9001 --repo sub-north/sub-search-releases --title "Sub Search 0.9 preview 1" --notes "Windows x64 preview. Build 9001. Signed update manifest. Requires WebView2." --latest release/update.json release/Sub-Search.exe release/WebView2Loader.dll release/THIRD-PARTY.txt
```

Use the matching `build-N` tag on each release. GitHub must mark the release latest, even for a preview channel. Drafts and prereleases do not work with this URL. Never replace a build in place. Publish a higher signed build for corrections.

Check `https://github.com/sub-north/sub-search-releases/releases/latest/download/update.json` without authentication. Compare the returned bytes with the locally verified file and verify the two downloads at `releases/download/build-N/`. On the matching installed build, launch once and check Settings → Updates. On an older test installation, confirm the restart and re-open from Start. Check the version, Home, bookmarks and browser engine. The launcher cannot roll back a profile format change, so keep future upgrades backward compatible.
