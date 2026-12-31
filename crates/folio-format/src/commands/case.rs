use super::{Change, Edit, Selection, footnote::change_in_note, inline::word_or_selection};
use crate::{Document, Kind, RunKind, TextRole};

/// How large the letters are.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Case {
    /// Each sentence starts with a capital.
    Sentence,
    Lower,
    Upper,
    /// Each word starts with a capital.
    Words,
    /// The one after what is there: small letters, then words, then capitals.
    Next,
}

/// Write the selected words, or the one at the caret, with other letters. Code,
/// fields, formulas and addresses stay as they are.
pub fn change_case(doc: &Document, selections: &[Selection], case: Case) -> Change {
    let command = |note: &Document, selections: &[Selection]| change_case(note, selections, case);
    if let Some(change) = change_in_note(doc, selections, command) {
        return change;
    }
    let source = doc.source();
    let mut edits: Vec<Edit> = Vec::new();
    for selection in selections {
        if !selection.valid(source) {
            continue;
        }
        let range = word_or_selection(doc, *selection);
        // Every letter that is words, and `None` where they are interrupted.
        let mut letters: Vec<Option<(usize, char)>> = Vec::new();
        let blocks = doc
            .blocks()
            .skip_while(|block| block.span().end <= range.start)
            .take_while(|block| block.span().start < range.end);
        for block in blocks {
            letters.push(None);
            for run in block.visible_runs() {
                // Each cell starts again.
                let is_edge =
                    block.kind() == Kind::Table && source[run.source.clone()].contains('|');
                let is_text = match run.kind {
                    RunKind::Hidden if is_edge => false,
                    RunKind::Hidden => continue,
                    RunKind::Visible(style) => style.role == TextRole::Text && !style.code,
                    RunKind::Break => false,
                };
                if !is_text {
                    letters.push(None);
                    continue;
                }
                let start = run.source.start.max(range.start);
                let end = run.source.end.min(range.end);
                let text = source.get(start..end).unwrap_or_default().char_indices();
                letters.extend(text.map(|(at, letter)| Some((start + at, letter))));
            }
        }
        let has = |is: fn(char) -> bool| letters.iter().flatten().any(|(_, letter)| is(*letter));
        let case = match case {
            Case::Next if !has(char::is_lowercase) => Case::Lower,
            Case::Next if !has(char::is_uppercase) => Case::Words,
            Case::Next => Case::Upper,
            case => case,
        };
        let mut previous = None;
        // Whether a sentence ended, and whether there was a space after its end.
        let (mut has_ended, mut starts) = (true, true);
        for letter in letters {
            let Some((at, letter)) = letter else {
                (previous, has_ended, starts) = (None, true, true);
                continue;
            };
            let is_in_word = previous.is_some_and(|previous: char| {
                previous.is_alphanumeric() || matches!(previous, '\'' | '’')
            });
            if letter.is_whitespace() {
                starts |= has_ended;
            }
            let is_capital = match case {
                Case::Upper => true,
                Case::Words => !is_in_word,
                Case::Sentence => starts,
                Case::Lower | Case::Next => false,
            };
            if letter.is_alphanumeric() {
                (has_ended, starts) = (false, false);
            } else if matches!(letter, '.' | '!' | '?') {
                has_ended = true;
            }
            previous = Some(letter);
            let new: String = match is_capital {
                true => letter.to_uppercase().collect(),
                false => letter.to_lowercase().collect(),
            };
            if new.chars().eq([letter]) {
                continue;
            }
            // Letters beside each other are one edit, but the caret keeps its place.
            match edits.last_mut() {
                Some((there, text))
                    if there.end == at && ![selection.head, selection.anchor].contains(&at) =>
                {
                    there.end += letter.len_utf8();
                    text.push_str(&new);
                }
                _ => edits.push((at..at + letter.len_utf8(), new)),
            }
        }
    }
    edits.sort_by_key(|(span, _)| span.start);
    // A letter can become two, such as ß.
    let moved = |at: usize| {
        let before = edits.iter().take_while(|(span, _)| span.end <= at);
        before.fold(at, |at, (span, text)| at + text.len() - span.len())
    };
    let selections = selections.iter().map(|selection| Selection {
        anchor: moved(selection.anchor),
        head: moved(selection.head),
    });
    let selections = selections.collect();
    Change { edits, selections }
}
