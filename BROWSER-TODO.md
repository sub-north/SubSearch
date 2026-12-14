# Sub Search release checklist

## Candidate work
- Save open tabs on normal close and reopen in order with the last selected tab active. Keep other tabs unloaded until selected. Do not save site popups or known authentication callback addresses. Turning off history clears saved tabs.
- Remove KeePass setup, key button, import, download/probe and CLI. Leave existing databases and profiles untouched. The optional Bitwarden diagnostic is unchanged.
- Keep one Back / Forward / Reload group. Clear glass remains available on Home; the toolbar is opaque in Clear mode. Frosted mode remains available.
- New Window / Ctrl+N opens a separate normal window. Sized or positioned site popups use their own native window and keep the opener, including scripted close. Ordinary user-initiated new-tab links remain tabs.
- Offer the official AI Mode shortcut next to Google Home search, without passing typed text or using a connected Google account.
- Preserve a stable taskbar identity, existing Home layout, bookmarks and settings.

## Release gates still open
- Repeat the exact failing multi-account / 2FA site with a disposable account. A native localhost popup verifies the mechanism, not Google's sign-in flow or other sites' policies.
- Compare the reported duplicate-controls screenshot when moving, resizing and maximizing over another window. Raster and native resize tests do not reproduce every compositor condition.
- Confirm Explorer taskbar grouping through a signed update using the original shortcut. No publisher or update signing was performed for this local candidate.
- Spot-check everyday video, downloads and sleep/resume in the native candidate, and measure idle and active footprint before calling it a daily driver.
