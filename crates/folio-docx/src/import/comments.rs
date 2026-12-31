use std::{collections::HashMap, ops::Range};

use folio_format::{Kind, RunKind, parse};
use folio_package::{Comment, CommentAnchor, CommentThread};
use roxmltree::Document;

use super::{
    XmlNode, accepted, attr, children, named,
    text::{Context, Inline, push_text},
};
use crate::{
    DocxError,
    comments::{EXTENDED_NS, PARAGRAPH_NS},
};

/// The time of what has none.
pub(super) const UNDATED: &str = "1970-01-01T00:00:00Z";

#[derive(Clone, Copy)]
pub(super) enum Edge {
    Start,
    End,
    Reference,
}

#[derive(Clone)]
pub(super) struct Marker {
    pub id: String,
    pub edge: Edge,
}

#[derive(Default)]
pub(super) struct Endpoints {
    start: Option<usize>,
    end: Option<usize>,
    reference: Option<usize>,
}

pub(super) type Positions = HashMap<String, Endpoints>;

pub(super) struct Capture {
    events: Vec<(usize, Marker)>,
    plain: String,
}

impl Capture {
    pub fn from_items(items: &[Inline]) -> Option<(Vec<Inline>, Self)> {
        if !items.iter().any(contains_marker) {
            return None;
        }
        let mut events = Vec::new();
        let mut plain = String::new();
        let items = extract(items, &mut plain, &mut events);
        Some((items, Self { events, plain }))
    }

    /// The text converter can insert escaping and style marks, and trim spaces.
    /// Walk its visible source runs once to map the Word character boundaries.
    pub fn positions(self, source: &str, context: Context, base: usize, positions: &mut Positions) {
        for (offset, marker) in self.map(source, context) {
            record(positions, marker, base + offset);
        }
    }

    pub fn map(self, source: &str, context: Context) -> Vec<(usize, Marker)> {
        let (prefix, suffix) = match context {
            Context::Cell => ("| ", " |"),
            Context::Heading => ("# ", ""),
            Context::Item => ("1. ", ""),
            Context::Note => ("x", ""),
            _ => ("", ""),
        };
        let scaffold = format!("{prefix}{source}{suffix}");
        let limit = prefix.len()..prefix.len() + source.len();
        let parsed = parse(&scaffold);
        let mut output = parsed
            .blocks()
            .flat_map(|node| {
                match context {
                    Context::Note => node
                        .descendants()
                        .find(|node| node.kind() == Kind::Footnote),
                    _ => Some(node),
                }
                .map_or(Vec::new(), |node| match context {
                    Context::Note => node.note_runs(),
                    _ => node.visible_runs(),
                })
            })
            .filter(|run| matches!(run.kind, RunKind::Visible(_)))
            .filter_map(|run| {
                let range = run.source.start.max(limit.start)..run.source.end.min(limit.end);
                (!range.is_empty()).then_some(range)
            })
            .flat_map(|range| {
                let base = range.start - prefix.len();
                scaffold[range]
                    .char_indices()
                    .map(move |(at, ch)| (base + at, ch))
            })
            .peekable();
        let mut input = self.plain.char_indices().peekable();
        let mut events = self.events.into_iter().peekable();
        let mut mapped = Vec::new();
        let mut before = None;
        loop {
            let at = input.peek().map_or(self.plain.len(), |&(at, _)| at);
            let mut here = Vec::new();
            while events.peek().is_some_and(|(offset, _)| *offset == at) {
                here.push(events.next().unwrap().1);
            }
            if here.is_empty() && events.peek().is_none() {
                break;
            }
            let next = if let Some((_, expected)) = input.next() {
                while output
                    .peek()
                    .is_some_and(|&(_, ch)| ch != expected && ch.is_whitespace())
                {
                    output.next();
                }
                match output.peek().copied() {
                    Some((offset, ch)) if ch == expected => {
                        output.next();
                        Some((offset, ch))
                    }
                    _ if expected.is_whitespace() => None,
                    _ => return Vec::new(),
                }
            } else {
                None
            };
            for marker in here {
                let after = next
                    .map(|(at, _)| at)
                    .or_else(|| output.peek().map(|&(at, _)| at));
                let at = match marker.edge {
                    Edge::End => before.or(after),
                    Edge::Start | Edge::Reference => after.or(before),
                }
                .unwrap_or(0);
                mapped.push((at, marker));
            }
            if let Some((offset, ch)) = next {
                before = Some(offset + ch.len_utf8());
            }
        }
        mapped
    }

    pub fn object(self, range: Range<usize>, positions: &mut Positions) {
        for (offset, marker) in self.events {
            let at = if offset == 0 && !matches!(marker.edge, Edge::End) {
                range.start
            } else {
                range.end
            };
            record(positions, marker, at);
        }
    }
}

/// Move every position to where it is after `change`.
pub(super) fn relocate(
    positions: &mut Positions,
    leading: usize,
    change: &folio_format::commands::Change,
) {
    for endpoints in positions.values_mut() {
        for at in [
            &mut endpoints.start,
            &mut endpoints.end,
            &mut endpoints.reference,
        ]
        .into_iter()
        .flatten()
        {
            *at = change.relocate(*at + leading) - leading;
        }
    }
}

pub(super) fn record(positions: &mut Positions, marker: Marker, offset: usize) {
    let endpoints = positions.entry(marker.id).or_default();
    match marker.edge {
        Edge::Start => &mut endpoints.start,
        Edge::End => &mut endpoints.end,
        Edge::Reference => &mut endpoints.reference,
    }
    .get_or_insert(offset);
}

fn contains_marker(item: &Inline) -> bool {
    match item {
        Inline::Comment(_) => true,
        Inline::Link(items, _) => items.iter().any(contains_marker),
        Inline::Note(_, markers) => !markers.is_empty(),
        _ => false,
    }
}

fn extract(items: &[Inline], plain: &mut String, events: &mut Vec<(usize, Marker)>) -> Vec<Inline> {
    let mut clean = Vec::new();
    for item in items {
        match item {
            Inline::Comment(marker) => events.push((plain.len(), marker.clone())),
            Inline::Link(items, target) => {
                let items = extract(items, plain, events);
                clean.push(Inline::Link(items, target.clone()));
            }
            Inline::Text(text, style) => {
                plain.push_str(text);
                push_text(&mut clean, text, *style);
            }
            Inline::Break => {
                plain.push('\n');
                clean.push(item.clone());
            }
            Inline::Note(source, markers) => {
                let markers = markers.iter().cloned();
                events.extend(markers.map(|(at, marker)| (plain.len() + at, marker)));
                plain.push_str(source);
                clean.push(Inline::Note(source.clone(), Vec::new()));
            }
            _ => clean.push(item.clone()),
        }
    }
    clean
}

pub(super) fn import(
    xml: Option<&Document<'_>>,
    extended: Option<&Document<'_>>,
    source: &str,
    documents: &[Range<usize>],
    mut positions: Positions,
    leading: usize,
) -> Result<Vec<Vec<CommentThread>>, DocxError> {
    let mut threads = vec![Vec::<CommentThread>::new(); documents.len()];
    let Some(xml) = xml else {
        return Ok(threads);
    };
    let extensions: HashMap<_, _> = extended
        .into_iter()
        .flat_map(|xml| xml.root_element().children())
        .filter(|node| node.has_tag_name((EXTENDED_NS, "commentEx")))
        .filter_map(|node| {
            Some((
                node.attribute((EXTENDED_NS, "paraId"))?,
                (
                    node.attribute((EXTENDED_NS, "paraIdParent")),
                    node.attribute((EXTENDED_NS, "done")) == Some("1"),
                ),
            ))
        })
        .collect();
    let mut indices = HashMap::new();
    let mut entries = Vec::new();
    for node in children(xml.root_element(), "comment") {
        let Some(id) = attr(node, "id") else { continue };
        let paragraph = node
            .descendants()
            .filter(|&node| named(node, "p"))
            .filter_map(|node| node.attribute((PARAGRAPH_NS, "paraId")))
            .next_back();
        let (parent, resolved) = paragraph
            .and_then(|id| extensions.get(id).copied())
            .unwrap_or_default();
        let date = attr(node, "date")
            .filter(|date| chrono::DateTime::parse_from_rfc3339(date).is_ok())
            .unwrap_or(UNDATED);
        let body = node
            .descendants()
            .filter(|&node| named(node, "p") && accepted(node))
            .map(comment_paragraph)
            .collect::<Vec<_>>()
            .join("\n");
        let comment = Comment::at(
            attr(node, "author").unwrap_or_default().into(),
            date.into(),
            body,
        )?;
        if let Some(paragraph) = paragraph {
            indices.insert(paragraph, entries.len());
        }
        entries.push((id, parent, resolved, Some(comment)));
    }
    // Associate a reply with its root even when Word lists the reply first.
    let mut roots = vec![None; entries.len()];
    for index in 0..entries.len() {
        let mut current = index;
        let mut walked = Vec::new();
        let root = loop {
            if let Some(root) = roots[current] {
                break root;
            }
            // Broken references still retain their comment text as a thread.
            if walked.len() == 128 || walked.contains(&current) {
                break index;
            }
            walked.push(current);
            match entries[current].1.and_then(|parent| indices.get(parent)) {
                Some(&parent) => current = parent,
                None => break current,
            }
        };
        for index in walked {
            roots[index] = Some(root);
        }
    }
    let mut output_indices = HashMap::new();
    for (index, (id, _, resolved, comment)) in entries.iter_mut().enumerate() {
        if roots[index] == Some(index) {
            let mut document = 0;
            let anchor = positions
                .remove(*id)
                .and_then(|pos| {
                    let start = leading + pos.start.or(pos.reference).or(pos.end)?;
                    let end = pos.end.map_or(start, |end| (leading + end).max(start));
                    // One that goes on into the next document ends with its own.
                    document = documents.partition_point(|own| own.start <= start) - 1;
                    let own = &documents[document];
                    let range = start - own.start..end.min(own.end) - own.start;
                    CommentAnchor::at(&source[own.clone()], range)
                })
                .unwrap_or_else(|| CommentAnchor {
                    start: usize::MAX,
                    end: usize::MAX,
                    quote: String::new(),
                    prefix: String::new(),
                    suffix: String::new(),
                    replaced: None,
                });
            let mut thread = CommentThread::new(anchor, comment.take().unwrap())?;
            thread.shared = true;
            thread.resolved = *resolved;
            output_indices.insert(index, (document, threads[document].len()));
            threads[document].push(thread);
        }
    }
    for (index, (_, _, _, comment)) in entries.into_iter().enumerate() {
        if let (Some(comment), Some(thread)) = (
            comment,
            roots[index].and_then(|root| output_indices.get(&root)),
        ) {
            threads[thread.0][thread.1].comments.push(comment);
        }
    }
    Ok(threads)
}

fn comment_paragraph(paragraph: XmlNode<'_>) -> String {
    let mut text = String::new();
    for node in paragraph
        .descendants()
        .filter(|&node| node.is_element() && accepted(node))
    {
        if named(node, "t") {
            text.push_str(node.text().unwrap_or_default());
        } else if named(node, "tab") {
            text.push('\t');
        } else if named(node, "br") || named(node, "cr") {
            text.push('\n');
        }
    }
    text
}
