// Synthetic Windows trial for the opt-in release test. No profile or network.
#![windows_subsystem = "windows"]
use std::io::Write;
fn main() {
    if std::env::args().nth(1).as_deref() != Some("--sub-search-update-trial") {
        std::process::exit(2)
    }
    if std::path::Path::new("simulate-failure").exists() {
        std::process::exit(3)
    }
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(b"Sub Search ready").unwrap();
    stdout.flush().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
}
