//! The program at `<Kition home>/desktop/bin/kition.exe` on Windows. Other AI apps are given its
//! path and keep it running, so it is never replaced: it reads `current` beside it, starts the
//! `kition.exe` of that version with the same arguments, input and output, and ends as that one ends.
//! macOS and Linux have a symbolic link there; the program builds on them for its tests.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command};
use std::thread;
use std::time::Duration;

const PROGRAM: &str = if cfg!(windows) {
    "kition.exe"
} else {
    "kition"
};
/// More than any version has; `current` is one line.
const LONGEST: u64 = 1024;
/// Kition may be switching to another version at this moment.
const ATTEMPTS: u32 = 5;

fn main() {
    let code = run().unwrap_or_else(|why| {
        eprintln!("kition: {why}\nOpen Kition to put the command back.");
        1
    });
    std::process::exit(code)
}

fn run() -> Result<i32, String> {
    let own = std::env::current_exe().map_err(|error| error.to_string())?;
    let folder = own.parent().unwrap_or(Path::new("."));
    #[cfg(windows)]
    system::leave_ctrl_c_to_the_program();
    let mut child = started(folder)?;
    #[cfg(windows)]
    system::end_together(&child);
    let status = child.wait().map_err(|error| error.to_string())?;
    Ok(status.code().unwrap_or(1))
}

fn started(folder: &Path) -> Result<Child, String> {
    let mut attempt = 1;
    loop {
        match start(folder) {
            Err(_) if attempt < ATTEMPTS => {
                attempt += 1;
                thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

fn start(folder: &Path) -> Result<Child, String> {
    let current = folder.join("current");
    // A pipe in its place would be read without an end.
    if !current.is_file() {
        return Err(format!("{} is not there", current.display()));
    }
    let mut version = String::new();
    File::open(&current)
        .and_then(|file| file.take(LONGEST + 1).read_to_string(&mut version))
        .map_err(|error| format!("{}: {error}", current.display()))?;
    if version.len() as u64 > LONGEST {
        return Err(format!("{} names no version", current.display()));
    }
    let version = version.trim();
    // Anything else could name another program, or this one, which would start itself without end.
    semver::Version::parse(version)
        .map_err(|_| format!("{} names no version", current.display()))?;
    let program = folder.join(version).join(PROGRAM);
    Command::new(&program)
        .args(std::env::args_os().skip(1))
        .spawn()
        .map_err(|error| format!("{}: {error}", program.display()))
}

#[cfg(windows)]
mod system {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::SetConsoleCtrlHandler;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_BASIC_LIMIT_INFORMATION,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use windows::core::{BOOL, PCWSTR};

    unsafe extern "system" fn handled(_kind: u32) -> BOOL {
        BOOL(1)
    }

    /// Ctrl+C reaches both programs. The one that does the work decides what it means; this one
    /// waits for it. A handler, unlike ignoring the key, is not handed on to the program.
    pub fn leave_ctrl_c_to_the_program() {
        // SAFETY: `handled` touches nothing and lives as long as the program.
        let _ = unsafe { SetConsoleCtrlHandler(Some(handled), true) };
    }

    /// An app that stops this program means the one it started: Windows ends `child` when the job's
    /// last handle, which this program keeps open, goes with it. What `child` starts in turn is not
    /// in the job.
    pub fn end_together(child: &Child) {
        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                    | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: `limits` is the structure the class names, with its size; both handles are open.
        unsafe {
            let Ok(job) = CreateJobObjectW(None, PCWSTR::null()) else {
                return;
            };
            let limited = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            );
            if limited.is_ok() {
                let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()));
            }
        }
    }
}
