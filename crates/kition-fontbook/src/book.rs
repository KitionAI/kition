// Copied from kition-sdk crates/kition-fontbook/src/book.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The faces of a process and which one a family's text is drawn with.

use std::sync::{Arc, PoisonError, RwLock};

use crate::Face;
use crate::face::Traits;
use crate::packaged::{Package, PackagedFont};

/// A family the host can lend: its name, and its name in another language when the font has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family {
    pub name: String,
    pub local_name: Option<String>,
}

/// The face text of a family is drawn with, and what the face lacks of the style asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub face: &'static Face,
    /// The weight to set a variable face to; `None` for any other face.
    pub weight: Option<u16>,
    /// Bold was asked for and the family has no bold face: draw the outlines bolder.
    pub embolden: bool,
    /// Italic was asked for and the family has no italic face: slant the outlines.
    pub slant: bool,
}

/// The faces an engine draws with ([the crate](crate)), for every document of the process. Faces
/// are only added, so one handed out stays valid.
#[derive(Default)]
pub struct Fontbook {
    faces: RwLock<Vec<&'static Face>>,
    lendable: RwLock<Vec<Family>>,
    package: RwLock<Package>,
    reader: RwLock<Option<Reader>>,
}

/// Reads a font file of the kit's package by its name.
type Reader = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// A face the kit ships: one it has, or one whose file is still to come.
#[derive(Clone, Copy)]
enum Shipped {
    Face(&'static Face),
    ToCome(usize, &'static PackagedFont),
}

/// How far a face is from the style asked for, nearest first: normal width, the slant, the weight;
/// of two as near, the one further on the side asked for: bolder for bold, lighter otherwise.
fn distance(other_width: bool, face_italic: bool, nearest: u16, weight: u16, italic: bool) -> (bool, bool, u16, bool) {
    let wrong_side = if weight >= BOLD { nearest < weight } else { nearest > weight };
    (other_width, face_italic != italic, nearest.abs_diff(weight), wrong_side)
}

impl Shipped {
    fn is_named(self, family: &str) -> bool {
        match self {
            Self::Face(face) => face.is_named(family),
            Self::ToCome(_, font) => font.is_named(family),
        }
    }

    fn covers(self, c: char) -> bool {
        match self {
            Self::Face(face) => face.covers(c),
            Self::ToCome(_, font) => font.covers(c),
        }
    }

    fn distance(self, weight: u16, italic: bool) -> (bool, bool, u16, bool) {
        match self {
            Self::Face(face) => distance(face.is_other_width(), face.is_italic(), face.nearest_weight(weight), weight, italic),
            Self::ToCome(_, font) => distance(font.other_width, font.italic, font.nearest_weight(weight), weight, italic),
        }
    }
}

/// The lightest weight that counts as bold.
const BOLD: u16 = 600;

/// A font file holds at most a few dozen faces; a damaged count is not followed further.
const MAX_FACES: u32 = 256;

/// How many faces the font file `data` holds: one, or as many as a collection lists; none when a
/// collection is too short for its own list, which the parser must not be given.
fn count_of(data: &[u8]) -> u32 {
    if !data.starts_with(b"ttcf") {
        return 1;
    }
    let count = data.get(8..12).and_then(|count| count.try_into().ok()).map_or(0, u32::from_be_bytes);
    let listed = usize::try_from(count).ok().and_then(|count| count.checked_mul(4)?.checked_add(12));
    if listed.is_some_and(|end| end <= data.len()) { count.min(MAX_FACES) } else { 0 }
}

/// The indices of the faces of `data`: those of `wanted` it has, every one when `wanted` is empty.
fn indices_of(data: &[u8], wanted: &[u32]) -> Vec<u32> {
    (0..count_of(data)).filter(|index| wanted.is_empty() || wanted.contains(index)).collect()
}

impl Fontbook {
    #[must_use]
    pub const fn new() -> Self {
        Self { faces: RwLock::new(Vec::new()), lendable: RwLock::new(Vec::new()), package: RwLock::new(Package::new(&[])), reader: RwLock::new(None) }
    }

    /// The fonts of the kit's package, which it reads when a text needs them: [`Fontbook::find`]
    /// and [`Fontbook::shipped_for`] choose among them as if they were here, after the faces of
    /// [`Fontbook::ship`], and note the files to read ([`Fontbook::wanted`]).
    pub fn package(&self, fonts: &'static [&'static PackagedFont]) {
        *self.package.write().unwrap_or_else(PoisonError::into_inner) = Package::new(fonts);
    }

    /// How this process reads the files of the package while the engine runs
    /// (`KitDocument::read_package_resources`): a file is read when a text first needs it, and none is
    /// ever [`wanted`](Self::wanted).
    pub fn read_with(&self, read: Reader) {
        *self.reader.write().unwrap_or_else(PoisonError::into_inner) = Some(read);
    }

    /// The files of the kit's package that the texts looked up so far need and the book has not got
    /// (`KitDocument::package_resources`).
    #[must_use]
    pub fn wanted(&self) -> Vec<&'static str> {
        self.package.read().unwrap_or_else(PoisonError::into_inner).wanted()
    }

    /// Adds a file of the kit's package (`KitDocument::add_package_resource`), and does not want it any
    /// more; one that is no font (an empty one, for a file that could not be read) leaves its
    /// texts to the other faces. Answers how many faces it added.
    pub fn unpack(&self, file: &str, bytes: Vec<u8>) -> usize {
        let Some(at) = self.package.write().unwrap_or_else(PoisonError::into_inner).settle(file) else { return 0 };
        if ttf_parser::Face::parse(&bytes, 0).ok().and_then(|font| Traits::of(&font)).is_none() {
            return 0;
        }
        let data: &'static [u8] = Box::leak(bytes.into_boxed_slice());
        self.add(Face::parse(data, 0, false).map(|face| face.packaged(at)).into_iter().collect())
    }

    /// Adds the faces of font files the host lent, each file with the indices of its faces to add
    /// (every one when it lists none), all at once: a lookup sees the whole batch or none of it. A
    /// face lent before is skipped. Answers how many faces it added.
    pub fn lend(&self, files: Vec<(Vec<u8>, Vec<u32>)>) -> usize {
        let known = self.faces();
        let mut new: Vec<Face> = Vec::new();
        for (bytes, wanted) in files {
            // Read before the file is kept for good: a face the book has needs no second copy of it.
            let is_new = |index: &u32| {
                let Some(traits) = ttf_parser::Face::parse(&bytes, *index).ok().and_then(|font| Traits::of(&font)) else { return false };
                !known.iter().any(|face| face.is_lent() && *face.traits() == traits) && !new.iter().any(|face| *face.traits() == traits)
            };
            let indices: Vec<u32> = indices_of(&bytes, &wanted).into_iter().filter(is_new).collect();
            if indices.is_empty() {
                continue;
            }
            let data = known.iter().find(|face| face.data() == bytes.as_slice()).map(|face| face.data());
            let data = data.unwrap_or_else(|| Box::leak(bytes.into_boxed_slice()));
            new.extend(indices.into_iter().filter_map(|index| Face::parse(data, index, true)));
        }
        let added = self.add(new);
        if added > 0 {
            // A text may be drawn with one of them instead of with a font still to come.
            self.package.write().unwrap_or_else(PoisonError::into_inner).forget_wanted();
        }
        added
    }

    /// Adds the faces of font files the kit ships, compiled in or read from its own package, all at
    /// once. The order they are added in is the order [`Fontbook::shipped_for`] tries them in. A face
    /// shipped before is skipped. Answers how many faces it added.
    pub fn ship(&self, files: &[&'static [u8]]) -> usize {
        let faces = |data: &'static [u8]| indices_of(data, &[]).into_iter().filter_map(move |index| Face::parse(data, index, false));
        self.add(files.iter().flat_map(|data| faces(data)).collect())
    }

    fn add(&self, new: Vec<Face>) -> usize {
        let mut faces = self.faces.write().unwrap_or_else(PoisonError::into_inner);
        let before = faces.len();
        for face in new {
            if !faces.iter().any(|known| known.is_lent() == face.is_lent() && known.traits() == face.traits()) {
                faces.push(Box::leak(Box::new(face)));
            }
        }
        faces.len() - before
    }

    /// Every face, in the order added.
    #[must_use]
    pub fn faces(&self) -> Vec<&'static Face> {
        self.faces.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The faces the kit ships in the order they are tried in, whichever came first: those of
    /// [`Fontbook::ship`], then the package's.
    fn shipped(&self) -> Vec<Shipped> {
        let faces: Vec<&'static Face> = self.faces().into_iter().filter(|face| !face.is_lent()).collect();
        let package = self.package.read().unwrap_or_else(PoisonError::into_inner);
        let compiled_in = faces.iter().filter(|face| face.place().is_none()).map(|face| Shipped::Face(face));
        let packaged = package.fonts().flat_map(|(at, font, to_come)| {
            let here = faces.iter().filter(move |face| face.place() == Some(at)).map(|face| Shipped::Face(face));
            here.chain(to_come.then_some(Shipped::ToCome(at, font)))
        });
        compiled_in.chain(packaged).collect()
    }

    /// A text needs the font `font` at `at` of the package. Answers whether it was read right away
    /// (or found unreadable): the lookup is then made again.
    fn want(&self, at: usize, font: &PackagedFont) -> bool {
        let read = self.reader.read().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(read) = read {
            self.unpack(font.file, read(font.file).unwrap_or_default());
            return true;
        }
        self.package.write().unwrap_or_else(PoisonError::into_inner).want(at);
        false
    }

    /// Whether text of `family` has a face of its own: a lent or a shipped one, or one of the
    /// package whose file is still to come.
    #[must_use]
    pub fn has(&self, family: &str) -> bool {
        self.faces().iter().any(|face| face.is_named(family)) || self.shipped().into_iter().any(|face| face.is_named(family))
    }

    /// The face text of `family` is drawn with at `weight` (400 regular, 700 bold), upright or
    /// `italic`: a lent face of that name before a shipped one, then the nearest style (normal
    /// width, the slant, the weight). `None` when no face has the name: the kit draws the text in
    /// the face it stands in for the family with, and says so (`<kit>.font-substituted`).
    ///
    /// When the nearest is a font of the package whose file is still to come, the file is wanted
    /// from here on, and the answer is the nearest of the faces that are here, for the moment.
    #[must_use]
    pub fn find(&self, family: &str, weight: u16, italic: bool) -> Option<Found> {
        let nearest = |faces: Vec<Shipped>| faces.into_iter().min_by_key(|face| face.distance(weight, italic));
        let lent: Vec<Shipped> = self.faces().into_iter().filter(|face| face.is_lent() && face.is_named(family)).map(Shipped::Face).collect();
        let named = if lent.is_empty() { self.shipped().into_iter().filter(|face| face.is_named(family)).collect() } else { lent };
        let here = || named.iter().copied().filter(|face| matches!(face, Shipped::Face(_))).collect();
        let face = match nearest(named.clone())? {
            Shipped::Face(face) => face,
            Shipped::ToCome(at, font) => {
                if self.want(at, font) {
                    return self.find(family, weight, italic);
                }
                let Some(Shipped::Face(face)) = nearest(here()) else { return None };
                face
            }
        };
        let nearest = face.nearest_weight(weight);
        Some(Found { face, weight: face.weights().map(|_| nearest), embolden: weight >= BOLD && nearest < BOLD, slant: italic && !face.is_italic() })
    }

    /// The first face the kit ships that draws `c`, for text whose own family does not. When that
    /// is a font of the package whose file is still to come, the file is wanted from here on, and
    /// the answer is the first of the faces that are here, for the moment.
    #[must_use]
    pub fn shipped_for(&self, c: char) -> Option<&'static Face> {
        let mut covering = self.shipped().into_iter().filter(|face| face.covers(c));
        match covering.next()? {
            Shipped::Face(face) => Some(face),
            Shipped::ToCome(at, font) => {
                if self.want(at, font) {
                    return self.shipped_for(c);
                }
                covering.find_map(|face| if let Shipped::Face(face) = face { Some(face) } else { None })
            }
        }
    }

    /// Sets the families the host can lend (`KitDocument::set_font_families`).
    pub fn set_lendable(&self, families: Vec<Family>) {
        *self.lendable.write().unwrap_or_else(PoisonError::into_inner) = families;
    }

    /// The families the host can lend, which a font picker offers beside the kit's own.
    #[must_use]
    pub fn lendable(&self) -> Vec<Family> {
        self.lendable.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether the host can lend `family`, by either of the names it listed.
    #[must_use]
    pub fn can_lend(&self, family: &str) -> bool {
        let wanted = family.trim().to_lowercase();
        let lendable = self.lendable.read().unwrap_or_else(PoisonError::into_inner);
        lendable
            .iter()
            .any(|family| family.name.to_lowercase() == wanted || family.local_name.as_ref().is_some_and(|name| name.to_lowercase() == wanted))
    }
}
