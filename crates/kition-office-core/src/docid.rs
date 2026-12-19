// Copied from kition-sdk crates/kition-office-core/src/docid.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The Kition document id an OOXML package carries: a custom XML part of Kition's own,
//! `customXml/item<N>.xml` holding `<kition xmlns="urn:kition:<kit>:1"><docId>…</docId></kition>`,
//! with its properties part (`itemProps<N>.xml`, a fixed `ds:itemID`), related from the main part
//! (the document, the workbook, the presentation) by a `customXml` relationship. This is where
//! Office Open XML keeps a program's own data: it is not shown, and other programs keep it when
//! they save.
//!
//! One implementation for doc, sheet and slide, parameterised by the kit's namespace and item id
//! ([`DocIdPart`]), so a file each kit wrote before keeps its id. It reads the id from package
//! bytes and rewrites it ([`DocIdPart::doc_id_of`], [`DocIdPart::with_doc_id`]); a kit writing a
//! new package adds the two parts ([`DocIdPart::item_xml`], [`DocIdPart::props_xml`]) and the
//! relationships ([`CUSTOM_XML_REL`], [`CUSTOM_XML_PROPS_REL`]) with its own package writer.

use std::fmt;
use std::io::{Cursor, Read, Write};

use crate::xml::Xml;

/// The `customXml` relationship type (main part to Kition's part).
pub const CUSTOM_XML_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml";
/// The `customXmlProps` relationship type (Kition's part to its properties part).
pub const CUSTOM_XML_PROPS_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXmlProps";
/// The content type of a custom XML properties part.
pub const CT_ITEM_PROPS: &str = "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";
/// The content type of Kition's part.
pub const CT_ITEM: &str = "application/xml";
/// Longest id read or written.
pub const MAX_ID: usize = 128;
/// Largest part read while looking for the id (Kition's part is under 1 KiB).
pub const MAX_PART: u64 = 64 * 1024;

/// Why a package's id cannot be rewritten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocIdError(pub String);

impl fmt::Display for DocIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DocIdError {}

/// Whether `id` is a document id this part holds: 1 to [`MAX_ID`] ASCII letters, digits and `-`
/// (a KDM document id is a UUID).
pub fn is_doc_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A kit's document id part: its namespace and the fixed `ds:itemID` of its properties part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocIdPart {
    /// `urn:kition:doc:1`, `urn:kition:sheet:1`, `urn:kition:slide:1`.
    pub namespace: &'static str,
    /// The properties part's `ds:itemID` (a braced GUID).
    pub item_id: &'static str,
}

impl DocIdPart {
    /// Kition's part holding `id`.
    pub fn item_xml(&self, id: &str) -> Vec<u8> {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<kition xmlns=\"{}\"><docId>{}</docId></kition>",
            self.namespace,
            esc(id)
        )
        .into_bytes()
    }

    /// Kition's part's properties part.
    pub fn props_xml(&self) -> Vec<u8> {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n<ds:datastoreItem ds:itemID=\"{}\" xmlns:ds=\"http://schemas.openxmlformats.org/officeDocument/2006/customXml\"><ds:schemaRefs><ds:schemaRef ds:uri=\"{}\"/></ds:schemaRefs></ds:datastoreItem>",
            self.item_id, self.namespace
        )
        .into_bytes()
    }

    /// The id the part `bytes` holds, when they are this kit's part: the root `kition` in this
    /// namespace, with a `docId` that [`is_doc_id`].
    pub fn read_part(&self, bytes: &[u8]) -> Option<String> {
        let text = std::str::from_utf8(bytes).ok()?;
        let doc = crate::xml::parse(text.trim_start_matches('\u{feff}')).ok()?;
        let root = &doc.root;
        if local(root.qname()) != "kition" || root.qattr("xmlns") != Some(self.namespace) {
            return None;
        }
        let id = root.qels().find(|e| local(e.qname()) == "docId")?.qtext();
        let id = id.trim();
        is_doc_id(id).then(|| id.to_owned())
    }

    /// This kit's part in `package` (the first `customXml` relationship of the main part whose
    /// target is this kit's part): the entry's name as the archive spells it, and the id.
    pub fn find(&self, package: &[u8]) -> Option<(String, String)> {
        let mut zip = zip::ZipArchive::new(Cursor::new(package)).ok()?;
        let main = rels_of(&mut zip, "").into_iter().find(|r| r.ty.ends_with("/officeDocument") && !r.external).map(|r| resolve("", &r.target))?;
        for rel in rels_of(&mut zip, &main).into_iter().filter(|r| r.ty == CUSTOM_XML_REL && !r.external) {
            let part = resolve(&main, &rel.target);
            let Some((name, bytes)) = entry(&mut zip, &part, MAX_PART) else { continue };
            if let Some(id) = self.read_part(&bytes) {
                return Some((name, id));
            }
        }
        None
    }

    /// The document id `package` carries; `None` when it carries none (a file another program
    /// made, or not a package).
    pub fn doc_id_of(&self, package: &[u8]) -> Option<String> {
        self.find(package).map(|(_, id)| id)
    }

    /// `package` (one carrying a document id of this kit) carrying `id` instead: this kit's part
    /// is rewritten, every other entry copied as it is, compressed bytes and all. Errs when the
    /// package carries no id (a file that names no document is its own fork) or `id` is not a
    /// document id.
    pub fn with_doc_id(&self, package: &[u8], id: &str) -> Result<Vec<u8>, DocIdError> {
        if !is_doc_id(id) {
            return Err(DocIdError(format!("{id:?} is not a document id")));
        }
        let (part, _) = self.find(package).ok_or_else(|| DocIdError("the package carries no Kition document id".into()))?;
        let zip_err = |e: zip::result::ZipError| DocIdError(e.to_string());
        let mut zip = zip::ZipArchive::new(Cursor::new(package)).map_err(zip_err)?;
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let raw = zip.by_index_raw(i).map_err(zip_err)?;
            let name = raw.name().map_err(zip_err)?.into_owned();
            if name == part {
                drop(raw);
                let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
                out.start_file(name.as_str(), options).map_err(zip_err)?;
                out.write_all(&self.item_xml(id)).map_err(|e| DocIdError(e.to_string()))?;
            } else {
                // Every other entry is copied as it is, compressed bytes and all.
                out.raw_copy_file(raw).map_err(zip_err)?;
            }
        }
        Ok(out.finish().map_err(zip_err)?.into_inner())
    }
}

/// The local part of a qualified name.
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// A relationship as a `.rels` part gives it.
struct Rel {
    ty: String,
    target: String,
    external: bool,
}

/// The part name `name` as compared: no leading `/`, lower case (part names are
/// case-insensitive, ECMA-376 Part 2, 6.2.2.3).
fn norm(name: &str) -> String {
    name.trim_start_matches('/').to_ascii_lowercase()
}

/// The entry named `part` (compared by [`norm`]), its name as the archive spells it and at most
/// `limit` bytes of it; `None` when it is missing or larger.
fn entry(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, part: &str, limit: u64) -> Option<(String, Vec<u8>)> {
    let want = norm(part);
    let index = (0..zip.len()).find(|&i| zip.name_for_index(i).is_some_and(|n| n.is_ok_and(|n| norm(&n) == want)))?;
    let file = zip.by_index(index).ok()?;
    if file.size() > limit {
        return None;
    }
    let name = file.name().ok()?.into_owned();
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some((name, bytes))
}

/// The relationships of `source` (`""` for the package's own).
fn rels_of(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, source: &str) -> Vec<Rel> {
    let (dir, file) = match source.rsplit_once('/') {
        Some((dir, file)) => (format!("{dir}/"), file),
        None => (String::new(), source),
    };
    let Some((_, bytes)) = entry(zip, &format!("{dir}_rels/{file}.rels"), MAX_PART * 16) else { return Vec::new() };
    let Some(doc) = std::str::from_utf8(&bytes).ok().and_then(|t| crate::xml::parse(t.trim_start_matches('\u{feff}')).ok()) else {
        return Vec::new();
    };
    doc.root
        .qels()
        .filter(|e| local(e.qname()) == "Relationship")
        .filter_map(|e| {
            Some(Rel {
                ty: e.qattr("Type")?.to_owned(),
                target: e.qattr("Target")?.to_owned(),
                external: e.qattr("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External")),
            })
        })
        .collect()
}

/// The part `target` names, relative to the part `source` (`""` for the package root).
fn resolve(source: &str, target: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !target.starts_with('/') {
        parts.extend(source.rsplit_once('/').map_or("", |(dir, _)| dir).split('/').filter(|p| !p.is_empty()));
    }
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLIDE: DocIdPart = DocIdPart { namespace: "urn:kition:slide:1", item_id: "{6B1F2C9E-5D3A-4C47-9E0B-4B6974693053}" };
    const DOC: DocIdPart = DocIdPart { namespace: "urn:kition:doc:1", item_id: "{6B1F2C9E-5D3A-4C47-9E0B-4B697469306E}" };
    const ID: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";

    /// A package whose main part relates Kition's part (and a bibliography part first).
    fn package(part: &DocIdPart, id: &str) -> Vec<u8> {
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut add = |name: &str, bytes: &[u8]| {
            out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(bytes).unwrap();
        };
        add("_rels/.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#);
        add("ppt/presentation.xml", b"<p:presentation/>");
        add("ppt/_rels/presentation.xml.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="../customXml/item1.xml"/><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="../customXml/item2.xml"/></Relationships>"#);
        add("customXml/item1.xml", br#"<b:Sources xmlns:b="http://schemas.openxmlformats.org/officeDocument/2006/bibliography"/>"#);
        add("customXml/item2.xml", &part.item_xml(id));
        add("customXml/itemProps2.xml", &part.props_xml());
        out.finish().unwrap().into_inner()
    }

    #[test]
    fn the_part_round_trips_and_refuses_other_parts() {
        assert_eq!(SLIDE.read_part(&SLIDE.item_xml(ID)).as_deref(), Some(ID));
        assert_eq!(SLIDE.read_part(br#"<b:Sources xmlns:b="http://schemas.openxmlformats.org/officeDocument/2006/bibliography"/>"#), None);
        assert_eq!(SLIDE.read_part(&DOC.item_xml(ID)), None, "another kit's namespace");
        assert_eq!(SLIDE.read_part(br#"<kition xmlns="urn:kition:slide:1"><docId>a b</docId></kition>"#), None, "not an id");
        assert!(crate::xml::parse(std::str::from_utf8(&SLIDE.props_xml()).unwrap()).is_ok());
        assert!(String::from_utf8(SLIDE.props_xml()).unwrap().contains("ds:uri=\"urn:kition:slide:1\""));
    }

    #[test]
    fn a_package_carries_its_id_and_takes_a_new_one() {
        let bytes = package(&SLIDE, ID);
        assert_eq!(SLIDE.doc_id_of(&bytes).as_deref(), Some(ID));
        assert_eq!(SLIDE.find(&bytes).map(|(part, _)| part).as_deref(), Some("customXml/item2.xml"));
        assert_eq!(DOC.doc_id_of(&bytes), None, "another kit's part");
        let other = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5c";
        let forked = SLIDE.with_doc_id(&bytes, other).unwrap();
        assert_eq!(SLIDE.doc_id_of(&forked).as_deref(), Some(other));
        let mut zip = zip::ZipArchive::new(Cursor::new(forked.as_slice())).unwrap();
        let mut bib = String::new();
        zip.by_name("customXml/item1.xml").unwrap().read_to_string(&mut bib).unwrap();
        assert!(bib.starts_with("<b:Sources"), "every other entry is copied as it was");
        assert!(SLIDE.with_doc_id(&bytes, "a b").is_err());
        assert!(DOC.with_doc_id(&bytes, other).is_err(), "no id of this kit");
        assert_eq!(SLIDE.doc_id_of(b"not a zip"), None);
    }

    #[test]
    fn targets_resolve_against_their_source() {
        assert_eq!(resolve("ppt/presentation.xml", "../customXml/item1.xml"), "customXml/item1.xml");
        assert_eq!(resolve("word/document.xml", "/customXml/item3.xml"), "customXml/item3.xml");
        assert_eq!(resolve("", "xl/workbook.xml"), "xl/workbook.xml");
        assert_eq!(resolve("xl/workbook.xml", "./x/../y.xml"), "xl/y.xml");
    }
}
