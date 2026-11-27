//! Headless Windows protocol entry, built by the same Rust toolchain as Tauri.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
mod windows_uri;

fn main() {
    #[cfg(windows)]
    std::process::exit(windows_uri::run());
    #[cfg(not(windows))]
    std::process::exit(1);
}
