# Sub Search 0.9 preview 1 verification

## Build 9001 on 12 December 2026

The Windows x64 GNU release was cross-compiled on Linux. The tests below ran against synthetic data. Windows binaries ran under Wine with isolated profiles. No private browser or vault was used.

| Check | Result |
| --- | --- |
| Browser tests | 82 Rust tests on Linux and 110 in the Windows test binary passed. They overlap. Two of the four optional Windows tests ran separately below. |
| Release files | The compiled Windows verifier accepted the shipped Ed25519 signature, build number, version and both file hashes. Four Python release tests passed. |
| First startup | A Windows process fixture simulated a successful signed handoff, then failure of the next build. Selection returned to the previous build. |
| Native profile | Launched 0.8, then 0.9 twice with IP networking blocked. SHA-256 remained identical for fictional settings with a bookmark, Home data, the skipped setup flag, provider selection marker and a WebView2 test marker. This does not test live cookies or real logins. |
| Setup | Cancelled setup, installed the final build, launched from the generated Start shortcut, then ran setup again. All four installed files matched the payload and all five profile files remained identical after each launch. |
| Settings | Playwright in Chromium exercised simulated native messages, update phases, restart action, keyboard, narrow layouts and 24 simulated idle hours. The screenshot of the ready state uses a simulated newer version. |
| Code checks | Rust formatting and Clippy with warnings denied on the host and the Windows target. Installer fixture tests ran independently. |

## What still needs native Windows

On a disposable Windows 10 or 11 x64 account with Evergreen, install once. Confirm the current build against the live GitHub feed. When the next signed build exists, restart from Updates, exercise an actual web page and reopen from the original shortcut. Test a failed startup with a dedicated test build and test key. The Wine tests do not exercise a real WebView2 handoff, a live hosted release or SmartScreen. No performance claim follows from these tests.

---

# Earlier results for Sub Search 0.8 preview 1

## What worked

| Test | Observed result |
| --- | --- |
| Release build for Windows x64 | Built from the locked Rust source on Linux. The x64 loader comes from Microsoft's WebView2 SDK 1.0.3800.47. |
| Windows release tests in Wine | 95 passed and the two optional tests passed separately, including the standalone frame and toolbar benchmark. |
| Portable checks | 70 normal Rust tests passed, overlapping the Windows suite. Rust formatting and Clippy with warnings denied passed for the host and Windows target. Six Node tests passed for reports and read-only extension checks. |
| Playwright in Chromium | Three passes through onboarding and Settings using the bundled assets and a simulated native message port. Covered all three choices, skipping, install recheck, returning, reopening setup, interrupted imports, extension result display, no unexpected requests and widths down to 320 pixels. Home navigation, search fixtures and translation mocks also passed. |
| Native browser under Wine | Home started without a WebView2 directory after the skipped marker was set. Typed in both fields, manipulated tabs, moved 25 times, resized through 60 steps, maximised and restored, and toggled F11. The unobstructed Home crop remained one colour. |
| Adapter observations | Five diagnostic runs reported a connected link and refused readiness. Timer gaps, changes to interfaces and outgoing counters are covered by simulated Rust tests. |
| Offline rehearsal | Used KeePassXC 2.8.0 on Linux to import the exact three demo rows through the GUI into a new encrypted database. Locked, closed and moved the demo CSV out of the way. The official CLI reopened the database and returned the three expected titles. Only the titles were compared. |

The first rehearsal used a fixed wait that expired before the password prompt opened. The rerun waited for the actual window state and passed. The Linux test harness denied the creation of IPv4 and IPv6 sockets. Both socket traces showed four intentional denials from the harness self-test and zero further internet socket calls. This restriction applied only to the test. The Windows browser observes counters and cannot block or prove the absence of transfers. See [independent verification](local-vault.md).

## Toolbar timing

Three alternating runs per build in Wine used 200 samples each at 1495 × 69. The median of the three per-run medians was 1.22 ms for 0.7 preview 2 and 1.30 ms for 0.8 preview 1. The 95th percentiles varied between 1.73–2.16 ms and 2.27–2.50 ms respectively. This covers only the toolbar drawing and pixel conversion. It excludes composition, page loading and input latency. The samples are too limited for a performance guarantee. In the raw timing file, trial08 is the previous build and trial080 is 0.8.

## What prevented pairing

The [official Chromium ZIP](https://github.com/keepassxreboot/keepassxc-browser/releases/tag/1.10.4.1) matched the release digest. Its manifest has no fixed public key. In a private Linux test account KeePassXC generated native messaging registrations for the official Chrome and Edge IDs. Browser integration was enabled with the bundled KeePassXC proxy and only a synthetic vault was open. No host permissions or extension manifests were modified.

Twice, Chrome for Testing 151.0.7922.34 loaded the unpacked extension, started the worker and exposed the native messaging API. In each fresh profile the assigned extension ID was outside KeePassXC's two registered IDs. The popup did not return a usable desktop status. The local form used one invented login at one.invalid with submission blocked. No form was submitted. These results establish an identity mismatch for this package and loading method. They do not establish that every WebView2 setup will fail.

The optional Windows check compares the installed ID against the two published IDs. It stops on a mismatch. When an ID matches it looks only for the extension's own popup controls and explicit desktop status indicators. No secret fields or account text are inspected. **Even a successful desktop contact result leaves pairing, saving and autofill off.** Regular browser controllers never enable extensions.

## Windows checks still needed

Wine on this machine lacks Windows tar.exe and the native WebView2 runtime. The packaged diagnostic rejected a damaged ZIP and verified the official ZIP before stopping at extraction. Both runs reported cleanup. The packaged first run, key button and shortcut reached the missing-engine message under Wine. Actual Windows setup, app detection and launch, live network monitoring, extension contact, pairing, Windows Hello and real Opera export remain unverified. No personal credentials, browser profiles or live accounts were used in the tests.

1. Extract into a new Windows folder with the Evergreen runtime. Check that **Skip for now** leads to Home. Relaunch and use the key or **Ctrl+Shift+P** to reopen setup.
2. On a disposable Windows account, use only the packaged fake CSV and a separate test vault. Repeat the [offline procedure](local-vault.md). Keep private vaults closed.
3. Separately, run **Passwords → Test extension**. To avoid the automatic package download, place the original **keepassxc-browser_1.10.4.1_chromium.zip** alongside the executable. The package must be exactly 1,042,056 bytes with SHA-256 `3ccda612a951dd4788b424cd41adced832922d4e482ea3ee03c6013390f45842`. Stop if identification or desktop contact fails. Do not change the native messaging allowlist.

## Reproduction from source

Use the [build instructions](../README.md) and current Node.js. In the extracted source folder run the following.

```powershell
cargo test --locked -- --test-threads=1
node --test tests/keeper.test.cjs tests/offline.test.cjs tests/compatibility.test.cjs
node tests/offline.cjs .\target\release\sub-search.exe
npm install --no-save --no-package-lock playwright
npx playwright install chromium
node tests/settings.cjs
node tests/home.cjs
node tests/translate.cjs
node tests/search.cjs
```

For the separate browser extension experiment, use only a disposable OS account with a synthetic vault. Use the original verified ZIP. The script creates a fresh browser profile, fills a local fake form, checks extension status and removes the browser profile. Exit 2 means compatibility was unconfirmed. Exit 1 means the experiment did not complete.

```powershell
$env:HEADED = '1'
node tests/keepass.cjs .\keepassxc-browser_1.10.4.1_chromium.zip
```

The packaged GUI executable also accepts `--keepass-check` to emit a single JSON report when stdout is redirected. This runs the same explicit diagnostic as the Settings button. It may fetch the official ZIP if missing. Use the desktop app directly for regular use.
