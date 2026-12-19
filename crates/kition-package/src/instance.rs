// Copied from kition-sdk crates/kition-package/src/instance.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! What `template.instantiate` writes once the kit's format step has run (`KitTemplates 1.0`):
//! the attachments of the new document (TI3, TA1 to TA4) and the package side of its comments
//! (TI5, TA7). The Kit Process Protocol has no asset store among its host services, so a new
//! document that carries objects or a comments part leaves as a package ([`compose`]); any other
//! leaves as its plain file. Both kit sides of the protocol (`kition-kit-server` and the mock kit)
//! compose with these functions.

use std::collections::BTreeSet;

use kition_kdm::asset::{AssetRef, sha256_hex};
use kition_kdm::comments_part::{self, CommentsRole};

use crate::{DEFAULT_MIME, Object, Objects, PackRequest, held_objects, pack, scan_document};

/// What to write to `target`, and the attachments that go with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Composed {
    /// The plain document, or a package of it.
    pub bytes: Vec<u8>,
    /// Whether `bytes` are a package.
    pub packed: bool,
    /// The attachments written into the package (TA2).
    pub copied: Vec<AssetRef>,
    /// The attachments the document refers to that no source held (TA4).
    pub missing: Vec<AssetRef>,
}

/// The comments part a template's package hands on to the new document (TI5, TA7): only with
/// `keep`, and only a part whose role is `home` (the file's format holds no comments). A `mirror`
/// part is not carried: the file holds the comments and wins.
pub fn carried_comments(package_comments: Option<&[u8]>, keep: bool) -> Option<&[u8]> {
    let part = package_comments.filter(|_| keep)?;
    let parsed = comments_part::parse(part).ok()?;
    (parsed.role == CommentsRole::Home).then_some(part)
}

/// The new document `document` (named `file_name`, of the kit `kit`) as it is written: a
/// `kition-package/2` holding it, the objects of `sources` it refers to (the first source that has
/// a hash gives its bytes) and `comments` (rebound to the new document's bytes), when it carries
/// any object or a comments part; else the document itself. An attachment the document carries
/// inside itself ([`held_objects`], document data D15) travels with its bytes: neither copied nor
/// missing. Every other hash the document refers to and no source holds is reported missing,
/// never an error (TA4).
pub fn compose(kit: &str, file_name: &str, document: Vec<u8>, comments: Option<&[u8]>, sources: &[&Objects]) -> Result<Composed, String> {
    let mut hashes = BTreeSet::new();
    scan_document(&document, &mut hashes);
    if !hashes.is_empty() {
        let held = held_objects(&document);
        hashes.retain(|hash| !held.contains(hash));
    }
    let mut carried: Vec<(&str, &Object)> = Vec::new();
    let mut copied = Vec::new();
    let mut missing = Vec::new();
    for hash in &hashes {
        match sources.iter().find_map(|objects| objects.get_key_value(hash)) {
            Some((hash, object)) => {
                copied.push(AssetRef::new(hash, &object.mime).with_size(object.bytes.len() as u64));
                carried.push((hash.as_str(), object));
            }
            None => missing.push(AssetRef::new(hash, DEFAULT_MIME)),
        }
    }
    let comments = comments.map(|part| rebound(part, &document)).transpose()?;
    if carried.is_empty() && comments.is_none() {
        return Ok(Composed { bytes: document, packed: false, copied, missing });
    }
    let bytes = pack(&PackRequest { kit, file_name, document: &document, comments: comments.as_deref(), objects: carried })?;
    Ok(Composed { bytes, packed: true, copied, missing })
}

/// The comments part `part` written for the file `document`: its `file.sha256` is the new
/// document's, so a host does not take the new file for one changed outside the part.
fn rebound(part: &[u8], document: &[u8]) -> Result<Vec<u8>, String> {
    let mut parsed = comments_part::parse(part).map_err(|why| format!("the package's comments part does not read: {why}"))?;
    parsed.file.sha256 = sha256_hex(document);
    Ok(parsed.to_json())
}

/// Now, ISO 8601 UTC to the second (`2026-12-19T09:30:00Z`): the time of an instantiation (TI4).
/// `SOURCE_DATE_EPOCH` (seconds), when set, fixes it, so the same steps write the same bytes.
pub fn now() -> String {
    let seconds = std::env::var("SOURCE_DATE_EPOCH").ok().and_then(|value| value.trim().parse::<i64>().ok()).unwrap_or_else(|| {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
    });
    iso(seconds)
}

/// `seconds` after 1970-01-01T00:00Z as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400);
    // The civil date of a day count from 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", of_day / 3600, of_day % 3600 / 60, of_day % 60)
}
