# Glass 0.5 for Windows x64

## Intent
The approved 0.4 and 0.5 roadmap extends the existing personal Rust browser. Keep its native 69 logical pixel three-strip toolbar, empty start surface and white-on-dark editor. Responsiveness comes first. No new branding beyond a neutral Home glyph, marketing, account system, telemetry, remote configuration or personal profile import. Phone passwords stay in a future release. The user has already approved building to this roadmap.

## Approaches
Keep the chosen Win32 and WebView2 foundation. A separate controller for each live page retains independent history and scroll state. Share one environment and one Glass profile. Avoid reloading pages on every switch or embedding a second Chromium distribution. Delay controller creation until navigation. Use local HTML only for the settings and library surface in a separate trusted controller or a strictly origin-gated internal page. Ordinary websites must never be able to change settings, read private library data or invoke native commands. Keep settings controls off the browsing hot path.

## 0.4
Draw a home mark, compact draggable labelled tabs with close and plus in the existing caption. Retain a drag region and native resizing. Handle keyboard navigation, overflow, close/reopen, back/forward per tab, link targets and inactive-tab suspension/resume. No discarding forms. Home opens the blank dark background. Avoid erasing, redundant redraws and repeated corner changes on move/resize. Support desktop glass modes plus independent toolbar and home opacity, tint and user-selected local image. Provide a proper local settings page and persist choices in the Glass profile. Include reproducible performance checks, measured where possible.

## 0.5
Provide optional ad and tracker filtering with site exceptions, bookmarks, recent history with delete controls, downloads management and per-origin permissions. Use on-device automatic translation to English where supported, opt-in with fallback and explicit disclosure of any online service. Keep browsing data local unless the user opts into external processing. Provide Windows VPN connection management and routing in settings, respecting actual provider capabilities. Never change a system route automatically or claim a tunnel is active without evidence. Investigate extension compatibility and document limits. No arbitrary extension installation or hidden updates.

## Verification
Use synthetic data only. Unit test state transitions and privacy boundaries. Exercise the actual settings assets in Playwright and the compiled Windows frame under Wine, including rapid resizing. Cross-build an unsigned Windows x64 archive with the matching Microsoft loader and source archive. Distinguish native Windows tests still needed from Linux, Wine and standalone Chromium results. Leave implementation details, file structure, supported image formats, sensible defaults and keyboard mappings to the builder.

## Builder review decisions
The user identified NordLynx. Glass follows Windows routing, with controls that open NordVPN or its documented user-facing actions and explain how to choose routes there. No automatic tunnel changes or assertions about a particular request. Use opt-in on-device English translation with a manual action for model setup and a useful unavailable state. History means the Glass list, clearly distinguished from WebView2 data. The browser never reads other profiles. Reopening a closed tab restores its address for the current run. Bookmarks and history stay in application-local storage. Empty tabs should incur no new browser processes.
