// Copied from kition-sdk crates/kition-kit-host/src/fonts.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The host's `fonts` service (Kit Process Protocol section 5.1a, engine contract E9b): the fonts
//! installed where the host runs, lent to a kit that never reads a font folder itself (E22).
//!
//! A [`FontSource`] says which families there are and which faces match a family a document uses;
//! [`HostFonts`] answers a kit's `fonts.list`, `fonts.match` and `fonts.read`, naming each lent
//! font file by an id of its own and never by its path, and reading only files it lent on this
//! connection. [`SystemFonts`] is the source a host on a person's machine uses; a host that lends
//! nothing (a server, the conformance checks, CI) does not list `fonts` at all.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use kition_kit_process_protocol::types::{
    FILE_CHUNK, FontFamilyEntry, FontUse, FontsListResult, FontsMatchParams, FontsMatchResult, FontsReadParams, LentFace,
};
use kition_kit_process_protocol::{ErrorReason, HOST_SERVICE_FONTS, RpcError, base64};
use serde_json::Value;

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

/// The fonts installed on this machine, found once, the first time a kit asks.
#[derive(Default)]
pub struct SystemFonts {
    database: OnceLock<fontdb::Database>,
}

impl SystemFonts {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A source over the faces of `database` alone (a test's, or a host's own font folders).
    #[must_use]
    pub fn with_database(database: fontdb::Database) -> Self {
        let source = Self::default();
        let _ = source.database.set(database);
        source
    }

    fn database(&self) -> &fontdb::Database {
        self.database.get_or_init(|| {
            let mut database = fontdb::Database::new();
            database.load_system_fonts();
            database
        })
    }
}

/// A face's English family name (the first one fontdb lists) and a name in another language, if
/// the font has one.
fn names(face: &fontdb::FaceInfo) -> Option<(&str, Option<&str>)> {
    let (english, _) = face.families.first()?;
    let local = face.families.iter().find(|(name, language)| *language != fontdb::Language::English_UnitedStates && name != english);
    Some((english.as_str(), local.map(|(name, _)| name.as_str())))
}

impl FontSource for SystemFonts {
    fn families(&self) -> Vec<FontFamilyEntry> {
        let mut seen = std::collections::BTreeMap::new();
        for face in self.database().faces() {
            if let Some((english, local)) = names(face) {
                let entry = seen.entry(english.to_owned()).or_insert(None);
                if entry.is_none() {
                    *entry = local.map(str::to_owned);
                }
            }
        }
        seen.into_iter().map(|(font_family, local_name)| FontFamilyEntry { font_family, local_name }).collect()
    }

    fn faces(&self, wanted: &FontUse) -> Vec<FontFace> {
        let faces = self
            .database()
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
            .collect();
        nearest(faces, wanted)
    }
}

/// One kit connection's `fonts` service: the font files lent on it, by id.
pub struct HostFonts {
    source: Arc<dyn FontSource>,
    lent: Mutex<Vec<PathBuf>>,
}

impl HostFonts {
    #[must_use]
    pub fn new(source: Arc<dyn FontSource>) -> Self {
        Self { source, lent: Mutex::default() }
    }

    /// The id a lent file has on this connection: the same file always has the same id.
    fn lend(&self, path: PathBuf) -> String {
        let mut lent = self.lent.lock().unwrap_or_else(PoisonError::into_inner);
        let at = lent.iter().position(|known| *known == path).unwrap_or_else(|| {
            lent.push(path);
            lent.len() - 1
        });
        format!("font{}", at + 1)
    }

    fn lent(&self, font: &str) -> Option<PathBuf> {
        let at: usize = font.strip_prefix("font")?.parse().ok()?;
        self.lent.lock().unwrap_or_else(PoisonError::into_inner).get(at.checked_sub(1)?).cloned()
    }

    /// Answers `method` when it is one of `fonts.*`; `None` for any other method.
    pub fn serve(&self, method: &str, params: Value) -> Option<Result<Value, RpcError>> {
        let answer = match method {
            "fonts.list" => to_json(&FontsListResult { font_families: self.source.families() }),
            "fonts.match" => self.match_fonts(params),
            "fonts.read" => self.read(params),
            _ => return None,
        };
        Some(answer)
    }

    fn match_fonts(&self, params: Value) -> Result<Value, RpcError> {
        let params: FontsMatchParams = serde_json::from_value(params).map_err(|error| RpcError::invalid_params(error.to_string()))?;
        let mut faces: Vec<LentFace> = Vec::new();
        for wanted in &params.font_families {
            for face in self.source.faces(wanted) {
                let Ok(metadata) = std::fs::metadata(&face.path) else { continue };
                let font = self.lend(face.path);
                if faces.iter().any(|known| known.font == font && known.index == face.index) {
                    continue;
                }
                faces.push(LentFace {
                    font,
                    font_family: face.font_family,
                    weight: face.weight,
                    italic: face.italic,
                    index: face.index,
                    byte_length: metadata.len(),
                });
            }
        }
        to_json(&FontsMatchResult { faces })
    }

    fn read(&self, params: Value) -> Result<Value, RpcError> {
        let params: FontsReadParams = serde_json::from_value(params).map_err(|error| RpcError::invalid_params(error.to_string()))?;
        let path = self
            .lent(&params.font)
            .ok_or_else(|| RpcError::kit_detail(ErrorReason::FileNotGranted, format!("`{}` is no font lent on this connection", params.font)))?;
        let bytes = read_range(&path, params.offset, params.length.min(FILE_CHUNK as u64))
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
            vec![FontFamilyEntry { font_family: "Test Song".into(), local_name: Some("测试宋体".into()) }]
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
        assert_eq!(list, serde_json::json!({ "fontFamilies": [{ "fontFamily": "Test Song", "localName": "测试宋体" }] }));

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
}
