#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(all(windows, feature = "autofill-candidate"))]
mod autofill;
#[cfg(any(windows, test))]
mod appearance;
#[cfg(any(windows, test))]
mod board;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod emblem;
#[cfg(windows)]
mod frame;
#[cfg(any(windows, test))]
mod glass;
#[cfg(any(windows, test))]
mod launch;
#[cfg(any(windows, test))]
mod navigation;
#[cfg(windows)]
mod shell_id;
#[cfg(any(windows, test))]
mod store;
#[cfg(any(windows, test))]
mod strip;
#[cfg(any(windows, test))]
mod tabs;
#[cfg(windows)]
mod taskbar;
#[cfg(windows)]
mod tiles;
#[cfg(any(windows, test))]
mod updates;
#[cfg(any(windows, test))]
mod vault;
#[cfg(windows)]
mod web;
#[cfg(any(windows, test))]
mod webapps;

#[cfg(windows)]
fn main() {
    // A candidate build only opens its own window with an explicit flag and
    // uses a disposable profile; it never touches the release profile or
    // update feeds.
    #[cfg(all(feature = "autofill-candidate", not(feature = "autofill-live")))]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|x| x == "--candidate")
    {
        frame::run();
        return;
    }
    #[cfg(all(feature = "autofill-candidate", not(feature = "autofill-live")))]
    if !cfg!(test) {
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--bitwarden-check")
    {
        std::process::exit(vault::check_process(vault::Provider::Bitwarden));
    }
    if !updates::redirect() {
        match webapps::parse_launch(std::env::args_os().skip(1)) {
            Some(app) => webapps::run(app),
            None => {
                taskbar::identify_process();
                frame::run();
            }
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Sub Search needs Windows 10/11 x64 and the Microsoft Edge WebView2 Runtime.");
    std::process::exit(1);
}
