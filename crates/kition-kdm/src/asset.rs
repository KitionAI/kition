// Copied from kition-sdk crates/kition-kdm/src/asset.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! References to assets: bytes the host keeps beside a document (a picture, a media file, an
//! attachment) by the SHA-256 of the bytes (Kit UI protocol section 7k, `asset.put` and
//! `asset.get`). A document never holds the bytes; it names them `kition-asset:<sha256>`.
//!
//! Every kit that stores such a reference stores it as an [`AssetRef`] (`KitModel` M30):
//! `{"asset":"kition-asset:<sha256>","mime":"image/png","name":"photo.png","size":48213}`
//! (`name` only when the bytes came with a file name, `size` only when it is known). The hash is
//! 64 lower-case hexadecimal characters. The `blob` field kind holds one.

use serde::{Deserialize, Serialize};

/// The prefix of a reference to an asset the host keeps.
pub const ASSET_REF_PREFIX: &str = "kition-asset:";

/// Whether `hash` is a SHA-256 as the host names assets: 64 lower-case hexadecimal characters.
pub fn is_asset_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The reference that names the asset `hash`: `kition-asset:<hash>`.
pub fn asset_ref(hash: &str) -> String {
    format!("{ASSET_REF_PREFIX}{hash}")
}

/// The hash a reference names (64 lower-case hexadecimal characters), when it names one.
pub fn asset_hash_of(reference: &str) -> Option<&str> {
    reference.strip_prefix(ASSET_REF_PREFIX).filter(|hash| is_asset_hash(hash))
}

/// Whether `value` is an asset reference as a `blob` field or a stored value holds one (M30): an
/// object with `asset`, `kition-asset:` and 64 lower-case hexadecimal characters; `mime`, a
/// non-empty string; and when present, `name`, a string, and `size`, a whole number of bytes.
/// Other members (a kit's own description of the bytes) are allowed.
pub fn is_asset_ref_value(value: &serde_json::Value) -> bool {
    let Some(object) = value.as_object() else { return false };
    object.get("asset").and_then(serde_json::Value::as_str).and_then(asset_hash_of).is_some()
        && object.get("mime").and_then(serde_json::Value::as_str).is_some_and(|mime| !mime.is_empty())
        && object.get("name").is_none_or(serde_json::Value::is_string)
        && object.get("size").is_none_or(serde_json::Value::is_u64)
}

/// The SHA-256 of `bytes` as the host names assets: 64 lower-case hexadecimal characters.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A stored reference to an asset: its address, its MIME type, the file name it came with and
/// its size.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetRef {
    /// `kition-asset:<sha256>`.
    pub asset: String,
    pub mime: String,
    /// The name of the file the bytes came from, when one is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The size of the bytes, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

impl AssetRef {
    /// The definition of `kdm.AssetRef` (`KitModel` M30, M31), in the description language a
    /// schema's members use ([`crate::conformance`]). Closed: a kit's own members beside it are
    /// described in its schema, next to the `type`.
    pub fn definition() -> serde_json::Value {
        serde_json::json!({
            "description": "Bytes the document names but does not hold: a picture, a clip, a font, a kept package part (KitModel M30).",
            "members": {
                "asset": { "format": "assetUrl", "description": "`kition-asset:` and the SHA-256 of the bytes, 64 lower-case hexadecimal characters." },
                "mime": { "format": "nonEmpty", "description": "The bytes' media type." },
                "name": { "kind": "string", "optional": true, "description": "The name the bytes had where they were added." },
                "size": { "kind": "integer", "minimum": 0, "optional": true, "description": "The number of bytes." }
            }
        })
    }

    /// The reference to the asset `hash` (64 lower-case hexadecimal characters) of type `mime`.
    pub fn new(hash: &str, mime: &str) -> AssetRef {
        AssetRef { asset: asset_ref(hash), mime: mime.into(), name: None, size: None }
    }
    /// The reference to `bytes` of type `mime`: their SHA-256 and their size.
    pub fn of_bytes(bytes: &[u8], mime: &str) -> AssetRef {
        AssetRef { size: Some(bytes.len() as u64), ..AssetRef::new(&sha256_hex(bytes), mime) }
    }
    /// The reference with the file name the bytes came with.
    pub fn with_name(mut self, name: &str) -> AssetRef {
        self.name = Some(name.into());
        self
    }
    /// The reference with the size of the bytes.
    pub fn with_size(mut self, size: u64) -> AssetRef {
        self.size = Some(size);
        self
    }
    /// The hash the reference names, when its address is well formed.
    pub fn hash(&self) -> Option<&str> {
        asset_hash_of(&self.asset)
    }
    /// A well-formed address and a MIME type.
    pub fn is_valid(&self) -> bool {
        self.hash().is_some() && !self.mime.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The SHA-256 of the bytes `test`.
    const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    #[test]
    fn an_asset_ref_is_written_as_the_format_says() {
        let plain = AssetRef::new(HASH, "image/png");
        let json = r#"{"asset":"kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08","mime":"image/png"}"#;
        assert_eq!(serde_json::to_string(&plain).unwrap(), json);
        assert_eq!(serde_json::from_str::<AssetRef>(json).unwrap(), plain);
        let named = AssetRef { name: Some("photo.png".into()), ..plain };
        let json =
            r#"{"asset":"kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08","mime":"image/png","name":"photo.png"}"#;
        assert_eq!(serde_json::to_string(&named).unwrap(), json);
        assert_eq!(serde_json::from_str::<AssetRef>(json).unwrap(), named);
        let sized = AssetRef::of_bytes(b"test", "text/plain").with_name("t.txt");
        let json = r#"{"asset":"kition-asset:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08","mime":"text/plain","name":"t.txt","size":4}"#;
        assert_eq!(serde_json::to_string(&sized).unwrap(), json);
        assert_eq!(serde_json::from_str::<AssetRef>(json).unwrap(), sized);
        assert_eq!(AssetRef::new(HASH, "text/plain").with_size(4).size, Some(4));
        assert!(serde_json::from_str::<AssetRef>(r#"{"asset":"kition-asset:00"}"#).is_err(), "mime is required");
    }

    #[test]
    fn asset_ref_values_have_the_reference_form() {
        let asset = format!("kition-asset:{HASH}");
        for good in [
            serde_json::json!({ "asset": asset, "mime": "image/png" }),
            serde_json::json!({ "asset": asset, "mime": "image/png", "name": "a.png", "size": 3 }),
            serde_json::json!({ "asset": asset, "mime": "video/mp4", "duration": 2.5 }),
        ] {
            assert!(is_asset_ref_value(&good), "{good}");
        }
        for bad in [
            serde_json::json!({ "hash": HASH, "mime": "image/png", "size": 3 }),
            serde_json::json!({ "asset": HASH, "mime": "image/png" }),
            serde_json::json!({ "asset": format!("kition-asset:{}", HASH.to_ascii_uppercase()), "mime": "image/png" }),
            serde_json::json!({ "asset": asset, "mime": "" }),
            serde_json::json!({ "asset": asset }),
            serde_json::json!({ "asset": asset, "mime": "image/png", "size": -1 }),
            serde_json::json!({ "asset": asset, "mime": "image/png", "name": 1 }),
            serde_json::json!(asset),
        ] {
            assert!(!is_asset_ref_value(&bad), "{bad}");
        }
        assert!(is_asset_ref_value(&serde_json::to_value(AssetRef::of_bytes(b"test", "text/plain")).unwrap()));
    }

    #[test]
    fn hashes_are_64_lower_case_hex_characters() {
        assert!(is_asset_hash(HASH));
        assert!(!is_asset_hash(&HASH.to_ascii_uppercase()));
        assert!(!is_asset_hash(HASH.get(1..).unwrap_or_default()));
        assert!(!is_asset_hash(&format!("{HASH}0")));
        assert!(!is_asset_hash(&HASH.replace('f', "g")));
        assert_eq!(asset_ref(HASH), format!("kition-asset:{HASH}"));
        assert_eq!(asset_hash_of(&asset_ref(HASH)), Some(HASH));
        assert_eq!(asset_hash_of(HASH), None);
        assert_eq!(asset_hash_of("kition-asset:abc"), None);
        assert_eq!(AssetRef::new(HASH, "image/png").hash(), Some(HASH));
        assert!(AssetRef::new(HASH, "image/png").is_valid());
        assert!(!AssetRef::new(HASH, "").is_valid());
        assert!(!AssetRef::new("abc", "image/png").is_valid());
    }
}
