//! Stands in for the `kition` program in the tests of `kition-command`. Its version is the name of
//! the folder it is in; one that ends in `-refused` does not start, `-noisy` says much before it
//! states its version, `-slow` never states it and `-other` states another.
//!
//! ```text
//! kition --version          states the version
//! kition hold               holds the version, as a running command does, until its input ends
//! kition echo <words>       input to output, the words to the error output, ends with code 7
//! kition agent <words>      leaves the words in `said` beside the program
//! ```

use std::fs::File;
use std::io;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    match act(&words) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn act(words: &[String]) -> io::Result<u8> {
    let own = std::fs::canonicalize(std::env::current_exe()?)?;
    let folder = own.parent().unwrap_or(Path::new("."));
    let version = folder
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    match words.first().map(String::as_str) {
        Some("--version") if version.ends_with("-refused") => {
            eprintln!("this system does not allow it");
            Ok(3)
        }
        Some("--version") if version.ends_with("-slow") => {
            std::thread::sleep(std::time::Duration::from_secs(120));
            Ok(0)
        }
        Some("--version") if version.ends_with("-other") => {
            println!("kition 9.9.9 (kit protocol 3, index format 1)");
            Ok(0)
        }
        Some("--version") => {
            if version.ends_with("-noisy") {
                eprintln!("{}", "a warning\n".repeat(100_000));
            }
            println!("kition {version} (kit protocol 3, index format 1)");
            Ok(0)
        }
        Some("hold") => {
            let hold = File::create(folder.with_file_name(format!("{version}.use")))?;
            hold.lock_shared()?;
            println!("held");
            io::copy(&mut io::stdin(), &mut io::sink())?;
            Ok(0)
        }
        Some("echo") => {
            io::copy(&mut io::stdin(), &mut io::stdout())?;
            eprintln!("{}", words[1..].join("|"));
            Ok(7)
        }
        Some("agent") => {
            std::fs::write(folder.join("said"), words.join("|"))?;
            Ok(0)
        }
        _ => Ok(2),
    }
}
