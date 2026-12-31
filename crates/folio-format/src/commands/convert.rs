//! Lines of text that become a table, and a table that becomes lines of text.

use super::{Change, Selection, insert::ending_at};
use crate::{
    Document, Kind, Node, parse,
    table::{cell_content, cells, from_cell_lines},
};

/// What parts the cells in lines of text, the first of these that is in them. A comma is also
/// in sentences, so there it must part all lines in as many cells.
const PARTS: [char; 3] = ['\t', ';', ','];

/// Make a table of the lines that are selected, a row of each. `None` if there is something
/// else than plain lines among them.
pub fn text_to_table(doc: &Document, selection: Selection) -> Option<Change> {
    let source = doc.source();
    if !selection.valid(source) {
        return None;
    }
    let range = selection.range();
    let blocks: Vec<_> = doc
        .blocks()
        .filter(|block| {
            let (start, end) = (block.span().start, line_end(source, *block));
            // Only the end of the selection is on the line after the last one.
            range.start <= end && (start < range.end || range.is_empty() && start == range.end)
        })
        .collect();
    let (first, last) = (blocks.first()?.span(), line_end(source, *blocks.last()?));
    if blocks.iter().any(|block| block.kind() != Kind::Paragraph) {
        return None;
    }
    let lines: Vec<_> = blocks.iter().map(|block| words(source, *block)).collect();
    let count = |line: &&str, part: char| line.matches(part).count();
    let part = PARTS.into_iter().find(|part| {
        let mut counts = lines.iter().map(|line| count(line, *part));
        match part {
            ',' => {
                let first = counts.next().unwrap_or(0);
                first > 0 && lines.len() > 1 && counts.all(|count| count == first)
            }
            _ => counts.any(|count| count > 0),
        }
    });
    let rows: Vec<Vec<&str>> = lines
        .iter()
        .map(|line| match part {
            Some(part) => line.split(part).map(str::trim).collect(),
            None => vec![line.trim()],
        })
        .collect();
    let columns = rows.iter().map(Vec::len).max()?;
    let joins_one = doc.blocks().any(|block| {
        let end = block.span().end;
        block.kind() == Kind::Table
            && end <= first.start
            && source[end..first.start].trim().is_empty()
            && source[end..first.start].matches('\n').count() < 2
    });
    // Names above figures are a header.
    let is_name = |cell: &&str| !cell.is_empty() && !cell.contains(|c: char| c.is_ascii_digit());
    let has_header = !joins_one
        && columns > 1
        && rows.len() > 1
        && rows[0].len() == columns
        && rows[0].iter().all(is_name);
    let indent = &source[source[..first.start].rfind('\n').map_or(0, |at| at + 1)..first.start];
    let indent = if indent.trim().is_empty() { indent } else { "" };
    let written = rows.iter().enumerate().map(|(index, row)| {
        let open = if has_header && index == 0 {
            "|= "
        } else {
            "| "
        };
        let cells = (0..columns).map(|column| {
            let cell = row.get(column).copied().unwrap_or_default();
            // What is escaped already stays as it is.
            let text = from_cell_lines(cell);
            let space = if text.is_empty() { "" } else { " " };
            format!("{open}{text}{space}")
        });
        format!("{}|", cells.collect::<String>())
    });
    let ending = format!("{}{indent}", ending_at(source, first.start));
    let table = written.collect::<Vec<_>>().join(&ending);
    // The caret goes into the first cell.
    let at = first.start + if has_header { "|= " } else { "| " }.len();
    Some(Change {
        edits: vec![(first.start..last, table)],
        selections: vec![Selection {
            anchor: at,
            head: at,
        }],
    })
}

/// Make lines of text of a table, one of each row, with tabs between what was in the cells.
pub fn table_to_text(doc: &Document, table: Node<'_>) -> Change {
    let source = doc.source();
    let (span, end) = (table.span(), line_end(source, table));
    let indent = &source[source[..span.start].rfind('\n').map_or(0, |at| at + 1)..span.start];
    let indent = if indent.trim().is_empty() { indent } else { "" };
    let lines = table
        .children()
        .filter(|row| !row.span().is_empty())
        .map(|row| {
            let texts = cells(row).map(|cell| match cell.kind() {
                Kind::JoinedLeft | Kind::JoinedAbove => String::new(),
                // The lines of a cell go on in one.
                _ => source[cell_content(cell)].replace(" \\ ", " "),
            });
            let line = texts.collect::<Vec<_>>().join("\t").trim().to_owned();
            let kind = parse(&line).blocks().next().map(|block| block.kind());
            match kind {
                // A dash in the first cell does not make an item of the line.
                Some(kind) if kind != Kind::Paragraph => format!("\\{line}"),
                _ => line,
            }
        });
    let ending = format!("{}{indent}", ending_at(source, span.start));
    let text = lines.collect::<Vec<_>>().join(&ending);
    let selection = Selection {
        anchor: span.start,
        head: span.start + text.len(),
    };
    Change {
        // The whole table is replaced, with the end of its last line.
        edits: vec![(span.clone(), text + &source[end..span.end])],
        selections: vec![selection],
    }
}

/// Where the last line of a block ends, before its line ending.
fn line_end(source: &str, block: Node<'_>) -> usize {
    let span = block.span();
    span.start + source[span].trim_end().len()
}

/// A line without what is said about it at its end.
fn words<'a>(source: &'a str, block: Node<'_>) -> &'a str {
    let span = block.span();
    let said = block
        .children()
        .filter(|node| node.kind() == Kind::Attributes)
        .last();
    let end = said.map_or(span.end, |said| said.span().start);
    source[span.start..end].trim()
}
