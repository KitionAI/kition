// Copied from kition-sdk crates/kition-kit-host/src/fonts.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The host's `fonts` service (Kit Process Protocol section 5.1a, engine contract E9b): the fonts
//! installed where the host runs and those in folders it is given, lent to a kit that never reads a
//! font folder itself (E22).
//!
//! A [`FontSource`] says which families there are and which faces match a family a document uses;
//! [`HostFonts`] answers a kit's `fonts.list`, `fonts.match` and `fonts.read`, naming each lent
//! font file by an id of its own and never by its path, and reading only files it lent on this
//! connection. Of a collection it lends the faces asked for, each as a font file of its own
//! ([`Cut`]), when they are smaller than the file. [`SystemFonts`] is the source a host on a person's machine uses; a host that lends
//! nothing (a server, the conformance checks, CI) does not list `fonts` at all.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use kition_kit_process_protocol::types::{
    FILE_CHUNK, FontFamilyEntry, FontUse, FontsListResult, FontsMatchParams, FontsMatchResult, FontsReadParams, LentFace,
};
use kition_kit_process_protocol::{ErrorReason, HOST_SERVICE_FONTS, RpcError, base64};
use serde_json::Value;

use crate::collection::Cut;
use crate::kit_files::HostService;

/// One face of a font file the host may lend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFace {
    /// The font file (TTF, OTF or a TTC collection).
    pub path: PathBuf,
    /// The face's family, in English when the font names it so.
    pub font_family: String,
    pub weight: u16,
    pub italic: bool,
    /// The face's index in a collection; 0 in a single font file.
    pub index: u32,
}

/// The fonts a host can lend.
pub trait FontSource: Send + Sync {
    /// Every family, each once: what a kit's font picker offers.
    fn families(&self) -> Vec<FontFamilyEntry>;
    /// The faces of the family `wanted` names (in any of its names, any case): every face when it
    /// asks for no weight and no slant, otherwise the nearest one.
    fn faces(&self, wanted: &FontUse) -> Vec<FontFace>;
}

/// Picks the faces of one family for `wanted`: all of them, or the one nearest its slant first
/// and then its weight (CSS font matching in short).
#[must_use]
pub fn nearest(faces: Vec<FontFace>, wanted: &FontUse) -> Vec<FontFace> {
    if wanted.weight.is_none() && wanted.italic.is_none() {
        return faces;
    }
    let weight = i32::from(wanted.weight.unwrap_or(400));
    faces
        .into_iter()
        .min_by_key(|face| (wanted.italic.is_some_and(|italic| italic != face.italic), (i32::from(face.weight) - weight).abs()))
        .into_iter()
        .collect()
}

/// The fonts installed on this machine, found once, the first time a kit asks, and those in folders
/// of the host's own ([`SystemFonts::with_folders`]).
#[derive(Default)]
pub struct SystemFonts {
    /// Whether the fonts installed on the machine are left out ([`SystemFonts::without_installed`]).
    folders_only: bool,
    installed: OnceLock<fontdb::Database>,
    folders: Vec<PathBuf>,
    /// The fonts in `folders`, as they were when last looked at.
    in_folders: Mutex<InFolders>,
}

/// The fonts of some folders, and the files they were read from.
#[derive(Default)]
struct InFolders {
    /// Whether the folders were looked at yet.
    looked: bool,
    files: BTreeSet<FontFile>,
    database: Arc<fontdb::Database>,
}

/// A font file in a folder: its path, its size and when it was last written.
type FontFile = (PathBuf, u64, Option<SystemTime>);

impl SystemFonts {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fonts installed on this machine and those in `folders`, which a program brings or gets
    /// itself: every TTF, OTF, TTC and OTC file there and in the folders inside. A face both have is
    /// taken from the folder. A font that comes into a folder later is lent from then on, without a
    /// new source: to a kit or a page that asks for its family for the first time.
    #[must_use]
    pub fn with_folders(folders: impl IntoIterator<Item = impl Into<PathBuf>>) -> Self {
        Self { folders: folders.into_iter().map(Into::into).collect(), ..Self::default() }
    }

    /// Without the fonts installed on this machine: those of the folders alone, so that a document is
    /// laid out the same on every machine that has them.
    #[must_use]
    pub fn without_installed(mut self) -> Self {
        self.folders_only = true;
        self
    }

    /// A source over the faces of `database` alone (a test's).
    #[must_use]
    pub fn with_database(database: fontdb::Database) -> Self {
        let source = Self::default();
        let _ = source.installed.set(database);
        source
    }

    fn installed(&self) -> Option<&fontdb::Database> {
        (!self.folders_only).then(|| {
            self.installed.get_or_init(|| {
                let mut database = fontdb::Database::new();
                database.load_system_fonts();
                database
            })
        })
    }

    /// The fonts in the folders, read the first time; `look` looks at the folders again, and reads
    /// their fonts again when a file came, went or changed since.
    fn in_folders(&self, look: bool) -> Arc<fontdb::Database> {
        let mut known = self.in_folders.lock().unwrap_or_else(PoisonError::into_inner);
        if look || !known.looked {
            known.looked = true;
            let files = font_files(&self.folders);
            if files != known.files {
                let mut database = fontdb::Database::new();
                for (path, ..) in &files {
                    // One that is no font, or not whole yet, has no face: it is read again once it changed.
                    let _ = database.load_font_file(path);
                }
                *known = InFolders { looked: true, files, database: Arc::new(database) };
            }
        }
        Arc::clone(&known.database)
    }

    /// Every face of the family `wanted` names, those of the folders first.
    fn every_face(&self, wanted: &FontUse, look: bool) -> Vec<FontFace> {
        let mut faces = faces_in(&self.in_folders(look), wanted);
        faces.extend(self.installed().into_iter().flat_map(|database| faces_in(database, wanted)));
        faces
    }
}

/// The font files in `folders` and in the folders inside them, each folder looked at once however many
/// links lead to it. One that is not there, or cannot be read, has none.
fn font_files(folders: &[PathBuf]) -> BTreeSet<FontFile> {
    let mut files = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut left = folders.to_vec();
    while let Some(folder) = left.pop() {
        let Ok(folder) = std::fs::canonicalize(folder) else { continue };
        if !seen.insert(folder.clone()) {
            continue;
        }
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            // The entry's own comes with it on Windows, where asking for each file's is slow; that of a
            // link is not of what it leads to.
            let own = entry.metadata();
            let Ok(metadata) = (if own.as_ref().is_ok_and(std::fs::Metadata::is_symlink) { std::fs::metadata(&path) } else { own }) else { continue };
            if metadata.is_dir() {
                left.push(path);
            } else if is_font_file(&path) {
                files.insert((path, metadata.len(), metadata.modified().ok()));
            }
        }
    }
    files
}

fn is_font_file(path: &Path) -> bool {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or_default();
    ["ttf", "otf", "ttc", "otc"].iter().any(|known| extension.eq_ignore_ascii_case(known))
}

/// A face's English family name (the first one fontdb lists) and its others, each of which
/// [`FontSource::faces`] finds it by.
fn names(face: &fontdb::FaceInfo) -> Option<(&str, Vec<&str>)> {
    let (english, _) = face.families.first()?;
    let others = face.families.iter().map(|(name, _)| name.as_str()).filter(|name| name != english);
    Some((english.as_str(), others.collect()))
}

/// Every face `database` has of the family `wanted` names.
fn faces_in(database: &fontdb::Database, wanted: &FontUse) -> Vec<FontFace> {
    database
        .faces()
        .filter(|face| face.families.iter().any(|(name, _)| name.eq_ignore_ascii_case(&wanted.font_family)))
        .filter_map(|face| {
            let path = match &face.source {
                fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => path.clone(),
                fontdb::Source::Binary(_) => return None,
            };
            Some(FontFace {
                path,
                font_family: names(face).map_or_else(|| wanted.font_family.clone(), |(english, _)| english.to_owned()),
                weight: face.weight.0,
                italic: face.style != fontdb::Style::Normal,
                index: face.index,
            })
        })
        .collect()
}

impl FontSource for SystemFonts {
    fn families(&self) -> Vec<FontFamilyEntry> {
        let mut seen: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
        let in_folders = self.in_folders(true);
        for face in in_folders.faces().chain(self.installed().into_iter().flat_map(fontdb::Database::faces)) {
            if let Some((english, others)) = names(face) {
                let listed = seen.entry(english.to_owned()).or_default();
                for name in others {
                    if !listed.iter().any(|known| known == name) {
                        listed.push(name.to_owned());
                    }
                }
            }
        }
        seen.into_iter().map(|(font_family, local_names)| FontFamilyEntry { font_family, local_names }).collect()
    }

    fn faces(&self, wanted: &FontUse) -> Vec<FontFace> {
        let mut faces = self.every_face(wanted, false);
        if faces.is_empty() {
            // Nobody has it: it may have come into a folder since.
            faces = self.every_face(wanted, true);
        }
        nearest(faces, wanted)
    }
}

/// A font file lent on a connection: a file of the machine, or one face cut out of a collection.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LentFile {
    path: PathBuf,
    cut: Option<Cut>,
}

impl LentFile {
    fn length(&self) -> std::io::Result<u64> {
        match &self.cut {
            Some(cut) => Ok(cut.length()),
            None => std::fs::metadata(&self.path).map(|metadata| metadata.len()),
        }
    }

    fn read(&self, offset: u64, length: u64) -> std::io::Result<Vec<u8>> {
        match &self.cut {
            Some(cut) => cut.read(&self.path, offset, length),
            None => read_range(&self.path, offset, length),
        }
    }
}

/// The font files `faces` are lent as, each with its face's index in it: the faces of a
/// collection cut out of it when all of them together are smaller than the file, which is lent
/// whole otherwise (its faces share tables, so many of them can be larger apart).
fn files_of(faces: Vec<FontFace>) -> Vec<(LentFile, FontFace)> {
    let mut cuts: Vec<Option<Cut>> = faces.iter().map(|face| Cut::of(&face.path, face.index)).collect();
    for (at, face) in faces.iter().enumerate() {
        let same = |other: &usize| faces.get(*other).is_some_and(|known| known.path == face.path);
        let apart: Option<u64> = (0..faces.len()).filter(same).map(|other| cuts.get(other)?.as_ref().map(Cut::length)).sum();
        let whole = std::fs::metadata(&face.path).map_or(0, |metadata| metadata.len());
        if apart.is_none_or(|apart| apart >= whole)
            && let Some(cut) = cuts.get_mut(at)
        {
            *cut = None;
        }
    }
    faces
        .into_iter()
        .zip(cuts)
        .map(|(face, cut)| {
            let index = if cut.is_some() { 0 } else { face.index };
            (LentFile { path: face.path.clone(), cut }, FontFace { index, ..face })
        })
        .collect()
}

/// One kit connection's `fonts` service: the font files lent on it, by id.
pub struct HostFonts {
    source: Arc<dyn FontSource>,
    lent: Mutex<Vec<LentFile>>,
}

impl HostFonts {
    #[must_use]
    pub fn new(source: Arc<dyn FontSource>) -> Self {
        Self { source, lent: Mutex::default() }
    }

    /// The id a lent file has on this connection: the same file always has the same id.
    fn lend(&self, file: LentFile) -> String {
        let mut lent = self.lent.lock().unwrap_or_else(PoisonError::into_inner);
        let at = lent.iter().position(|known| *known == file).unwrap_or_else(|| {
            lent.push(file);
            lent.len() - 1
        });
        format!("font{}", at + 1)
    }

    fn lent(&self, font: &str) -> Option<LentFile> {
        let at: usize = font.strip_prefix("font")?.parse().ok()?;
        self.lent.lock().unwrap_or_else(PoisonError::into_inner).get(at.checked_sub(1)?).cloned()
    }

    /// Answers `method` when it is one of `fonts.*`; `None` for any other method.
    pub fn serve(&self, method: &str, params: Value) -> Option<Result<Value, RpcError>> {
        let answer = match method {
            "fonts.list" => to_json(&self.list()),
            "fonts.match" => serde_json::from_value(params)
                .map_err(|error| RpcError::invalid_params(error.to_string()))
                .and_then(|params| to_json(&self.matched(&params))),
            "fonts.read" => self.read(params),
            _ => return None,
        };
        Some(answer)
    }

    /// Every family there is to lend.
    pub fn list(&self) -> FontsListResult {
        FontsListResult { font_families: self.source.families() }
    }

    /// The faces lent for what a document uses, each with the id its file is read by.
    pub fn matched(&self, uses: &FontsMatchParams) -> FontsMatchResult {
        let mut wanted: Vec<FontFace> = Vec::new();
        for face in uses.font_families.iter().flat_map(|family| self.source.faces(family)) {
            if !wanted.iter().any(|known| known.path == face.path && known.index == face.index) {
                wanted.push(face);
            }
        }
        let mut faces: Vec<LentFace> = Vec::new();
        for (file, face) in files_of(wanted) {
            let Ok(byte_length) = file.length() else { continue };
            faces.push(LentFace {
                font: self.lend(file),
                font_family: face.font_family,
                weight: face.weight,
                italic: face.italic,
                index: face.index,
                byte_length,
            });
        }
        FontsMatchResult { faces }
    }

    /// The whole font file lent as `font`; `None` when none was. For an editor page, whose engine
    /// takes a font whole.
    pub fn file(&self, font: &str) -> Option<std::io::Result<Vec<u8>>> {
        let file = self.lent(font)?;
        Some(file.length().and_then(|length| file.read(0, length)))
    }

    fn read(&self, params: Value) -> Result<Value, RpcError> {
        let params: FontsReadParams = serde_json::from_value(params).map_err(|error| RpcError::invalid_params(error.to_string()))?;
        let file = self
            .lent(&params.font)
            .ok_or_else(|| RpcError::kit_detail(ErrorReason::FileNotGranted, format!("`{}` is no font lent on this connection", params.font)))?;
        let bytes = file
            .read(params.offset, params.length.min(FILE_CHUNK as u64))
            .map_err(|error| RpcError::kit_detail(ErrorReason::IoError, format!("the font file: {}", error.kind())))?;
        Ok(serde_json::json!({ "data": base64::encode(&bytes) }))
    }
}

fn read_range(path: &std::path::Path, offset: u64, length: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(length).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn to_json(value: &impl serde::Serialize) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|error| RpcError::internal(error.to_string()))
}

/// A host service that also lends fonts: `inner`'s services plus `fonts`.
pub struct WithFonts {
    inner: Arc<dyn HostService>,
    fonts: HostFonts,
}

impl WithFonts {
    #[must_use]
    pub fn new(inner: Arc<dyn HostService>, source: Arc<dyn FontSource>) -> Self {
        Self { inner, fonts: HostFonts::new(source) }
    }
}

impl HostService for WithFonts {
    fn services(&self) -> Vec<String> {
        let mut services = self.inner.services();
        services.push(HOST_SERVICE_FONTS.to_owned());
        services
    }

    fn serve(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        if method.starts_with("fonts.") {
            return self.fonts.serve(method, params).unwrap_or_else(|| Err(RpcError::new(RpcError::METHOD_NOT_FOUND, method.to_owned())));
        }
        self.inner.serve(method, params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(path: &str, weight: u16, italic: bool) -> FontFace {
        FontFace { path: PathBuf::from(path), font_family: "Test Song".into(), weight, italic, index: 0 }
    }

    #[test]
    fn nearest_takes_every_face_or_the_closest_one() {
        let faces = vec![face("r", 400, false), face("b", 700, false), face("i", 400, true)];
        assert_eq!(nearest(faces.clone(), &FontUse { font_family: "Test Song".into(), weight: None, italic: None }).len(), 3);
        let bold = nearest(faces.clone(), &FontUse { font_family: "Test Song".into(), weight: Some(600), italic: Some(false) });
        assert_eq!(bold, vec![face("b", 700, false)]);
        let italic = nearest(faces, &FontUse { font_family: "Test Song".into(), weight: Some(700), italic: Some(true) });
        assert_eq!(italic, vec![face("i", 400, true)], "the slant comes before the weight");
    }

    struct OneFile(PathBuf);

    impl FontSource for OneFile {
        fn families(&self) -> Vec<FontFamilyEntry> {
            vec![FontFamilyEntry { font_family: "Test Song".into(), local_names: vec!["测试宋体".into()] }]
        }
        fn faces(&self, wanted: &FontUse) -> Vec<FontFace> {
            if wanted.font_family.eq_ignore_ascii_case("test song") {
                vec![FontFace { path: self.0.clone(), font_family: "Test Song".into(), weight: 400, italic: false, index: 0 }]
            } else {
                Vec::new()
            }
        }
    }

    #[test]
    fn a_lent_font_is_read_by_its_id_and_nothing_else_is() {
        let folder = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let path = folder.path().join("song.ttf");
        std::fs::write(&path, b"0123456789").unwrap_or_else(|error| panic!("{error}"));
        let fonts = HostFonts::new(Arc::new(OneFile(path)));
        let call = |method: &str, params: Value| fonts.serve(method, params).unwrap_or_else(|| panic!("{method} is a fonts method"));

        let list = call("fonts.list", serde_json::json!({})).unwrap_or_else(|error| panic!("{error:?}"));
        assert_eq!(list, serde_json::json!({ "fontFamilies": [{ "fontFamily": "Test Song", "localName": "测试宋体", "localNames": ["测试宋体"] }] }));

        assert_eq!(
            call("fonts.read", serde_json::json!({ "font": "font1", "offset": 0, "length": 4 })).map_err(|error| error.code).err(),
            Some(-32014),
            "nothing lent yet"
        );

        let matched = call("fonts.match", serde_json::json!({ "fontFamilies": [{ "fontFamily": "TEST SONG" }, { "fontFamily": "Nowhere" }] }))
            .unwrap_or_else(|error| panic!("{error:?}"));
        assert_eq!(
            matched,
            serde_json::json!({ "faces": [{ "font": "font1", "fontFamily": "Test Song", "weight": 400, "italic": false, "index": 0, "byteLength": 10 }] })
        );
        let read = call("fonts.read", serde_json::json!({ "font": "font1", "offset": 2, "length": 3 })).unwrap_or_else(|error| panic!("{error:?}"));
        assert_eq!(read["data"], base64::encode(b"234"));
        assert!(call("fonts.read", serde_json::json!({ "font": "../song.ttf", "offset": 0, "length": 3 })).is_err(), "never a path");
        assert!(fonts.serve("storage.read", Value::Null).is_none());
    }

    /// A font that gives its family a traditional and a simplified Chinese name, as the system's
    /// Songti does, is in the list by both: the list held the first alone, and a kit that looked the
    /// other up in it said the font was not installed, while `fonts.match` lent it.
    #[test]
    fn a_family_is_listed_by_every_name_its_font_gives_it() {
        use kition_fontbook::testing::TestFont;
        use kition_fontbook::{Family, Fontbook};
        let folder = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let mut database = fontdb::Database::new();
        let song = |style: &str, weight| TestFont::new("Songti SC").style(style, weight, false).named_in(0x0404, "宋體-簡").named("宋体-简");
        for (name, font) in [("regular.ttf", song("Regular", 400)), ("bold.ttf", song("Bold", 700)), ("lora.ttf", TestFont::new("Lora"))] {
            let path = folder.path().join(name);
            std::fs::write(&path, font.build()).unwrap_or_else(|error| panic!("{error}"));
            database.load_font_file(&path).unwrap_or_else(|error| panic!("{error}"));
        }
        let fonts = HostFonts::new(Arc::new(SystemFonts::with_database(database)));

        let list = fonts.serve("fonts.list", serde_json::json!({})).and_then(Result::ok).unwrap_or_else(|| panic!("fonts.list answers"));
        assert_eq!(list["fontFamilies"][0], serde_json::json!({ "fontFamily": "Lora" }), "no other name, no member");
        let mut names: Vec<&str> = list["fontFamilies"][1]["localNames"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        names.sort_unstable();
        assert_eq!((names, list["fontFamilies"].as_array().map(Vec::len)), (vec!["宋体-简", "宋體-簡"], Some(2)), "{list}");

        // What a kit asks of the list and what the host lends agree on every name.
        let book = Fontbook::new();
        book.set_lendable(
            fonts.list().font_families.into_iter().map(|entry| Family { name: entry.font_family, local_names: entry.local_names }).collect(),
        );
        for name in ["Songti SC", "宋體-簡", "宋体-简", "songti sc"] {
            assert!(book.can_lend(name), "{name}");
            let lent = fonts.matched(&FontsMatchParams { font_families: vec![FontUse { font_family: name.into(), weight: None, italic: None }] });
            assert_eq!(lent.faces.len(), 2, "{name}");
        }
        assert!(!book.can_lend("宋体"));
    }

    /// The faces of one collection, at the weights 300, 400 and 700.
    struct Collection(PathBuf);

    impl FontSource for Collection {
        fn families(&self) -> Vec<FontFamilyEntry> {
            Vec::new()
        }
        fn faces(&self, wanted: &FontUse) -> Vec<FontFace> {
            let face = |weight: u16, index: u32| FontFace { path: self.0.clone(), font_family: "Song".into(), weight, italic: false, index };
            nearest(vec![face(300, 0), face(400, 1), face(700, 2)], wanted)
        }
    }

    /// Every byte of a lent font, asked for in reads of `chunk`.
    fn read_whole(fonts: &HostFonts, face: &Value, chunk: u64) -> Vec<u8> {
        let length = face["byteLength"].as_u64().unwrap_or(0);
        let mut bytes = Vec::new();
        while (bytes.len() as u64) < length {
            let params = serde_json::json!({ "font": face["font"], "offset": bytes.len(), "length": chunk });
            let read = fonts.serve("fonts.read", params).and_then(Result::ok).unwrap_or_else(|| panic!("a lent font is read"));
            let part = base64::decode(read["data"].as_str().unwrap_or_default()).unwrap_or_default();
            assert!(!part.is_empty(), "the read got nothing at {} of {length}", bytes.len());
            bytes.extend(part);
        }
        bytes
    }

    #[test]
    fn one_face_of_a_collection_is_lent_as_a_font_of_its_own() {
        use kition_fontbook::testing::{TestFont, collection};
        let folder = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let path = folder.path().join("song.ttc");
        let faces =
            [TestFont::new("Song").style("Light", 300, false), TestFont::new("Song").chars("中"), TestFont::new("Song").style("Bold", 700, false)];
        let file = collection(&faces);
        std::fs::write(&path, &file).unwrap_or_else(|error| panic!("{error}"));
        let fonts = HostFonts::new(Arc::new(Collection(path)));
        let ask = |uses: Value| {
            let answer = fonts.serve("fonts.match", serde_json::json!({ "fontFamilies": uses })).and_then(Result::ok);
            answer.and_then(|answer| answer["faces"].as_array().cloned()).unwrap_or_else(|| panic!("fonts.match answers"))
        };

        let regular = ask(serde_json::json!([{ "fontFamily": "Song", "weight": 400 }]));
        assert_eq!(regular.len(), 1);
        assert_eq!((&regular[0]["index"], &regular[0]["weight"]), (&serde_json::json!(0), &serde_json::json!(400)));
        for chunk in [7, 1 << 20] {
            let cut = read_whole(&fonts, &regular[0], chunk);
            assert!(cut.len() < file.len() / 2, "{} of {} bytes", cut.len(), file.len());
            assert_eq!(cut, faces[1].build(), "the face is the font it was put in the collection as");
            assert!(ttf_parser::Face::parse(&cut, 0).ok().and_then(|face| face.glyph_index('中')).is_some());
        }
        assert_eq!(ask(serde_json::json!([{ "fontFamily": "Song", "weight": 400 }]))[0]["font"], regular[0]["font"], "the same face has the same id");

        // Every face: apart they are no smaller than the file, so it is lent whole, once.
        let all = ask(serde_json::json!([{ "fontFamily": "Song" }]));
        assert_eq!(all.iter().map(|face| face["index"].as_u64().unwrap_or(9)).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(all.iter().all(|face| face["font"] == all[0]["font"]) && all[0]["font"] != regular[0]["font"]);
        assert_eq!(read_whole(&fonts, &all[0], 1 << 20), file);
    }

    /// What `source` lends for `family` at `weight`: each face's file name and weight.
    fn lent_for(source: &SystemFonts, family: &str, weight: Option<u16>) -> Vec<(String, u16)> {
        let wanted = FontUse { font_family: family.into(), weight, italic: None };
        let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        source.faces(&wanted).iter().map(|face| (name(&face.path), face.weight)).collect()
    }

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap_or(path)).unwrap_or_else(|error| panic!("{error}"));
        std::fs::write(path, bytes).unwrap_or_else(|error| panic!("{error}"));
    }

    #[test]
    fn the_fonts_of_a_folder_are_lent_by_any_of_their_names() {
        use kition_fontbook::testing::{TestFont, collection};
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let (first, second) = (root.path().join("first"), root.path().join("second"));
        write(&first.join("title.ttf"), &TestFont::new("Folder Title").named("文件夹标题").build());
        write(
            &first.join("inside/again/Body.TTC"),
            &collection(&[TestFont::new("Folder Body"), TestFont::new("Folder Body").style("Bold", 700, false)]),
        );
        write(&second.join("other.otf"), &TestFont::new("Folder Other").build());
        write(&second.join("readme.txt"), &TestFont::new("Folder Text").build());
        write(&second.join("broken.ttf"), b"no font");
        let folders = [first, second, root.path().join("nowhere")];

        let source = SystemFonts::with_folders(&folders).without_installed();
        let families: Vec<_> = source.families().into_iter().map(|entry| (entry.font_family, entry.local_names)).collect();
        let expected = [("Folder Body", vec![]), ("Folder Other", vec![]), ("Folder Title", vec!["文件夹标题"])];
        assert_eq!(families, expected.map(|(family, others)| (family.to_owned(), others.into_iter().map(str::to_owned).collect::<Vec<_>>())));
        assert_eq!(lent_for(&source, "文件夹标题", None), [("title.ttf".to_owned(), 400)]);
        assert_eq!(lent_for(&source, "folder body", Some(600)), [("Body.TTC".to_owned(), 700)]);
        assert_eq!(lent_for(&source, "Folder Text", None), [], "a font by its extension");

        // With the installed fonts, those of the folders are there as well.
        assert_eq!(lent_for(&SystemFonts::with_folders(&folders), "Folder Title", None), [("title.ttf".to_owned(), 400)]);
        assert_eq!(SystemFonts::new().without_installed().families(), [], "neither");
    }

    #[test]
    fn a_face_the_folder_and_the_machine_have_is_the_folders() {
        use kition_fontbook::testing::TestFont;
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        write(&root.path().join("mine/regular.ttf"), &TestFont::new("Folder Song").build());
        write(&root.path().join("machine/installed.ttf"), &TestFont::new("Folder Song").build());
        write(&root.path().join("machine/bold.ttf"), &TestFont::new("Folder Song").style("Bold", 700, false).build());
        let mut machine = fontdb::Database::new();
        machine.load_fonts_dir(root.path().join("machine"));
        let source = SystemFonts::with_folders([root.path().join("mine")]);
        let _ = source.installed.set(machine);
        assert_eq!(lent_for(&source, "Folder Song", Some(400)), [("regular.ttf".to_owned(), 400)]);
        assert_eq!(lent_for(&source, "Folder Song", Some(700)), [("bold.ttf".to_owned(), 700)], "what the folder has not is the machine's");
    }

    #[test]
    fn a_font_that_comes_into_a_folder_is_lent_without_a_new_source() {
        use kition_fontbook::testing::TestFont;
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let folder = root.path().join("fonts");
        let source = SystemFonts::with_folders([&folder]).without_installed();
        assert_eq!(lent_for(&source, "Folder Late", None), [], "not even the folder is there");

        let font = TestFont::new("Folder Late").build();
        let path = folder.join("late.ttf");
        write(&path, &font[..font.len() / 2]);
        assert_eq!(lent_for(&source, "Folder Late", None), [], "half of it came");
        write(&path, &font);
        assert_eq!(lent_for(&source, "Folder Late", None), [("late.ttf".to_owned(), 400)]);

        std::fs::remove_file(&path).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(source.families(), [], "one that went is not offered");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_links_to_itself_is_looked_at_once() {
        use kition_fontbook::testing::TestFont;
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        write(&root.path().join("loop.ttf"), &TestFont::new("Folder Loop").build());
        std::os::unix::fs::symlink(root.path(), root.path().join("again")).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(lent_for(&SystemFonts::with_folders([root.path()]).without_installed(), "Folder Loop", None).len(), 1);
    }

    #[test]
    fn a_damaged_collection_is_lent_as_it_is() {
        let folder = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        for (name, bytes) in [
            ("count.ttc", b"ttcf\0\x01\0\0\xff\xff\xff\xff\xff\xff\xff\xff".to_vec()),
            ("short.ttc", b"ttcf\0\x01\0\0\0\0\0\x03".to_vec()),
            (
                "directory.ttc",
                [b"ttcf\0\x01\0\0\0\0\0\x01\0\0\0\x10".to_vec(), b"\0\x01\0\0\0\x01\0\0\0\0\0\0glyf\0\0\0\0\xff\xff\xff\0\xff\xff\xff\xff".to_vec()]
                    .concat(),
            ),
        ] {
            let path = folder.path().join(name);
            std::fs::write(&path, &bytes).unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(Cut::of(&path, 0), None, "{name}");
            let fonts = HostFonts::new(Arc::new(OneFile(path)));
            let answer = fonts.serve("fonts.match", serde_json::json!({ "fontFamilies": [{ "fontFamily": "Test Song" }] })).and_then(Result::ok);
            assert_eq!(answer.map(|answer| answer["faces"][0]["byteLength"].clone()), Some(serde_json::json!(bytes.len())), "{name}");
        }
    }
}
