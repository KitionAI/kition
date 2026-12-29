//! A `.kdesign` file of the earlier Design, the editor that is Kition Mockup now. The Design of
//! today writes `.kdesign` too, says the same in `mimetype` and `meta.json`, and would show such a
//! file as an empty page: only the content tells them apart. Kition makes the `.kmockup` file of it,
//! with the content as it was but for the name of its root and of the libraries that have a copy too.
//! `kits/earlier-files.json` names the two editors and their files.
//!
//! The person's file is only ever read: it stays where it is, byte for byte, and the copy takes a
//! name beside it that no file has. The copy names the file it was made of by the hash of its bytes
//! (`converted-from.json`, which Mockup keeps when it saves), so the same file opened again opens
//! the same copy, also after the person renamed it.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use kition_core::claimed::write_claimed;
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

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
    file: 2 << 30,
    entries: u16::MAX - 1,
    entry: 512 << 20,
    total: 2 << 30,
};

const CONTENT: &str = "content.json";
const MIMETYPE: &str = "mimetype";
/// The entry of a copy that says what it was made of: `{ "sha256": … }`, of the bytes of the file.
const ORIGIN: &str = "converted-from.json";
const MAX_ORIGIN: u64 = 4096;

/// The Mockup file of an earlier design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub path: PathBuf,
    /// Whether it was made now; one that was there is opened again.
    pub made: bool,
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
    copy_beside(path, root, &LIMITS)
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
    let source = earlier.hash()?;
    let mut bytes = Vec::new();
    earlier.write_copy(&source, root, Cursor::new(&mut bytes))?;
    earlier.check_unchanged()?;
    Ok(Some(bytes))
}

/// A kept state of the earlier design `path` (its content, as the document store has it) as Mockup
/// reads it; `None` when it is no such state.
pub fn mockup_state(path: &Path, root: Option<&Path>, state: &[u8]) -> Option<Vec<u8>> {
    earlier_content(state).then(|| part_today(state, &Libraries::of(path, root)))?
}

/// Why no agent and no editor may be given `path` as it is: it is a file of the earlier Design, and
/// only a person's opening makes the copy. `None` for any other file. Nothing is written.
pub fn refusal(path: &Path) -> Option<String> {
    let mut earlier = Earlier::open(path, &LIMITS).ok().flatten()?;
    let (was, is) = (&EARLIER.written.name, &EARLIER.is.name);
    let copy = earlier.hash().and_then(|source| copy_of(path, &source));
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

fn copy_beside(path: &Path, root: Option<&Path>, limits: &Limits) -> io::Result<Option<Copy>> {
    let Some(mut earlier) = Earlier::open(path, limits)? else {
        return Ok(None);
    };
    let _one = MAKING.lock().unwrap_or_else(PoisonError::into_inner);
    let source = earlier.hash()?;
    if let Some(path) = copy_of(path, &source)? {
        return Ok(Some(Copy { path, made: false }));
    }
    let mut temporary = tempfile::Builder::new()
        .prefix(".kition-")
        .suffix(".tmp")
        .tempfile_in(folder_of(path))?;
    earlier.write_copy(&source, root, BufWriter::new(temporary.as_file_mut()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Whoever may read the design may read its copy, and its owner may save it.
        let mode = (earlier.metadata.permissions().mode() & 0o777) | 0o600;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
    }
    temporary.as_file().sync_all()?;
    earlier.check_unchanged()?;
    let path = place_beside(temporary, path)?;
    Ok(Some(Copy { path, made: true }))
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
/// is taken. No file is ever replaced.
fn place_beside(file: NamedTempFile, path: &Path) -> io::Result<PathBuf> {
    let mut finished = file.into_temp_path();
    for number in 1..1000 {
        let target = path.with_file_name(numbered_name(path, number));
        let refused = match finished.persist_noclobber(&target) {
            Ok(()) => return Ok(target),
            Err(refused) => refused,
        };
        finished = refused.path;
        if refused.error.kind() == io::ErrorKind::AlreadyExists {
            continue;
        }
        // A disk without a rename that refuses, and without hard links (ExFAT).
        match write_claimed(&target, |file| {
            io::copy(&mut File::open(&finished)?, file).map(|_| ())
        }) {
            Ok(()) => return Ok(target),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("no free name beside the file"))
}

/// The copy made of `path`, whose bytes hash to `source`, in its folder. The one with its name comes
/// first, then a numbered one, then one the person renamed; a copy with the name of another design
/// there is that one's, also when the two hold the same.
fn copy_of(path: &Path, source: &str) -> io::Result<Option<PathBuf>> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut best: Option<(u8, usize, PathBuf)> = None;
    for entry in fs::read_dir(folder_of(path))? {
        let there = entry?.path();
        let its = there.file_stem().unwrap_or_default().to_string_lossy();
        if !has_extension(&there, &EARLIER.is.extension) || its.starts_with('.') || !there.is_file()
        {
            continue;
        }
        let rank = if its == stem {
            0
        } else if there.with_extension(&EARLIER.written.extension).exists() {
            continue;
        } else if its.starts_with(&*stem) {
            1
        } else {
            2
        };
        let is_better = best.as_ref().is_none_or(|(rank_of, length, path)| {
            (rank, its.len(), &there) < (*rank_of, *length, path)
        });
        if is_better && made_of(&there).as_deref() == Some(source) {
            best = Some((rank, its.len(), there.clone()));
        }
    }
    Ok(best.map(|(_, _, path)| path))
}

/// The hash of the file `copy` was made of, when it is a copy.
fn made_of(copy: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Origin {
        sha256: String,
    }
    let mut file = File::open(copy).ok()?;
    is_plain_zip(&mut file, &LIMITS).ok().filter(|is| *is)?;
    let mut archive = ZipArchive::new(BufReader::new(file)).ok()?;
    let entry = archive.by_name(ORIGIN).ok()?;
    let mut data = Vec::new();
    entry.take(MAX_ORIGIN).read_to_end(&mut data).ok()?;
    Some(serde_json::from_slice::<Origin>(&data).ok()?.sha256)
}

/// Whether `file` is a ZIP with the end Kition's files have, so that opening it asks for no more
/// memory than the file is worth. One over `limits` is an error, before its list is read.
fn is_plain_zip(file: &mut File, limits: &Limits) -> io::Result<bool> {
    const END: &[u8] = b"PK\x05\x06";
    const END_SIZE: usize = 22;
    let length = file.metadata()?.len();
    if length > limits.file {
        return Err(too_much(format!(
            "the file is larger than {} MB",
            limits.file >> 20
        )));
    }
    let tail = length.min(END_SIZE as u64 + u64::from(u16::MAX));
    file.seek(SeekFrom::Start(length - tail))?;
    let mut end = Vec::new();
    file.take(tail).read_to_end(&mut end)?;
    file.seek(SeekFrom::Start(0))?;
    let mut plain = false;
    for start in 0..end.len().saturating_sub(END_SIZE - 1) {
        let record = &end[start..];
        if !record.starts_with(END) {
            continue;
        }
        let number = |at: usize| u16::from_le_bytes([record[at], record[at + 1]]);
        let offset = u32::from_le_bytes([record[16], record[17], record[18], record[19]]);
        if number(10) > limits.entries || offset == u32::MAX {
            return Err(too_much(format!(
                "it holds more than {} files",
                limits.entries
            )));
        }
        plain |= record.len() == END_SIZE + usize::from(number(20));
    }
    Ok(plain)
}

fn too_much(what: String) -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        format!("this design is too large to copy: {what}"),
    )
}

/// An open file of the earlier Design.
struct Earlier {
    path: PathBuf,
    metadata: fs::Metadata,
    archive: ZipArchive<BufReader<File>>,
    limits: Limits,
}

impl Earlier {
    /// `path` when the earlier Design wrote it. What cannot be read as a Kition document (damaged,
    /// with a password) is no such file: its editor says what is wrong with it. One that is too large
    /// to look at, or cannot be read from the disk, is an error.
    fn open(path: &Path, limits: &Limits) -> io::Result<Option<Self>> {
        if !has_extension(path, &EARLIER.written.extension) {
            return Ok(None);
        }
        let mut file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || !is_plain_zip(&mut file, limits)? {
            return Ok(None);
        }
        let Ok(mut archive) = ZipArchive::new(BufReader::new(file)) else {
            return Ok(None);
        };
        let mut mimetype = Vec::new();
        match archive.by_name(MIMETYPE) {
            Ok(entry) => entry.take(256).read_to_end(&mut mimetype)?,
            Err(_) => return Ok(None),
        };
        if mimetype != EARLIER.written.mimetype.as_bytes() {
            return Ok(None);
        }
        let Ok(content) = archive.by_name(CONTENT) else {
            return Ok(None);
        };
        let mut content = Bounded::new(content, limits.entry);
        let earlier = is_earlier_content(BufReader::new(&mut content));
        content.check(CONTENT)?;
        drop(content);
        if !earlier {
            return Ok(None);
        }
        let mut total = 0_u64;
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).map_err(io::Error::other)?;
            if entry.size() > limits.entry {
                return Err(too_much(format!(
                    "{} in it is larger than {} MB",
                    entry.name(),
                    limits.entry >> 20
                )));
            }
            total = total.saturating_add(entry.size());
        }
        if total > limits.total {
            return Err(too_much(format!(
                "unpacked, it is larger than {} MB",
                limits.total >> 20
            )));
        }
        Ok(Some(Self {
            path: path.to_owned(),
            metadata,
            archive,
            limits: *limits,
        }))
    }

    /// The SHA-256 of the file's bytes.
    fn hash(&mut self) -> io::Result<String> {
        let mut hasher = Sha256::new();
        io::copy(&mut File::open(&self.path)?, &mut hasher)?;
        self.check_unchanged()?;
        Ok(hex::encode(hasher.finalize()))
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
    /// is packed.
    fn write_copy<W: Write + Seek>(
        &mut self,
        source: &str,
        root: Option<&Path>,
        writer: W,
    ) -> io::Result<()> {
        let libraries = Libraries::of(&self.path, root);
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
                writer.raw_copy_file(entry).map_err(io::Error::other)?;
                continue;
            }
            drop(entry);
            let entry = self.archive.by_index(index).map_err(io::Error::other)?;
            let mut entry = Bounded::new(entry, self.limits.entry);
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            entry.check(&name)?;
            start(&mut writer, &name, method)?;
            writer.write_all(part_today(&data, &libraries).as_ref().unwrap_or(&data))?;
        }
        start(&mut writer, ORIGIN, CompressionMethod::Stored)?;
        writer.write_all(format!("{{\"sha256\":\"{source}\"}}\n").as_bytes())?;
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

fn is_earlier_content(content: impl Read) -> bool {
    serde_json::from_reader::<_, Told>(content).is_ok_and(|told| told.is_earlier())
}

fn earlier_content(content: &[u8]) -> bool {
    serde_json::from_slice::<Told>(content).is_ok_and(|told| told.is_earlier())
}

/// Where the libraries of a document are.
struct Libraries {
    folder: PathBuf,
    root: Option<PathBuf>,
}

impl Libraries {
    fn of(document: &Path, root: Option<&Path>) -> Self {
        Self {
            folder: folder_of(document).to_owned(),
            root: root.map(Path::to_owned),
        }
    }

    /// The path of the copy of the library `path` names, written as `path` is: from the document's
    /// folder, or from the workspace after a `/`. `None` when it names no earlier design, or one with
    /// no copy yet; the library that is in the document already stays either way.
    fn today(&self, path: &str) -> Option<String> {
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
        let copy = if library.is_file() {
            let mut earlier = Earlier::open(&library, &LIMITS).ok()??;
            copy_of(&library, &earlier.hash().ok()?).ok()??
        } else {
            // The person has only the copy left.
            let copy = library.with_extension(&EARLIER.is.extension);
            made_of(&copy)?;
            copy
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
