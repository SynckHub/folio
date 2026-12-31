//! Written numbers that follow from the numbers before them.
//!
//! Imported clauses are often flat ("1." then "1.1" at the same level), so this
//! goes by the spelling of the numbers and not by how the clauses nest.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use super::nesting::{self, Nesting, Origin};
use super::token::{self, Pattern};
use super::{content_column, indentation, is_item, line_column, marker};
use crate::commands::{Edit, block::columns, movement::compose};
use crate::{Clause, Document, Kind, Number, NumberingPattern};

/// The part of `doc` to replace, and the part of the other document to use.
pub(crate) type Part = (Range<usize>, Range<usize>);

#[derive(Clone, Copy, Eq, PartialEq)]
enum Family {
    /// "1." is 1 deep, "1.1" is 2.
    Decimal(usize),
    Letter {
        upper: bool,
    },
    Roman {
        upper: bool,
    },
}

impl Family {
    fn of(pattern: Pattern<'_>) -> Self {
        match pattern {
            Pattern::Decimal { prefix, .. } => {
                Self::Decimal(prefix.map_or(1, |prefix| prefix.split('.').count() + 1))
            }
            Pattern::Letter { upper } => Self::Letter { upper },
            Pattern::Roman { upper } => Self::Roman { upper },
        }
    }

    fn read(self, text: &str) -> Option<(Pattern<'_>, u128)> {
        match self {
            Self::Decimal(_) => token::decimal(text)
                .map(|(prefix, dot, value)| (Pattern::Decimal { prefix, dot }, value)),
            Self::Letter { upper } => token::ordinal(text, NumberingPattern::LowerLetter)
                .map(|value| (Pattern::Letter { upper }, value)),
            Self::Roman { upper } => token::ordinal(text, NumberingPattern::LowerRoman)
                .map(|value| (Pattern::Roman { upper }, value)),
        }
    }
}

struct Entry<'a> {
    family: Family,
    value: u128,
    /// "1.2" of "1.2." and "1" of "1.2".
    path: String,
    prefix: Option<&'a str>,
}

/// The last number of each family, outermost first.
#[derive(Default)]
struct Outline<'a>(Vec<Entry<'a>>);

impl<'a> Outline<'a> {
    fn entry(&self, family: Family) -> Option<&Entry<'a>> {
        self.0.iter().find(|entry| entry.family == family)
    }

    /// "(i)" follows "(h)", and also starts a list of its own after "(b)".
    fn read<'t>(&self, text: &'t str) -> Option<(Pattern<'t>, u128)> {
        self.0
            .iter()
            .rev()
            .filter(|entry| !matches!(entry.family, Family::Decimal(_)))
            .find_map(|entry| {
                token::literal(
                    text,
                    entry.value.saturating_add(1),
                    NumberingPattern::LowerRoman,
                )
                .filter(|&(pattern, value)| {
                    Family::of(pattern) == entry.family && value == entry.value.saturating_add(1)
                })
            })
            .or_else(|| token::literal(text, 1, NumberingPattern::LowerRoman))
    }

    /// The number that comes next in the family of `pattern`.
    fn next(&self, pattern: Pattern<'_>) -> String {
        let family = Family::of(pattern);
        let sibling = self.entry(family);
        let value = sibling.map_or(1, |entry| entry.value.saturating_add(1));
        let prefix = match family {
            Family::Decimal(depth) if depth > 1 => self
                .entry(Family::Decimal(depth - 1))
                .map(|parent| parent.path.as_str())
                .or(sibling.and_then(|entry| entry.prefix)),
            _ => None,
        };
        pattern.render(value, prefix)
    }

    fn push(&mut self, family: Family, value: u128, text: &str, prefix: Option<&'a str>) {
        let ends = |entry: &Entry| match (family, entry.family) {
            // What "2." ends has any letters, and decimals like "1.1".
            (Family::Decimal(depth), Family::Decimal(other)) => other >= depth,
            (Family::Decimal(_), _) => true,
            (_, other) => other == family,
        };
        if let Some(index) = self.0.iter().position(ends) {
            self.0.truncate(index);
        }
        self.0.push(Entry {
            family,
            value,
            path: text.trim_end_matches('.').to_owned(),
            prefix,
        });
    }
}

/// Where each written number that follows from the ones before it starts.
fn following(doc: &Document) -> HashMap<usize, Family> {
    let mut outline = Outline::default();
    let mut found = HashMap::new();
    for clause in doc.clauses() {
        let Number::Literal(text) = clause.number else {
            continue;
        };
        let Some((pattern, value)) = outline.read(text) else {
            continue;
        };
        let family = Family::of(pattern);
        if outline.next(pattern) == text {
            found.insert(marker(clause).span().start, family);
        }
        outline.push(family, value, text, pattern.prefix());
    }
    found
}

/// Write the numbers at these places again as they follow from the ones before.
/// Where a number was expected, what comes after follows from that one.
fn follow(
    doc: &Document,
    places: &HashMap<usize, Family>,
    expected: &HashMap<usize, &str>,
) -> Vec<Edit> {
    let mut outline = Outline::default();
    let mut edits = Vec::new();
    let mut indents = BTreeMap::new();
    for clause in doc.clauses() {
        let Number::Literal(text) = clause.number else {
            continue;
        };
        let at = marker(clause).span().start;
        let place = places.get(&at);
        let read = place
            .and_then(|family| family.read(text))
            .or_else(|| outline.read(text));
        let Some((pattern, value)) = read else {
            continue;
        };
        let family = Family::of(pattern);
        let next = place.map(|_| outline.next(pattern));
        if let Some(&number) = expected.get(&at)
            && number != next.as_deref().unwrap_or(text)
        {
            if let Some((pattern, value)) = outline.read(number) {
                outline.push(Family::of(pattern), value, number, None);
            }
            continue;
        }
        if let Some(next) = next
            && next != text
            && token::can_write(&next)
            && let Some((_, value)) = family.read(&next)
            && indent(clause, &next, &mut indents)
        {
            outline.push(family, value, &next, pattern.prefix());
            edits.push((marker(clause).span(), next));
            continue;
        }
        outline.push(family, value, text, pattern.prefix());
    }
    edits.extend(indents.into_iter().filter_map(|(at, extra)| {
        let width = isize::unsigned_abs(extra);
        match extra {
            0 => None,
            1.. => Some((at..at, " ".repeat(width))),
            _ => Some((at - width..at, String::new())),
        }
    }));
    edits.sort_by_key(|(span, _)| (span.start, span.end));
    edits
}

/// Keep what the clause contains under its text when the number gets wider or
/// narrower. False when that would change code, or indentation with tabs.
fn indent(clause: Clause<'_>, next: &str, indents: &mut BTreeMap<usize, isize>) -> bool {
    let node = clause.node;
    let extra = next.len() as isize - marker(clause).span().len() as isize;
    if extra == 0 || !is_item(node.kind()) {
        return true;
    }
    let column = content_column(node);
    let mut lines = Vec::new();
    let mut at = node.span().start;
    for (index, line) in node.text().split_inclusive('\n').enumerate() {
        if index > 0 && line_column(line).is_some() {
            let space = indentation(line);
            if space.contains('\t') || columns(space) < column {
                return false;
            }
            lines.push(at + space.len());
        }
        at += line.len();
    }
    // The indentation of code can be part of it.
    if !lines.is_empty()
        && node
            .descendants()
            .any(|child| child.kind() == Kind::CodeFence)
    {
        return false;
    }
    for at in lines {
        *indents.entry(at).or_default() += extra;
    }
    true
}

/// One of the documents, and what its numbers and lines follow from.
struct Version<'a> {
    source: &'a str,
    following: HashMap<usize, Family>,
    nesting: Nesting<'a>,
}

impl<'a> Version<'a> {
    fn new(doc: &'a Document) -> Self {
        Self {
            source: doc.source(),
            following: following(doc),
            nesting: Nesting::new(doc),
        }
    }
}

/// A document with some of its parts replaced, and the edits that make the
/// numbers in it follow again wherever they did before, in either document.
struct Staged {
    text: String,
    patches: Vec<Part>,
    numbers: Vec<Edit>,
}

impl Staged {
    fn new(
        doc: &Version,
        other: &Version,
        parts: &[Part],
        expected: &HashMap<usize, &str>,
    ) -> Self {
        let mut text = String::with_capacity(doc.source.len());
        let mut patches = Vec::with_capacity(parts.len());
        let mut end = 0;
        for (range, replacement) in parts {
            text.push_str(&doc.source[end..range.start]);
            let start = text.len();
            text.push_str(&other.source[replacement.clone()]);
            patches.push((range.clone(), start..text.len()));
            end = range.end;
        }
        text.push_str(&doc.source[end..]);

        let indents = indents(&text, doc, other, parts, &patches);
        let mut shifts = vec![0];
        for (span, new) in &indents {
            shifts.push(shifts.last().unwrap() + new.len() as isize - span.len() as isize);
        }
        let mut found = HashMap::new();
        for (&at, &family) in &other.following {
            let index = parts.partition_point(|(_, range)| range.start <= at);
            // A number replaced by itself was chosen, so it stays as it is.
            if let Some(index) = index.checked_sub(1)
                && parts[index].1.contains(&at)
                && other.source[parts[index].1.clone()]
                    .trim()
                    .contains([' ', '\t', '\n'])
            {
                let at = patches[index].1.start + (at - parts[index].1.start);
                let moved = indents.partition_point(|(span, _)| span.end <= at);
                found.insert(at.strict_add_signed(shifts[moved]), family);
            }
        }
        let (text, patches) = settle(&text, patches, &indents);
        let mut staged = Self {
            text,
            patches,
            numbers: Vec::new(),
        };
        let kept = doc.following.iter();
        found.extend(kept.filter_map(|(&at, &family)| Some((staged.place(at)?, family))));
        let expected = (expected.iter())
            .filter_map(|(&at, &number)| Some((staged.place(at)?, number)))
            .collect();
        staged.numbers = follow(&crate::parse(&staged.text), &found, &expected);
        staged
    }

    /// Where a place in the document is now, unless it was replaced.
    fn place(&self, at: usize) -> Option<usize> {
        let index = self.patches.partition_point(|(range, _)| range.start <= at);
        match index.checked_sub(1).map(|index| &self.patches[index]) {
            Some((range, _)) if at < range.end => None,
            Some((range, staged)) => Some(staged.end + (at - range.end)),
            None => Some(at),
        }
    }

    fn numbered(&self, range: Range<usize>) -> String {
        let first = (self.numbers).partition_point(|(span, _)| span.start < range.start);
        let mut text = self.text[range.clone()].to_owned();
        let edits = self.numbers[first..]
            .iter()
            .take_while(|(span, _)| span.end <= range.end);
        for (span, new) in edits.collect::<Vec<_>>().into_iter().rev() {
            text.replace_range(span.start - range.start..span.end - range.start, new);
        }
        text
    }
}

/// The indentation of the staged text to write again. A line has the owner of
/// its text, or of its indentation where that was replaced.
fn indents(
    text: &str,
    doc: &Version,
    other: &Version,
    parts: &[Part],
    patches: &[Part],
) -> Vec<Edit> {
    let within_line = |source: &str, at: usize| at > 0 && source.as_bytes()[at - 1] != b'\n';
    let mut next = 0;
    nesting::align(text, [&doc.nesting, &other.nesting], |line, at| {
        let first = next;
        while (patches.get(next)).is_some_and(|(_, staged)| staged.start <= at) {
            next += 1;
        }
        let here = &patches[first.saturating_sub(1)..next];
        // A number can change the indentation as well, so a patch has all or
        // none of it.
        let whole = (here.iter())
            .flat_map(|(_, staged)| [staged.start, staged.end])
            .any(|edge| line.start < edge && edge < at);
        let after = patches.get(next);
        let touched = here.iter().any(|(_, staged)| staged.end >= line.start)
            || after.is_some_and(|(_, staged)| staged.start < line.end);
        let last = next.checked_sub(1);
        let last = last.map(|last| (&parts[last], &patches[last].1));
        let chosen = last.is_some_and(|((a, b), staged)| {
            (line.start..=at).contains(&staged.end)
                && (within_line(doc.source, a.end) || within_line(other.source, b.end))
        });
        // The line is the same one in both when part of its text was replaced.
        let (document, at, also) = match last {
            Some(((a, b), staged)) if at < staged.end => {
                let rest = text.get(staged.end..line.end);
                let rest = rest.is_some_and(|rest| !rest.trim_end().is_empty());
                let also = rest && within_line(doc.source, a.end);
                (1, b.start + (at - staged.start), also.then_some(a.end))
            }
            Some(((a, b), staged)) if chosen => {
                let space = indentation(&other.source[b.end..]);
                let also = a.end + (at - staged.end);
                (1, b.end + space.len(), Some(also))
            }
            _ => {
                let at = last.map_or(at, |((a, _), staged)| a.end + (at - staged.end));
                let also = after
                    .filter(|(_, staged)| staged.start < line.end)
                    .map(|_| {
                        let (a, b) = &parts[next];
                        let breaks = doc.source[a.clone()].starts_with(['\r', '\n'])
                            || other.source[b.clone()].starts_with(['\r', '\n']);
                        (!breaks && within_line(other.source, b.start)).then_some(b.start)
                    });
                (0, at, also.flatten())
            }
        };
        Origin {
            document,
            text: at,
            also,
            chosen,
            touched,
            whole,
        }
    })
}

/// Make the edits to the staged text, and grow the patches to include them.
fn settle(text: &str, patches: Vec<Part>, edits: &[Edit]) -> (String, Vec<Part>) {
    let mut settled = String::with_capacity(text.len());
    let mut grown: Vec<Part> = Vec::with_capacity(patches.len() + edits.len());
    let mut patches = patches.into_iter().peekable();
    let mut edits = edits.iter().peekable();
    // How much of the document and of the staged text is done.
    let (mut old, mut done) = (0, 0);
    loop {
        let key = |span: &Range<usize>| (span.start, span.end);
        let patch = patches.peek().map(|(_, staged)| key(staged));
        let edit = edits.peek().map(|(span, _)| key(span));
        // What was deleted before a line comes before its indentation.
        let Some((start, mut end)) = [patch, edit].into_iter().flatten().min() else {
            break;
        };
        let (old_start, mut old_end, mut staged_end) = (old + (start - done), old, done);
        settled.push_str(&text[done..start]);
        let settled_start = settled.len();
        done = start;
        let mut first = true;
        loop {
            let joins =
                |span: &Range<usize>| span.start < end || first && key(span) == (start, end);
            if let Some((range, staged)) = patches.next_if(|(_, staged)| joins(staged)) {
                (old_end, staged_end) = (range.end, staged.end);
                end = end.max(staged.end);
            } else if let Some((span, new)) = edits.next_if(|(span, _)| joins(span)) {
                end = end.max(span.end);
                settled.push_str(&text[done..span.start]);
                settled.push_str(new);
                done = span.end;
            } else {
                break;
            }
            first = false;
        }
        settled.push_str(&text[done..end]);
        done = end;
        old = old_end + (end - staged_end);
        grown.push((old_start..old, settled_start..settled.len()));
    }
    settled.push_str(&text[done..]);
    (settled, grown)
}

/// Replace parts of `doc` with parts of `other`, in source order. Numbers that
/// followed from the ones before them still do afterwards.
pub(crate) fn replace_parts(doc: &Document, other: &Document, parts: &[Part]) -> Vec<Edit> {
    let (from, to) = (Version::new(doc), Version::new(other));
    let mut staged = Staged::new(&from, &to, parts, &HashMap::new());
    // Part of such a token came from each document, so leave it alone.
    let edges: Vec<_> = (staged.patches.iter())
        .flat_map(|(_, staged)| [staged.start, staged.end])
        .collect();
    staged.numbers.retain(|(span, _)| {
        let edge = edges.partition_point(|&edge| edge <= span.start);
        edges.get(edge).is_none_or(|&edge| edge >= span.end)
    });
    compose(doc.source(), &staged.text, staged.patches, staged.numbers)
}

/// Which of these changes of a number, or of indentation, follow from the other
/// changes: making only the others gives exactly the same text there.
pub(crate) fn consequences(
    old: &Document,
    new: &Document,
    changes: &[Part],
    numbers: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let mut found: Vec<_> = (0..changes.len())
        .filter(|&index| {
            let (a, b) = &changes[index];
            numbers(index) || in_indentation(old.source(), a) && in_indentation(new.source(), b)
        })
        .collect();
    if !found.iter().any(|&index| numbers(index)) {
        return Vec::new();
    }
    let (from, to) = (Version::new(old), Version::new(new));
    let mut expected: HashMap<_, _> = (found.iter())
        .filter(|&&index| numbers(index))
        .map(|&index| {
            let (a, b) = &changes[index];
            let at = skip_space(old.source(), a).start;
            (at, new.source()[b.clone()].trim())
        })
        .collect();
    // The first pass finds the numbers that stand for themselves. Others can
    // follow from those, which the next pass confirms.
    while !found.is_empty() {
        let mut rest = found.iter().copied().peekable();
        let parts: Vec<_> = (0..changes.len())
            .filter(|&index| rest.next_if_eq(&index).is_none())
            .map(|index| changes[index].clone())
            .collect();
        let staged = Staged::new(&from, &to, &parts, &expected);
        expected.clear();
        let before = found.len();
        found.retain(|&index| {
            let (a, b) = &changes[index];
            let a = skip_space(old.source(), a);
            let b = skip_space(new.source(), b);
            let Some(start) = staged.place(a.start) else {
                return false;
            };
            let here = widen(&staged.text, start..start + a.len());
            staged.numbered(here) == new.source()[widen(new.source(), b)]
        });
        if found.len() == before {
            break;
        }
    }
    found
}

fn in_indentation(source: &str, range: &Range<usize>) -> bool {
    let blank = |text: &str| text.bytes().all(|byte| matches!(byte, b' ' | b'\t'));
    let line = source[..range.start].rfind('\n').map_or(0, |at| at + 1);
    blank(&source[line..range.start]) && blank(&source[range.clone()])
}

/// The range without the spaces that it starts with or in.
fn skip_space(source: &str, range: &Range<usize>) -> Range<usize> {
    let start = range.start + indentation(&source[range.start..]).len();
    start..range.end.max(start)
}

/// The range with all of the indentation that it is in.
fn widen(source: &str, range: Range<usize>) -> Range<usize> {
    let line = source[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let space = line + indentation(&source[line..]).len();
    if range.start > space {
        return range;
    }
    line..range.end.max(space)
}
