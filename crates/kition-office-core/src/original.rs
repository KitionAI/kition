// Copied from kition-sdk crates/kition-office-core/src/original.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Writing an Office file (`.docx`, `.pptx`, `.xlsx`) so that what nobody changed is as the file
//! had it.
//!
//! A kit reads a file into its model and writes the whole package again from the model. What the
//! model does not hold, or writes another way, is then different after a save, also where nobody
//! changed anything. With the file itself at hand ([`Source`]) a kit does better:
//!
//! - nothing was written into the document ([`Writes::none`]): the file's own bytes;
//! - only its properties were ([`Writes::only_properties`]): the file with those alone changed
//!   ([`with_properties`]);
//! - else the kit writes the package twice, from the model as the file was read (`base`) and from
//!   the model as it is (`now`), and [`restore`] takes from the file each part that is the same in
//!   both.
//!
//! [`save`] is the three together, for a kit whose model says all that was written. One that reads
//! less than it is told (a value written over a formula the reader left out) asks [`Writes`] first.
//!
//! [`restore`] knows no format: it compares parts, their relationships and their content types. It
//! asks one thing of the writer: **a part of `now` that has a name of the file's is that part of
//! the file**. A slide keeps the name of its part when a slide before it goes, and a new part takes
//! a name the file does not use. A part that was taken out and that the kit calls otherwise than the
//! file does is one the kit alone knows of: it names the file's part in [`Rules::own`], or what
//! still leads there brings it back. What a part says by numbers alone (a cell's style, a list's
//! number) must mean the same in the file and in `now` too. And where the file has a second form of
//! something beside the one the kit writes (the drawing kept with a diagram), the kit asks for its
//! own part once it changed the first ([`Rules::own`]).
//!
//! A part that did change keeps what nobody changed in it, where the kit says what its elements are
//! ([`Rules::grammar`]): [`crate::merge`] takes from the kit's writing only what differs between
//! `base` and `now`.
//!
//! What a part leads to without saying so (the comments on a slide, the people of a workbook) may
//! come and go beside it: the part stays the file's, with those relationships added or taken out.
//!
//! Whenever something does not fit, the kit's own writing stands: a file is never made worse than
//! the kit alone makes it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Cursor, Write as _};
use std::ops::Range;
use std::sync::Arc;

use crate::merge::{Grammar, Leads, Tag, elements_in, merge, said_ids};
use crate::xml::{self, Element, Node};

const CONTENT_TYPES: &str = "[Content_Types].xml";
const RELATIONSHIPS: &str = "application/vnd.openxmlformats-package.relationships+xml";
/// The relationships of a part that has none.
const NO_RELATIONSHIPS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"/>";
/// The parts with a document's properties, by the last word of the type of the package's
/// relationship to them. Whatever they are called in the file, there is one of each.
const PROPERTIES: [&str; 3] = ["core-properties", "extended-properties", "custom-properties"];

/// What has been written into an open document since its file was read or written. A kit marks it
/// where its engine writes, not where commands run: a drag and another person's changes run none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Writes {
    /// The document's properties (title, author, custom properties).
    pub properties: bool,
    /// Anything else in it, also a value like the one that was there.
    pub content: bool,
    /// Values were calculated again.
    pub calculated: bool,
    /// Its password was set, changed or taken away.
    pub password: bool,
}

impl Writes {
    /// Nothing was: the file's bytes are the document.
    pub fn none(&self) -> bool {
        *self == Writes::default()
    }
    /// The properties were, and nothing else.
    pub fn only_properties(&self) -> bool {
        *self == Writes { properties: true, ..Writes::default() }
    }
    /// These and `other`.
    pub fn and(self, other: Writes) -> Writes {
        Writes {
            properties: self.properties || other.properties,
            content: self.content || other.content,
            calculated: self.calculated || other.calculated,
            password: self.password || other.password,
        }
    }
}

/// What a kit keeps beside an open document to save it by this module: the file it was read from
/// or last written to, and what was written into the document since. It is in memory only, no part
/// of the document. `K` is what the kit knows of the file (the names of its parts).
#[derive(Clone, Debug)]
pub struct Source<K = ()> {
    file: Option<File<K>>,
    since: Writes,
    /// What the last save gave the host, and what was written into the document after it.
    given: Option<(File<K>, Writes)>,
}

/// A file as a [`Source`] holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File<K = ()> {
    /// Its extension in lower case (`docx`).
    pub format: String,
    pub bytes: Bytes,
    pub known: K,
}

impl<K> File<K> {
    fn new(format: &str, bytes: impl Into<Bytes>, known: K) -> Self {
        File { format: format.trim_start_matches('.').to_ascii_lowercase(), bytes: bytes.into(), known }
    }
}

/// For a document without a file: a new one, or one read from another kind of package.
impl<K> Default for Source<K> {
    fn default() -> Self {
        Source { file: None, since: Writes::default(), given: None }
    }
}

impl<K> Source<K> {
    /// For a document read from this file just now.
    pub fn read(format: &str, bytes: impl Into<Bytes>, known: K) -> Self {
        Source { file: Some(File::new(format, bytes, known)), ..Source::default() }
    }
    pub fn file(&self) -> Option<&File<K>> {
        self.file.as_ref()
    }
    /// What was written into the document since it was read from the file, or written to it.
    pub fn since(&self) -> Writes {
        self.since
    }
    /// Something was written into the document.
    pub fn wrote(&mut self, what: Writes) {
        self.since = self.since.and(what);
        if let Some((_, after)) = &mut self.given {
            *after = after.and(what);
        }
    }
    /// A save gave the host these bytes. They are the file once the host says so
    /// ([`Self::saved`]): a copy may go elsewhere, and a write may fail.
    pub fn give(&mut self, format: &str, bytes: impl Into<Bytes>, known: K) {
        self.given = Some((File::new(format, bytes, known), Writes::default()));
    }
    /// The bytes of the last save reached the file.
    pub fn saved(&mut self) {
        if let Some((file, after)) = self.given.take() {
            self.file = Some(file);
            self.since = after;
        }
    }
    /// What the file held must not come back (a command took personal information out): the next
    /// save is the kit's alone.
    pub fn forget(&mut self) {
        *self = Source::default();
    }
}

/// How much of a package is unpacked.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Bytes of all parts together.
    pub total: u64,
    /// How many entries the archive has.
    pub parts: usize,
}

/// A part's bytes, shared and not copied: a film is in the kit's document, in what it writes before
/// and in what it writes now.
pub type Bytes = Arc<Vec<u8>>;

/// The parts of a package, in the order they stand, found by name without regard to case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parts {
    list: Vec<(String, Bytes)>,
    at: HashMap<String, usize>,
}

/// Why a package could not be unpacked or packed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartsError(pub String);

impl std::fmt::Display for PartsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PartsError {}

/// The form a part's name is looked up in.
fn key(name: &str) -> String {
    name.trim_start_matches('/').to_ascii_lowercase()
}

impl Parts {
    /// The parts of the package `bytes` are. An archive with two parts of one name, or more than
    /// `limits` allow, is refused: which of the two a reader takes is not said anywhere.
    pub fn unpack(bytes: &[u8], limits: Limits) -> Result<Parts, PartsError> {
        Parts::unpack_like(bytes, limits, &Parts::default())
    }

    /// The same, where a part like the one of its name in `known` is that one, shared: a film is
    /// not held a second time.
    pub fn unpack_like(bytes: &[u8], limits: Limits, known: &Parts) -> Result<Parts, PartsError> {
        let error = |e: &dyn std::fmt::Display| PartsError(e.to_string());
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| error(&e))?;
        if archive.len() > limits.parts {
            return Err(PartsError(format!("more than {} parts", limits.parts)));
        }
        // The archive keeps one entry of a name; two that differ in case are found below.
        if archive.has_duplicate_names() {
            return Err(PartsError("two parts have one name".to_owned()));
        }
        let mut out = Parts::default();
        let mut left = limits.total;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).map_err(|e| error(&e))?;
            if file.is_dir() {
                continue;
            }
            let name = file.name().map_err(|e| error(&e))?.trim_start_matches('/').to_owned();
            let data = read_like(&mut file, known.get(&name), left).map_err(|e| error(&e))?;
            let Some(data) = data else { return Err(PartsError(format!("more than {} bytes unpacked", limits.total))) };
            left = left.saturating_sub(data.len() as u64);
            if out.get(&name).is_some() {
                return Err(PartsError(format!("two parts are called {name}")));
            }
            out.put(&name, data);
        }
        Ok(out)
    }

    /// The part of this name.
    pub fn get(&self, name: &str) -> Option<&Bytes> {
        self.at.get(&key(name)).and_then(|i| self.list.get(*i)).map(|(_, bytes)| bytes)
    }

    /// This name as the package spells it.
    pub fn spelled(&self, name: &str) -> Option<&str> {
        self.at.get(&key(name)).and_then(|i| self.list.get(*i)).map(|(name, _)| name.as_str())
    }

    /// Puts a part in, in the place of one of that name.
    pub fn put(&mut self, name: &str, bytes: impl Into<Bytes>) {
        let name = name.trim_start_matches('/');
        match self.at.get(&key(name)).and_then(|i| self.list.get_mut(*i)) {
            Some(slot) => *slot = (name.to_owned(), bytes.into()),
            None => {
                self.at.insert(key(name), self.list.len());
                self.list.push((name.to_owned(), bytes.into()));
            }
        }
    }

    /// Takes a part out.
    pub fn take(&mut self, name: &str) -> Option<Bytes> {
        let at = self.at.remove(&key(name))?;
        for other in self.at.values_mut().filter(|other| **other > at) {
            *other -= 1;
        }
        (at < self.list.len()).then(|| self.list.remove(at).1)
    }

    /// Whether these are the same parts, in whatever order: the file with these is the file with
    /// `other` then, and need not be packed again.
    pub fn alike(&self, other: &Parts) -> bool {
        self.list.len() == other.list.len()
            && self.list.iter().all(|(name, bytes)| other.spelled(name) == Some(name) && other.get(name) == Some(bytes))
    }

    /// The parts' names, in their order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.list.iter().map(|(name, _)| name.as_str())
    }

    /// Whether a part may be called `name`: no other is, or stands in a folder of that name.
    fn free(&self, name: &str) -> bool {
        let (name, folder) = (key(name), format!("{}/", key(name)));
        self.names().map(key).all(|own| own != name && !own.starts_with(&folder))
    }

    /// These parts under other names: `names` gives the new ones by the old. What leads to a part
    /// follows it, and so does what the package says it is. `None` where two parts would have one
    /// name, or what leads to them cannot be read.
    ///
    /// A kit that calls the parts it writes its own way gives them the names they have in the file
    /// before it asks for what nobody changed ([`restore`]).
    #[must_use]
    pub fn renamed(&self, names: &BTreeMap<String, String>) -> Option<Parts> {
        let names: BTreeMap<String, &str> = names.iter().map(|(was, is)| (key(was), is.trim_start_matches('/'))).collect();
        let called = |name: &str| names.get(&key(name)).map_or_else(|| self.spelled(name).unwrap_or(name).to_owned(), |is| (*is).to_owned());
        let mut out = Parts::default();
        for (name, bytes) in &self.list {
            let (name, bytes) = if key(name) == key(CONTENT_TYPES) {
                (name.clone(), self.types_renamed(&names, bytes)?)
            } else if let Some(owner) = owner_of(&key(name)) {
                let is = called(&owner);
                (if key(&is) == owner { name.clone() } else { relationships_of(&is) }, self.leads_renamed(&names, &owner, &is, bytes)?)
            } else {
                (called(name), bytes.clone())
            };
            if out.get(&name).is_some() {
                return None;
            }
            out.put(&name, bytes);
        }
        Some(out)
    }

    /// `bytes`, the relationships of the part `owner`, for that part under the name `is` and those it
    /// leads to under their new `names`.
    fn leads_renamed(&self, names: &BTreeMap<String, &str>, owner: &str, is: &str, bytes: &Bytes) -> Option<Bytes> {
        let dir = |name: &str| name.rsplit_once('/').map_or(String::new(), |(dir, _)| dir.to_owned());
        let (from, to) = (dir(owner), dir(is));
        let moved = key(&from) != key(&to);
        let mut document = parse(bytes)?;
        let mut changed = false;
        for node in &mut document.root.children {
            let Node::Element(element) = node else { continue };
            let Some(one) = relationship(self, &from, element).filter(Relationship::internal).filter(|one| !one.target.is_empty()) else { continue };
            let new = names.get(&one.target);
            if new.is_none() && !moved {
                continue;
            }
            let name = new.map_or_else(|| self.spelled(&one.target).unwrap_or(&one.target).to_owned(), |new| (*new).to_owned());
            element.set_attr("Target", &one.led_to(&relative(&to, &name)));
            changed = true;
        }
        Some(if changed { rewritten(&document, bytes).into() } else { bytes.clone() })
    }

    /// `bytes`, the table of content types, for the parts under their new `names`.
    fn types_renamed(&self, names: &BTreeMap<String, &str>, bytes: &Bytes) -> Option<Bytes> {
        let types = Types::read(self)?;
        let mut document = parse(bytes)?;
        let mut changed = false;
        for node in &mut document.root.children {
            let Node::Element(element) = node else { continue };
            if let Some(new) = element.attr("PartName").and_then(|name| names.get(&key(name))) {
                element.set_attr("PartName", &format!("/{new}"));
                changed = true;
            }
        }
        // One whose extension said what it is, and that has another now.
        for (was, is) in names.iter().filter(|(was, is)| extension(was) != extension(is) && !types.names.contains_key(*was)) {
            if let Some(content_type) = self.get(was).and_then(|_| types.of(was)) {
                declare_type(&mut document, is, content_type);
                changed = true;
            }
        }
        Some(if changed { rewritten(&document, bytes).into() } else { bytes.clone() })
    }

    /// Says that the part `name` is of this content type: a document becomes a template by that alone.
    /// `false` where there is no such part, or the table of content types cannot be read.
    pub fn set_type(&mut self, name: &str, content_type: &str) -> bool {
        let table = self.get(CONTENT_TYPES).cloned();
        let (Some(bytes), Some(name)) = (table, self.spelled(name).map(str::to_owned)) else { return false };
        let Some(mut document) = parse(&bytes) else { return false };
        declare_type(&mut document, &name, content_type);
        self.put(CONTENT_TYPES, rewritten(&document, &bytes));
        true
    }

    /// The package as a file.
    pub fn pack(&self) -> Result<Vec<u8>, PartsError> {
        let error = |e: &dyn std::fmt::Display| PartsError(e.to_string());
        // The whole file at once: a buffer that grows by doubling takes three times a large file.
        let room = self.list.iter().map(|(name, bytes)| bytes.len() + 2 * name.len() + 256).sum::<usize>() + 4096;
        let mut file = Vec::new();
        file.try_reserve_exact(room).map_err(|_| PartsError(format!("not enough memory for a file of {} MB", room >> 20)))?;
        let mut archive = zip::ZipWriter::new(Cursor::new(file));
        for (name, bytes) in &self.list {
            let method = if PACKED.contains(&extension(name).as_str()) { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
            let large = bytes.len() as u64 >= u64::from(u32::MAX / 2);
            let options = zip::write::SimpleFileOptions::default().compression_method(method).large_file(large);
            archive.start_file(name.as_str(), options).map_err(|e| error(&e))?;
            archive.write_all(bytes).map_err(|e| error(&e))?;
        }
        archive.finish().map(Cursor::into_inner).map_err(|e| error(&e))
    }
}

/// The extensions of what is compressed already and gains nothing from being compressed again.
const PACKED: [&str; 20] = [
    "png", "jpg", "jpeg", "gif", "webp", "mp4", "m4v", "mov", "wmv", "avi", "webm", "mp3", "m4a", "wma", "ogg", "flac", "docx", "xlsx", "pptx", "zip",
];

/// All of `from`: `known` itself where it is the same. `None` where it is more than `limit` bytes.
fn read_like(from: &mut impl std::io::Read, known: Option<&Bytes>, limit: u64) -> std::io::Result<Option<Bytes>> {
    let like = known.map_or(&[][..], |known| known.as_slice());
    let mut chunk = vec![0; 1 << 16];
    // How much of `like` was read, and once it differs, all that was.
    let mut same = 0;
    let mut own: Option<Vec<u8>> = None;
    loop {
        let read = from.read(&mut chunk)?;
        let Some(new) = chunk.get(..read).filter(|new| !new.is_empty()) else { break };
        match &mut own {
            None if like.get(same..same + read) == Some(new) => same += read,
            None => own = Some([&like[..same], new].concat()),
            Some(own) => own.extend_from_slice(new),
        }
        if own.as_ref().map_or(same, Vec::len) as u64 > limit {
            return Ok(None);
        }
    }
    Ok(Some(match (own, known) {
        (Some(own), _) => own.into(),
        (None, Some(known)) if same == known.len() => known.clone(),
        (None, _) => like[..same].to_vec().into(),
    }))
}

/// What a kit says of its package beside the parts themselves.
#[derive(Clone, Copy, Debug)]
pub struct Rules<'a> {
    /// The last words of the relationship types whose parts are never taken from the file, because
    /// they are wrong once anything changed (`calcChain`, `thumbnail`). Digital signatures never are.
    /// A part that says the relationship's id somewhere is the kit's own then.
    pub never: &'a [&'a str],
    /// The parts, by name in lower case, that must be the kit's own: the reader mended them, left
    /// out something that was written over since, or they lead to a second form of what changed. Also
    /// the file's name of a part that was taken out, where the kit calls it otherwise. With any of
    /// these [`save`] never gives the file as it is.
    pub own: &'a BTreeSet<String>,
    /// What the elements of a part are, by its content type in the file, for a part of which only
    /// what changed is the kit's. A part without one is the kit's own once anything in it changed.
    pub grammar: fn(&str) -> Option<&'static Grammar>,
}

/// Why a part is not the file's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The file has no such part.
    New,
    /// The kit writes it another way than for the document as it was read.
    Changed,
    /// What it refers to changed: a link's address, a picture. The file's part may have the
    /// picture in another form too, which the kit does not know.
    Relationships,
    /// It is of another type than in the file (a document saved as a template).
    ContentType,
    /// The file's part, or its relationships, are not well-formed.
    Unreadable,
    /// The kit names the parts it refers to otherwise than the file does, and one of them changed.
    Names,
    /// The file's part refers to a part that is not there.
    Dangling,
    /// The file's part leads to one that was taken out of the document since (a jump to a slide).
    Gone,
    /// The file is of the strict form of the standard and the kit writes the other: one package is
    /// of one form.
    Strict,
    /// The kit asked for its own ([`Rules::own`]).
    Own,
}

/// A package with the parts nobody changed as the file had them.
#[derive(Clone, Debug)]
pub struct Restored {
    pub parts: Parts,
    /// The parts that are the file's, by their names in the file.
    pub kept: BTreeSet<String>,
    /// The file's parts with only what changed in them written by the kit.
    pub merged: BTreeSet<String>,
    /// The others, and why.
    pub own: BTreeMap<String, Why>,
}

impl Restored {
    fn whole(now: &Parts, why: Why) -> Restored {
        let own = now.names().filter(|name| !of_package(name)).map(|name| (name.to_owned(), why)).collect();
        Restored { parts: now.clone(), kept: BTreeSet::new(), merged: BTreeSet::new(), own }
    }

    /// Takes out the parts nothing leads to any more: the kit's own of what the file has its way.
    fn sweep(&mut self) {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut queue = vec![String::new()];
        while let Some(part) = queue.pop() {
            if seen.contains(&part) {
                continue;
            }
            let further = relationships(&self.parts, &part).unwrap_or_default();
            queue.extend(further.into_iter().filter(Relationship::internal).map(|one| one.target));
            seen.insert(part);
        }
        let left: Vec<String> = self.parts.names().filter(|name| !of_package(name) && !seen.contains(&key(name))).map(str::to_owned).collect();
        for name in left {
            self.parts.take(&name);
            self.parts.take(&relationships_of(&name));
            self.kept.remove(&name);
            self.merged.remove(&name);
            self.own.remove(&name);
        }
    }

    /// Gives each part with a diagram data that names the drawing kept with it by the id this has
    /// there. The data says that id without being asked for it, and the kit may write the part around
    /// the diagram with other ids than the file has: a slide that is a copy of another. Data that
    /// another part leads to stays as it is, and this one gets a copy.
    fn diagrams(&mut self, now: &Parts, is: &Types, types: &mut BTreeMap<String, String>) {
        let data = |one: &&Relationship| one.internal() && one.kind == "diagramData";
        let mut around: Vec<(String, Vec<Relationship>)> = Vec::new();
        // How many parts lead to the data.
        let mut led: BTreeMap<String, usize> = BTreeMap::new();
        for name in self.parts.names().filter(|name| !of_package(name)) {
            let all = relationships(&self.parts, name).unwrap_or_default();
            let targets: BTreeSet<&str> = all.iter().filter(data).map(|one| one.target.as_str()).collect();
            if targets.is_empty() {
                continue;
            }
            for target in targets {
                *led.entry(target.to_owned()).or_default() += 1;
            }
            around.push((name.to_owned(), all));
        }
        for (name, all) in &around {
            let ours = relationships(now, name).unwrap_or_default();
            let mut copies: BTreeMap<String, String> = BTreeMap::new();
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            for one in all.iter().filter(data).filter(|one| seen.insert(&one.target)) {
                // The drawing the kit has with this data, and what it is called here.
                let own = text(now, &one.target).and_then(|text| text.get(drawing_said(text)?));
                let drawing = |all: &[Relationship], fits: &dyn Fn(&Relationship) -> bool| {
                    all.iter().find(|other| other.kind == "diagramDrawing" && fits(other)).cloned()
                };
                let Some(own) = own.and_then(|id| drawing(&ours, &|other| other.id == id)) else { continue };
                let Some(there) = drawing(all, &|other| other.like(&own)).filter(|there| is_name(&there.id)) else { continue };
                let Some(bytes) = text(&self.parts, &one.target).and_then(|text| {
                    let place = drawing_said(text).filter(|place| text.get(place.clone()) != Some(there.id.as_str()))?;
                    Some([text.get(..place.start)?, &there.id, text.get(place.end..)?].concat().into_bytes())
                }) else {
                    continue;
                };
                let data = self.parts.spelled(&one.target).unwrap_or(&one.target).to_owned();
                let others = led.get_mut(&one.target).filter(|led| **led > 1);
                let Some(others) = others else {
                    self.parts.put(&data, bytes);
                    if self.kept.remove(&data) {
                        self.own.insert(data, Why::Relationships);
                    }
                    continue;
                };
                let Some(content_type) = types.get(&one.target).map(String::as_str).or_else(|| is.of(&one.target)).map(str::to_owned) else {
                    continue;
                };
                *others -= 1;
                let copy = free_name(&data, |name| self.parts.free(name) && self.parts.free(&relationships_of(name)));
                if let Some(further) = self.parts.get(&relationships_of(&data)).cloned() {
                    self.parts.put(&relationships_of(&copy), further);
                }
                self.parts.put(&copy, bytes);
                types.insert(key(&copy), content_type);
                self.own.insert(copy.clone(), Why::New);
                copies.insert(one.target.clone(), copy);
            }
            if copies.is_empty() {
                continue;
            }
            let of = relationships_of(name);
            let names = copies.iter().map(|(was, is)| (was.clone(), is.as_str())).collect();
            if let Some(led) = self.parts.get(&of).and_then(|bytes| self.parts.leads_renamed(&names, name, name, bytes)) {
                self.parts.put(&of, led);
            }
        }
    }

    /// Puts parts of the file in, and what type each is into `types`.
    fn take(&mut self, taken: Vec<Taken>, types: &mut BTreeMap<String, String>) {
        for part in taken {
            // The relationships the kit wrote for it go also where the file has none.
            self.parts.take(&relationships_of(&part.name));
            if let Some(relationships) = part.relationships {
                self.parts.put(&relationships_of(&part.name), relationships);
            }
            self.parts.put(&part.name, part.bytes);
            types.insert(key(&part.name), part.content_type);
            self.kept.insert(part.name);
        }
    }
}

/// What [`save`] writes.
#[derive(Clone, Debug)]
pub enum Saved {
    /// The file as it is.
    Same,
    /// A package of these parts.
    Parts(Parts),
}

/// What a save of a document read from `file` writes in the format `format`, where the kit writes
/// `base` for the document as it was read and `now` for the document as it is: the file itself
/// where they are the same, the file with other properties where only those differ, else what
/// [`restore`] makes. `limits` are those the file was read with.
pub fn save<K>(file: &File<K>, format: &str, base: &Parts, now: &Parts, limits: Limits, rules: &Rules<'_>) -> Saved {
    // A part that must be the kit's own is not to be had from the file.
    let own = file.format == format.trim_start_matches('.').to_ascii_lowercase() && rules.own.is_empty();
    if own && base.alike(now) {
        return Saved::Same;
    }
    // One that cannot be unpacked by these rules has nothing to give.
    let Ok(original) = Parts::unpack_like(&file.bytes, limits, now) else { return Saved::Parts(now.clone()) };
    Saved::Parts(over(&original, base, now, rules))
}

/// What [`save`] writes where not all is as it was, for a kit that has the file unpacked.
pub fn over(original: &Parts, base: &Parts, now: &Parts, rules: &Rules<'_>) -> Parts {
    let patched = (rules.own.is_empty() && only_properties(base, now)).then(|| with_properties(original, base, now)).flatten();
    patched.unwrap_or_else(|| restore(original, base, now, rules).parts)
}

/// Whether `base` and `now` differ in nothing but the document's properties.
fn only_properties(base: &Parts, now: &Parts) -> bool {
    let (Some(before), Some(after)) = (relationships(base, ""), relationships(now, "")) else { return false };
    let (Some(was), Some(is)) = (Types::read(base), Types::read(now)) else { return false };
    // Where the package leads beside the properties.
    let others = |all: &[Relationship]| {
        let others = all.iter().filter(|one| !one.properties());
        others.map(|one| (one.full.clone(), one.target.clone(), one.place.clone(), one.external)).collect::<BTreeSet<_>>()
    };
    if others(&before) != others(&after) {
        return false;
    }
    let properties: BTreeSet<&str> = before.iter().chain(&after).filter(|one| one.properties()).map(|one| one.target.as_str()).collect();
    base.names().chain(now.names()).all(|name| {
        let name = key(name);
        // The package's relationships and the table of types name the properties too.
        name == key(CONTENT_TYPES)
            || name == relationships_of("")
            || properties.contains(name.as_str())
            || (base.get(&name) == now.get(&name) && was.of(&name) == is.of(&name))
    })
}

/// `now` with each part from `original` that is the same in `base` and `now`: the bytes and the
/// relationships of the file, and the parts only those relationships name. See the module's page
/// for what it asks of the writer.
pub fn restore(original: &Parts, base: &Parts, now: &Parts, rules: &Rules<'_>) -> Restored {
    let (Some(was), Some(is)) = (Types::read(original), Types::read(now)) else {
        return Restored::whole(now, Why::Unreadable);
    };
    let (Some(theirs), Some(before), Some(after), Some(mut links)) =
        (relationships(original, ""), relationships(base, ""), relationships(now, ""), Links::read(original))
    else {
        return Restored::whole(now, Why::Unreadable);
    };
    if twice(&theirs) {
        return Restored::whole(now, Why::Unreadable);
    }
    if strict(&theirs) != strict(&after) {
        return Restored::whole(now, Why::Strict);
    }
    let settled = theirs.iter().filter(|one| one.properties()).map(|one| one.target.as_str()).collect();
    let never = &never(original, rules) | &never(now, rules);
    let known = Types::read(base);
    let package = Package { original, base, now, was: &was, known: known.as_ref(), is: &is, rules, properties: settled, never };
    let mut out = Restored { parts: now.clone(), kept: BTreeSet::new(), merged: BTreeSet::new(), own: BTreeMap::new() };
    // The types of the parts taken from the file.
    let mut types: BTreeMap<String, String> = BTreeMap::new();
    let properties: BTreeSet<&str> = after.iter().filter(|one| one.properties()).map(|one| one.target.as_str()).collect();
    for name in now.names().filter(|name| !of_package(name) && !properties.contains(key(name).as_str())) {
        match package.part(name) {
            Ok(taken) => out.take(taken, &mut types),
            Err(why) => match package.merged(name, why) {
                Some(taken) => {
                    let own = taken.first().map(|part| part.name.clone()).unwrap_or_default();
                    out.take(taken, &mut types);
                    out.kept.remove(&own);
                    out.merged.insert(own);
                }
                None => {
                    out.own.insert(name.to_owned(), why);
                }
            },
        }
    }
    // The properties, one by one.
    let mut settled: BTreeSet<&str> = BTreeSet::new();
    for kind in PROPERTIES {
        let (there, own) = (first(&theirs, kind), first(&after, kind));
        let mut found = property_part(original, there, base.get(target(first(&before, kind))), now.get(target(own)));
        if [there, own].iter().any(|one| rules.own.contains(target(*one))) {
            found = Property::Own(Why::Own);
        }
        if matches!(found, Property::Patched(_)) && !of_one_type(&was, there, &is, own) {
            found = Property::Own(Why::ContentType);
        }
        if let Some(own) = own {
            out.parts.take(&own.target);
        }
        settled.extend(there.map(|there| there.id.as_str()));
        // The file's part, with other values or as it is.
        let taken = there.map(|there| package.taken(&there.target, &[], &[]));
        let why = match (found, taken) {
            (Property::Absent, _) => continue,
            (Property::Same, Some(Ok(taken))) => {
                out.take(vec![taken], &mut types);
                continue;
            }
            (Property::Patched(bytes), Some(Ok(taken))) => {
                out.parts.put(&taken.name, bytes);
                types.insert(key(&taken.name), taken.content_type);
                out.own.insert(taken.name, Why::Changed);
                continue;
            }
            (Property::Own(why), _) | (_, Some(Err(why))) => why,
            (_, None) => Why::New,
        };
        if let Some(there) = there {
            links.drop(&there.id);
        }
        if let Some((own, bytes)) = own.and_then(|own| Some((own, now.get(&own.target)?))) {
            let name = now.spelled(&own.target).unwrap_or(&own.target);
            out.parts.put(name, bytes.clone());
            out.own.insert(name.to_owned(), why);
            links.add(own, now);
        }
    }
    // What the package itself leads to.
    for there in theirs.iter().filter(|there| !settled.contains(there.id.as_str())) {
        match package.beside(there, &before, &after) {
            Ok(taken) => out.take(taken, &mut types),
            Err(_) => links.drop(&there.id),
        }
    }
    let missing: Vec<&Relationship> = after.iter().filter(|own| !own.properties() && !links.lead_to(own, original)).collect();
    for own in missing {
        links.add(own, now);
    }
    out.parts.put(&relationships_of(""), links.bytes(original));
    out.sweep();
    out.diagrams(now, &is, &mut types);
    let Some(table) = content_types(original, now, &was, &is, &types, &out.parts) else {
        return Restored::whole(now, Why::ContentType);
    };
    out.parts.put(CONTENT_TYPES, table);
    if sound(&out.parts) {
        out
    } else if out.merged.is_empty() {
        Restored::whole(now, Why::Dangling)
    } else {
        restore(original, base, now, &Rules { grammar: |_| None, ..*rules })
    }
}

/// The file with its properties as `now` has them, and all else as it is: for a document whose
/// properties alone were written ([`Writes::only_properties`]). A property the kit does not know
/// stays. Of `base` and `now`, what the kit writes before and after, only the properties are looked
/// at. `None` where the file's properties cannot be changed one by one.
pub fn with_properties(original: &Parts, base: &Parts, now: &Parts) -> Option<Parts> {
    let (was, is) = (Types::read(original)?, Types::read(now)?);
    let (theirs, before, after) = (relationships(original, "")?, relationships(base, "")?, relationships(now, "")?);
    // Written in the other form, a property has another name; and a signature is of the file as it was.
    if strict(&theirs) != strict(&after) || twice(&theirs) || theirs.iter().any(Relationship::signature) {
        return None;
    }
    let mut links = Links::read(original)?;
    let mut out = original.clone();
    let mut new: Vec<(&str, &str)> = Vec::new();
    for kind in PROPERTIES {
        let (there, own) = (first(&theirs, kind), first(&after, kind));
        match property_part(original, there, base.get(target(first(&before, kind))), now.get(target(own))) {
            Property::Same | Property::Absent => {}
            Property::Patched(_) if !of_one_type(&was, there, &is, own) => return None,
            Property::Patched(bytes) => {
                let name = original.spelled(target(there))?;
                out.put(name, bytes);
            }
            // The file has no such part yet.
            Property::Own(Why::New) => {
                let own = own?;
                let name = now.spelled(&own.target)?;
                if original.get(name).is_some() {
                    return None;
                }
                out.put(name, now.get(name)?.clone());
                links.add(own, now);
                new.push((name, is.of(name)?));
            }
            Property::Own(_) => return None,
        }
    }
    if !new.is_empty() {
        let listed = original.get(CONTENT_TYPES)?;
        let mut table = parse(listed)?;
        for (name, content_type) in new.iter().filter(|(name, content_type)| !was.is(name, content_type)) {
            declare_type(&mut table, name, content_type);
        }
        out.put(CONTENT_TYPES, rewritten(&table, listed));
        out.put(&relationships_of(""), links.bytes(original));
        if !apart(&out) {
            return None;
        }
    }
    Some(out)
}

/// Whether `name` is a part of the package's own bookkeeping, not of the document.
fn of_package(name: &str) -> bool {
    let name = key(name);
    name.ends_with(".rels") || name == key(CONTENT_TYPES)
}

fn extension(name: &str) -> String {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default()
}

/// The name of the part that holds the relationships of `part` (the package's own for an empty name).
fn relationships_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// The part whose relationships the part called `name` holds.
fn owner_of(name: &str) -> Option<String> {
    let (dir, file) = name.rsplit_once('/')?;
    let file = file.strip_suffix(".rels")?;
    if dir == "_rels" { Some(file.to_owned()) } else { dir.strip_suffix("/_rels").map(|dir| format!("{dir}/{file}")) }
}

fn parse(bytes: &[u8]) -> Option<xml::Document> {
    let text = std::str::from_utf8(bytes).ok()?;
    // The reader stops after the root: what follows it would go unnoticed.
    if !well_formed(text) {
        return None;
    }
    xml::parse(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()
}

/// `document`, read from `bytes` and changed since: its root element as it is now, and what stands
/// before that (the declaration and the line it ends) as `bytes` have it.
fn rewritten(document: &xml::Document, bytes: &[u8]) -> Vec<u8> {
    let before = || {
        let mut at = 0;
        for node in &document.prolog {
            let Node::Raw(raw) = node else { return None };
            let rest = bytes.get(at..)?;
            at += rest.windows(raw.len()).position(|there| there == raw.as_bytes())? + raw.len();
        }
        let space = bytes.get(at..)?.iter().take_while(|byte| byte.is_ascii_whitespace()).count();
        bytes.get(..at + space)
    };
    let Some(before) = before() else { return xml::write(document).into_bytes() };
    let root = xml::Document { prolog: Vec::new(), root: document.root.clone() };
    [before, xml::write(&root).as_bytes()].concat()
}

/// One relationship of a part.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Relationship {
    id: String,
    /// Its type as written.
    full: String,
    /// The last word of its type.
    kind: String,
    /// The part it leads to in lower case, or the address outside the package.
    target: String,
    /// The place in that part (`#…`).
    place: String,
    external: bool,
}

impl Relationship {
    /// `target`, how its part is named, with the place in it.
    fn led_to(&self, target: &str) -> String {
        if self.place.is_empty() { target.to_owned() } else { format!("{target}#{}", self.place) }
    }
    /// The same without its id, for another part.
    fn nameless(&self) -> Relationship {
        Relationship { id: String::new(), ..self.clone() }
    }
    /// Leads to a part of the package (and not to a place in the part that names it).
    fn internal(&self) -> bool {
        !self.external && !self.target.is_empty()
    }
    fn like(&self, other: &Relationship) -> bool {
        self.full == other.full && self.target == other.target && self.place == other.place && self.external == other.external
    }
    fn properties(&self) -> bool {
        // Another maker's type may end in the same word.
        let standard = ["http://schemas.openxmlformats.org/", "http://purl.oclc.org/ooxml/"];
        PROPERTIES.contains(&self.kind.as_str()) && standard.iter().any(|start| self.full.starts_with(start))
    }
    fn signature(&self) -> bool {
        self.full.contains("digital-signature")
    }
}

/// Whether the package with these relationships is of the strict form of the standard.
fn strict(package: &[Relationship]) -> bool {
    package.iter().any(|one| one.kind == "officeDocument" && one.full.contains("purl.oclc.org"))
}

/// The package's relationship to its properties of this kind.
fn first<'a>(all: &'a [Relationship], kind: &str) -> Option<&'a Relationship> {
    all.iter().find(|one| one.properties() && one.kind == kind && one.internal())
}

/// Whether there are two parts with properties of one kind: which of them a reader takes is not
/// said anywhere.
fn twice(all: &[Relationship]) -> bool {
    PROPERTIES.iter().any(|kind| all.iter().filter(|one| one.properties() && one.kind == *kind).count() > 1)
}

/// Where it leads; no part has an empty name.
fn target(relationship: Option<&Relationship>) -> &str {
    relationship.map_or("", |one| one.target.as_str())
}

/// The package's own relationships as the file has them, with those added and taken out that differ.
struct Links {
    document: xml::Document,
    changed: bool,
}

impl Links {
    fn read(parts: &Parts) -> Option<Links> {
        Some(Links { document: parse(parts.get(&relationships_of(""))?)?, changed: false })
    }

    fn drop(&mut self, id: &str) {
        self.changed = true;
        without(&mut self.document, |own| own == id);
    }

    /// Adds `own` of the package `now`.
    fn add(&mut self, own: &Relationship, now: &Parts) {
        self.changed = true;
        relate(&mut self.document, &own.nameless(), "", now);
    }

    /// Whether one of them is like `own`.
    fn lead_to(&self, own: &Relationship, parts: &Parts) -> bool {
        self.document.root.elements().filter_map(|element| relationship(parts, "", element)).any(|one| one.like(own))
    }

    fn bytes(&self, original: &Parts) -> Bytes {
        match original.get(&relationships_of("")) {
            Some(bytes) if !self.changed => bytes.clone(),
            Some(bytes) => rewritten(&self.document, bytes).into(),
            None => xml::write(&self.document).into_bytes().into(),
        }
    }
}

/// Adds `own`, a relationship in `now` of a part in the folder `dir`, under its id; one without an id
/// gets one that is free here.
fn relate(relationships: &mut xml::Document, own: &Relationship, dir: &str, now: &Parts) {
    let used: BTreeSet<&str> = relationships.root.elements().filter_map(|one| one.attr("Id")).collect();
    let others = (1..=used.len() + 1).map(|n| format!("rId{n}"));
    let Some(id) = std::iter::once(own.id.clone()).chain(others).find(|id| !id.is_empty() && !used.contains(id.as_str())) else { return };
    let to = if own.external { own.target.clone() } else { relative(dir, now.spelled(&own.target).unwrap_or(&own.target)) };
    let to = own.led_to(&to);
    let name = prefixed(&relationships.root, "Relationship");
    let mut element = Element::new(&name).with_attr("Id", &id).with_attr("Type", &own.full).with_attr("Target", &to);
    if own.external {
        element.set_attr("TargetMode", "External");
    }
    relationships.root.children.push(Node::Element(element));
}

/// `local` with the prefix `root` has.
fn prefixed(root: &Element, local: &str) -> String {
    format!("{}{local}", root.name.strip_suffix(root.local()).unwrap_or_default())
}

/// Takes the relationships out whose ids are `gone`.
fn without(document: &mut xml::Document, gone: impl Fn(&str) -> bool) {
    document.root.children.retain(|node| !matches!(node, Node::Element(e) if e.attr("Id").is_some_and(&gone)));
}

/// The relationships of `part`: none where it has no such part, `None` where that part is broken.
fn relationships(parts: &Parts, part: &str) -> Option<Vec<Relationship>> {
    let Some(bytes) = parts.get(&relationships_of(part)) else { return Some(Vec::new()) };
    let dir = part.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut out: Vec<Relationship> = Vec::new();
    let mut ids: BTreeSet<String> = BTreeSet::new();
    for element in parse(bytes)?.root.elements().filter(|element| element.local() == "Relationship") {
        let one = relationship(parts, dir, element)?;
        if !ids.insert(one.id.clone()) {
            return None;
        }
        out.push(one);
    }
    Some(out)
}

/// What `element` says for a part in the folder `dir`.
fn relationship(parts: &Parts, dir: &str, element: &Element) -> Option<Relationship> {
    let (id, full, target) = (element.attr("Id")?, element.attr("Type")?, element.attr("Target")?);
    let external = element.attr("TargetMode").is_some_and(|mode| mode.eq_ignore_ascii_case("External"));
    Some(Relationship {
        id: id.to_owned(),
        full: full.to_owned(),
        kind: full.rsplit('/').next().unwrap_or_default().to_owned(),
        target: if external { target.to_owned() } else { resolve(parts, dir, target) },
        place: target.split_once('#').filter(|_| !external).map(|(_, place)| place.to_owned()).unwrap_or_default(),
        external,
    })
}

/// The part `target` leads to from a part in the folder `dir`; empty for a place in that part.
fn resolve(parts: &Parts, dir: &str, target: &str) -> String {
    let target = target.split('#').next().unwrap_or_default();
    if target.is_empty() {
        return String::new();
    }
    let mut path: Vec<&str> = if target.starts_with('/') { Vec::new() } else { dir.split('/').filter(|s| !s.is_empty()).collect() };
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            step => path.push(step),
        }
    }
    let name = key(&path.join("/"));
    // A name with a space may be written with `%20`.
    if parts.get(&name).is_none() && name.contains('%') {
        let plain = key(&unescaped(&name));
        if parts.get(&plain).is_some() {
            return plain;
        }
    }
    name
}

/// A name for a new part: `like` where that `is_free`, else the same with another number at its end.
pub fn free_name(like: &str, is_free: impl Fn(&str) -> bool) -> String {
    if is_free(like) {
        return like.to_owned();
    }
    let folder = like.rfind('/').map_or(0, |at| at + 1);
    let end = like[folder..].rfind('.').map_or(like.len(), |at| folder + at);
    let stem = like[..end].trim_end_matches(|c: char| c.is_ascii_digit());
    let mut names = (1..=u32::MAX).map(|n| format!("{stem}{n}{}", &like[end..]));
    names.find(|name| is_free(name)).unwrap_or_else(|| like.to_owned())
}

/// How a part in the folder `dir` names the part `name`.
fn relative(dir: &str, name: &str) -> String {
    let dir: Vec<&str> = dir.split('/').filter(|step| !step.is_empty()).collect();
    let steps: Vec<&str> = name.split('/').collect();
    let folders = steps.len().saturating_sub(1);
    let same = dir.iter().zip(steps.iter().take(folders)).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
    let path = steps.get(same..).unwrap_or_default().join("/");
    let up = "../".repeat(dir.len() - same);
    // A colon in the first step would end the name of a scheme.
    let here = up.is_empty() && path.split('/').next().is_some_and(|step| step.contains(':'));
    format!("{up}{}{path}", if here { "./" } else { "" })
}

/// `name` with its `%` escapes read.
fn unescaped(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(byte) = bytes.get(i) {
        let escape = (*byte == b'%').then(|| name.get(i + 1..i + 3)).flatten().and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(escape.unwrap_or(*byte));
        i += if escape.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `[Content_Types].xml`: the parts' types, by name and by extension.
struct Types {
    names: HashMap<String, String>,
    extensions: HashMap<String, String>,
}

impl Types {
    fn read(parts: &Parts) -> Option<Types> {
        let mut out = Types { names: HashMap::new(), extensions: HashMap::new() };
        for element in parse(parts.get(CONTENT_TYPES)?)?.root.elements() {
            let content_type = || element.attr("ContentType").map(str::to_owned);
            let before = match element.local() {
                "Default" => out.extensions.insert(element.attr("Extension")?.to_ascii_lowercase(), content_type()?),
                "Override" => out.names.insert(key(element.attr("PartName")?), content_type()?),
                _ => None,
            };
            // Said twice: no reader of the standard takes such a table.
            if before.is_some() {
                return None;
            }
        }
        Some(out)
    }

    fn of(&self, name: &str) -> Option<&str> {
        self.names.get(&key(name)).or_else(|| self.extensions.get(&extension(name))).map(String::as_str)
    }

    fn is(&self, name: &str, content_type: &str) -> bool {
        self.of(name).is_some_and(|own| own.eq_ignore_ascii_case(content_type))
    }
}

/// Whether the file's part with properties is of the type the kit gives its own: a reader looks past
/// one that is of another, and past what was written into it. Any is right where the kit writes none.
fn of_one_type(was: &Types, there: Option<&Relationship>, is: &Types, own: Option<&Relationship>) -> bool {
    own.is_none_or(|own| is.of(&own.target).is_some_and(|content_type| was.is(target(there), content_type)))
}

/// A part of the file that goes into the new package.
struct Taken {
    name: String,
    bytes: Bytes,
    relationships: Option<Bytes>,
    content_type: String,
}

/// The parts that the relationships of [`Rules::never`] lead to in `parts`.
fn never(parts: &Parts, rules: &Rules<'_>) -> BTreeSet<String> {
    let says = |bytes: &[u8]| rules.never.iter().any(|kind| bytes.windows(kind.len().max(1)).any(|there| there == kind.as_bytes()));
    let owners = parts.list.iter().filter_map(|(name, bytes)| owner_of(&key(name)).filter(|_| says(bytes)));
    let all = owners.filter_map(|owner| relationships(parts, &owner)).flatten();
    all.filter(|one| one.internal() && rules.never.contains(&one.kind.as_str())).map(|one| one.target).collect()
}

/// What changed in the relationships the kit gives a part, where the part itself does not say so.
#[derive(Default)]
struct Changes {
    removed: Vec<Relationship>,
    added: Vec<Relationship>,
}

struct Package<'a> {
    original: &'a Parts,
    base: &'a Parts,
    now: &'a Parts,
    was: &'a Types,
    /// The types in `base`.
    known: Option<&'a Types>,
    is: &'a Types,
    rules: &'a Rules<'a>,
    /// The file's parts with properties: they are settled one by one, whatever leads to them.
    properties: BTreeSet<&'a str>,
    /// The parts a relationship of [`Rules::never`] leads to, in the file or in the kit's writing.
    never: BTreeSet<String>,
}

impl Package<'_> {
    /// The file's part called `name` with the parts only it leads to, when nobody changed it.
    fn part(&self, name: &str) -> Result<Vec<Taken>, Why> {
        if self.rules.own.contains(&key(name)) || self.never.contains(&key(name)) {
            return Err(Why::Own);
        }
        if self.original.get(name).is_none() {
            return Err(Why::New);
        }
        let before = self.base.get(name).ok_or(Why::Changed)?;
        if self.now.get(name) != Some(before) {
            return Err(Why::Changed);
        }
        let changes = self.changes(name)?;
        // A picture of a kind the kit has another word for, or none, is what the file says it is.
        let unknown = || !self.xml(name) && self.known.and_then(|known| known.of(name)).is_some_and(|own| self.is.is(name, own));
        if !self.was.of(name).is_some_and(|content_type| self.is.is(name, content_type) || unknown()) {
            return Err(Why::ContentType);
        }
        // Where the kit leads the part to one the file's does not lead to (a picture under a name
        // of its own, a part it adds), nothing of that was changed: the file has it its own way.
        let ours = relationships(self.base, name).ok_or(Why::Unreadable)?;
        let theirs = relationships(self.original, name).ok_or(Why::Unreadable)?;
        let mut others = ours.iter().filter(|own| own.internal() && !theirs.iter().any(|other| other.like(own)));
        if !others.all(|own| self.unchanged(&own.target)) {
            return Err(Why::Names);
        }
        self.bring(name, ours, &changes)
    }

    /// What was added to the relationships the kit gives the part `name` and taken from them, where
    /// the part does not say so itself: the comments on a slide, the people of a workbook. An error
    /// where a relationship the part names changed.
    fn changes(&self, name: &str) -> Result<Changes, Why> {
        let of = relationships_of(name);
        if self.base.get(&of) == self.now.get(&of) {
            return Ok(Changes::default());
        }
        let (Some(before), Some(after)) = (relationships(self.base, name), relationships(self.now, name)) else { return Err(Why::Unreadable) };
        let removed: Vec<Relationship> = before.iter().filter(|one| !after.contains(one)).cloned().collect();
        let added: Vec<&Relationship> = after.iter().filter(|one| !before.contains(one)).collect();
        // One that leads elsewhere now is not one more.
        let moved = removed.iter().any(|old| added.iter().any(|new| new.id == old.id));
        let part = self.now.get(name).map_or(&[][..], |bytes| bytes.as_slice());
        let named = removed.iter().chain(added.iter().copied()).any(|one| says(part, &one.id));
        let added = added.into_iter().map(Relationship::nameless).collect();
        if moved || named { Err(Why::Relationships) } else { Ok(Changes { removed, added }) }
    }

    /// Whether the kit writes `name` as it did, and the parts it leads to that the file has not.
    fn unchanged(&self, name: &str) -> bool {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut queue = vec![name.to_owned()];
        while let Some(part) = queue.pop() {
            let of = relationships_of(&part);
            let differs = self.base.get(&part) != self.now.get(&part) || self.base.get(&of) != self.now.get(&of);
            // One the kit asked for as its own is not what the file has.
            if differs || self.rules.own.contains(&part) {
                return false;
            }
            if !seen.insert(part.clone()) || self.original.get(&part).is_some() {
                continue;
            }
            let Some(further) = relationships(self.base, &part) else { return false };
            queue.extend(further.into_iter().filter(Relationship::internal).map(|one| one.target));
        }
        true
    }

    /// The part of the file the package itself leads to by `there`, with the parts only it leads
    /// to; nothing where that part is in `now`. An error where the package must not lead there.
    fn beside(&self, there: &Relationship, before: &[Relationship], after: &[Relationship]) -> Result<Vec<Taken>, Why> {
        // A signature is of the file as it was.
        if there.signature() || self.rules.never.contains(&there.kind.as_str()) {
            return Err(Why::Changed);
        }
        if after.iter().any(|own| own.like(there)) {
            return Ok(Vec::new());
        }
        if before.iter().any(|own| own.like(there)) {
            return Err(Why::Gone);
        }
        if !there.internal() {
            return Ok(Vec::new());
        }
        // Another document than the one the kit writes.
        if before.iter().chain(after).any(|own| own.full == there.full) {
            return Err(Why::Names);
        }
        if self.unknown(there, &[])? { self.bring(&there.target, Vec::new(), &Changes::default()) } else { Ok(Vec::new()) }
    }

    /// Whether `relationship` of a part of the file leads to a part the kit does not write, which
    /// comes with it then. An error where the part with this relationship cannot be the file's.
    /// `ours` are the relationships the kit gives that part.
    fn unknown(&self, relationship: &Relationship, ours: &[Relationship]) -> Result<bool, Why> {
        let target = relationship.target.as_str();
        if self.properties.contains(target) {
            return Ok(false);
        }
        let (was, is) = (self.base.get(target), self.now.get(target));
        if is.is_some() {
            // A part the kit does not know from here may be a new one under a name of the file's.
            let known = was.is_some() || ours.iter().any(|own| own.like(relationship));
            if !known && is != self.original.get(target) {
                return Err(Why::Names);
            }
            // Another picture under the same name.
            if was.is_some() && was != is && !self.xml(target) {
                return Err(Why::Relationships);
            }
            return Ok(false);
        }
        if was.is_some() {
            Err(Why::Gone)
        } else if self.rules.own.contains(target) {
            Err(Why::Own)
        } else if self.original.get(target).is_none() {
            Err(Why::Dangling)
        } else {
            Ok(true)
        }
    }

    /// Whether the file's part `name` is written in XML; a picture is a picture, in whatever form.
    fn xml(&self, name: &str) -> bool {
        let xml = |content_type: &str| content_type.ends_with("+xml") && !content_type.starts_with("image/");
        ["xml", "vml"].contains(&extension(name).as_str()) || self.was.of(name).is_some_and(xml)
    }

    /// The file's part called `name` with the parts only the file knows that it leads to, and that
    /// those lead to. `ours` are the relationships the kit gives it, and `changes` what changed in them.
    fn bring(&self, name: &str, ours: Vec<Relationship>, changes: &Changes) -> Result<Vec<Taken>, Why> {
        let mut out = Vec::new();
        let mut queue = vec![(key(name), ours)];
        let mut seen: BTreeSet<String> = BTreeSet::from([key(name)]);
        let nothing = Changes::default();
        while let Some((part, ours)) = queue.pop() {
            let changes = if out.is_empty() { changes } else { &nothing };
            let theirs = relationships(self.original, &part).ok_or(Why::Unreadable)?;
            // One the file has under another name than the kit cannot be taken out of it.
            if !changes.removed.iter().all(|gone| theirs.iter().any(|one| one.like(gone))) {
                return Err(Why::Relationships);
            }
            let mut gone: Vec<String> = Vec::new();
            for one in theirs {
                let removed = changes.removed.iter().any(|gone| one.like(gone));
                let stale = one.internal() && self.rules.never.contains(&one.kind.as_str()) && self.now.get(&one.target).is_none();
                if removed || stale {
                    gone.push(one.id);
                } else if one.internal() && self.unknown(&one, &ours)? && seen.insert(one.target.clone()) {
                    queue.push((one.target, Vec::new()));
                }
            }
            out.push(self.taken(&part, &gone, &changes.added)?);
        }
        Ok(out)
    }

    /// The file's `part`, without the relationships whose ids are `gone` and with those `added`.
    fn taken(&self, part: &str, gone: &[String], added: &[Relationship]) -> Result<Taken, Why> {
        let part_bytes = self.original.get(part).ok_or(Why::Dangling)?;
        let content_type = self.was.of(part).ok_or(Why::ContentType)?.to_owned();
        if self.xml(part) && extension(part) != "vml" && !std::str::from_utf8(part_bytes).is_ok_and(well_formed) {
            return Err(Why::Unreadable);
        }
        // The part would say an id that is not there.
        if gone.iter().any(|id| says(part_bytes, id)) {
            return Err(Why::Dangling);
        }
        let relationships = self.related(part, gone, added)?;
        Ok(Taken { name: self.original.spelled(part).unwrap_or(part).to_owned(), bytes: part_bytes.clone(), relationships, content_type })
    }

    /// The relationships of the file's `part`, without those whose ids are `gone` and with those
    /// `added`: under their own ids where these are free. No part for them where none is left.
    fn related(&self, part: &str, gone: &[String], added: &[Relationship]) -> Result<Option<Bytes>, Why> {
        let bytes = self.original.get(&relationships_of(part));
        if gone.is_empty() && added.is_empty() {
            return Ok(bytes.cloned());
        }
        let bytes = bytes.map_or(NO_RELATIONSHIPS.as_bytes(), |bytes| bytes.as_slice());
        let mut document = parse(bytes).ok_or(Why::Unreadable)?;
        // A new one never takes the id of one that went: the part may still say that somewhere.
        let dir = part.rsplit_once('/').map_or("", |(dir, _)| dir);
        for own in added {
            relate(&mut document, own, dir, self.now);
        }
        without(&mut document, |id| gone.iter().any(|one| one == id));
        Ok(document.root.elements().next().is_some().then(|| rewritten(&document, bytes).into()))
    }

    /// The file's part called `name`, first of all, with only what changed in it as the kit writes
    /// it, and the parts only the file knows that it leads to. `None` where the kit's own stands.
    fn merged(&self, name: &str, why: Why) -> Option<Vec<Taken>> {
        if !matches!(why, Why::Changed | Why::Relationships | Why::Names) {
            return None;
        }
        let content_type = self.was.of(name)?;
        let grammar = (self.rules.grammar)(content_type).filter(|_| self.is.is(name, content_type))?;
        let (theirs, before, after) = (relationships(self.original, name)?, relationships(self.base, name)?, relationships(self.now, name)?);
        let place = |one: &Relationship| format!("{}\n{}\n{}\n{}", one.full, one.target, one.place, one.external);
        let leads = |all: &[Relationship]| all.iter().map(|one| (one.id.clone(), place(one))).collect::<Leads>();
        // What leads to another picture under the old name changed, though it reads the same; so did
        // what leads to a part the file calls otherwise, once that is another.
        let changed = |one: &Relationship| {
            let same = || self.base.get(&one.target) == self.now.get(&one.target);
            let known = || theirs.iter().any(|other| other.like(one));
            one.internal()
                && self.base.get(&one.target).is_some()
                && ((!self.xml(&one.target) && !same()) || (!known() && !self.unchanged(&one.target)))
        };
        let now_leads = after.iter().map(|one| (one.id.clone(), if changed(one) { place(one) + "\nchanged" } else { place(one) })).collect();
        let (file, was, is) = (text(self.original, name)?, text(self.base, name)?, text(self.now, name)?);
        let merged = merge(file, was, is, [&leads(&theirs), &leads(&before), &now_leads], grammar).ok()?;
        // The part names some of its relationships and has others without a word of them.
        let ids = || theirs.iter().map(|one| one.id.as_str());
        let (said, says) = (said_ids(file, ids()), said_ids(&merged.text, ids()));
        let (mut gone, mut left, mut brought) = (Vec::new(), Vec::new(), Vec::new());
        for one in &theirs {
            let named = says.contains(one.id.as_str());
            let removed = before.iter().any(|own| own.like(one)) && !after.iter().any(|own| own.like(one));
            let stale = one.internal() && self.rules.never.contains(&one.kind.as_str()) && self.now.get(&one.target).is_none();
            if !named && (said.contains(one.id.as_str()) || removed || stale) {
                gone.push(one.id.clone());
                continue;
            }
            // The part names what must not come from the file.
            if stale {
                return None;
            }
            if one.internal() && self.unknown(one, &before).ok()? {
                brought.extend(self.bring(&one.target, Vec::new(), &Changes::default()).ok()?);
            }
            left.push(one);
        }
        let mut added = Vec::new();
        for (id, own) in &merged.new {
            let one = after.iter().find(|one| one.id == *own)?;
            added.push(Relationship { id: id.clone(), ..one.clone() });
        }
        let own_ids = said_ids(is, after.iter().map(|one| one.id.as_str()));
        for one in after.iter().filter(|one| !own_ids.contains(one.id.as_str()) && !left.iter().any(|other| other.like(one))) {
            // The file has its own way of what the kit adds to every such part.
            if before.iter().any(|own| own.like(one)) && !changed(one) {
                continue;
            }
            // Two of a kind, of which the kit calls the one otherwise than the file.
            if left.iter().any(|other| other.full == one.full) {
                return None;
            }
            added.push(one.nameless());
        }
        let relationships = self.related(name, &gone, &added).ok()?;
        let bytes = merged.text.into_bytes().into();
        let own = Taken { name: self.original.spelled(name)?.to_owned(), bytes, relationships, content_type: content_type.to_owned() };
        Some(std::iter::once(own).chain(brought).collect())
    }
}

/// What the extension with it is called.
const DIAGRAM: &str = "http://schemas.microsoft.com/office/drawing/2008/diagram";

/// Where the data of a diagram names the drawing kept with it (`dsp:dataModelExt`, `relId`).
fn drawing_said(data: &str) -> Option<Range<usize>> {
    let mut found = elements_in(data, 0..data.len());
    for name in ["extLst", "ext", "dataModelExt"] {
        let inside = found.iter().flat_map(|one| elements_in(data, one.inside()));
        let known = |one: &Tag<'_>| name != "ext" || one.attribute("uri") == Some(DIAGRAM);
        found = inside.filter(|one| one.name.rsplit(':').next() == Some(name) && known(one)).collect();
    }
    let said = found.first()?.attribute("relId")?;
    let start = said.as_ptr() as usize - data.as_ptr() as usize;
    Some(start..start + said.len())
}

/// The part called `name`, as text.
fn text<'a>(parts: &'a Parts, name: &str) -> Option<&'a str> {
    std::str::from_utf8(parts.get(name)?).ok()
}

/// Whether a part has `id` as the value of an attribute.
fn says(part: &[u8], id: &str) -> bool {
    ["\"", "'"].iter().any(|quote| {
        let value = format!("{quote}{id}{quote}");
        part.windows(value.len()).any(|there| there == value.as_bytes())
    })
}

/// The table of content types for `parts`: the file's own where it says what they are, else the
/// kit's with the types of the parts `taken` from the file. `None` where a part has no type.
fn content_types(original: &Parts, now: &Parts, was: &Types, is: &Types, taken: &BTreeMap<String, String>, parts: &Parts) -> Option<Bytes> {
    let mut wanted: Vec<(&str, &str)> = Vec::new();
    for name in parts.names().filter(|name| key(name) != key(CONTENT_TYPES)) {
        let content_type = match taken.get(&key(name)) {
            Some(content_type) => content_type.as_str(),
            None if key(name).ends_with(".rels") => RELATIONSHIPS,
            None => is.of(name)?,
        };
        wanted.push((name, content_type));
    }
    let fits = |types: &Types| {
        wanted.iter().all(|(name, content_type)| types.is(name, content_type)) && types.names.keys().all(|name| parts.get(name).is_some())
    };
    if fits(was) {
        return original.get(CONTENT_TYPES).cloned();
    }
    if fits(is) {
        return now.get(CONTENT_TYPES).cloned();
    }
    let listed = now.get(CONTENT_TYPES)?;
    let mut document = parse(listed)?;
    document.root.children.retain(|node| match node {
        Node::Element(e) if e.local() == "Override" => e.attr("PartName").is_some_and(|name| wanted.iter().any(|(own, _)| key(own) == key(name))),
        _ => true,
    });
    for (name, content_type) in wanted.iter().filter(|(name, content_type)| !is.is(name, content_type)) {
        declare_type(&mut document, name, content_type);
    }
    Some(rewritten(&document, listed).into())
}

/// Says in the table of content types what the part `name` is, instead of what it said of it.
fn declare_type(table: &mut xml::Document, name: &str, content_type: &str) {
    table.root.children.retain(|node| !matches!(node, Node::Element(e) if e.attr("PartName").is_some_and(|own| key(own) == key(name))));
    let part = Element::new(&prefixed(&table.root, "Override")).with_attr("PartName", &format!("/{name}")).with_attr("ContentType", content_type);
    table.root.children.push(Node::Element(part));
}

/// Whether no part has the name of a folder that another stands in: a package has no such two.
fn apart(parts: &Parts) -> bool {
    parts.names().all(|name| name.match_indices('/').all(|(at, _)| parts.get(&name[..at]).is_none()))
}

/// Whether each relationship leads to a part, belongs to one, and each part has a type.
fn sound(parts: &Parts) -> bool {
    let Some(types) = Types::read(parts) else { return false };
    if !apart(parts) {
        return false;
    }
    parts.names().filter(|name| key(name) != key(CONTENT_TYPES)).all(|name| {
        if types.of(name).is_none() {
            return false;
        }
        if !key(name).ends_with(".rels") {
            return true;
        }
        let Some(owner) = owner_of(name) else { return false };
        (owner.is_empty() || parts.get(&owner).is_some())
            && relationships(parts, &owner)
                .is_some_and(|all| all.iter().filter(|relationship| relationship.internal()).all(|to| parts.get(&to.target).is_some()))
    })
}

/// Whether every element of `text` is closed, in its order, under one root, with its attributes in
/// quotes and each there once. A reader that mends a broken part reads something else than the part
/// says, so such a part is not written back. A part with a document type definition is not either.
pub fn well_formed(text: &str) -> bool {
    if text.bytes().any(|byte| byte < b' ' && !matches!(byte, b'\t' | b'\r' | b'\n')) {
        return false;
    }
    let mut open: Vec<&str> = Vec::new();
    let mut roots = 0;
    let mut rest = text;
    let mut attributes = Vec::new();
    // Nearly no part has one, and nearly every element has nothing before it.
    let closes = text.contains("]]>");
    while let Some(at) = rest.find('<') {
        let before = &rest[..at];
        if !before.is_empty() {
            let blank = || before.trim_matches(['\u{feff}', ' ', '\t', '\r', '\n']).is_empty();
            if (open.is_empty() && !blank()) || !references(before) || (closes && before.contains("]]>")) {
                return false;
            }
        }
        rest = &rest[at..];
        let marks = if matches!(rest.as_bytes().get(1), Some(b'!' | b'?')) { &MARKS[..] } else { &[] };
        let skipped = marks.iter().copied().find(|(start, _)| rest.starts_with(start));
        if let Some((start, end)) = skipped {
            // Characters stand inside an element alone.
            if start == "<![CDATA[" && open.is_empty() {
                return false;
            }
            let Some(to) = rest[start.len()..].find(end) else { return false };
            rest = &rest[start.len() + to + end.len()..];
            continue;
        }
        if rest.starts_with("<!") {
            return false;
        }
        if let Some(tag) = rest.strip_prefix("</") {
            let Some(end) = tag.find('>') else { return false };
            if open.pop() != Some(tag[..end].trim_end()) {
                return false;
            }
            rest = &tag[end + 1..];
            continue;
        }
        let tag = &rest[1..];
        let mut quote = None;
        let end = tag.bytes().position(|byte| match quote {
            Some(open) => {
                if byte == open {
                    quote = None;
                }
                false
            }
            None => {
                if matches!(byte, b'"' | b'\'') {
                    quote = Some(byte);
                }
                byte == b'>'
            }
        });
        let Some(end) = end else { return false };
        let inside = &tag[..end];
        let Some(name) = start_tag(inside.strip_suffix('/').unwrap_or(inside), &mut attributes) else { return false };
        roots += usize::from(open.is_empty());
        if !inside.ends_with('/') {
            open.push(name);
        }
        rest = &tag[end + 1..];
    }
    open.is_empty() && roots == 1 && rest.trim().is_empty()
}

/// What begins and ends a comment, characters as they are, and an instruction.
const MARKS: [(&str, &str); 3] = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")];

/// The name in `inside`, what a start tag has between its brackets; `None` where that is not a name
/// and attributes. `seen` is room for the names of those.
fn start_tag<'a>(inside: &'a str, seen: &mut Vec<&'a str>) -> Option<&'a str> {
    let (name, mut rest) = inside.split_at(inside.find(|c: char| c.is_ascii_whitespace()).unwrap_or(inside.len()));
    if !is_name(name) {
        return None;
    }
    seen.clear();
    while !rest.trim_start().is_empty() {
        let (attribute, value) = rest.split_once('=')?;
        // A space stands before each attribute.
        if !attribute.starts_with(|c: char| c.is_ascii_whitespace()) || !is_name(attribute.trim()) {
            return None;
        }
        seen.push(attribute.trim());
        let value = value.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = value[1..].split_once(quote)?;
        if value.contains('<') || !references(value) {
            return None;
        }
        rest = after;
    }
    seen.sort_unstable();
    seen.windows(2).all(|two| two[0] != two[1]).then_some(name)
}

/// Whether XML allows `name` for an element or an attribute, a prefix before it or none. Of the
/// letters beyond ASCII it looks at none.
fn is_name(name: &str) -> bool {
    let word = |word: &str| {
        word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii())
            && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') || !c.is_ascii())
    };
    name.split_once(':').map_or_else(|| word(name), |(prefix, local)| word(prefix) && word(local))
}

/// Whether each `&` in `text` begins a character XML knows by name or by number.
fn references(text: &str) -> bool {
    text.split('&').skip(1).all(|after| {
        let Some(end) = after.bytes().take(12).position(|byte| byte == b';') else { return false };
        let name = &after[..end];
        // The characters XML has.
        let number = |digits: &str, base| {
            let code = u32::from_str_radix(digits, base).unwrap_or(0);
            matches!(code, 0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10_FFFF)
        };
        matches!(name, "amp" | "lt" | "gt" | "quot" | "apos")
            || match name.strip_prefix("#x") {
                Some(digits) => number(digits, 16),
                None => name.strip_prefix('#').is_some_and(|digits| number(digits, 10)),
            }
    })
}

/// What becomes of one of the parts with a document's properties.
enum Property {
    /// Neither the file has it nor is there anything new to say.
    Absent,
    /// The file's own.
    Same,
    /// The file's with other values.
    Patched(Vec<u8>),
    /// The kit's, and why.
    Own(Why),
}

/// What becomes of the file's part `there` when the kit wrote `base` for the file and writes `now`.
fn property_part(original: &Parts, there: Option<&Relationship>, base: Option<&Bytes>, now: Option<&Bytes>) -> Property {
    let Some(there) = there else {
        return if base == now || now.is_none() { Property::Absent } else { Property::Own(Why::New) };
    };
    let Some(bytes) = original.get(&there.target) else { return Property::Own(Why::Dangling) };
    if base == now {
        return Property::Same;
    }
    match patch(bytes, base.map(|bytes| bytes.as_slice()), now.map(|bytes| bytes.as_slice())) {
        Some(patched) if patched == **bytes => Property::Same,
        Some(patched) => Property::Patched(patched),
        None => Property::Own(Why::Changed),
    }
}

/// One of the parts that hold a document's properties (`docProps/core.xml`, `app.xml`,
/// `custom.xml`) as the file had it, with only what differs between `base` and `now` changed, so a
/// property the kit does not know stays. Where the kit wrote or writes none, all are new or gone.
/// `None` where that cannot be told: two properties of one name, or a prefix that means one thing
/// in the file and another in the kit's writing.
fn patch(original: &[u8], base: Option<&[u8]>, now: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut document = parse(original)?;
    let none = || Element::new(&document.root.name);
    let read = |bytes: Option<&[u8]>| bytes.map_or_else(|| Some(none()), |bytes| parse(bytes).map(|document| document.root));
    let (before, after) = (read(base)?, read(now)?);
    if document.root.local() != before.local() || document.root.local() != after.local() {
        return None;
    }
    let (old, new) = (properties(&before)?, properties(&after)?);
    let root = document.root.clone();
    let there = properties(&root)?;
    // One the kit read, of another namespace in the file than in the kit's writing.
    let spellings: BTreeSet<(&str, &str)> = there.keys().map(|(_, local, name)| (*local, *name)).collect();
    let elsewhere = |name: &Name<'_>| !there.contains_key(name) && spellings.contains(&(name.1, name.2));
    if old.iter().any(|(name, element)| new.get(name) != Some(element) && elsewhere(name)) {
        return None;
    }
    // Where each stands in the root; new ones go behind them all.
    let mut places: BTreeMap<Name<'_>, usize> = BTreeMap::new();
    let mut numbers: BTreeSet<u32> = BTreeSet::new();
    for (at, node) in root.children.iter().enumerate() {
        if let Node::Element(element) = node {
            places.insert(property(&root, element), at);
            numbers.extend(element.attr("pid").and_then(|pid| pid.parse::<u32>().ok()));
        }
    }
    let mut changed = false;
    for own in after.elements() {
        let name = property(&after, own);
        if old.get(&name).copied() == Some(own) {
            continue;
        }
        changed = true;
        declare(&mut document.root, &after, own)?;
        let mut element = own.clone();
        if let Some(slot) = places.get(&name).and_then(|at| document.root.children.get_mut(*at)) {
            // A custom property's number stays its own.
            if let Some(pid) = there.get(&name).and_then(|there| there.attr("pid")) {
                element.set_attr("pid", pid);
            }
            *slot = Node::Element(element);
        } else {
            if element.attr("pid").is_some() {
                let pid = free_number(&numbers)?;
                numbers.insert(pid);
                element.set_attr("pid", &pid.to_string());
            }
            document.root.children.push(Node::Element(element));
        }
    }
    let gone: BTreeSet<usize> = old.keys().filter(|name| !new.contains_key(name)).filter_map(|name| places.get(name).copied()).collect();
    if !gone.is_empty() {
        changed = true;
        let mut at = 0..;
        document.root.children.retain(|_| at.next().is_none_or(|at| !gone.contains(&at)));
    }
    if changed { Some(rewritten(&document, original)) } else { Some(original.to_vec()) }
}

/// A number for one more custom property: they begin at 2, and the standard has them no larger than
/// this.
fn free_number(numbers: &BTreeSet<u32>) -> Option<u32> {
    let largest = i32::MAX.unsigned_abs();
    let next = numbers.last().map_or(2, |last| last.saturating_add(1).max(2));
    if next <= largest { Some(next) } else { (2..=largest).find(|number| !numbers.contains(number)) }
}

/// What a property is called: the namespace and the name of its element, and a custom property's
/// own name. The file and the kit may write one namespace with two prefixes, and two properties of
/// different namespaces may have one name.
type Name<'a> = (&'a str, &'a str, &'a str);

fn property<'a>(root: &'a Element, element: &'a Element) -> Name<'a> {
    let prefix = element.name.split_once(':').map_or("", |(prefix, _)| prefix);
    let declared = if prefix.is_empty() { "xmlns".to_owned() } else { format!("xmlns:{prefix}") };
    let namespace = element.attr(&declared).or_else(|| root.attr(&declared)).unwrap_or(prefix);
    (namespace, element.local(), element.attr("name").unwrap_or_default())
}

fn properties(root: &Element) -> Option<BTreeMap<Name<'_>, &Element>> {
    let mut out = BTreeMap::new();
    for element in root.elements() {
        if out.insert(property(root, element), element).is_some() {
            return None;
        }
    }
    Some(out)
}

/// Declares on `root` each prefix `element` uses, as `from` (the root it comes from) does. `None`
/// where `root` means something else by one.
fn declare(root: &mut Element, from: &Element, element: &Element) -> Option<()> {
    let mut used = BTreeSet::new();
    prefixes(element, &mut used);
    for prefix in used {
        let name = if prefix.is_empty() { "xmlns".to_owned() } else { format!("xmlns:{prefix}") };
        match (from.attr(&name), root.attr(&name)) {
            (own, there) if own == there => {}
            // An element without a prefix, put where that means another namespace.
            (Some(own), None) if !prefix.is_empty() => {
                let own = own.to_owned();
                root.set_attr(&name, &own);
            }
            _ => return None,
        }
    }
    Some(())
}

/// The prefixes `element` and what it holds use without declaring them.
fn prefixes(element: &Element, out: &mut BTreeSet<String>) {
    let prefix = |name: &str| name.split_once(':').map_or(String::new(), |(prefix, _)| prefix.to_owned());
    let mut own = BTreeSet::from([prefix(&element.name)]);
    let mut declared = BTreeSet::from(["xml".to_owned()]);
    for (name, value) in &element.attrs {
        if name == "xmlns" {
            declared.insert(String::new());
        } else if let Some(prefix) = name.strip_prefix("xmlns:") {
            declared.insert(prefix.to_owned());
        } else {
            if name.contains(':') {
                own.insert(prefix(name));
            }
            // `xsi:type="dcterms:W3CDTF"` names a type with a prefix in its value.
            if name.ends_with(":type") && value.contains(':') {
                own.insert(prefix(value));
            }
        }
    }
    for child in element.elements() {
        prefixes(child, &mut own);
    }
    out.extend(own.into_iter().filter(|prefix| !declared.contains(prefix)));
}

#[cfg(test)]
mod tests;
