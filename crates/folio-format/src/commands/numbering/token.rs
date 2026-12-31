use crate::NumberingPattern::{self, *};
use crate::projection::display_number;

#[derive(Clone, Copy)]
pub(super) enum Pattern<'a> {
    Decimal { prefix: Option<&'a str>, dot: bool },
    Letter { upper: bool },
    Roman { upper: bool },
}

impl<'a> Pattern<'a> {
    pub(super) fn render(self, value: u128, parent: Option<&str>) -> String {
        match self {
            Self::Decimal { prefix, dot } => {
                let dot = if dot { "." } else { "" };
                if let Some(prefix) = prefix {
                    format!("{}.{value}{dot}", parent.unwrap_or(prefix))
                } else {
                    format!("{value}{dot}")
                }
            }
            Self::Letter { upper } | Self::Roman { upper } => {
                let pattern = if matches!(self, Self::Letter { .. }) {
                    LowerLetter
                } else {
                    LowerRoman
                };
                let mut text = display_number(pattern, &[value]);
                if upper {
                    text.make_ascii_uppercase();
                }
                text
            }
        }
    }

    pub(super) fn prefix(self) -> Option<&'a str> {
        match self {
            Self::Decimal { prefix, .. } => prefix,
            _ => None,
        }
    }

    pub(super) fn matches_style(self, style: NumberingPattern) -> bool {
        matches!(
            (self, style),
            (
                Self::Decimal {
                    prefix: None,
                    dot: true
                },
                Decimal
            ) | (
                Self::Decimal {
                    prefix: Some(_),
                    dot: false
                },
                DottedDecimal
            ) | (Self::Letter { upper: false }, LowerLetter)
                | (Self::Roman { upper: false }, LowerRoman)
        )
    }
}

pub(super) fn decimal(text: &str) -> Option<(Option<&str>, bool, u128)> {
    let dot = text.ends_with('.');
    let digits = text.strip_suffix('.').unwrap_or(text);
    let prefix = digits.rsplit_once('.').map(|(prefix, _)| prefix);
    let mut groups = digits.rsplit('.');
    let last = unsigned(groups.next()?)?;
    groups
        .all(|group| !group.is_empty() && group.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some((prefix, dot, last))
}

fn unsigned(text: &str) -> Option<u128> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn parenthesized(text: &str) -> Option<&str> {
    text.strip_prefix('(')?.strip_suffix(')')
}

fn letters(text: &str) -> Option<(bool, u128)> {
    if text.is_empty() || text.len() > 4 {
        return None;
    }
    let upper = text.bytes().all(|byte| byte.is_ascii_uppercase());
    if !upper && !text.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return None;
    }
    let value = text.bytes().fold(0, |value, byte| {
        value * 26 + u128::from(byte.to_ascii_lowercase() - b'a' + 1)
    });
    Some((upper, value))
}

fn roman(text: &str) -> Option<(bool, u128)> {
    if let Some(number) = unsigned(text) {
        return (4000..=9999).contains(&number).then_some((false, number));
    }
    let (upper, _) = letters(text)?;
    let mut last = 0;
    let mut value = 0u128;
    for byte in text.bytes().rev() {
        let digit = match byte.to_ascii_lowercase() {
            b'i' => 1,
            b'v' => 5,
            b'x' => 10,
            b'l' => 50,
            b'c' => 100,
            b'd' => 500,
            b'm' => 1000,
            _ => return None,
        };
        if digit < last {
            value = value.checked_sub(digit)?;
        } else {
            value += digit;
        }
        last = digit;
    }
    Pattern::Roman { upper }
        .render(value, None)
        .strip_prefix('(')?
        .strip_suffix(')')
        .filter(|&canonical| canonical == text)
        .map(|_| (upper, value))
}

/// A spelling can be both Roman and alphabetic. An exact fit for the
/// sequence wins, then multi-character Romans or the style of the level.
pub(super) fn literal(
    text: &str,
    expected: u128,
    style: NumberingPattern,
) -> Option<(Pattern<'_>, u128)> {
    if let Some((prefix, dot, value)) = decimal(text) {
        return Some((Pattern::Decimal { prefix, dot }, value));
    }
    let inner = parenthesized(text)?;
    let letter = letters(inner);
    let roman = roman(inner);
    if let Some((upper, value)) = roman
        && (value == expected
            || letter.is_none_or(|(_, letter)| {
                letter != expected && (style == LowerRoman || inner.len() > 1)
            }))
    {
        return Some((Pattern::Roman { upper }, value));
    }
    letter.map(|(upper, value)| (Pattern::Letter { upper }, value))
}

pub(super) fn ordinal(text: &str, pattern: NumberingPattern) -> Option<u128> {
    match pattern {
        Decimal | DottedDecimal => decimal(text).map(|(_, _, last)| last),
        LowerLetter => letters(parenthesized(text)?).map(|(_, number)| number),
        LowerRoman => roman(parenthesized(text)?).map(|(_, number)| number),
    }
}

// These are the only unparseable spellings the projection can produce:
// a single decimal group without its dot, or a parenthesized token wider
// than the grammar permits.
pub(super) fn can_write(text: &str) -> bool {
    if text.starts_with('(') {
        (3..=6).contains(&text.len())
    } else {
        text.contains('.')
    }
}

// Some conventional insertions are intentionally outside the grammar.
pub(super) fn loose_literal(text: &str) -> bool {
    if let Some(inner) = parenthesized(text)
        && let Some((first, rest)) = inner.split_once('-')
    {
        return (letters(first).is_some() || unsigned(first).is_some())
            && !rest.is_empty()
            && rest.bytes().all(|byte| byte.is_ascii_alphanumeric());
    }
    let Some((suffix, digits)) = text.as_bytes().split_last() else {
        return false;
    };
    suffix.is_ascii_uppercase() && !digits.is_empty() && decimal(&text[..digits.len()]).is_some()
}
