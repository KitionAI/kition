// Copied from kition-sdk crates/kition-office-core/src/merge.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! One XML part of an Office file, written again with only what changed in it.
//!
//! There are three writings of the part: the file's own, the kit's of the document as it was read
//! (`base`) and the kit's of the document as it is (`now`). [`merge`] takes from `now` what differs
//! between the last two and leaves everything else as the file has it: its attributes, its order,
//! what the kit has no place for.
//!
//! The kit's two writings are of one hand, so they are compared word for word. The file's is not:
//! another program splits its runs and orders its properties another way. What of it stands for
//! which element of `base` is found by the words in it, or by what tells the elements apart.
//!
//! What the elements of a format are is said by its [`Grammar`]. An element it does not name is
//! taken as a whole: the file's where nothing in it changed, else the kit's.
//!
//! Whenever something does not fit, there is no merged part ([`Odd`]) and the kit's own writing
//! stands.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use crate::original::well_formed;

/// Deepest nesting followed; what is deeper is taken as a whole.
const MAX_DEPTH: usize = 120;
/// Of how many signs side by side it is looked up which is which, where some came or went.
const MAX_BESIDE: usize = 100;
/// How far below an element what tells it from others is looked for: the number of a shape is in its
/// first child, that of an anchored one is in the child of a child of what a choice of forms holds.
const MAX_IDENTITY: usize = 5;
/// How many children may be new and gone before two lists are compared by what they have once.
const MAX_EDITS: usize = 1500;
/// Most pairs of children compared with each other for the most alike.
const MAX_PAIRS: usize = 40_000;
/// How much of what only the file knows may be written again for the pieces of what was split: this,
/// and as often what the file and the kit's writing have together.
const MAX_COPIES: (usize, usize) = (1 << 20, 4);

/// What is among the words and no letter is this and more.
const SIGN: u32 = 0x8000_0000;

/// The attribute with the prefixes of namespaces a reader may pass over, as the kits write it.
const IGNORABLE: &str = "mc:Ignorable";

/// The attributes of its namespace that say what a reader does with elements it does not know.
const COMPATIBILITY: [&str; 4] = ["Ignorable", "PreserveAttributes", "PreserveElements", "ProcessContent"];

/// The relationships of a part: what each id leads to, in words that are the same where it leads to
/// the same. An id that is not there leads nowhere.
pub type Leads = BTreeMap<String, String>;

/// A part the file has its own way but for what changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Merged {
    pub text: String,
    /// The relationships it needs beside those of the file: the new id, and the id in `now`.
    pub new: BTreeMap<String, String>,
}

/// Why there is no merged part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Odd {
    /// One of the three is not well-formed, or the file's is not in UTF-8.
    Unreadable,
    /// The file has another root element, or one the grammar does not name.
    Root,
    /// The file calls a namespace otherwise than the kit does.
    Namespaces,
    /// The words of the merged part are not those of `now`.
    Words,
    /// A prefix without a namespace where it would stand, one attribute under two prefixes, or the id
    /// of a relationship with escapes in it.
    Names,
    /// A range would begin and not end, or the other way round.
    Halves,
    /// What the file knows of a few elements would be written for too many.
    Size,
    /// Children that stand in the order of an attribute do not: one has none, or two have the same.
    Order,
    /// Something in the merged part would point at what was taken out.
    Gone,
}

/// How long an element is that is looked into without asking first whether it changed at all: its
/// children are asked anyway.
const LONG: usize = 1 << 14;

/// The hash of names and words, of which a part has a great many short ones.
#[derive(Clone, Default)]
struct Quick(u64);

impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        for eight in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..eight.len()].copy_from_slice(eight);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    fn write_u8(&mut self, byte: u8) {
        self.write_u64(byte.into());
    }
    fn write_u32(&mut self, word: u32) {
        self.write_u64(word.into());
    }
    fn write_u64(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(23) ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    fn finish(&self) -> u64 {
        let own = (self.0 ^ (self.0 >> 32)).wrapping_mul(0xD6E8_FEB8_6659_FD93);
        own ^ (own >> 32)
    }
}

/// How the children of an element are merged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Kind {
    /// Not at all: the element is the file's or the kit's.
    #[default]
    Whole,
    /// One after the other: paragraphs, runs, rows.
    List,
    /// Each by its name and its keys: properties, styles.
    Props,
    /// Each by this attribute, in whose order they stand: the rows of a sheet.
    Sorted(&'static str),
    /// They are one value, the kit's; the attributes are merged.
    Value,
}

/// How an element counts among the words of a part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Words {
    /// By what is in it.
    #[default]
    Inside,
    /// Its text is words.
    Text,
    /// As one sign, whatever is in it: a picture, a formula.
    Object,
    /// Not at all: properties.
    Silent,
}

/// What a grammar says of one element.
#[derive(Clone, Debug, Default)]
struct Says {
    kind: Kind,
    words: Words,
    /// A sign stands before what is in it, with the value of this attribute where it names one.
    sign: Option<&'static str>,
    /// It is the sign of the element of this name.
    like: Option<&'static str>,
    /// A sign stands after what is in it.
    ends: bool,
    /// There is one of it at most among its siblings.
    single: bool,
    /// It stands after all its siblings.
    last: bool,
    /// It says something by being there, and goes with all that is in it.
    goes: bool,
    /// The child that makes what has these properties another thing.
    turns: Option<&'static str>,
    /// Attributes whose values say nothing (a number that is only unlike the others).
    volatile: Vec<&'static str>,
    /// What tells it from others of its name: an attribute, of the element itself or of the first
    /// element of this name in it.
    identity: Option<(&'static str, &'static str)>,
    /// The child with its properties.
    head: Option<&'static str>,
    /// The attributes that tell it from others of its name among properties.
    keys: Vec<&'static str>,
    /// The element it may stand around, which the kit reads through it.
    around: Option<&'static str>,
    /// It is such an element, that another may stand around.
    held: bool,
    /// The property with which it is read as a part of the one before, and the attribute of that with
    /// the value it has in the first of them.
    joins: Option<(&'static str, &'static str, &'static str)>,
    /// The property and the attribute of it with a number, one where it is not there, that is the sum
    /// of those of its parts.
    counted: Option<(&'static str, &'static str)>,
    /// The property and the attribute of it with a size that is the sum of those of its parts.
    summed: Option<(&'static str, &'static str)>,
    /// The property of what it is in that it says itself.
    itself: Option<&'static str>,
    /// It says that what it is told of is not the document's own, and goes once that changed.
    spent: bool,
    /// The attribute in which it says once more what it is told of, and which goes with that.
    value: Option<&'static str>,
    /// Of it and some others there is one at most: the first of them.
    choice: Option<&'static str>,
    /// Attributes that say one thing together: each list of them.
    together: Vec<Vec<&'static str>>,
    /// The attribute with the id of what it points at.
    refers: Option<&'static str>,
    /// The order the schema gives its children.
    order: Vec<&'static str>,
    /// It begins (`true`) or ends a range whose halves have one id: the name of both, and the
    /// attribute with the id.
    half: Option<(&'static str, bool, &'static str)>,
}

/// What the elements of a format are, by their names as Office writes them (`w:p`). Every list of
/// names is one text with spaces between them.
#[derive(Clone, Debug, Default)]
pub struct Grammar {
    by: HashMap<&'static str, Says, BuildHasherDefault<Quick>>,
    /// The two names of a range's halves, kept for the elements above.
    ranges: bool,
    /// Some elements point at others.
    refers: bool,
    /// Some signs are read as others.
    likes: bool,
    /// Some elements say a property themselves.
    itself: bool,
    /// Some properties are of another thing where one of them is there.
    turns: bool,
}

impl Grammar {
    pub fn new() -> Self {
        Self::default()
    }

    fn each(mut self, names: &'static str, say: impl Fn(&mut Says)) -> Self {
        for name in names.split_ascii_whitespace() {
            say(self.by.entry(name).or_default());
        }
        self
    }

    /// Elements whose children follow one another: a body, a paragraph, a table.
    pub fn lists(self, names: &'static str) -> Self {
        self.each(names, |says| says.kind = Kind::List)
    }
    /// Elements whose children each stand for themselves, in no order that means something: the
    /// properties of a run, the styles.
    pub fn props(self, names: &'static str) -> Self {
        self.each(names, |says| says.kind = Kind::Props)
    }
    /// Elements with one value in them and attributes that each stand for themselves: a name in a
    /// workbook with its formula.
    pub fn values(self, names: &'static str) -> Self {
        self.each(names, |says| says.kind = Kind::Value)
    }
    /// Elements whose children stand in the order of `attribute`, a number (`12`) or an address
    /// (`AB12`), of which each has another: the rows of a sheet, the cells of a row.
    pub fn sorted(self, names: &'static str, attribute: &'static str) -> Self {
        self.each(names, |says| says.kind = Kind::Sorted(attribute))
    }
    /// Elements whose text is the document's.
    pub fn text(self, names: &'static str) -> Self {
        self.each(names, |says| says.words = Words::Text)
    }
    /// Things among the words that are none, whatever is in them: pictures, formulas.
    pub fn objects(self, names: &'static str) -> Self {
        self.each(names, |says| says.words = Words::Object)
    }
    /// Elements whose text is not the document's: properties.
    pub fn silent(self, names: &'static str) -> Self {
        self.each(names, |says| says.words = Words::Silent)
    }
    /// Signs among the words: a tab, a break.
    pub fn signs(self, names: &'static str) -> Self {
        self.each(names, |says| says.sign = Some(""))
    }
    /// Signs the kit reads as another and writes as that: a tab that says where it goes itself.
    pub fn signs_like(mut self, names: &'static str, other: &'static str) -> Self {
        self.likes = true;
        self.each(names, |says| (says.sign, says.like) = (Some(""), Some(other)))
    }
    /// Signs that differ by an attribute (the beginning and the end of a field).
    pub fn signs_by(self, names: &'static str, attribute: &'static str) -> Self {
        self.each(names, |says| says.sign = Some(attribute))
    }
    /// Elements whose end parts the words: a paragraph, a cell.
    pub fn ends(self, names: &'static str) -> Self {
        self.each(names, |says| says.ends = true)
    }
    /// Elements there is one of at most where they stand.
    pub fn single(self, names: &'static str) -> Self {
        self.each(names, |says| says.single = true)
    }
    /// Elements that stand after all others where they are: what a format is extended by.
    pub fn last(self, names: &'static str) -> Self {
        self.each(names, |says| (says.single, says.last) = (true, true))
    }
    /// Elements with properties that say something by being there (where a section ends): once the kit
    /// has none, nothing of the file's stays.
    pub fn goes(self, names: &'static str) -> Self {
        self.each(names, |says| says.goes = true)
    }
    /// Properties of which `child` says what the thing is that has them: the frame a letter stands in,
    /// by which its paragraph is no line of the text. Where the kit has it no longer, or for the first
    /// time, they are properties of something else, and nothing the file says in them stays.
    pub fn turns(mut self, names: &'static str, child: &'static str) -> Self {
        self.turns = true;
        self.each(names, |says| says.turns = Some(child))
    }
    /// Attributes of these whose values say nothing.
    pub fn volatile(self, names: &'static str, attributes: &'static str) -> Self {
        self.each(names, |says| says.volatile = attributes.split_ascii_whitespace().collect())
    }
    /// The attribute that tells one of these from another; `child` names the element in it that has
    /// it, the first of that name, or is empty. Among the children of [`Self::props`] it is a key.
    pub fn identity(self, names: &'static str, child: &'static str, attribute: &'static str) -> Self {
        self.each(names, |says| says.identity = Some((child, attribute)))
    }
    /// Elements the kit reads through and writes without where they stand around one `held`, one in the
    /// other: a content control around a cell, and in it what has the cell. They stay around it while
    /// there are as many cells beside it, each in its place. The kit reads each `held` as one, in the
    /// order they have, but for those that [`Self::joins`] names: where the file has others, those of
    /// a row that changed are all the kit's.
    pub fn around(self, names: &'static str, held: &'static str) -> Self {
        self.each(names, |says| says.around = Some(held)).each(held, |says| says.held = true)
    }
    /// Elements the kit reads as a part of the one before where they have `child` among their
    /// properties, but for the first of them, in which `attribute` is `first`: a cell across several
    /// columns, written as one for each.
    pub fn joins(self, names: &'static str, child: &'static str, attribute: &'static str, first: &'static str) -> Self {
        self.each(names, |says| says.joins = Some((child, attribute, first)))
    }
    /// Elements that [`Self::joins`] names, of which the kit reads the numbers that `child` has in
    /// `attribute` as one, their sum: across how many columns a cell is, one where it does not say. What
    /// there is more of is the first's; with less of it there than the others have, nothing continues it.
    pub fn counted(self, names: &'static str, child: &'static str, attribute: &'static str) -> Self {
        self.each(names, |says| says.counted = Some((child, attribute)))
    }
    /// Elements that [`Self::joins`] names, of which the kit reads the sizes that `child` has in
    /// `attribute`, a number, as one, their sum. Of a new one each has as large a part as it had of the
    /// old one; those that say none go on saying none, but for the first of them.
    pub fn summed(self, names: &'static str, child: &'static str, attribute: &'static str) -> Self {
        self.each(names, |says| says.summed = Some((child, attribute)))
    }
    /// Elements that say `property` themselves, whatever what they are in has for it: a sign with its
    /// font in a run. Where the kit has another there now, they are the kit's.
    pub fn itself(mut self, names: &'static str, property: &'static str) -> Self {
        self.itself = true;
        self.each(names, |says| says.itself = Some(property))
    }
    /// What is said in such an element of what it holds: that this is a hint and nothing filled in, or
    /// copied from elsewhere. It goes once the words of that changed.
    pub fn spent(self, names: &'static str) -> Self {
        self.each(names, |says| says.spent = true)
    }
    /// Elements in what is [`Self::around`] another that say in `attribute` once more what is in that: the
    /// day that a date control has. The attribute goes once that changed, and the element stays.
    pub fn spent_by(self, names: &'static str, attribute: &'static str) -> Self {
        self.each(names, |says| says.value = Some(attribute))
    }
    /// The child of `name` with its properties.
    pub fn head(self, name: &'static str, child: &'static str) -> Self {
        self.each(name, |says| says.head = Some(child))
    }
    /// The attributes that tell these apart among the children of [`Self::props`].
    pub fn keys(self, names: &'static str, attributes: &'static str) -> Self {
        self.each(names, |says| says.keys = attributes.split_ascii_whitespace().collect())
    }
    /// Elements of which one stands in the place of another: a fill of one colour, a gradient; or that
    /// are two words for one thing. Among the children of [`Self::props`] the new one takes the place
    /// of the file's, and where the kit has none any more, the file has none of them.
    pub fn choice(self, names: &'static str) -> Self {
        let first = names.split_ascii_whitespace().next();
        self.each(names, |says| says.choice = first)
    }
    /// The order in which the schema has the children of `names`.
    pub fn order(self, names: &'static str, children: &'static str) -> Self {
        self.each(names, |says| says.order = children.split_ascii_whitespace().collect())
    }
    /// Attributes that say one thing together, or are two words for it: where one of them changed,
    /// all are as the kit has them now.
    pub fn together(self, names: &'static str, attributes: &'static str) -> Self {
        self.each(names, |says| says.together.push(attributes.split_ascii_whitespace().collect()))
    }
    /// Elements that point at something by its id in `attribute`: a comment, a note. What the kit has
    /// taken out is not pointed at again by a piece of the file's.
    pub fn refers(mut self, names: &'static str, attribute: &'static str) -> Self {
        self.refers = true;
        self.each(names, |says| says.refers = Some(attribute))
    }
    /// A range between two elements that have one id in `attribute`. What of it the kit does not
    /// know goes where its other half went.
    pub fn range(mut self, start: &'static str, end: &'static str, attribute: &'static str) -> Self {
        self.ranges = true;
        self.each(start, |says| says.half = Some((start, true, attribute))).each(end, |says| says.half = Some((start, false, attribute)))
    }

    fn of(&self, name: &str) -> Option<&Says> {
        self.by.get(name)
    }

    /// What the drawings of all three formats and the text in them are made of (`a:`).
    pub fn drawing() -> Self {
        let run = "a:ln a:noFill a:solidFill a:gradFill a:blipFill a:pattFill a:grpFill a:effectLst a:effectDag a:highlight a:uLnTx a:uLn a:uFillTx a:uFill a:latin a:ea a:cs a:sym a:hlinkClick a:hlinkMouseOver a:rtl a:extLst";
        let paragraph = "a:lnSpc a:spcBef a:spcAft a:buClrTx a:buClr a:buSzTx a:buSzPct a:buSzPts a:buFontTx a:buFont a:buNone a:buAutoNum a:buChar a:buBlip a:tabLst a:defRPr a:extLst";
        let levels = "a:defPPr a:lvl1pPr a:lvl2pPr a:lvl3pPr a:lvl4pPr a:lvl5pPr a:lvl6pPr a:lvl7pPr a:lvl8pPr a:lvl9pPr";
        let cell = "a:lnL a:lnR a:lnT a:lnB a:lnTlToBr a:lnBlToTr a:cell3D a:noFill a:solidFill a:gradFill a:blipFill a:pattFill a:grpFill a:headers a:extLst";
        let table = "a:noFill a:solidFill a:gradFill a:blipFill a:pattFill a:grpFill a:effectLst a:effectDag a:tableStyle a:tableStyleId a:extLst";
        Grammar::new()
            .lists("a:p a:r a:fld a:tbl a:tr a:tc a:txBody")
            .props("a:rPr a:defRPr a:endParaRPr a:pPr a:bodyPr a:lstStyle a:tcPr a:tblPr a:graphic a:graphicData a:ln")
            .props(levels)
            .text("a:t")
            .objects("mc:AlternateContent a14:m")
            .signs("a:br a:fld")
            .ends("a:p a:tr a:tc")
            .silent("a:bodyPr a:lstStyle a:pPr a:rPr a:endParaRPr a:tblPr a:tblGrid a:tcPr a:extLst")
            .single("a:bodyPr a:lstStyle a:pPr a:rPr a:tblPr a:tblGrid a:tcPr a:txBody")
            .last("a:endParaRPr a:extLst")
            .head("a:r", "a:rPr")
            .head("a:fld", "a:rPr")
            .head("a:p", "a:pPr")
            .head("a:tc", "a:tcPr")
            .keys("a:ext", "uri")
            .choice("a:noFill a:solidFill a:gradFill a:blipFill a:pattFill a:grpFill")
            .choice("a:effectLst a:effectDag")
            .choice("a:custGeom a:prstGeom")
            .choice("a:prstDash a:custDash")
            .choice("a:round a:bevel a:miter")
            .choice("a:tile a:stretch")
            .choice("a:noAutofit a:normAutofit a:spAutoFit")
            .choice("a:sp3d a:flatTx")
            .choice("a:uLnTx a:uLn")
            .choice("a:uFillTx a:uFill")
            .choice("a:buClrTx a:buClr")
            .choice("a:buSzTx a:buSzPct a:buSzPts")
            .choice("a:buFontTx a:buFont")
            .choice("a:buNone a:buAutoNum a:buChar a:buBlip")
            .choice("a:tableStyle a:tableStyleId")
            .order("a:rPr a:defRPr a:endParaRPr", run)
            .order("a:pPr", paragraph)
            .order(levels, paragraph)
            .order("a:lstStyle", levels)
            .order("a:tcPr", cell)
            .order("a:tblPr", table)
            .order("a:bodyPr", "a:prstTxWarp a:noAutofit a:normAutofit a:spAutoFit a:scene3d a:sp3d a:flatTx a:extLst")
            .order("a:ln", "a:noFill a:solidFill a:gradFill a:pattFill a:prstDash a:custDash a:round a:bevel a:miter a:headEnd a:tailEnd a:extLst")
    }
}

/// The part as the file has it, with what differs between `base` and `now` as `now` has it. `leads`
/// are the relationships of the three, in the same order.
pub fn merge(file: &str, base: &str, now: &str, leads: [&Leads; 3], grammar: &Grammar) -> Result<Merged, Odd> {
    if [file, base, now].iter().any(|text| !well_formed(text)) || !in_utf8(file) {
        return Err(Odd::Unreadable);
    }
    let texts = [file, base, now];
    let seen = texts.map(|text| Rc::new(Seen::of(text, grammar)));
    let mut merged = Merge::new(texts, &seen, leads, grammar, &BTreeSet::new())?.part()?;
    let [theirs, was, is] = &seen;
    // A mark of the file's own whose other half is gone goes too.
    let lone = |text: &str| -> BTreeSet<_> {
        halves(text, grammar).into_iter().filter(|half| !is.halves.contains(half) && !theirs.halves.contains(half)).collect()
    };
    let gone = lone(&merged.text);
    if !gone.is_empty() {
        merged = Merge::new(texts, &seen, leads, grammar, &gone)?.part()?;
        if !lone(&merged.text).is_empty() {
            return Err(Odd::Halves);
        }
    }
    if !well_formed(&merged.text) {
        return Err(Odd::Unreadable);
    }
    let left: Vec<_> = was.points.difference(&is.points).collect();
    if !left.is_empty() {
        let out = Seen::of(&merged.text, grammar);
        if left.into_iter().any(|one| out.points.contains(one)) {
            return Err(Odd::Gone);
        }
    }
    if !named(&merged.text) {
        return Err(Odd::Names);
    }
    // Where the file and the kit's reading of it have the same words, the new ones are the kit's; where
    // they have as many, there are as many as the kit has.
    let words = |text| Side { text, grammar, leads: None, seen: Rc::default() }.all_words();
    let (out, wanted) = (words(&merged.text), words(now));
    if out != wanted {
        let (theirs, was) = (words(file), words(base));
        if theirs == was || (theirs.1 == was.1 && out.1 != wanted.1) {
            return Err(Odd::Words);
        }
    }
    Ok(merged)
}

/// What the ranges of a text are and what its elements point at.
#[derive(Debug, Default)]
struct Seen<'a> {
    /// What tells a range from others, by its name and id: that of the element it begins with.
    starts: HashMap<(&'a str, &'a str), Cow<'a, str>>,
    /// The ids the ranges have, each with the range's name.
    marks: HashSet<(&'a str, &'a str)>,
    /// The marks of a range without their other half: the range's name and id.
    halves: BTreeSet<(String, String)>,
    /// What is pointed at, by the names of the elements that do and the ids.
    points: HashSet<(&'a str, Cow<'a, str>)>,
}

impl<'a> Seen<'a> {
    fn of(text: &'a str, grammar: &Grammar) -> Self {
        let mut out = Seen::default();
        if !grammar.ranges && !grammar.refers {
            return out;
        }
        let mut count: BTreeMap<(&str, &str), i64> = BTreeMap::new();
        for (_, piece) in Scan::of(text) {
            let Piece::Open { name, attributes, .. } = piece else { continue };
            let Some(says) = grammar.of(name).filter(|says| says.half.is_some() || says.refers.is_some()) else { continue };
            let value = |wanted: &str| Attributes(attributes).find(|one| one.name == wanted).map(|one| one.value);
            out.points.extend(says.refers.and_then(value).map(|id| (name, plain(id))));
            let Some((range, begins, id)) = says.half else { continue };
            let id = value(id);
            *count.entry((range, id.unwrap_or_default())).or_default() += if begins { 1 } else { -1 };
            out.marks.extend(id.map(|id| (range, id)));
            let own = says.identity.filter(|_| begins).and_then(|(_, identity)| value(identity));
            if let (Some(id), Some(own)) = (id, own) {
                out.starts.insert((range, id), plain(own));
            }
        }
        out.halves = count.into_iter().filter(|(_, left)| *left != 0).map(|((range, id), _)| (range.to_owned(), id.to_owned())).collect();
        out
    }
}

/// The marks of a range without their other half: the range's name and id.
fn halves(text: &str, grammar: &Grammar) -> BTreeSet<(String, String)> {
    Seen::of(text, grammar).halves
}

/// Every id of a relationship a part names, of those in `ids`.
pub(crate) fn said_ids<'a>(text: &str, ids: impl Iterator<Item = &'a str>) -> BTreeSet<&'a str> {
    let ids: HashSet<&'a str> = ids.collect();
    if ids.is_empty() {
        return BTreeSet::new();
    }
    // The file may call the namespace of the relationships otherwise.
    let mut prefixes = vec!["r"];
    let mut out = BTreeSet::new();
    for (_, piece) in Scan::of(text) {
        let Piece::Open { attributes, .. } = piece else { continue };
        let declared = Attributes(attributes).filter_map(|one| Some((one.name.strip_prefix("xmlns:")?, one.value)));
        prefixes
            .extend(declared.filter(|(_, space)| space.contains("officeDocument") && space.ends_with("/relationships")).map(|(prefix, _)| prefix));
        for one in Attributes(attributes) {
            let (prefix, local) = one.name.split_once(':').unwrap_or(("", one.name));
            if prefixes.contains(&prefix) || local.eq_ignore_ascii_case("relId") {
                out.extend(ids.get(&*plain(one.value)).copied());
            }
        }
    }
    out
}

/// Whether each prefix in a well-formed text means something where it stands, no element has an
/// attribute twice under two prefixes, and the ids of relationships are written as they are.
fn named<'a>(text: &'a str) -> bool {
    // The namespaces of the open elements, each with how deep it was declared.
    let mut spaces: Vec<(&str, &str, usize)> = Vec::new();
    let mut depth = 0;
    // The prefixes found since those last changed: nearly all elements have one of a few.
    let known: RefCell<Vec<(&str, Option<&str>)>> = RefCell::default();
    for (_, piece) in Scan::of(text) {
        let (name, attributes, empty) = match piece {
            Piece::Open { name, attributes, empty } => (name, attributes, empty),
            Piece::Close => {
                depth = usize::saturating_sub(depth, 1);
                while spaces.last().is_some_and(|(_, _, at)| *at > depth) {
                    spaces.pop();
                    known.borrow_mut().clear();
                }
                continue;
            }
            _ => continue,
        };
        depth += 1;
        for one in Attributes(attributes).filter(|one| declares(one.name)) {
            spaces.push((one.name.strip_prefix("xmlns:").unwrap_or(""), one.value, depth));
            known.borrow_mut().clear();
        }
        let space = |prefix: &'a str| {
            if prefix == "xml" {
                return Some("xml");
            }
            let found = known.borrow().iter().find(|(own, _)| *own == prefix).map(|(_, space)| *space);
            found.unwrap_or_else(|| {
                let space = spaces.iter().rev().find(|(own, _, _)| *own == prefix).map(|(_, space, _)| *space);
                known.borrow_mut().push((prefix, space));
                space
            })
        };
        if (name.contains(':') && space(prefix(name)).is_none()) || required(name, attributes).any(|prefix| space(prefix).is_none()) {
            return false;
        }
        let with_prefix = || {
            Attributes(attributes)
                .filter(|one| !declares(one.name))
                .filter_map(|one| one.name.split_once(':').map(|(prefix, local)| (prefix, local, one.value)))
        };
        for (i, (prefix, local, value)) in with_prefix().enumerate() {
            let Some(own) = space(prefix) else { return false };
            let twice = with_prefix().take(i).any(|(other, name, _)| name == local && other != prefix && space(other) == Some(own));
            // What a reader may pass over is said by its prefix.
            let lost = local == "Ignorable" && value.split_ascii_whitespace().any(|prefix| space(prefix).is_none());
            if twice || lost || (prefix == "r" && value.contains('&')) {
                return false;
            }
        }
        if empty {
            depth -= 1;
            while spaces.last().is_some_and(|(_, _, at)| *at > depth) {
                spaces.pop();
                known.borrow_mut().clear();
            }
        }
    }
    true
}

/// Whether the declaration of a part names no other encoding than UTF-8, in which the kit writes.
fn in_utf8(text: &str) -> bool {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(declaration) = text.strip_prefix("<?xml").and_then(|rest| rest.split_once("?>")).map(|(inside, _)| inside) else { return true };
    Attributes(declaration).find(|one| one.name == "encoding").is_none_or(|one| one.value.eq_ignore_ascii_case("utf-8"))
}

/// What a text of XML is made of, one after the other.
#[derive(Clone, Copy, Debug)]
enum Piece<'a> {
    Open {
        name: &'a str,
        attributes: &'a str,
        empty: bool,
    },
    Close,
    Text(&'a str),
    /// The text in `<![CDATA[…]]>`.
    Verbatim(&'a str),
    /// A comment or an instruction.
    Other,
}

/// Goes over a well-formed text, or over the whole elements in a piece of one.
struct Scan<'a> {
    text: &'a str,
    at: usize,
    to: usize,
}

impl<'a> Scan<'a> {
    fn of(text: &'a str) -> Self {
        Scan { text, at: 0, to: text.len() }
    }
}

impl<'a> Iterator for Scan<'a> {
    type Item = (Range<usize>, Piece<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.text.get(self.at..self.to).filter(|rest| !rest.is_empty())?;
        let up_to = |end: &str| rest.find(end).map_or(rest.len(), |at| at + end.len());
        let begins = rest.as_bytes();
        let (length, piece) = if begins[0] != b'<' {
            let length = rest.find('<').unwrap_or(rest.len());
            (length, Piece::Text(&rest[..length]))
        } else if begins.get(1) == Some(&b'/') {
            (rest.find('>').map_or(rest.len(), |at| at + 1), Piece::Close)
        } else if rest.starts_with("<!--") {
            (up_to("-->"), Piece::Other)
        } else if let Some(inside) = rest.strip_prefix("<![CDATA[") {
            (up_to("]]>"), Piece::Verbatim(inside.split("]]>").next().unwrap_or_default()))
        } else if rest.starts_with("<?") {
            (up_to("?>"), Piece::Other)
        } else {
            let length = tag_length(rest);
            let inside = rest[1..length].strip_suffix('>').unwrap_or_default();
            let empty = inside.ends_with('/');
            let inside = inside.strip_suffix('/').unwrap_or(inside);
            let (name, attributes) = inside.split_at(inside.find(|c: char| c.is_ascii_whitespace()).unwrap_or(inside.len()));
            (length, Piece::Open { name, attributes, empty })
        };
        let at = self.at;
        self.at += length;
        Some((at..self.at, piece))
    }
}

/// The length of the start tag `text` begins with: a `>` may stand in a value.
fn tag_length(text: &str) -> usize {
    let mut quote = None;
    for (at, byte) in text.bytes().enumerate() {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if matches!(byte, b'"' | b'\'') => quote = Some(byte),
            None if byte == b'>' => return at + 1,
            None => {}
        }
    }
    text.len()
}

/// The attributes of a start tag, in their order.
struct Attributes<'a>(&'a str);

/// One attribute as it is written.
#[derive(Clone, Copy, Debug)]
struct Attribute<'a> {
    name: &'a str,
    /// Between its quotes, with its escapes.
    value: &'a str,
    /// From its name to the closing quote.
    whole: &'a str,
}

impl<'a> Iterator for Attributes<'a> {
    type Item = Attribute<'a>;

    fn next(&mut self) -> Option<Attribute<'a>> {
        let text = self.0.trim_start();
        let (name, after) = text.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, rest) = after[1..].split_once(quote)?;
        self.0 = rest;
        Some(Attribute { name: name.trim_end(), value, whole: &text[..text.len() - rest.len()] })
    }
}

/// Whether an attribute is [`IGNORABLE`], whatever the file calls its namespace.
fn ignorable(name: &str) -> bool {
    name.ends_with(":Ignorable")
}

/// Whether a prefix is used for more than what a reader may pass over in a text ([`COMPATIBILITY`]);
/// an empty one: whether an element has none.
fn uses(text: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return Scan::of(text).any(|(_, piece)| matches!(piece, Piece::Open { name, .. } if !name.contains(':')));
    }
    let prefix = format!("{prefix}:");
    text.match_indices(&prefix).any(|(at, _)| {
        let before = text[..at].ends_with(|c: char| matches!(c, '<' | '/') || c.is_ascii_whitespace());
        before && !COMPATIBILITY.iter().any(|name| text[at + prefix.len()..].starts_with(name))
    })
}

/// The prefixes a reader must know to take this one of several forms.
fn required<'a>(name: &str, attributes: &'a str) -> impl Iterator<Item = &'a str> {
    let of = Attributes(if name == "mc:Choice" { attributes } else { "" });
    of.filter(|one| one.name == "Requires").flat_map(|one| one.value.split_ascii_whitespace())
}

fn declares(name: &str) -> bool {
    name == "xmlns" || name.starts_with("xmlns:")
}

/// Whether an attribute of this name holds the id of a relationship.
fn relates(name: &str) -> bool {
    name.starts_with("r:") || name == "o:relid"
}

/// The prefix of a name, empty where it has none.
fn prefix(name: &str) -> &str {
    name.split_once(':').map_or("", |(prefix, _)| prefix)
}

/// A number or an address so that one can tell which of two comes first: the shorter one, and of two
/// as long the one whose first other letter does. `None` for anything else, and for either written
/// another way than usual.
fn place(value: &str) -> Option<(usize, &str)> {
    let digits = value.trim_start_matches(|c: char| c.is_ascii_uppercase());
    let usual = !digits.is_empty() && !digits.starts_with('0') && digits.bytes().all(|byte| byte.is_ascii_digit());
    usual.then_some((value.len(), value))
}

/// An element where it stands in its text.
#[derive(Clone, Copy, Debug)]
pub struct Tag<'a> {
    pub name: &'a str,
    attributes: &'a str,
    /// Where the space before it begins.
    lead: usize,
    start: usize,
    /// Where its start tag ends.
    open: usize,
    /// Where its end tag begins.
    close: usize,
    end: usize,
}

impl<'a> Tag<'a> {
    /// In the place of one that is not there.
    fn none(name: &'a str) -> Self {
        Tag { name, attributes: "", lead: 0, start: 0, open: 0, close: 0, end: 0 }
    }
    fn empty(&self) -> bool {
        self.open == self.end
    }
    /// The value of an attribute as it is written, with its escapes.
    pub fn attribute(&self, name: &str) -> Option<&'a str> {
        Attributes(self.attributes).find(|one| one.name == name).map(|one| one.value)
    }
    /// Where it stands, from its start tag to its end tag.
    pub fn whole(&self) -> Range<usize> {
        self.start..self.end
    }
    /// Where what is in it stands.
    pub fn inside(&self) -> Range<usize> {
        self.open..self.close
    }
}

/// The elements in `place` of a well-formed text, not those in them: for a kit that must look at a
/// part before it is merged.
pub fn elements_in(text: &str, place: Range<usize>) -> Vec<Tag<'_>> {
    elements(text, place.start, place.end)
}

/// The elements of `text` between two places, not those in them.
fn elements(text: &str, from: usize, to: usize) -> Vec<Tag<'_>> {
    let mut out: Vec<Tag<'_>> = Vec::new();
    let mut depth = 0;
    let mut lead = from;
    for (at, piece) in (Scan { text, at: from, to }) {
        match piece {
            Piece::Open { name, attributes, empty } => {
                if depth == 0 {
                    out.push(Tag { name, attributes, lead, start: at.start, open: at.end, close: at.end, end: at.end });
                    lead = at.end;
                }
                depth += usize::from(!empty);
            }
            Piece::Close => {
                depth = usize::saturating_sub(depth, 1);
                if let Some(last) = out.last_mut().filter(|_| depth == 0) {
                    (last.close, last.end) = (at.start, at.end);
                    lead = at.end;
                }
            }
            _ => {}
        }
    }
    out
}

/// Where the element ends whose start tag begins at `at`.
fn end_of(text: &str, at: usize, to: usize) -> usize {
    let mut depth = 0;
    for (place, piece) in (Scan { text, at, to }) {
        match piece {
            Piece::Open { empty, .. } => depth += usize::from(!empty),
            Piece::Close => depth = usize::saturating_sub(depth, 1),
            _ => continue,
        }
        if depth == 0 {
            return place.end;
        }
    }
    to
}

/// The property `child` in the `head` of each element of that name in `place`, not of those in them.
fn properties<'a>(text: &'a str, place: Range<usize>, name: &str, head: &str, child: &str) -> Vec<Option<Tag<'a>>> {
    let of = |from: usize, to: usize, name: &str| elements(text, from, to).into_iter().find(|one| one.name == name);
    let (mut out, mut done) = (Vec::new(), place.start);
    for (at, piece) in (Scan { text, at: place.start, to: place.end }) {
        if at.start < done || !matches!(piece, Piece::Open { name: own, .. } if own == name) {
            continue;
        }
        done = end_of(text, at.start, place.end);
        let head = of(at.start, done, name).and_then(|tag| of(tag.open, tag.close, head));
        out.push(head.and_then(|head| of(head.open, head.close, child)));
    }
    out
}

/// The value of an attribute with its escapes read.
fn plain(value: &str) -> Cow<'_, str> {
    if !value.contains('&') {
        return Cow::Borrowed(value);
    }
    let mut out = String::with_capacity(value.len());
    letters(value, &mut |letter| out.extend(char::from_u32(letter)));
    Cow::Owned(out)
}

/// What one of the words of a part is.
#[derive(Clone, Copy, Debug)]
enum Among {
    /// A letter, or a thing that is none.
    Word,
    /// An element that is a sign, which begins here.
    Sign(usize),
    /// The end of what is parted from the rest: a paragraph.
    End,
}

/// One of the three writings.
struct Side<'a> {
    text: &'a str,
    grammar: &'a Grammar,
    leads: Option<&'a Leads>,
    seen: Rc<Seen<'a>>,
}

impl<'a> Side<'a> {
    fn raw(&self, tag: &Tag<'a>) -> &'a str {
        &self.text[tag.start..tag.end]
    }

    fn children(&self, tag: &Tag<'a>) -> Vec<Tag<'a>> {
        elements(self.text, tag.open, tag.close)
    }

    /// The root element.
    fn root(&self) -> Option<Tag<'a>> {
        for (at, piece) in Scan::of(self.text) {
            let Piece::Open { name, attributes, empty } = piece else { continue };
            // Nothing but space after the last end tag: that is the root's.
            let close = self.text.rfind("</").filter(|close| {
                let after = self.text[close + 2..].strip_prefix(name).and_then(|rest| rest.trim_ascii_start().strip_prefix('>'));
                !empty && *close >= at.end && after.is_some_and(|after| after.trim_ascii().is_empty())
            });
            let Some(close) = close else { return elements(self.text, 0, self.text.len()).first().copied() };
            let end = self.text.rfind('>')? + 1;
            return Some(Tag { name, attributes, lead: 0, start: at.start, open: at.end, close, end });
        }
        None
    }

    /// Where the relationship `id` leads.
    fn lead(&self, id: &'a str) -> &'a str {
        self.leads.and_then(|leads| leads.get(id)).map_or(id, String::as_str)
    }

    /// What tells the half of a range from others: what tells its beginning.
    fn range(&self, name: &str, attributes: &'a str) -> Option<Cow<'a, str>> {
        let (range, _, id) = self.grammar.of(name)?.half?;
        let id = Attributes(attributes).find(|one| one.name == id)?.value;
        self.seen.starts.get(&(range, id)).cloned()
    }

    /// What tells `tag` from others of its name.
    fn identity(&self, tag: &Tag<'a>) -> Option<Cow<'a, str>> {
        let says = self.grammar.of(tag.name)?;
        if says.half.is_some() {
            return self.range(tag.name, tag.attributes);
        }
        let (child, attribute) = says.identity?;
        if child.is_empty() {
            return tag.attribute(attribute).map(plain);
        }
        let mut depth = 0;
        for (_, piece) in (Scan { text: self.text, at: tag.open, to: tag.close }) {
            match piece {
                Piece::Open { name, attributes, .. } if name == child && depth < MAX_IDENTITY => {
                    return Attributes(attributes).find(|one| one.name == attribute).map(|one| plain(one.value));
                }
                Piece::Open { empty, .. } => depth += usize::from(!empty),
                Piece::Close => depth = usize::saturating_sub(depth, 1),
                _ => {}
            }
        }
        None
    }

    /// What an element says, without the ids that say nothing and with what a relationship leads to
    /// in the place of its id. Only the kit's own two writings are compared by it.
    fn said(&self, tag: &Tag<'a>) -> u64 {
        let mut hash = Quick::default();
        for (_, piece) in (Scan { text: self.text, at: tag.start, to: tag.end }) {
            match piece {
                Piece::Open { name, attributes, empty } => {
                    (1u8, name).hash(&mut hash);
                    let volatile = self.grammar.of(name).map_or(&[][..], |says| says.volatile.as_slice());
                    for one in Attributes(attributes).filter(|one| !declares(one.name)) {
                        let value = if volatile.contains(&one.name) {
                            self.range(name, attributes).unwrap_or_default()
                        } else if relates(one.name) {
                            Cow::Borrowed(self.lead(one.value))
                        } else {
                            Cow::Borrowed(one.value)
                        };
                        (one.name, value).hash(&mut hash);
                    }
                    if empty {
                        2u8.hash(&mut hash);
                    }
                }
                Piece::Close => 2u8.hash(&mut hash),
                Piece::Text(text) => (3u8, text).hash(&mut hash),
                Piece::Verbatim(text) => (4u8, text).hash(&mut hash),
                Piece::Other => {}
            }
        }
        hash.finish()
    }

    /// Gives the words of the elements between two places to `take`, a letter at a time, with one
    /// sign for each thing that is no text.
    fn words(&self, from: usize, to: usize, take: &mut impl FnMut(u32)) {
        self.each(from, to, &mut |word, _| take(word));
    }

    /// The same, each with what it is.
    fn each(&self, from: usize, to: usize, take: &mut impl FnMut(u32, Among)) {
        // Beyond what a letter can be.
        let sign = |name: &str, more: &str| {
            let mut hash = Quick::default();
            (name, more).hash(&mut hash);
            SIGN | (hash.finish() as u32 >> 1)
        };
        let mut open: Vec<(&str, Option<&Says>)> = Vec::new();
        let in_text = |open: &[(&str, Option<&Says>)]| open.last().is_some_and(|(_, says)| says.is_some_and(|says| says.words == Words::Text));
        // How many of the open elements are in one that counts by itself or not at all.
        let mut deaf = 0;
        for (at, piece) in (Scan { text: self.text, at: from, to }) {
            match piece {
                Piece::Open { name, attributes, empty } => {
                    if deaf > 0 {
                        deaf += usize::from(!empty);
                        continue;
                    }
                    let says = self.grammar.of(name);
                    match says.map_or(Words::Inside, |says| says.words) {
                        Words::Silent => {
                            deaf = usize::from(!empty);
                            continue;
                        }
                        Words::Object => {
                            take(sign("", ""), Among::Word);
                            deaf = usize::from(!empty);
                            continue;
                        }
                        Words::Text | Words::Inside => {}
                    }
                    if let Some(by) = says.and_then(|says| says.sign) {
                        let name = says.and_then(|says| says.like).unwrap_or(name);
                        take(sign(name, Attributes(attributes).find(|one| one.name == by).map_or("", |one| one.value)), Among::Sign(at.start));
                    }
                    if !empty {
                        open.push((name, says));
                    } else if says.is_some_and(|says| says.ends) {
                        take(sign(name, "/"), Among::End);
                    }
                }
                Piece::Close if deaf > 0 => deaf -= 1,
                Piece::Close => {
                    if let Some((name, Some(says))) = open.pop()
                        && says.ends
                    {
                        take(sign(name, "/"), Among::End);
                    }
                }
                Piece::Text(text) if deaf == 0 && in_text(&open) => letters(text, &mut |letter| take(letter, Among::Word)),
                Piece::Verbatim(text) if deaf == 0 && in_text(&open) => text.chars().for_each(|c| take(c as u32, Among::Word)),
                _ => {}
            }
        }
    }

    fn letters(&self, tag: &Tag<'a>) -> Vec<u32> {
        let mut out = Vec::new();
        self.words(tag.start, tag.end, &mut |word| out.push(word));
        out
    }

    /// The words of an element in one number.
    fn sum(&self, from: usize, to: usize) -> u64 {
        let mut hash = Quick::default();
        self.words(from, to, &mut |word| hash.write_u32(word));
        hash.finish()
    }

    /// The words of the whole part in one number, and how many there are.
    fn all_words(&self) -> (u64, usize) {
        let (mut hash, mut count) = (Quick::default(), 0);
        self.words(0, self.text.len(), &mut |word| {
            hash.write_u32(word);
            count += 1;
        });
        (hash.finish(), count)
    }

    /// What each thing in an element says that counts as one sign among the words: a picture.
    fn objects(&self, tag: &Tag<'a>) -> Vec<u64> {
        let (mut out, mut open) = (Vec::new(), vec![*tag]);
        while let Some(tag) = open.pop() {
            if self.grammar.of(tag.name).is_some_and(|says| says.words == Words::Object) {
                out.push(self.said(&tag));
            } else {
                open.extend(self.children(&tag));
            }
        }
        out
    }

    /// All text in an element, that of what counts as one sign too, and the signs as they are written.
    fn spelled(&self, tag: &Tag<'a>) -> String {
        let spelled = |(at, piece): (Range<usize>, Piece<'a>)| match piece {
            Piece::Text(text) | Piece::Verbatim(text) => Some(text),
            Piece::Open { name, .. } if self.grammar.of(name).is_some_and(|says| says.sign.is_some()) => Some(&self.text[at]),
            _ => None,
        };
        (Scan { text: self.text, at: tag.start, to: tag.end }).filter_map(spelled).collect()
    }
}

/// The letters of `text`, those that are escaped as what they are.
fn letters(text: &str, take: &mut impl FnMut(u32)) {
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        rest[..at].chars().for_each(|c| take(c as u32));
        let (name, after) = rest[at + 1..].split_once(';').unwrap_or((&rest[at + 1..], ""));
        take(match name {
            "amp" => '&' as u32,
            "lt" => '<' as u32,
            "gt" => '>' as u32,
            "quot" => '"' as u32,
            "apos" => '\'' as u32,
            _ => {
                let number = name.strip_prefix("#x").map(|hex| u32::from_str_radix(hex, 16)).or_else(|| name.strip_prefix('#').map(str::parse));
                number.and_then(Result::ok).unwrap_or(0)
            }
        });
        rest = after;
    }
    rest.chars().for_each(|c| take(c as u32));
}

/// Which of the file's children stand for which of `base`'s; one of the two may be none.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Chunk {
    file: Range<usize>,
    base: Range<usize>,
}

/// The children of the three, and what is known of them.
struct Lists<'a> {
    file: Vec<Tag<'a>>,
    base: Vec<Tag<'a>>,
    now: Vec<Tag<'a>>,
}

/// What tells a child from others among properties: its name, its keys, and which of those alike.
type Key<'a> = (&'a str, Vec<Cow<'a, str>>, usize);

struct Merge<'a> {
    grammar: &'a Grammar,
    file: Side<'a>,
    base: Side<'a>,
    now: Side<'a>,
    /// Whether what is written the same in `base` and `now` says the same: an id both have means one
    /// thing.
    literal: bool,
    /// The namespaces the roots of the file and of `now` declare.
    spaces: [HashMap<&'a str, &'a str>; 2],
    /// Marks of the file's that lost their other half: the range's name and id.
    gone: &'a BTreeSet<(String, String)>,
    /// The ids of the file's relationships, by where they lead.
    ids: HashMap<&'a str, String>,
    used: BTreeSet<&'a str>,
    /// The ids of the file's ranges, by their names and what tells them apart.
    ranges: HashMap<(&'a str, Cow<'a, str>), String>,
    /// All ids of its ranges, and the last one given to a new range.
    marks: HashSet<(&'a str, &'a str)>,
    mark: u32,
    new: BTreeMap<String, String>,
    /// The prefixes in what was taken from `now`.
    needs: BTreeSet<&'a str>,
    /// How much may still be written again of what only the file knows.
    room: usize,
    /// Where the file has the signs the kit reads as others that a paragraph has got already.
    given: HashSet<usize>,
    odd: Option<Odd>,
    depth: usize,
}

impl<'a> Merge<'a> {
    fn new(
        texts: [&'a str; 3],
        seen: &[Rc<Seen<'a>>; 3],
        leads: [&'a Leads; 3],
        grammar: &'a Grammar,
        gone: &'a BTreeSet<(String, String)>,
    ) -> Result<Self, Odd> {
        let [file, base, now] = [0, 1, 2].map(|i| Side { text: texts[i], grammar, leads: Some(leads[i]), seen: seen[i].clone() });
        let literal = leads[1].iter().all(|(id, lead)| leads[2].get(id).is_none_or(|other| other == lead))
            && base.seen.starts.iter().all(|(id, own)| now.seen.starts.get(id).is_none_or(|other| other == own));
        let (theirs, own) = (file.root().ok_or(Odd::Unreadable)?, now.root().ok_or(Odd::Unreadable)?);
        let spaces = [theirs, own]
            .map(|root| Attributes(root.attributes).filter(|one| declares(one.name)).map(|one| (one.name, one.value)).collect::<HashMap<_, _>>());
        let [there, here] = &spaces;
        // One name for two namespaces, or two in use for one: the elements would not be each other's.
        let fits = |(name, space): (&&str, &&str)| {
            let other = |other: &str| other != *name && uses(file.text, other.strip_prefix("xmlns:").unwrap_or(""));
            there.get(name).is_none_or(|theirs| theirs == space) && !there.iter().any(|(own, theirs)| theirs == space && other(own))
        };
        if !here.iter().all(fits) {
            return Err(Odd::Namespaces);
        }
        // Of two that lead to one place the first is taken.
        let mut ids = HashMap::new();
        for (id, lead) in leads[0] {
            ids.entry(lead.as_str()).or_insert_with(|| id.clone());
        }
        let used = leads[0].keys().map(String::as_str).collect();
        let ranges = file.seen.starts.iter().map(|((range, id), own)| ((*range, own.clone()), (*id).to_owned())).collect();
        let marks = file.seen.marks.clone();
        let numbers = marks.iter().chain(&now.seen.marks).filter_map(|(_, id)| id.parse::<u32>().ok()).collect::<Vec<_>>();
        // Far below where the numbers end: some programs give them at random.
        let mark = numbers.into_iter().filter(|id| *id < 1 << 30).max().unwrap_or(0);
        let room = MAX_COPIES.0 + MAX_COPIES.1 * (file.text.len() + now.text.len());
        let (new, needs, given) = (BTreeMap::new(), BTreeSet::new(), HashSet::new());
        Ok(Merge { grammar, file, base, now, literal, spaces, gone, ids, used, ranges, marks, mark, new, needs, room, given, odd: None, depth: 0 })
    }

    /// The whole part.
    fn part(mut self) -> Result<Merged, Odd> {
        let (Some(file), Some(base), Some(now)) = (self.file.root(), self.base.root(), self.now.root()) else { return Err(Odd::Unreadable) };
        let kind = self.grammar.of(file.name).map(|says| says.kind).unwrap_or_default();
        if file.name != base.name || base.name != now.name || matches!(kind, Kind::Whole | Kind::Value) {
            return Err(Odd::Root);
        }
        let text = self.file.text;
        if self.same(&base, &now) {
            return Ok(Merged { text: text.to_owned(), new: self.new });
        }
        let mut inside = String::new();
        self.children(&file, &base, &now, kind, &mut inside);
        if let Some(odd) = self.odd {
            return Err(odd);
        }
        let mut out = String::with_capacity(text.len());
        out.push_str(&text[..file.start]);
        let mut tag = String::new();
        self.start_tag(&file, &base, &now, &mut tag);
        self.declare(&now, &mut tag);
        out.push_str(&tag);
        out.push('>');
        out.push_str(&inside);
        self.end_tag(&file, &mut out);
        out.push_str(&text[file.end..]);
        Ok(Merged { text: out, new: self.new })
    }

    /// Adds the namespaces of what was taken from `now` to the root's start tag, and to the list of
    /// those a reader may pass over.
    fn declare(&self, now: &Tag<'a>, tag: &mut String) {
        let [there, here] = &self.spaces;
        let listed =
            Attributes(tag.split_once(|c: char| c.is_ascii_whitespace()).map_or("", |(_, attributes)| attributes)).find(|one| ignorable(one.name));
        let had = listed.map_or("", |one| one.value);
        let wanted = now.attribute(IGNORABLE).unwrap_or_default().split_ascii_whitespace();
        let more: Vec<&str> = wanted.filter(|one| self.needs.contains(one) && !had.split_ascii_whitespace().any(|own| own == *one)).collect();
        let mut needs = self.needs.clone();
        let mut out = tag.clone();
        if !more.is_empty() {
            let name = listed.map_or(IGNORABLE, |one| one.name);
            let all = format!("{name}=\"{}\"", format!("{had} {}", more.join(" ")).trim());
            match listed {
                Some(one) => out = tag.replacen(one.whole, &all, 1),
                None => {
                    needs.insert("mc");
                    out.push_str(&format!(" {all}"));
                }
            }
        }
        for prefix in needs {
            let name = if prefix.is_empty() { "xmlns".to_owned() } else { format!("xmlns:{prefix}") };
            if let Some(space) = here.get(name.as_str()).filter(|_| !there.contains_key(name.as_str())) {
                out.push_str(&format!(" {name}=\"{space}\""));
            }
        }
        *tag = out;
    }

    /// The file's text of these elements, which stand next to each other, with the space between and
    /// without the marks that lost their other half.
    fn keep(&self, elements: &[Tag<'a>], out: &mut String) {
        let (Some(first), Some(last)) = (elements.first(), elements.last()) else { return };
        let (mut done, text) = (first.lead, self.file.text);
        if !self.gone.is_empty() {
            for (at, piece) in (Scan { text, at: first.lead, to: last.end }) {
                let Piece::Open { name, attributes, .. } = piece else { continue };
                let Some((range, _, id)) = self.grammar.of(name).and_then(|says| says.half) else { continue };
                let id = Attributes(attributes).find(|one| one.name == id).map_or("", |one| one.value);
                if at.start >= done && self.gone.contains(&(range.to_owned(), id.to_owned())) {
                    out.push_str(&text[done..at.start]);
                    done = end_of(text, at.start, last.end);
                }
            }
        }
        out.push_str(&text[done..last.end]);
    }

    /// The id for where `id` leads in `now`.
    fn id(&mut self, id: &'a str) -> String {
        let Some(lead) = self.now.leads.and_then(|leads| leads.get(id)) else { return id.to_owned() };
        if let Some(own) = self.ids.get(lead.as_str()) {
            return own.clone();
        }
        let own = (1..).map(|n| format!("rId{n}")).find(|own| !self.used.contains(own.as_str()) && !self.new.contains_key(own)).unwrap_or_default();
        self.ids.insert(lead.as_str(), own.clone());
        self.new.insert(own.clone(), id.to_owned());
        own
    }

    /// The text of `now` between two places, with the ids its relationships and its ranges have here.
    fn take(&mut self, from: usize, to: usize, out: &mut String) {
        let text = self.now.text;
        let mut done = from;
        for (_, piece) in (Scan { text, at: from, to }) {
            let Piece::Open { name, attributes, .. } = piece else { continue };
            self.needs.insert(prefix(name));
            self.needs.extend(required(name, attributes));
            for one in Attributes(attributes).filter(|one| !declares(one.name)) {
                if one.name.contains(':') {
                    self.needs.insert(prefix(one.name));
                }
                let own = if relates(one.name) { Some(self.id(one.value)) } else { self.range_id(name, attributes, &one) };
                if let Some(own) = own.filter(|own| own != one.value) {
                    let at = one.value.as_ptr() as usize - text.as_ptr() as usize;
                    out.push_str(&text[done..at]);
                    out.push_str(&own);
                    done = at + one.value.len();
                }
            }
        }
        out.push_str(&text[done..to]);
    }

    /// The id the range has here whose half in `now` is `tag`, where `one` holds it: the file's, for
    /// the other half may be the file's, or for a new range one the file has none by.
    fn range_id(&mut self, tag: &str, attributes: &'a str, one: &Attribute<'a>) -> Option<String> {
        let (range, _, id) = self.grammar.of(tag)?.half?;
        let own = self.now.range(tag, attributes).filter(|_| id == one.name)?;
        if let Some(id) = self.ranges.get(&(range, own.clone())) {
            return Some(id.clone());
        }
        if !self.marks.contains(&(range, one.value)) {
            return None;
        }
        self.mark += 1;
        self.ranges.insert((range, own), self.mark.to_string());
        Some(self.mark.to_string())
    }

    fn take_all(&mut self, tag: &Tag<'a>, out: &mut String) {
        self.take(tag.start, tag.end, out);
    }

    /// Whether an attribute says the same in both of the kit's writings.
    fn unchanged(&self, tag: &str, name: &str, was: Option<&'a str>, is: Option<&'a str>) -> bool {
        if self.grammar.of(tag).is_some_and(|says| says.volatile.contains(&name)) {
            return was.is_some() == is.is_some();
        }
        match (was, is) {
            (Some(was), Some(is)) if relates(name) => self.base.lead(was) == self.now.lead(is),
            _ => was == is,
        }
    }

    /// Whether anything changed that an attribute says one thing with.
    fn turned(&self, tag: &str, name: &str, base: &Tag<'a>, now: &Tag<'a>) -> bool {
        let all = self.grammar.of(tag).map_or(&[][..], |says| says.together.as_slice());
        let with = all.iter().filter(|all| all.contains(&name)).flatten();
        with.copied().any(|one| !self.unchanged(tag, one, base.attribute(one), now.attribute(one)))
    }

    /// Whether an element says the same in both of the kit's writings. Of a long one whose children
    /// are merged that is not looked for where it is not written the same.
    fn same(&self, base: &Tag<'a>, now: &Tag<'a>) -> bool {
        let (was, is) = (self.base.raw(base), self.now.raw(now));
        if self.literal && was == is {
            return true;
        }
        let merged = self.grammar.of(base.name).is_some_and(|says| !matches!(says.kind, Kind::Whole | Kind::Value));
        !(merged && was.len().min(is.len()) > LONG) && self.base.said(base) == self.now.said(now)
    }

    /// The end tag of an element, as the file writes it.
    fn end_tag(&self, file: &Tag<'a>, out: &mut String) {
        if file.empty() {
            out.push_str("</");
            out.push_str(file.name);
            out.push('>');
        } else {
            out.push_str(&self.file.text[file.close..file.end]);
        }
    }

    /// The start tag of an element without its end: the file's attributes, those that changed as
    /// `now` has them.
    fn start_tag(&mut self, file: &Tag<'a>, base: &Tag<'a>, now: &Tag<'a>, out: &mut String) {
        if self.literal && base.name == now.name && base.attributes == now.attributes {
            let own = &self.file.text[file.start..file.open];
            return out.push_str(own.strip_suffix('>').map_or(own, |own| own.strip_suffix('/').unwrap_or(own)));
        }
        out.push('<');
        out.push_str(file.name);
        let theirs: Vec<Attribute<'a>> = Attributes(file.attributes).collect();
        for one in &theirs {
            let (was, is) = (base.attribute(one.name), now.attribute(one.name));
            let same = declares(one.name)
                || ignorable(one.name)
                || (self.unchanged(file.name, one.name, was, is) && !self.turned(file.name, one.name, base, now));
            match is {
                _ if same => {
                    out.push(' ');
                    out.push_str(one.whole);
                }
                Some(is) => self.say(one.name, is, out),
                None => {}
            }
        }
        for one in Attributes(now.attributes).filter(|one| !declares(one.name) && !ignorable(one.name)) {
            let known = theirs.iter().any(|own| own.name == one.name);
            // One the kit says and the file does not said nothing new when it was read.
            let same = self.unchanged(file.name, one.name, base.attribute(one.name), Some(one.value)) && !self.turned(file.name, one.name, base, now);
            if !known && !same {
                self.say(one.name, one.value, out);
            }
        }
    }

    /// Writes an attribute as `now` has it.
    fn say(&mut self, name: &'a str, value: &'a str, out: &mut String) {
        if name.contains(':') {
            self.needs.insert(prefix(name));
        }
        let own = if relates(name) { self.id(value) } else { value.to_owned() };
        // A value has at most one of the two quotes.
        let quote = if own.contains('"') { '\'' } else { '"' };
        out.push_str(&format!(" {name}={quote}{own}{quote}"));
    }

    /// Whether an element inside the root gives a prefix another meaning than it has there: then
    /// nothing of the kit's can stand in it, and nothing of its text elsewhere.
    fn renames(&self, file: &Tag<'a>, now: &Tag<'a>) -> bool {
        let [there, here] = &self.spaces;
        let theirs = || Attributes(file.attributes).filter(|one| declares(one.name));
        theirs().any(|one| here.get(one.name).is_some_and(|space| *space != one.value))
            || Attributes(now.attributes)
                .filter(|one| declares(one.name))
                .any(|one| !theirs().any(|own| own.name == one.name && own.value == one.value) && there.get(one.name) != Some(&one.value))
    }

    /// One element that all three have.
    fn element(&mut self, file: &Tag<'a>, base: &Tag<'a>, now: &Tag<'a>, out: &mut String) {
        if self.same(base, now) {
            return self.keep(&[*file], out);
        }
        let kind = match self.grammar.of(file.name) {
            Some(says) if file.name == base.name && base.name == now.name && self.depth < MAX_DEPTH && !self.renames(file, now) => says.kind,
            _ => Kind::Whole,
        };
        if kind == Kind::Whole || self.turned_into(base, now) {
            return self.take_all(now, out);
        }
        if self.grammar.itself && self.overruled(file, base, now) {
            return self.derived(&[*file], &[*base], base, now, false, out);
        }
        let begins = out.len();
        out.push_str(&self.file.text[file.lead..file.start]);
        self.start_tag(file, base, now, out);
        let mut inside = String::new();
        if kind == Kind::Value {
            self.take(now.open, now.close, &mut inside);
        } else {
            self.children(file, base, now, kind, &mut inside);
        }
        // A paragraph is looked at by itself.
        let ends = kind == Kind::List && self.grammar.of(file.name).is_some_and(|says| says.ends);
        if ends && !self.settled(file, base, now, &mut inside) {
            out.truncate(begins);
            return self.take_all(now, out);
        }
        if inside.is_empty() && file.empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        out.push_str(&inside);
        self.end_tag(file, out);
    }

    /// Whether `now` has the properties of another thing than `base` ([`Grammar::turns`]).
    fn turned_into(&self, base: &Tag<'a>, now: &Tag<'a>) -> bool {
        let Some(name) = self.grammar.of(now.name).and_then(|says| says.turns) else { return false };
        let has = |side: &Side<'a>, tag: &Tag<'a>| side.children(tag).iter().any(|child| child.name == name);
        has(&self.base, base) != has(&self.now, now)
    }

    /// Whether an element has the properties of such a thing: a letter's frame, which belongs to what
    /// comes after it.
    fn framed(&self, side: &Side<'a>, tag: &Tag<'a>) -> bool {
        let head = self.grammar.of(tag.name).and_then(|says| says.head);
        let Some((head, name)) = head.and_then(|head| Some((head, self.grammar.of(head)?.turns?))) else { return false };
        side.children(tag).iter().any(|child| child.name == head && side.children(child).iter().any(|one| one.name == name))
    }

    /// Whether something in this element of the file's says itself what a property of the element says,
    /// and that is another now.
    fn overruled(&self, file: &Tag<'a>, base: &Tag<'a>, now: &Tag<'a>) -> bool {
        let Some(head) = self.grammar.of(file.name).and_then(|says| says.head) else { return false };
        let of = |side: &Side<'a>, tag: &Tag<'a>, name: &str| side.children(tag).into_iter().find(|child| child.name == name);
        let said = |side: &Side<'a>, tag: &Tag<'a>, name: &str| of(side, tag, head).and_then(|head| of(side, &head, name)).map(|one| side.said(&one));
        let mut own = self.file.children(file).into_iter().filter_map(|child| self.grammar.of(child.name)?.itself);
        own.any(|name| said(&self.base, base, name) != said(&self.now, now, name))
    }

    /// Whether what is `inside` a paragraph now has the words of `now`: all of them where the file and
    /// the kit's reading of it have the same, else no more or fewer than those two are apart by. A sign
    /// that the kit wrote as another, and that is as it was, is the file's again, in one paragraph. What
    /// has paragraphs in it was looked at in each.
    fn settled(&mut self, file: &Tag<'a>, base: &Tag<'a>, now: &Tag<'a>, inside: &mut String) -> bool {
        /// The words, and where the signs among them begin. `None` where one of them is an end.
        fn words(side: &Side<'_>, from: usize, to: usize) -> Option<(Vec<u32>, HashMap<usize, usize>)> {
            let (mut words, mut signs, mut parted) = (Vec::new(), HashMap::new(), false);
            side.each(from, to, &mut |word, among| {
                match among {
                    Among::Word => {}
                    Among::Sign(at) => {
                        signs.insert(words.len(), at);
                    }
                    Among::End => parted = true,
                }
                words.push(word);
            });
            (!parted).then_some((words, signs))
        }
        /// The first of the signs `left` that says `sign`: of those at `places`, if these are given.
        fn take(left: &mut [HashMap<&str, BTreeSet<usize>>; 2], sign: &str, places: Option<&[usize]>) -> Option<usize> {
            left.iter_mut().filter_map(|of| of.get_mut(sign)).find_map(|of| match places {
                Some(places) => places.iter().find(|at| of.remove(at)).copied(),
                None => of.pop_first(),
            })
        }
        let of = |side: &Side<'a>, tag: &Tag<'a>| words(side, tag.open, tag.close);
        let merged = words(&Side { text: inside, grammar: self.grammar, leads: None, seen: Rc::default() }, 0, inside.len());
        let (Some((theirs, there)), Some((was, before)), Some((is, after)), Some((out, own))) =
            (of(&self.file, file), of(&self.base, base), of(&self.now, now), merged)
        else {
            return true;
        };
        if out != is {
            let (apart, more) = (theirs.len() as isize - was.len() as isize, out.len() as isize - is.len() as isize);
            return theirs != was && (apart.min(0)..=apart.max(0)).contains(&more);
        }
        let like = |text: &str, at: usize| self.likes(text, at);
        if !self.grammar.likes || !there.values().any(|at| like(self.file.text, *at)) {
            return true;
        }
        let whole = |side: &Side<'a>, at: usize, tag: &Tag<'a>| &side.text[at..end_of(side.text, at, tag.close)];
        let (was_at, theirs_at) = (both_ways(&was, &is), both_ways(&theirs, &was));
        // The words of `base` that the word `y` of `now` may be, one between the same words first.
        let was_of = |y: usize| {
            let beside = |x: usize| {
                let before = x.checked_sub(1).and_then(|x| was.get(x)) == y.checked_sub(1).and_then(|y| is.get(y));
                usize::from(before) + usize::from(was.get(x + 1) == is.get(y + 1))
            };
            let mut may: Vec<usize> = was_at.iter().filter_map(|at| at.get(&y).copied()).collect();
            may.sort_by_key(|x| std::cmp::Reverse(beside(*x)));
            may
        };
        // The word of the file's that the word `x` of `base` is.
        let theirs_of = |x: usize| {
            let [front, back] = theirs_at.each_ref().map(|at| at.get(&x));
            front.filter(|i| Some(*i) == back)
        };
        // Where the file's own sign for the word `x` of `base` is, where that is the word `y` of `now`.
        let own_sign = |x: usize, y: &usize| {
            let i = theirs_of(x).filter(|i| run(&theirs, **i).len() == run(&was, x).len())?;
            let (theirs, was, is) = (*there.get(i)?, *before.get(&x)?, *after.get(y)?);
            let same = whole(&self.base, was, base) == whole(&self.now, is, now);
            (same && like(self.file.text, theirs)).then_some(theirs)
        };
        let said = |at: usize| whole(&self.file, at, file);
        // That for the word `y`, and where it may be. Of several side by side, of which one came or went,
        // and of words that are there twice, it may be one or the other: they have to be the same in the file.
        let sign = |y: &usize| {
            let mut found: Option<(&str, Vec<usize>)> = None;
            for x in was_of(*y) {
                let beside = run(&was, x);
                let may = if beside.len() == run(&is, *y).len() { x..x + 1 } else { beside };
                if may.len() > MAX_BESIDE {
                    return None;
                }
                for x in may {
                    let own = own_sign(x, y)?;
                    match &mut found {
                        Some((sign, _)) if *sign != said(own) => return None,
                        Some((_, places)) => places.push(own),
                        None => found = Some((said(own), vec![own])),
                    }
                }
            }
            found
        };
        let here: &str = inside;
        let mut back: Vec<(usize, (&str, Vec<usize>))> =
            own.iter().filter(|(_, at)| !like(here, **at)).filter_map(|(y, at)| Some((*at, sign(y)?))).collect();
        back.sort_unstable();
        // One of those may be there already, beside one that is new.
        let mut kept: Vec<(usize, usize)> = own.iter().filter(|(_, at)| like(here, **at)).map(|(y, at)| (*at, *y)).collect();
        kept.sort_unstable();
        // No more of them than the file has, less those another paragraph got: each is the one it was in the
        // file, as another paragraph may have the next. Where it is not known which it was, one that no other
        // here was.
        let wanted: HashSet<usize> = back.iter().flat_map(|(_, (_, places))| places).copied().collect();
        let mut left: [HashMap<&str, BTreeSet<usize>>; 2] = Default::default();
        for at in there.values().filter(|at| like(self.file.text, **at) && !self.given.contains(at)) {
            let [free, claimed] = &mut left;
            let of = if wanted.contains(at) { claimed } else { free };
            of.entry(said(*at)).or_default().insert(*at);
        }
        let mut given = Vec::new();
        let text = |at: usize| &here[at..end_of(here, at, here.len())];
        kept.retain(|(at, y)| {
            let places: Vec<usize> = was_of(*y).into_iter().filter_map(|x| there.get(theirs_of(x)?).copied()).collect();
            let own = take(&mut left, text(*at), Some(&places));
            given.extend(own);
            own.is_none()
        });
        kept.retain(|(at, _)| {
            let own = take(&mut left, text(*at), None);
            given.extend(own);
            own.is_none()
        });
        let mut signs: Vec<(usize, &str)> = kept.into_iter().filter_map(|(at, y)| Some((at, whole(&self.now, *after.get(&y)?, now)))).collect();
        back.retain(|(at, (sign, places))| {
            let own = take(&mut left, sign, Some(places));
            given.extend(own);
            signs.extend(own.map(|_| (*at, *sign)));
            own.is_none()
        });
        // Where another paragraph has its own already, one that was in question here.
        left.reverse();
        for (at, (sign, _)) in back {
            let own = take(&mut left, sign, None);
            given.extend(own);
            signs.extend(own.map(|_| (at, sign)));
        }
        signs.sort_unstable();
        // From the last on, so that the places of the others hold.
        for (at, sign) in signs.into_iter().rev() {
            let end = end_of(inside, at, inside.len());
            inside.replace_range(at..end, sign);
        }
        self.given.extend(given);
        true
    }

    /// What is left of properties the kit has none of any more: those only the file knows. Nothing
    /// where there are none.
    fn rest(&mut self, file: &Tag<'a>, base: &Tag<'a>, out: &mut String) {
        let now = Tag::none(file.name);
        if !self.keeps_rest(file.name)
            || self.turned_into(base, &now)
            || file.name != base.name
            || self.depth >= MAX_DEPTH
            || self.renames(file, &now)
        {
            return;
        }
        let (mut inside, mut tag) = (String::new(), String::new());
        self.children(file, base, &now, Kind::Props, &mut inside);
        self.start_tag(file, base, &now, &mut tag);
        let holds = !inside.trim_ascii().is_empty();
        if holds || tag.contains('=') {
            out.push_str(&self.file.text[file.lead..file.start]);
            out.push_str(&tag);
            out.push_str(&if holds { format!(">{inside}</{}>", file.name) } else { "/>".to_owned() });
        }
    }

    /// Whether an element is the one place for properties, there whenever there are any.
    fn keeps_rest(&self, name: &str) -> bool {
        self.grammar.of(name).is_some_and(|says| says.single && !says.goes && says.kind == Kind::Props)
    }

    /// What is in an element that all three have.
    fn children(&mut self, file: &Tag<'a>, base: &Tag<'a>, now: &Tag<'a>, kind: Kind, out: &mut String) {
        let lists = Lists { file: self.file.children(file), base: self.base.children(base), now: self.now.children(now) };
        self.depth += 1;
        match kind {
            Kind::List => self.list(&lists, out),
            Kind::Sorted(by) => self.sorted(by, &lists, out),
            Kind::Props | Kind::Whole | Kind::Value => self.props(file.name, &lists, out),
        }
        self.depth -= 1;
        // What is before the end tag: a space, where the file has its elements on lines of their own.
        if let Some(last) = lists.file.last() {
            let mut rest = Scan { text: self.file.text, at: last.end, to: file.close };
            let says_nothing = |piece: &Piece<'_>| match piece {
                Piece::Text(text) => text.trim_ascii().is_empty(),
                piece => matches!(piece, Piece::Other),
            };
            if rest.all(|(_, piece)| says_nothing(&piece)) {
                out.push_str(&self.file.text[last.end..file.close]);
            }
        }
    }

    /// The names of `list` with what tells those of one name apart. Those there is one at most of
    /// together have one name.
    fn keyed(&self, side: &Side<'a>, list: &[Tag<'a>]) -> Vec<Key<'a>> {
        let mut seen: HashMap<(&str, Vec<Cow<'a, str>>), usize> = HashMap::new();
        let mut out = Vec::with_capacity(list.len());
        for tag in list {
            let says = self.grammar.of(tag.name);
            let name = says.and_then(|says| says.choice).unwrap_or(tag.name);
            let keys = says.map_or(&[][..], |says| says.keys.as_slice());
            let keys = keys.iter().map(|name| tag.attribute(name).map(plain).unwrap_or_default());
            let key: Vec<Cow<'a, str>> = keys.chain(side.identity(tag)).collect();
            let nth = seen.entry((name, key.clone())).or_default();
            out.push((name, key, *nth));
            *nth += 1;
        }
        out
    }

    /// Children that each stand for themselves.
    fn props(&mut self, parent: &str, lists: &Lists<'a>, out: &mut String) {
        let [theirs, was, is] =
            [(&self.file, &lists.file), (&self.base, &lists.base), (&self.now, &lists.now)].map(|(side, list)| self.keyed(side, list));
        let find = |keys: &[Key<'a>]| keys.iter().cloned().enumerate().map(|(i, key)| (key, i)).collect::<HashMap<_, _>>();
        let (there, before, after) = (find(&theirs), find(&was), find(&is));
        // Of those there is one at most of together, a second in the file goes with the first.
        let turned = |merge: &Self, (name, keys, nth): &Key<'a>| {
            let first = (*name, keys.clone(), 0);
            let was = before.get(&first).and_then(|i| lists.base.get(*i)).map(|tag| merge.base.said(tag));
            let is = after.get(&first).and_then(|i| lists.now.get(*i)).map(|tag| merge.now.said(tag));
            *nth > 0 && was.is_some() && was != is && merge.grammar.of(name).is_some_and(|says| says.choice.is_some())
        };
        // Each with its name, for the order, and its place in `now`.
        let mut done: Vec<(&str, Option<usize>, String)> = Vec::new();
        for (tag, key) in lists.file.iter().zip(&theirs) {
            let mut text = String::new();
            let to = after.get(key).copied();
            match (before.get(key).and_then(|i| lists.base.get(*i)), to.and_then(|i| lists.now.get(i))) {
                (Some(was), Some(is)) => self.element(tag, was, is, &mut text),
                // The kit had nothing to say in them until now.
                (None, Some(is)) if self.keeps_rest(tag.name) && is.name == tag.name => self.element(tag, &Tag::none(tag.name), is, &mut text),
                (None, Some(is)) => self.take_all(is, &mut text),
                // Taken out.
                (Some(was), None) => self.rest(tag, was, &mut text),
                (None, None) if turned(self, key) => {}
                (None, None) => self.keep(&[*tag], &mut text),
            }
            if !text.is_empty() {
                done.push((to.and_then(|i| lists.now.get(i)).unwrap_or(tag).name, to, text));
            }
        }
        let order = self.grammar.of(parent).map_or(&[][..], |says| says.order.as_slice());
        let grammar = self.grammar;
        let last = |name: &str| grammar.of(name).is_some_and(|says| says.last);
        let rank = |name: &str| if last(name) { Some(usize::MAX) } else { order.iter().position(|own| *own == name) };
        let mut next = 0;
        for (i, (tag, key)) in lists.now.iter().zip(&is).enumerate() {
            if there.contains_key(key) {
                next = done.iter().position(|(_, at, _)| *at == Some(i)).map_or(next, |at| at + 1);
                continue;
            }
            // One the kit writes though the file has none, and did before.
            if before.get(key).and_then(|i| lists.base.get(*i)).is_some_and(|was| self.base.said(was) == self.now.said(tag)) {
                continue;
            }
            let at = match rank(tag.name) {
                Some(own) => done.iter().rposition(|(name, _, _)| rank(name).is_some_and(|other| other <= own)).map_or(0, |at| at + 1),
                None => next.min(done.iter().position(|(name, _, _)| last(name)).unwrap_or(done.len())),
            };
            let mut text = String::new();
            self.take_all(tag, &mut text);
            done.insert(at, (tag.name, Some(i), text));
            next = at + 1;
        }
        done.iter().for_each(|(_, _, text)| out.push_str(text));
    }

    /// Children that stand in the order of the attribute `by`.
    fn sorted(&mut self, by: &str, lists: &Lists<'a>, out: &mut String) {
        let places = |list: &[Tag<'a>]| -> Option<Vec<(usize, &'a str)>> {
            let all = list.iter().map(|tag| tag.attribute(by).and_then(place)).collect::<Option<Vec<_>>>()?;
            all.is_sorted_by(|a, b| a < b).then_some(all)
        };
        let (Some(theirs), Some(was), Some(is)) = (places(&lists.file), places(&lists.base), places(&lists.now)) else {
            self.odd = Some(Odd::Order);
            return;
        };
        let (mut i, mut j, mut k) = (0, 0, 0);
        while let Some(next) = [theirs.get(i), was.get(j), is.get(k)].into_iter().flatten().min().copied() {
            let take = |places: &[(usize, &str)], list: &[Tag<'a>], at: &mut usize| {
                let here = list.get(*at).copied().filter(|_| places.get(*at) == Some(&next));
                *at += usize::from(here.is_some());
                here
            };
            let (file, base, now) = (take(&theirs, &lists.file, &mut i), take(&was, &lists.base, &mut j), take(&is, &lists.now, &mut k));
            match (file, base, now) {
                (Some(file), base, Some(now)) => self.element(&file, &base.unwrap_or(Tag::none(file.name)), &now, out),
                (Some(file), None, None) => self.keep(&[file], out),
                // One the kit writes though the file has none, and did before.
                (None, Some(base), Some(now)) if self.base.said(&base) == self.now.said(&now) => {}
                (None, _, Some(now)) => self.take_all(&now, out),
                (_, _, None) => {}
            }
        }
    }

    fn single(&self, name: &str) -> bool {
        self.grammar.of(name).is_some_and(|says| says.single)
    }
    fn last(&self, name: &str) -> bool {
        self.grammar.of(name).is_some_and(|says| says.last)
    }

    /// The element that one of the file's stands around, where it stands around nothing else, and none
    /// around it gives a prefix another meaning than the kit does.
    fn held(&self, file: &Tag<'a>) -> Option<Tag<'a>> {
        let held = self.grammar.of(file.name)?.around?;
        let silent = |tag: &&Tag<'a>| self.grammar.of(tag.name).is_some_and(|says| says.words == Words::Silent);
        let [_, here] = &self.spaces;
        let mut at = *file;
        for _ in 0..MAX_IDENTITY {
            if Attributes(at.attributes).any(|one| declares(one.name) && here.get(one.name).is_some_and(|space| *space != one.value)) {
                return None;
            }
            let children = self.file.children(&at);
            let mut inside = children.iter().filter(|tag| !silent(tag));
            let (one, None) = (*inside.next()?, inside.next()) else { return None };
            if one.name == held {
                return Some(one);
            }
            self.grammar.of(one.name).filter(|says| says.around == Some(held))?;
            at = one;
        }
        None
    }

    /// The elements `name` in one of the file's children, which the kit reads through what is around
    /// them. `None` where one stands in something it does not read through.
    fn within(&self, tag: &Tag<'a>, name: &str, depth: usize) -> Option<Vec<Tag<'a>>> {
        if tag.name == name {
            return Some(vec![*tag]);
        }
        if depth < MAX_DEPTH && self.grammar.of(tag.name).is_some_and(|says| says.around == Some(name)) {
            let inside = self.file.children(tag).into_iter().map(|child| self.within(&child, name, depth + 1));
            return inside.collect::<Option<Vec<_>>>().map(|all| all.concat());
        }
        let mut inside = Scan { text: self.file.text, at: tag.start, to: tag.end };
        (!inside.any(|(_, piece)| matches!(piece, Piece::Open { name: own, .. } if own == name))).then(Vec::new)
    }

    /// Whether the kit reads an element of the file's as a part of the one before.
    fn continues(&self, tag: &Tag<'a>) -> bool {
        let Some((Some((child, attribute, first)), Some(head))) = self.grammar.of(tag.name).map(|says| (says.joins, says.head)) else {
            return false;
        };
        let of = |tag: &Tag<'a>, name: &str| self.file.children(tag).into_iter().find(|child| child.name == name);
        of(tag, head).and_then(|head| of(&head, child)).is_some_and(|sign| sign.attribute(attribute) != Some(first))
    }

    /// Where those children are that another element of the file's may stand around (the cells of a
    /// row): each with its place among the children of the file and of `base`.
    fn cells(&self, lists: &Lists<'a>) -> Cells<'a> {
        let held = |tag: &Tag<'a>| self.grammar.of(tag.name).is_some_and(|says| says.held);
        let own = lists.base.iter().chain(&lists.now).chain(&lists.file).find(|tag| held(tag)).copied();
        let Some(name) = own.or_else(|| lists.file.iter().find_map(|tag| self.held(tag))).map(|tag| tag.name) else {
            return Cells::None;
        };
        let of = |list: &[Tag<'a>]| (0..list.len()).filter(|i| list[*i].name == name).collect::<Vec<_>>();
        let (was, is) = (of(&lists.base), of(&lists.now));
        let mut placed: Vec<Placed<'a>> = Vec::new();
        let mut count = 0;
        for (i, tag) in lists.file.iter().enumerate() {
            let Some(inside) = self.within(tag, name, 0) else { return Cells::Others };
            let Some(first) = inside.first() else { continue };
            let (before, follows) = (count, count > 0 && self.continues(first));
            for cell in &inside {
                count += usize::from(count == 0 || !self.continues(cell));
            }
            if count > was.len() {
                return Cells::Others;
            }
            let end = was.get(count - 1).map_or(0, |at| at + 1);
            match placed.last_mut().filter(|_| follows) {
                Some(last) => {
                    (last.file.end, last.base.end) = (i + 1, end);
                    last.held = last.held.filter(|_| count == before);
                }
                None => {
                    let held = if inside.len() > 1 {
                        None
                    } else if tag.name == name {
                        Some(*tag)
                    } else {
                        self.held(tag)
                    };
                    placed.push(Placed { file: i..i + 1, held, base: was.get(before).copied().unwrap_or(end)..end });
                }
            }
        }
        if count != was.len() {
            return Cells::Others;
        }
        // Those of the kit's two writings are each other as they stand, but where there are more or fewer
        // now, or what one of them was is in the place of another.
        let pairs: Vec<(usize, usize)> = was.iter().copied().zip(is.iter().copied()).collect();
        let said = pairs.iter().map(|(x, y)| (self.base.said(&lists.base[*x]), self.now.said(&lists.now[*y])));
        let changed: Vec<(u64, u64)> = said.filter(|(was, is)| was != is).collect();
        let moved = was.len() != is.len() || changed.iter().any(|(was, _)| changed.iter().any(|(_, is)| was == is));
        Cells::Placed(placed, (!moved).then_some(pairs))
    }

    /// One of them that the kit had as `base` and has as `now`. `still`: each of them is in its place.
    fn cell(&mut self, theirs: &[Tag<'a>], held: Option<Tag<'a>>, base: &Tag<'a>, now: &Tag<'a>, still: bool, out: &mut String) {
        let Some((first, further)) = theirs.split_first() else { return self.take_all(now, out) };
        let bare = held.is_some_and(|held| held.start == first.start);
        let Some(held) = held.filter(|_| bare || still) else { return self.take_all(now, out) };
        let begins = out.len();
        if bare {
            self.element(&held, base, now, out);
        } else {
            self.through(first, &held, base, now, out);
        }
        if further.is_empty() {
            return;
        }
        let Some((Some(head), counted, summed)) = self.grammar.of(now.name).map(|says| (says.head, says.counted, says.summed)) else { return };
        let of = |text: &'a str, place: Range<usize>, child: &str| properties(text, place, now.name, head, child);
        let one = |side: &Side<'a>, tag: &Tag<'a>, child: &str| of(side.text, tag.whole(), child).into_iter().next().flatten();
        // How many there are more of now than the others have, where that changed.
        let count = |tag: Option<Tag<'a>>, attribute: &str| tag.and_then(|tag| tag.attribute(attribute)?.parse::<usize>().ok()).unwrap_or(1);
        let own = counted.and_then(|(child, attribute)| {
            let is = count(one(&self.now, now, child), attribute);
            (is != count(one(&self.base, base, child), attribute)).then(|| {
                let others = further.iter().flat_map(|tag| of(self.file.text, tag.whole(), child));
                is.saturating_sub(others.map(|tag| count(tag, attribute)).sum())
            })
        });
        if own != Some(0) && !self.renames(&held, now) {
            self.keep(further, out);
            let same = |child: &str| {
                let said = |side: &Side<'a>, tag: &Tag<'a>| one(side, tag, child).map(|one| side.said(&one));
                said(&self.base, base) == said(&self.now, now)
            };
            if summed.is_some_and(|(child, _)| !same(child)) {
                self.parted(theirs, now, begins, out);
            }
            if let Some((own, (child, attribute))) = own.zip(counted) {
                let place = properties(out, begins..out.len(), now.name, head, child).into_iter().next().flatten().and_then(|tag| {
                    let value = tag.attribute(attribute)?;
                    let at = value.as_ptr() as usize - out.as_ptr() as usize;
                    Some(at..at + value.len())
                });
                if let Some(place) = place {
                    out.replace_range(place, &own.to_string());
                }
            }
            return;
        }
        // It is across less than those that continue it. The kit's properties say how much that is
        // alone, and nothing continues it then.
        let mut own = String::new();
        if let Some(head) = self.now.children(now).into_iter().find(|child| child.name == head) {
            self.take_all(&head, &mut own);
        }
        let cell = (Scan { text: out, at: begins, to: out.len() })
            .find_map(|(at, piece)| matches!(piece, Piece::Open { name, .. } if name == now.name).then_some(at.start))
            .and_then(|at| elements(out, at, out.len()).first().map(|cell| (cell.open, cell.close)));
        if let Some((open, close)) = cell {
            let place = elements(out, open, close).into_iter().find(|child| child.name == head).map_or(open..open, |head| head.start..head.end);
            out.replace_range(place, &own);
        }
    }

    /// Gives each of the cells that the kit has as `now`, in `out` from `begins`, its part of the size
    /// that this has.
    fn parted(&self, theirs: &[Tag<'a>], now: &Tag<'a>, begins: usize, out: &mut String) {
        let Some((Some(head), Some((child, attribute)))) = self.grammar.of(now.name).map(|says| (says.head, says.summed)) else { return };
        let (Some(first), Some(last)) = (theirs.first(), theirs.last()) else { return };
        let of = |side: &Side<'a>, place: Range<usize>| properties(side.text, place, now.name, head, child);
        let Some(new) = of(&self.now, now.whole()).into_iter().next().flatten() else { return };
        let Some((value, all)) = new.attribute(attribute).and_then(|value| Some((value, value.parse::<f64>().ok()?))) else { return };
        let own = of(&self.file, first.start..last.end);
        let places: Vec<Option<Range<usize>>> =
            properties(out, begins..out.len(), now.name, head, child).iter().map(|one| one.as_ref().map(Tag::whole)).collect();
        // What each of the file's says, and what it counts that in.
        let size = |tag: &Option<Tag<'a>>| {
            let tag = tag.as_ref()?;
            let value = tag.attribute(attribute)?;
            let number = value.trim_end_matches('%');
            let size = number.parse::<f64>().ok().filter(|size| size.is_finite() && *size > 0.0)?;
            let more: Vec<_> = Attributes(tag.attributes).filter(|one| one.name != attribute).map(|one| (one.name, one.value)).collect();
            Some((size, (number.len() == value.len(), more)))
        };
        let said: Vec<_> = own.iter().map(size).collect();
        let mut kinds = said.iter().flatten().map(|(_, kind)| kind);
        let first = kinds.next();
        let alike = kinds.all(|kind| Some(kind) == first);
        let mut sizes: Vec<f64> = said.iter().map(|one| one.as_ref().map_or(0.0, |(size, _)| if alike { *size } else { 1.0 })).collect();
        let (sum, count) = (sizes.iter().sum::<f64>(), said.iter().flatten().count());
        if let Some(first) = sizes.first_mut().filter(|size| **size <= 0.0) {
            *first = if count == 0 { 1.0 } else { sum / count as f64 };
        }
        if places.len() != sizes.len() {
            return;
        }
        let sum: f64 = sizes.iter().sum();
        let (mut before, mut parts) = (0.0, Vec::new());
        for size in sizes {
            let from = (all * before / sum).round();
            before += size;
            parts.push((size > 0.0).then(|| (all * before / sum).round() - from));
        }
        let text = self.now.text;
        let at = value.as_ptr() as usize - text.as_ptr() as usize;
        for (place, part) in places.into_iter().zip(parts).rev() {
            if let (Some(place), Some(part)) = (place, part) {
                out.replace_range(place, &format!("{}{part}{}", &text[new.start..at], &text[at + value.len()..new.end]));
            }
        }
    }

    /// Children of which the file has others than the kit, so that it is not certain which is which:
    /// what there is one of is merged, and the rest is the file's as long as nothing in it changed.
    fn apart(&mut self, lists: &Lists<'a>, out: &mut String) {
        let one = |tag: &Tag<'a>| self.grammar.of(tag.name).is_some_and(|says| says.single && says.around.is_none() && !says.held);
        let part = |list: &[Tag<'a>]| -> (Vec<Tag<'a>>, Vec<Tag<'a>>) { list.iter().copied().partition(one) };
        let ((file, theirs), (base, was), (now, is)) = (part(&lists.file), part(&lists.base), part(&lists.now));
        let same = was.len() == is.len() && was.iter().zip(&is).all(|(was, is)| self.base.said(was) == self.now.said(is));
        self.list(&Lists { file, base, now }, out);
        if same {
            theirs.iter().for_each(|tag| self.keep(&[*tag], out));
        } else {
            is.iter().for_each(|tag| self.take_all(tag, out));
        }
    }

    /// An element of the file's around `held`, which the kit had as `base` and has as `now`.
    fn through(&mut self, file: &Tag<'a>, held: &Tag<'a>, base: &Tag<'a>, now: &Tag<'a>, out: &mut String) {
        let text = self.file.text;
        let filled = self.base.sum(base.start, base.end) != self.now.sum(now.start, now.end)
            || self.base.spelled(base) != self.now.spelled(now)
            || self.base.objects(base) != self.now.objects(now);
        let mut done = file.lead;
        for (at, piece) in (Scan { text, at: file.start, to: held.start }) {
            let Piece::Open { name, attributes, .. } = piece else { continue };
            let Some(says) = self.grammar.of(name).filter(|_| filled && at.start >= done) else { continue };
            if says.spent {
                out.push_str(&text[done..at.start]);
                done = end_of(text, at.start, held.start);
            } else if let Some(one) = says.value.and_then(|value| Attributes(attributes).find(|one| one.name == value)) {
                let begins = one.whole.as_ptr() as usize - text.as_ptr() as usize;
                out.push_str(text[done..begins].trim_end());
                done = begins + one.whole.len();
            }
        }
        out.push_str(&text[done..held.lead]);
        self.element(held, base, now, out);
        out.push_str(&text[held.end..file.end]);
    }

    /// Which of the file's children stand for which of `base`'s, in order.
    fn align(&self, lists: &Lists<'a>, placed: &[Placed<'a>]) -> Vec<Chunk> {
        let (theirs, was) = (&lists.file, &lists.base);
        // A file that does not tell its paragraphs apart has them told apart by the kit alone.
        let told: HashSet<&str> = theirs.iter().filter(|tag| self.file.identity(tag).is_some()).map(|tag| tag.name).collect();
        let key = |side: &Side<'a>, tag: &Tag<'a>| {
            let words = if self.single(tag.name) { 0 } else { side.sum(tag.start, tag.end) };
            (tag.name, words, told.contains(tag.name).then(|| side.identity(tag)).flatten())
        };
        let a: Vec<_> = theirs.iter().map(|tag| key(&self.file, tag)).collect();
        let b: Vec<_> = was.iter().map(|tag| key(&self.base, tag)).collect();
        let mut out = Vec::new();
        let (mut i, mut j) = (0, 0);
        let sure: Vec<Chunk> = if placed.is_empty() {
            common(&a, &b).into_iter().map(|(x, y)| Chunk { file: x..x + 1, base: y..y + 1 }).collect()
        } else {
            placed.iter().map(|one| Chunk { file: one.file.clone(), base: one.base.clone() }).collect()
        };
        for chunk in sure {
            self.align_by_words(lists, i..chunk.file.start, j..chunk.base.start, &mut out);
            (i, j) = (chunk.file.end, chunk.base.end);
            out.push(chunk);
        }
        self.align_by_words(lists, i..a.len(), j..b.len(), &mut out);
        out
    }

    /// The same for children that are not alike as they stand: the words in them say which of the
    /// one side make up which of the other.
    fn align_by_words(&self, lists: &Lists<'a>, theirs: Range<usize>, was: Range<usize>, out: &mut Vec<Chunk>) {
        if theirs.is_empty() || was.is_empty() {
            for i in theirs.clone() {
                out.push(Chunk { file: i..i + 1, base: was.start..was.start });
            }
            out.extend(was.map(|j| Chunk { file: theirs.start..theirs.start, base: j..j + 1 }));
            return;
        }
        let flat = |side: &Side<'a>, list: &[Tag<'a>], range: Range<usize>| {
            let (mut words, mut of) = (Vec::new(), Vec::new());
            for (i, tag) in list.iter().enumerate().take(range.end).skip(range.start) {
                side.words(tag.start, tag.end, &mut |word| {
                    words.push(word);
                    of.push(i);
                });
            }
            (words, of)
        };
        let (a, of_a) = flat(&self.file, &lists.file, theirs.clone());
        let (b, of_b) = flat(&self.base, &lists.base, was.clone());
        let mut next = (theirs.start, was.start);
        let mut current: Option<Chunk> = None;
        let mut close = |current: &mut Option<Chunk>, out: &mut Vec<Chunk>| {
            if let Some(chunk) = current.take() {
                self.align_by_name(lists, next.0..chunk.file.start, next.1..chunk.base.start, out);
                next = (chunk.file.end, chunk.base.end);
                out.push(chunk);
            }
        };
        for (x, y) in common(&a, &b) {
            let (Some(&i), Some(&j)) = (of_a.get(x), of_b.get(y)) else { continue };
            match &mut current {
                Some(chunk) if i < chunk.file.end || j < chunk.base.end => {
                    chunk.file.end = chunk.file.end.max(i + 1);
                    chunk.base.end = chunk.base.end.max(j + 1);
                }
                _ => {
                    close(&mut current, out);
                    current = Some(Chunk { file: i..i + 1, base: j..j + 1 });
                }
            }
        }
        close(&mut current, out);
        self.align_by_name(lists, next.0..theirs.end, next.1..was.end, out);
    }

    /// The same for children of which none has a word that is in the other side.
    fn align_by_name(&self, lists: &Lists<'a>, theirs: Range<usize>, was: Range<usize>, out: &mut Vec<Chunk>) {
        let one = |i: usize, j: usize| Chunk { file: i..i + 1, base: j..j + 1 };
        let like = |i: usize, j: usize| {
            let (Some(a), Some(b)) = (lists.file.get(i), lists.base.get(j)) else { return false };
            a.name == b.name && (self.grammar.of(a.name).is_none_or(|says| says.half.is_none()) || self.file.identity(a) == self.base.identity(b))
        };
        if theirs.len() == was.len() && theirs.clone().zip(was.clone()).all(|(i, j)| like(i, j)) {
            out.extend(theirs.zip(was).map(|(i, j)| one(i, j)));
            return;
        }
        let mute = |side: &Side<'a>, tag: Option<&Tag<'a>>| tag.is_none_or(|tag| side.letters(tag).is_empty());
        let quiet = |i: usize| mute(&self.file, lists.file.get(i));
        let still = |j: usize| mute(&self.base, lists.base.get(j));
        if !theirs.clone().all(quiet) && !was.clone().all(still) {
            // The one was written another way: they stand for each other as a whole.
            out.push(Chunk { file: theirs, base: was });
            return;
        }
        let mut next = was.start;
        for i in theirs.clone() {
            match (next..was.end).find(|j| like(i, *j) && quiet(i) && still(*j)) {
                Some(j) => {
                    out.extend((next..j).map(|j| Chunk { file: i..i, base: j..j + 1 }));
                    out.push(one(i, j));
                    next = j + 1;
                }
                None => out.push(Chunk { file: i..i + 1, base: next..next }),
            }
        }
        out.extend((next..was.end).map(|j| Chunk { file: theirs.end..theirs.end, base: j..j + 1 }));
    }

    /// How alike two children of the kit's writings are; nothing where one cannot be the other.
    fn alike(&self, base: &Tag<'a>, now: &Tag<'a>) -> f32 {
        if base.name != now.name {
            return 0.0;
        }
        let id = self.base.identity(base);
        if (id.is_some() && id == self.now.identity(now)) || self.single(base.name) {
            return 3.0;
        }
        if self.grammar.of(base.name).is_some_and(|says| says.half.is_some()) {
            return 0.0;
        }
        let (a, b) = (self.base.letters(base), self.now.letters(now));
        let most = a.len().max(b.len());
        if most == 0 {
            return 0.4;
        }
        let start = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
        let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(a, b)| a == b).count();
        0.1 + (start + end) as f32 / most as f32
    }

    /// Which children of `base` are which of `now`, for those that are not the same.
    fn pair(&self, lists: &Lists<'a>, was: Range<usize>, is: Range<usize>, out: &mut Vec<(usize, usize)>) {
        if was.is_empty() || is.is_empty() {
            return;
        }
        if was.len().saturating_mul(is.len()) > MAX_PAIRS {
            // By what tells them apart; else one after the other, where there are as many.
            let ids = |side: &Side<'a>, list: &[Tag<'a>], range: &Range<usize>, none: usize| -> Vec<(&'a str, Result<Cow<'a, str>, usize>)> {
                let tags = list.iter().enumerate().take(range.end).skip(range.start);
                tags.map(|(i, tag)| (tag.name, side.identity(tag).ok_or(2 * i + none))).collect()
            };
            let (a, b) = (ids(&self.base, &lists.base, &was, 0), ids(&self.now, &lists.now, &is, 1));
            let told = common(&a, &b);
            if !told.is_empty() {
                let (mut i, mut j) = (was.start, is.start);
                for (x, y) in told {
                    let (x, y) = (was.start + x, is.start + y);
                    self.pair(lists, i..x, j..y, out);
                    out.push((x, y));
                    (i, j) = (x + 1, y + 1);
                }
                self.pair(lists, i..was.end, j..is.end, out);
            } else if was.len() == is.len() {
                out.extend(was.zip(is));
            }
            return;
        }
        let (rows, columns) = (was.len(), is.len());
        let mut weight = vec![0f32; rows * columns];
        for i in 0..rows {
            for j in 0..columns {
                if let (Some(a), Some(b)) = (lists.base.get(was.start + i), lists.now.get(is.start + j)) {
                    weight[i * columns + j] = self.alike(a, b);
                }
            }
        }
        // The best sum of the pairs from here on.
        let at = |i: usize, j: usize| i * (columns + 1) + j;
        let mut best = vec![0f32; (rows + 1) * (columns + 1)];
        for i in (0..rows).rev() {
            for j in (0..columns).rev() {
                let own = weight[i * columns + j];
                let with = if own > 0.0 { own + best[at(i + 1, j + 1)] } else { 0.0 };
                best[at(i, j)] = with.max(best[at(i + 1, j)]).max(best[at(i, j + 1)]);
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < rows && j < columns {
            let own = weight[i * columns + j];
            if own > 0.0 && best[at(i, j)] == own + best[at(i + 1, j + 1)] {
                out.push((was.start + i, is.start + j));
                (i, j) = (i + 1, j + 1);
            } else if best[at(i, j)] == best[at(i + 1, j)] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }

    /// An element of `now` that is a piece of what the file has as `theirs`, or was put together
    /// from those: with the properties the file gives them that the kit does not know. `was` is how the
    /// kit read those, `base` that of them it is. `new`: it may be none of theirs, and is none where the
    /// words are others.
    fn derived(&mut self, theirs: &[Tag<'a>], was: &[Tag<'a>], base: &Tag<'a>, now: &Tag<'a>, new: bool, out: &mut String) {
        // The end of a paragraph is no word of a piece of it.
        let words = |side: &Side<'a>, tag: &Tag<'a>| side.letters(tag).into_iter().filter(|word| !new || *word < SIGN).collect::<Vec<_>>();
        let letters = words(&self.now, now);
        let holds = |a: &[u32], b: &[u32]| b.is_empty() || a.windows(b.len()).any(|there| there == b);
        // One with namespaces of its own keeps what is in it.
        let mut from: Vec<&Tag<'a>> =
            theirs.iter().filter(|tag| tag.name == now.name && !Attributes(tag.attributes).any(|one| declares(one.name))).collect();
        // Of several, one that is in a frame, or in none, as this is.
        if self.grammar.turns && from.len() > 1 {
            let framed = self.framed(&self.now, now);
            if from.iter().any(|tag| self.framed(&self.file, tag) == framed) {
                from.retain(|tag| self.framed(&self.file, tag) == framed);
            }
        }
        let first = from.first().copied();
        let near = from.into_iter().find(|tag| {
            let own = words(&self.file, tag);
            !own.is_empty() && (holds(&own, &letters) || holds(&letters, &own))
        });
        let source = near.or(first.filter(|_| !new));
        // What the kit read of the one in a frame says nothing of what the file has in the other.
        let base = match source {
            Some(source) if self.grammar.turns && self.framed(&self.base, base) != self.framed(&self.file, source) => {
                was.iter().find(|tag| tag.name == base.name && self.framed(&self.base, tag) != self.framed(&self.base, base)).unwrap_or(base)
            }
            _ => base,
        };
        let begins = out.len();
        self.piece(source.copied(), base, now, out);
        if let Some(source) = source.filter(|_| self.odd.is_none() && self.grammar.likes) {
            let piece = self.signed(source, was, out[begins..].to_owned());
            out.truncate(begins);
            out.push_str(&piece);
        }
    }

    /// The text of a piece of the file's `source` with its own signs for those the kit reads as others,
    /// where the piece is in it word by word and the sign is as the kit wrote it in `was`. Each of the
    /// file's is in one piece: another like it is a new one.
    fn signed(&mut self, source: &Tag<'a>, was: &[Tag<'a>], mut piece: String) -> String {
        let read = |side: &Side<'_>, from: usize, to: usize| {
            let (mut words, mut signs) = (Vec::new(), Vec::new());
            side.each(from, to, &mut |word, among| match among {
                Among::End => {}
                among => {
                    if let Among::Sign(at) = among {
                        signs.push((words.len(), at));
                    }
                    words.push(word);
                }
            });
            (words, signs)
        };
        let (theirs, there) = read(&self.file, source.start, source.end);
        let like = |at: usize| self.likes(self.file.text, at);
        if !there.iter().any(|(_, at)| like(*at)) {
            return piece;
        }
        let (words, signs) = read(&Side { text: &piece, grammar: self.grammar, leads: None, seen: Rc::default() }, 0, piece.len());
        if words.is_empty() || words.len() > theirs.len() {
            return piece;
        }
        let places: Vec<usize> = theirs.windows(words.len()).enumerate().filter(|(_, own)| *own == words).map(|(at, _)| at).collect();
        // How the kit wrote each of the file's.
        let mut written: HashMap<usize, &str> = HashMap::new();
        for base in was {
            let (words, signs) = read(&self.base, base.start, base.end);
            let [front, back] = both_ways(&words, &theirs);
            for (word, _) in &there {
                let own = front.get(word).filter(|own| Some(*own) == back.get(word));
                if let Some((_, at)) = own.and_then(|own| signs.iter().find(|(word, _)| word == own)) {
                    written.entry(*word).or_insert(&self.base.text[*at..end_of(self.base.text, *at, base.end)]);
                }
            }
        }
        let whole = |at: usize| &self.file.text[at..end_of(self.file.text, at, source.end)];
        let mut given = Vec::new();
        for (nth, at) in signs.into_iter().rev().filter(|(_, at)| !self.likes(&piece, *at)).collect::<Vec<_>>() {
            let sign = at..end_of(&piece, at, piece.len());
            let own = |place: &usize| {
                let (word, at) = there.iter().find(|(word, _)| *word == place + nth)?;
                (like(*at) && written.get(word) == Some(&&piece[sign.clone()])).then_some(*at)
            };
            let Some(own) = places.iter().map(own).collect::<Option<Vec<_>>>() else { continue };
            // Where the words are there twice, both have to say the same.
            let same = own.iter().all(|at| own.first().is_some_and(|first| whole(*at) == whole(*first)));
            if let Some(at) = own.into_iter().filter(|_| same).find(|at| !self.given.contains(at) && !given.contains(at)) {
                piece.replace_range(sign, whole(at));
                given.push(at);
            }
        }
        self.given.extend(given);
        piece
    }

    /// Whether the sign at `at` is one the kit reads as another.
    fn likes(&self, text: &str, at: usize) -> bool {
        let name = text[at + 1..].split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>')).next();
        name.and_then(|name| self.grammar.of(name)).is_some_and(|says| says.like.is_some())
    }

    /// The piece itself, with what the file's `source` says of it.
    fn piece(&mut self, source: Option<Tag<'a>>, base: &Tag<'a>, now: &Tag<'a>, out: &mut String) {
        let head = self.grammar.of(now.name).and_then(|says| says.head);
        let of = |side: &Side<'a>, tag: &Tag<'a>| side.children(tag).into_iter().find(|child| Some(child.name) == head);
        let Some((source, own)) = source.and_then(|tag| Some((tag, of(&self.file, &tag)?))) else {
            return self.take_all(now, out);
        };
        if own.attributes.is_empty() && self.file.children(&own).is_empty() {
            return self.take_all(now, out);
        }
        match self.room.checked_sub(own.end - own.start) {
            Some(room) => self.room = room,
            None => {
                self.odd = Some(Odd::Size);
                return;
            }
        }
        // Its properties are the first of what is in it, or the last.
        let leads = self.file.children(&source).first().is_some_and(|child| child.start == own.start);
        let (was, is) = (of(&self.base, base), of(&self.now, now));
        let mut merged = String::new();
        if was.is_none() && is.is_none() {
            self.keep(&[own], &mut merged);
        } else if let Some(is) = &is {
            self.element(&own, &was.unwrap_or(Tag::none(own.name)), is, &mut merged);
        } else if let Some(was) = &was {
            self.rest(&own, was, &mut merged);
        }
        match is {
            Some(is) => {
                self.take(now.start, is.start, out);
                out.push_str(&merged);
                self.take(is.end, now.end, out);
            }
            None if now.empty() => {
                let mut tag = String::new();
                self.take_all(now, &mut tag);
                out.push_str(tag.trim_end_matches("/>"));
                out.push_str(&format!(">{merged}</{}>", now.name));
            }
            None => {
                let at = if leads { now.open } else { now.close };
                self.take(now.start, at, out);
                out.push_str(&merged);
                self.take(at, now.end, out);
            }
        }
    }

    /// What became of each child of `base` in `now`.
    fn fate(&self, lists: &Lists<'a>, still: Option<Vec<(usize, usize)>>) -> Fate {
        // Those before and after all that changed are written the same: a number each will do.
        let same = |(was, is): &(&Tag<'a>, &Tag<'a>)| self.literal && self.base.raw(was) == self.now.raw(is);
        let start = lists.base.iter().zip(&lists.now).take_while(same).count();
        let end = lists.base[start..].iter().rev().zip(lists.now[start..].iter().rev()).take_while(same).count();
        let said = |side: &Side<'a>, list: &[Tag<'a>]| -> Vec<u64> {
            let between = list[start..list.len() - end].iter().map(|tag| side.said(tag));
            (0..start as u64).chain(between).chain((0..end as u64).rev().map(|i| u64::MAX - i)).collect()
        };
        let (was, is) = (said(&self.base, &lists.base), said(&self.now, &lists.now));
        let mut out =
            Fate { to: vec![None; was.len()], from: vec![None; is.len()], same: vec![false; was.len()], moved: HashMap::new(), is: Vec::new() };
        let mut pairs = Vec::new();
        let (mut i, mut j) = (0, 0);
        let sure = still.unwrap_or_else(|| common(&was, &is));
        for (x, y) in sure {
            self.pair(lists, i..x, j..y, &mut pairs);
            pairs.push((x, y));
            (i, j) = (x + 1, y + 1);
        }
        self.pair(lists, i..was.len(), j..is.len(), &mut pairs);
        for (x, y) in pairs {
            out.to[x] = Some(y);
            out.from[y] = Some(x);
            out.same[x] = was[x] == is[y];
        }
        self.reframe(lists, &mut out);
        out.moved = was.into_iter().enumerate().filter(|(x, _)| out.to[*x].is_none()).map(|(x, said)| (said, x)).collect();
        out.is = is;
        out
    }

    /// Of two frames written the same, the one in `now` is that before the element it stands before.
    fn reframe(&self, lists: &Lists<'a>, fate: &mut Fate) {
        if !self.grammar.turns {
            return;
        }
        for y in 1..fate.from.len() {
            let (Some(own), Some(x)) = (fate.from[y - 1], fate.from[y].and_then(|x| x.checked_sub(1))) else { continue };
            let alike = |one: usize, other: usize| self.base.said(&lists.base[one]) == self.base.said(&lists.base[other]);
            if own != x && fate.to[x].is_none() && self.framed(&self.base, &lists.base[x]) && alike(own, x) {
                (fate.to[own], fate.to[x], fate.from[y - 1]) = (None, Some(y - 1), Some(x));
                (fate.same[x], fate.same[own]) = (fate.same[own], false);
            }
        }
    }

    /// Children that follow one another.
    fn list(&mut self, lists: &Lists<'a>, out: &mut String) {
        let (theirs, was, is) = (&lists.file, &lists.base, &lists.now);
        let (placed, still) = match self.cells(lists) {
            Cells::None => (Vec::new(), None),
            Cells::Others => return self.apart(lists, out),
            Cells::Placed(placed, still) => (placed, still),
        };
        let followed = still.is_some();
        let mut fate = self.fate(lists, still);
        let chunks = self.align(lists, &placed);
        // Where the file has each child of `base`, and what it alone has before each and at the end.
        let mut of: Vec<Option<&Chunk>> = vec![None; was.len()];
        let mut alone: Vec<Vec<usize>> = vec![Vec::new(); was.len() + 1];
        // Of that, what stands before everything and after it, and the properties `now` is the first to
        // have too.
        let (mut head, mut tail): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
        let mut firsts: HashMap<usize, usize> = HashMap::new();
        for chunk in &chunks {
            of[chunk.base.clone()].fill(Some(chunk));
            for i in chunk.file.clone().filter(|_| chunk.base.is_empty()) {
                let name = theirs[i].name;
                let new = is.iter().zip(&fate.from).position(|(tag, from)| from.is_none() && tag.name == name && self.single(name));
                match new {
                    Some(y) => {
                        firsts.insert(y, i);
                    }
                    None if self.last(name) => tail.push(i),
                    // Properties stand where all that follows one another does not.
                    None if chunk.base.start == 0 && theirs[..=i].iter().all(|tag| self.single(tag.name)) => head.push(i),
                    None if chunk.base.start == was.len() && theirs[i..].iter().all(|tag| self.single(tag.name)) => tail.push(i),
                    None => alone[chunk.base.start].push(i),
                }
            }
        }
        // A cell, and whether the file has it as several.
        let cell = |x: usize| placed.iter().find(|one| one.base.contains(&x));
        let joined = |x: usize| cell(x).is_some_and(|one| one.file.len() > 1);
        // Its own chunk of the file's: neither side has it in pieces.
        let one = |x: usize| of[x].filter(|chunk| chunk.file.len() == 1 && chunk.base.len() == 1).map(|chunk| chunk.file.start);
        head.iter().for_each(|i| self.keep(&theirs[*i..=*i], out));
        let mut next = 0;
        let mut written: Option<usize> = None;
        for (y, tag) in is.iter().enumerate() {
            let Some(x) = fate.from[y] else {
                if let Some(i) = firsts.get(&y) {
                    self.element(&theirs[*i], &Tag::none(tag.name), tag, out);
                } else if let Some(chunk) =
                    fate.moved.remove(&fate.is[y]).and_then(|x| of[x].filter(|chunk| chunk.base.len() == 1 && (chunk.file.len() == 1 || joined(x))))
                {
                    // One that moved is the file's too.
                    self.keep(&theirs[chunk.file.clone()], out);
                } else {
                    // Split off one of its neighbours, or new.
                    let beside = [y.checked_sub(1), Some(y + 1)].into_iter().flatten().filter_map(|y| fate.from.get(y).copied().flatten());
                    let near = beside.filter(|x| !fate.same[*x] && !joined(*x) && was[*x].name == tag.name).find_map(|x| Some((x, of[x]?)));
                    match near {
                        Some((x, chunk)) => self.derived(&theirs[chunk.file.clone()], &was[chunk.base.clone()], &was[x], tag, true, out),
                        None => self.take_all(tag, out),
                    }
                }
                continue;
            };
            while next <= x {
                self.between(theirs, &alone[next], &fate, next, out);
                // The properties that went, but for what only the file knows of them.
                if let Some(i) = one(next).filter(|_| fate.to[next].is_none()) {
                    self.rest(&theirs[i], &was[next], out);
                }
                next += 1;
            }
            match of[x] {
                None => self.take_all(tag, out),
                Some(chunk) if written == Some(chunk.base.start) => {}
                Some(chunk) => {
                    let first = fate.to[chunk.base.start];
                    let whole = chunk.base.clone().enumerate().all(|(k, x)| fate.same[x] && fate.to[x] == first.map(|first| first + k));
                    if whole {
                        written = Some(chunk.base.start);
                        self.keep(&theirs[chunk.file.clone()], out);
                    } else if let Some(cell) = cell(x) {
                        self.cell(&theirs[chunk.file.clone()], cell.held, &was[x], tag, followed, out);
                    } else if let Some(i) = one(x) {
                        self.element(&theirs[i], &was[x], tag, out);
                    } else {
                        self.derived(&theirs[chunk.file.clone()], &was[chunk.base.clone()], &was[x], tag, false, out);
                    }
                }
            }
            while next <= x + 1 {
                self.between(theirs, &alone[next], &fate, next, out);
                next += 1;
            }
        }
        while next <= was.len() {
            self.between(theirs, &alone[next], &fate, next, out);
            if let Some(i) = (next < was.len()).then(|| one(next)).flatten() {
                self.rest(&theirs[i], &was[next], out);
            }
            next += 1;
        }
        tail.iter().for_each(|i| self.keep(&theirs[*i..=*i], out));
    }

    /// Writes what only the file has before the child `at` of `base`, where one beside it stayed;
    /// what there is one of at most stays as long as what it is in.
    fn between(&self, theirs: &[Tag<'a>], alone: &[usize], fate: &Fate, at: usize, out: &mut String) {
        let stays = |x: Option<usize>| x.and_then(|x| fate.to.get(x)).copied().flatten().is_some();
        let near = fate.to.is_empty() || stays(at.checked_sub(1)) || stays(Some(at));
        for i in alone.iter().filter(|i| near || self.single(theirs[**i].name)) {
            self.keep(&theirs[*i..=*i], out);
        }
    }
}

/// Where the children are that another element of the file's may stand around.
enum Cells<'a> {
    /// There are none.
    None,
    /// The file has others than the kit.
    Others,
    /// Each in the file and in `base`; and in `base` and `now`, where each is in its place still.
    Placed(Vec<Placed<'a>>, Option<Vec<(usize, usize)>>),
}

/// One of them, or several where the file has them in one: the children of the file's that they are, or
/// are in, and those of `base`. More than one of the file's are one cell and what continues it.
struct Placed<'a> {
    file: Range<usize>,
    /// The first of the file's, where it is one of `base`'s, bare or in another.
    held: Option<Tag<'a>>,
    base: Range<usize>,
}

/// What became of the children of `base` in `now`.
struct Fate {
    /// Which child of `now` each of `base` is.
    to: Vec<Option<usize>>,
    /// The same the other way round.
    from: Vec<Option<usize>>,
    /// Whether each says what it did.
    same: Vec<bool>,
    /// Those that are not in `now` where they were, by what they say.
    moved: HashMap<u64, usize>,
    /// What each of `now` says.
    is: Vec<u64>,
}

/// Which of `a` each of `b` is, looked for from the front and from the back.
fn both_ways(a: &[u32], b: &[u32]) -> [HashMap<usize, usize>; 2] {
    let turned = |list: &[u32]| list.iter().rev().copied().collect::<Vec<_>>();
    let back = common(&turned(a), &turned(b)).into_iter().map(|(x, y)| (b.len() - 1 - y, a.len() - 1 - x)).collect();
    [common(a, b).into_iter().map(|(x, y)| (y, x)).collect(), back]
}

/// The words side by side that are the one at `at`.
fn run(words: &[u32], at: usize) -> Range<usize> {
    let same = |word: &&u32| **word == words[at];
    at - words[..at].iter().rev().take_while(same).count()..at + words[at..].iter().take_while(same).count()
}

/// The pairs that stand in both lists in one order, as many as there are; fewer where the lists
/// have little in common.
fn common<T: Eq + Hash>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let start = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let mut out: Vec<(usize, usize)> = (0..start).map(|i| (i, i)).collect();
    let (inner_a, inner_b) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    if !inner_a.is_empty() && !inner_b.is_empty() {
        let inner = edits(inner_a, inner_b).unwrap_or_else(|| by_the_rare(inner_a, inner_b));
        out.extend(inner.into_iter().map(|(x, y)| (start + x, start + y)));
    }
    out.extend((0..end).rev().map(|i| (a.len() - 1 - i, b.len() - 1 - i)));
    out
}

/// The most pairs there are (Myers' algorithm); `None` where more than [`MAX_EDITS`] differ.
fn edits<T: Eq>(a: &[T], b: &[T]) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let most = (a.len() + b.len()).min(MAX_EDITS) as isize;
    let same = |x: isize, y: isize| a.get(x as usize).zip(b.get(y as usize)).is_some_and(|(a, b)| a == b);
    // The furthest place in `a` on each diagonal, and what that was before each round.
    let middle = most + 1;
    let mut far = vec![0isize; (2 * most + 3) as usize];
    let mut before: Vec<Vec<isize>> = Vec::new();
    let down = |k: isize, d: isize, left: isize, right: isize| k == -d || (k != d && left < right);
    let mut done = None;
    'rounds: for d in 0..=most {
        before.push(far[(middle - d - 1) as usize..=(middle + d + 1) as usize].to_vec());
        for k in (-d..=d).step_by(2) {
            let (left, right) = (far[(middle + k - 1) as usize], far[(middle + k + 1) as usize]);
            let mut x = if down(k, d, left, right) { right } else { left + 1 };
            while x < n && x - k < m && same(x, x - k) {
                x += 1;
            }
            far[(middle + k) as usize] = x;
            if x >= n && x - k >= m {
                done = Some(d);
                break 'rounds;
            }
        }
    }
    let mut out = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=done?).rev() {
        let far = &before[d as usize];
        let at = |k: isize| far.get((k + d + 1) as usize).copied().unwrap_or(0);
        let k = x - y;
        let from = if down(k, d, at(k - 1), at(k + 1)) { k + 1 } else { k - 1 };
        let start = at(from);
        // Where the pairs of this round begin: one step from where the last one ended.
        let begins = if from > k { start } else { start + 1 };
        while x > begins {
            (x, y) = (x - 1, y - 1);
            out.push((x as usize, y as usize));
        }
        (x, y) = (start, start - from);
    }
    while x > 0 && y > 0 {
        (x, y) = (x - 1, y - 1);
        out.push((x as usize, y as usize));
    }
    out.reverse();
    Some(out)
}

/// For lists with little in common: the pairs of what each has once, and those between them.
fn by_the_rare<T: Eq + Hash>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let mut seen: HashMap<&T, [Option<usize>; 2]> = HashMap::new();
    let mut often: HashSet<&T> = HashSet::new();
    for (side, list) in [a, b].into_iter().enumerate() {
        for (i, one) in list.iter().enumerate() {
            if seen.entry(one).or_default()[side].replace(i).is_some() {
                often.insert(one);
            }
        }
    }
    let mut rare: Vec<(usize, usize)> = seen.into_iter().filter(|(one, _)| !often.contains(one)).filter_map(|(_, [x, y])| x.zip(y)).collect();
    rare.sort_unstable();
    // The longest run of them that is in order on the other side too: the last of the best run of
    // each length, and what stands before each.
    let mut last: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; rare.len()];
    for (i, (_, y)) in rare.iter().enumerate() {
        let length = last.partition_point(|j| rare[*j].1 < *y);
        before[i] = length.checked_sub(1).map(|length| last[length]);
        if length == last.len() {
            last.push(i);
        } else {
            last[length] = i;
        }
    }
    let mut run = Vec::new();
    let mut at = last.last().copied();
    while let Some(i) = at {
        run.push(rare[i]);
        at = before[i];
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let ends = std::iter::once((a.len(), b.len()));
    for (x, y) in run.into_iter().rev().chain(ends) {
        let gap = edits(&a[i..x], &b[j..y]).unwrap_or_default();
        out.extend(gap.into_iter().map(|(p, q)| (i + p, j + q)));
        if x < a.len() && y < b.len() {
            out.push((x, y));
            (i, j) = (x + 1, y + 1);
        }
    }
    out
}

#[cfg(test)]
mod tests;
