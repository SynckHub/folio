//! Source transforms for the formatting ribbon and other Folio clients.
//!
//! All positions are UTF-8 byte offsets into the document source. Apply the
//! edits from right to left, in one editor transaction. The caller retains
//! the original selections for undo and uses `Change::selections` for redo.
//!
//! The Folio v0 grammar limits which formatting changes can be represented.
//! A command leaves content alone when the requested syntax would change its
//! meaning. For example, a quote cannot carry a paragraph's attribute group.

mod block;
mod case;
mod checkbox;
mod clean;
mod convert;
mod copied;
mod footnote;
mod inline;
mod insert;
mod list;
mod look;
mod movement;
mod numbering;
mod order;
mod table;

pub use block::{
    NewWord, alignment_state, block_state, crop_figure, indent, look_tokens, set_alignment,
    set_block, set_cell_attributes, set_figure_attributes, set_start, set_words, set_words_of,
    start_state,
};
pub(crate) use block::{holds_lines, is_block, lead_end};
pub use case::{Case, change_case};
pub use checkbox::{CHECKBOX, insert_checkboxes, ticked};
pub use clean::{Cleaned, clean_up, is_look};
pub use convert::{table_to_text, text_to_table};
pub use copied::{Format, copy_format, paste_format};
pub use footnote::{footnote_place, footnote_source, set_footnote};
pub use inline::{clear_formatting, inline_state, order_marks, toggle_inline};
pub use insert::{
    design_running, insert_contents, insert_cross_reference, insert_horizontal_line, insert_link,
    insert_member_cross_reference, insert_page_break, insert_repeat, insert_table, link_at,
    literal, set_link, toggle_box,
};
pub use list::{list_state, toggle_list};
pub use look::{LookChange, LookState, look_state, set_look};
pub use movement::{Direction, Movement, Target, demote, move_block, move_block_to, promote};
pub use numbering::{
    NumberingContext, NumberingIssue, NumberingIssueKind, Scope, follow_references, freeze_numbers,
    headings_numbered, make_automatic, make_automatic_where, numbering_issues,
    numbering_issues_with, renumber, renumber_reference, toggle_heading_numbers,
};
pub(crate) use numbering::{Part, consequences, replace_parts};
pub use order::{can_sort, move_column, sort_rows};
pub use table::{
    CellChange, Edges, bold_source, cell_source, change_cells, outer, set_column,
    set_column_widths, set_table_cells, set_table_source,
};

use std::ops::Range;

/// An oriented source selection. Both offsets must be UTF-8 boundaries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn with_range(self, range: Range<usize>) -> Self {
        if self.anchor <= self.head {
            Self {
                anchor: range.start,
                head: range.end,
            }
        } else {
            Self {
                anchor: range.end,
                head: range.start,
            }
        }
    }

    fn valid(self, source: &str) -> bool {
        source.is_char_boundary(self.anchor) && source.is_char_boundary(self.head)
    }
}

pub type Edit = (Range<usize>, String);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Change {
    /// Sorted, non-overlapping edits in the original source.
    pub edits: Vec<(Range<usize>, String)>,
    /// Selections in the edited source, in the caller's original order.
    pub selections: Vec<Selection>,
}

impl Change {
    fn new(mut edits: Vec<Edit>, selections: &[Selection]) -> Self {
        edits.sort_by_key(|(span, _)| (span.start, span.end));
        debug_assert!(
            edits
                .windows(2)
                .all(|pair| pair[0].0.end <= pair[1].0.start)
        );
        let selections = selections
            .iter()
            .map(|&selection| {
                let range = selection.range();
                let start = relocate(&edits, range.start, true);
                let end = if range.is_empty() {
                    start
                } else {
                    relocate(&edits, range.end, false).max(start)
                };
                selection.with_range(start..end)
            })
            .collect();
        Self { edits, selections }
    }

    pub fn apply(&self, source: &str) -> String {
        let mut output = String::with_capacity(source.len());
        let mut end = 0;
        for (span, text) in &self.edits {
            output.push_str(&source[end..span.start]);
            output.push_str(text);
            end = span.end;
        }
        output.push_str(&source[end..]);
        output
    }

    /// This change and `next`, which starts from the source this one makes, as
    /// one change.
    fn then(self, next: Self, between: &str) -> Self {
        // Each edit of either as a place in the source between them.
        let mut shift = 0;
        let mut places: Vec<(Range<usize>, isize)> = Vec::new();
        for (span, text) in &self.edits {
            let start = span.start.checked_add_signed(shift).unwrap();
            let grown = text.len() as isize - span.len() as isize;
            places.push((start..start + text.len(), grown));
            shift += grown;
        }
        places.extend(next.edits.iter().map(|(span, _)| (span.clone(), 0)));
        places.sort_by_key(|(place, _)| (place.start, place.end));
        let mut edits: Vec<Edit> = Vec::new();
        let mut later = next.edits.into_iter().peekable();
        let mut places = places.into_iter().peekable();
        let mut before = 0;
        while let Some((mut place, mut grown)) = places.next() {
            while let Some((other, more)) = places.next_if(|(other, _)| other.start <= place.end) {
                place.end = place.end.max(other.end);
                grown += more;
            }
            let mut text = String::new();
            let mut at = place.start;
            while let Some((span, new)) = later.next_if(|(span, _)| span.end <= place.end) {
                text.push_str(&between[at..span.start]);
                text.push_str(&new);
                at = span.end;
            }
            text.push_str(&between[at..place.end]);
            let start = place.start.checked_add_signed(-before).unwrap();
            before += grown;
            edits.push((start..place.end.checked_add_signed(-before).unwrap(), text));
        }
        Self {
            edits,
            selections: next.selections,
        }
    }

    /// Where an offset of the original source is in the edited one.
    pub fn relocate(&self, offset: usize) -> usize {
        relocate(&self.edits, offset, true)
    }
}

fn relocate(edits: &[Edit], offset: usize, right: bool) -> usize {
    let (mut old, mut new) = (0, 0);
    for (span, text) in edits {
        if offset < span.start || (offset == span.start && !right) {
            break;
        }
        new += span.start - old;
        if offset < span.end {
            return new + if right { text.len() } else { 0 };
        }
        new += text.len();
        old = span.end;
    }
    new + (offset - old)
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn line_ending(line: &str) -> &str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn dominant_ending(source: &str) -> &'static str {
    let mut lf = 0;
    let mut crlf = 0;
    for (at, _) in source.match_indices('\n') {
        if source[..at].ends_with('\r') {
            crlf += 1;
        } else {
            lf += 1;
        }
    }
    if crlf > lf
        || crlf == lf
            && source
                .split_inclusive('\n')
                .next()
                .is_some_and(|line| line.ends_with("\r\n"))
    {
        "\r\n"
    } else {
        "\n"
    }
}

/// The marks around words, in their order from the outside in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InlineStyle {
    Bold,
    Italic,
    Underline,
    Strike,
    Highlight,
    Superscript,
    Subscript,
    Code,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ToggleState {
    #[default]
    Off,
    On,
    Mixed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InlineState {
    pub bold: ToggleState,
    pub italic: ToggleState,
    pub underline: ToggleState,
    pub strike: ToggleState,
    pub superscript: ToggleState,
    pub subscript: ToggleState,
    pub highlight: ToggleState,
    pub code: ToggleState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockStyle {
    Normal,
    Heading(u8),
    Quote,
    Bullet,
    Clause,
    NumberedLiteral,
}
