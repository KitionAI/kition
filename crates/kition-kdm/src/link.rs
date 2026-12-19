// Copied from kition-sdk crates/kition-kdm/src/link.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! A link between documents as a KDM object stores it (`KitLinks` LR-S1): its kind, its target and
//! where in the target it points. Stored in a `json` field as the type `kdm.Link` (`KitModel`
//! M31): `{"kind":"embed","target":{"path":"deck.kslide","fileId":"…"},"view":{"slide":"…"}}`.
//! The link index's answers add `id`, `at` and `text` (`KitLinks` section 2); those are not stored.
//!
//! The path names the target (LR4): a host resolves a link by its `path` (or its `name`) first, and
//! uses `fileId` (the file id the host that wrote the link gives the target, document-data D17)
//! only to follow a target renamed or moved within that same host. A link never holds a KDM
//! state's internal `docId`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What a link does (`KitLinks` section 2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkKind {
    /// Navigates to the target.
    #[default]
    Link,
    /// Shows the target inline.
    Embed,
    /// A board card showing the target.
    Card,
    /// A clip, a linked image or a font the document needs to draw.
    Media,
}

/// The file a link names: a path (as stored, normalised by the lent-path rules), a bare name the
/// host resolves, or a web address; with the target's `fileId` as a hint when the host gave one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The file id the host that wrote the link gives the target (document-data D17): a hint,
    /// valid only within that host, to follow a rename or a move; the `path` decides (LR4). A
    /// link stored before `fileId` with a `docId` keeps no hint: the member is not read (no alias,
    /// the owner's no-compatibility rule), and the path decides, as it would for that value anyway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// A stored link (`KitLinks` LR-S1).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub kind: LinkKind,
    pub target: LinkTarget,
    /// Where in the target, as the target's kit understands it (`objectId`, `page`, `slide`,
    /// `sheet`, `cell`, `time`, `heading`, `blockId`; LR-S2); left out when it is the whole file.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub view: Map<String, Value>,
}

impl Link {
    /// The definition of `kdm.Link` (`KitLinks` LR-S1, `KitModel` M31), in the description
    /// language a schema's members use ([`crate::conformance`]).
    pub fn definition() -> Value {
        serde_json::json!({
            "description": "A stored link to another document or a web address (KitLinks LR-S1).",
            "members": {
                "kind": { "values": ["link", "embed", "card", "media"], "description": "How the target is shown: a link, an embedded view, a card, or media." },
                "target": {
                    "description": "What the link names: a path, a name, a web address; with the host's file id as a hint.",
                    "members": {
                        "path": { "kind": "string", "optional": true, "description": "A path relative to the linking document." },
                        "name": { "kind": "string", "optional": true, "description": "The target's name, to find it again when the path no longer resolves." },
                        "fileId": { "kind": "string", "optional": true, "description": "The target's file id in the host that wrote the link: a hint to follow a rename within that host; the path decides." },
                        "url": { "kind": "string", "optional": true, "description": "A web address." }
                    }
                },
                "view": { "kind": "object", "optional": true, "description": "What part of the target is shown, in the target kit's terms (`{\"slide\": \"s-3\"}`)." }
            }
        })
    }

    /// A link of `kind` to the file at `path`.
    pub fn to_path(kind: LinkKind, path: &str) -> Link {
        Link { kind, target: LinkTarget { path: Some(path.into()), ..LinkTarget::default() }, view: Map::new() }
    }
    /// Whether the target names a file or an address: a `path`, a `name` or a `url`.
    pub fn is_valid(&self) -> bool {
        self.target.path.is_some() || self.target.name.is_some() || self.target.url.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_is_written_as_links_section_2_gives_it() {
        let mut link = Link::to_path(LinkKind::Embed, "deck.kslide");
        link.target.file_id = Some("f_8c1e".into());
        link.view.insert("slide".into(), Value::String("s-3".into()));
        let json = r#"{"kind":"embed","target":{"path":"deck.kslide","fileId":"f_8c1e"},"view":{"slide":"s-3"}}"#;
        assert_eq!(serde_json::to_string(&link).unwrap(), json);
        assert_eq!(serde_json::from_str::<Link>(json).unwrap(), link);
        assert!(link.is_valid());
        let plain = Link::to_path(LinkKind::Link, "notes.md");
        assert_eq!(serde_json::to_string(&plain).unwrap(), r#"{"kind":"link","target":{"path":"notes.md"}}"#);
        assert!(!Link::default().is_valid());
        assert!(serde_json::from_str::<Link>(r#"{"kind":"Link","target":{}}"#).is_err());
    }

    /// A link stored with `docId` (before `fileId`) reads without a hint, and the path decides.
    #[test]
    fn a_stored_doc_id_gives_no_hint() {
        let stored: Link =
            serde_json::from_str(r#"{"kind":"link","target":{"path":"notes.md","docId":"0193a5c4-0000-7000-8000-000000000001"}}"#).unwrap();
        assert_eq!(stored.target.path.as_deref(), Some("notes.md"));
        assert_eq!(stored.target.file_id, None);
        assert_eq!(serde_json::to_string(&stored).unwrap(), r#"{"kind":"link","target":{"path":"notes.md"}}"#);
        let definition = Link::definition();
        let target = definition.get("members").and_then(|m| m.get("target")).and_then(|t| t.get("members"));
        assert!(target.is_some_and(|t| t.get("fileId").is_some() && t.get("docId").is_none()));
    }
}
