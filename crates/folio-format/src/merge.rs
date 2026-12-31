//! What two people did at once to the same lines, as both meant it.
//!
//! Edits of different lines pass one another ([`edits::transform`]). On a line that both changed,
//! letters are not enough: two groups `{color=red}`, or the marks around words that overlap,
//! would cross. There each letter, field or line end has its own marks, look and link, each
//! word of a group is a value, and for one value the later one wins.

use std::ops::Range;

use crate::{
    Kind, Node,
    commands::{Edit, InlineStyle},
    edits::{self, apply, difference, transform},
    marks::{Emphasis, Part, nest},
    parse, read_words,
};

/// Above this size, lines are merged only as letters.
const MOST: usize = 1 << 16;

/// Marks that can stand inside of a link as well as around it.
const MOVABLE: Emphasis = Emphasis::ALL.minus(Emphasis::SCRIPTS).minus(Emphasis::CODE);

/// `mine`, which was made from `base`, on the text that somebody else made of it before.
pub fn merge(base: &str, theirs: &str, mine: &str) -> String {
    if base == theirs || theirs == mine {
        return mine.into();
    }
    if base == mine {
        return theirs.into();
    }
    let edits = [theirs, mine].map(|text| difference(base, text));
    if let Some(moved) = with_moved_lines(base, &edits[0], &edits[1]) {
        return apply(theirs, &moved);
    }
    let passed = apply(theirs, &rebase_lines(base, &edits[0], &edits[1]));
    if [base, theirs, mine]
        .iter()
        .any(|text| text.len() > MOST || text.contains("```"))
    {
        return passed;
    }
    // Without the edits themselves, the words tell better than the signs which letter is which.
    let [(shown, base), (their_text, theirs), (my_text, mine)] = [base, theirs, mine].map(|text| {
        let mut units = read(text);
        let mut shown = String::new();
        for unit in &mut units {
            unit.at = shown.len();
            match unit.sign {
                Sign::Char(c) => shown.push(c),
                Sign::Line => shown.push('\n'),
                Sign::Cell => shown.push('\u{1}'),
                Sign::Whole(_) => shown.push('\u{fffc}'),
                Sign::Start | Sign::End => {}
            }
        }
        (shown, units)
    });
    let theirs = Side::new(&base, &difference(&shown, &their_text), theirs);
    let mine = Side::new(&base, &difference(&shown, &my_text), mine);
    spelled(&merge_units(&base, &theirs, &mine), &passed).unwrap_or(passed)
}

/// Whether two gave something of a line another value, such as a color, a link or the level of a
/// heading, and not the same one. Of what they typed this says nothing.
pub(crate) fn disagree(base: &str, theirs: &str, mine: &str) -> bool {
    fn other<T: PartialEq>(base: &T, theirs: &T, mine: &T) -> bool {
        theirs != base && mine != base && theirs != mine
    }
    let units = read(base);
    let [theirs, mine] =
        [theirs, mine].map(|text| Side::new(&units, &difference(base, text), read(text)));
    units.iter().enumerate().any(|(index, unit)| {
        let (Some(theirs), Some(mine)) = (theirs.unit(index), mine.unit(index)) else {
            return false;
        };
        let value = |unit: &Unit, name: &String| {
            let mut words = unit.look.iter();
            let word = words.find(|(other, _)| other == name);
            word.map(|(_, written)| written.clone())
        };
        let mut names = theirs.look.iter().chain(&unit.look).map(|(name, _)| name);
        other(&unit.raw, &theirs.raw, &mine.raw)
            || other(&unit.link, &theirs.link, &mine.link)
            || names.any(|name| other(&value(unit, name), &value(theirs, name), &value(mine, name)))
    })
}

/// The edits `mine` of `base` as edits of the text that `theirs` left, which came first.
pub fn rebase(base: &str, theirs: &[Edit], mine: &[Edit]) -> Vec<Edit> {
    if theirs.is_empty() || mine.is_empty() {
        return transform(mine, theirs);
    }
    with_moved_lines(base, theirs, mine).unwrap_or_else(|| rebase_lines(base, theirs, mine))
}

fn rebase_lines(base: &str, theirs: &[Edit], mine: &[Edit]) -> Vec<Edit> {
    let mut out: Vec<Edit> = Vec::new();
    let mut done = 0;
    for both in both(base, theirs, mine) {
        if both.lines.len() > MOST || is_code(base, both.lines.start) {
            continue;
        }
        let within = |all: &[Edit]| -> Vec<Edit> {
            let within = all.iter().map(|(range, new)| {
                let start = range.start - both.lines.start;
                (start..start + range.len(), new.clone())
            });
            within.collect()
        };
        let lines = &base[both.lines.clone()];
        let their_edits = within(&theirs[both.theirs.clone()]);
        let my_edits = within(&mine[both.mine.clone()]);
        let now = apply(lines, &their_edits);
        let Some(merged) = merge_lines(lines, &their_edits, &my_edits, &now) else {
            continue;
        };
        let shift: isize = theirs[..both.theirs.start].iter().map(grown).sum();
        let start = both.lines.start.checked_add_signed(shift).expect("a place");
        // New lines before these stand before what they put at the beginning of the first.
        let before = transform(&mine[done..both.mine.start], theirs).into_iter();
        let place = |range: Range<usize>| range.start.min(start)..range.end.min(start);
        out.extend(before.map(|(range, new)| (place(range), new)));
        done = both.mine.end;
        let changes = difference(&now, &merged).into_iter();
        out.extend(changes.map(|(range, new)| (start + range.start..start + range.end, new)));
    }
    out.extend(transform(&mine[done..], theirs));
    edits::joined(out)
}

fn grown((range, new): &Edit) -> isize {
    new.len() as isize - range.len() as isize
}

/// Lines that both changed, and which of the edits of each did.
struct Both {
    lines: Range<usize>,
    theirs: Range<usize>,
    mine: Range<usize>,
}

/// The lines that an edit changes. Whole lines that come or go change no other one.
fn touched(text: &str, (range, new): &Edit) -> Range<usize> {
    let is_start = |at: usize| at == 0 || text[..at].ends_with('\n');
    if is_start(range.start) && is_start(range.end) && (new.is_empty() || new.ends_with('\n')) {
        return range.clone();
    }
    let start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[range.end..].find('\n');
    start..end.map_or(text.len(), |at| range.end + at + 1)
}

fn both(base: &str, theirs: &[Edit], mine: &[Edit]) -> Vec<Both> {
    let mut all: Vec<(Range<usize>, bool, usize)> = Vec::new();
    for (edits, is_mine) in [(theirs, false), (mine, true)] {
        let each = edits.iter().enumerate();
        all.extend(each.map(|(index, edit)| (touched(base, edit), is_mine, index)));
    }
    all.sort_by_key(|(lines, _, index)| (lines.start, lines.end, *index));
    let mut found: Vec<Both> = Vec::new();
    for (lines, is_mine, index) in all {
        let meets = |last: &&mut Both| lines.start < last.lines.end;
        let last = match found.last_mut().filter(meets) {
            Some(last) => {
                last.lines.end = last.lines.end.max(lines.end);
                last
            }
            None => {
                found.push(Both {
                    lines,
                    theirs: 0..0,
                    mine: 0..0,
                });
                found.last_mut().expect("the one just added")
            }
        };
        let edits = if is_mine {
            &mut last.mine
        } else {
            &mut last.theirs
        };
        *edits = match edits.start == edits.end {
            true => index..index + 1,
            false => edits.start.min(index)..edits.end.max(index + 1),
        };
    }
    found.retain(|both| !both.theirs.is_empty() && !both.mine.is_empty());
    found
}

/// Whether a line is in a code fence, where signs are what they are.
fn is_code(text: &str, at: usize) -> bool {
    let mut open = None;
    for line in text[..at].lines() {
        let line = line.trim_start_matches([' ', '\t', '>']);
        let ticks = line.len() - line.trim_start_matches('`').len();
        match open {
            None if ticks >= 3 => open = Some(ticks),
            Some(count) if ticks >= count && line[ticks..].trim().is_empty() => open = None,
            _ => {}
        }
    }
    open.is_some()
}

/// The words of a group by name, as they are written.
type Words = Vec<(String, String)>;

fn words_of(inside: &str) -> Option<Words> {
    let mut words = Words::new();
    for word in read_words(inside)? {
        let is_label = word.name.starts_with('#') && word.value.is_none();
        let name = if is_label { "#" } else { word.name };
        words.retain(|(other, _)| other != name);
        words.push((name.into(), inside[word.span].into()));
    }
    Some(words)
}

fn merge_words(base: &Words, theirs: &Words, mine: &Words) -> Words {
    let value = |words: &Words, name: &str| {
        let word = words.iter().find(|(other, _)| other == name);
        word.map(|(_, written)| written.clone())
    };
    let mut merged = theirs.clone();
    merged.retain(|(name, _)| value(mine, name).is_some() || value(base, name).is_none());
    for (name, written) in mine {
        if value(base, name).as_ref() == Some(written) {
            continue;
        }
        match merged.iter_mut().find(|(other, _)| other == name) {
            Some((_, old)) => old.clone_from(written),
            None => merged.push((name.clone(), written.clone())),
        }
    }
    merged
}

fn is_same_group(a: &Words, b: &Words) -> bool {
    a.len() == b.len() && a.iter().all(|word| b.contains(word))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sign {
    /// Before all lines, and after them.
    Start,
    End,
    /// Between two lines, and between two cells.
    Line,
    Cell,
    Char(char),
    /// A field, a footnote and such: one thing.
    Whole(Kind),
}

#[derive(Clone, Debug)]
struct Unit {
    sign: Sign,
    /// How it is written. Of a start or an end of a line, what the next line begins with, such as
    /// its number.
    raw: String,
    marks: Emphasis,
    /// The words of the pieces around it. At the end of a line or a cell, the group of that.
    look: Words,
    /// How the link around it ends.
    link: Option<String>,
    /// Where it is in its text.
    at: usize,
}

impl Unit {
    fn new(sign: Sign, raw: &str, at: usize) -> Self {
        Self {
            sign,
            raw: raw.into(),
            marks: Emphasis::NONE,
            look: Words::new(),
            link: None,
            at,
        }
    }

    fn is_inline(&self) -> bool {
        matches!(self.sign, Sign::Char(_) | Sign::Whole(_))
    }

    fn is_space(&self) -> bool {
        matches!(self.sign, Sign::Char(c) if c.is_whitespace())
    }

    /// Whether they read as the same. Nobody sees all marks of a space.
    fn reads_as(&self, other: &Self) -> bool {
        self.sign == other.sign
            && (self.is_space()
                || matches!(self.sign, Sign::Char(_) | Sign::Cell)
                || self.raw == other.raw)
            && (self.is_space()
                || self.marks == other.marks
                    && self.link == other.link
                    && is_same_group(&self.look, &other.look))
    }
}

/// The lines as units, from [`Sign::Start`] to [`Sign::End`].
fn read(text: &str) -> Vec<Unit> {
    let mut units = Vec::new();
    let mut at = 0;
    for (index, line) in text.split('\n').enumerate() {
        let (sign, place) = match index {
            0 => (Sign::Start, 0),
            _ => (Sign::Line, at - 1),
        };
        let first = units.len();
        units.push(Unit::new(sign, "", place));
        let (raw, group) = read_line(line, at, &mut units);
        units[first].raw = raw;
        units.push(Unit {
            look: group,
            ..Unit::new(Sign::End, "", 0)
        });
        at += line.len() + 1;
    }
    // The group of a line stands at its end, which starts the next one.
    let mut out: Vec<Unit> = Vec::with_capacity(units.len());
    for mut unit in units {
        if unit.sign == Sign::Line {
            unit.look = out.pop().expect("the end of the line before").look;
        }
        out.push(unit);
    }
    out.last_mut().expect("an end").at = text.len();
    out
}

/// The units of a line. Returns what stands before them, and its group.
fn read_line(line: &str, start: usize, out: &mut Vec<Unit>) -> (String, Words) {
    if let Some((name, words)) = head(line) {
        out.push(Unit {
            look: words,
            ..Unit::new(Sign::Whole(Kind::TextBox), name, start)
        });
        return (String::new(), Words::new());
    }
    let document = parse(line);
    let mut blocks = document.blocks();
    let Some(mut node) = blocks.next() else {
        return (String::new(), Words::new());
    };
    while matches!(node.kind(), Kind::Quote | Kind::Table)
        && let Some(child) = node.children().next()
        && child.span() == node.span()
    {
        node = child;
    }
    let mut first = None;
    let mut group = Words::new();
    match node.kind() {
        Kind::Blank => return (line.into(), group),
        Kind::Row | Kind::HeaderRow => {
            let mut raw = String::new();
            let mut words = Words::new();
            // Where the sign between two cells is.
            let mut between = None;
            for child in node.children() {
                match child.kind() {
                    Kind::Attributes => {
                        group = group_of(child);
                        end_cell(&mut raw, &mut words, &mut between, &mut first, out);
                    }
                    Kind::Cell | Kind::HeaderCell => {
                        let mut is_after = false;
                        for part in child.children() {
                            match part.kind() {
                                Kind::Markup | Kind::Blank => raw += part.text(),
                                Kind::Attributes => {
                                    // It stands before what ends the cell.
                                    words = group_of(part);
                                    is_after = true;
                                }
                                _ => {
                                    if !is_after {
                                        end_cell(
                                            &mut raw,
                                            &mut Words::new(),
                                            &mut between,
                                            &mut first,
                                            out,
                                        );
                                    }
                                    let inside = (Emphasis::NONE, &Words::new(), &None);
                                    walk(part, inside, start, out);
                                }
                            }
                        }
                    }
                    _ => {
                        // Two signs without words between them are two ends of cells.
                        if between.is_some() || first.is_none() && !raw.is_empty() {
                            end_cell(&mut raw, &mut Words::new(), &mut between, &mut first, out);
                        }
                        raw += child.text();
                        between = Some((start + child.span().start, std::mem::take(&mut words)));
                    }
                }
            }
            end_cell(&mut raw, &mut words, &mut between, &mut first, out);
        }
        Kind::Paragraph | Kind::Heading(_) | Kind::Clause | Kind::Bullet => {
            for child in node.children() {
                let is_before = match child.kind() {
                    Kind::Markup
                    | Kind::LiteralNumber
                    | Kind::AutomaticNumber
                    | Kind::ClauseEscape => true,
                    Kind::Text => child.text().trim().is_empty() && child.span().start > 0,
                    _ => false,
                };
                match child.kind() {
                    Kind::Attributes => {
                        first.get_or_insert(child.span().start);
                        group = group_of(child);
                    }
                    _ if is_before && first.is_none() => {}
                    _ => {
                        first.get_or_insert(child.span().start);
                        let inside = (Emphasis::NONE, &Words::new(), &None);
                        walk(child, inside, start, out);
                    }
                }
            }
            return (line[..first.unwrap_or(line.len())].into(), group);
        }
        kind => {
            out.push(Unit::new(Sign::Whole(kind), line, start));
            return (String::new(), group);
        }
    }
    (line[..first.unwrap_or(line.len())].into(), group)
}

/// Ends a cell with what stands between it and the next one. The first of a row only starts it.
fn end_cell(
    raw: &mut String,
    words: &mut Words,
    between: &mut Option<(usize, Words)>,
    first: &mut Option<usize>,
    out: &mut Vec<Unit>,
) {
    let raw = std::mem::take(raw);
    match (between.take(), first.is_some()) {
        (_, false) => *first = Some(raw.len()),
        (Some((at, look)), true) => out.push(Unit {
            look,
            ..Unit::new(Sign::Cell, &raw, at)
        }),
        (None, true) => {}
    }
    words.clear();
}

/// `[text] {at=2,3}`, `::: box {fill=red}` and such: what a line starts, and its words.
fn head(line: &str) -> Option<(&str, Words)> {
    let text = line.trim_end();
    let group = text.strip_suffix('}').and_then(|text| text.rfind(" {"));
    let (name, words) = match group {
        Some(open) => (&text[..open], words_of(&text[open + 2..text.len() - 1])?),
        None => (text, Words::new()),
    };
    let word = name.trim_start();
    let is_head = matches!(word, "[text]" | "[line]" | "[header]" | "[footer]");
    (is_head || word.starts_with(":::")).then_some((name, words))
}

fn group_of(node: Node<'_>) -> Words {
    let text = node.text();
    let open = text.find('{').map_or(0, |open| open + 1);
    words_of(&text[open..text.len() - 1]).unwrap_or_default()
}

fn walk(
    node: Node<'_>,
    (marks, look, link): (Emphasis, &Words, &Option<String>),
    start: usize,
    out: &mut Vec<Unit>,
) {
    let at = start + node.span().start;
    let mut unit = |sign: Sign, raw: &str, at: usize| {
        out.push(Unit {
            marks,
            look: look.clone(),
            link: link.clone(),
            ..Unit::new(sign, raw, at)
        });
    };
    let text = node.text();
    if let Some(style) = InlineStyle::from_kind(node.kind()) {
        let mut inside: Vec<_> = node.children().skip(1).collect();
        inside.pop();
        let marks = marks.with(Emphasis::of(style));
        for child in inside {
            walk(child, (marks, look, link), start, out);
        }
        return;
    }
    match node.kind() {
        Kind::Text | Kind::CodeText => {
            for (offset, c) in text.char_indices() {
                unit(
                    Sign::Char(c),
                    &text[offset..offset + c.len_utf8()],
                    at + offset,
                );
            }
        }
        Kind::Escape => {
            let c = text.chars().next_back().expect("a sign");
            unit(Sign::Char(c), text, at + text.len() - c.len_utf8());
        }
        Kind::Link | Kind::CrossReference if node.child(Kind::LinkText).is_some() => {
            let label = node.child(Kind::LinkText).expect("a label");
            let ends = Some(text[label.span().end - node.span().start..].to_owned());
            for child in label.children() {
                walk(child, (marks, look, &ends), start, out);
            }
        }
        Kind::Styled if node.children().nth(2).is_some() => {
            let mut inside: Vec<_> = node.children().skip(1).collect();
            let own = group_of(inside.pop().expect("a group"));
            let look = merge_words(&Words::new(), look, &own);
            for child in inside {
                walk(child, (marks, &look, link), start, out);
            }
        }
        kind => unit(Sign::Whole(kind), text, at),
    }
}

/// The merged lines, or `None` if the edits that pass one another say the same.
fn merge_lines(base: &str, theirs: &[Edit], mine: &[Edit], now: &str) -> Option<String> {
    let passed = apply(now, &transform(mine, theirs));
    let units = read(base);
    let their_side = Side::new(&units, theirs, read(now));
    let my_side = Side::new(&units, mine, read(&apply(base, mine)));
    spelled(&merge_units(&units, &their_side, &my_side), &passed)
}

/// How the units are written, or `None` if `passed` says the same or nothing can.
fn spelled(units: &[Unit], passed: &str) -> Option<String> {
    let is_right = |text: &str| {
        let found = read(text);
        found.len() == units.len() && found.iter().zip(units).all(|(a, b)| a.reads_as(b))
    };
    let mut ways = [false, true]
        .into_iter()
        .map(|is_escaped| write(units, is_escaped));
    if is_right(passed) {
        // Marks that could be one are longer.
        let plain = ways.next().expect("the first way");
        return Some(plain).filter(|plain| plain.len() < passed.len() && is_right(plain));
    }
    ways.find(|text| is_right(text))
}

/// What one of the two made of the units.
struct Side {
    units: Vec<Unit>,
    /// Which one each unit of the base is now.
    now: Vec<Option<usize>>,
    /// The new ones, and the unit of the base before which they stand.
    new: Vec<(usize, usize)>,
}

impl Side {
    fn new(base: &[Unit], edits: &[Edit], units: Vec<Unit>) -> Self {
        let last = units.len() - 1;
        let mut is_old = vec![false; units.len()];
        let now = base.iter().map(|unit| {
            let index = match unit.sign {
                Sign::Start => 0,
                Sign::End => last,
                sign => {
                    let is_gone = |(range, _): &Edit| range.contains(&unit.at);
                    if edits.iter().any(is_gone) {
                        return None;
                    }
                    let at = edits::relocate(edits, unit.at, true);
                    let first = units.partition_point(|unit| unit.at < at);
                    let same = |index: &usize| units[*index].at == at && units[*index].sign == sign;
                    (first..units.len().min(first + 2)).find(same)?
                }
            };
            is_old[index] = true;
            Some(index)
        });
        let now = now.collect();
        // Where a place of the new text was in the old one.
        let was = |at: usize| {
            let mut shift = 0isize;
            for (range, new) in edits {
                let start = range.start.checked_add_signed(shift).expect("a place");
                if at < start {
                    break;
                }
                if at < start + new.len() {
                    return range.start;
                }
                shift += grown(&(range.clone(), new.clone()));
            }
            at.checked_add_signed(-shift).expect("a place")
        };
        let new = (0..units.len()).filter(|index| !is_old[*index]);
        let new = new.map(|index| {
            let at = was(units[index].at);
            let before = base.partition_point(|unit| unit.sign == Sign::Start || unit.at < at);
            (before.min(base.len() - 1), index)
        });
        let new = new.collect();
        Self { units, now, new }
    }

    fn unit(&self, index: usize) -> Option<&Unit> {
        self.now[index].map(|now| &self.units[now])
    }
}

fn merge_units(base: &[Unit], theirs: &Side, mine: &Side) -> Vec<Unit> {
    let mut is_kept: Vec<bool> = (0..base.len())
        .map(|index| theirs.now[index].is_some() && mine.now[index].is_some())
        .collect();
    let mut dropped = [Vec::new(), Vec::new()];
    let mut left_over = Vec::new();
    for (own, (side, other)) in [(theirs, mine), (mine, theirs)].into_iter().enumerate() {
        for (before, index) in &side.new {
            let is_gone = |range: Range<usize>| range.clone().all(|at| other.now[at].is_none());
            let is_edge = |at: &usize| !base[*at].is_inline();
            let is_line = |at: &usize| !base[*at].is_inline() && base[*at].sign != Sign::Cell;
            let first = (0..*before).rev().find(is_line).unwrap_or(0);
            let last = (*before..base.len())
                .find(is_line)
                .unwrap_or(base.len() - 1);
            let is_line_gone = is_gone(first + 1..last + 1);
            let left = (0..*before).rev().find(is_edge).unwrap_or(0);
            let right = (*before..base.len())
                .find(is_edge)
                .unwrap_or(base.len() - 1);
            let is_row = base[left].sign == Sign::Cell || base[right].sign == Sign::Cell;
            if is_row {
                // Nothing stays of a cell that is gone.
                let ends = [left, right].into_iter();
                let mut ends = ends.filter(|at| base[*at].sign == Sign::Cell);
                let is_cell_gone = is_gone(left + 1..right) && ends.any(|at| is_gone(at..at + 1));
                let sign = side.units[*index].sign;
                if is_line_gone || is_cell_gone && matches!(sign, Sign::Char(_) | Sign::Whole(_)) {
                    dropped[own].push(*index);
                }
            } else if is_line_gone && base[last].sign == Sign::Line {
                // What somebody wrote in a line that is gone has a line of its own.
                is_kept[last] = true;
                left_over.push(last);
            }
        }
    }
    let mut out = Vec::new();
    let mut news = [theirs.new.iter().peekable(), mine.new.iter().peekable()];
    for (index, unit) in base.iter().enumerate() {
        for (own, (side, other)) in [(theirs, mine), (mine, theirs)].into_iter().enumerate() {
            while let Some((before, new)) = news[own].next_if(|(before, _)| *before <= index) {
                if dropped[own].contains(new) {
                    continue;
                }
                let mut unit = side.units[*new].clone();
                let is_first = out.last().is_none_or(|unit: &Unit| !unit.is_inline());
                let line = (*before..base.len()).find(|at| !base[*at].is_inline());
                if unit.is_space() && is_first && line.is_some_and(|at| left_over.contains(&at)) {
                    continue;
                }
                if unit.is_inline() && *before > 0 {
                    take_from_around(&mut unit, base, other, *before);
                }
                out.push(unit);
            }
        }
        if !is_kept[index] {
            continue;
        }
        let theirs = theirs.unit(index).unwrap_or(unit);
        let mine = mine.unit(index).unwrap_or(unit);
        out.push(merge_unit(unit, theirs, mine));
    }
    out
}

/// One value of three: that of `mine` if it is new.
fn later<T: Clone + PartialEq>(base: &T, theirs: &T, mine: &T) -> T {
    if mine != base { mine } else { theirs }.clone()
}

fn merge_marks(base: Emphasis, theirs: Emphasis, mine: Emphasis) -> Emphasis {
    let gone = base - mine;
    (theirs - gone).with(mine - base)
}

fn merge_unit(base: &Unit, theirs: &Unit, mine: &Unit) -> Unit {
    let raw = match base.sign {
        Sign::Whole(kind) if theirs.raw != base.raw && mine.raw != base.raw => {
            merge_whole(kind, &base.raw, &theirs.raw, &mine.raw)
        }
        _ => later(&base.raw, &theirs.raw, &mine.raw),
    };
    Unit {
        sign: base.sign,
        raw,
        marks: merge_marks(base.marks, theirs.marks, mine.marks),
        look: merge_words(&base.look, &theirs.look, &mine.look),
        link: later(&base.link, &theirs.link, &mine.link),
        at: 0,
    }
}

/// A footnote or a picture that both changed.
fn merge_whole(kind: Kind, base: &str, theirs: &str, mine: &str) -> String {
    /// What stands before the words, the words, and what ends it.
    fn note(text: &str) -> Option<(&str, &str)> {
        text.split_once(' ').filter(|_| text.ends_with(']'))
    }
    fn group(text: &str) -> Option<(&str, Words)> {
        match text
            .strip_suffix('}')
            .and_then(|text| text.rsplit_once(")"))
        {
            Some((before, group)) => {
                let words = words_of(group.strip_prefix('{')?)?;
                Some((&text[..before.len() + 1], words))
            }
            None => Some((text, Words::new())),
        }
    }
    let merged = match kind {
        Kind::Footnote => (|| {
            let ((open, base), (_, theirs), (_, mine)) = (note(base)?, note(theirs)?, note(mine)?);
            let inside = |text: &str| text[..text.len() - 1].to_owned();
            let merged = merge(&inside(base), &inside(theirs), &inside(mine));
            Some(format!("{open} {merged}]"))
        })(),
        Kind::Picture => (|| {
            let ((a, base), (b, theirs), (c, mine)) = (group(base)?, group(theirs)?, group(mine)?);
            let words = merge_words(&base, &theirs, &mine);
            Some(format!("{}{}", later(&a, &b, &c), write_group(&words)))
        })(),
        _ => None,
    };
    merged.unwrap_or_else(|| mine.into())
}

/// New words within others that got a mark, a look or a link meanwhile get it too.
fn take_from_around(unit: &mut Unit, base: &[Unit], other: &Side, before: usize) {
    let around = [before - 1, before].map(|index| Some((&base[index], other.unit(index)?)));
    let [Some(left), Some(right)] = around else {
        return;
    };
    if !left.0.is_inline() || !right.0.is_inline() {
        return;
    }
    let on = |(was, is): (&Unit, &Unit)| is.marks - was.marks;
    let off = |(was, is): (&Unit, &Unit)| was.marks - is.marks;
    unit.marks = (unit.marks - (off(left) & off(right))).with(on(left) & on(right));
    if left.0.look == right.0.look && left.1.look == right.1.look {
        unit.look = merge_words(&left.0.look, &unit.look, &left.1.look);
    }
    if left.0.link == right.0.link && left.1.link == right.1.link {
        unit.link = later(&left.0.link, &unit.link, &left.1.link);
    }
}

fn write_group(words: &Words) -> String {
    if words.is_empty() {
        return String::new();
    }
    let words: Vec<_> = words.iter().map(|(_, written)| written.as_str()).collect();
    format!("{{{}}}", words.join(" "))
}

fn write(units: &[Unit], is_escaped: bool) -> String {
    let mut out = String::new();
    let mut at = 0;
    for (index, unit) in units.iter().enumerate() {
        if unit.is_inline() {
            continue;
        }
        let words = &units[at..index];
        write_inline(words, [false; 2], Emphasis::NONE, is_escaped, &mut out);
        let group = write_group(&unit.look);
        // The space after a number is also the one before the group.
        if !group.is_empty() && !(words.is_empty() && out.ends_with(' ')) {
            out.push(' ');
        }
        out += &group;
        if unit.sign == Sign::Line {
            out.push('\n');
        }
        out += &unit.raw;
        at = index + 1;
    }
    out
}

/// A unit, or those that are in one piece or link.
enum Item<'a> {
    One(&'a Unit),
    Within(&'a [Unit], [bool; 2], String),
}

/// Writes words with their marks, looks and links. `is_within` says whether the brackets of their
/// look and of their link are there already, and `around` which marks are.
fn write_inline(
    units: &[Unit],
    is_within: [bool; 2],
    around: Emphasis,
    is_escaped: bool,
    out: &mut String,
) {
    let mut items = Vec::new();
    let looks = with_spaces(units, |unit| match is_within[0] || is_line_head(unit) {
        true => Words::new(),
        false => unit.look.clone(),
    });
    let links = with_spaces(units, |unit| match is_within[1] {
        true => None,
        false => unit.link.clone(),
    });
    let mut at = 0;
    while at < units.len() {
        let is_same = |to: &usize| is_same_group(&looks[at], &looks[*to]);
        let look_end = (at..units.len()).take_while(is_same).count() + at;
        if !looks[at].is_empty() {
            let ends = format!("]{}", write_group(&looks[at]));
            items.push(Item::Within(
                &units[at..look_end],
                [true, is_within[1]],
                ends,
            ));
            at = look_end;
            continue;
        }
        let link_end = (at..look_end)
            .take_while(|to| links[*to] == links[at])
            .count()
            + at;
        match &links[at] {
            Some(ends) => {
                let link = &units[at..link_end];
                items.push(Item::Within(link, [is_within[0], true], ends.clone()));
            }
            None => items.extend(units[at..link_end].iter().map(Item::One)),
        }
        at = link_end;
    }
    let parts: Vec<_> = items
        .iter()
        .map(|item| match item {
            Item::One(unit) => Part {
                // A space in code cannot be raised.
                emphasis: match unit.is_space() && unit.marks.has(Emphasis::CODE) {
                    true => unit.marks - around - Emphasis::SCRIPTS,
                    false => unit.marks - around,
                },
                is_space: unit.is_space(),
            },
            Item::Within(units, ..) => {
                let words = units.iter().filter(|unit| !unit.is_space());
                Part {
                    emphasis: words.fold(MOVABLE, |all, unit| all & unit.marks) - around,
                    is_space: units.iter().all(Unit::is_space),
                }
            }
        })
        .collect();
    let mut runs = nest(&parts);
    // Around one link or piece they stand inside of it.
    runs.retain(|(run, _)| run.len() > 1 || matches!(items[run.start], Item::One(_)));
    let mut later = runs.into_iter().peekable();
    let mut open: Vec<(usize, InlineStyle)> = Vec::new();
    for at in 0..=items.len() {
        while let Some((_, style)) = open.pop_if(|(end, _)| *end == at) {
            out.push_str(style.sign());
        }
        while let Some((run, style)) = later.next_if(|(run, _)| run.start == at) {
            out.push_str(style.sign());
            open.push((run.end, style));
        }
        let has = open
            .iter()
            .fold(around, |all, (_, style)| all | Emphasis::of(*style));
        match items.get(at) {
            Some(Item::One(unit)) => match unit.sign {
                Sign::Char(c) if has.has(Emphasis::CODE) => out.push(c),
                Sign::Char(c) if c.is_whitespace() => {
                    // Only so can it stand within raised or lowered letters.
                    out.extend((!(has & Emphasis::SCRIPTS).is_none()).then_some('\\'));
                    out.push(c);
                }
                Sign::Char(c) if is_escaped && "\\*_`[]{}~=^<".contains(c) => {
                    out.push('\\');
                    out.push(c);
                }
                _ if is_line_head(unit) => {
                    let group = write_group(&unit.look);
                    let space = if group.is_empty() { "" } else { " " };
                    *out += &format!("{}{space}{group}", unit.raw);
                }
                _ => out.push_str(&unit.raw),
            },
            Some(Item::Within(units, is_within, ends)) => {
                out.push('[');
                write_inline(units, *is_within, has, is_escaped, out);
                out.push_str(ends);
            }
            None => {}
        }
    }
}

/// What each unit has, and a space only what both words beside it have.
fn with_spaces<T: Clone + Default + PartialEq>(units: &[Unit], of: impl Fn(&Unit) -> T) -> Vec<T> {
    let mut all: Vec<T> = Vec::with_capacity(units.len());
    for (at, unit) in units.iter().enumerate() {
        if !unit.is_space() {
            all.push(of(unit));
            continue;
        }
        let after = units[at..].iter().find(|unit| !unit.is_space());
        let same = after.map(&of).filter(|after| all.last() == Some(after));
        all.push(same.unwrap_or_default());
    }
    all
}

fn is_line_head(unit: &Unit) -> bool {
    unit.sign == Sign::Whole(Kind::TextBox)
}

/// A line that somebody took from one place to another, without what stands before its words.
struct Moved<'a> {
    words: &'a str,
    /// Where it was.
    from: Range<usize>,
}

/// The lines that edits took from one place to another.
fn moved<'a>(base: &'a str, edits: &[Edit]) -> Vec<Moved<'a>> {
    fn lines(text: &str, edits: &[Edit]) -> Vec<Range<usize>> {
        let lines = edits.iter().map(|edit| touched(text, edit));
        let mut lines: Vec<_> = lines.flat_map(|range| lines_in(text, range)).collect();
        lines.dedup();
        lines
    }
    let gone = lines(base, edits);
    if gone.len() < 2 && !edits.iter().any(|(_, new)| new.contains('\n')) {
        return Vec::new();
    }
    let new = apply(base, edits);
    let mut shift = 0isize;
    let there = edits.iter().map(|(range, text)| {
        let start = range.start.checked_add_signed(shift).expect("a place");
        shift += grown(&(range.clone(), text.clone()));
        (start..start + text.len(), base[range.clone()].to_owned())
    });
    let there: Vec<_> = there.collect();
    let now = lines(&new, &there);
    let count = |text: &str, all: &[Range<usize>], words: &str| {
        all.iter()
            .filter(|range| text[(*range).clone()] == *words)
            .count()
    };
    let is_moved = |from: &Range<usize>| {
        let words = &base[from.clone()];
        // Where it would be if it had stayed.
        let stays = edits::relocate(edits, from.start, true);
        !words.is_empty()
            && count(base, &gone, words) == 1
            && count(&new, &now, words) == 1
            && !now
                .iter()
                .any(|to| to.start == stays && new[to.clone()] == *words)
    };
    let found = gone.iter().filter(|range| is_moved(range));
    let found = found.map(|from| Moved {
        words: &base[from.clone()],
        from: from.clone(),
    });
    found.collect()
}

/// The words of the lines in a range, without what stands before them.
fn lines_in(text: &str, range: Range<usize>) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = range.start;
    text[range].split_inclusive('\n').map(move |line| {
        let start = at + before_words(line);
        at += line.len();
        start..at - usize::from(line.ends_with('\n'))
    })
}

/// How long the number, the bullet or the `#` before the words of a line is.
fn before_words(line: &str) -> usize {
    let mut rest = line.trim_start_matches([' ', '\t']);
    for _ in 0..2 {
        let word = rest.split([' ', '\t', '\n']).next().unwrap_or_default();
        let is_mark = matches!(word, "-" | "*" | "+" | ">" | "#.")
            || !word.is_empty() && word.chars().all(|c| c == '#')
            || word.ends_with(['.', ')'])
                && word.len() < 12
                && word.starts_with(|c: char| c.is_ascii_digit() || c == '(');
        if is_mark && rest.len() > word.len() {
            rest = rest[word.len()..].trim_start_matches([' ', '\t']);
        }
    }
    line.len() - rest.len()
}

/// The result where one took a line elsewhere that the other changed, or both took it.
fn with_moved_lines(base: &str, theirs: &[Edit], mine: &[Edit]) -> Option<Vec<Edit>> {
    let (their_moves, my_moves) = (moved(base, theirs), moved(base, mine));
    if their_moves.is_empty() && my_moves.is_empty() {
        return None;
    }
    let within = |edits: &[Edit], from: &Range<usize>| -> Vec<Edit> {
        let within = edits.iter();
        let within = within.filter(|(range, new)| {
            from.start <= range.start && range.end <= from.end && !new.contains('\n')
        });
        within.cloned().collect()
    };
    let mut rest = [theirs.to_vec(), mine.to_vec()];
    // The words of a line, and what the other one did to them.
    let mut carried: Vec<(&str, Vec<Edit>)> = Vec::new();
    for (moves, other) in [(&my_moves, 0), (&their_moves, 1)] {
        for line in moves {
            let changes = within(&rest[other], &line.from);
            if changes.is_empty() {
                continue;
            }
            rest[other].retain(|edit| !changes.contains(edit));
            let changes = changes.into_iter().map(|(range, new)| {
                let start = range.start - line.from.start;
                (start..start + range.len(), new)
            });
            carried.push((line.words, changes.collect()));
        }
    }
    // Taken twice, it is where the later one put it.
    let mut is_twice = false;
    for line in &their_moves {
        if my_moves.iter().any(|mine| mine.from == line.from) {
            for (_, new) in &mut rest[0] {
                let lines: Vec<_> = new.split_inclusive('\n').collect();
                let is_it =
                    |text: &&str| text.trim_end_matches('\n')[before_words(text)..] == *line.words;
                if let Some(index) = lines.iter().position(is_it) {
                    *new = [&lines[..index], &lines[index + 1..]].concat().concat();
                    is_twice = true;
                    break;
                }
            }
        }
    }
    if carried.is_empty() && !is_twice {
        return None;
    }
    let [their_rest, my_rest] = rest;
    let now = apply(base, &their_rest);
    let mut result = apply(&now, &rebase_lines(base, &their_rest, &my_rest));
    for (words, changes) in carried {
        let found =
            lines_in(&result, 0..result.len()).find(|range| result[range.clone()] == *words);
        if let Some(line) = found {
            let changed = apply(words, &changes);
            result.replace_range(line, &changed);
        }
    }
    Some(difference(&apply(base, theirs), &result))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::commands::{self, InlineStyle, LookChange, Selection};

    #[test]
    fn both_get_what_they_meant() {
        for (base, theirs, mine, expected) in [
            // The look of a box, and the place of a text.
            (
                "::: box {fill=red padding=4}\nOne\n:::",
                "::: box {fill=blue padding=4}\nOne\n:::",
                "::: box {fill=red padding=9}\nOne more\n:::",
                "::: box {fill=blue padding=9}\nOne more\n:::",
            ),
            (
                "[text] {at=1,1 fill=red}\n  One",
                "[text] {at=2,1 fill=red}\n  One",
                "[text] {at=1,1 fill=blue}\n  One",
                "[text] {at=2,1 fill=blue}\n  One",
            ),
            // Marks over words that overlap.
            (
                "the Seller shall pay",
                "the **Seller shall** pay",
                "*the Seller* shall pay",
                "*the* ***Seller* shall** pay",
            ),
            (
                "the Seller shall pay",
                "the **Seller** shall pay",
                "the Seller**s** shall pay",
                "the **Sellers** shall pay",
            ),
            // Words that are gone leave no marks behind.
            ("a b c", "a c", "a **b** c", "a c"),
            ("a b c", "a **b** c", "a c", "a c"),
            // Typed within what somebody made bold, and beside it.
            (
                "the Seller",
                "the **Seller**",
                "the Selbigler",
                "the **Selbigler**",
            ),
            (
                "the Seller",
                "the Sellers",
                "the **Seller**",
                "the **Seller**s",
            ),
            // The words of a group are values.
            (
                "One",
                "One {above=6}",
                "One {color=red}",
                "One {above=6 color=red}",
            ),
            (
                "One {above=6 align=center}",
                "One {above=8}",
                "One {above=9 align=center}",
                "One {above=9}",
            ),
            ("One", "# One", "One {color=red}", "# One {color=red}"),
            (
                "[text at=1,2 box=3x4]",
                "[text at=5,6 box=3x4]",
                "[text at=1,2 box=7x8]",
                "[text at=5,6 box=7x8]",
            ),
            // Pieces and links.
            (
                "one two three",
                "[one two]{color=red} three",
                "one [two three]{size=9}",
                "[one]{color=red} [two]{color=red size=9} [three]{size=9}",
            ),
            (
                "one two three",
                "[one two](https://a.b) three",
                "one **two three**",
                "[one **two**](https://a.b) **three**",
            ),
            // Enter while somebody makes the line bold.
            ("one two", "**one two**", "one \ntwo", "**one** \n**two**"),
            // What somebody wrote in a line that is gone.
            (
                "one\ntwo\nthree",
                "one\ntwo more\nthree",
                "one\nthree",
                "one\nmore\nthree",
            ),
            // A row that is gone is gone, and so is a column.
            (
                "| a | b |\n| c | d |\n| e | f |\n",
                "| a | b |\n| c x | d |\n| e | f |\n",
                "| a | b |\n| e | f |\n",
                "| a | b |\n| e | f |\n",
            ),
            ("| a | b |\n", "| a | b x |\n", "| a |\n", "| a |\n"),
            (
                "| a | b |\n",
                "| a | x | b |\n",
                "| a | b y |\n",
                "| a | x | b y |\n",
            ),
            (
                "| a | b |\n",
                "| a {fill=red} | b |\n",
                "| a {color=red} | b |\n",
                "| a {fill=red color=red} | b |\n",
            ),
            // A line that goes elsewhere takes along what somebody writes in it.
            (
                "1. one\n2. two\n3. three\n",
                "1. one\n2. two more\n3. three\n",
                "1. two\n2. one\n3. three\n",
                "1. two more\n2. one\n3. three\n",
            ),
            (
                "1. one\n2. two\n3. three\n",
                "1. two\n2. one\n3. three\n",
                "1. one\n2. two more\n3. three\n",
                "1. two more\n2. one\n3. three\n",
            ),
            // In code a sign is a sign.
            (
                "```\na b\n```\n",
                "```\n*a* b\n```\n",
                "```\na *b*\n```\n",
                "```\n*a* *b*\n```\n",
            ),
        ] {
            assert_eq!(
                merge(base, theirs, mine),
                expected,
                "{base:?}: {theirs:?} and {mine:?}"
            );
        }
    }

    const LINES: [&str; 6] = [
        "the Seller shall pay the fee\n",
        "# Fees {color=red}\n",
        "1. one **two three** four {indent=1}\n",
        "see [the *whole* act](https://a.b) or {{fee}} now\n",
        "| north | the east |\n",
        "one[footnote: a note here] [red words]{color=red} end\n",
    ];

    /// What somebody does, on letters chosen by numbers.
    fn change(text: &str, (what, from, len): (u8, usize, usize)) -> Vec<Edit> {
        let places: Vec<_> = read(text)
            .iter()
            .filter(|u| u.is_inline())
            .map(|u| u.at)
            .collect();
        let start = places[from % places.len()];
        let end = places[(from + len) % places.len()]
            .max(places[(from + 1) % places.len()])
            .max(start + 1);
        let selections = [Selection {
            anchor: start,
            head: end,
        }];
        let document = parse(text);
        match what {
            0..8 => {
                let style = Emphasis::ALL.styles().nth(what as usize).expect("a style");
                commands::toggle_inline(&document, &selections, style).edits
            }
            8 | 9 => {
                let new = if what == 8 { "XY" } else { "Z z" };
                vec![(start..start, new.to_owned())]
            }
            10 => {
                let color = LookChange::Color(Some(crate::TextColor::Blue));
                commands::set_look(&document, &selections, color).edits
            }
            _ => commands::set_words(&document, &selections, &[("above", Some("7".into()))]).edits,
        }
    }

    fn visible(text: &str) -> String {
        read(text)
            .iter()
            .filter_map(|unit| match unit.sign {
                Sign::Char(c) => Some(c),
                Sign::Line => Some('\n'),
                _ => None,
            })
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(500))]

        /// Nobody sees a sign that nobody wrote, both find their letters, and marks that only one
        /// of them changed are as that one left them.
        #[test]
        fn commands_of_two_people_stay_whole(
            line in 0..LINES.len(),
            a in (0..12u8, 0..40usize, 1..12usize),
            b in (0..12u8, 0..40usize, 1..12usize),
        ) {
            let base = LINES[line];
            let edits = [change(base, a), change(base, b)];
            prop_assume!(edits[0] != edits[1]);
            let theirs = apply(base, &edits[0]);
            let mine = apply(base, &edits[1]);
            let exact = apply(&theirs, &rebase(base, &edits[0], &edits[1]));
            for merged in [exact, merge(base, &theirs, &mine)] {
            let shown = visible(&merged);
            let typed = |text: &str| visible(text).len() - visible(base).len();
            prop_assert_eq!(shown.len(), visible(base).len() + typed(&theirs) + typed(&mine), "{}", merged);
            prop_assert!(!shown.contains(['*', '_', '=', '~', '^', '`', '[', '{']), "{}", merged);
            if b.0 < 8 {
                let style = Emphasis::ALL.styles().nth(b.0 as usize).expect("a style");
                let has = |text: &str| {
                    let units = read(text);
                    let words = units.iter().filter(|u| u.is_inline() && !u.is_space() && !matches!(u.sign, Sign::Char('X' | 'Y' | 'Z' | 'z')));
                    words.map(|unit| unit.marks.has(Emphasis::of(style))).collect::<Vec<_>>()
                };
                let is_script = matches!(style, InlineStyle::Superscript | InlineStyle::Subscript | InlineStyle::Code);
                prop_assert!(is_script || a.0 == b.0 || (5..8).contains(&a.0) || has(&merged) == has(&mine), "{} {} {}", theirs, mine, merged);
            }
            }
        }

        /// Whatever two people type anywhere, it is edits of the text that is there.
        #[test]
        fn edits_stay_in_order(
            a in proptest::collection::vec((0..70usize, 0..9usize, 0..9usize), 1..5),
            b in proptest::collection::vec((0..70usize, 0..9usize, 0..9usize), 1..5),
        ) {
            const NEW: [&str; 9] =
                ["", "x", "**", "\n", "\n- new\n", "| a |\n", "`", " word", "- point\n"];
            let base = "Second document\n**Bold** and `code`\n\n- point\n- [link](a) more\n";
            let edits = |of: Vec<(usize, usize, usize)>| {
                let mut of: Vec<_> = of.into_iter().map(|(at, len, new)| {
                    let at = at.min(base.len());
                    (at..(at + len).min(base.len()), NEW[new].to_owned())
                }).collect();
                of.sort_by_key(|(range, _)| (range.start, range.end));
                let mut end = 0;
                of.retain(|(range, _)| {
                    let is_after = range.start >= end;
                    if is_after {
                        end = range.end;
                    }
                    is_after
                });
                edits::joined(of)
            };
            let (theirs, mine) = (edits(a), edits(b));
            let now = apply(base, &theirs);
            let rebased = rebase(base, &theirs, &mine);
            prop_assert!(edits::fits(&now, &rebased), "{:?} {:?} {:?}", theirs, mine, rebased);
        }
    }
}
