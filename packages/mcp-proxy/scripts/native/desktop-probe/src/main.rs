#[cfg(windows)]
mod native;
mod rules;
fn main() {
    #[cfg(windows)]
    std::process::exit(native::run());
    #[cfg(not(windows))]
    {
        eprintln!("Native desktop test: Windows required");
        std::process::exit(1);
    }
}
