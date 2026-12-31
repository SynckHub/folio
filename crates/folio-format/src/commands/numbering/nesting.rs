//! Keep each line under the item that owns it when the item's number gets wider
//! or narrower: what "9." contains starts at column 3, and what "10." contains
//! at column 4.

use std::ops::Range;

use super::{content_column, indentation, is_item, line_column};
use crate::commands::{Edit, block};
use crate::{Document, Kind};

struct Owner<'a> {
    words: &'a str,
    depth: usize,
    /// The column that what it contains has to reach.
    content: usize,
    /// How far it starts to the right of where its own owner has it.
    offset: usize,
    written: bool,
    parent: Option<usize>,
}

struct Line {
    /// Where the text starts, after the indentation.
    text: usize,
    column: usize,
    owner: Option<usize>,
    /// The item that starts here.
    item: Option<usize>,
}

/// Which item owns each line. Code is left out: its indentation is text.
pub(super) struct Nesting<'a> {
    owners: Vec<Owner<'a>>,
    lines: Vec<Line>,
    code: Vec<Range<usize>>,
}

/// What an item says on its first line, without its number.
fn words(item: &str) -> &str {
    let line = item.trim_start().lines().next().unwrap_or_default();
    line.split_once([' ', '\t'])
        .map_or("", |(_, words)| words.trim())
}

impl<'a> Nesting<'a> {
    pub(super) fn new(doc: &'a Document) -> Self {
        let items = block::items(doc);
        let mut owners: Vec<Owner<'a>> = Vec::with_capacity(items.len());
        for item in &items {
            let parent = item.parent.map(|parent| &owners[parent]);
            owners.push(Owner {
                words: words(&doc.source()[item.node.span()]),
                depth: parent.map_or(0, |parent| parent.depth + 1),
                content: item.content,
                offset: item.column - parent.map_or(0, |parent| parent.content),
                written: item.node.child(Kind::LiteralNumber).is_some(),
                parent: item.parent,
            });
        }
        let code = doc.nodes().filter(|node| node.kind() == Kind::CodeFence);
        let code: Vec<_> = code.map(|node| node.span()).collect();
        let mut fences = code.iter().peekable();
        let mut lines = Vec::new();
        let (mut next, mut start) = (0, 0);
        let mut owner: Option<usize> = None;
        for line in doc.source().split_inclusive('\n') {
            let text = start + indentation(line).len();
            let column = line_column(line);
            start += line.len();
            while fences.next_if(|span| span.end <= text).is_some() {}
            let Some(column) = column else { continue };
            if fences.peek().is_some_and(|span| span.start <= text) {
                continue;
            }
            while let Some(index) = owner
                && items[index].node.span().end <= text
            {
                owner = owners[index].parent;
            }
            let item = (items.get(next))
                .is_some_and(|item| item.node.span().start < start)
                .then_some(next);
            lines.push(Line {
                text,
                column,
                owner,
                item,
            });
            if item.is_some() {
                owner = item;
                next += 1;
            }
        }
        Self {
            owners,
            lines,
            code,
        }
    }

    /// The line whose text starts here.
    fn line(&self, text: usize) -> Option<&Line> {
        let index = self.lines.binary_search_by_key(&text, |line| line.text);
        index.ok().map(|index| &self.lines[index])
    }

    fn in_code(&self, at: usize) -> bool {
        let index = self.code.partition_point(|span| span.end <= at);
        self.code.get(index).is_some_and(|span| span.start <= at)
    }

    /// The item whose line has this place in its text.
    fn item(&self, at: usize) -> Option<usize> {
        let index = self.lines.partition_point(|line| line.text <= at);
        self.lines[index.checked_sub(1)?].item
    }
}

/// An item that the line at hand can be in, in the staged text.
struct Open<'a> {
    words: &'a str,
    content: usize,
    offset: usize,
    written: bool,
    /// The same item in the two documents.
    items: [Option<usize>; 2],
}

/// Where a line of the staged text comes from.
pub(super) struct Origin {
    /// Which of the two documents has its text.
    pub document: usize,
    /// Where the text starts in that document.
    pub text: usize,
    /// A place in the same line of the other document, if it has the line too.
    pub also: Option<usize>,
    /// Whether the staged line differs from it.
    pub touched: bool,
    /// Whether someone chose its indentation, which then stays as it is.
    pub chosen: bool,
    /// Whether to write the indentation again even if it stays the same.
    pub whole: bool,
}

/// The indentation to write again, so that each line has the owner that it has
/// in the document it comes from. Only written numbers differ in width.
pub(super) fn align(
    staged: &str,
    documents: [&Nesting<'_>; 2],
    mut origin: impl FnMut(Range<usize>, usize) -> Origin,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut open: Vec<Open<'_>> = Vec::new();
    let mut end = 0;
    for text in staged.split_inclusive('\n') {
        let start = end;
        end += text.len();
        let space = indentation(text);
        let at = start + space.len();
        let from = origin(start..end, at);
        let document = documents[from.document];
        let Some(mut column) = line_column(text) else {
            if !document.in_code(from.text) {
                open.clear();
            }
            continue;
        };
        if from.whole {
            edits.push((start..at, space.to_owned()));
        }
        let Some(line) = document.line(from.text) else {
            continue;
        };
        let owners = &document.owners;
        let chain = || std::iter::successors(line.owner, |&index| owners[index].parent);

        // The nearest item that it is in, and that is here as well, tells how
        // deep it is. Without one it is as deep as it was. An item that only the
        // other document is known to have is the same when it says the same.
        let same = |item: &Open, index: usize| match item.items[from.document] {
            Some(known) => known == index,
            None => !item.words.is_empty() && item.words == owners[index].words,
        };
        let here = chain().find_map(|index| {
            let depth = open.iter().rposition(|item| same(item, index))?;
            Some((depth, owners[index].depth))
        });
        let (here, there) = here.unwrap_or((0, 0));
        let depth = line.owner.map_or(0, |owner| owners[owner].depth + 1) + here - there;
        // An owner that is not here leaves the line to the one above it.
        let depth = depth.min(open.len());
        if !from.chosen && !space.contains('\t') {
            // The nearest owner with an item at its own level tells the column.
            // At another level it is not the owner, or someone chose that for
            // the item and not for this line, which then stays in what is above.
            let aligned = chain().find_map(|index| {
                let owner = &owners[index];
                let item = open[..depth].get(owner.depth)?;
                let written = if same(item, index) {
                    item.written || owner.written
                } else {
                    item.written && owner.written
                };
                (written && item.offset == owner.offset)
                    .then(|| line.column + item.content - owner.content)
            });
            if let Some(aligned) = aligned.filter(|&aligned| aligned != column) {
                edits.pop_if(|_| from.whole);
                edits.push((start..at, " ".repeat(aligned)));
                column = aligned;
            }
        }
        let depth = open.partition_point(|item| item.content <= column);
        open.truncate(depth);
        let item = if from.touched {
            let lead = crate::parse(&staged[at..end]);
            let item = lead.blocks().find(|node| is_item(node.kind()));
            item.map(|node| {
                (
                    content_column(node),
                    node.child(Kind::LiteralNumber).is_some(),
                )
            })
        } else {
            line.item.map(|item| {
                let item = &owners[item];
                (item.content - line.column, item.written)
            })
        };
        if let Some((width, written)) = item {
            let mut items = [None; 2];
            items[from.document] = line.item;
            let other = 1 - from.document;
            items[other] = from.also.and_then(|at| documents[other].item(at));
            open.push(Open {
                words: words(&staged[at..end]),
                content: column + width,
                offset: column - open.last().map_or(0, |item| item.content),
                written,
                items,
            });
        }
    }
    edits
}
