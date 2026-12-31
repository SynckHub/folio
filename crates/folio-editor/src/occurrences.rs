use std::{borrow::Cow, ops::Range};

use unicode_segmentation::UnicodeSegmentation;

pub(crate) struct Word {
    pub text: String,
    pub line_start: usize,
    pub display_start: usize,
}

/// Matches are indexed in visible text. Pieces translate that range back to
/// display coordinates when Show Markup has inserted syntax between letters.
pub(crate) struct VisibleText<'a> {
    text: Cow<'a, str>,
    pieces: Vec<(Range<usize>, usize)>,
}

impl<'a> VisibleText<'a> {
    pub fn new(display: &'a str, hidden: impl Iterator<Item = Range<usize>>) -> Self {
        let mut hidden = hidden.peekable();
        if hidden.peek().is_none() {
            return Self {
                text: Cow::Borrowed(display),
                pieces: Vec::new(),
            };
        }
        let mut text = String::new();
        let mut pieces = Vec::new();
        let mut from = 0;
        for to in hidden.chain(std::iter::once(display.len()..display.len())) {
            if from < to.start {
                let start = text.len();
                text.push_str(&display[from..to.start]);
                pieces.push((start..text.len(), from));
            }
            from = to.end;
        }
        Self {
            text: Cow::Owned(text),
            pieces,
        }
    }

    pub fn visible_at(&self, at: usize) -> usize {
        if matches!(&self.text, Cow::Borrowed(_)) {
            return at;
        }
        let i = self.pieces.partition_point(|(_, display)| *display <= at);
        self.pieces
            .get(i.wrapping_sub(1))
            .map_or(0, |(visible, display)| {
                visible.start + (at - display).min(visible.len())
            })
    }

    pub fn display_ranges(&self, span: Range<usize>) -> Vec<Range<usize>> {
        if matches!(&self.text, Cow::Borrowed(_)) {
            return vec![span];
        }
        let first = self
            .pieces
            .partition_point(|(range, _)| range.end <= span.start);
        self.pieces[first..]
            .iter()
            .take_while(|(range, _)| range.start < span.end)
            .map(|(range, display)| {
                let start = span.start.max(range.start) - range.start;
                let end = span.end.min(range.end) - range.start;
                display + start..display + end
            })
            .collect()
    }

    pub fn word(&self, line_start: usize, selection: Range<usize>) -> Option<Word> {
        let indices = self.visible_at(selection.start)..self.visible_at(selection.end);
        if !selection.is_empty() && indices.is_empty() {
            return None;
        }
        let (start, word) = self
            .text
            .unicode_word_indices()
            .take_while(|(start, _)| *start <= indices.start)
            .find(|(start, word)| {
                let end = start + word.len();
                if indices.is_empty() {
                    indices.start <= end
                } else {
                    indices == (*start..end)
                }
            })?;
        (word.graphemes(true).take(3).count() == 3).then(|| Word {
            text: word.to_owned(),
            line_start,
            display_start: self.display_ranges(start..start + word.len())[0].start,
        })
    }

    pub fn matches<'b>(
        &'b self,
        word: &'b Word,
        line_start: usize,
        visible: Range<usize>,
    ) -> impl Iterator<Item = Vec<Range<usize>>> + 'b {
        self.text
            .unicode_word_indices()
            .take_while(move |(start, _)| *start < visible.end)
            .filter(move |(start, text)| *text == word.text && start + text.len() > visible.start)
            .map(|(start, text)| self.display_ranges(start..start + text.len()))
            .filter(move |pieces| {
                line_start != word.line_start || pieces[0].start != word.display_start
            })
    }
}

#[test]
fn matches_whole_words_case_sensitively_across_hidden_markup() {
    // Removing syntax rejoins the same visible word. Accented and combining
    // characters use Unicode word and grapheme boundaries.
    let text = "café ca**fé** cafés CAFÉ café. e\u{301}x";
    let opener = text.find("**").unwrap();
    let closer = text.rfind("**").unwrap();
    let words = VisibleText::new(text, [opener..opener + 2, closer..closer + 2].into_iter());
    let word = words.word(0, 0..5).unwrap();
    assert_eq!(word.text, "café");
    let matches: Vec<_> = words.matches(&word, 0, 0..text.len()).collect();
    let last = text.rfind("café").unwrap();
    assert_eq!(
        matches,
        vec![vec![6..8, opener + 2..closer], vec![last..last + 5]]
    );
    assert!(words.word(0, 0..4).is_none());
    assert!(words.word(0, text.len() - 1..text.len() - 1).is_none());
}
