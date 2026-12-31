//! A checkbox is the character ☐, or ☑ when it is ticked. ☒ from Word is ticked.
use super::block::{lead_end, selected_lines};
use super::{Change, Selection};
use crate::{Document, Node, RunKind};

/// What is written for a new checkbox.
pub const CHECKBOX: &str = "☐ ";

/// The other state of a checkbox.
pub fn ticked(checkbox: char) -> Option<char> {
    match checkbox {
        '☐' => Some('☑'),
        '☑' | '☒' => Some('☐'),
        _ => None,
    }
}

/// Put a checkbox before what is selected: at each caret, before text selected
/// within a line, and at the start of every line when there are several.
pub fn insert_checkboxes(doc: &Document, selections: &[Selection]) -> Change {
    let source = doc.source();
    let mut places = Vec::new();
    for selection in selections.iter().filter(|one| one.valid(source)) {
        let range = selection.range();
        let selection = [*selection];
        let starts = selected_lines(doc, &selection).filter_map(|line| text_start(line.node));
        if source[range.clone()].contains('\n') {
            places.extend(starts);
        } else {
            places.push(starts.fold(range.start, |at, start| {
                // Not before the marker of the line.
                let line = source[..start].rfind('\n').map_or(0, |at| at + 1);
                if (line..start).contains(&at) {
                    start
                } else {
                    at
                }
            }));
        }
    }
    places.sort_unstable();
    places.dedup();
    let edits = places.into_iter().map(|at| (at..at, CHECKBOX.to_owned()));
    Change::new(edits.collect(), selections)
}

/// Where the text of a line starts, after its marker and with its styles.
fn text_start(node: Node<'_>) -> Option<usize> {
    let end = lead_end(node);
    let mut runs = node.visible_runs().into_iter();
    let first = runs
        .find(|run| matches!(run.kind, RunKind::Visible(_)))
        .filter(|run| run.source.start < end)?;
    let at = first.source.start;
    let inline = node.children().find(|child| child.span().contains(&at));
    Some(inline.map_or(at, |child| child.span().start))
}
