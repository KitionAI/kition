// Copied from kition-sdk crates/kition-kdm/src/ids.rs by scripts/sync-kit-host.mjs; change it there, not here.
use std::fmt;

use uuid::Uuid;

use crate::{KdmError, Result};

/// Ids in a reproducible build, for tests and sample builds only: with the Cargo feature
/// `reproducible-ids` **and** `KITION_REPRODUCIBLE_IDS` (a number, the seed) set, new document
/// ids, actors and object ids are counted from the seed instead of drawn at random, so the same
/// steps save the same bytes. A kit enables the feature in its `[dev-dependencies]` only (tests,
/// examples that build samples), never in `[dependencies]`: a shipped kit cannot count ids, since
/// two processes counting from one seed would mint the same ids. `SOURCE_DATE_EPOCH`, which
/// hosts pass to kits for timestamps, never changes ids, and no host passes
/// `KITION_REPRODUCIBLE_IDS` (kit process protocol, section 3). Never on the web: the page has no
/// environment.
mod reproducible {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    #[cfg(all(feature = "reproducible-ids", not(target_arch = "wasm32")))]
    fn epoch() -> Option<u64> {
        static SEED: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
        *SEED.get_or_init(|| std::env::var("KITION_REPRODUCIBLE_IDS").ok().and_then(|value| value.trim().parse::<u64>().ok()))
    }

    #[cfg(not(all(feature = "reproducible-ids", not(target_arch = "wasm32"))))]
    fn epoch() -> Option<u64> {
        None
    }

    /// SplitMix64: one well-mixed value from a seed.
    pub(super) fn mix(seed: u64) -> u64 {
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The next counted value, in a reproducible build.
    pub(super) fn next() -> Option<u64> {
        let epoch = epoch()?;
        Some(mix(epoch ^ mix(NEXT.fetch_add(1, Ordering::Relaxed))))
    }

    /// A version 7 shaped UUID of the next counted values, in a reproducible build.
    pub(super) fn uuid() -> Option<uuid::Uuid> {
        let high = next()?;
        let low = mix(high);
        let high = (high & 0xFFFF_FFFF_FFFF_0FFF) | 0x0000_0000_0000_7000;
        let low = (low & 0x3FFF_FFFF_FFFF_FFFF) | 0x8000_0000_0000_0000;
        Some(uuid::Uuid::from_u64_pair(high, low))
    }
}

/// A new line of changes (plan 2026-11-24, section 1.3): a UUID v7, or counted in a reproducible
/// build ([`reproducible`]).
pub(crate) fn new_lineage() -> [u8; 16] {
    *reproducible::uuid().unwrap_or_else(Uuid::now_v7).as_bytes()
}

/// A document's durable identity. Renaming or moving its file never changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocId(Uuid);

impl DocId {
    /// A new id: UUID v7, or counted in a reproducible build ([`reproducible`]).
    pub fn new() -> Self {
        Self(reproducible::uuid().unwrap_or_else(Uuid::now_v7))
    }

    pub fn parse(text: &str) -> Result<Self> {
        Uuid::parse_str(text).map(Self).map_err(|error| KdmError::Encoding(error.to_string()))
    }
}

impl Default for DocId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for DocId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The identity of one writable KDM state session: the session that wrote a change, recorded in it.
/// Two sessions never share one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ActorId(u64);

impl ActorId {
    /// A random actor, or a counted one in a reproducible build ([`reproducible`]). The top bit
    /// is cleared, so an actor is never `u64::MAX`.
    pub fn random() -> Self {
        Self(reproducible::next().unwrap_or_else(|| Uuid::new_v4().as_u64_pair().0) >> 1)
    }

    pub fn from_u64(value: u64) -> Result<Self> {
        if value == u64::MAX {
            return Err(KdmError::Encoding("actor id u64::MAX is reserved".into()));
        }
        Ok(Self(value))
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

/// The stable identity of one object in a document, unique across all KDM states.
///
/// An id is text; ids compare by their UTF-8 bytes. [`ObjectId::new`] mints a UUID v7 and writes
/// it in the compact form ([`ObjectId::from_u128`]): 22 base-62 digits. An id in that form, or a
/// UUID in lowercase hyphenated form (the form ids were minted in before 2026-12-17, which every
/// reader still takes), is held inline, without an allocation of its own: a document of a million
/// objects holds a million of them, and a list of ids as many again.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ObjectId(IdText);

#[derive(Clone, PartialEq, Eq, Hash)]
enum IdText {
    /// An id in the compact form ([`compact_value`]), its ASCII bytes. An id of that form is
    /// always held this way, so equal ids are equal values.
    Compact([u8; COMPACT_LEN]),
    /// A UUID in lowercase hyphenated form ([`is_lower_uuid`]), its ASCII bytes; likewise.
    Uuid([u8; 36]),
    Text(Box<str>),
}

/// The digits of the compact form, in ASCII order: base 62, so `0` is 0 and `z` is 61.
const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// The length of the compact form: 62^22 > 2^128, so every 128-bit value has 22 digits.
pub(crate) const COMPACT_LEN: usize = 22;

/// The compact form of a 128-bit value: its base-62 digits ([`DIGITS`]), most significant
/// first, left-padded with `0` to [`COMPACT_LEN`]. Since the digits are in ASCII order and the
/// width is fixed, two ids in this form compare by their bytes as their values compare, so ids
/// minted later (UUID v7: the time first) sort later.
pub(crate) fn compact_text(value: u128) -> [u8; COMPACT_LEN] {
    let mut text = [b'0'; COMPACT_LEN];
    let mut rest = value;
    for slot in text.iter_mut().rev() {
        let digit = usize::try_from(rest % 62).unwrap_or_default();
        *slot = DIGITS.get(digit).copied().unwrap_or(b'0');
        rest /= 62;
    }
    text
}

/// The value of a digit of the compact form.
fn digit_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'Z' => Some(byte - b'A' + 10),
        b'a'..=b'z' => Some(byte - b'a' + 36),
        _ => None,
    }
}

/// The 128-bit value of `text` in the compact form ([`compact_text`]): exactly [`COMPACT_LEN`]
/// digits of [`DIGITS`] whose value fits 128 bits; `None` for any other text. Each value has one
/// such text, so `compact_text(compact_value(text)?) == text`.
pub(crate) fn compact_value(text: &[u8]) -> Option<u128> {
    if text.len() != COMPACT_LEN {
        return None;
    }
    text.iter().try_fold(0_u128, |value, byte| value.checked_mul(62)?.checked_add(u128::from(digit_value(*byte)?)))
}

/// Whether `text` is a UUID in lowercase hyphenated form (`8-4-4-4-12` lowercase hex digits):
/// exactly the text a UUID parser reads back as itself.
pub(crate) fn is_lower_uuid(text: &[u8]) -> bool {
    text.len() == 36
        && text.iter().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// Whether a 128-bit value has the version (7) and variant (RFC 9562) bits of a UUID v7, as every
/// id [`ObjectId::new`] mints has (a counted one in a reproducible build too).
fn is_v7(value: u128) -> bool {
    (value >> 76) & 0xF == 7 && (value >> 62) & 0b11 == 0b10
}

/// Whether a 128-bit value has the version (8) and variant (RFC 9562) bits of a UUID v8, as every
/// id [`ObjectId::derived`] makes has.
fn is_v8(value: u128) -> bool {
    (value >> 76) & 0xF == 8 && (value >> 62) & 0b11 == 0b10
}

/// The text hashed for a derived id ([`ObjectId::derived`]): a fixed tag, the length of `kind`
/// (8 bytes, big-endian), `kind`, then `key`. The length keeps `("ab", "c")` and `("a", "bc")`
/// apart. Changing any of it renames every derived id in every file, so it never changes.
const DERIVED_TAG: &[u8] = b"kition-kdm derived object id\0";

impl IdText {
    fn of(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if let Ok(compact) = <[u8; COMPACT_LEN]>::try_from(bytes)
            && compact_value(&compact).is_some()
        {
            return Some(Self::Compact(compact));
        }
        match <[u8; 36]>::try_from(bytes) {
            Ok(uuid) if is_lower_uuid(&uuid) => Some(Self::Uuid(uuid)),
            _ => None,
        }
    }
}

impl ObjectId {
    /// A new id. UUID v7 (unique without coordination and roughly creation-ordered; counted in a
    /// reproducible build, [`reproducible`]) in the compact form ([`ObjectId::from_u128`]).
    pub fn new() -> Self {
        Self::from_u128(reproducible::uuid().unwrap_or_else(Uuid::now_v7).as_u128())
    }

    /// The id of a 128-bit value (a UUID's), in the compact form: 22 base-62 digits
    /// (`0-9`, `A-Z`, `a-z`, in that order), most significant first, left-padded with `0`.
    pub fn from_u128(value: u128) -> Self {
        Self(IdText::Compact(compact_text(value)))
    }

    /// The id of an object named by content it was read from, so that the same file read again
    /// names the object the same: a comment thread by the id the file format gives it, say.
    /// `kind` is the object's type (`"CommentThread"`), `key` the name in the file. The value is the
    /// first 128 bits of the SHA-256 of `kind` and `key` ([`DERIVED_TAG`]) with the version (8)
    /// and variant bits of a UUID v8 (RFC 9562, section 5.8 and appendix B.2: a name-based UUID of
    /// SHA-256), written in the compact form ([`ObjectId::from_u128`]): 22 base-62 digits, like
    /// any id [`ObjectId::new`] mints. The same `kind` and `key` always give the same id, on every
    /// machine and in every build (a reproducible build too); another `kind` or `key` gives
    /// another id. A caller whose id is already taken in the document (a file that names two
    /// objects alike) mints one with [`ObjectId::new`] instead.
    pub fn derived(kind: &str, key: &str) -> Self {
        use sha2::{Digest as _, Sha256};
        let mut digest = Sha256::new();
        digest.update(DERIVED_TAG);
        digest.update((kind.len() as u64).to_be_bytes());
        digest.update(kind.as_bytes());
        digest.update(key.as_bytes());
        let hash = digest.finalize();
        let mut first = [0_u8; 16];
        first.copy_from_slice(hash.get(..16).unwrap_or(&[0; 16]));
        let value = u128::from_be_bytes(first);
        let value = (value & !(0xF_u128 << 76) & !(0b11_u128 << 62)) | (8_u128 << 76) | (0b10_u128 << 62);
        Self::from_u128(value)
    }

    pub fn from_string(id: impl Into<String>) -> Self {
        let id: String = id.into();
        IdText::of(&id).map_or_else(|| Self(IdText::Text(id.into_boxed_str())), Self)
    }

    /// [`ObjectId::from_string`] of borrowed text, allocating only for an id in neither the compact
    /// form nor a UUID's lowercase hyphenated form.
    pub(crate) fn from_text(id: &str) -> Self {
        IdText::of(id).map_or_else(|| Self(IdText::Text(id.into())), Self)
    }

    /// The 128-bit value of an id in the compact form or a UUID in lowercase hyphenated form (the
    /// UUID's value: `ObjectId::from_u128(value)` is the same id in the compact form); `None` for
    /// an id in any other form (one a host chose, such as `page:1`).
    pub fn to_u128(&self) -> Option<u128> {
        Self::value_of(self.as_str())
    }

    /// [`ObjectId::to_u128`] of an id's text.
    pub fn value_of(text: &str) -> Option<u128> {
        let bytes = text.as_bytes();
        if let Some(value) = compact_value(bytes) {
            return Some(value);
        }
        if is_lower_uuid(bytes) {
            return Uuid::try_parse(text).ok().map(|uuid| uuid.as_u128());
        }
        None
    }

    /// Whether `text` has the form of an id the KDM mints: the compact form of a UUID v7
    /// ([`ObjectId::new`]) or of a UUID v8 ([`ObjectId::derived`]), or (as it minted ids before
    /// 2026-12-17) a UUID in lowercase hyphenated form.
    pub fn is_minted_form(text: &str) -> bool {
        let bytes = text.as_bytes();
        compact_value(bytes).is_some_and(|value| is_v7(value) || is_v8(value)) || is_lower_uuid(bytes)
    }

    pub fn as_str(&self) -> &str {
        match &self.0 {
            // Always ASCII ([`compact_text`], [`is_lower_uuid`]).
            IdText::Compact(text) => std::str::from_utf8(text).unwrap_or_default(),
            IdText::Uuid(text) => std::str::from_utf8(text).unwrap_or_default(),
            IdText::Text(text) => text,
        }
    }

    /// The id's UTF-8 bytes.
    pub(crate) fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            IdText::Compact(text) => text,
            IdText::Uuid(text) => text,
            IdText::Text(text) => text.as_bytes(),
        }
    }
}

impl PartialOrd for ObjectId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// By the ids' UTF-8 bytes, as the content encoding orders them (data model 7.4, C3).
impl Ord for ObjectId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_bytes().cmp(other.as_bytes())
    }
}

impl Default for ObjectId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ObjectId").field(&self.as_str()).finish()
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A node of a tree field: the node of one object in one tree (a tree holds an object at most
/// once). A handle names the object; it is valid in every KDM state of the document whose tree holds
/// that object, and a transaction's handle is valid as soon as the transaction made it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NodeRef(pub(crate) ObjectId);

impl NodeRef {
    /// The object the node is.
    pub fn object(&self) -> &ObjectId {
        &self.0
    }
}
