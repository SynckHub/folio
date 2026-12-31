//! Who made the tracked changes.

use std::ops::Range;

use chrono::DateTime;
use folio_format::compare::{match_words, split_words};
use folio_package::{Author, AuthorSpan};

use super::{NoteKey, NoteKind, XmlNode, accepted, attr, comments::UNDATED, named, word};

/// The words of a Word document as it says them, and who added what.
#[derive(Default)]
struct Words {
    text: String,
    added: Vec<AuthorSpan>,
}

/// Who added what to each of the documents, which are these ranges of `source`. What cannot be
/// found in it with certainty is left out.
pub(super) fn added<'a>(
    body: XmlNode<'a>,
    note: impl Fn(NoteKey<'a>) -> Option<XmlNode<'a>>,
    source: &str,
    documents: &[Range<usize>],
) -> Vec<Vec<AuthorSpan>> {
    let mut spans = vec![Vec::<AuthorSpan>::new(); documents.len()];
    let mut words = Words::default();
    words.read(body, &note, None);
    if words.added.is_empty() {
        return spans;
    }
    let (own, all) = (split_words(&words.text), split_words(source));
    let ends = |words: &[&str]| -> Vec<usize> {
        let mut at = 0;
        let ends = words.iter().map(|word| {
            at += word.len();
            at
        });
        std::iter::once(0).chain(ends).collect()
    };
    let (own_ends, all_ends) = (ends(&own), ends(&all));
    let equal = match_words(&own, &all);
    let mut equal = equal
        .into_iter()
        .map(|(from, to)| {
            let from = own_ends[from.start]..own_ends[from.end];
            (from, all_ends[to.start])
        })
        .filter(|(from, _)| !from.is_empty())
        .peekable();
    for AuthorSpan { range, author } in words.added {
        while let Some((from, to)) = equal.peek().cloned() {
            let start = from.start.max(range.start);
            let end = from.end.min(range.end);
            if start < end {
                let found = to + start - from.start..to + end - from.start;
                push(
                    &mut spans,
                    source,
                    documents,
                    found,
                    start == range.start,
                    &author,
                );
            }
            if from.end > range.end {
                break;
            }
            equal.next();
        }
    }
    spans
}

/// Adds a place to its document. One that goes on with the same change has what is written
/// between them, such as the signs of a look.
fn push(
    spans: &mut [Vec<AuthorSpan>],
    source: &str,
    documents: &[Range<usize>],
    found: Range<usize>,
    is_new: bool,
    author: &Author,
) {
    let at = documents.partition_point(|own| own.start <= found.start) - 1;
    let own = &documents[at];
    let range = found.start - own.start..found.end.min(own.end) - own.start;
    if let Some(last) = spans[at].last_mut().filter(|_| !is_new)
        && last.author == *author
        && !source[own.clone()][last.range.end..range.start].contains('\n')
    {
        last.range.end = range.end;
        return;
    }
    let author = author.clone();
    spans[at].push(AuthorSpan { range, author });
}

impl Words {
    fn read<'a>(
        &mut self,
        node: XmlNode<'a>,
        note: &impl Fn(NoteKey<'a>) -> Option<XmlNode<'a>>,
        author: Option<&Author>,
    ) {
        let children = node.children().filter(|node| node.is_element());
        for node in children.filter(|&node| accepted(node)) {
            let name = node.tag_name().name();
            if !word(node) {
                self.read(node, note, author);
                continue;
            }
            match name {
                "t" => self.push(node.text().unwrap_or_default(), author),
                "tab" | "ptab" => self.push("\t", author),
                "br" | "cr" => self.push("\n", author),
                "noBreakHyphen" => self.push("\u{2011}", author),
                "pPr" | "rPr" | "tblPr" | "trPr" | "tcPr" | "sectPr" | "instrText" => {}
                // They stand beside the text.
                "txbxContent" => {}
                "footnoteReference" | "endnoteReference" => {
                    let kind = match name {
                        "footnoteReference" => NoteKind::Footnote,
                        _ => NoteKind::Endnote,
                    };
                    if let Some(own) = attr(node, "id").and_then(|id| note((kind, id))) {
                        self.read(own, note, author);
                    }
                }
                "ins" | "moveTo" => {
                    let own = change_author(node);
                    self.read(node, note, own.as_ref().or(author));
                }
                _ => {
                    self.read(node, note, author);
                    if named(node, "p") {
                        self.push("\n", None);
                    }
                }
            }
        }
    }

    fn push(&mut self, text: &str, author: Option<&Author>) {
        let start = self.text.len();
        self.text.push_str(text);
        let range = start..self.text.len();
        let Some(author) = author.filter(|_| !range.is_empty()) else {
            return;
        };
        match self.added.last_mut() {
            Some(last) if last.range.end == start && last.author == *author => {
                last.range.end = range.end;
            }
            _ => self.added.push(AuthorSpan {
                range,
                author: author.clone(),
            }),
        }
    }
}

fn change_author(node: XmlNode<'_>) -> Option<Author> {
    let read = |date: &str| DateTime::parse_from_rfc3339(date).ok();
    let time = attr(node, "date")
        .and_then(read)
        .or_else(|| read(UNDATED))?;
    Author::new(attr(node, "author")?, time.to_utc())
}
