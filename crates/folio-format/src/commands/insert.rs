use super::block::{indentation, is_block};
use super::footnote::change_in_note;
use super::inline::{Visible, visible_text};
use super::{Change, InlineStyle, Selection, relocate};
use crate::{Document, Kind, Node, RunKind, RunningPages, TextRole, parse};
use std::ops::Range;

/// The link at a place, whose address is written beside its text.
pub fn link_at(doc: &Document, at: usize) -> Option<Node<'_>> {
    let mut nodes = doc.nodes();
    nodes.find(|node| {
        let span = node.span();
        node.kind() == Kind::Link && span.start <= at && at <= span.end
    })
}

/// Gives the link at a place another address, or leaves only its text. Its title goes with it.
pub fn set_link(doc: &Document, selection: Selection, target: Option<&str>) -> Change {
    let command = |note: &Document, selections: &[Selection]| set_link(note, selections[0], target);
    if let Some(change) = change_in_note(doc, &[selection], command) {
        return change;
    }
    let unchanged = || Change::new(Vec::new(), &[selection]);
    let Some(link) = link_at(doc, selection.head) else {
        return unchanged();
    };
    let (Some(text), Some(old)) = (link.child(Kind::LinkText), link.child(Kind::Target)) else {
        return unchanged();
    };
    let (span, text) = (link.span(), text.span());
    let edits = match target {
        Some(target) if target.is_empty() || target.contains([' ', '\t', '\r', '\n']) => {
            return unchanged();
        }
        Some(target) => vec![(old.span(), escape(target, ['(', ')', '"', '\\']))],
        None => vec![
            (span.start..text.start, String::new()),
            (text.end..span.end, String::new()),
        ],
    };
    let change = Change::new(edits, &[selection]);
    let after = parse(&change.apply(doc.source()));
    let shown = |doc: &Document| -> String { visible_text(doc).map(|shown| shown.ch).collect() };
    match shown(&after) == shown(doc) {
        true => change,
        false => unchanged(),
    }
}

/// Wrap single-line text in a link, or insert a link labelled with its target.
pub fn insert_link(doc: &Document, selection: Selection, target: &str) -> Change {
    let command =
        |note: &Document, selections: &[Selection]| insert_link(note, selections[0], target);
    if let Some(change) = change_in_note(doc, &[selection], command) {
        return change;
    }
    let source = doc.source();
    let unchanged = || Change::new(Vec::new(), &[selection]);
    if !selection.valid(source) || target.is_empty() || target.contains([' ', '\t', '\r', '\n']) {
        return unchanged();
    }
    let destination = escape(target, ['(', ')', '"', '\\']);
    let selected = selection.range();
    let block = doc.blocks().find(|block| {
        let span = block.span();
        span.start <= selected.start && selected.end <= span.end
    });
    let text = &source[selected.clone()];
    if text.contains(['\n', '\r']) {
        return unchanged();
    }

    // Only the label is editable in a link. If the selection includes hidden
    // markup at its edges, try the visible bounds and then the original bounds.
    let mut bounds = vec![selected.clone()];
    if !selected.is_empty()
        && let Some(block) = block
    {
        let mut runs = block.visible_runs().into_iter().filter(|run| {
            matches!(run.kind, RunKind::Visible(_)) && super::overlaps(&run.source, &selected)
        });
        if let Some(first) = runs.next() {
            let last = runs.next_back().unwrap_or_else(|| first.clone());
            let mut range =
                selected.start.max(first.source.start)..selected.end.min(last.source.end);
            for node in block.descendants().filter(|node| {
                InlineStyle::from_kind(node.kind()).is_some() || node.kind() == Kind::Escape
            }) {
                let Some(first) = node.children().next() else {
                    continue;
                };
                let last = node.children().last().unwrap();
                if first.span().end == range.start && last.span().start == range.end {
                    range = node.span();
                } else if node.kind() == Kind::Escape && node.span().end == range.start + 1 {
                    range.start = node.span().start;
                }
            }
            if range != selected {
                bounds.push(range);
            }
            // All that a piece at the edge of the selection shows is selected.
            for [open, close] in block.descendants().filter_map(piece_marks) {
                for range in &mut bounds {
                    if range.start <= open.start && range.end == close.start {
                        range.end = close.end;
                    } else if range.start == open.end && close.end <= range.end {
                        range.start = open.start;
                    }
                }
            }
        }
    }

    // A link has no pieces of text in it, and looks like a link.
    let marks: Vec<_> = doc.nodes().filter_map(piece_marks).collect();
    let before: Vec<_> = visible_text(doc).map(Visible::unlinked).collect();
    for range in bounds {
        let text = if range.is_empty() {
            target.to_owned()
        } else {
            let mut text = String::new();
            let mut at = range.start;
            for mark in marks.iter().flatten() {
                if range.start <= mark.start && mark.end <= range.end {
                    text.push_str(&source[at..mark.start]);
                    at = mark.end;
                }
            }
            text + &source[at..range.end]
        };
        let (prefix, suffix) = block
            .map(|block| split_delimiters(block, &range))
            .unwrap_or_default();
        let label_prefix = suffix.1;
        let label_suffix = prefix.0;
        let prefix = prefix.1;
        let suffix = suffix.0;
        let escaped = if range.is_empty() {
            escape(&text, ['[', ']', '*', '_', '~', '=', '`', '\\', '{'])
        } else {
            escape_brackets(&text)
        };
        for label in [text, escaped] {
            let replacement =
                format!("{prefix}[{label_prefix}{label}{label_suffix}]({destination}){suffix}");
            let mut candidate = source.to_owned();
            candidate.replace_range(range.clone(), &replacement);
            let parsed = parse(&candidate);
            let start = range.start + prefix.len();
            let Some(label_node) = parsed.nodes().find_map(|node| {
                (matches!(node.kind(), Kind::Link | Kind::CrossReference)
                    && node.span().start == start)
                    .then(|| node.child(Kind::LinkText))
                    .flatten()
            }) else {
                continue;
            };
            let actual = visible_text(&parsed).map(Visible::unlinked);
            let valid = if range.is_empty() {
                let label_len = label_node
                    .visible_runs()
                    .into_iter()
                    .filter(|run| matches!(run.kind, RunKind::Visible(_)))
                    .map(|run| candidate[run.source].chars().count())
                    .sum::<usize>();
                let mut visible_offset = 0;
                for run in doc.blocks().flat_map(Node::visible_runs) {
                    if matches!(run.kind, RunKind::Visible(_)) && run.source.start < range.start {
                        visible_offset += source[run.source.start..run.source.end.min(range.start)]
                            .chars()
                            .count();
                    }
                }
                let actual = actual.collect::<Vec<_>>();
                let inserted = actual.get(visible_offset..visible_offset + label_len);
                inserted.is_some_and(|inserted| inserted.iter().map(|ch| ch.ch).eq(target.chars()))
                    && actual
                        .iter()
                        .take(visible_offset)
                        .chain(actual.iter().skip(visible_offset + label_len))
                        .copied()
                        .eq(before.iter().copied())
            } else {
                actual.eq(before.iter().copied())
            };
            if valid {
                let mut change = Change::new(vec![(range, replacement)], &[selection]);
                let span = label_node.span();
                let start = span.start + label_prefix.len();
                let end = span.end - label_suffix.len();
                change.selections[0] = if selection.anchor == selection.head {
                    selection.with_range(end..end)
                } else {
                    selection.with_range(start..end)
                };
                return change;
            }
        }
    }
    unchanged()
}

/// Refer to the heading, clause or paragraph that starts at `target`.
/// The block keeps its label, or gets one made from its title that neither
/// the document nor `taken` uses. A numbered block is referred to by its
/// number, `[](#label)`; another block by its title, `[Title](#label)`. The
/// reference goes at the selection's end.
pub fn insert_cross_reference(
    doc: &Document,
    selection: Selection,
    target: usize,
    taken: impl Fn(&str) -> bool,
) -> Change {
    cross_reference_changes(doc, selection, None, target, taken).0
}

/// Like `insert_cross_reference`, with the label edit in a different member.
pub fn insert_member_cross_reference(
    doc: &Document,
    selection: Selection,
    target_doc: &Document,
    target: usize,
    taken: impl Fn(&str) -> bool,
) -> (Change, Change) {
    cross_reference_changes(doc, selection, Some(target_doc), target, taken)
}

fn cross_reference_changes(
    doc: &Document,
    selection: Selection,
    other: Option<&Document>,
    target: usize,
    taken: impl Fn(&str) -> bool,
) -> (Change, Change) {
    let source = doc.source();
    let destination = other.unwrap_or(doc);
    let unchanged = || {
        (
            Change::new(Vec::new(), &[selection]),
            Change::new(Vec::new(), &[]),
        )
    };
    let Some(node) = selection
        .valid(source)
        .then(|| destination.block_at(target))
        .flatten()
        .and_then(|block| {
            std::iter::once(block)
                .chain(block.descendants())
                .find(|node| node.span().start == target)
        })
        .filter(|node| {
            matches!(
                node.kind(),
                Kind::Heading(_) | Kind::Clause | Kind::Bullet | Kind::Paragraph
            )
        })
    else {
        return unchanged();
    };
    let title = lead_text(node);
    let at = selection.range().end;
    let label = node.label().map_or_else(
        || {
            let base = slug(&title);
            let used = |label: &str| {
                taken(label)
                    || doc.labels().any(|(used, _)| used == label)
                    || other.is_some_and(|doc| doc.labels().any(|(used, _)| used == label))
            };
            (1..)
                .map(|n| {
                    if n == 1 {
                        base.clone()
                    } else {
                        format!("{base}-{n}")
                    }
                })
                .find(|label| !used(label))
                .unwrap()
        },
        str::to_owned,
    );
    let text = if node.number().is_some() {
        String::new()
    } else {
        escape(&title, ['[', ']', '*', '_', '~', '=', '`', '\\', '{'])
    };
    let reference_text = format!("[{text}](#{label})");
    let len = reference_text.len();
    let mut edits = vec![(at..at, reference_text)];
    let mut target_edits = Vec::new();
    if node.label().is_none() {
        let edit = if let Some(attributes) = node.child(Kind::Attributes) {
            let end = attributes.span().end - 1;
            (end..end, format!(" #{label}"))
        } else {
            let line = &destination.source()[target..];
            let end = target + line.find(['\r', '\n']).unwrap_or(line.len());
            (end..end, format!(" {{#{label}}}"))
        };
        if other.is_some() {
            target_edits.push(edit);
        } else {
            edits.push(edit);
        }
    }
    let mut change = Change::new(edits, &[selection.with_range(at..at)]);
    let updated = edited_document(doc, &change);
    let reference = relocate(&change.edits, at, false);
    if !updated
        .cross_references()
        .any(|found| found.node.span().start == reference && found.target == label)
    {
        return unchanged();
    }
    let target_change = Change::new(target_edits, &[]);
    let resolves = |doc: &Document, offset| {
        doc.labels()
            .find(|(found, _)| *found == label)
            .is_some_and(|(_, node)| node.span().start == offset)
    };
    let valid = if let Some(other) = other {
        if target_change.edits.is_empty() {
            resolves(other, target)
        } else {
            resolves(&edited_document(other, &target_change), target)
        }
    } else {
        resolves(&updated, relocate(&change.edits, target, false))
    };
    if !valid {
        return unchanged();
    }
    change.selections[0] = Selection {
        anchor: reference + len,
        head: reference + len,
    };
    (change, target_change)
}

fn edited_document(doc: &Document, change: &Change) -> Document {
    let mut candidate = doc.source().to_owned();
    for (range, text) in change.edits.iter().rev() {
        candidate.replace_range(range.clone(), text);
    }
    parse(&candidate)
}

/// The visible text on a block's first line, with its spacing collapsed.
fn lead_text(node: Node<'_>) -> String {
    let source = node.source;
    let start = node.span().start;
    let end = start + source[start..].find('\n').unwrap_or(source.len() - start);
    // A typed number is visible, but it is not part of the title.
    let start = node
        .children()
        .find(|child| child.kind() == Kind::LiteralNumber)
        .map_or(start, |number| number.span().end);
    let mut text = String::new();
    for run in node.visible_runs() {
        if run.source.start >= end {
            break;
        }
        if let RunKind::Visible(style) = run.kind
            && style.role != TextRole::Footnote
            && run.source.end > start
        {
            text.push_str(&source[run.source.start.max(start)..run.source.end.min(end)]);
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A label from a title: its first four words of ASCII letters and digits,
/// lowercased and joined by `-`.
fn slug(title: &str) -> String {
    let words: Vec<_> = title
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(4)
        .map(str::to_ascii_lowercase)
        .collect();
    if words.is_empty() {
        "ref".to_owned()
    } else {
        words.join("-")
    }
}

/// The source of plain text within a line.
pub fn literal(text: &str) -> String {
    escape(
        text,
        ['\\', '*', '_', '`', '[', ']', '{', '}', '~', '=', '<', '^'],
    )
}

pub(super) fn escape<const N: usize>(text: &str, chars: [char; N]) -> String {
    let mut result = String::new();
    for ch in text.chars() {
        if chars.contains(&ch) {
            result.push('\\');
        }
        result.push(ch);
    }
    result
}

fn escape_brackets(text: &str) -> String {
    let mut result = String::new();
    let mut escaped = false;
    for ch in text.chars() {
        if !escaped && matches!(ch, '[' | ']') {
            result.push('\\');
        }
        result.push(ch);
        escaped = ch == '\\' && !escaped;
    }
    result
}

/// The two ends of a piece of text with a look.
fn piece_marks(node: Node<'_>) -> Option<[Range<usize>; 2]> {
    (node.kind() == Kind::Styled).then_some(())?;
    let start = node.span().start;
    Some([start..start + 1, node.child(Kind::Attributes)?.span()])
}

// For a style crossed by an edge, close it on the left of the edge and
// reopen it on the right. Styles that contain the entire selection can
// stay around the link.
fn split_delimiters(block: Node<'_>, range: &Range<usize>) -> ((String, String), (String, String)) {
    let mut close_end = String::new();
    let mut close_start = String::new();
    let mut open_end = String::new();
    let mut open_start = String::new();
    for node in block.descendants() {
        let span = node.span();
        if let Some(style) = InlineStyle::from_kind(node.kind()) {
            if span.start < range.start && range.start < span.end && span.end <= range.end {
                open_start.push_str(style.sign());
                close_start.insert_str(0, style.sign());
            } else if range.start <= span.start && span.start < range.end && range.end < span.end {
                open_end.push_str(style.sign());
                close_end.insert_str(0, style.sign());
            }
        } else if let Some([open, close]) = piece_marks(node) {
            if span.start < range.start && range.start < span.end && span.end <= range.end {
                close_start.insert_str(0, &node.source[close]);
            } else if range.start <= span.start && span.start < range.end && range.end < span.end {
                open_end.push_str(&node.source[open]);
            }
        }
    }
    ((close_end, close_start), (open_end, open_start))
}

/// What each record of a table is called: a `seller` in `Sellers`.
fn record_name(from: &str) -> String {
    let table = from.rsplit('!').next().unwrap_or(from);
    let letters = table.chars().map(|c| match c.is_alphanumeric() {
        true => c.to_lowercase().next().unwrap_or(c),
        false => '_',
    });
    let name: String = letters.collect();
    let name = name.trim_matches('_');
    let one = match name.strip_suffix("ies") {
        Some(start) if start.len() > 1 => format!("{start}y"),
        _ if name.ends_with("ss") => name.to_owned(),
        _ => name.strip_suffix('s').unwrap_or(name).to_owned(),
    };
    match crate::field_name(&one) {
        true => one,
        false => "row".to_owned(),
    }
}

/// Repeats the lines of the selection for each record of a table, with what they hold. Nothing
/// where those lines cannot repeat.
pub fn insert_repeat(doc: &Document, selection: Selection, from: &str) -> Change {
    if !crate::table::is_source(from) {
        return Change::new(Vec::new(), &[selection]);
    }
    let head = format!("::: for each {} in {from}", record_name(from));
    fence(doc, selection, &head, |doc| doc.repeats().len())
}

/// Puts the lines of the selection in a box, with what they hold. Lines that are in one leave it.
pub fn toggle_box(doc: &Document, selection: Selection) -> Change {
    let start = selection.range().start;
    let boxes = doc.boxes();
    let around = boxes.iter().find(|one| {
        let span = one.span();
        span.contains(&start) || start == span.end && start == doc.source().len()
    });
    let Some(around) = around else {
        return fence(doc, selection, "::: box", |doc| doc.boxes().len());
    };
    let ends = [around.start.span(), around.end.span()];
    let edits = ends.map(|line| (line, String::new()));
    Change::new(edits.into(), &[selection])
}

/// Puts `head` above the lines of the selection and `:::` below them. Nothing if that does not
/// make one more of what `count` counts.
fn fence(
    doc: &Document,
    selection: Selection,
    head: &str,
    count: impl Fn(&Document) -> usize,
) -> Change {
    let source = doc.source();
    let range = selection.range();
    let bom = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let line_start = |at: usize| source[..at].rfind('\n').map_or(bom, |end| end + 1);
    let line_end = |at: usize| {
        source[at..]
            .find('\n')
            .map_or(source.len(), |end| at + end + 1)
    };
    let indent = |at: usize| {
        let line = &source[at..line_end(at)];
        line.len() - line.trim_start_matches([' ', '\t']).len()
    };
    let start = line_start(range.start.max(bom));
    // One that ends at the start of a line does not hold that line.
    let last = match range.end > range.start && line_start(range.end) == range.end {
        true => range.end - 1,
        false => range.end,
    };
    let mut end = line_end(last);
    while end < source.len()
        && !source[end..line_end(end)].trim().is_empty()
        && indent(end) > indent(start)
    {
        end = line_end(end);
    }
    let before = &source[start..start + indent(start)];
    let ending = ending_at(source, start);
    let head = format!("{before}{head}{ending}");
    let missing = if source[start..end].ends_with('\n') {
        ""
    } else {
        ending
    };
    let edits = vec![
        (start..start, head.clone()),
        (end..end, format!("{missing}{before}:::{ending}")),
    ];
    let mut text = source.to_owned();
    for (range, new) in edits.iter().rev() {
        text.replace_range(range.clone(), new);
    }
    if count(&crate::parse(&text)) != count(doc) + 1 {
        return Change::new(Vec::new(), &[selection]);
    }
    let mut change = Change::new(edits, &[]);
    let moved = |at: usize| at + head.len();
    change.selections = vec![selection.with_range(moved(range.start)..moved(range.end))];
    change
}

/// Insert a page break at the selection head, splitting a prose span if needed.
pub fn insert_page_break(doc: &Document, selection: Selection) -> Change {
    insert_directive(doc, selection, &[PAGE_BREAK])
}

/// Insert a horizontal line at the selection head, splitting a prose span if
/// needed.
pub fn insert_horizontal_line(doc: &Document, selection: Selection) -> Change {
    insert_directive(doc, selection, &[("[line]", Kind::HorizontalLine)])
}

/// Insert a table of contents at the selection head, splitting a prose span if
/// needed. The text after it starts on a new page. A document has one table of
/// contents, so this does nothing when there already is one.
pub fn insert_contents(doc: &Document, selection: Selection) -> Change {
    if doc.blocks().any(|block| block.kind() == Kind::Contents) {
        return Change::new(Vec::new(), &[selection]);
    }
    const CONTENTS: (&str, Kind) = ("[contents]", Kind::Contents);
    let after = doc.source().get(selection.head..).unwrap_or_default();
    let next = selection.head + after.len() - after.trim_start().len();
    let breaks = doc
        .blocks()
        .any(|block| block.kind() == Kind::PageBreak && block.span().start == next);
    if breaks {
        insert_directive(doc, selection, &[CONTENTS])
    } else {
        insert_directive(doc, selection, &[CONTENTS, PAGE_BREAK])
    }
}

/// Go to the header or footer for some pages. If there is none, one starts the document,
/// after those that are there, and holds `line`.
pub fn design_running(
    doc: &Document,
    is_header: bool,
    pages: RunningPages,
    line: &str,
    selection: Selection,
) -> Change {
    let source = doc.source();
    let kind = if is_header {
        Kind::Header
    } else {
        Kind::Footer
    };
    let is_it = |node: &Node<'_>| node.kind() == kind && node.running_pages() == pages;
    if let Some(node) = doc.blocks().find(is_it) {
        let first = node.children().find(|child| is_block(child.kind()));
        let node = first.unwrap_or(node);
        let end = match node.child(Kind::Attributes) {
            Some(group) => group.span().start,
            None => node.span().end,
        };
        let end = source[..end].trim_end_matches(['\r', '\n']).len();
        return Change::new(Vec::new(), &[selection.with_range(end..end)]);
    }
    let mut blocks = doc.blocks().skip_while(|node| node.kind() == Kind::Bom);
    let at = blocks
        .find(|node| !matches!(node.kind(), Kind::Header | Kind::Footer))
        .map_or(source.len(), |node| node.span().start);
    let ending = ending_at(source, at);
    let left = match source[..at].trim_start_matches('\u{feff}') {
        "" => "",
        before if before.ends_with('\n') => "",
        _ => ending,
    };
    let head = format!("{left}{}{ending}  ", pages.head(is_header));
    let words = line.rfind(" {").filter(|_| line.ends_with('}'));
    let caret = at + head.len() + words.unwrap_or(line.len());
    let edits = vec![(at..at, format!("{head}{line}{ending}"))];
    let mut change = Change::new(edits, &[selection]);
    change.selections = vec![selection.with_range(caret..caret)];
    change
}

/// Insert a table, written as `table`, at the selection head. Within another
/// one, or right beside it, it would be part of that, and nothing is inserted.
pub fn insert_table(doc: &Document, selection: Selection, table: &str) -> Change {
    const EMPTY: &str = "| |";
    let mut change = insert_directive(doc, selection, &[(EMPTY, Kind::Table)]);
    for (span, text) in &mut change.edits {
        if let Some(at) = text.find(EMPTY) {
            let indent = text[..at].rsplit('\n').next().unwrap_or_default();
            let table = table.replace(
                '\n',
                &format!("{}{indent}", ending_at(doc.source(), span.start)),
            );
            text.replace_range(at..at + EMPTY.len(), &table);
            for selection in &mut change.selections {
                selection.anchor += table.len() - EMPTY.len();
                selection.head += table.len() - EMPTY.len();
            }
            break;
        }
    }
    change
}

/// New line endings take the ending of the line being split, or else of the
/// line before it.
pub(super) fn ending_at(source: &str, at: usize) -> &'static str {
    let (before, after) = source.split_at(at);
    match after.find('\n').map(|end| &after[..end]) {
        Some(line) if line.ends_with('\r') => "\r\n",
        Some(_) => "\n",
        None if before.ends_with("\r\n") => "\r\n",
        None => "\n",
    }
}

const PAGE_BREAK: (&str, Kind) = ("[page break]", Kind::PageBreak);

/// A directive is a line of its own: split the line at the head, and
/// add no blank lines, which the reader would see.
fn insert_directive(doc: &Document, selection: Selection, directives: &[(&str, Kind)]) -> Change {
    let source = doc.source();
    if !selection.valid(source) {
        return Change::new(Vec::new(), &[selection]);
    }
    let bom = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let mut at = selection.head.max(bom);
    // At the start of what a line says it goes before the line, which keeps its kind.
    let line = source[..at].rfind('\n').map_or(bom, |end| end + 1);
    if doc
        .blocks()
        .find(|block| block.span().contains(&at))
        .is_some_and(|block| {
            let mut runs = block.visible_runs().into_iter();
            !runs.any(|run| {
                matches!(run.kind, RunKind::Visible(_))
                    && run.source.start < at
                    && run.source.end > line
            })
        })
    {
        at = line;
    }
    // In a header, a footer or a text box it is one of the lines that this holds.
    let holds = |block: &Node<'_>| {
        block.is_apart() && block.span().contains(&line) && block.span().start < line
    };
    let held = doc.blocks().find(holds);
    let is_of_pages = |kind| matches!(kind, Kind::PageBreak | Kind::Contents);
    if held.is_some() && directives.iter().any(|(_, kind)| is_of_pages(*kind)) {
        return Change::new(Vec::new(), &[selection]);
    }
    let indent = held.map_or("", |_| indentation(&source[line..]));
    let mut close = String::new();
    let mut open = String::new();
    if let Some(block) = doc.blocks().find(|block| block.span().contains(&at)) {
        for node in block.descendants().filter(|node| {
            let span = node.span();
            span.start < at && at < span.end
        }) {
            if matches!(
                node.kind(),
                Kind::Link
                    | Kind::CrossReference
                    | Kind::Autolink
                    | Kind::Footnote
                    | Kind::Picture
                    | Kind::Field
                    | Kind::Formula
                    | Kind::RecordValue
                    | Kind::Escape
                    | Kind::Attributes
            ) {
                return Change::new(Vec::new(), &[selection]);
            }
            if let Some(style) = InlineStyle::from_kind(node.kind()) {
                close.insert_str(0, style.sign());
                open.push_str(style.sign());
            } else if let Some([first, last]) = piece_marks(node) {
                close.insert_str(0, &source[last]);
                open.push_str(&source[first]);
            }
        }
    }

    let before = &source[bom..at];
    let after = &source[at..];
    let ending = ending_at(source, at);
    let left = match before.is_empty() || before.ends_with('\n') {
        true => indent.to_owned(),
        false => format!("{ending}{indent}"),
    };
    // The caret goes to the line after the directive, which typing would break.
    let next = if after.starts_with("\r\n") {
        2
    } else {
        usize::from(after.starts_with('\n'))
    };
    let right = match (next > 0, at == line) {
        (true, _) => String::new(),
        (false, true) => ending.into(),
        (false, false) => format!("{ending}{indent}"),
    };
    let directive = directives
        .iter()
        .map(|(text, _)| *text)
        .collect::<Vec<_>>()
        .join(&format!("{ending}{indent}"));
    let open_at = at + (after.len() - after.trim_start_matches([' ', '\t']).len());
    let close_at = bom + before.trim_end_matches([' ', '\t']).len();
    let start = at + close.len() + left.len();
    let mut edits: Vec<super::Edit> = Vec::new();
    for (offset, text) in [
        (close_at, close),
        (at, format!("{left}{directive}{right}")),
        (open_at, open),
    ] {
        if text.is_empty() {
            continue;
        }
        if let Some((span, previous)) = edits.last_mut()
            && span == &(offset..offset)
        {
            previous.push_str(&text);
        } else {
            edits.push((offset..offset, text));
        }
    }

    let mut candidate = source.to_owned();
    for (span, text) in edits.iter().rev() {
        candidate.insert_str(span.start, text);
    }
    let parsed = parse(&candidate);
    let mut line = start;
    let placed = directives.iter().all(|(text, kind)| {
        let start = line;
        line += text.len() + ending.len() + indent.len();
        let is_there = |node: &Node<'_>| {
            node.kind() == *kind && [start, start - indent.len()].contains(&node.span().start)
        };
        match held {
            Some(_) => parsed.nodes().any(|node| is_there(&node)),
            None => parsed.blocks().any(|node| is_there(&node)),
        }
    });
    if !placed
        || !visible_text(&parsed)
            .filter(|ch| !ch.ch.is_whitespace())
            .eq(visible_text(doc).filter(|ch| !ch.ch.is_whitespace()))
    {
        return Change::new(Vec::new(), &[selection]);
    }

    let mut change = Change::new(edits, &[selection]);
    let offset = relocate(&change.edits, at, true) + next;
    change.selections[0] = selection.with_range(offset..offset);
    change
}
