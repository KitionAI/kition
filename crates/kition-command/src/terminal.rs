//! `kition` in the person's own terminals: the folder of the path that stays at the end of their PATH,
//! where every other `kition` they have comes first. It is done only when the person asks for it, and
//! needs no administrator: only what is this person's own is changed.
//!
//! On macOS and Linux it is a comment and one line at the end of the settings file of their shell. Kition
//! adds to the file and never replaces it, and takes away nothing but these two lines as it wrote them. On
//! Windows it is an entry of `HKEY_CURRENT_USER\Environment\Path`. A terminal that is open already keeps the
//! PATH it has.
//!
//! `<Kition home>/desktop/terminal` has the person's answer and the files that were changed for it.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ours::{beside, itself, plain};
use crate::{DesktopCommand, PlaceError, not_written};

const FORMAT: u64 = 1;
/// Another window may be at it.
const PATIENCE: Duration = Duration::from_secs(10);
/// The first of the two lines. A changed second line is known by it.
const NOTE: &str = "# Kition Desktop added the next line, so that a terminal finds the kition command. Kition's settings, AI apps, take it away.";

/// What reads the person's PATH when they open a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shell {
    /// Its settings are in this folder: `$ZDOTDIR`, else the person's home folder.
    Zsh(PathBuf),
    /// In the person's home folder. `login`: a terminal starts a login shell, as macOS's does.
    Bash { person: PathBuf, login: bool },
    /// In this folder: `~/.config/fish`.
    Fish(PathBuf),
    /// The key under `HKEY_CURRENT_USER` that has the person's variables: [`WINDOWS_KEY`].
    Windows(String),
    /// One whose settings Kition does not know.
    Other,
}

/// Where Windows has the variables of a person.
pub const WINDOWS_KEY: &str = "Environment";

/// Whether a new terminal finds the command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InTerminal {
    /// The person was not asked yet.
    Unasked,
    On,
    Off,
    /// Kition does not know how to change this person's terminal: they do it themselves.
    Unknown,
}

/// The person was asked, and what was changed for a yes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Answer {
    format: u64,
    /// The settings files that have the two lines, or had them.
    #[serde(default)]
    files: Vec<PathBuf>,
    /// Those of them that Kition made, which go once nothing else is in them.
    #[serde(default)]
    made: Vec<PathBuf>,
}

/// The command of one Kition home in the terminals of one person.
#[derive(Clone, Debug)]
pub struct Terminal {
    command: DesktopCommand,
    shell: Shell,
}

impl Terminal {
    pub fn new(home: impl Into<PathBuf>, shell: Shell) -> Self {
        Self {
            command: DesktopCommand::in_home(home),
            shell,
        }
    }

    /// The folder that is added to the PATH.
    pub fn folder(&self) -> PathBuf {
        self.command.folder()
    }

    /// The settings file the two lines go to; `None` where there is none.
    pub fn file(&self) -> Option<PathBuf> {
        match &self.shell {
            Shell::Zsh(folder) => Some(folder.join(".zshrc")),
            // A login shell reads the first of the three alone: a new one would hide the one that is there.
            Shell::Bash {
                person,
                login: true,
            } => {
                let files =
                    [".bash_profile", ".bash_login", ".profile"].map(|name| person.join(name));
                let there = files.iter().find(|file| itself(file).is_some());
                Some(there.unwrap_or(&files[0]).clone())
            }
            Shell::Bash {
                person,
                login: false,
            } => Some(person.join(".bashrc")),
            Shell::Fish(folder) => Some(folder.join("conf.d").join("kition.fish")),
            Shell::Windows(_) | Shell::Other => None,
        }
    }

    /// What a person adds themselves where Kition cannot: the line for the settings file, or the folder.
    pub fn by_hand(&self) -> String {
        self.line()
            .unwrap_or_else(|| self.folder().to_string_lossy().into_owned())
    }

    pub fn state(&self) -> InTerminal {
        let there = match &self.shell {
            Shell::Windows(key) => self
                .entry()
                .map(|entry| windows_path(key).is_ok_and(|path| has(&path, &entry))),
            _ => self.lines().zip(self.file()).map(|(lines, file)| {
                let text = settings(&file).ok().flatten();
                text.is_some_and(|text| at(&text, &lines).is_some())
            }),
        };
        match there {
            None => InTerminal::Unknown,
            Some(true) => InTerminal::On,
            Some(false) if matches!(self.answer(), Ok(None)) => InTerminal::Unasked,
            Some(false) => InTerminal::Off,
        }
    }

    /// Adds the folder, and keeps that the person wants it.
    pub fn turn_on(&self) -> Result<(), PlaceError> {
        self.command.with_lock(PATIENCE, || {
            let mut answer = self.answer()?.unwrap_or_default();
            match (&self.shell, self.entry(), self.lines(), self.file()) {
                (Shell::Windows(key), Some(entry), ..) => {
                    change_windows_path(key, |path| with(path, &entry))?;
                }
                (_, _, Some(lines), Some(file)) => {
                    // Known before the file has the lines: a Kition that is stopped in between takes away
                    // what it finds later.
                    let made = itself(&file).is_none();
                    for (files, wanted) in [(&mut answer.files, true), (&mut answer.made, made)] {
                        if wanted && !files.contains(&file) {
                            files.push(file.clone());
                        }
                    }
                    self.keep(&answer)?;
                    add(&file, &lines)?;
                }
                _ => {
                    return Err(PlaceError::NotWritten {
                        path: self.folder(),
                        why: "Kition does not know the settings of this terminal".into(),
                    });
                }
            }
            self.keep(&answer)
        })
    }

    /// Takes away what [`turn_on`](Self::turn_on) added, and keeps that the person does not want it. That
    /// is the answer also of one who was asked and said no.
    pub fn turn_off(&self) -> Result<(), PlaceError> {
        self.command.with_lock(PATIENCE, || {
            let mut answer = self.answer()?.unwrap_or_default();
            let gone = self.take_away(&mut answer);
            self.keep(&answer)?;
            gone
        })
    }

    /// Kition is being uninstalled: what it added goes, and so does the answer. A Kition that is installed
    /// later asks again.
    pub fn forget(&self) -> Result<(), PlaceError> {
        if !matches!(self.answer(), Ok(None)) {
            self.turn_off()?;
            let answer = self.answered();
            fs::remove_file(&answer).map_err(|error| not_written(&answer, &error))?;
        }
        Ok(())
    }

    fn take_away(&self, answer: &mut Answer) -> Result<(), PlaceError> {
        if let (Shell::Windows(key), Some(entry)) = (&self.shell, self.entry()) {
            return change_windows_path(key, |path| without(path, &entry));
        }
        // Also of a shell the person had before.
        let mut files = answer.files.clone();
        files.extend(self.file().filter(|file| !answer.files.contains(file)));
        let mut failed = Ok(());
        for file in files {
            match self.take_from(&file, answer.made.contains(&file)) {
                Ok(()) => {
                    answer.files.retain(|other| *other != file);
                    answer.made.retain(|other| *other != file);
                }
                Err(error) => failed = failed.and(Err(error)),
            }
        }
        failed
    }

    /// Takes the two lines out of `file`; a file that Kition `made` goes when nothing else is in it.
    fn take_from(&self, file: &Path, made: bool) -> Result<(), PlaceError> {
        let refused = |error: io::Error| not_written(file, &error);
        // The next content is written beside the file, so that a stop leaves the one or the other; what
        // the person writes meanwhile is looked at again.
        for _ in 0..5 {
            let Some(text) = settings(file).map_err(refused)? else {
                return Ok(());
            };
            let Some((start, end)) = self.all_lines().iter().find_map(|lines| at(&text, lines))
            else {
                // The person changed the line: it is theirs now, and only they know what it is for.
                let changed = at(&text, &format!("{NOTE}\n")).is_some()
                    && self.quoted().iter().any(|folder| contains(&text, folder));
                return if changed {
                    Err(PlaceError::Edited { path: file.into() })
                } else {
                    Ok(())
                };
            };
            let rest = [&text[..start], &text[end..]].concat();
            if replace(file, &text, &rest, made).map_err(refused)? {
                return Ok(());
            }
        }
        Err(refused(io::Error::other("it is being written to")))
    }

    /// The two lines in every shell that Kition knows: a file may be read by more than one.
    fn all_lines(&self) -> Vec<String> {
        let shells = [Shell::Zsh(PathBuf::new()), Shell::Fish(PathBuf::new())];
        let of = |shell| Self {
            command: self.command.clone(),
            shell,
        };
        shells
            .into_iter()
            .filter_map(|shell| of(shell).lines())
            .collect()
    }

    /// The folder as the lines have it.
    fn quoted(&self) -> [String; 2] {
        let folder = self.folder().to_string_lossy().into_owned();
        let fish = folder.replace('\\', r"\\").replace('\'', r"\'");
        [folder.replace('\'', r"'\''"), fish].map(|folder| format!("'{folder}'"))
    }

    fn lines(&self) -> Option<String> {
        self.line().map(|line| format!("{NOTE}\n{line}\n"))
    }

    /// The line that adds the folder, unless it is on the PATH.
    fn line(&self) -> Option<String> {
        let folder = self.folder();
        // A PATH has no folder with a colon in its name.
        let named = |folder: &str| !folder.contains([':', '\n', '\r', '\0']);
        if !folder.to_str().is_some_and(named) {
            return None;
        }
        let [posix, fish] = self.quoted();
        match self.shell {
            Shell::Zsh(_) | Shell::Bash { .. } => Some(format!(
                r#"case ":$PATH:" in *:{posix}:*) ;; *) export PATH="$PATH":{posix} ;; esac"#
            )),
            Shell::Fish(_) => Some(format!(
                "contains -- {fish} $PATH; or set -gx PATH $PATH {fish}"
            )),
            Shell::Windows(_) | Shell::Other => None,
        }
    }

    /// The folder as an entry of Windows' PATH, which has none with one of these.
    fn entry(&self) -> Option<String> {
        let folder = self.folder();
        folder
            .to_str()
            .filter(|folder| !folder.contains([';', '%', '"', '\0']))
            .map(str::to_owned)
    }

    fn answered(&self) -> PathBuf {
        self.command.home.join("desktop").join("terminal")
    }

    fn answer(&self) -> Result<Option<Answer>, PlaceError> {
        let path = self.answered();
        let text = plain(&path).map_err(|error| not_written(&path, &error))?;
        let Some(text) = text else { return Ok(None) };
        serde_json::from_slice(&text)
            .ok()
            .filter(|answer: &Answer| answer.format == FORMAT)
            .map(Some)
            .ok_or(PlaceError::NotOurs { path })
    }

    fn keep(&self, answer: &Answer) -> Result<(), PlaceError> {
        let path = self.answered();
        let answer = Answer {
            format: FORMAT,
            ..answer.clone()
        };
        let text = serde_json::to_string_pretty(&answer).unwrap_or_default();
        let new = beside(&path);
        fs::write(&new, format!("{text}\n"))
            .and_then(|()| fs::rename(&new, &path))
            .map_err(|error| not_written(&path, &error))
    }
}

/// The file a settings file is, where links lead: people keep these files in a folder of their own.
fn target(file: &Path) -> io::Result<PathBuf> {
    match itself(file) {
        Some(_) => fs::canonicalize(file),
        None => Ok(file.to_path_buf()),
    }
}

/// What is in the settings file, `None` when there is none. Anything but a plain file is refused.
fn settings(file: &Path) -> io::Result<Option<Vec<u8>>> {
    plain(&target(file)?)
}

/// Where `lines` are in `text`: from the beginning of a line.
fn at(text: &[u8], lines: &str) -> Option<(usize, usize)> {
    let lines = lines.as_bytes();
    let starts = text.windows(lines.len()).enumerate();
    let mut found =
        starts.filter(|(start, part)| *part == lines && (*start == 0 || text[*start - 1] == b'\n'));
    found.next().map(|(start, _)| (start, start + lines.len()))
}

fn contains(text: &[u8], words: &str) -> bool {
    text.windows(words.len().max(1))
        .any(|part| part == words.as_bytes())
}

/// Adds `lines` at the end of `file` in one write, when they are not there. Nothing in it is replaced.
fn add(file: &Path, lines: &str) -> Result<(), PlaceError> {
    let refused = |error: io::Error| not_written(file, &error);
    let there = settings(file).map_err(refused)?;
    if there.as_ref().is_some_and(|text| at(text, lines).is_some()) {
        return Ok(());
    }
    let file = target(file).map_err(refused)?;
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(refused)?;
    }
    // A last line that does not end would swallow the next.
    let ends = there.is_none_or(|text| text.is_empty() || text.ends_with(b"\n"));
    let lines = format!("{}{lines}", if ends { "" } else { "\n" });
    let mut open = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&file)
        .map_err(refused)?;
    open.write_all(lines.as_bytes())
        .and_then(|()| open.sync_all())
        .map_err(refused)
}

/// Puts `rest` in the place of `text`, which `file` has; `false` when it has something else by now. A file
/// that Kition `made` goes when nothing is left.
fn replace(file: &Path, text: &[u8], rest: &[u8], made: bool) -> io::Result<bool> {
    let file = target(file)?;
    let is_same = || Ok::<_, io::Error>(plain(&file)?.as_deref() == Some(text));
    if made && rest.is_empty() {
        return Ok(is_same()? && fs::remove_file(&file).map(|()| true)?);
    }
    let new = beside(&file);
    // A Kition that was stopped was writing it: nothing in it is not in the file as well.
    if plain(&new)?.is_some_and(|begun| rest.starts_with(&begun)) {
        fs::remove_file(&new)?;
    }
    let mut next = OpenOptions::new().write(true).create_new(true).open(&new)?;
    let done = next
        .write_all(rest)
        .and_then(|()| next.set_permissions(fs::metadata(&file)?.permissions()))
        .and_then(|()| next.sync_all())
        .and_then(|()| is_same());
    drop(next);
    match done {
        Ok(true) => fs::rename(&new, &file).map(|()| true),
        other => {
            let _ = fs::remove_file(&new);
            other
        }
    }
}

/// Whether two entries of Windows' PATH are the same folder.
fn same(one: &str, other: &str) -> bool {
    let folder = |entry: &str| {
        let entry = entry.trim().trim_matches('"');
        entry.trim_end_matches(['\\', '/']).to_lowercase()
    };
    folder(one) == folder(other)
}

fn has(path: &str, entry: &str) -> bool {
    path.split(';').any(|there| same(there, entry))
}

/// Windows' `path` with `entry` at its end; `None` when it is there already.
fn with(path: &str, entry: &str) -> Option<String> {
    if has(path, entry) {
        return None;
    }
    let between = if path.is_empty() || path.ends_with(';') {
        ""
    } else {
        ";"
    };
    Some(format!("{path}{between}{entry}"))
}

/// Windows' `path` without `entry`, every other entry as it is; `None` when it is not there.
fn without(path: &str, entry: &str) -> Option<String> {
    let rest: Vec<&str> = path
        .split(';')
        .filter(|there| !same(there, entry))
        .collect();
    has(path, entry).then(|| rest.join(";"))
}

#[cfg(windows)]
use registry::{change as change_windows_path, read as windows_path};

#[cfg(not(windows))]
fn windows_path(_key: &str) -> Result<String, PlaceError> {
    Ok(String::new())
}

#[cfg(not(windows))]
fn change_windows_path(
    key: &str,
    _change: impl Fn(&str) -> Option<String>,
) -> Result<(), PlaceError> {
    Err(PlaceError::NotWritten {
        path: key.into(),
        why: "this computer has no registry".into(),
    })
}

/// The person's own PATH in Windows' registry. It keeps its kind: one with variables in it (`%...%`) stays
/// one that Windows fills in.
#[cfg(windows)]
mod registry {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, LPARAM, WIN32_ERROR, WPARAM};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SAM_FLAGS,
        REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    use windows::core::{HSTRING, w};

    use crate::PlaceError;

    /// The longest a variable may be.
    const LONGEST: usize = 32_767;
    /// How long each open window is waited for when it is told of the change (ms).
    const TOLD_WITHIN: u32 = 200;

    struct Key(HKEY, String);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: the key is open, and nothing uses it any more.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }

    impl Key {
        fn open(name: &str, access: REG_SAM_FLAGS) -> Result<Self, PlaceError> {
            let mut key = HKEY::default();
            // SAFETY: the name ends with a zero, and both live until the call is done.
            let opened = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(name),
                    None,
                    access,
                    &mut key,
                )
            };
            done(name, opened)?;
            Ok(Self(key, name.to_owned()))
        }

        /// The value `Path` and its kind; a person who has none has an empty one.
        fn path(&self) -> Result<(String, REG_VALUE_TYPE), PlaceError> {
            for _ in 0..5 {
                let (mut kind, mut size) = (REG_VALUE_TYPE::default(), 0_u32);
                let ask = |kind: Option<*mut REG_VALUE_TYPE>,
                           data: Option<*mut u8>,
                           size: *mut u32| {
                    // SAFETY: `data` has room for `size` bytes, and all of it lives until the call is done.
                    unsafe { RegQueryValueExW(self.0, w!("Path"), None, kind, data, Some(size)) }
                };
                let asked = ask(Some(&mut kind), None, &mut size);
                if asked == ERROR_FILE_NOT_FOUND {
                    return Ok((String::new(), REG_EXPAND_SZ));
                }
                done(&self.1, asked)?;
                let mut data = vec![0_u16; (size as usize).div_ceil(2)];
                let room = size;
                if ask(Some(&mut kind), Some(data.as_mut_ptr().cast()), &mut size).is_err()
                    || size > room
                {
                    // It grew meanwhile.
                    continue;
                }
                if kind != REG_SZ && kind != REG_EXPAND_SZ {
                    return Err(refused(&self.1, "the PATH there is not a text"));
                }
                data.truncate(size as usize / 2);
                while data.last() == Some(&0) {
                    data.pop();
                }
                let path = String::from_utf16(&data)
                    .map_err(|_| refused(&self.1, "the PATH there cannot be read"))?;
                return Ok((path, kind));
            }
            Err(refused(&self.1, "the PATH there is being written to"))
        }
    }

    fn refused(key: &str, why: &str) -> PlaceError {
        PlaceError::NotWritten {
            path: format!("HKEY_CURRENT_USER\\{key}\\Path").into(),
            why: why.to_owned(),
        }
    }

    fn done(key: &str, answer: WIN32_ERROR) -> Result<(), PlaceError> {
        answer.ok().map_err(|error| refused(key, &error.message()))
    }

    pub fn read(key: &str) -> Result<String, PlaceError> {
        Ok(Key::open(key, KEY_QUERY_VALUE)?.path()?.0)
    }

    /// Writes what `change` makes of the PATH, `None` for nothing, and tells the programs that are open, so
    /// that a terminal opened from them has it.
    pub fn change(key: &str, change: impl Fn(&str) -> Option<String>) -> Result<(), PlaceError> {
        let open = Key::open(key, KEY_QUERY_VALUE | KEY_SET_VALUE)?;
        let (path, kind) = open.path()?;
        let Some(next) = change(&path) else {
            return Ok(());
        };
        let text: Vec<u16> = next.encode_utf16().chain([0]).collect();
        if text.len() > LONGEST {
            return Err(refused(key, "the PATH there is as long as it may be"));
        }
        let bytes: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        // SAFETY: the bytes are a text that ends with a zero and live until the call is done.
        let written = unsafe { RegSetValueExW(open.0, w!("Path"), None, kind, Some(&bytes)) };
        done(key, written)?;
        // SAFETY: the word lives as long as the program.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(w!("Environment").as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                TOLD_WITHIN,
                None,
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn windows_path_keeps_every_other_entry_as_it_is() {
        let entry = r"C:\Users\Ana Li\.kition\desktop\bin";
        for path in [
            "",
            r"%USERPROFILE%\bin",
            r"%USERPROFILE%\bin;",
            r#""C:\a b";;C:\c\"#,
        ] {
            let added = with(path, entry).unwrap_or_else(|| panic!("{path}"));
            assert!(added.starts_with(path) && added.ends_with(entry), "{added}");
            assert_eq!(with(&added, entry), None);
            let rest = without(&added, entry).unwrap_or_else(|| panic!("{added}"));
            assert_eq!(rest.trim_end_matches(';'), path.trim_end_matches(';'));
            assert_eq!(without(&rest, entry), None);
        }
        // The same folder, as a person may write it.
        let theirs = format!(r#"C:\a;"{}\";C:\b"#, entry.to_uppercase());
        assert_eq!(with(&theirs, entry), None);
        assert_eq!(without(&theirs, entry).as_deref(), Some(r"C:\a;C:\b"));
        assert!(!has(r"C:\Users\Ana Li\.kition\desktop\bin2", entry));
    }

    #[test]
    fn a_folder_that_no_path_can_name_is_left_to_the_person() {
        let shell = Shell::Zsh(PathBuf::from("/home/ana"));
        let odd = Terminal::new("/home/ana/a:b", shell);
        assert_eq!(odd.state(), InTerminal::Unknown);
        let person = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let other = Terminal::new(person.path().join(".kition"), Shell::Other);
        assert_eq!(other.state(), InTerminal::Unknown);
        assert_eq!(other.by_hand(), other.folder().to_string_lossy());
        assert!(other.turn_on().is_err());
        assert_eq!(other.answer(), Ok(None));
    }

    /// A Kition that was stopped while it took the lines away leaves the file as it was, and what it had
    /// begun beside it does not keep the next one from ending the work. A person's own file there does.
    #[test]
    fn what_a_stopped_kition_was_writing_is_no_obstacle() {
        let person = good(tempfile::tempdir());
        let file = person.path().join(".zshrc");
        good(fs::write(&file, "alias a=b\n"));
        let terminal = Terminal::new(
            person.path().join(".kition"),
            Shell::Zsh(person.path().into()),
        );
        good(terminal.turn_on());
        good(fs::write(beside(&file), "alias"));
        good(terminal.turn_off());
        assert_eq!(good(fs::read_to_string(&file)), "alias a=b\n");
        assert!(!beside(&file).exists());

        good(terminal.turn_on());
        good(fs::write(beside(&file), "my own"));
        assert!(terminal.turn_off().is_err());
        assert_eq!(good(fs::read_to_string(beside(&file))), "my own");
        assert_eq!(terminal.state(), InTerminal::On);
    }

    #[cfg(windows)]
    #[test]
    fn the_registry_keeps_the_kind_of_the_path() {
        use windows::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_ALL_ACCESS, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE,
            REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegQueryValueExW,
            RegSetValueExW,
        };
        use windows::core::{HSTRING, PCWSTR, w};
        let name = format!("Software\\Kition test {}", std::process::id());
        let mut key = HKEY::default();
        // SAFETY: every text ends with a zero and lives until its call is done.
        unsafe {
            let made = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(&name),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_ALL_ACCESS,
                None,
                &mut key,
                None,
            );
            good(made.ok());
        }
        let home = good(tempfile::tempdir());
        let terminal = Terminal::new(home.path().join(".kition"), Shell::Windows(name.clone()));
        let kind = || {
            let mut kind = REG_VALUE_TYPE::default();
            // SAFETY: as above.
            let asked =
                unsafe { RegQueryValueExW(key, w!("Path"), None, Some(&mut kind), None, None) };
            good(asked.ok());
            kind
        };
        // A person who has no PATH of their own.
        assert_eq!(terminal.state(), InTerminal::Unasked);
        good(terminal.turn_on());
        assert_eq!(terminal.state(), InTerminal::On);
        assert_eq!(kind(), REG_EXPAND_SZ);
        good(terminal.turn_off());
        assert_eq!(
            (terminal.state(), windows_path(&name)),
            (InTerminal::Off, Ok(String::new()))
        );

        for theirs in [REG_SZ, REG_EXPAND_SZ] {
            let path = r"%USERPROFILE%\工具;C:\a";
            let bytes: Vec<u8> = path
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            // SAFETY: as above.
            good(unsafe { RegSetValueExW(key, w!("Path"), None, theirs, Some(&bytes)) }.ok());
            good(terminal.turn_on());
            let folder = terminal.folder().to_string_lossy().into_owned();
            assert_eq!(windows_path(&name), Ok(format!("{path};{folder}")));
            assert_eq!(kind(), theirs);
            good(terminal.turn_off());
            assert_eq!(windows_path(&name), Ok(path.to_owned()));
            assert_eq!(kind(), theirs);
        }
        good(terminal.forget());
        assert_eq!(terminal.state(), InTerminal::Unasked);
        // SAFETY: as above; the key is not used any more.
        unsafe {
            let _ = RegCloseKey(key);
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&name));
        }
    }
}
