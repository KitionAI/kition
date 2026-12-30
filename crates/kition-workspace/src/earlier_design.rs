//! A `.kdesign` file of the earlier Design, the editor that is Kition Mockup now. The Design of
//! today writes `.kdesign` too, says the same in `mimetype` and `meta.json`, and would show such a
//! file as an empty page: only the content tells them apart. Kition makes the `.kmockup` file of it,
//! with the content as it was but for the name of its root and of the libraries that have a copy too.
//! `kits/earlier-files.json` names the two editors and their files.
//!
//! The person's file is only ever read: it stays where it is, byte for byte, and the copy takes a
//! name beside it that no file has, once it is whole. The copy names the file it was made of, by its
//! bytes and its place (`converted-from.json`, which Mockup keeps when it saves). So the same file
//! opened again opens the same copy, also after the person renamed the copy or moved the whole
//! workspace, and a duplicate of the file, in this workspace or another, never opens the copy the
//! person worked on. A file changed, moved or renamed since is given a copy of its own.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use kition_core::claimed::rename_claimed;
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use tempfile::TempPath;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::assets::workspace_id_in;

/// The object that holds a document.
#[derive(Deserialize)]
struct Root {
    id: String,
    #[serde(rename = "type")]
    kind: String,
}

/// What a file says of itself: its extension, its editor, its format and its root.
#[derive(Deserialize)]
struct Named {
    name: String,
    extension: String,
    kit: String,
    format: String,
    mimetype: String,
    root: Root,
}

#[derive(Deserialize)]
struct EarlierFiles {
    written: Named,
    is: Named,
    /// The type of an object only the earlier editor's files hold.
    with: String,
    /// The type of an object only today's hold.
    without: String,
    /// The type of the object that names a library by its file.
    library: String,
    /// The extensions of the files an earlier Kition opened and none of today's kits does.
    retired: Vec<String>,
}

#[allow(clippy::expect_used)] // the file is in the program, and the tests read it
static EARLIER: LazyLock<EarlierFiles> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../kits/earlier-files.json"))
        .expect("kits/earlier-files.json")
});

/// The most a file may hold to be copied: what Mockup opens. Checked before anything of that size is
/// read into memory or written.
#[derive(Clone, Copy)]
struct Limits {
    /// The file itself, in bytes.
    file: u64,
    /// The files in it.
    entries: u16,
    /// One of them, unpacked.
    entry: u64,
    /// All of them, unpacked.
    total: u64,
}

const LIMITS: Limits = Limits {
    file: 1 << 30,
    entries: u16::MAX - 1,
    entry: 512 << 20,
    total: 2 << 30,
};

const CONTENT: &str = "content.json";
const MIMETYPE: &str = "mimetype";
/// The entry of a copy that says what it was made of ([`Origin`]).
const ORIGIN: &str = "converted-from.json";
const MAX_ORIGIN: u64 = 4096;

/// An earlier design as its copy names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Origin {
    /// Of its bytes.
    sha256: String,
    #[serde(flatten)]
    place: Place,
}

impl Origin {
    fn is(&self, other: &Self) -> bool {
        self.sha256 == other.sha256 && self.place.is(&other.place)
    }
}

/// Where a file is. As hashes, so that a copy the person sends to somebody names none of their folders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Place {
    /// On this computer.
    place: String,
    /// In its workspace, with the workspace's own id: the place holds when the workspace moves, and is
    /// no file's of another one. `None` for a file in no workspace, or in one that has no id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    within: Option<String>,
}

impl Place {
    fn of(path: &Path, root: Option<&Path>) -> io::Result<Self> {
        let hash = |start: &str, path: &Path| {
            let parts: Vec<_> = path
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect();
            hex::encode(Sha256::digest(format!("{start}{}", parts.join("/"))))
        };
        let real = match fs::canonicalize(path) {
            Ok(real) => real,
            // A library may be gone; its folder is there.
            Err(_) => fs::canonicalize(folder_of(path))?.join(path.file_name().unwrap_or_default()),
        };
        let within = match root.and_then(|root| Some((root, workspace_id_in(root)?))) {
            Some((root, id)) => real
                .strip_prefix(fs::canonicalize(root)?)
                .ok()
                .map(|within| hash(&format!("{id}:"), within)),
            None => None,
        };
        Ok(Self {
            place: hash("", &real),
            within,
        })
    }

    fn is(&self, other: &Self) -> bool {
        self.place == other.place || (self.within.is_some() && self.within == other.within)
    }
}

/// The Mockup file of an earlier design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub path: PathBuf,
    /// Whether it was made now; one that was there is opened again.
    pub made: bool,
}

/// The copy of an earlier design: the one it has, or a new one nobody can see yet.
pub enum Prepared {
    There(PathBuf),
    New(Box<Draft>),
}

/// A copy that is whole but has a hidden name, for what belongs to it to be made ready first.
pub struct Draft {
    file: TempPath,
    /// The design it was made of.
    path: PathBuf,
    source: Origin,
    libraries: Libraries,
    _one: MutexGuard<'static, ()>,
}

/// One copy is made at a time, so two askers of one file get the same one.
static MAKING: Mutex<()> = Mutex::new(());

/// Whether an earlier Kition opened files of `extension` (lowercase, without the dot) with a kit that is
/// gone: they are still the person's, and stay listed.
pub fn is_retired(extension: &str) -> bool {
    EARLIER.retired.iter().any(|retired| retired == extension)
}

/// The editor that opens the copies.
pub fn kit() -> &'static str {
    &EARLIER.is.kit
}

/// The name a copy of `path` has when no other file has it.
pub fn copy_name(path: &Path) -> String {
    numbered_name(path, 1)
}

fn numbered_name(path: &Path, number: usize) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let count = if number == 1 {
        String::new()
    } else {
        format!(" {number}")
    };
    format!("{stem}{count}.{}", EARLIER.is.extension)
}

/// The copy of `path`, when it is a file of the earlier Design: the one beside it, or a new
/// `.kmockup` file with a free name there. `None` for any other file. `path` itself is never changed.
/// `root` is the folder a library's path that starts with `/` is in, and none may leave.
pub fn to_mockup(path: &Path, root: Option<&Path>) -> io::Result<Option<Copy>> {
    match prepare(path, root)? {
        None => Ok(None),
        Some(Prepared::There(path)) => Ok(Some(Copy { path, made: false })),
        Some(Prepared::New(draft)) => draft.place().map(Some),
    }
}

/// [`to_mockup`], with a new copy still under a hidden name.
pub fn prepare(path: &Path, root: Option<&Path>) -> io::Result<Option<Prepared>> {
    prepare_within(path, root, &LIMITS)
}

/// Whether `path` is a file of the earlier Design. Nothing is written.
pub fn is_earlier(path: &Path) -> io::Result<bool> {
    Ok(Earlier::open(path, &LIMITS)?.is_some())
}

/// The copy of the earlier design `path` as bytes, for a person who chooses where it goes.
pub fn mockup_bytes(path: &Path, root: Option<&Path>) -> io::Result<Option<Vec<u8>>> {
    let Some(mut earlier) = Earlier::open(path, &LIMITS)? else {
        return Ok(None);
    };
    let source = earlier.source(root)?;
    let mut bytes = Vec::new();
    let libraries = Libraries::of(path, root);
    earlier.write_copy(&source, &libraries, Cursor::new(&mut bytes))?;
    earlier.check_unchanged()?;
    earlier.limits.check_copy(bytes.len() as u64)?;
    Ok(Some(bytes))
}

/// Why no agent and no editor may be given `path` as it is: it is a file of the earlier Design, and
/// only a person's opening makes the copy; or it cannot be told whether it is one. `None` for any
/// other file, and for one that is not there. Nothing is written.
pub fn refusal(path: &Path, root: Option<&Path>) -> Option<String> {
    let mut earlier = match Earlier::open(path, &LIMITS) {
        Ok(earlier) => earlier?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            return Some(format!(
                "Kition cannot tell which of its editors made this file ({error}). Nothing was opened, copied or changed"
            ));
        }
    };
    let (was, is) = (&EARLIER.written.name, &EARLIER.is.name);
    let copy = earlier
        .source(root)
        .and_then(|source| copy_of(path, &source));
    let next = match copy {
        Ok(Some(copy)) => format!(
            "Its {is} copy is {}: use that file",
            copy.file_name().unwrap_or_default().to_string_lossy()
        ),
        _ => format!(
            "A person has to open it once in Kition, which makes a .{} copy beside it for {is} and leaves this file as it is",
            EARLIER.is.extension
        ),
    };
    Some(format!(
        "an earlier {was} made this file, and that editor is {is} now. {next}. Nothing was opened, copied or changed"
    ))
}

fn prepare_within(
    path: &Path,
    root: Option<&Path>,
    limits: &Limits,
) -> io::Result<Option<Prepared>> {
    if !has_extension(path, &EARLIER.written.extension) {
        return Ok(None);
    }
    let one = MAKING.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut earlier) = Earlier::open(path, limits)? else {
        return Ok(None);
    };
    let source = earlier.source(root)?;
    if let Some(path) = copy_of(path, &source)? {
        return Ok(Some(Prepared::There(path)));
    }
    let mut file = tempfile::Builder::new()
        .prefix(".kition-")
        .suffix(".tmp")
        .tempfile_in(folder_of(path))?;
    let libraries = Libraries::of(path, root);
    earlier.write_copy(&source, &libraries, BufWriter::new(file.as_file_mut()))?;
    limits.check_copy(file.as_file().metadata()?.len())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Whoever may read the design may read its copy, and its owner may save it.
        let mode = (earlier.metadata.permissions().mode() & 0o777) | 0o600;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
    }
    file.as_file().sync_all()?;
    earlier.check_unchanged()?;
    Ok(Some(Prepared::New(Box::new(Draft {
        file: file.into_temp_path(),
        path: path.to_owned(),
        source,
        libraries,
        _one: one,
    }))))
}

impl Draft {
    /// The finished file, under the hidden name it has until it is placed.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// A kept state of the design (its content, as the document store has it) as Mockup reads it;
    /// `None` when it is no such state.
    pub fn state(&self, state: &[u8]) -> Option<Vec<u8>> {
        state_today(state, &self.libraries)
    }

    /// Gives the copy its name beside the design. When another program made the design's copy
    /// meanwhile, that one is the answer, and this one goes.
    pub fn place(self) -> io::Result<Copy> {
        place_beside(self.file, &self.path, &self.source)
    }
}

fn state_today(state: &[u8], libraries: &Libraries) -> Option<Vec<u8>> {
    serde_json::from_slice::<Told>(state)
        .is_ok_and(|told| told.is_earlier())
        .then(|| part_today(state, libraries))?
}

fn folder_of(path: &Path) -> &Path {
    match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|its| its.eq_ignore_ascii_case(extension))
}

/// Puts the finished file beside `path` under its name with `.kmockup`, a number after it when that
/// is taken by anything but a copy of `source`. No file is ever replaced, and no part of this one is
/// ever read under that name.
fn place_beside(mut finished: TempPath, path: &Path, source: &Origin) -> io::Result<Copy> {
    for number in 1..1000 {
        let target = path.with_file_name(numbered_name(path, number));
        let refused = match finished.persist_noclobber(&target) {
            Ok(()) => {
                return Ok(Copy {
                    path: target,
                    made: true,
                });
            }
            Err(refused) => refused,
        };
        finished = refused.path;
        let is_taken = |error: &io::Error| error.kind() == io::ErrorKind::AlreadyExists;
        if !is_taken(&refused.error) {
            // A disk without a rename that refuses, and without hard links (ExFAT).
            match rename_claimed(&finished, &target) {
                Ok(()) => {
                    return Ok(Copy {
                        path: target,
                        made: true,
                    });
                }
                Err(error) if is_taken(&error) => {}
                Err(error) => return Err(error),
            }
        }
        if made_of(&target).is_some_and(|origin| source.is(&origin)) {
            return Ok(Copy {
                path: target,
                made: false,
            });
        }
    }
    Err(io::Error::other("no free name beside the file"))
}

/// The copy made of `source`, the file `path`, in its folder: the one with the name it was given, else
/// the only one there is. Of several with other names none can be told to be the person's.
fn copy_of(path: &Path, source: &Origin) -> io::Result<Option<PathBuf>> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let number_of = |its: &str| match its.strip_prefix(&*stem)? {
        "" => Some(1),
        count => count.strip_prefix(' ')?.parse::<usize>().ok(),
    };
    let mut named: Option<(usize, PathBuf)> = None;
    let mut others = Vec::new();
    for entry in fs::read_dir(folder_of(path))? {
        let there = entry?.path();
        let its = there.file_stem().unwrap_or_default().to_string_lossy();
        if !has_extension(&there, &EARLIER.is.extension)
            || its.starts_with('.')
            || !there.is_file()
            || !made_of(&there).is_some_and(|origin| source.is(&origin))
        {
            continue;
        }
        match number_of(&its) {
            Some(number) if named.as_ref().is_none_or(|(least, _)| number < *least) => {
                named = Some((number, there.clone()));
            }
            Some(_) => {}
            None => others.push(there.clone()),
        }
    }
    Ok(match named {
        Some((_, path)) => Some(path),
        None if others.len() == 1 => others.pop(),
        None => None,
    })
}

/// What `copy` was made of, when it is a copy.
fn made_of(copy: &Path) -> Option<Origin> {
    let mut file = File::open(copy).ok()?;
    let end = End::of(&mut file, &LIMITS).ok()?;
    let mut archive = end.open(file).ok()?;
    let entry = archive.by_name(ORIGIN).ok()?;
    let mut data = Vec::new();
    entry.take(MAX_ORIGIN).read_to_end(&mut data).ok()?;
    serde_json::from_slice(&data).ok()
}

/// Whether `file` begins as a ZIP with something in it does.
fn begins_as_zip(file: &mut File) -> io::Result<bool> {
    let mut head = Vec::new();
    file.take(4).read_to_end(&mut head)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(head == b"PK\x03\x04")
}

/// The end record of a ZIP: the last one in the file, whatever comes after it, as the ZIP reader
/// takes it.
struct End {
    files: u16,
    /// Where its list of files begins.
    list: u64,
}

impl End {
    /// Looked for before the list is read: a file that says it has more files than `limits` allow, or
    /// uses the 64-bit records Kition's files never have, is an error.
    fn of(file: &mut File, limits: &Limits) -> io::Result<Self> {
        const SIZE: usize = 22;
        /// As far back from the end of the file as the kits' ZIP reader looks (zip 9: 64 KB, and an end
        /// record with its signature as it holds one in memory).
        const TAIL: u64 = (1 << 16) + 32 + 4;
        let length = file.metadata()?.len();
        let tail = length.min(TAIL);
        file.seek(SeekFrom::Start(length - tail))?;
        let mut end = Vec::new();
        file.take(tail).read_to_end(&mut end)?;
        file.seek(SeekFrom::Start(0))?;
        if end.len() < SIZE {
            return Err(unreadable("it has no end"));
        }
        let short = |at: usize| u16::from_le_bytes([end[at], end[at + 1]]);
        let long = |at: usize| u32::from_le_bytes([end[at], end[at + 1], end[at + 2], end[at + 3]]);
        let start = (0..=end.len() - SIZE)
            .rev()
            .find(|&at| {
                end[at..].starts_with(b"PK\x05\x06")
                    && at + SIZE + usize::from(short(at + 20)) <= end.len()
            })
            .ok_or_else(|| unreadable("it has no end"))?;
        let (files, list) = (short(start + 10), long(start + 16));
        if files > limits.entries || list == u32::MAX {
            return Err(too_much(format!(
                "it holds more than {} files",
                limits.entries
            )));
        }
        let at = length - tail + start as u64;
        let list = at
            .checked_sub(u64::from(long(start + 12)))
            .ok_or_else(|| unreadable("its list of files is not there"))?;
        Ok(Self { files, list })
    }

    /// The ZIP `file` has this end, and no two readers read it differently: every name is there once,
    /// nothing else in the file passes for its end, and it begins where the file does (another one in
    /// front of it would be read from there).
    fn open(&self, file: File) -> io::Result<ZipArchive<BufReader<File>>> {
        let archive = ZipArchive::new(BufReader::new(file)).map_err(unreadable)?;
        if archive.offset() == 0
            && archive.central_directory_start() == self.list
            && archive.len() == usize::from(self.files)
        {
            return Ok(archive);
        }
        Err(unreadable("it can be read in more than one way"))
    }
}

/// A file that begins as a design does, and nobody can tell which of the two it is.
fn unreadable(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("this design cannot be read: {why}"),
    )
}

fn too_much(what: String) -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        format!("this design is too large to copy: {what}"),
    )
}

impl Limits {
    /// The limit of the editor that opens the copy, which `length` bytes of one keep to.
    fn check_copy(&self, length: u64) -> io::Result<()> {
        if length <= self.file {
            return Ok(());
        }
        Err(too_much(format!(
            "the file is larger than {} MB",
            self.file >> 20
        )))
    }

    fn check_entries(&self, count: usize) -> io::Result<()> {
        if count <= usize::from(self.entries) {
            return Ok(());
        }
        Err(too_much(format!(
            "it holds more than {} files",
            self.entries
        )))
    }

    /// `size` is what `name` has unpacked.
    fn check_entry(&self, name: &str, size: u64) -> io::Result<()> {
        if size <= self.entry {
            return Ok(());
        }
        Err(too_much(format!(
            "{name} in it is larger than {} MB",
            self.entry >> 20
        )))
    }

    fn check_total(&self, total: u64) -> io::Result<()> {
        if total <= self.total {
            return Ok(());
        }
        Err(too_much(format!(
            "unpacked, it is larger than {} MB",
            self.total >> 20
        )))
    }
}

/// An open file of the earlier Design.
struct Earlier {
    path: PathBuf,
    /// The file `archive` reads: whatever is at `path` by now, this is what is copied.
    file: File,
    metadata: fs::Metadata,
    archive: ZipArchive<BufReader<File>>,
    limits: Limits,
}

impl Earlier {
    /// `path` when the earlier Design wrote it. `None` for a design of today, and for a file that is
    /// none, which the Design of today refuses. One that is damaged, too large, or cannot be read from
    /// the disk is an error: nobody can tell then whose it is, and no editor may show it.
    fn open(path: &Path, limits: &Limits) -> io::Result<Option<Self>> {
        if !has_extension(path, &EARLIER.written.extension) {
            return Ok(None);
        }
        let mut file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || !begins_as_zip(&mut file)? {
            return Ok(None);
        }
        let end = End::of(&mut file, limits)?;
        let mut archive = end.open(file.try_clone()?)?;
        let mut mimetype = Vec::new();
        if let Some(index) = archive.index_for_name(MIMETYPE) {
            let entry = archive.by_index(index).map_err(unreadable)?;
            entry.take(256).read_to_end(&mut mimetype)?;
        }
        if mimetype != EARLIER.written.mimetype.as_bytes() {
            return Ok(None);
        }
        let content = archive.by_name(CONTENT).map_err(unreadable)?;
        let mut content = Bounded::new(content, limits.entry);
        let told = serde_json::from_reader::<_, Told>(BufReader::new(&mut content));
        content.check(CONTENT)?;
        drop(content);
        if !told.map_err(unreadable)?.is_earlier() {
            return Ok(None);
        }
        limits.check_copy(metadata.len())?;
        let mut total = 0_u64;
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(io::Error::other)?;
            limits.check_entry(entry.name(), entry.size())?;
            total = total.saturating_add(entry.size());
        }
        limits.check_total(total)?;
        Ok(Some(Self {
            path: path.to_owned(),
            file,
            metadata,
            archive,
            limits: *limits,
        }))
    }

    /// What the copy says it is made of, from the bytes it is made of.
    fn source(&mut self, root: Option<&Path>) -> io::Result<Origin> {
        let mut hasher = Sha256::new();
        // The archive reads the same open file, and goes to where it reads from each time.
        self.file.seek(SeekFrom::Start(0))?;
        io::copy(&mut self.file, &mut hasher)?;
        self.check_unchanged()?;
        Ok(Origin {
            sha256: hex::encode(hasher.finalize()),
            place: Place::of(&self.path, root)?,
        })
    }

    /// Fails when another program wrote the file since it was opened.
    fn check_unchanged(&self) -> io::Result<()> {
        let stamp = |metadata: &fs::Metadata| -> io::Result<(u64, SystemTime)> {
            Ok((metadata.len(), metadata.modified()?))
        };
        if stamp(&fs::metadata(&self.path)?)? == stamp(&self.metadata)? {
            return Ok(());
        }
        Err(io::Error::other(
            "the file changed while it was copied: open it again",
        ))
    }

    /// Writes the Mockup file with this one's content. Every part but the JSON ones is copied as it
    /// is packed. The copy has a part more, and its JSON may be longer: it keeps to the limits too.
    fn write_copy<W: Write + Seek>(
        &mut self,
        source: &Origin,
        libraries: &Libraries,
        writer: W,
    ) -> io::Result<()> {
        let limits = self.limits;
        let has_origin = self.archive.index_for_name(ORIGIN).is_some();
        limits.check_entries(self.archive.len() + usize::from(!has_origin))?;
        let origin = [&serde_json::to_vec(source)?[..], b"\n"].concat();
        let mut total = (EARLIER.is.mimetype.len() + origin.len()) as u64;
        let options = |method| SimpleFileOptions::default().compression_method(method);
        let mut writer = ZipWriter::new(writer);
        // `mimetype` comes first and is stored, so that a file's kind is read without unzipping it.
        let start = |writer: &mut ZipWriter<W>, name: &str, method| {
            writer
                .start_file(name, options(method))
                .map_err(io::Error::other)
        };
        start(&mut writer, MIMETYPE, CompressionMethod::Stored)?;
        writer.write_all(EARLIER.is.mimetype.as_bytes())?;
        for index in 0..self.archive.len() {
            let entry = self.archive.by_index_raw(index).map_err(io::Error::other)?;
            let (name, method) = (entry.name().to_owned(), entry.compression());
            if name == MIMETYPE || name == ORIGIN {
                continue;
            }
            if !name.ends_with(".json") {
                total = total.saturating_add(entry.size());
                writer.raw_copy_file(entry).map_err(io::Error::other)?;
                continue;
            }
            drop(entry);
            let entry = self.archive.by_index(index).map_err(io::Error::other)?;
            let mut entry = Bounded::new(entry, limits.entry);
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            entry.check(&name)?;
            let data = part_today(&data, libraries).unwrap_or(data);
            limits.check_entry(&name, data.len() as u64)?;
            total = total.saturating_add(data.len() as u64);
            start(&mut writer, &name, method)?;
            writer.write_all(&data)?;
        }
        limits.check_total(total)?;
        start(&mut writer, ORIGIN, CompressionMethod::Stored)?;
        writer.write_all(&origin)?;
        writer.finish().map_err(io::Error::other)?.flush()
    }
}

/// A reader that stops one byte past `limit`, whatever a file says its size is.
struct Bounded<R> {
    reader: io::Take<R>,
    limit: u64,
}

impl<R: Read> Bounded<R> {
    fn new(reader: R, limit: u64) -> Self {
        Self {
            reader: reader.take(limit + 1),
            limit,
        }
    }

    fn check(&self, name: &str) -> io::Result<()> {
        if self.reader.limit() > 0 {
            return Ok(());
        }
        Err(too_much(format!(
            "{name} in it is larger than {} MB",
            self.limit >> 20
        )))
    }
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reader.read(buffer)
    }
}

/// What tells the two editors' content apart, read without keeping the rest.
#[derive(Deserialize)]
struct Told {
    #[serde(default)]
    kit: String,
    #[serde(default)]
    objects: Kinds,
}

#[derive(Default)]
struct Kinds(BTreeSet<String>);

impl<'de> Deserialize<'de> for Kinds {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Object {
            #[serde(rename = "$type", default)]
            kind: String,
        }
        struct Objects;
        impl<'de> Visitor<'de> for Objects {
            type Value = Kinds;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("the objects of a document")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Kinds, A::Error> {
                let mut kinds = BTreeSet::new();
                while let Some((IgnoredAny, object)) = map.next_entry::<IgnoredAny, Object>()? {
                    // Only these two are asked for, so a file cannot fill the set.
                    if object.kind == EARLIER.with || object.kind == EARLIER.without {
                        kinds.insert(object.kind);
                    }
                }
                Ok(Kinds(kinds))
            }
        }
        deserializer.deserialize_map(Objects)
    }
}

impl Told {
    /// Everything on the earlier Design's pages is a `Node`, a type the Design of today does not have
    /// (its pages are `Page` and `Layer`).
    fn is_earlier(&self) -> bool {
        self.kit == EARLIER.written.kit
            && self.objects.0.contains(&EARLIER.with)
            && !self.objects.0.contains(&EARLIER.without)
    }
}

/// Where the libraries of a document are, each looked for once: every version of the document names
/// the same ones.
struct Libraries {
    folder: PathBuf,
    root: Option<PathBuf>,
    found: RefCell<BTreeMap<String, Option<String>>>,
}

impl Libraries {
    fn of(document: &Path, root: Option<&Path>) -> Self {
        Self {
            folder: folder_of(document).to_owned(),
            root: root.map(Path::to_owned),
            found: RefCell::default(),
        }
    }

    fn today(&self, path: &str) -> Option<String> {
        if let Some(found) = self.found.borrow().get(path) {
            return found.clone();
        }
        let found = self.find(path);
        self.found
            .borrow_mut()
            .insert(path.to_owned(), found.clone());
        found
    }

    /// The path of the copy of the library `path` names, written as `path` is: from the document's
    /// folder, or from the workspace after a `/`. `None` when it names no earlier design, or one with
    /// no copy yet; the library that is in the document already stays either way.
    fn find(&self, path: &str) -> Option<String> {
        let (folder, name) = match path.rfind('/') {
            Some(at) => path.split_at(at + 1),
            None => ("", path),
        };
        if !has_extension(Path::new(name), &EARLIER.written.extension) {
            return None;
        }
        let there = match folder.strip_prefix('/') {
            Some(within) => self.root.as_ref()?.join(within),
            None => self.folder.join(folder),
        };
        let there = fs::canonicalize(there).ok()?;
        if let Some(root) = &self.root
            && !there.starts_with(fs::canonicalize(root).ok()?)
        {
            return None;
        }
        let library = there.join(Path::new(name).file_name()?);
        let root = self.root.as_deref();
        let copy = if library.is_file() {
            let source = Earlier::open(&library, &LIMITS).ok()??.source(root).ok()?;
            copy_of(&library, &source).ok()??
        } else {
            // The person has only the copy left, which says that it was made of the library.
            let copy = library.with_extension(&EARLIER.is.extension);
            let origin = made_of(&copy)?;
            let place = Place::of(&library, root).ok()?;
            place.is(&origin.place).then_some(copy)?
        };
        Some(format!("{folder}{}", copy.file_name()?.to_str()?))
    }
}

/// The members of a JSON object, in their order, each value as it is written.
struct Members<'a>(Vec<(String, &'a RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for Members<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Vec<(String, &'de RawValue)>;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry()? {
                    members.push(member);
                }
                Ok(members)
            }
        }
        deserializer.deserialize_map(Read).map(Self)
    }
}

impl<'a> Members<'a> {
    fn of(json: &'a str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }

    fn text(&self, member: &str) -> Option<String> {
        let (_, value) = self.0.iter().find(|(key, _)| key == member)?;
        serde_json::from_str(value.get()).ok()
    }

    /// The object with what `change` answers for a member in its value's place; `None` when it
    /// answers nothing for any. The other values keep their bytes.
    fn changed(&self, change: impl Fn(&str, &str) -> Option<String>) -> Option<String> {
        let mut is_changed = false;
        let mut json = String::from("{");
        for (key, value) in &self.0 {
            if json.len() > 1 {
                json.push(',');
            }
            let new = change(key, value.get());
            is_changed |= new.is_some();
            json.push_str(&quoted(key));
            json.push(':');
            json.push_str(new.as_deref().unwrap_or(value.get()));
        }
        json.push('}');
        is_changed.then_some(json)
    }
}

fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// A JSON part of the file as Mockup has it: the editor's name of today where the part says one, the
/// root's in its objects, and the copies of its libraries. `None` when nothing in it changes.
fn part_today(data: &[u8], libraries: &Libraries) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(data).ok()?;
    let mut part = Members::of(text)?.changed(|key, value| {
        let is = |name: &str| serde_json::from_str::<String>(value).is_ok_and(|its| its == name);
        match key {
            "kit" if is(&EARLIER.written.kit) => Some(quoted(&EARLIER.is.kit)),
            "format" if is(&EARLIER.written.format) => Some(quoted(&EARLIER.is.format)),
            "objects" => objects_today(value, libraries),
            _ => None,
        }
    })?;
    if text.ends_with('\n') {
        part.push('\n');
    }
    Some(part.into_bytes())
}

/// The objects of a document: the root with the id and the type it has today, a comment on the root
/// with its new id, a library with the path of its copy. They are sorted by id, one on a line, as
/// every Kition document has them.
fn objects_today(objects: &str, libraries: &Libraries) -> Option<String> {
    let (was, is) = (&EARLIER.written.root, &EARLIER.is.root);
    let objects = Members::of(objects)?;
    let has_root = objects.0.iter().any(|(id, object)| {
        *id == was.id
            && Members::of(object.get())
                .is_some_and(|root| root.text("$type").is_some_and(|kind| kind == was.kind))
    });
    let mut is_changed = has_root;
    let mut lines: Vec<(&str, String)> = Vec::with_capacity(objects.0.len());
    for (id, object) in &objects.0 {
        let object = object.get();
        let is_root = has_root && *id == was.id;
        // Most objects are neither: they are not even read.
        let new = (is_root || object.contains("\"anchor\"") || object.contains(&EARLIER.library))
            .then(|| object_today(object, is_root, has_root, libraries))
            .flatten();
        is_changed |= new.is_some();
        let id = if is_root { &is.id } else { id };
        lines.push((id, new.unwrap_or_else(|| object.to_owned())));
    }
    if !is_changed {
        return None;
    }
    lines.sort_by_key(|(id, _)| *id);
    let mut json = String::from("{\n");
    for (index, (id, object)) in lines.iter().enumerate() {
        if index > 0 {
            json.push_str(",\n");
        }
        json.push_str(&quoted(id));
        json.push(':');
        json.push_str(object);
    }
    json.push_str("\n}");
    Some(json)
}

fn object_today(
    object: &str,
    is_root: bool,
    has_root: bool,
    libraries: &Libraries,
) -> Option<String> {
    let (was, is) = (&EARLIER.written.root, &EARLIER.is.root);
    let members = Members::of(object)?;
    let is_library = members
        .text("$type")
        .is_some_and(|kind| kind == EARLIER.library);
    members.changed(|key, value| match key {
        "$type" if is_root => Some(quoted(&is.kind)),
        "anchor" if has_root => Members::of(value)?.changed(|key, value| {
            if key != "ids" {
                return None;
            }
            let ids: Vec<String> = serde_json::from_str(value).ok()?;
            ids.contains(&was.id).then(|| {
                let ids: Vec<String> = ids
                    .iter()
                    .map(|id| quoted(if *id == was.id { &is.id } else { id }))
                    .collect();
                format!("[{}]", ids.join(","))
            })
        }),
        "path" if is_library => {
            let path: String = serde_json::from_str(value).ok()?;
            Some(quoted(&libraries.today(&path)?))
        }
        _ => None,
    })
}

#[cfg(test)]
#[path = "earlier_design_tests.rs"]
mod tests;
