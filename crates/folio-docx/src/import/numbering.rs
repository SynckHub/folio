use super::{XmlNode, attr, child, children, value};
use std::collections::HashMap;

const MAX_MARKER_BYTES: usize = 1024;

#[derive(Clone, Copy)]
struct Level<'a> {
    format: &'a str,
    style: Option<&'a str>,
    text: &'a str,
    start: u64,
    /// Whether a list starts here the first time it is used, though others counted before.
    starts: bool,
    restart: Option<usize>,
    legal: bool,
    properties: Option<XmlNode<'a>>,
}

#[derive(Default)]
pub(super) struct Numbering<'a> {
    lists: HashMap<&'a str, List<'a>>,
    /// One set for all lists of a definition.
    counters: Vec<[Option<u64>; 9]>,
}

struct List<'a> {
    levels: [Option<Level<'a>>; 9],
    counter: usize,
    used: [bool; 9],
}

pub(super) enum Marker<'a> {
    Bullet,
    Number { text: String, format: &'a str },
}

impl<'a> Numbering<'a> {
    pub(super) fn new(xml: Option<XmlNode<'a>>) -> Self {
        let Some(root) = xml else {
            return Self::default();
        };
        let definitions: HashMap<_, _> = children(root, "abstractNum")
            .filter_map(|node| Some((attr(node, "abstractNumId")?, node)))
            .collect();
        let named: HashMap<_, _> = definitions
            .iter()
            .filter_map(|(&id, &node)| Some((value(node, "styleLink")?, (id, node))))
            .collect();
        let mut counters = Vec::new();
        let mut shared = HashMap::new();
        let mut lists = HashMap::new();
        for node in children(root, "num") {
            let Some((id, definition)) = attr(node, "numId").zip(value(node, "abstractNumId"))
            else {
                continue;
            };
            let Some(&outline) = definitions.get(definition) else {
                continue;
            };
            // A definition can stand for the one of a list style.
            let (definition, outline) = value(outline, "numStyleLink")
                .and_then(|style| named.get(style).copied())
                .unwrap_or((definition, outline));
            let defined = indexed_levels(children(outline, "lvl"));
            let overrides = indexed_levels(children(node, "lvlOverride"));
            let levels = std::array::from_fn(|index| {
                let replacement = overrides[index];
                let mut definition = replacement
                    .and_then(|node| child(node, "lvl"))
                    .or(defined[index])
                    .map(level)?;
                if let Some(start) = replacement.and_then(|node| value(node, "startOverride")) {
                    (definition.start, definition.starts) = (start.parse().unwrap_or(1), true);
                }
                Some(definition)
            });
            // Lists of one definition count together.
            let counter = *shared.entry(definition).or_insert_with(|| {
                counters.push([None; 9]);
                counters.len() - 1
            });
            let used = [false; 9];
            lists.insert(
                id,
                List {
                    levels,
                    counter,
                    used,
                },
            );
        }
        Self { lists, counters }
    }

    /// Which lists count together.
    pub(super) fn counter(&self, id: &str) -> Option<usize> {
        self.lists.get(id).map(|list| list.counter)
    }

    pub(super) fn is_bullet(&self, id: &str, index: usize) -> bool {
        self.level(id, index)
            .is_some_and(|level| level.format == "bullet")
    }

    /// What a list says of its paragraphs.
    pub(super) fn properties(&self, id: &str, index: usize) -> Option<XmlNode<'a>> {
        self.level(id, index)?.properties
    }

    fn level(&self, id: &str, index: usize) -> Option<Level<'a>> {
        *self.lists.get(id)?.levels.get(index)?
    }

    pub(super) fn style_level(&self, id: &str, style: &str) -> Option<usize> {
        self.lists
            .get(id)?
            .levels
            .iter()
            .position(|level| level.is_some_and(|level| level.style == Some(style)))
    }

    pub(super) fn next(&mut self, id: &str, index: usize) -> Option<Marker<'a>> {
        let list = self.lists.get_mut(id)?;
        let counters = &mut self.counters[list.counter];
        let level = (*list.levels.get(index)?)?;
        if level.starts && !std::mem::replace(&mut list.used[index], true) {
            counters[index] = None;
        }
        counters[index] = Some(counters[index].map_or(level.start, |n| n.saturating_add(1)));
        for deeper in index + 1..list.levels.len() {
            if let Some(level) = list.levels[deeper] {
                let restart = level.restart.filter(|&n| n <= deeper);
                if restart.map_or(index < deeper, |n| n == index + 1) {
                    counters[deeper] = None;
                }
            }
        }
        if level.format == "bullet" {
            return Some(Marker::Bullet);
        }
        if level.text.len() > MAX_MARKER_BYTES {
            return None;
        }
        let mut text = String::new();
        let mut chars = level.text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '%'
                && let Some(reference) = chars.peek().and_then(|ch| ch.to_digit(10))
                && reference != 0
            {
                chars.next();
                let reference = reference as usize - 1;
                if reference <= index {
                    let referenced = list.levels[reference]?;
                    let number = counters[reference].unwrap_or(referenced.start);
                    let format = if level.legal && referenced.format != "none" {
                        "decimal"
                    } else {
                        referenced.format
                    };
                    text.push_str(&format_number(format, number)?);
                }
            } else {
                text.push(ch);
            }
            if text.len() > MAX_MARKER_BYTES {
                return None;
            }
        }
        Some(Marker::Number {
            text: folio_spelling(text.trim()),
            format: level.format,
        })
    }
}

/// `text` as Folio writes such a number, when only its punctuation differs:
/// `1` and `1)` read `1.`, `a.` reads `(a)`, and `1.1.` reads `1.1`.
fn folio_spelling(text: &str) -> String {
    let bare = text
        .trim_start_matches('(')
        .trim_end_matches([')', '.', ':']);
    if text.starts_with('(') && text.ends_with(')') || bare.is_empty() {
        return text.into();
    }
    if bare
        .split('.')
        .all(|group| !group.is_empty() && group.bytes().all(|byte| byte.is_ascii_digit()))
    {
        let end = if bare.contains('.') { "" } else { "." };
        return format!("{bare}{end}");
    }
    if bare.len() <= 4 && bare.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return format!("({bare})");
    }
    text.into()
}

fn indexed_levels<'a>(nodes: impl Iterator<Item = XmlNode<'a>>) -> [Option<XmlNode<'a>>; 9] {
    let mut levels = [None; 9];
    for node in nodes {
        if let Some(slot) = attr(node, "ilvl")
            .and_then(|index| index.parse::<usize>().ok())
            .and_then(|index| levels.get_mut(index))
        {
            slot.get_or_insert(node);
        }
    }
    levels
}

fn level(node: XmlNode<'_>) -> Level<'_> {
    Level {
        format: value(node, "numFmt").unwrap_or("decimal"),
        style: value(node, "pStyle"),
        text: value(node, "lvlText").unwrap_or(""),
        start: value(node, "start")
            .and_then(|n| n.parse().ok())
            .unwrap_or(1),
        starts: false,
        restart: value(node, "lvlRestart").and_then(|n| n.parse().ok()),
        legal: child(node, "isLgl").is_some_and(super::enabled),
        properties: child(node, "pPr"),
    }
}

fn format_number(format: &str, number: u64) -> Option<String> {
    match format {
        "decimal" => Some(number.to_string()),
        "decimalZero" => Some(format!("{number:02}")),
        "none" => Some(String::new()),
        "lowerLetter" | "upperLetter" if (1..=780).contains(&number) => {
            let base = if format == "upperLetter" { b'A' } else { b'a' };
            let index = number - 1;
            // Word uses A .. Z, AA .. ZZ, AAA .. ZZZ.
            Some(
                char::from(base + (index % 26) as u8)
                    .to_string()
                    .repeat((index / 26 + 1) as usize),
            )
        }
        "lowerRoman" | "upperRoman" if (1..=3999).contains(&number) => {
            let mut number = number;
            let mut text = String::new();
            for (value, label) in [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ] {
                while number >= value {
                    text.push_str(label);
                    number -= value;
                }
            }
            if format == "lowerRoman" {
                text.make_ascii_lowercase();
            }
            Some(text)
        }
        "lowerLetter" | "upperLetter" | "lowerRoman" | "upperRoman" => Some(number.to_string()),
        _ => None,
    }
}
