//! Characters that only Word's symbol fonts show.

const GREEK_CAPITALS: &str = "ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ";
const GREEK_SMALL: &str = "αβχδεφγηιϕκλμνοπθρστυϖωξψζ";

pub(super) fn is_symbol_font(font: &str) -> bool {
    ["symbol", "wingdings", "wingdings 2", "webdings"].contains(&font.to_ascii_lowercase().as_str())
}

/// The character that looks like `code` in `font`. Word keeps such codes in a
/// private range of their own.
pub(super) fn symbol(font: &str, code: u32) -> Option<char> {
    let code = if (0xf000..=0xf0ff).contains(&code) {
        code - 0xf000
    } else {
        code
    };
    let letter = |letters: &str, first: u32| letters.chars().nth((code - first) as usize);
    match font.to_ascii_lowercase().as_str() {
        "wingdings" => Some(match code {
            0x20 => ' ',
            0x21 => '✏',
            0x22 => '✂',
            0x28 => '☎',
            0x2a => '✉',
            0x46 => '☞',
            0x4a => '☺',
            0x6c => '●',
            0x6d => '❍',
            0x6e => '■',
            0x6f | 0x70 | 0x71 | 0x72 | 0xa8 => '☐',
            0x75 => '◆',
            0x76 => '❖',
            0x9e => '·',
            0x9f => '•',
            0xa1 => '○',
            0xa4 => '◉',
            0xa7 => '▪',
            0xab => '★',
            0xd8 => '➢',
            0xdf => '←',
            0xe0 | 0xe8 => '→',
            0xe1 => '↑',
            0xe2 => '↓',
            0xf0 => '⇨',
            0xfb => '✗',
            0xfc => '✓',
            0xfd => '☒',
            0xfe => '☑',
            _ => return None,
        }),
        "wingdings 2" => Some(match code {
            0x20 => ' ',
            0x4f => '✗',
            0x50 => '✓',
            0x51 | 0x53 | 0x54 => '☒',
            0x52 => '☑',
            0x2a | 0x30 | 0xa3 => '☐',
            _ => return None,
        }),
        "webdings" => Some(match code {
            0x20 => ' ',
            0x61 => '✓',
            0x63 => '☐',
            0x72 => '✗',
            _ => return None,
        }),
        "symbol" => match code {
            0x41..=0x5a => letter(GREEK_CAPITALS, 0x41),
            0x61..=0x7a => letter(GREEK_SMALL, 0x61),
            0x2d => Some('−'),
            0x20..=0x3f | 0x5b | 0x5d | 0x5f | 0x7b..=0x7d => char::from_u32(code),
            0xa3 => Some('≤'),
            0xa5 => Some('∞'),
            0xab => Some('↔'),
            0xac => Some('←'),
            0xad => Some('↑'),
            0xae => Some('→'),
            0xaf => Some('↓'),
            0xb0 => Some('°'),
            0xb1 => Some('±'),
            0xb3 => Some('≥'),
            0xb4 => Some('×'),
            0xb7 => Some('•'),
            0xb8 => Some('÷'),
            0xb9 => Some('≠'),
            0xba => Some('≡'),
            0xbb => Some('≈'),
            0xbc => Some('…'),
            0xd2 | 0xe2 => Some('®'),
            0xd3 | 0xe3 => Some('©'),
            0xd4 | 0xe4 => Some('™'),
            0xd6 => Some('√'),
            0xde => Some('⇒'),
            0xe5 => Some('∑'),
            _ => None,
        },
        _ => None,
    }
}
