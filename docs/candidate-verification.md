# Candidate verification

Run from a Windows x64 Developer PowerShell with the Evergreen WebView2 Runtime installed.

- cargo test --locked -- --test-threads=1
- cargo test --locked real_webview_popup_close_and_session_restart -- --ignored --nocapture
- node --test tests/compatibility.test.cjs
- python -m unittest discover -s tests -p test_release.py
- cargo build --release --locked

The native smoke uses a fresh isolated test profile and a local HTTP site. It checks a second normal window, a separate native site popup and opener messaging, scripted close, and normal session restore. It does not assume a site-specific sign-in now works. The unsigned local package is not a release feed asset and does not update the installed copy.
