# Optional Bitwarden features in Sub Search

Open **⋯ → Passwords** or **Ctrl+, → Passwords**. Expand **Bitwarden and phone sync** for the online options. You can open Bitwarden without running the extension check. For a device-only import, use the [local vault guide](local-vault.md) instead.

## Your vault

**Open Bitwarden** starts an existing desktop installation in Program Files or in your local Programs folder. If Windows installed it somewhere else, open it from Start. **Get Bitwarden** opens the [official download page](https://bitwarden.com/download/).

The Bitwarden apps manage encryption, unlock, sync and generation. Sub Search has no access to the vault through this launcher. Use the same account in the [mobile app](https://bitwarden.com/help/getting-started-mobile/) for sync. Configure [Windows Hello or mobile biometrics](https://bitwarden.com/help/biometrics/) separately on each device. The [generator guide](https://bitwarden.com/help/generator/) explains how to create and save a new password.

**Regular tabs have no Bitwarden autofill in this preview.** No migration is required for a check. The import button opens [Bitwarden's Chromium import guide](https://bitwarden.com/help/import-from-chrome/). It cannot start an export or import. Keep your current browser and vault available. Never put an exported password file in this project or send it through chat.

## Run the compatibility check

1. Select **Run check**. Sub Search starts a background copy of the executable that skips your browser window and profile. The test uses a new temporary directory each time.
2. The helper uses Windows curl to fetch the [official Bitwarden 2026.11.1 Chromium release](https://github.com/bitwarden/clients/releases/tag/browser-v2026.11.1). You can instead place the original **oss-dist-chrome-2026.11.1.zip** beside **Sub Search.exe**. The app verifies the file length and SHA-256 before running Windows tar. A failed verification stops the check.
3. The helper requests a separate WebView2 environment, checks the profile location and opens a local page with two disabled, empty fields. It checks the page first without the extension, then loads the extension, checks for Bitwarden's stylesheet and opens its signed-out popup. These tests never type, read or submit a password.
4. The result stays in memory in the running browser. The helper tries to remove its temporary files. A warning means Windows may still have files open. A manually supplied ZIP stays in place.

**Passed** means all five steps finished. **Some checks failed** means the extension was enabled and a later step failed. **Check stopped** means it did not get that far. Even a pass leaves sign-in, saving and autofill untested. A managed device or an older WebView2 version can block an extension. The check respects that result.

The check uses a fixed archive of 34,208,417 bytes. SHA-256 is

    18444dfc673d1869fbcde50faf3225536e669a37f58d0142d9c4204c19320425

The archive is separate from the browser download. Only the local test page and the extension popup may open as top-level pages in the test view. The helper denies other HTTP and HTTPS requests intercepted by this view. GitHub, WebView2 and the extension itself can still make network requests. Sub Search uploads no reports and adds no advertising telemetry.
