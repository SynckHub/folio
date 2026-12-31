//! The numbers that Word counts itself, where it counts as Folio does.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
};

use folio_format::{ClauseCounter, Document, Fields, Kind, Number, NumberingPattern};

use super::{HANGING, INDENT};
use crate::package::WORD;

/// The list of bullets, before those of the numbers.
const BULLETS: usize = 1;
const LEVELS: usize = 9;

/// Which numbers Word counts. Its lists all count together, and one can start a level anew.
#[derive(Default)]
pub(super) struct Lists {
    patterns: [Option<NumberingPattern>; LEVELS],
    /// Where each list starts a level, the first one nowhere.
    starts: Vec<Option<(usize, u64)>>,
    clauses: HashMap<(usize, usize), (usize, usize)>,
    /// Where the words of a level stand and how far its number is from there, in twips.
    pub places: [Option<(i64, i64)>; LEVELS],
}

impl Lists {
    pub fn new(
        documents: &[(Option<&str>, &Document)],
        fields: &Fields,
        left_out: &HashSet<Option<&str>>,
    ) -> Self {
        let style = fields.numbering_style();
        let mut counter = ClauseCounter::new(style.clone());
        let mut lists = Self::default();
        let mut counts = [None::<u64>; LEVELS];
        for (part, (file, document)) in documents.iter().enumerate() {
            // Word counts what is in a box or a header apart.
            let apart: Vec<_> = document
                .blocks()
                .filter(|block| {
                    use Kind::*;
                    matches!(block.kind(), Quote | TextBox | Header | Footer)
                })
                .map(|block| block.span())
                .collect();
            for clause in document.clauses() {
                counter.advance(clause);
                if left_out.contains(file) {
                    continue;
                }
                let start = clause.node.span().start;
                if !matches!(clause.number, Number::Automatic)
                    // It has a bullet, and Word shows one of them.
                    || clause.node.kind() == Kind::Bullet
                    || clause.level > LEVELS
                    || apart.iter().any(|span| span.contains(&start))
                {
                    continue;
                }
                let level = clause.level - 1;
                let own = counter.counts();
                let Ok(count) = u64::try_from(own[level]) else {
                    continue;
                };
                let pattern = style.pattern(clause);
                let is_same = match pattern {
                    NumberingPattern::Decimal => count <= i32::MAX as u64,
                    // Word goes on with `bb`.
                    NumberingPattern::LowerLetter => (1..=27).contains(&count),
                    NumberingPattern::LowerRoman => (1..=3999).contains(&count),
                    NumberingPattern::DottedDecimal => {
                        count > 0
                            && own[..level]
                                .iter()
                                .zip(counts)
                                .all(|(own, count)| u128::from(count.unwrap_or(1)) == (*own).max(1))
                    }
                };
                if !is_same || *lists.patterns[level].get_or_insert(pattern) != pattern {
                    continue;
                }
                if lists.starts.is_empty() {
                    lists.starts.push(None);
                }
                // A list starts its level again each time, so that one that has done so
                // cannot count from one.
                let has_started = lists
                    .starts
                    .last()
                    .unwrap()
                    .is_some_and(|(at, _)| at == level);
                let next = match counts[level] {
                    Some(last) => Some(last + 1),
                    None if has_started => None,
                    None => Some(1),
                };
                if next != Some(count) {
                    lists.starts.push(Some((level, count)));
                }
                counts[level] = Some(count);
                counts[level + 1..].fill(None);
                let list = BULLETS + lists.starts.len();
                lists.clauses.insert((part, start), (list, level));
            }
        }
        lists
    }

    /// The list and the level of a clause, if Word counts it.
    pub fn of(&self, id: (usize, usize)) -> Option<(usize, usize)> {
        self.clauses.get(&id).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.clauses.is_empty()
    }

    pub fn write(&self) -> String {
        let mut out = format!(
            r#"<w:numbering xmlns:w="{WORD}"><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>"#
        );
        let level = |out: &mut String, index: usize, format, is_legal: bool, text: &str, place| {
            let (left, first): (i64, i64) = place;
            let legal = if is_legal { "<w:isLgl/>" } else { "" };
            let first = match first < 0 {
                true => format!(r#"w:hanging="{}""#, -first),
                false => format!(r#"w:firstLine="{first}""#),
            };
            write!(out, r#"<w:lvl w:ilvl="{index}"><w:start w:val="1"/><w:numFmt w:val="{format}"/>{legal}<w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{left}" {first}/></w:pPr></w:lvl>"#).unwrap();
        };
        for index in 0..LEVELS {
            let place = (index as i64 * INDENT + HANGING, -HANGING);
            level(&mut out, index, "bullet", false, "•", place);
        }
        out.push_str("</w:abstractNum>");
        if !self.is_empty() {
            out.push_str(
                r#"<w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="multilevel"/>"#,
            );
            for index in 0..LEVELS {
                let own = index + 1;
                let pattern = self.patterns[index].unwrap_or(NumberingPattern::Decimal);
                let (format, text) = match pattern {
                    NumberingPattern::Decimal => ("decimal", format!("%{own}.")),
                    NumberingPattern::LowerLetter => ("lowerLetter", format!("(%{own})")),
                    NumberingPattern::LowerRoman => ("lowerRoman", format!("(%{own})")),
                    NumberingPattern::DottedDecimal => {
                        let parts: Vec<_> = (1..=own).map(|level| format!("%{level}")).collect();
                        ("decimal", parts.join("."))
                    }
                };
                let is_legal = pattern == NumberingPattern::DottedDecimal;
                let usual = (index as i64 * INDENT + HANGING, -HANGING);
                let place = self.places[index].unwrap_or(usual);
                level(&mut out, index, format, is_legal, &text, place);
            }
            out.push_str("</w:abstractNum>");
        }
        write!(
            out,
            r#"<w:num w:numId="{BULLETS}"><w:abstractNumId w:val="0"/></w:num>"#
        )
        .unwrap();
        for (index, start) in self.starts.iter().enumerate() {
            let id = BULLETS + 1 + index;
            write!(out, r#"<w:num w:numId="{id}"><w:abstractNumId w:val="1"/>"#).unwrap();
            if let Some((level, start)) = start {
                write!(out, r#"<w:lvlOverride w:ilvl="{level}"><w:startOverride w:val="{start}"/></w:lvlOverride>"#).unwrap();
            }
            out.push_str("</w:num>");
        }
        out.push_str("</w:numbering>");
        out
    }
}
