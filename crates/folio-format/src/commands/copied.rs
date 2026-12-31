//! The format of one text, given to another.

use super::{
    BlockStyle, Change, InlineStyle, LookChange, Selection, ToggleState, alignment_state,
    block_state, clear_formatting, inline::inline_runs, inline_state, look_state, overlaps,
    set_alignment, set_block, set_look, toggle_inline, toggle_list,
};
use crate::{BlockAlignment, Document, RunKind, TextLook, parse};

/// What a text looks like.
#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    styles: Vec<InlineStyle>,
    look: TextLook,
    /// What its lines are, unless it was a part of one.
    lines: Option<(Option<BlockStyle>, Option<BlockAlignment>)>,
}

/// The format of the selected text, or of the word and the line at the caret.
pub fn copy_format(doc: &Document, selection: Selection) -> Format {
    let at = [selection];
    let state = inline_state(doc, &at);
    let styles = [
        (InlineStyle::Bold, state.bold),
        (InlineStyle::Italic, state.italic),
        (InlineStyle::Underline, state.underline),
        (InlineStyle::Strike, state.strike),
        (InlineStyle::Superscript, state.superscript),
        (InlineStyle::Subscript, state.subscript),
        (InlineStyle::Highlight, state.highlight),
    ];
    let styles = styles.iter().filter(|(_, state)| *state == ToggleState::On);
    let look = look_state(doc, &at);
    let has_lines = selection.range().is_empty() || covers_line(doc, selection);
    Format {
        styles: styles.map(|(style, _)| *style).collect(),
        look: TextLook {
            color: look.color.flatten(),
            font: look.font.flatten(),
            size: look.size.flatten(),
            fill: look.fill.flatten(),
            small_caps: look.small_caps == Some(true),
            // The words that take the look stay in their language.
            language: None,
            bold: None,
        },
        lines: has_lines.then(|| {
            let alignment = alignment_state(doc, &at).flatten();
            (block_state(doc, &at), alignment)
        }),
    }
}

/// Give the selected text, or the word at a caret, the format of another one. Lines that
/// are selected whole become what its line was.
pub fn paste_format(doc: &Document, selections: &[Selection], format: &Format) -> Change {
    let mut text = doc.source().to_owned();
    let mut done = Change {
        edits: Vec::new(),
        selections: selections.to_vec(),
    };
    let mut then = |command: &dyn Fn(&Document, &[Selection]) -> Change| {
        let doc = parse(&text);
        let next = command(&doc, &done.selections);
        if next.edits.is_empty() {
            return;
        }
        let after = next.apply(&text);
        let before = Change {
            edits: std::mem::take(&mut done.edits),
            selections: Vec::new(),
        };
        done = before.then(next, &text);
        text = after;
    };
    then(&clear_formatting);
    if let Some((style, alignment)) = format.lines
        && selections
            .iter()
            .any(|selection| covers_line(doc, *selection))
    {
        match style {
            Some(kind @ (BlockStyle::Bullet | BlockStyle::Clause)) => then(&|doc, at| {
                if super::list_state(doc, at) == Some(kind) {
                    return Change::new(Vec::new(), at);
                }
                toggle_list(doc, at, kind)
            }),
            Some(BlockStyle::NumberedLiteral) | None => {}
            Some(style) => then(&|doc, at| set_block(doc, at, style)),
        }
        then(&|doc, at| set_alignment(doc, at, alignment));
    }
    let TextLook {
        color,
        font,
        size,
        fill,
        small_caps,
        ..
    } = format.look;
    for change in [
        color.map(|color| LookChange::Color(Some(color))),
        font.map(|font| LookChange::Font(Some(font))),
        size.map(|size| LookChange::Size(Some(size))),
        fill.map(|fill| LookChange::Fill(Some(fill))),
        small_caps.then_some(LookChange::SmallCaps(true)),
    ]
    .into_iter()
    .flatten()
    {
        then(&|doc, at| set_look(doc, at, change));
    }
    for style in &format.styles {
        then(&|doc, at| toggle_inline(doc, at, *style));
    }
    done
}

/// Whether all the words of a line are selected.
fn covers_line(doc: &Document, selection: Selection) -> bool {
    let range = selection.range();
    let blocks = doc.blocks().filter(|block| overlaps(&range, &block.span()));
    blocks.into_iter().any(|block| {
        let mut runs = inline_runs(block).filter(|run| matches!(run.kind, RunKind::Visible(_)));
        let first = runs.next();
        let last = runs.last().or_else(|| first.clone());
        first.zip(last).is_some_and(|(first, last)| {
            range.start <= first.source.start && last.source.end <= range.end
        })
    })
}
