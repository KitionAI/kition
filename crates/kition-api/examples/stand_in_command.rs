//! Stands in for the `kition` program Kition ships, and on Windows for the small one at the path that
//! stays, in the tests of `src/command.rs`: whatever it is asked, it states a version. That is the one in
//! the file `current` beside it, as at the path that stays, or else the name of its folder.

use std::path::Path;

fn main() {
    let own = std::env::current_exe().unwrap_or_default();
    let folder = own.parent().unwrap_or(Path::new("."));
    let name = || {
        let name = folder.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    let version = std::fs::read_to_string(folder.join("current")).unwrap_or_else(|_| name());
    println!("kition {}", version.trim());
}
