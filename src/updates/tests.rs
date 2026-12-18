use super::*;

fn setup() -> Installation {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    let root = std::env::temp_dir().join(format!(
        "search-09-test-{}-{}-{}",
        std::process::id(),
        nonce(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let (_, key) = manifest::fixture(BUILD + 1, b"browser", b"loader");
    Installation { root, key }
}
fn stage(i: &Installation, n: u32) -> Manifest {
    let (raw, _) = manifest::fixture(n, b"browser", b"loader");
    let mut urls = vec![];
    let m = i
        .check(
            |url, max| {
                urls.push(url.to_owned());
                if url.ends_with("update.json") {
                    assert_eq!(max, 8192);
                    Ok(raw.clone())
                } else if url.ends_with("Sub-Search.exe") {
                    assert_eq!(max, 7);
                    Ok(b"browser".to_vec())
                } else {
                    assert_eq!(max, 6);
                    Ok(b"loader".to_vec())
                }
            },
            || {},
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        urls[0],
        "https://github.com/sub-north/sub-search-releases/releases/latest/download/update.json"
    );
    if urls.len() > 1 {
        assert_eq!(
            urls[1],
            format!("{RELEASES}/download/build-{n}/Sub-Search.exe")
        );
        assert_eq!(
            urls[2],
            format!("{RELEASES}/download/build-{n}/WebView2Loader.dll")
        );
    }
    m
}

#[test]
fn one_lookup_no_payloads_for_current_and_older_releases() {
    let i = setup();
    for n in [BUILD, BUILD - 1] {
        let mut calls = 0;
        let (raw, _) = manifest::fixture(n, b"browser", b"loader");
        assert!(
            i.check(
                |_, _| {
                    calls += 1;
                    Ok(raw.clone())
                },
                || panic!()
            )
            .unwrap()
            .is_none()
        );
        assert_eq!(calls, 1);
    }
    assert!(!i.dir().exists());
}
#[test]
fn bad_download_or_missing_connection_leaves_the_app_alone() {
    let i = setup();
    let (raw, _) = manifest::fixture(BUILD + 1, b"browser", b"loader");
    assert_eq!(i.check(|_, _| Err(()), || {}), Err(Phase::Unavailable));
    assert_eq!(i.check(|_, _| Ok(vec![]), || {}), Err(Phase::Rejected));
    assert_eq!(
        i.check(
            |url, _| Ok(if url.ends_with("json") {
                raw.clone()
            } else {
                vec![0]
            }),
            || {}
        ),
        Err(Phase::Rejected)
    );
    assert!(!i.slot(BUILD + 1).exists());
    assert_eq!(i.ledger().unwrap(), Ledger::default());
}
#[test]
fn staged_release_is_not_live_until_the_health_check_succeeds() {
    let i = setup();
    let profile = i.root.join("SubSearchPreview08");
    fs::create_dir(&profile).unwrap();
    for file in [
        "glass.json",
        "home.json",
        "password-setup",
        "search-pair-chosen",
    ] {
        fs::write(profile.join(file), "unchanged").unwrap();
    }
    let m = stage(&i, BUILD + 1);
    assert_eq!(i.ledger().unwrap().active, 0);
    let (raw, _) = manifest::fixture(BUILD + 1, b"browser", b"loader");
    assert_eq!(
        i.check(
            |url, _| {
                assert!(url.ends_with("update.json"));
                Ok(raw.clone())
            },
            || panic!()
        ),
        Ok(Some(m.clone()))
    );
    assert!(
        i.apply(m.build, |p| {
            assert!(p.ends_with("Sub Search.exe"));
            true
        })
        .is_ok()
    );
    assert_eq!(i.ledger().unwrap().active, m.build);
    assert!(i.apply(m.build, |_| panic!()).is_err());
    for file in [
        "glass.json",
        "home.json",
        "password-setup",
        "search-pair-chosen",
    ] {
        assert_eq!(fs::read_to_string(profile.join(file)).unwrap(), "unchanged");
    }
}
#[test]
fn failed_trial_keeps_last_good_and_is_not_offered_again() {
    let i = setup();
    let first = stage(&i, BUILD + 1);
    i.apply(first.build, |_| true).unwrap();
    let next = stage(&i, BUILD + 2);
    assert!(i.apply(next.build, |_| false).is_err());
    let ledger = i.ledger().unwrap();
    assert_eq!(ledger.active, first.build);
    assert_eq!(ledger.failed, next.build);
    let (raw, _) = manifest::fixture(next.build, b"browser", b"loader");
    assert_eq!(
        i.check(|_, _| Ok(raw.clone()), || panic!()),
        Err(Phase::Rollback)
    );
    let fixed = stage(&i, BUILD + 3);
    i.apply(fixed.build, |_| true).unwrap();
    assert_eq!(i.ledger().unwrap().previous, first.build);
}
#[test]
fn files_are_checked_again_before_any_handoff() {
    let i = setup();
    let next = stage(&i, BUILD + 1);
    fs::write(i.slot(next.build).join("WebView2Loader.dll"), "broken").unwrap();
    assert!(i.apply(next.build, |_| panic!()).is_err());
    assert_eq!(i.ledger().unwrap().active, 0);
}
#[test]
fn bad_state_never_supplies_a_path_or_starts_a_program() {
    let i = setup();
    fs::create_dir(i.dir()).unwrap();
    fs::write(i.dir().join("active.json"), br#"{"active":"outside.exe"}"#).unwrap();
    assert!(i.ledger().is_err());
    assert!(i.apply(BUILD + 1, |_| panic!()).is_err());
}

#[test]
fn only_normal_user_launch_starts_one_check() {
    let gate = LaunchGate::default();
    assert!(gate.begin(Mode::Normal));
    for _ in 0..10 {
        assert!(!gate.begin(Mode::Normal));
    }
    for mode in [Mode::Trial, Mode::Rollback, Mode::Tool] {
        assert!(!LaunchGate::default().begin(mode));
    }
}
#[test]
fn missing_or_invalid_active_build_falls_back_to_previous() {
    let i = setup();
    i.apply(stage(&i, BUILD + 1).build, |_| true).unwrap();
    i.apply(stage(&i, BUILD + 2).build, |_| true).unwrap();
    assert_eq!(i.next_program().unwrap().unwrap().manifest.build, BUILD + 2);
    fs::write(i.slot(BUILD + 2).join(EXE), b"broken").unwrap();
    assert_eq!(i.next_program().unwrap().unwrap().manifest.build, BUILD + 1);
    assert_eq!(i.ledger().unwrap().failed, BUILD + 2);
    assert_eq!(i.ledger().unwrap().active, BUILD + 1);
}

#[test]
fn damaged_staged_slot_is_replaced_by_a_fresh_verified_download() {
    let i = setup();
    let first = stage(&i, BUILD + 1);
    fs::write(i.slot(first.build).join(EXE), b"damaged").unwrap();
    let (raw, _) = manifest::fixture(first.build, b"browser", b"loader");
    let mut downloads = 0;
    let again = i
        .check(
            |url, _| {
                if url.ends_with("update.json") {
                    Ok(raw.clone())
                } else if url.ends_with("Sub-Search.exe") {
                    downloads += 1;
                    Ok(b"browser".to_vec())
                } else {
                    downloads += 1;
                    Ok(b"loader".to_vec())
                }
            },
            || {},
        )
        .unwrap()
        .unwrap();
    assert_eq!(again, first);
    assert_eq!(downloads, 2);
    assert!(i.checked(first.build).is_some());
    assert!(i.apply(first.build, |_| true).is_ok());
}

#[test]
fn conflicting_signed_manifest_for_an_existing_build_stays_rejected() {
    let i = setup();
    let first = stage(&i, BUILD + 1);
    let (raw, _) = manifest::fixture(BUILD + 1, b"different", b"loader");
    let mut downloads = 0;
    assert_eq!(
        i.check(
            |url, _| {
                if url.ends_with("update.json") {
                    Ok(raw.clone())
                } else {
                    downloads += 1;
                    Ok(Vec::new())
                }
            },
            || panic!()
        ),
        Err(Phase::Rejected)
    );
    assert_eq!(downloads, 0);
    assert!(i.checked(first.build).is_some());
    assert!(i.apply(first.build, |_| true).is_ok());
}

#[test]
fn damaged_slot_with_unknown_file_is_left_alone_and_reported_as_paused() {
    let i = setup();
    let first = stage(&i, BUILD + 1);
    fs::write(i.slot(first.build).join(EXE), b"damaged").unwrap();
    fs::write(i.slot(first.build).join("unrelated.txt"), b"keep").unwrap();
    let (raw, _) = manifest::fixture(first.build, b"browser", b"loader");
    assert_eq!(
        i.check(
            |url, _| {
                if url.ends_with("update.json") {
                    Ok(raw.clone())
                } else {
                    panic!()
                }
            },
            || panic!()
        ),
        Err(Phase::Paused)
    );
    assert_eq!(
        fs::read(i.slot(first.build).join("unrelated.txt")).unwrap(),
        b"keep"
    );
}

#[test]
fn only_the_immediately_previous_slot_is_kept_after_updates() {
    let i = setup();
    let first = stage(&i, BUILD + 1);
    i.apply(first.build, |_| true).unwrap();
    let second = stage(&i, BUILD + 2);
    i.apply(second.build, |_| true).unwrap();
    assert!(i.slot(first.build).exists());
    let third = stage(&i, BUILD + 3);
    i.apply(third.build, |_| true).unwrap();
    assert!(!i.slot(first.build).exists());
    assert!(i.slot(second.build).exists());
    assert!(i.slot(third.build).exists());
    assert_eq!(i.ledger().unwrap().active, third.build);
    assert_eq!(i.ledger().unwrap().previous, second.build);
}
