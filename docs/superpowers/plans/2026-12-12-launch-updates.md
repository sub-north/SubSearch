# Sub Search 0.9 preview · launch updates

One last Windows x64 package. Keep using the existing 0.8 profile. Each ordinary browser launch schedules a single background check after showing the window. No timer, checks from Settings, or checks from offline tools. Updates come from a public binary-only release channel on GitHub. The application verifies Ed25519 signatures, build numbers and payload hashes before offering a restart. Users can defer and continue working. A failed trial keeps the last working version. The taskbar target and the user profile stay in place. The restart closes tabs and shows Home. Warn before closing.

1. Add failing tests for release verification, fixed asset URLs and rejection of invalid or older metadata. Implement the public key check and publisher script separately from the signing key.
2. Add fixed, bounded HTTPS fetches in src/updates/http.rs. Test using a local fake source. Keep secrets, web cookies and browsing data out of requests.
3. Add tests for staging and launch selection. Use versioned application folders, a startup acknowledgement and an atomic current-version record. Exercise refusal, deferral and rollback on a synthetic profile.
4. Add an Updates view in Settings, a menu indicator and a restart confirmation. Start once in the normal window, skip helper invocations and flush user state with the ordinary close path.
5. Run Rust suites, Windows-target checks, synthetic upgrade/rollback checks and settings interactions. Package the verified app, signed assets and separate private source. Check the live channel only if accessible and report publishing status separately.
