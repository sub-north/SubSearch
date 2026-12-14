# Sub Search Setup

This optional Windows x64 installer runs as the current user. Review the prompt and choose **Yes** to install and launch. **No** cancels.

Setup writes the four release files to a new staging directory and publishes them together under `%LOCALAPPDATA%\Programs\Sub Search`. It adds a per-user Start menu shortcut to the original `Sub Search.exe` when the local Start menu is available and the name is free. If a shortcut cannot be created, setup displays the launch path and leaves the installation usable. Keep that original executable in place. It handles signed updates at launch.

Rerunning the same installer offers to open the existing installation only when both the original executable and WebView2 loader match the embedded copies byte for byte. It does not replace another version, repair a shortcut, modify the browser profile or touch installed updates. Setup makes no network requests, adds no startup tasks and never requests administrator privileges. The browser requires the WebView2 Runtime.

## Build from the browser source directory

Prepare a trusted release directory containing `Sub Search.exe`, `WebView2Loader.dll`, `THIRD-PARTY.txt` and the corresponding signed `update.json`. Verify the release before packaging. The packager embeds those bytes directly. It checks file presence and size only. Signing the update manifest does not give the setup executable an Authenticode signature.

With Rust and the x64 Windows SDK in a Visual Studio Developer PowerShell session, run

```powershell
$env:SUB_SEARCH_PAYLOAD = (Resolve-Path .\release).Path
cargo build --locked --release --target x86_64-pc-windows-msvc --manifest-path installer/Cargo.toml
```

For a Linux build with the Rust Windows GNU target and MinGW-w64 (including windres), run

```sh
SUB_SEARCH_PAYLOAD="$PWD/release" cargo build --locked --release --target x86_64-pc-windows-gnu --manifest-path installer/Cargo.toml
```

Use the actual absolute release directory in place of the example. Distribute `installer/target/<target>/release/sub-search-setup.exe` as `Sub Search Setup.exe`. A configured `CARGO_TARGET_DIR` replaces `installer/target`. Setup uses the browser icon and the same Rust Windows bindings covered in `THIRD-PARTY.txt`.

## Test

Run `cargo test --locked --manifest-path installer/Cargo.toml` on Linux without a payload. On Windows the build script requires the four files, for which any nonempty test fixtures suffice. Tests use temporary directories and never start the browser.

For a GUI smoke test, use a disposable Windows account and build with a harmless test executable that records its launches. Check that cancellation leaves both paths free, accepting installs all four files and opens the test executable, and the shortcut opens it again. Rerun setup with a sample update directory present and confirm that it remains untouched. Change a byte in the fixture DLL and confirm that setup refuses to launch or replace it.
