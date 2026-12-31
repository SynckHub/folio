use std::{
    collections::{HashMap, VecDeque},
    fmt::Write as _,
    ops::Range,
};

use folio_package::{Comment, CommentThread};

use crate::package::{Escaped, WORD};

pub(crate) const EXTENDED_REL: &str =
    "http://schemas.microsoft.com/office/2011/relationships/commentsExtended";
pub(crate) const EXTENDED_NS: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
pub(crate) const PARAGRAPH_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

#[derive(Default)]
pub(crate) struct ExportComments<'a> {
    comments: Vec<(&'a Comment, Option<usize>)>,
    boundaries: Boundaries,
    notes: HashMap<usize, Boundaries>,
}

#[derive(Default)]
pub(crate) struct Boundaries(VecDeque<(usize, usize, Edge)>);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Edge {
    End,
    Point,
    Start,
}

impl<'a> ExportComments<'a> {
    pub fn begin(&mut self, source: &str, threads: &'a [CommentThread], notes: &[Range<usize>]) {
        let mut boundaries = Vec::new();
        let mut note_boundaries = HashMap::<usize, Vec<_>>::new();
        for thread in threads
            .iter()
            .filter(|thread| thread.shared && !thread.resolved)
        {
            let Some(range) = thread.anchor.resolve(source) else {
                continue;
            };
            let Some((comment, replies)) = thread.comments.split_first() else {
                continue;
            };
            let id = self.comments.len();
            self.comments.push((comment, None));
            self.comments
                .extend(replies.iter().map(|reply| (reply, Some(id))));
            let boundaries = notes
                .iter()
                .find(|note| range.start >= note.start && range.end <= note.end)
                .map_or(&mut boundaries, |note| {
                    note_boundaries.entry(note.start).or_default()
                });
            if range.is_empty() {
                boundaries.push((range.start, id, Edge::Point));
            } else {
                boundaries.push((range.start, id, Edge::Start));
                boundaries.push((range.end, id, Edge::End));
            }
        }
        let sorted = |mut boundaries: Vec<(usize, usize, Edge)>| {
            boundaries.sort_unstable_by_key(|&(offset, id, edge)| (offset, edge, id));
            Boundaries(boundaries.into())
        };
        self.boundaries = sorted(boundaries);
        self.notes = note_boundaries
            .into_iter()
            .map(|(start, boundaries)| (start, sorted(boundaries)))
            .collect();
    }

    pub fn enter_note(&mut self, start: usize) -> Boundaries {
        std::mem::replace(
            &mut self.boundaries,
            self.notes.remove(&start).unwrap_or_default(),
        )
    }

    pub fn leave_note(&mut self, out: &mut String, previous: Boundaries) {
        self.place(out, usize::MAX);
        self.boundaries = previous;
    }

    /// Leaves out those of the body, until they are put back.
    pub fn set_aside(&mut self) -> Boundaries {
        std::mem::take(&mut self.boundaries)
    }

    pub fn put_back(&mut self, boundaries: Boundaries) {
        self.boundaries = boundaries;
    }

    pub fn next(&self) -> Option<usize> {
        self.boundaries.0.front().map(|&(offset, _, _)| offset)
    }

    pub fn place(&mut self, out: &mut String, through: usize) {
        while let Some((_, id, edge)) = self.boundaries.0.pop_front_if(|entry| entry.0 <= through) {
            if matches!(edge, Edge::Start | Edge::Point) {
                write!(out, r#"<w:commentRangeStart w:id="{id}"/>"#).unwrap();
            }
            if matches!(edge, Edge::End | Edge::Point) {
                write!(out, r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#).unwrap();
            }
        }
    }

    /// The rest of a range may be in syntax with no Word representation.
    pub fn finish_part(&mut self, body: &mut String, start: usize) {
        if self.boundaries.0.is_empty() {
            return;
        }
        let mut markers = String::new();
        self.place(&mut markers, usize::MAX);
        if let Some(end) = body[start..].rfind("</w:p>") {
            body.insert_str(start + end, &markers);
        } else {
            write!(body, "<w:p>{markers}</w:p>").unwrap();
        }
    }

    pub fn parts(&self) -> Option<(String, Option<String>)> {
        if self.comments.is_empty() {
            return None;
        }
        let threaded = self.comments.iter().any(|(_, parent)| parent.is_some());
        let mut comments = if threaded {
            format!(
                r#"<w:comments xmlns:w="{WORD}" xmlns:w14="{PARAGRAPH_NS}" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="w14">"#
            )
        } else {
            format!(r#"<w:comments xmlns:w="{WORD}">"#)
        };
        let mut extended =
            threaded.then(|| format!(r#"<w15:commentsEx xmlns:w15="{EXTENDED_NS}">"#));
        for (id, (comment, parent)) in self.comments.iter().enumerate() {
            write!(
                comments,
                r#"<w:comment w:id="{id}" w:author="{}" w:date="{}">"#,
                Escaped(&comment.author),
                Escaped(&comment.created)
            )
            .unwrap();
            let mut lines = comment.text.split('\n').peekable();
            while let Some(line) = lines.next() {
                if lines.peek().is_none() {
                    if threaded {
                        write!(comments, r#"<w:p w14:paraId="{:08X}">"#, id + 1).unwrap();
                    } else {
                        comments.push_str("<w:p>");
                    }
                    comment_line(&mut comments, line);
                    break;
                }
                comments.push_str("<w:p>");
                comment_line(&mut comments, line);
            }
            comments.push_str("</w:comment>");
            if let Some(extended) = &mut extended {
                write!(
                    extended,
                    r#"<w15:commentEx w15:paraId="{:08X}" w15:done="0""#,
                    id + 1
                )
                .unwrap();
                if let Some(parent) = parent {
                    write!(extended, r#" w15:paraIdParent="{:08X}""#, parent + 1).unwrap();
                }
                extended.push_str("/>");
            }
        }
        comments.push_str("</w:comments>");
        if let Some(extended) = &mut extended {
            extended.push_str("</w15:commentsEx>");
        }
        Some((comments, extended))
    }
}

fn comment_line(out: &mut String, line: &str) {
    out.push_str("<w:r>");
    for (index, text) in line.split('\t').enumerate() {
        if index != 0 {
            out.push_str("<w:tab/>");
        }
        write!(out, r#"<w:t xml:space="preserve">{}</w:t>"#, Escaped(text)).unwrap();
    }
    out.push_str("</w:r></w:p>");
}
