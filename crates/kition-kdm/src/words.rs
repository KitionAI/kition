// Copied from kition-sdk crates/kition-kdm/src/words.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! Word lists shared by every kit that writes the concept (decisions-batch3 F7, F9;
//! time-and-layers rows 6 and 9): the blend modes (`kdm.BlendMode`, member `blend`) and the colour
//! spaces (`kdm.ColorSpace`). Each is one list in lower camel case; a kit declares the subset it
//! draws in `kit.json` `agent.values` (`{"kdm.BlendMode": ["normal", "multiply", ...]}`), as it does
//! for the variants of `kdm.Color`, and refuses any other word with [`word`].

use serde_json::{Value, json};

/// Every blend mode a kit may draw, one word each. A kit draws a subset ([`word`]). `linearDodge`
/// is the one word for "linear dodge (add)"; `add` stays only while motion's renderer draws it
/// differently from `linearDodge` (time-and-layers T-6, checked by a pixel test in motion).
/// `plusDarker` is `max(0, backdrop + source - 1)` and `plusLighter` is `min(1, backdrop + source)`,
/// each on colours premultiplied by their opacity and composited through the W3C general formula
/// (design draws them; a format without them falls back to `multiply` and `screen`).
pub const BLEND_MODES: &[&str] = &[
    "normal",
    "dissolve",
    "darken",
    "multiply",
    "colorBurn",
    "linearBurn",
    "darkerColor",
    "lighten",
    "screen",
    "colorDodge",
    "linearDodge",
    "lighterColor",
    "overlay",
    "softLight",
    "hardLight",
    "vividLight",
    "linearLight",
    "pinLight",
    "hardMix",
    "difference",
    "exclusion",
    "subtract",
    "divide",
    "hue",
    "saturation",
    "color",
    "luminosity",
    "passThrough",
    "add",
    "classicColorBurn",
    "classicColorDodge",
    "classicDifference",
    "dancingDissolve",
    "stencilAlpha",
    "stencilLuma",
    "silhouetteAlpha",
    "silhouetteLuma",
    "alphaAdd",
    "luminescentPremultiplied",
    "plusDarker",
    "plusLighter",
];

/// Every colour space a kit may name, one word each (`rec2100Pq`, not `rec2100-pq`). "Automatic"
/// is the member left out; grey is `kdm.Color`'s `gray`, not a space.
pub const COLOR_SPACES: &[&str] =
    &["srgb", "linearSrgb", "displayP3", "adobeRgb", "proPhoto", "rec709", "rec2020", "rec2100Pq", "rec2100Hlg", "acesCg", "aces2065"];

/// The shared type each list is the words of.
pub const BLEND_MODE_TYPE: &str = "kdm.BlendMode";
pub const COLOR_SPACE_TYPE: &str = "kdm.ColorSpace";

/// `value` as one word of `list` (the type `ty`, for the message) that the kit takes (`declared`,
/// its `agent.values` subset; all of `list` when it declares none). A word of the list the kit does
/// not draw is refused naming the kit's words, as is any other value.
pub fn word<'a>(value: &Value, ty: &str, list: &'a [&'a str], declared: Option<&[&str]>) -> Result<&'a str, String> {
    let taken: Vec<&str> = list.iter().copied().filter(|word| declared.is_none_or(|declared| declared.contains(word))).collect();
    let words = taken.iter().map(|word| format!("`{word}`")).collect::<Vec<_>>().join(", ");
    match value.as_str().and_then(|given| list.iter().copied().find(|word| *word == given)) {
        Some(found) if taken.contains(&found) => Ok(found),
        Some(found) => Err(format!("this kit does not draw the {ty} `{found}`: it takes {words}")),
        None => Err(format!("a {ty} is one word: {words}; not {value}")),
    }
}

/// The definition of `kdm.BlendMode` in the description language (`KitModel` M31).
pub fn blend_mode_definition() -> Value {
    json!({
        "description": "How a layer or an effect combines with what is below it, one word (member `blend`). A kit draws a subset, which it declares in kit.json `agent.values`.",
        "values": BLEND_MODES,
    })
}

/// The definition of `kdm.ColorSpace` in the description language (`KitModel` M31).
pub fn color_space_definition() -> Value {
    json!({
        "description": "A colour space, one word. Leave the member out for the automatic choice. A kit takes a subset, which it declares in kit.json `agent.values`.",
        "values": COLOR_SPACES,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    #[test]
    fn a_word_is_taken_from_the_kits_subset() {
        assert_eq!(word(&json!("multiply"), BLEND_MODE_TYPE, BLEND_MODES, None), Ok("multiply"));
        let refused = word(&json!("hardMix"), BLEND_MODE_TYPE, BLEND_MODES, Some(&["normal", "multiply"])).unwrap_err();
        assert!(refused.contains("does not draw") && refused.contains("`normal`, `multiply`"), "{refused}");
        assert!(word(&json!("linearDodgeAdd"), BLEND_MODE_TYPE, BLEND_MODES, None).unwrap_err().contains("one word"));
        assert_eq!(word(&json!("plusDarker"), BLEND_MODE_TYPE, BLEND_MODES, None), Ok("plusDarker"));
        assert_eq!(word(&json!("plusLighter"), BLEND_MODE_TYPE, BLEND_MODES, Some(&["normal", "plusLighter"])), Ok("plusLighter"));
        assert!(word(&json!("plusDarker"), BLEND_MODE_TYPE, BLEND_MODES, Some(&["normal", "plusLighter"])).unwrap_err().contains("does not draw"));
        assert!(word(&json!("rec2100-pq"), COLOR_SPACE_TYPE, COLOR_SPACES, None).is_err());
        assert_eq!(word(&json!("rec2100Pq"), COLOR_SPACE_TYPE, COLOR_SPACES, None), Ok("rec2100Pq"));
    }

    #[test]
    fn every_word_is_lower_camel_case_and_listed_once() {
        for list in [BLEND_MODES, COLOR_SPACES] {
            for (index, word) in list.iter().enumerate() {
                assert!(word.chars().next().is_some_and(|c| c.is_ascii_lowercase()) && word.chars().all(|c| c.is_ascii_alphanumeric()), "{word}");
                assert!(!list[..index].contains(word), "{word} twice");
            }
        }
    }
}
