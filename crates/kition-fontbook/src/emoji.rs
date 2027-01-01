// Copied from kition-sdk crates/kition-fontbook/src/emoji.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The signs Unicode shows as emoji by themselves.

/// Whether `c` is shown as an emoji, in colours of its own, also when no U+FE0F follows it
/// (`Emoji_Presentation` of the Unicode Character Database 18.0): a rocket, a star, the letters of a flag.
/// Another sign that has an emoji form too, such as a check mark or a gear, is a text sign unless U+FE0F
/// follows it: it takes the text's colour, so a kit draws it with a font of signs before one of emoji.
///
/// ```
/// use kition_fontbook::is_emoji;
///
/// assert!(is_emoji('\u{1f680}') && is_emoji('\u{2b50}')); // rocket, star
/// assert!(!is_emoji('\u{2714}') && !is_emoji('\u{2699}')); // check mark, gear
/// assert!(!is_emoji('1'));
/// ```
#[must_use]
pub fn is_emoji(c: char) -> bool {
    let c = u32::from(c);
    let after = EMOJI.partition_point(|(first, _)| *first <= c);
    after.checked_sub(1).and_then(|at| EMOJI.get(at)).is_some_and(|(_, last)| c <= *last)
}

/// The characters, as ranges from first to last, in order.
#[rustfmt::skip]
const EMOJI: &[(u32, u32)] = &[
    (0x231a, 0x231b), (0x23e9, 0x23ec), (0x23f0, 0x23f0), (0x23f3, 0x23f3), (0x25fd, 0x25fe), (0x2614, 0x2615), (0x2648, 0x2653), (0x267f, 0x267f),
    (0x2693, 0x2693), (0x26a1, 0x26a1), (0x26aa, 0x26ab), (0x26bd, 0x26be), (0x26c4, 0x26c5), (0x26ce, 0x26ce), (0x26d4, 0x26d4), (0x26ea, 0x26ea),
    (0x26f2, 0x26f3), (0x26f5, 0x26f5), (0x26fa, 0x26fa), (0x26fd, 0x26fd), (0x2705, 0x2705), (0x270a, 0x270b), (0x2728, 0x2728), (0x274c, 0x274c),
    (0x274e, 0x274e), (0x2753, 0x2755), (0x2757, 0x2757), (0x2795, 0x2797), (0x27b0, 0x27b0), (0x27bf, 0x27bf), (0x2b1b, 0x2b1c), (0x2b50, 0x2b50),
    (0x2b55, 0x2b55), (0x1f004, 0x1f004), (0x1f0cf, 0x1f0cf), (0x1f18e, 0x1f18e), (0x1f191, 0x1f19a), (0x1f1e6, 0x1f1ff), (0x1f201, 0x1f201), (0x1f21a, 0x1f21a),
    (0x1f22f, 0x1f22f), (0x1f232, 0x1f236), (0x1f238, 0x1f23a), (0x1f250, 0x1f251), (0x1f300, 0x1f320), (0x1f32d, 0x1f335), (0x1f337, 0x1f37c), (0x1f37e, 0x1f393),
    (0x1f3a0, 0x1f3ca), (0x1f3cf, 0x1f3d3), (0x1f3e0, 0x1f3f0), (0x1f3f4, 0x1f3f4), (0x1f3f8, 0x1f43e), (0x1f440, 0x1f440), (0x1f442, 0x1f4fc), (0x1f4ff, 0x1f53d),
    (0x1f54b, 0x1f54e), (0x1f550, 0x1f567), (0x1f57a, 0x1f57a), (0x1f595, 0x1f596), (0x1f5a4, 0x1f5a4), (0x1f5fb, 0x1f64f), (0x1f680, 0x1f6c5), (0x1f6cc, 0x1f6cc),
    (0x1f6d0, 0x1f6d2), (0x1f6d5, 0x1f6d9), (0x1f6dc, 0x1f6df), (0x1f6eb, 0x1f6ec), (0x1f6f4, 0x1f6fc), (0x1f7e0, 0x1f7eb), (0x1f7f0, 0x1f7f0), (0x1f90c, 0x1f93a),
    (0x1f93c, 0x1f945), (0x1f947, 0x1f9ff), (0x1fa70, 0x1fa7c), (0x1fa80, 0x1fac6), (0x1fac8, 0x1fac8), (0x1facc, 0x1fadd), (0x1fadf, 0x1faeb), (0x1faef, 0x1fafa),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ranges_are_in_order_and_apart() {
        assert!(EMOJI.iter().all(|(first, last)| first <= last));
        assert!(EMOJI.windows(2).all(|pair| pair[0].1 + 1 < pair[1].0));
    }

    #[test]
    fn signs_with_an_emoji_form_are_text_by_themselves() {
        for sign in
            "\u{a9}\u{2122}\u{2600}\u{2611}\u{2660}\u{2699}\u{2708}\u{2713}\u{2714}\u{2716}\u{2733}\u{2764}\u{27a1}\u{1f321}\u{1f5a5}#*0".chars()
        {
            assert!(!is_emoji(sign), "{sign:?}");
        }
        for emoji in "\u{231a}\u{26a1}\u{2705}\u{274c}\u{2728}\u{2b50}\u{1f004}\u{1f1e8}\u{1f1f3}\u{1f4bb}\u{1f600}\u{1f916}\u{1f9e9}".chars() {
            assert!(is_emoji(emoji), "{emoji:?}");
        }
    }
}
