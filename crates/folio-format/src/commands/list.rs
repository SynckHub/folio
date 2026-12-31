//! Bullet List and Numbered List turn a list on, and off when pressed again.

use std::ops::Range;

use crate::{Document, Kind, Node, parse};

use super::{
    BlockStyle, Change, Edit, Selection,
    block::{
        Line, indentation, is_blank, is_block, lead_end, selected_lines, set_block, shift_lines,
    },
};

fn selected_text<'a>(doc: &'a Document, selections: &[Selection]) -> Vec<Line<'a>> {
    selected_lines(doc, selections)
        .filter(|line| is_block(line.node.kind()))
        .collect()
}

/// The list every selected line is an item of: `Bullet`, or `Clause` for a
/// numbered one.
pub fn list_state(doc: &Document, selections: &[Selection]) -> Option<BlockStyle> {
    common_style(&selected_text(doc, selections))
}

fn common_style(lines: &[Line<'_>]) -> Option<BlockStyle> {
    let list = |line: &Line<'_>| match line.node.kind() {
        Kind::Bullet => Some(BlockStyle::Bullet),
        Kind::Clause => Some(BlockStyle::Clause),
        _ => None,
    };
    let first = list(lines.first()?)?;
    lines
        .iter()
        .all(|line| list(line) == Some(first))
        .then_some(first)
}

/// Make the selected lines a list of `kind`, `Bullet` or `Clause`. When they
/// all are one already, take their markers away and keep their text.
pub fn toggle_list(doc: &Document, selections: &[Selection], kind: BlockStyle) -> Change {
    let lines = selected_text(doc, selections);
    let off = common_style(&lines) == Some(kind);
    if !off && lines.iter().all(|line| !line.owned) {
        return set_block(doc, selections, kind);
    }
    let source = doc.source();
    let mut markers = Vec::new();
    // What an item owns moves with the width of its marker.
    let mut moved: Vec<(Range<usize>, isize)> = Vec::new();
    for Line { node, .. } in &lines {
        let change = if off {
            without_marker(source, *node)
        } else {
            with_marker(*node, kind)
        };
        if let Some((range, marker)) = change {
            let owned = lead_end(*node)..node.span().end;
            if !owned.is_empty() {
                let shown = if off { 0 } else { marker.len() };
                moved.push((owned, shown as isize - range.len() as isize));
            }
            markers.push((range, marker));
        }
    }
    let mut edits: Vec<Edit> = Vec::new();
    let mut moved = moved.into_iter().peekable();
    let mut around: Vec<(Range<usize>, isize)> = Vec::new();
    let mut at = 0;
    loop {
        around.retain(|(owned, _)| at < owned.end);
        match moved.peek() {
            Some((owned, _)) if around.is_empty() => at = owned.start,
            None if around.is_empty() => break,
            _ => {}
        }
        around.extend(std::iter::from_fn(|| {
            moved.next_if(|(owned, _)| owned.start <= at)
        }));
        let next = at + source[at..].find('\n').map_or(source.len() - at, |i| i + 1);
        let amount = around.iter().map(|(_, amount)| amount).sum();
        if amount != 0 && !is_blank(&source[at..next]) {
            shift_lines(source, at..next, amount, &mut edits);
        }
        at = next;
    }
    // New indentation goes before a new marker at the same place.
    let mut new = Vec::new();
    for (range, marker) in markers {
        match edits.binary_search_by_key(&range.start, |(space, _)| space.start) {
            Ok(index) if edits[index].0 == range => edits[index].1.push_str(&marker),
            _ => new.push((range, marker)),
        }
    }
    edits.append(&mut new);
    Change::new(edits, selections)
}

fn marker_start(node: Node<'_>) -> usize {
    node.span().start + indentation(node.text()).len()
}

/// Take away a bullet and keep a number behind it, or take away a number.
fn without_marker(source: &str, node: Node<'_>) -> Option<Edit> {
    let start = marker_start(node);
    let number = node.number().and(
        node.child(Kind::LiteralNumber)
            .or_else(|| node.child(Kind::AutomaticNumber)),
    );
    if node.kind() == Kind::Bullet && number.is_some() {
        return Some((start..start + 2, String::new()));
    }
    let body = number.map_or(start + 2, |number| number.span().end + 1);
    let text = &source[body..lead_end(node)];
    // Text that would now start something else, such as a heading, stays text.
    let plain = |text: &str| {
        parse(text)
            .block(0)
            .is_none_or(|first| matches!(first.kind(), Kind::Paragraph | Kind::Blank))
    };
    let prefix = if node
        .child(Kind::Attributes)
        .is_some_and(|attrs| attrs.span().start == body)
    {
        " "
    } else if plain(text) {
        ""
    } else if plain(&format!("\\{text}")) {
        "\\"
    } else {
        return None;
    };
    Some((start..body, prefix.into()))
}

/// Give a line inside a list the marker of `kind`.
fn with_marker(node: Node<'_>, kind: BlockStyle) -> Option<Edit> {
    let start = marker_start(node);
    let number = node.child(Kind::AutomaticNumber);
    let attributes = node.child(Kind::Attributes).is_some();
    Some(match (node.kind(), kind) {
        (Kind::Paragraph, BlockStyle::Clause) => (start..start, "#. ".into()),
        (Kind::Paragraph, BlockStyle::Bullet) if !attributes => (start..start, "- ".into()),
        (Kind::Bullet, BlockStyle::Clause) if node.number().is_some() => {
            (start..start + 2, String::new())
        }
        (Kind::Bullet, BlockStyle::Clause) => (start..start + 2, "#. ".into()),
        // Only a numbered bullet can hold attributes, and a typed number is text.
        (Kind::Clause, BlockStyle::Bullet) => match number.filter(|_| !attributes) {
            Some(number) => (start..number.span().end + 1, "- ".into()),
            None => (start..start, "- ".into()),
        },
        _ => return None,
    })
}
