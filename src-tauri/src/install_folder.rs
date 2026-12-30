//! The folder Kition is installed in, before an update ends Kition: Setup of the new version writes there.
//! Where Windows denies that, Setup asks for an administrator's permission itself, for this account
//! (`windows/folder-rights.nsh`). An account that is no administrator's cannot give it, so its Kition
//! stays open and says so.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Result};
use std::path::Path;

/// Whether an update can be installed over this Kition, or why not.
pub fn takes_update() -> std::result::Result<(), String> {
    if !cfg!(windows) {
        return Ok(());
    }
    let Ok(program) = std::env::current_exe() else {
        return Ok(());
    };
    match program.parent() {
        Some(folder) if denied(folder, &program) && !may_ask() => Err(format!(
            "only an administrator can change the folder Kition is in: {}",
            folder.display()
        )),
        _ => Ok(()),
    }
}

/// Whether this account is denied to add files to `folder` or to replace `program` in it.
fn denied(folder: &Path, program: &Path) -> bool {
    fn is_denied<T>(tried: Result<T>) -> bool {
        // A program that runs cannot be opened for writing either, which is another error.
        tried.is_err_and(|error| error.kind() == ErrorKind::PermissionDenied)
    }
    let file = tempfile::Builder::new()
        .prefix(".kition-update-")
        .tempfile_in(folder);
    is_denied(file) || is_denied(open_to_replace(program))
}

/// Opens `program` as Setup does to see whether it may replace it: to write, and in Windows to delete.
fn open_to_replace(program: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // GENERIC_WRITE and DELETE
        options.access_mode(0x4001_0000);
    }
    options.open(program)
}

/// Whether this account is an administrator's, which Windows keeps without its rights until the person
/// agrees.
#[cfg(windows)]
fn may_ask() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType,
        TokenElevationTypeLimited,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token = HANDLE::default();
    let mut kind = TOKEN_ELEVATION_TYPE::default();
    let mut size = 0;
    // SAFETY: the token is this process's own and closed once; `kind` has the size that is passed.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let read = GetTokenInformation(
            token,
            TokenElevationType,
            Some((&raw mut kind).cast()),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        read.is_ok() && kind == TokenElevationTypeLimited
    }
}

#[cfg(not(windows))]
fn may_ask() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Has the system deny everyone to add files to `folder`, or lets them again.
    #[cfg(windows)]
    fn deny(folder: &Path, on: bool) {
        let rule: &[&str] = if on {
            &["/deny", "*S-1-1-0:(WD)"]
        } else {
            &["/remove:d", "*S-1-1-0"]
        };
        let ran = std::process::Command::new("icacls")
            .arg(folder)
            .args(rule)
            .output();
        assert!(ran.is_ok_and(|ran| ran.status.success()));
    }

    #[cfg(unix)]
    fn deny(folder: &Path, on: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode(if on { 0o555 } else { 0o755 });
        assert!(std::fs::set_permissions(folder, mode).is_ok());
    }

    #[test]
    fn a_folder_that_takes_no_files_is_denied() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let program = folder.path().join("Kition.exe");
        std::fs::write(&program, "the program")?;
        assert!(!denied(folder.path(), &program));
        deny(folder.path(), true);
        let answer = denied(folder.path(), &program);
        deny(folder.path(), false);
        assert!(answer);
        // What was tried leaves nothing.
        assert_eq!(std::fs::read_dir(folder.path())?.count(), 1);
        assert_eq!(std::fs::read(&program)?, b"the program");
        Ok(())
    }

    #[test]
    fn a_program_that_is_not_there_is_no_denial() -> Result<()> {
        let folder = tempfile::tempdir()?;
        assert!(!denied(folder.path(), &folder.path().join("Kition.exe")));
        Ok(())
    }
}
