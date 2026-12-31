use std::{cell::OnceCell, ops::Range};

use folio_editor::{Editor, SourceStyle};
use folio_format::{
    BlockChanges, Document, Kind, Node, NumberedLines, NumberingStyle, RunKind, commands,
};
use gpui_kit::{App, Entity, rgb};

use crate::palette::Palette;

pub(crate) struct Syntax {
    pub document: Document,
    pub lines: NumberedLines,
    pub words: usize,
    pub revision: u64,
    numbering_issues: OnceCell<Vec<commands::NumberingIssue>>,
    blocks: Vec<BlockSummary>,
    dark: bool,
}

struct BlockSummary {
    start: usize,
    words: usize,
}

impl Syntax {
    pub fn new(source: &str, dark: bool, editor: &Entity<Editor>, cx: &mut App) -> Self {
        let document = folio_format::parse(source);
        let mut syntax = Self {
            document,
            lines: NumberedLines::default(),
            words: 0,
            revision: 0,
            numbering_issues: OnceCell::new(),
            blocks: Vec::new(),
            dark,
        };
        let count = syntax.document.blocks().len();
        syntax.update(
            BlockChanges {
                old: 0..0,
                new: 0..count,
            },
            0,
            editor,
            cx,
        );
        syntax
    }

    pub fn edit(&mut self, range: Range<usize>, text: &str, editor: &Entity<Editor>, cx: &mut App) {
        self.revision += 1;
        self.numbering_issues.take();
        let old_len = self.document.source().len();
        let changes = self
            .document
            .edit(range, text)
            .expect("editor emits valid source ranges");
        self.update(changes, old_len, editor, cx);
        #[cfg(test)]
        if cfg!(debug_assertions) {
            assert_eq!(self.document, folio_format::parse(self.document.source()));
        }
    }

    pub fn count(&self, part: Range<usize>) -> Count {
        let first = self
            .blocks
            .partition_point(|block| block.start <= part.start);
        let blocks = self.document.blocks().skip(first.saturating_sub(1));
        let blocks = blocks.take_while(|block| block.span().start < part.end);
        blocks
            .map(|block| count(block, self.document.source(), part.clone()))
            .sum()
    }

    /// The style comes from the fields, so a change to them clears the result.
    pub fn numbering_issues(&self, style: &NumberingStyle) -> &[commands::NumberingIssue] {
        self.numbering_issues
            .get_or_init(|| commands::numbering_issues(&self.document, style))
    }

    pub fn fields_changed(&mut self) {
        self.numbering_issues.take();
    }

    pub fn set_theme(&mut self, dark: bool, editor: &Entity<Editor>, cx: &mut App) {
        if self.dark != dark {
            self.dark = dark;
            let blocks = 0..self.blocks.len();
            self.update(
                BlockChanges {
                    old: blocks.clone(),
                    new: blocks,
                },
                self.document.source().len(),
                editor,
                cx,
            );
        }
    }

    fn update(
        &mut self,
        changes: BlockChanges,
        old_len: usize,
        editor: &Entity<Editor>,
        cx: &mut App,
    ) {
        if changes.old.is_empty() && changes.new.is_empty() {
            return;
        }
        self.lines = NumberedLines::of(&self.document);
        let lines = self.lines.clone();
        editor.update(cx, |editor, cx| editor.number_lines(lines, cx));
        let old_boundary = |i| {
            self.blocks
                .get(i)
                .map_or(old_len, |block: &BlockSummary| block.start)
        };
        let old = old_boundary(changes.old.start)..old_boundary(changes.old.end);
        let new_end = self
            .document
            .block(changes.new.end)
            .map_or(self.document.source().len(), |block| block.span().start);
        let palette = Palette::new(self.dark, Default::default());
        let shade = |light, dark| Some(rgb(if self.dark { dark } else { light }).into());
        let mut styles = Vec::new();
        let new: Vec<_> = changes
            .new
            .map(|i| {
                let block = self.document.block(i).unwrap();
                let (mut fields, mut numbers, mut headings) = (Vec::new(), Vec::new(), Vec::new());
                let mut destinations = Vec::new();
                for node in std::iter::once(block).chain(block.descendants()) {
                    match node.kind() {
                        Kind::Field | Kind::Formula | Kind::RecordValue => fields.push(node.span()),
                        Kind::LiteralNumber => numbers.push(node.span()),
                        Kind::Heading(_) => headings.push(node.span()),
                        Kind::Target | Kind::Title => destinations.push(node.span()),
                        _ => {}
                    }
                }
                let inside = |spans: &[Range<usize>], offset| {
                    let i = spans.partition_point(|span| span.end <= offset);
                    spans.get(i).is_some_and(|span| span.contains(&offset))
                };
                let first_style = styles.len();
                for run in block.runs_with_notes() {
                    let offset = run.source.start;
                    let heading = inside(&headings, offset);
                    let number = inside(&numbers, offset);
                    let field = inside(&fields, offset);
                    let destination = inside(&destinations, offset);
                    let mut style = match run.kind {
                        RunKind::Break | RunKind::Hidden => SourceStyle {
                            color: Some(if destination {
                                palette.muted
                            } else {
                                palette.markup
                            }),
                            ..Default::default()
                        },
                        RunKind::Visible(meaning) => SourceStyle {
                            color: if destination {
                                Some(palette.muted)
                            } else if meaning.link || heading {
                                Some(palette.link)
                            } else {
                                None
                            },
                            background: if meaning.highlight {
                                shade(0xffedac, 0x53451b)
                            } else if meaning.code {
                                shade(0xeceff3, 0x34363a)
                            } else {
                                None
                            },
                            bold: meaning.bold || heading,
                            italic: meaning.italic || (meaning.link && !destination),
                            underline: meaning.underline,
                            strike: meaning.strike,
                            monospace: meaning.code,
                            font: None,
                        },
                    };
                    if field {
                        style.background = shade(0xe2edf9, 0x30455e);
                    }
                    if number {
                        style.color = Some(palette.link);
                    }
                    if style != SourceStyle::default() {
                        push_style(&mut styles, first_style, run.source, style);
                    }
                }
                let words = count(block, self.document.source(), 0..usize::MAX).words;
                self.words += words;
                BlockSummary {
                    start: block.span().start,
                    words,
                }
            })
            .collect();

        self.words -= self.blocks[changes.old.clone()]
            .iter()
            .map(|block| block.words)
            .sum::<usize>();
        if old.end != new_end {
            for block in &mut self.blocks[changes.old.end..] {
                block.start = new_end + (block.start - old.end);
            }
        }
        self.blocks.splice(changes.old, new);
        editor.update(cx, |editor, cx| {
            editor.update_styles(old, new_end, styles, cx)
        });
    }
}

/// How much text there is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Count {
    pub words: usize,
    pub letters: usize,
    pub spaces: usize,
}

impl Count {
    /// Of a text that is not a document.
    pub fn of_text(text: &str) -> Self {
        let spaces = text.chars().filter(|letter| letter.is_whitespace()).count();
        Self {
            words: text.split_whitespace().count(),
            letters: text.chars().count() - spaces,
            spaces,
        }
    }

    fn and(self, more: Self) -> Self {
        Self {
            words: self.words + more.words,
            letters: self.letters + more.letters,
            spaces: self.spaces + more.spaces,
        }
    }
}

impl std::iter::Sum for Count {
    fn sum<I: Iterator<Item = Self>>(all: I) -> Self {
        all.fold(Self::default(), Self::and)
    }
}

/// The words of a block that one reads, as far as they are in a part of the source.
fn count(block: Node<'_>, source: &str, part: Range<usize>) -> Count {
    let mut count = Count::default();
    let nodes = std::iter::once(block).chain(block.descendants());
    let cells = nodes.filter(|node| matches!(node.kind(), Kind::Cell | Kind::HeaderCell));
    let mut cell_ends: Vec<_> = cells.map(|cell| cell.span().end).collect();
    cell_ends.sort_unstable();
    let mut cell_ends = cell_ends.into_iter().peekable();
    let mut in_word = false;
    for run in block.runs_with_notes() {
        // Adjacent table cells are distinct even without source padding.
        while cell_ends.next_if(|end| *end <= run.source.start).is_some() {
            in_word = false;
        }
        match run.kind {
            RunKind::Break => in_word = false,
            RunKind::Hidden => {}
            RunKind::Visible(_) => {
                let start = run.source.start.max(part.start);
                let end = run.source.end.min(part.end);
                for character in source.get(start..end).unwrap_or_default().chars() {
                    if character.is_whitespace() {
                        count.spaces += 1;
                        in_word = false;
                        continue;
                    }
                    count.letters += 1;
                    count.words += usize::from(!in_word);
                    in_word = true;
                }
            }
        }
    }
    count
}

fn push_style(
    styles: &mut Vec<(Range<usize>, SourceStyle)>,
    first_style: usize,
    range: Range<usize>,
    style: SourceStyle,
) {
    if let Some((previous, existing)) = styles[first_style..].last_mut()
        && *existing == style
        && previous.end == range.start
    {
        previous.end = range.end;
    } else {
        styles.push((range, style));
    }
}
