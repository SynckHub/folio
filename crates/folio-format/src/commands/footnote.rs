//! A footnote stands in its sentence as `[footnote: text]`, with a `\` between
//! spaces where a new paragraph starts. It is edited as lines of its own.

use super::inline::{Visible, at_caret, projected_chars};
use super::{Change, Edit, Selection};
use crate::{Document, Kind, Node, TextRole, inline, parse};
use std::ops::Range;

impl Node<'_> {
    /// The source of a footnote's text, a line for each paragraph.
    pub fn note_lines(self) -> String {
        let span = note_text(self);
        let mut lines = String::new();
        let mut at = span.start;
        for line_break in note_breaks(self) {
            lines.push_str(&self.source[at..line_break.start]);
            lines.push('\n');
            at = line_break.end;
        }
        lines + &self.source[at..span.end]
    }
}

fn note_breaks(note: Node<'_>) -> impl Iterator<Item = Range<usize>> + '_ {
    note.children()
        .filter(|child| child.kind() == Kind::LineBreak)
        .map(Node::span)
}

fn note_text(note: Node<'_>) -> Range<usize> {
    let mut children = note.children();
    children.next().unwrap().span().end..children.last().unwrap().span().start
}

/// The footnote beside the caret, or an empty place for a new one after the
/// selection. `None` where no text can stand.
pub fn footnote_place(doc: &Document, selection: Selection) -> Option<Range<usize>> {
    if !selection.valid(doc.source()) {
        return None;
    }
    let mut range = selection.range();
    let selected = doc.source()[range.clone()].trim_end();
    if !selected.is_empty() {
        range.end = range.start + selected.len();
    }
    let Some(block) = at_caret(doc, range.end) else {
        return Some(range.end..range.end);
    };
    if range.is_empty()
        && let Some(note) = block
            .descendants()
            .filter(|node| node.kind() == Kind::Footnote)
            .map(Node::span)
            .find(|span| span.start <= range.end && range.end <= span.end)
    {
        return Some(note);
    }
    let around: Vec<_> = block
        .descendants()
        .map(Node::span)
        .filter(|span| span.start <= range.end && range.end <= span.end)
        .collect();
    // Not inside a link, code or an attribute group, but beside it.
    let before = |at: usize| {
        let text = &doc.source()[block.span().start..at];
        block.span().start + text.trim_end_matches([' ', '\t']).len()
    };
    let source = doc.source();
    let start = source[..range.end].rfind('\n').map_or(0, |at| at + 1);
    let rest = &source[range.end..];
    let line = rest.split('\n').next().unwrap().trim_end_matches('\r');
    let line = start..=range.end + line.len();
    let ends = around.iter().rev().map(|span| span.end);
    let starts = around.iter().rev().map(|span| before(span.start));
    std::iter::once(range.end)
        .chain(ends)
        .chain(starts)
        .find(|at| line.contains(at) && fits(block, *at))
        .map(|at| at..at)
}

/// Whether a footnote at `at` leaves the rest of the block as it is.
fn fits(block: Node<'_>, at: usize) -> bool {
    let at = at - block.span().start;
    let Some((before, after)) = block.text().split_at_checked(at) else {
        return false;
    };
    let candidate = parse(&format!("{before}[footnote: x]{after}"));
    let rest = |sign: &Visible| sign.role != TextRole::Footnote;
    let text = candidate.blocks().flat_map(projected_chars).filter(rest);
    text.eq(projected_chars(block).filter(rest))
        && candidate.footnotes().any(|note| note.span().start == at)
}

/// Write the lines of a footnote at a place that `footnote_place` or this
/// function gave, and say where it is now. Without text there is no footnote.
pub fn set_footnote(doc: &Document, place: Range<usize>, lines: &str) -> (Edit, Range<usize>) {
    let in_table = doc
        .block_at(place.start)
        .is_some_and(|block| block.kind() == Kind::Table);
    let note = footnote_source(lines, in_table);
    let range = place.start..place.start + note.len();
    ((place, note), range)
}

/// A footnote with these lines as its paragraphs. Nothing without text.
pub fn footnote_source(lines: &str, in_table: bool) -> String {
    if lines.trim().is_empty() {
        return String::new();
    }
    // Other white space beside the text is part of it.
    let blank = [' ', '\t', '\r', '\n'];
    let lines = lines.trim_matches(blank);
    let text = |escape: bool| {
        let mut text = String::new();
        for (index, line) in lines.split('\n').enumerate() {
            let line = escape_breaks(line.trim_matches(blank));
            if index > 0 {
                text.push_str(" \\");
                text.extend((!line.is_empty()).then_some(' '));
            }
            if escape {
                text.push_str(&escape_signs(&line, in_table));
            } else {
                text.push_str(&line);
            }
        }
        text
    };
    let plain = text(false);
    let text = match written(&plain, in_table) {
        Some(_) => plain,
        None => text(true),
    };
    format!("[footnote: {text}]")
}

/// The footnote with this text, if it reads as one, and its paragraphs.
fn written(text: &str, in_table: bool) -> Option<usize> {
    let (before, after) = if in_table { ("| ", " |\n") } else { ("x", "") };
    let scaffold = format!("{before}[footnote: {text}]{after}");
    let parsed = parse(&scaffold);
    let note = parsed.footnotes().next()?;
    (note.span() == (before.len()..scaffold.len() - after.len()))
        .then(|| note_breaks(note).count() + 1)
}

/// A backslash that stands alone in a line, or ends it, is only a sign.
fn escape_breaks(line: &str) -> String {
    let padded = format!(" {line} ");
    let mut output = String::new();
    let mut code_close = 0;
    let mut copied = 1;
    let mut at = 1;
    while at < padded.len() - 1 {
        at = match padded.as_bytes()[at] {
            b'\\' if inline::escaped(padded.as_bytes(), at) => at + 2,
            b'\\' if at + 2 == padded.len() || inline::line_break(padded.as_bytes(), at) => {
                output.push_str(&padded[copied..at]);
                output.push('\\');
                copied = at;
                at + 1
            }
            b'`' => inline::code_end(&padded, at, padded.len(), &mut code_close).unwrap_or(at + 1),
            _ => at + 1,
        };
    }
    output + &padded[copied..padded.len() - 1]
}

/// Escape the brackets of a line that are only text, which could end the note,
/// and the bars, which could end its cell.
fn escape_signs(text: &str, in_table: bool) -> String {
    let scaffold = format!("x{text}");
    let parsed = parse(&scaffold);
    let mut output = String::new();
    let mut at = 1;
    let mut escaped = 0;
    for node in parsed.nodes() {
        let span = node.span();
        if node.kind() == Kind::Escape {
            escaped = span.end;
        }
        if node.kind() != Kind::Text || span.start < escaped {
            continue;
        }
        for (offset, sign) in node.text().char_indices() {
            if matches!(sign, '[' | ']') {
                output.push_str(&scaffold[at..span.start + offset]);
                output.push('\\');
                at = span.start + offset;
            }
        }
    }
    output.push_str(&scaffold[at..]);
    if in_table {
        let mut escaped = false;
        output = output
            .chars()
            .flat_map(|sign| {
                let bare = sign == '|' && !escaped;
                escaped = sign == '\\' && !escaped;
                bare.then_some('\\').into_iter().chain([sign])
            })
            .collect();
    }
    output
}

/// Run a command on the text of the footnote that holds every selection, as
/// if its paragraphs were lines of their own.
pub(super) fn in_note<T>(
    doc: &Document,
    selections: &[Selection],
    command: impl FnOnce(&Document, &[Selection]) -> T,
) -> Option<(Range<usize>, T)> {
    let first = selections.first()?;
    let (note, text) = at_caret(doc, first.head)?
        .descendants()
        .filter(|node| node.kind() == Kind::Footnote)
        .map(|note| (note, note_text(note)))
        .find(|(_, text)| text.start <= first.head && first.head <= text.end)?;
    let within = |at: usize| text.start <= at && at <= text.end;
    let inside = selections
        .iter()
        .all(|selection| within(selection.anchor) && within(selection.head));
    inside.then(|| {
        let mut lines = doc.source()[text.clone()].to_owned();
        for line_break in note_breaks(note) {
            // As wide as the break, so every place stays the same.
            let line = format!("{:>1$}", '\n', line_break.len());
            lines.replace_range(
                line_break.start - text.start..line_break.end - text.start,
                &line,
            );
        }
        let note = parse(&lines);
        let selections: Vec<_> = selections
            .iter()
            .map(|selection| Selection {
                anchor: selection.anchor - text.start,
                head: selection.head - text.start,
            })
            .collect();
        (text, command(&note, &selections))
    })
}

pub(super) fn change_in_note(
    doc: &Document,
    selections: &[Selection],
    command: impl FnOnce(&Document, &[Selection]) -> Change,
) -> Option<Change> {
    let (text, mut change) = in_note(doc, selections, command)?;
    let note = &doc.source()[text.clone()];
    let in_table = at_caret(doc, text.start)?.kind() == Kind::Table;
    if written(&change.apply(note), in_table) != written(note, in_table) {
        return Some(Change::new(Vec::new(), selections));
    }
    for (span, _) in &mut change.edits {
        *span = span.start + text.start..span.end + text.start;
    }
    for selection in &mut change.selections {
        selection.anchor += text.start;
        selection.head += text.start;
    }
    Some(change)
}
