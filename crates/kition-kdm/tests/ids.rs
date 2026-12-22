// Copied from kition-sdk crates/kition-kdm/tests/ids.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
use std::collections::BTreeSet;

use kition_kdm::{ActorId, DocId, ObjectId, Origin, OriginKind};

/// The digits of an object id's compact form (owner, 2026-12-17), in ASCII order.
const DIGITS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

#[test]
fn object_ids_are_unique_uuid_v7_values_in_the_compact_form() {
    let ids: BTreeSet<ObjectId> = (0..1000).map(|_| ObjectId::new()).collect();
    assert_eq!(ids.len(), 1000);
    for id in &ids {
        let text = id.to_string();
        assert_eq!(text.len(), 22, "{text}");
        assert!(text.chars().all(|c| DIGITS.contains(c)), "{text}");
        let value = id.to_u128().unwrap_or_default();
        assert_eq!(uuid::Uuid::from_u128(value).get_version_num(), 7, "{text}");
        assert_eq!(uuid::Uuid::from_u128(value).get_variant(), uuid::Variant::RFC4122, "{text}");
        assert!(ObjectId::is_minted_form(&text));
    }
}

#[test]
fn ids_minted_later_sort_later_by_their_bytes() {
    let mut minted = vec![ObjectId::new()];
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(2));
        minted.push(ObjectId::new());
    }
    for pair in minted.windows(2) {
        let [earlier, later] = pair else { continue };
        assert!(earlier.as_str().as_bytes() < later.as_str().as_bytes(), "{earlier} before {later}");
        assert!(earlier < later);
        assert!(earlier.to_u128() < later.to_u128());
    }
    // Any two values: their compact texts compare as the values do.
    let mut seed = 0x5eed_u64;
    let mut next = || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (u128::from(seed) << 64) | u128::from(seed.rotate_left(29) ^ 0x9e37_79b9)
    };
    for _ in 0..1000 {
        let (a, b) = (next() >> (next() % 128), next());
        let (x, y) = (ObjectId::from_u128(a), ObjectId::from_u128(b));
        assert_eq!(x.as_str().as_bytes().cmp(y.as_str().as_bytes()), a.cmp(&b), "{a} {b}");
    }
}

#[test]
fn the_compact_form_round_trips_every_128_bit_value() {
    assert_eq!(ObjectId::from_u128(0).as_str(), "0000000000000000000000");
    assert_eq!(ObjectId::from_u128(u128::MAX).as_str(), "7n42DGM5Tflk9n8mt7Fhc7");
    assert_eq!(ObjectId::from_u128(0x0193_a5c4_0000_7000_8000_0000_0000_00a1).as_str(), "02ySyoOnP98hlh7rXjzBar");
    let mut seed = 0x1234_5678_u64;
    let mut values = vec![0, 1, 61, 62, u128::MAX, u128::MAX - 1, 1 << 127];
    for _ in 0..1000 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        values.push((u128::from(seed) << 64) | u128::from(seed.swap_bytes()));
    }
    values.extend((0..100).map(|_| ObjectId::new().to_u128().unwrap_or_default()));
    for value in values {
        let id = ObjectId::from_u128(value);
        assert_eq!(id.as_str().len(), 22);
        assert_eq!(id.to_u128(), Some(value));
        assert_eq!(ObjectId::value_of(id.as_str()), Some(value));
        // Read back from its text, the same id, held as the same value.
        assert_eq!(ObjectId::from_string(id.to_string()), id);
    }
    // Not the value of an id: 22 digits beyond 2^128, a digit outside the alphabet, another length,
    // a UUID not in lowercase hyphenated form, an id a host chose.
    for text in [
        "7n42DGM5Tflk9n8mt7Fhc8",
        "zzzzzzzzzzzzzzzzzzzzzz",
        "000000000000000000000-",
        "000000000000000000000",
        "0193A5C4-0000-7000-8000-0000000000A1",
        "page:1",
        "",
    ] {
        assert_eq!(ObjectId::value_of(text), None, "{text}");
        assert_eq!(ObjectId::from_string(text).to_u128(), None, "{text}");
        assert_eq!(ObjectId::from_string(text).as_str(), text);
    }
    // A minted form: a UUID v7 in the compact form.
    assert!(ObjectId::is_minted_form("02ySyoOnP98hlh7rXjzBar"));
    assert!(!ObjectId::is_minted_form("0000000000000000000000"));
    assert!(!ObjectId::is_minted_form("abcdefghijklmnopqrstuv"));
}

/// The hyphenated UUID form is no form the KDM mints or reads a value from (ids were minted in it
/// before 2026-12-17; old files are not read as they were): such text is an id a host chose.
#[test]
fn a_hyphenated_uuid_is_an_id_a_host_chose() {
    for value in [0x0193_a5c4_0000_7000_8000_0000_0000_00a1_u128, ObjectId::new().to_u128().unwrap_or_default()] {
        let hyphenated = uuid::Uuid::from_u128(value).hyphenated().to_string();
        assert!(!ObjectId::is_minted_form(&hyphenated), "{hyphenated}");
        assert_eq!(ObjectId::value_of(&hyphenated), None, "{hyphenated}");
        let id = ObjectId::from_string(hyphenated.clone());
        assert_eq!(id.to_u128(), None, "{hyphenated}");
        assert_eq!(id.as_str(), hyphenated);
        assert_ne!(id, ObjectId::from_u128(value));
    }
}

#[test]
fn doc_ids_round_trip_through_text() {
    let id = DocId::new();
    assert_eq!(DocId::parse(&id.to_string()).unwrap(), id);
    assert!(DocId::parse("not a uuid").is_err());
}

#[test]
fn actors_never_use_the_reserved_value() {
    assert!(ActorId::from_u64(u64::MAX).is_err());
    assert_eq!(ActorId::from_u64(7).unwrap().get(), 7);
    for _ in 0..100 {
        assert!(ActorId::random().get() < 1 << 63);
    }
}

#[test]
fn origin_kinds_have_stable_names() {
    for kind in [OriginKind::Person, OriginKind::Agent, OriginKind::Extension, OriginKind::Import, OriginKind::System] {
        assert_eq!(OriginKind::parse(kind.as_str()), Some(kind));
    }
    assert_eq!(Origin::person("user:1").encode(), r#"["person","user:1",null]"#);
}

#[test]
fn derived_ids_are_stable_compact_uuid_v8_values_named_by_kind_and_key() {
    let guid = "{5D8E7B1A-1C2B-4C3D-8E9F-0A1B2C3D4E5F}";
    // Fixed values: the derivation never changes, or every file read again renames its objects.
    assert_eq!(ObjectId::derived("CommentThread", guid).as_str(), "3p9YbIAGfulQlfsa2NUu9q");
    assert_eq!(ObjectId::derived("Comment", guid).as_str(), "1BvpsKYejYdut5egjr8dNW");
    assert_eq!(ObjectId::derived("Comment", "1A2B3C4D").as_str(), "0c4m6zpjFA0SlI4DbAnrPI");
    // The same kind and key, the same id; another kind or key, another id.
    assert_eq!(ObjectId::derived("Comment", guid), ObjectId::derived("Comment", guid));
    assert_ne!(ObjectId::derived("Comment", guid), ObjectId::derived("CommentThread", guid));
    assert_ne!(ObjectId::derived("Comment", "a"), ObjectId::derived("Comment", "b"));
    // The kind's length is hashed, so the boundary between kind and key cannot move.
    assert_ne!(ObjectId::derived("ab", "c"), ObjectId::derived("a", "bc"));
    for (kind, key) in [("CommentThread", guid), ("Comment", ""), ("", ""), ("Page", "1")] {
        let id = ObjectId::derived(kind, key);
        let text = id.to_string();
        assert_eq!(text.len(), 22, "{text}");
        assert!(text.chars().all(|c| DIGITS.contains(c)), "{text}");
        let value = id.to_u128().unwrap_or_default();
        assert_eq!(uuid::Uuid::from_u128(value).get_version_num(), 8, "{text}");
        assert_eq!(uuid::Uuid::from_u128(value).get_variant(), uuid::Variant::RFC4122, "{text}");
        assert!(ObjectId::is_minted_form(&text), "{text}");
        assert_eq!(ObjectId::from_string(text.clone()), id);
    }
}
