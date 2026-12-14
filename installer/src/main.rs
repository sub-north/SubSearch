#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod files;

#[cfg(windows)]
mod setup;

#[cfg(windows)]
#[path = "../../src/shell_id.rs"]
mod shell_id;

#[cfg(windows)]
fn main() {
    if let Err(error) = setup::run() {
        setup::error(&error.to_string());
        std::process::exit(1);
    }
}

#[cfg(not(any(windows, test)))]
compile_error!("Build Sub Search Setup for Windows x64");
