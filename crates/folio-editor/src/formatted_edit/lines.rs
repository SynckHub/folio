//! Splitting and joining lines without showing the syntax around their text.
//!
//! A line can start with a marker ("# ", "- ", "#. ", "> ") and end with
//! attributes (" {#label align=center}") that the reader does not see as text. They
//! belong to the line, so they must not travel with the text next to them.

use std::ops::Range;

use folio_format::{Kind, Word, is_fence, read_words};

use super::{Edit, is_divider, line_end};
use crate::projection::{Block, Projection};

pub(super) struct TextLine {
    pub block: Block,
    pub start: usize,
    /// After the marker.
    body: usize,
    /// Before the line ending.
    pub end: usize,
    /// After the line ending.
    next: usize,
    pub attributes: Option<Range<usize>>,
}

impl TextLine {
    /// The line at `offset`, unless it is part of a table, code or a picture,
    /// or holds no text of its own.
    pub fn at(projection: &Projection, offset: usize) -> Option<Self> {
        let source = projection.syntax.source();
        let (id, block) = projection.at(offset, false);
        if block.table.is_some() || !is_text(block.kind) {
            return None;
        }
        let start = source[..block.source.start]
            .rfind('\n')
            .map_or(0, |at| at + 1);
        let end = source[start..]
            .find('\n')
            .map_or(source.len(), |at| start + at);
        let root = projection.syntax.block(id.root);
        let nodes = || {
            root.into_iter()
                .flat_map(|root| root.descendants())
                .skip_while(|node| node.span().start < start)
                .take_while(|node| node.span().start <= end)
        };
        // One that starts or ends nothing is text up to its end.
        let is_written = (root.into_iter().chain(nodes()))
            .any(|node| is_fence(node.kind()) && (start..=end).contains(&node.span().start));
        let escape = nodes().find(|node| node.kind() == Kind::ClauseEscape);
        let body = if block.kind == Kind::Blank {
            end
        } else {
            escape.map_or_else(
                || start + marker(&source[start..end], block.kind),
                |escape| escape.span().end,
            )
        };
        Some(Self {
            start,
            body,
            end,
            next: (end + 1).min(source.len()),
            attributes: nodes()
                .find(|node| {
                    // The group of a piece of text belongs to that piece.
                    node.kind() == Kind::Attributes && !node.text().starts_with(']')
                })
                .filter(|_| !is_written)
                .map(|node| node.span()),
            block,
        })
    }

    pub fn starts_at(&self, offset: usize) -> bool {
        self.block.display_at(offset) <= self.block.prefix_end
    }

    /// Nothing but attributes stands after `offset`.
    pub fn ends_at(&self, offset: usize) -> bool {
        let end = self
            .attributes
            .as_ref()
            .map_or(self.block.text.len(), |attributes| {
                self.block.display_at(attributes.start)
            });
        self.block.display_at(offset) >= end
    }

    pub fn is_empty(&self) -> bool {
        self.ends_at(self.start)
    }

    /// The attributes of the first line and the change of those at the end, when
    /// `range` becomes a line ending. The first line stays the one that a label
    /// and start value describe. Both keep how it looks.
    pub fn split<'a>(
        &self,
        projection: &'a Projection,
        range: &Range<usize>,
    ) -> Option<(&'a str, Edit)> {
        let attributes = self.attributes.clone()?;
        let (starts, ends) = (self.starts_at(range.start), self.ends_at(range.end));
        if range.start > attributes.start || starts && !ends {
            return None;
        }
        let first = if starts && !self.has_marker() {
            ""
        } else {
            &projection.syntax.source()[attributes.clone()]
        };
        let second = if ends {
            String::new()
        } else {
            look_of_rest(&projection.syntax.source()[attributes.clone()])
        };
        Some((first, (attributes, second)))
    }

    /// Whether the line is still one of its kind without text.
    fn has_marker(&self) -> bool {
        self.start < self.body && self.block.kind != Kind::Blank
    }

    fn takes_attributes(&self) -> bool {
        matches!(
            self.block.kind,
            Kind::Heading(_) | Kind::Paragraph | Kind::Clause | Kind::Bullet
        )
    }
}

fn is_text(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Heading(_)
            | Kind::Bullet
            | Kind::Clause
            | Kind::Paragraph
            | Kind::Quote
            | Kind::Blank
    )
}

fn marker(line: &str, kind: Kind) -> usize {
    let lead = line.trim_start_matches([' ', '\t']);
    let own = match kind {
        Kind::Heading(level) => usize::from(level) + 1,
        Kind::Bullet | Kind::Quote => 2,
        _ => 0,
    }
    .min(lead.len());
    let number = matches!(kind, Kind::Heading(_) | Kind::Bullet | Kind::Clause)
        && lead[own..].starts_with("#. ");
    line.len() - lead.len() + own + if number { 3 } else { 0 }
}

/// The words of a line's group.
fn group_words(group: &str) -> Vec<Word<'_>> {
    let words = group.trim().strip_prefix('{');
    let words = words.and_then(|words| read_words(words.strip_suffix('}')?));
    words.unwrap_or_default()
}

/// The group of the second half of a line. Its label and start value stay with the first.
fn look_of_rest(group: &str) -> String {
    let words = group.trim().trim_start_matches('{');
    let kept: Vec<_> = group_words(group)
        .into_iter()
        .filter(|word| word.value.is_some() && word.name != "start")
        .map(|word| &words[word.span])
        .collect();
    match kept.is_empty() {
        true => String::new(),
        false => format!(" {{{}}}", kept.join(" ")),
    }
}

/// What takes the place of a range.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fill {
    Nothing,
    Typed,
    Pasted,
}

/// Lines that become one, in source order.
#[derive(Default)]
pub(super) struct Joins(Vec<Join>);

struct Join {
    first: TextLine,
    last: TextLine,
}

impl Joins {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Remove what `range` shows over several lines of text. The rest of the last
    /// line joins the first, unless nothing is left of the first: then that line
    /// goes and the last one stays what it is.
    ///
    /// Returns where the text that replaces the range goes, or nothing when the
    /// range does not run from one line of text to another.
    pub fn remove(
        &mut self,
        projection: &Projection,
        range: &Range<usize>,
        fill: Fill,
        removed: &mut Vec<Range<usize>>,
    ) -> Option<usize> {
        // Pasted lines bring markers of their own, so a selected one goes.
        let start = whole(projection, range.start).or_else(|| {
            let first = TextLine::at(projection, range.start)?;
            (fill == Fill::Pasted && range.start <= first.start).then_some(first.start)
        });
        if let Some(start) = start
            && let Some(last) = TextLine::at(projection, range.end)
            && range.end >= last.start
            && last.start > start
        {
            if fill == Fill::Pasted {
                let ends = last.ends_at(range.end);
                removed.push(start..if ends { last.end } else { last.body });
                if !ends {
                    visible(&last.block, range, removed);
                }
                return Some(last.body);
            }
            // A table, code or break goes as a whole, and the text after it stays
            // what it is.
            removed.push(start..last.start);
            visible(&last.block, range, removed);
            return Some(range.end.max(last.block.source_at(last.block.prefix_end)));
        }
        let (first, last) = between(projection, range)?;
        let chained = (self.0.last()).is_some_and(|join| join.last.start == first.start);
        if !chained && fill != Fill::Pasted && first.starts_at(range.start) {
            if !last.ends_at(range.end) {
                removed.push(first.start..last.start);
                visible(&last.block, range, removed);
                return Some(range.end.max(last.block.source_at(last.block.prefix_end)));
            }
            if fill == Fill::Nothing {
                removed.push(first.start..last.end);
                return Some(first.start);
            }
        }
        visible(&first.block, range, removed);
        removed.extend(first.attributes.clone());
        removed.push(first.end..last.body.max(last.start));
        visible(&last.block, range, removed);
        let at = first.block.source_at(first.block.display_at(range.start));
        self.0.push(Join { first, last });
        Some(at)
    }

    /// Give each joined line the attributes of its first part, and a label that
    /// only a later part had.
    pub fn attributes(self, projection: &Projection) -> Vec<Edit> {
        let source = projection.syntax.source();
        let text = |line: &TextLine| line.attributes.clone().map(|range| &source[range]);
        let mut edits = Vec::new();
        let mut joins = self.0.into_iter().peekable();
        while let Some(Join { first, mut last }) = joins.next() {
            let mut kept = text(&first).map(str::to_owned);
            let takes = first.takes_attributes();
            loop {
                if takes && let Some(label) = label(projection, &last) {
                    match &mut kept {
                        Some(kept) if group_words(kept).iter().all(|word| word.value.is_some()) => {
                            kept.insert_str(kept.len() - 1, &format!(" #{label}"));
                        }
                        Some(_) => {}
                        None => kept = Some(format!(" {{#{label}}}")),
                    }
                }
                let Some(next) = joins.next_if(|next| next.first.start == last.start) else {
                    break;
                };
                last = next.last;
            }
            if kept.as_deref() != text(&last) {
                let range = last.attributes.unwrap_or(last.end..last.end);
                edits.push((range, kept.unwrap_or_default()));
            }
        }
        edits
    }
}

fn label<'a>(projection: &'a Projection, line: &TextLine) -> Option<&'a str> {
    let attributes = line.attributes.as_ref()?;
    projection
        .syntax
        .block(projection.root_at(attributes.start))?
        .descendants()
        .find(|node| node.kind() == Kind::Label && attributes.contains(&node.span().start))
        .map(|node| node.text())
}

/// Remove what `range` shows over several lines, and leave the first and last of
/// them as two lines. Returns where the last one now starts.
pub(super) fn clear_between(
    projection: &Projection,
    range: &Range<usize>,
    removed: &mut Vec<Range<usize>>,
) -> Option<usize> {
    let (first, last) = between(projection, range)?;
    visible(&first.block, range, removed);
    removed.push(first.next..last.start);
    visible(&last.block, range, removed);
    Some(range.end.max(last.block.source_at(last.block.prefix_end)))
}

/// Attributes need text before them, or they would be text themselves. Remove
/// those of a line that these edits leave without any.
pub(super) fn drop_orphans(projection: &Projection, edits: &mut Vec<Edit>) {
    let source = projection.syntax.source();
    let mut orphans: Vec<Range<usize>> = Vec::new();
    for (range, _) in edits.iter().filter(|(range, _)| !range.is_empty()) {
        let Some(line) = TextLine::at(projection, range.end.min(source.len())) else {
            continue;
        };
        let Some(attributes) = line.attributes else {
            continue;
        };
        if orphans.contains(&attributes)
            || edits
                .iter()
                .any(|(range, _)| super::overlap(range, &attributes))
        {
            continue;
        }
        let first = edits
            .iter()
            .map(|(range, _)| range.start)
            .min()
            .unwrap()
            .min(line.start);
        let mut at = source[..first].rfind('\n').map_or(0, |at| at + 1);
        let mut before = String::new();
        for (range, text) in edits
            .iter()
            .filter(|(range, _)| range.end <= attributes.start)
        {
            before.push_str(&source[at..range.start]);
            before.push_str(text);
            at = range.end;
        }
        before.push_str(&source[at..attributes.start]);
        if before.rsplit('\n').next().unwrap().trim().is_empty() {
            orphans.push(attributes);
        }
    }
    edits.extend(orphans.into_iter().map(|range| (range, String::new())));
}

/// The backslashes before typed numbers in the lines that `range` touches.
pub(super) fn escapes(projection: &Projection, range: &Range<usize>) -> Vec<Range<usize>> {
    let source = projection.syntax.source();
    (projection.root_at(range.start)..=projection.root_at(range.end))
        .filter_map(|root| projection.syntax.block(root))
        .flat_map(|root| root.descendants())
        .filter(|node| node.kind() == Kind::ClauseEscape)
        .map(|node| node.span())
        .filter(|escape| {
            let start = source[..escape.start].rfind('\n').map_or(0, |at| at + 1);
            let end = source[escape.end..]
                .find('\n')
                .map_or(source.len(), |at| escape.end + at);
            range.start <= end && range.end >= start
        })
        .collect()
}

/// A backslash is only hidden in front of a number. Remove those that these
/// edits leave in front of something else, where the reader would see them.
pub(super) fn drop_escapes(projection: &Projection, edits: &mut Vec<Edit>) {
    let source = projection.syntax.source();
    let mut shown: Vec<Range<usize>> = Vec::new();
    for escape in edits
        .iter()
        .flat_map(|(range, _)| escapes(projection, range))
    {
        if shown.contains(&escape)
            || edits
                .iter()
                .any(|(range, _)| super::overlap(range, &escape))
        {
            continue;
        }
        let edited = |from: usize, to: usize| {
            let mut text = String::new();
            let mut at = from;
            for (range, new) in edits
                .iter()
                .filter(|(range, _)| from <= range.start && range.end <= to)
            {
                text.push_str(&source[at..range.start]);
                text.push_str(new);
                at = range.end;
            }
            text + &source[at..to]
        };
        let first = edits[0].0.start.min(escape.start);
        let last = edits.last().unwrap().0.end.max(escape.end);
        let start = source[..first].rfind('\n').map_or(0, |at| at + 1);
        let end = source[last..]
            .find('\n')
            .map_or(source.len(), |at| last + at);
        let (before, after) = (edited(start, escape.start), edited(escape.end, end));
        let before = before.rsplit('\n').next().unwrap();
        let line = format!("{before}\\{}", after.split('\n').next().unwrap());
        let hidden = folio_format::parse(&line)
            .blocks()
            .flat_map(|block| block.descendants())
            .any(|node| {
                matches!(node.kind(), Kind::ClauseEscape | Kind::Escape)
                    && node.span().start == before.len()
            });
        if !hidden {
            shown.push(escape);
        }
    }
    edits.extend(shown.into_iter().map(|range| (range, String::new())));
    edits.sort_by_key(|(range, _)| (range.start, range.end));
}

/// Whether `offset` is in a table that does not start there.
pub(super) fn in_row(projection: &Projection, offset: usize) -> bool {
    projection.at(offset, false).1.table.is_some() && whole(projection, offset).is_none()
}

/// Remove what a range that starts in a table shows. Returns the start of the
/// text after the table, where several lines can go.
pub(super) fn leave_table(
    projection: &Projection,
    range: &Range<usize>,
    removed: &mut Vec<Range<usize>>,
) -> Option<usize> {
    let (_, table) = projection.at(range.start, false);
    let last = TextLine::at(projection, range.end)?;
    visible(&table, range, removed);
    removed.push(table.source.end..last.body);
    visible(&last.block, range, removed);
    Some(last.body)
}

/// The marker of the line that `range` starts at, when it selects that too.
pub(super) fn selected_marker(
    projection: &Projection,
    range: &Range<usize>,
) -> Option<Range<usize>> {
    let line = TextLine::at(projection, range.start)?;
    (range.start <= line.start && range.end > line.body && line.has_marker())
        .then_some(line.start..line.body)
}

/// The start of the break, code or table that begins at `offset`.
fn whole(projection: &Projection, offset: usize) -> Option<usize> {
    let (id, block) = projection.at(offset, false);
    if block.kind == Kind::CodeFence {
        let root = projection.syntax.block(id.root)?;
        let code = root
            .descendants()
            .find(|node| node.kind() == Kind::CodeFence && node.span().contains(&offset))
            .unwrap_or(root);
        let start = code.span().start;
        return (offset <= start).then_some(start);
    }
    let start = block
        .table
        .as_ref()
        .map_or(block.source.start, |table| table.start);
    (offset <= start && (block.table.is_some() || is_divider(block.kind))).then_some(start)
}

fn between(projection: &Projection, range: &Range<usize>) -> Option<(TextLine, TextLine)> {
    let first = TextLine::at(projection, range.start)?;
    if range.end <= first.end {
        return None;
    }
    Some((first, TextLine::at(projection, range.end)?))
}

/// Whether the line ending of `block` can go with the rest of `range`. Text
/// cannot join a table, code, a picture or a break: their syntax only works on
/// lines of its own.
pub(super) fn can_join_next(
    projection: &Projection,
    block: &Block,
    range: &Range<usize>,
    replaced: bool,
) -> bool {
    let next = projection.at(block.source.end, false).1;
    if next.source.start != block.source.end {
        // A line between them is not shown.
        return false;
    }
    if is_divider(next.kind) {
        return range.end == line_end(projection.syntax.source(), &next.source);
    }
    let empty = |block: &Block| block.kind == Kind::Blank;
    (block.kind == Kind::CodeFence && next.kind == Kind::CodeFence)
        || empty(block) && !replaced
        || empty(&next) && !is_divider(block.kind)
}

pub(super) fn visible(block: &Block, range: &Range<usize>, removed: &mut Vec<Range<usize>>) {
    for inline in block.inline_blocks() {
        for segment in inline.segments_at(inline.prefix_end..inline.text.len()) {
            let span = segment.source.start.max(range.start)..segment.source.end.min(range.end);
            if !span.is_empty() {
                removed.push(if segment.atomic {
                    segment.source.clone()
                } else {
                    span
                });
            }
        }
    }
}
