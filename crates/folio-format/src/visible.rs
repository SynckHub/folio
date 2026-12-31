//! A text as one reads it, which is how one looks for words in it.

use std::ops::Range;

use crate::{Document, Kind, Node, parse};

/// The words of a document without its marks and groups, and where each of them is written.
/// What does not read on from the words before it stands on a line of its own: a cell of a
/// table, or a footnote.
#[derive(Clone, Debug, Default)]
pub struct VisibleText {
    text: String,
    /// Where a piece starts in the text, and what it is in the source.
    pieces: Vec<(usize, Range<usize>)>,
    /// The footnotes of what was read, which would cut its sentences.
    notes: Vec<Self>,
}

impl VisibleText {
    pub fn of(document: &Document) -> Self {
        let mut visible = Self::default();
        for block in document.blocks() {
            visible.read(block);
        }
        for note in std::mem::take(&mut visible.notes) {
            visible.end_line();
            let start = visible.text.len();
            visible.text += &note.text;
            let pieces = note.pieces.into_iter();
            visible
                .pieces
                .extend(pieces.map(|(at, source)| (start + at, source)));
        }
        visible
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where words of a line of the text are written, with the marks between them.
    pub fn source(&self, words: Range<usize>) -> Range<usize> {
        let place = |at: usize, count: usize| {
            let (start, source) = &self.pieces[count - 1];
            source.start + at - start
        };
        let first = self.pieces.partition_point(|(at, _)| *at <= words.start);
        let last = self.pieces.partition_point(|(at, _)| *at < words.end);
        place(words.start, first)..place(words.end, last)
    }

    fn end_line(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    fn read(&mut self, node: Node<'_>) {
        match node.kind() {
            Kind::Bom
            | Kind::Attributes
            | Kind::CodeInfo
            | Kind::ClauseEscape
            | Kind::Title
            | Kind::Target
            | Kind::AutomaticNumber
            | Kind::Markup
            | Kind::Repeat
            | Kind::Box
            | Kind::BlockEnd
            | Kind::Blank => {
                if node.text().contains('\n') {
                    self.end_line();
                }
            }
            Kind::LineBreak => self.end_line(),
            Kind::Autolink => self.push(node.child(Kind::Target).expect("an address")),
            Kind::Field | Kind::Formula => self.push(node),
            Kind::Footnote => {
                let mut note = Self::default();
                node.children().for_each(|child| note.read(child));
                self.notes.append(&mut note.notes);
                self.notes.push(note);
            }
            Kind::Cell | Kind::HeaderCell => {
                node.children().for_each(|child| self.read(child));
                self.end_line();
            }
            _ if node.children().next().is_none() => self.push(node),
            _ => node.children().for_each(|child| self.read(child)),
        }
    }

    fn push(&mut self, node: Node<'_>) {
        if !node.text().is_empty() {
            self.pieces.push((self.text.len(), node.span()));
            self.text += node.text();
        }
    }
}

/// The lines of a text that have these words, whatever their case, by their index. The words are
/// there as they are written, or as one reads them.
pub fn lines_with<'a>(text: &'a str, words: &str) -> impl Iterator<Item = (usize, &'a str)> {
    let words = words.to_lowercase();
    let visible = VisibleText::of(&parse(text));
    let mut read: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    for line in visible.text.split('\n') {
        // Letters can be longer in lower case, so a line is told by where it starts.
        if !line.is_empty() && line.to_lowercase().contains(&words) {
            read.push(visible.source(start..start + line.len()));
        }
        start += line.len() + 1;
    }
    read.sort_by_key(|range| range.start);
    let base = text.as_ptr() as usize;
    let is_there = move |line: &str| {
        let start = line.as_ptr() as usize - base;
        let at = read.partition_point(|range| range.start < start);
        line.to_lowercase().contains(&words)
            || read
                .get(at)
                .is_some_and(|range| range.start <= start + line.len())
    };
    let lines = text.lines().enumerate();
    lines.filter(move |(_, line)| is_there(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_found_as_one_reads_them() {
        let source = "\u{feff}# The **Selling** Shareholder {color=red}\r\n#. Pays [the *full* price](https://a.example) in [red]{color=red}\\*ink[footnote: Or **a** part.] now.\r\n| **North** east | a |\r\n   - snake\\_case {{price}} due\r\n";
        let visible = VisibleText::of(&parse(source));
        let written = |words: &str| {
            let at = visible.text().find(words)?;
            Some(&source[visible.source(at..at + words.len())])
        };
        for (words, expected) in [
            ("The Selling Share", "The **Selling** Share"),
            ("Shareholder", "Shareholder"),
            (
                "the full price in",
                "the *full* price](https://a.example) in",
            ),
            (
                "red*ink now",
                "red]{color=red}\\*ink[footnote: Or **a** part.] now",
            ),
            ("Or a part", "Or **a** part"),
            ("North east", "North** east"),
            ("snake_case {{price}} due", "snake\\_case {{price}} due"),
        ] {
            assert_eq!(written(words), Some(expected));
        }
        for hidden in ["color", "https", "easta", "footnote"] {
            assert_eq!(written(hidden), None, "{hidden}");
        }
        let lines = |words: &str| {
            let lines = lines_with(source, words).map(|(index, _)| index);
            lines.collect::<Vec<_>>()
        };
        assert_eq!(lines("selling shareholder"), [0]);
        assert_eq!(lines("**selling**"), [0]);
        assert_eq!(lines("OR A PART"), [1]);
        assert_eq!(lines("north EAST"), [2]);
        assert_eq!(lines("a"), [0, 1, 2, 3]);
        assert_eq!(lines("shareholder\r\n"), [0; 0]);
    }
}
