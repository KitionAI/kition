//! Stands in for Kition in check-installer-folders.mjs. Opened, it leaves a file with its arguments where
//! the check looks; with `--stay` it runs until it is ended. The installer's own calls (`--kition-…`) are
//! answered at once.

use std::time::{Duration, SystemTime};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|one| one.starts_with("--kition-")) {
        return;
    }
    let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    let name = time.map_or(0, |time| time.as_nanos());
    let opened = format!(r"C:\Users\Public\kition-installer-folders\opened\{name}.txt");
    let _ = std::fs::write(opened, arguments.join(" "));
    if arguments.iter().any(|one| one == "--stay") {
        std::thread::sleep(Duration::from_secs(600));
    }
}
