use std::ops::Range;

use crate::buffer::{Anchor, Point};
use gpui_kit::Context;
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Editor,
    document::{Ending, raw_lines},
};

pub struct CommentMark {
    pub id: String,
    pub range: Range<Anchor>,
    pub resolved: bool,
    pub point: bool,
}

impl Editor {
    pub fn set_comments(&mut self, marks: Vec<CommentMark>, cx: &mut Context<Self>) {
        self.comments = marks;
        cx.notify();
    }

    pub fn add_comment(&mut self, mark: CommentMark, cx: &mut Context<Self>) {
        self.comments.push(mark);
        cx.notify();
    }

    pub fn update_comment(&mut self, id: &str, resolved: Option<bool>, cx: &mut Context<Self>) {
        if let Some(resolved) = resolved {
            if let Some(mark) = self.comments.iter_mut().find(|mark| mark.id == id) {
                mark.resolved = resolved;
            }
        } else {
            self.comments.retain(|mark| mark.id != id);
        }
        cx.notify();
    }

    pub fn move_comment(&mut self, id: &str, range: Range<usize>, cx: &mut Context<Self>) {
        let old = self.comments.iter().position(|mark| mark.id == id);
        if let Some(at) = old {
            let resolved = self.comments[at].resolved;
            self.comments[at] = self.comment_mark(id.to_owned(), range, resolved);
            cx.notify();
        }
    }

    pub fn set_active_comment(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.active_comment != id {
            self.active_comment = id;
            cx.notify();
        }
    }

    pub fn comment_range(&self, id: &str) -> Option<Range<usize>> {
        self.comments
            .iter()
            .find(|mark| mark.id == id)
            .and_then(|mark| self.comment_offsets(mark))
    }

    pub fn comment_ranges(&self) -> impl Iterator<Item = (&str, Range<usize>)> {
        self.comments
            .iter()
            .filter_map(|mark| Some((mark.id.as_str(), self.comment_offsets(mark)?)))
    }

    fn comment_offsets(&self, mark: &CommentMark) -> Option<Range<usize>> {
        let start = mark.range.start.to_offset(&self.document.buffer);
        let end = mark.range.end.to_offset(&self.document.buffer);
        (start < end || (mark.point && start == end)).then_some(start..end)
    }

    pub fn comment_at_selection(&self) -> Option<&str> {
        let selection = self.document.primary();
        let contains = |mark: &&CommentMark| {
            self.comment_offsets(mark).is_some_and(|range| {
                range == selection.range()
                    || range.contains(&selection.head)
                    || (!selection.range().is_empty()
                        && selection.range().start >= range.start
                        && selection.range().end <= range.end)
            })
        };
        self.comments
            .iter()
            .filter(contains)
            .min_by_key(|mark| {
                let exact = self.comment_offsets(mark) == Some(selection.range());
                (
                    !exact,
                    Some(mark.id.as_str()) != self.active_comment.as_deref(),
                    mark.resolved,
                )
            })
            .map(|mark| mark.id.as_str())
    }

    pub(super) fn comment_highlights(&self) -> Vec<(Range<usize>, bool)> {
        let mut ranges: Vec<_> = self
            .comments
            .iter()
            .filter(|mark| !mark.resolved)
            .filter_map(|mark| {
                Some((
                    self.comment_offsets(mark)?,
                    Some(mark.id.as_str()) == self.active_comment.as_deref(),
                ))
            })
            .collect();
        ranges.sort_by_key(|(_, active)| *active);
        ranges
    }

    pub fn comment_selection(&self) -> Option<Range<usize>> {
        let selection = self.document.primary();
        let range = selection.range();
        if !range.is_empty() {
            return Some(range);
        }
        let buffer = &self.document.buffer;
        let point = buffer.offset_to_point(selection.head);
        let start = buffer.point_to_offset(Point::new(point.row, 0));
        let end = buffer.point_to_offset(Point::new(point.row, buffer.line_len(point.row)));
        let line: String = buffer.text_for_range(start..end).collect();
        let caret = selection.head - start;
        line.unicode_word_indices()
            .find(|(at, word)| (*at..=*at + word.len()).contains(&caret))
            .map(|(at, word)| start + at..start + at + word.len())
    }

    pub fn comment_mark(&self, id: String, range: Range<usize>, resolved: bool) -> CommentMark {
        let start = self.snapshot().anchor_after(range.start);
        let point = range.is_empty();
        let end = if point {
            start
        } else {
            self.snapshot().anchor_before(range.end)
        };
        CommentMark {
            id,
            range: start..end,
            resolved,
            point,
        }
    }

    /// Convert between real UTF-8 bytes and the editor's LF-only rope.
    /// The caller supplies the same bytes from which the editor was read.
    pub fn source_offsets<'a>(&'a self, raw: &'a str) -> SourceOffsets<'a> {
        let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        SourceOffsets {
            editor: self,
            lines: raw_lines(source),
            bom: raw.len() - source.len(),
            source,
        }
    }
}

pub struct SourceOffsets<'a> {
    editor: &'a Editor,
    lines: Vec<(usize, Ending)>,
    bom: usize,
    source: &'a str,
}

impl SourceOffsets<'_> {
    pub fn to_buffer(&self, offset: usize) -> Option<usize> {
        let offset = offset.saturating_sub(self.bom);
        if !self.source.is_char_boundary(offset) {
            return None;
        }
        let row = self.lines.partition_point(|(start, _)| *start <= offset) - 1;
        let buffer = &self.editor.document.buffer;
        let column = ((offset - self.lines[row].0) as u32).min(buffer.line_len(row as u32));
        Some(buffer.point_to_offset(Point::new(row as u32, column)))
    }

    pub fn to_source(&self, offset: usize) -> usize {
        let point = self.editor.snapshot().offset_to_point(offset);
        self.bom + self.lines[point.row as usize].0 + point.column as usize
    }
}
