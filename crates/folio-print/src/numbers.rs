//! The numbers of the printed lines, in the left margin.
use std::{collections::HashMap, sync::Arc};

use folio_format::{Document, Expanded, LineCount, LineNumbers, NumberedLines};

use crate::{
    Diagnostic, SourceRange,
    pagination::{Page, PageKind},
    shape::{Shaped, Shaper},
};

/// The space between a number and the text: a quarter of an inch, as in Word.
const GAP: f32 = 18.;
/// The least of it in a narrow margin, where the numbers keep clear of the
/// edge of the paper.
const LEAST_GAP: f32 = 6.;
const EDGE: f32 = 18.;

/// A line of text, a table row or a figure, where it was placed.
pub(crate) struct Row {
    pub left: f32,
    pub top: f32,
    pub height: f32,
    /// Where its first line of text stands.
    pub baseline: Option<f32>,
    pub source: SourceRange,
    pub note: bool,
}

impl Row {
    pub fn lower(&mut self, by: f32) {
        self.top += by;
        if let Some(baseline) = &mut self.baseline {
            *baseline += by;
        }
    }
}

pub(crate) struct LineNumber {
    pub x: f32,
    pub y: f32,
    pub text: Arc<Shaped>,
}

/// The documents that repeat text, as they are written, and what was made of them.
pub(crate) type Written<'a> = HashMap<Option<&'a str>, (&'a Document, &'a Expanded)>;

/// The numbers of each page, up to the left edge of the text. Covers have none.
pub(crate) fn number(
    pages: &[Page],
    documents: &[(Option<&str>, &Document)],
    written: &Written<'_>,
    style: LineNumbers,
    shaper: &mut Shaper,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Vec<LineNumber>> {
    let mut counter = Counter {
        count: style.count,
        starts: documents
            .iter()
            .map(|(part, document)| {
                let own = written.get(part).copied();
                let lines = Lines {
                    starts: line_starts(document.source()),
                    numbered: NumberedLines::of(own.map_or(document, |(written, _)| written)),
                    made: own.map(|(written, made)| (made, line_starts(written.source()))),
                };
                (*part, lines)
            })
            .collect(),
        last: None,
        printed: 0,
    };
    let mut shaped = HashMap::new();
    let mut numbers: Vec<Vec<_>> = pages
        .iter()
        .map(|page| {
            if page.kind != PageKind::Text {
                return Vec::new();
            }
            counter.start_page();
            let rows = page.rows.iter().filter_map(|row| {
                let (number, label) = counter.next(row)?;
                if !number.is_multiple_of(style.every) {
                    return None;
                }
                let text = shaped.entry(label).or_insert_with_key(|label| {
                    Arc::new(shaper.line_number(label, style.size, &row.source, diagnostics))
                });
                let y = match row.baseline {
                    Some(baseline) => baseline - text.baseline(0),
                    None => row.top + (row.height - text.layout.height()) / 2.,
                };
                Some(LineNumber {
                    x: row.left - text.lines[0].bounds.width,
                    y,
                    text: text.clone(),
                })
            });
            rows.collect()
        })
        .collect();
    // As near to the text on every page as on the one with the least room.
    let room = numbers.iter().flatten().map(|number| number.x - EDGE);
    let gap = room.fold(GAP, f32::min).max(LEAST_GAP);
    for number in numbers.iter_mut().flatten() {
        number.x -= gap;
    }
    numbers
}

fn line_starts(source: &str) -> Vec<usize> {
    let after = source.match_indices('\n').map(|(at, _)| at + 1);
    std::iter::once(0).chain(after).collect()
}

/// The lines of the text of a document that is printed.
struct Lines<'a> {
    starts: Vec<usize>,
    /// Those that are written.
    numbered: NumberedLines,
    /// Where they are written, and where the lines start there, if that is another text.
    made: Option<(&'a Expanded, Vec<usize>)>,
}

struct Counter<'a> {
    count: LineCount,
    starts: HashMap<Option<&'a str>, Lines<'a>>,
    /// The last line of a document whose number was printed.
    last: Option<(&'a str, usize)>,
    printed: usize,
}

impl<'a> Counter<'a> {
    fn start_page(&mut self) {
        if self.count == LineCount::Page {
            self.printed = 0;
        }
    }

    /// The number of a row, and what stands beside it.
    fn next(&mut self, row: &'a Row) -> Option<(usize, String)> {
        // A footnote stands in a line that has its number, as in Word.
        if row.note {
            return None;
        }
        if self.count != LineCount::Written {
            self.printed += 1;
            return Some((self.printed, self.printed.to_string()));
        }
        let part = row.source.part.as_deref();
        let lines = &self.starts[&part];
        let at = row.source.bytes.start;
        let line = lines.starts.partition_point(|&start| start <= at);
        // The rest of a long line, and a table's repeated header, have no
        // number of their own.
        let part = part.unwrap_or_default();
        if self
            .last
            .is_some_and(|(at, last)| at == part && line <= last)
        {
            return None;
        }
        self.last = Some((part, line));
        let Some((made, starts)) = &lines.made else {
            let number = lines.numbered.at(line - 1)?;
            return Some((number, number.to_string()));
        };
        let line_of = |starts: &[usize], at| starts.partition_point(|&start| start <= at) - 1;
        let written = |at| line_of(starts, at);
        made.line_label(at, &lines.numbered, written, |at| {
            line_of(&lines.starts, at)
        })
    }
}
