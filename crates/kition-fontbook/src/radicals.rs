// Copied from kition-sdk crates/kition-fontbook/src/radicals.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! The radicals of Chinese characters that Unicode has once more as characters of their own (Kangxi
//! Radicals, U+2F00 to U+2FD5, and CJK Radicals Supplement, U+2E80 to U+2EF3). They look like the
//! ideographs they are the radicals of, and text copied out of a PDF is full of them, but few fonts
//! have them.

/// The ideograph that `c`, a radical, looks like (`Equivalent_Unified_Ideograph` of the Unicode
/// Character Database 18.0): `None` for any other character. A kit draws a radical that no font of its
/// text has with the glyph of this ideograph, and leaves the text as it is.
///
/// Both take as many units in UTF-8 and in UTF-16, so the places in a text stay the same. The 14 of
/// the supplement whose ideograph is beyond U+FFFF are left out for that.
///
/// ```
/// use kition_fontbook::ideograph_of_radical;
///
/// assert_eq!(ideograph_of_radical('\u{2f08}'), Some('\u{4eba}')); // person
/// assert_eq!(ideograph_of_radical('\u{2ed3}'), Some('\u{957f}')); // long, simplified
/// assert_eq!(ideograph_of_radical('\u{4eba}'), None);
/// ```
#[must_use]
pub fn ideograph_of_radical(c: char) -> Option<char> {
    match c {
        '\u{2f00}'..='\u{2fd5}' => KANGXI.chars().nth(usize::try_from(u32::from(c) - 0x2f00).ok()?),
        '\u{2e80}'..='\u{2ef3}' => {
            SUPPLEMENT.binary_search_by_key(&c, |(radical, _)| *radical).ok().and_then(|at| SUPPLEMENT.get(at)).map(|(_, ideograph)| *ideograph)
        }
        _ => None,
    }
}

/// The ideographs of U+2F00 to U+2FD5, in order.
const KANGXI: &str = "\
    一丨丶丿乙亅二亠人儿入八冂冖冫几凵刀力勹匕匚匸十卜卩厂厶又口囗土士夂夊夕大女子宀寸小尢尸屮山巛工己巾\
    干幺广廴廾弋弓彐彡彳心戈戶手支攴文斗斤方无日曰月木欠止歹殳毋比毛氏气水火爪父爻爿片牙牛犬玄玉瓜瓦甘生\
    用田疋疒癶白皮皿目矛矢石示禸禾穴立竹米糸缶网羊羽老而耒耳聿肉臣自至臼舌舛舟艮色艸虍虫血行衣襾見角言谷\
    豆豕豸貝赤走足身車辛辰辵邑酉釆里金長門阜隶隹雨靑非面革韋韭音頁風飛食首香馬骨高髟鬥鬯鬲鬼魚鳥鹵鹿麥麻\
    黃黍黑黹黽鼎鼓鼠鼻齊齒龍龜龠";

/// The radicals of the supplement with their ideographs, in order.
const SUPPLEMENT: &[(char, char)] = &[
    ('\u{2e81}', '厂'),
    ('\u{2e82}', '乛'),
    ('\u{2e83}', '乚'),
    ('\u{2e84}', '乙'),
    ('\u{2e85}', '亻'),
    ('\u{2e86}', '冂'),
    ('\u{2e88}', '刀'),
    ('\u{2e89}', '刂'),
    ('\u{2e8a}', '卜'),
    ('\u{2e8b}', '㔾'),
    ('\u{2e8c}', '小'),
    ('\u{2e8d}', '小'),
    ('\u{2e8e}', '兀'),
    ('\u{2e8f}', '尣'),
    ('\u{2e90}', '尢'),
    ('\u{2e92}', '巳'),
    ('\u{2e93}', '幺'),
    ('\u{2e94}', '彑'),
    ('\u{2e96}', '忄'),
    ('\u{2e97}', '心'),
    ('\u{2e98}', '扌'),
    ('\u{2e99}', '攵'),
    ('\u{2e9b}', '旡'),
    ('\u{2e9c}', '日'),
    ('\u{2e9d}', '月'),
    ('\u{2e9e}', '歺'),
    ('\u{2e9f}', '母'),
    ('\u{2ea0}', '民'),
    ('\u{2ea1}', '氵'),
    ('\u{2ea2}', '氺'),
    ('\u{2ea3}', '灬'),
    ('\u{2ea4}', '爫'),
    ('\u{2ea5}', '爫'),
    ('\u{2ea6}', '丬'),
    ('\u{2ea7}', '牛'),
    ('\u{2ea8}', '犭'),
    ('\u{2ea9}', '王'),
    ('\u{2eab}', '目'),
    ('\u{2eac}', '示'),
    ('\u{2ead}', '礻'),
    ('\u{2eaf}', '糹'),
    ('\u{2eb0}', '纟'),
    ('\u{2eb1}', '罓'),
    ('\u{2eb2}', '罒'),
    ('\u{2eb3}', '㓁'),
    ('\u{2eb4}', '冗'),
    ('\u{2eb6}', '羊'),
    ('\u{2eb9}', '耂'),
    ('\u{2eba}', '肀'),
    ('\u{2ebb}', '聿'),
    ('\u{2ebc}', '肉'),
    ('\u{2ebe}', '艹'),
    ('\u{2ebf}', '艹'),
    ('\u{2ec0}', '艹'),
    ('\u{2ec1}', '虎'),
    ('\u{2ec2}', '衤'),
    ('\u{2ec3}', '覀'),
    ('\u{2ec4}', '西'),
    ('\u{2ec5}', '见'),
    ('\u{2ec6}', '角'),
    ('\u{2ec8}', '讠'),
    ('\u{2ec9}', '贝'),
    ('\u{2ecb}', '车'),
    ('\u{2ecc}', '辶'),
    ('\u{2ecd}', '辶'),
    ('\u{2ece}', '辶'),
    ('\u{2ecf}', '邑'),
    ('\u{2ed0}', '钅'),
    ('\u{2ed1}', '長'),
    ('\u{2ed2}', '镸'),
    ('\u{2ed3}', '长'),
    ('\u{2ed4}', '门'),
    ('\u{2ed6}', '阝'),
    ('\u{2ed7}', '雨'),
    ('\u{2ed8}', '青'),
    ('\u{2ed9}', '韦'),
    ('\u{2eda}', '页'),
    ('\u{2edb}', '风'),
    ('\u{2edc}', '飞'),
    ('\u{2edd}', '食'),
    ('\u{2edf}', '飠'),
    ('\u{2ee0}', '饣'),
    ('\u{2ee2}', '马'),
    ('\u{2ee3}', '骨'),
    ('\u{2ee4}', '鬼'),
    ('\u{2ee5}', '鱼'),
    ('\u{2ee6}', '鸟'),
    ('\u{2ee7}', '卤'),
    ('\u{2ee8}', '麦'),
    ('\u{2ee9}', '黄'),
    ('\u{2eea}', '黾'),
    ('\u{2eeb}', '斉'),
    ('\u{2eec}', '齐'),
    ('\u{2eed}', '歯'),
    ('\u{2eee}', '齿'),
    ('\u{2eef}', '竜'),
    ('\u{2ef0}', '龙'),
    ('\u{2ef1}', '龜'),
    ('\u{2ef2}', '亀'),
    ('\u{2ef3}', '龟'),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kition_fonts::DROID_SANS_FALLBACK_FULL;

    #[test]
    fn a_radical_has_an_ideograph_of_the_same_length_that_the_chinese_font_draws() {
        let radicals: Vec<char> = ('\u{2e80}'..='\u{2fd5}').filter(|c| ideograph_of_radical(*c).is_some()).collect();
        assert_eq!(radicals.iter().filter(|c| **c >= '\u{2f00}').count(), 214, "every Kangxi radical has one");
        assert_eq!(radicals.len(), 214 + 100);
        for radical in radicals {
            let ideograph = ideograph_of_radical(radical).unwrap();
            assert_eq!(ideograph.len_utf8(), radical.len_utf8());
            assert!(DROID_SANS_FALLBACK_FULL.covers(ideograph), "{radical:?} {ideograph:?}");
            assert_eq!(ideograph_of_radical(ideograph), None);
        }
    }

    #[test]
    fn the_ideographs_are_the_ones_of_the_radicals() {
        for (radical, ideograph) in
            [('\u{2f00}', '一'), ('\u{2f08}', '人'), ('\u{2f24}', '大'), ('\u{2f2f}', '工'), ('\u{2f54}', '水'), ('\u{2fd5}', '龠')]
        {
            assert_eq!(ideograph_of_radical(radical), Some(ideograph));
        }
        for (radical, ideograph) in [('\u{2e9f}', '母'), ('\u{2ec5}', '见'), ('\u{2ed3}', '长'), ('\u{2ef3}', '龟')] {
            assert_eq!(ideograph_of_radical(radical), Some(ideograph));
        }
        for c in ['a', '人', '\u{2e7f}', '\u{2e80}', '\u{2e87}', '\u{2e9a}', '\u{2fd6}'] {
            assert_eq!(ideograph_of_radical(c), None, "{c:?}");
        }
    }
}
