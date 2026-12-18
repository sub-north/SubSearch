# Sub Search

**0.9.0 Preview 3 · Windows x64**

This repository contains the Preview 3 source. It is not a published installer and does not update an installed copy. Run from the candidate folder with its WebView2 loader alongside the executable. Use the isolated launcher to test without touching existing browser data.

## Updating

On a normal launch, the browser checks the [GitHub release manifest](https://github.com/sub-north/sub-search-releases/releases/latest/download/update.json) once in the background. There is no scheduled task, periodic check or check when opening Settings. If the feed is offline or has no release, **Settings → Updates** shows that status. You can continue browsing. The next attempt is at the next normal launch.

A newer build downloads to **Sub Search Updates** beside the original launcher. The app checks an Ed25519 signature and both binary sizes and SHA-256 hashes. Use **⋯ → Updates → Restart to update** when ready. Save open work first. Tabs reopen when history is on. Restart can interrupt downloads. If you defer it, the next launch needs the release manifest again. Keep using the same shortcut. Starting the new version directly from a build folder can skip the launcher's version selection.

If the new version fails its first startup check, the launcher attempts to reopen the previous build. This covers creating a WebView2 controller within 40 seconds and a short stability check. Later crashes, profile changes or damage to the original launcher are outside that check.

The check uses a separate WinHTTP session with cookies and authentication disabled. It sends a fixed request without browsing history, vault data, profile identifiers or search terms. GitHub and its delivery network can see the source IP, time, file paths and the SubSearch user agent.

## Open tabs and passwords

Closing the browser saves open page addresses and their order locally when browsing history is on. On restart the selected tab loads first; the other saved tabs load when selected. Settings, temporary login windows and sensitive callback URLs aren't reopened. This is not browsing-history replay or form recovery.

The old KeePass onboarding and integration are removed. Existing external password stores and profile files are not migrated or deleted. This source revision does not save or autofill passwords. The separately tested Sub Vault link is not included in this revision. The separate opt-in Bitwarden compatibility check remains available in Settings.

## Browser features

- **Both search boxes default to Google.** Typing `youtube` in either box searches Google. Typing `youtube.com` opens the site directly.
- **Upgrading from 0.6 or 0.6.1** switches the old combination of DuckDuckGo in the address bar and Google on Home to Google in both. The older file saved that combination even if you never chose a provider. Sub Search cannot tell if you picked that exact pair yourself. Other combinations and a disabled Home search are preserved.
- **Settings → General** still lets you change either provider separately. Choosing the old combination again creates an empty `search-pair-chosen` file in the Sub Search profile so your choice survives a restart. The existing JSON format stays compatible with 0.6.1.

## New in 0.6.1

- **Direct search.** Pressing Enter in a fresh Home tab goes straight to the destination. Sub Search skips the blank page that previously loaded first. Back still returns to Home and Forward brings the page back. Google remains the default for the centre box. The address bar keeps its own provider in **Settings → General**.
- **Prepare while typing.** Focusing either search field on a fresh tab starts WebView2 in the background. Sub Search only submits your text when you press Enter. A single unused blank controller expires after 30 seconds. The shared engine can stay running. Set the environment variable `GLASS_NO_PREWARM=1` before launching to skip preparation.
- **Site icons.** Tabs and saved Home items use favicons supplied by WebView2. Sub Search caches icons locally and can update older saves the next time you visit that site. A letter remains on Home when an icon is unavailable. No third-party logo service is used.
- **Optional search timer.** Close Sub Search and run `& ".\Sub Search.exe" --time-search` in PowerShell from the extracted folder. See [how to read the numbers](docs/search-timing.md). A normal launch leaves this off.

## New in 0.6

- **Save a tab for later** with the bookmark-shaped button at the left of its tab or **Ctrl+Shift+S**. Sub Search saves the URL, title and available site icon to Home, then closes the tab. The × closes normally. Save is available for loaded web pages with supported addresses. A failed save leaves the tab open.
- **Open Home** with the house icon, **Alt+Home** or **Ctrl+T**. Home starts empty apart from a centred Google search box. Enter a URL to go directly there. A search goes to the selected provider on submission. There are no remote suggestions. Change either provider or hide the Home search in **Settings → General**.
- **Organise** by dragging icons around. Hover for the title and domain. Drop one site on another to group them. Click the group label to fold or expand, drag the label to move the whole group or right-click to rename and ungroup. Pull a single site away to detach it. Hold Shift and drag a box to select several sites, or Shift-click each. **Ctrl+G** groups the selection.
- **Find your way around** with the mouse wheel to zoom and an empty-space drag to pan. Double-click empty space to reset. Right-click the background to fit the saved sites or open Home settings. Very wide layouts can extend beyond the minimum zoom. Pan to reach a site behind the fixed search bar or off screen.
- **Reopen** with a click or use the middle mouse button for a new tab. Opening a site leaves its icon in place. Saving the same URL updates it in place. If the page icon is unavailable, Sub Search uses a letter. Right-click a site to pin it or remove it. **Clear Later** on the background menu removes the unpinned sites after confirmation. Pins survive that action.
- **Optional grouping by genre** uses a small built-in list of familiar domains. It applies only to new saves while enabled. Manual placement takes priority. The feature starts off.
- **A quieter toolbar and Home** keep the same two rows and narrow lower edge, with softer tab fills and hover states. New profiles use Clear and Graphite. Clear mode keeps the toolbar opaque while Home can remain translucent. Existing tint, image and opacity choices stay in place. Choose these values in Appearance to match the new defaults.
- **Settings** now shows a progress message while the engine starts and renders large library lists in pages of 40 rows. The first visit still starts WebView2 if it has not already started.

## Earlier changes

### 0.4 changes included in this build

- The Home button, tabs and new-tab button share the existing top row. The complete toolbar remains 69 logical pixels high. Drag a tab to reorder it. Drag empty space before the window buttons to move the window.
- New tabs start on the native Home surface. A focused search field, the first page, Settings or Downloads can start the shared WebView2 environment. Each live tab gets its own controller. Switching tabs keeps the previous page loaded.
- The frame preserves pixels during moves, skips unchanged layouts and batches resize painting. These changes target the reported corner flicker. Real Windows composition still needs confirmation.
- **Settings → Appearance** has separate toolbar and Home opacity controls, a tint picker, and an optional local JPEG or PNG with its own opacity. The preview uses a sample. Home shows your actual image with a centred crop. A bad selection leaves the previous image intact.
- **Settings → General** offers DuckDuckGo, Google and Bing. Inactive tabs request sleep after five minutes by default. Choose a delay or Never. Audible and loading pages are skipped. WebView2 can decline sleep and Sub Search will retry. Selecting a tab wakes it.

### 0.5 changes

- Separate ad and tracker controls use a small built-in list of 37 third-party rules. Use the shield to pause filtering for a hostname. Reload a site after changing global settings. Shared and service worker requests are outside the per-tab rules. Some ads and trackers will still load.
- **Bookmarks** supports search, add and remove. **History** keeps up to 500 distinct recent addresses, most recent first. Recording is on by default and can be turned off in Privacy. Remove one entry or clear the Sub Search list and closed-tab stack. This leaves the WebView2 profile, cookies, cache, site storage and download records intact.
- **Downloads** opens WebView2's download manager. **Permissions** applies Ask, Allow or Deny for camera, microphone, location, notifications and clipboard read by exact origin. Existing Windows permission settings and runtime policies still apply. Reload to test a changed rule.
- **Translate to English** is an optional on-device feature. Try it from the menu on a supported page. A second use restores unchanged text. A supported runtime may offer a language-model download. Automatic translation is off by default and uses installed models only. Some Windows runtimes have no Translator API. See [translation notes](docs/translation.md).
- **Settings → Network** opens NordVPN or Windows VPN settings. Connect and Disconnect ask for confirmation before sending a device-wide request to the installed NordVPN app. Check the result there. Sub Search makes no connection changes on startup.

## Shortcuts

| Action | Control |
| --- | --- |
| Save page to Home and close the tab | Ctrl+Shift+S |
| Group selected sites on Home | Ctrl+G |
| Remove selected sites after confirmation | Delete |
| New tab, close tab, reopen | Ctrl+T, Ctrl+W, Ctrl+Shift+T |
| Close a tab with the mouse | Middle-click it or click its × |
| Next or previous tab | Ctrl+Tab or Ctrl+Shift+Tab |
| Select a tab | Ctrl+1 through Ctrl+8, Ctrl+9 for the last |
| Home | House icon or Alt+Home |
| Address bar | Ctrl+L, Alt+D or F6 |
| Back and forward | Alt+Left and Alt+Right |
| Reload or stop | Ctrl+R or F5 |
| Bookmark or remove current page | Ctrl+D |
| Bookmarks and history | Ctrl+Shift+O and Ctrl+H |
| Downloads | Ctrl+J |
| Passwords | Ctrl+Shift+P |
| Settings | Ctrl+, |
| Full screen | F11 |
| Close window | Alt+F4 |

Closing the last tab returns to Home. Reopen restores up to 20 closed web or Home tab addresses during this run. Page state and typed form values are not restored. Links requesting a new window open as tabs when triggered by a user. Sites that require a separate popup with a live opener may fail.

## Windows appearance

Clear glass shows the desktop through the tint on supported systems. Frosted uses Acrylic on Windows 11 22H2 or newer. Solid hides the desktop. The address editor and websites stay opaque. High contrast, disabled transparency or a different compositor can cause a fallback. See Windows Settings → Personalisation → Colours → Transparency effects. Maximised and full-screen windows have square corners.

Pictures are limited to 64 MiB and 48 megapixels. Sub Search caches decoded pixels at up to 3840 pixels on the long edge. Large pictures use additional memory. Remove the image to free that cache. Sub Search stores the chosen local path and needs the original file at the next launch.

## Data, network and extensions

The shared 0.8 and 0.9 preview profile lives in `%LOCALAPPDATA%\SubSearchPreview08`. Sub Search opens one window per profile to protect saved changes. Tabs share that profile. **home.json is local and unencrypted.** It contains up to 1,000 saved URLs, titles, icon pixels, groups, positions, pins and the last view. URLs can contain private query parameters. Clearing History leaves Home and Bookmarks alone. Protect both files and keep them private. **glass.json is a local, unencrypted file** containing preferences, image path, bookmarks, recent URLs, page titles, exceptions and permission choices. Protect it like your browser history. A separate WebView2 directory stores site data. There is no import of another browser's private data, password sync, private mode or profile transfer. WebView2 password autosave and general autofill are disabled where supported. Sub Search adds no analytics. Sites, search providers and the Microsoft runtime have their own network behaviour.

Select NordLynx and configure split tunnelling and local network visibility inside NordVPN. The buttons expect NordVPN in Program Files. Sub Search follows Windows routing and cannot verify an individual tab's route. Avoid excluding all msedgewebview2.exe processes, which can affect unrelated apps. Windows Task Manager may list Sub Search.exe separately from multiple WebView2 renderer, browser, GPU and utility processes. The size of Sub Search.exe and the memory of that process alone do not describe total browsing memory.

Regular browsing keeps extensions disabled. Only the separate, disposable extension checks enable the WebView2 extension API. Store installs, browser toolbar actions and account-dependent features remain unverified. See [runtime notes](docs/runtime.md).

## Checks and development

See [verification and timings](docs/verification.md) for test coverage and remaining Windows checks. The source archive includes the tests. Build using current stable Rust, the x64 MSVC toolchain, the Windows SDK and Visual Studio C++ Build Tools. Use a Developer PowerShell session with the SDK resource compiler (`rc.exe`) on PATH.

```powershell
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked -- --test-threads=1
cargo build --release --locked
.\target\release\sub-search.exe
```

The MSVC build uses a statically linked loader. The packaged GNU build uses Microsoft's separate x64 loader DLL. Both require the Evergreen Runtime. See THIRD-PARTY.txt for licences and source links.
