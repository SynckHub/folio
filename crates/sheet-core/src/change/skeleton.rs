//! What is around the sections of a tab, as one text in which each section is a sign on a line
//! of its own. So a section moves, comes and goes as a word of the text does.

use std::collections::HashMap;

use crate::doc::{Block, Doc, Id, Tab};

/// The signs are of the parts of Unicode that nobody else gives a meaning: the first one for a
/// section of the state, and the first one for those that a change names.
const THERE: u32 = 0xF_8000;
const PLACED: u32 = 0x10_8000;
/// How many there are of each.
const MOST: u32 = 0x7FFD;

/// What a sign stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sign {
    /// A section of the state, by its number.
    There(u32),
    /// One that a change puts there, by its place in the list of the change.
    Placed(u32),
}

impl Sign {
    pub fn read(c: char) -> Option<Self> {
        match u32::from(c) {
            c if (THERE..THERE + MOST).contains(&c) => Some(Self::There(c - THERE)),
            c if (PLACED..PLACED + MOST).contains(&c) => Some(Self::Placed(c - PLACED)),
            _ => None,
        }
    }

    pub fn write(self) -> char {
        let c = match self {
            Self::There(number) => THERE + number.min(MOST - 1),
            Self::Placed(number) => PLACED + number.min(MOST - 1),
        };
        char::from_u32(c).expect("these are characters")
    }
}

/// The sections of some states, each with its number.
pub(crate) fn numbers(docs: &[&Doc]) -> HashMap<Id, u32> {
    let mut numbers = HashMap::new();
    for section in docs.iter().flat_map(|doc| doc.sections()) {
        let next = numbers.len() as u32;
        numbers.entry(section.id).or_insert(next);
    }
    numbers
}

pub(crate) fn skeleton(tab: &Tab, numbers: &HashMap<Id, u32>) -> String {
    let mut text = String::new();
    for block in &tab.blocks {
        let sign;
        let more: &str = match block {
            Block::Space(text) | Block::Broken(text, _) => text,
            Block::Section(section) => {
                let number = numbers.get(&section.id).copied().unwrap_or_default();
                sign = format!("{}\n", Sign::There(number).write());
                &sign
            }
        };
        // The last line of a file can have no end.
        if !text.is_empty() && !text.ends_with('\n') && !more.is_empty() {
            text += tab.newline;
        }
        text += more;
    }
    text
}

/// A part of such a text.
#[derive(Debug, PartialEq)]
pub(crate) enum Part<'a> {
    Text(&'a str),
    Sign(Sign),
}

pub(crate) fn parts(skeleton: &str) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let (mut start, mut at) = (0, 0);
    for line in skeleton.split_inclusive('\n') {
        let mut chars = line.trim_end_matches(['\n', '\r']).chars();
        let sign = chars.next().and_then(Sign::read);
        // A sign that came into a line of text has its place after it.
        let sign = sign.filter(|_| chars.next().is_none());
        if let Some(sign) = sign {
            if start < at {
                parts.push(Part::Text(&skeleton[start..at]));
            }
            parts.push(Part::Sign(sign));
            start = at + line.len();
        }
        at += line.len();
    }
    if start < at {
        parts.push(Part::Text(&skeleton[start..at]));
    }
    parts
}

/// The text with each sign on a line of its own, also where two edits came together.
pub(crate) fn tidied(skeleton: &str) -> String {
    let mut text = String::with_capacity(skeleton.len());
    let mut rest = skeleton.chars().peekable();
    while let Some(c) = rest.next() {
        let is_sign = Sign::read(c).is_some();
        if is_sign && !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push(c);
        if is_sign && !matches!(rest.peek(), Some('\n' | '\r')) {
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_stand_between_texts() {
        let (a, b) = (Sign::There(3).write(), Sign::Placed(0).write());
        let text = tidied(&format!("One\n{a}\ntwo{b}three"));
        assert_eq!(text, format!("One\n{a}\ntwo\n{b}\nthree"));
        let all = parts(&text);
        let signs = [Part::Sign(Sign::There(3)), Part::Sign(Sign::Placed(0))];
        assert_eq!(all[1], signs[0]);
        assert_eq!(all[3], signs[1]);
        assert_eq!(all.len(), 5);
    }
}
