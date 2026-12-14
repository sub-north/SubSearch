# Runtime integration notes

## NordVPN and NordLynx

Sub Search launches the installed NordVPN desktop app from Program Files. The only connection commands are the documented `--connect` and `--disconnect` flags, with a native device-wide confirmation. No command runs just because you open Network. The app remains responsible for the chosen protocol, server, authentication, kill switch and split tunnelling. The command request provides no reliable verification of the route taken by a page.

If you need local device discovery, check **Stay invisible on LAN** in NordVPN and limit local visibility to trusted networks. Check kill switch and split tunnelling settings together. The shared WebView2 runtime has network utility processes. A rule covering only Sub Search.exe cannot guarantee the path of its traffic. Sub Search does not attempt to bypass NordVPN or use an additional proxy.

- [NordVPN Windows commands](https://support.nordvpn.com/hc/en-us/articles/19919384880145-Connect-to-NordVPN-Windows-with-Command-Prompt)
- [NordVPN split tunnelling](https://support.nordvpn.com/hc/en-us/articles/19618692366865-What-is-Split-Tunneling-and-how-to-use-it-with-NordVPN)
- [Microsoft WebView2 process FAQ](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/end-user-faq)

## WebView2 extensions

Microsoft exposes [AreBrowserExtensionsEnabled](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2environmentoptions6) at environment creation and [AddBrowserExtension](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2profile7) for unpacked extension folders. These APIs do not provide a complete extension store, updates or browser toolbar. Extensions stay disabled for regular browsing and Settings. The [Bitwarden check](bitwarden.md) opt in only inside temporary processes and profiles. A future release would need to test extension permissions, background workers, update handling, browser-specific APIs and isolation of the local Settings page before offering installation.

## Tabs and page boundaries

One WebView2 environment owns independent page controllers. The one-time setup uses a WebView2 controller. After finishing or skipping setup, an untouched Home window opens without a controller. On a fresh Home tab, focus in the address or search field asks for one hidden blank controller. Preparation runs asynchronously on the UI thread and never navigates to a provider. A pending navigation is matched by tab ID. A newer submission replaces a pending one for the same tab. Closing or stopping a pending tab cancels its request. An unused controller expires after 30 seconds, although WebView2 can keep shared processes alive. Set `GLASS_NO_PREWARM=1` before launching to disable speculative startup. Tabs retain page state when hidden and share the same profile. [TrySuspend](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_3) is asynchronous and best effort. Sleeping a tab does not guarantee memory reclamation.

The local Settings controller only navigates to a reserved internal address. Native code supplies its three assets and blocks other requests. Only this controller has web messaging enabled. The native handler checks the source, top-level location and active tab before executing a command. Ordinary pages cannot use the Settings bridge.


## Home and saved tabs

Sub Search draws Home in the native window. A fresh tab navigates straight to the first destination. Back past its first page hides the controller and shows native Home. Sub Search requests suspension and retains the controller for Forward. Starting a different navigation there discards the forward page. Explicit Home navigation on a live page still uses the bundled blank document as a history entry. The centred editor and the address bar reuse one Win32 edit control. They have separate search preferences.

The save button captures the original tab identity and URL. The UI checks them again before closing. The browser takes the site icon from WebView2's [GetFavicon](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_15) API when available. An asynchronous worker prepares a small, premultiplied 32 × 32 pixel icon. Sub Search keeps up to 128 decoded icons by origin in memory. A completed icon on a live tab can repopulate an evicted entry. Only icons for saved items persist in Home. Saving can retain a pending icon result without retaining a live page. If WebView2 cancels the request or supplies no usable image, Home draws a letter. A future visit to the same origin can update the saved icon. Home itself makes no website requests. The saved item cannot restore a live page or a filled form.

A local file replacement commits Home separately from history and preferences. Saving closes the page controller after a successful write. The shared WebView2 environment and some processes can remain alive. The process count alone cannot measure the memory released by saving a tab.
