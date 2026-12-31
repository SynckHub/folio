use super::{Block, Change, ChangeKind, common_prefix, common_suffix, same};
use crate::{Kind, Node, RunKind};
use similar::{Algorithm, DiffTag, DiffableStr, capture_diff_slices};
use std::borrow::Cow;
use std::ops::Range;

struct Piece {
    source: Range<usize>,
    visible: Range<usize>,
}

pub(super) struct Projection {
    text: String,
    pieces: Vec<Piece>,
    numbers: Vec<Range<usize>>,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd, Hash)]
struct Word<'a> {
    text: &'a str,
    number: bool,
}

impl<'a> Word<'a> {
    fn text(text: &'a str) -> Self {
        Self {
            text,
            number: false,
        }
    }
}

/// Words, punctuation and runs of whitespace. Together they spell `text`.
pub fn split_words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start = 0;
    let mut whitespace = None;
    for word in text.tokenize_unicode_words() {
        if word.chars().all(char::is_whitespace) {
            whitespace.get_or_insert(start);
        } else {
            if let Some(begin) = whitespace.take() {
                words.push(&text[begin..start]);
            }
            words.push(word);
        }
        start += word.len();
    }
    if let Some(begin) = whitespace {
        words.push(&text[begin..]);
    }
    words
}

/// Ranges of equal words in both versions, in order.
pub fn match_words(old: &[&str], new: &[&str]) -> Vec<(Range<usize>, Range<usize>)> {
    let old: Vec<_> = old.iter().copied().map(Word::text).collect();
    let new: Vec<_> = new.iter().copied().map(Word::text).collect();
    matching_words(&old, &new)
}

impl Projection {
    pub(super) fn new(source: &str, node: Node<'_>, body: &Range<usize>) -> Self {
        let mut projection = Self {
            text: String::new(),
            pieces: Vec::new(),
            numbers: Vec::new(),
        };
        let mut numbers = node
            .descendants()
            .filter(|child| child.kind() == Kind::LiteralNumber)
            .map(Node::span)
            .peekable();
        let mut boundaries = node
            .descendants()
            .filter(|child| matches!(child.kind(), Kind::Cell | Kind::HeaderCell | Kind::Caption))
            .map(|child| child.span().start)
            .peekable();
        let mut previous = body.start;
        for run in node.visible_runs_before(body.end) {
            if run.kind == RunKind::Hidden || run.source.start >= body.end {
                continue;
            }
            let start = run.source.start;
            let end = run.source.end.min(body.end);
            let mut cell_boundary = false;
            while boundaries.peek().is_some_and(|&offset| offset <= start) {
                cell_boundary |= boundaries.next().unwrap() >= previous;
            }
            if !projection.text.is_empty() {
                let gap = &source[previous..start];
                if let Some(lf) = gap.rfind('\n') {
                    let cr = usize::from(gap[..lf].ends_with('\r'));
                    projection.push("\n", previous + lf - cr..previous + lf + 1);
                } else if cell_boundary {
                    projection.push(" ", start..start);
                }
            }

            let visible = projection.text.len();
            if run.kind == RunKind::Break {
                projection.push("\n", start..end);
            } else {
                projection.push_source(source, start..end);
            }
            if numbers.peek().is_some_and(|number| *number == run.source) {
                projection.numbers.push(visible..projection.text.len());
                numbers.next();
            }
            previous = end;
        }
        projection
    }

    fn push(&mut self, text: &str, source: Range<usize>) {
        if !text.is_empty() {
            let start = self.text.len();
            self.text.push_str(text);
            self.pieces.push(Piece {
                source,
                visible: start..self.text.len(),
            });
        }
    }

    fn push_source(&mut self, source: &str, span: Range<usize>) {
        let mut start = span.start;
        for (offset, _) in source[span.clone()].match_indices("\r\n") {
            let cr = span.start + offset;
            self.push(&source[start..cr], start..cr);
            self.push("\n", cr..cr + 2);
            start = cr + 2;
        }
        self.push(&source[start..span.end], start..span.end);
    }

    pub(super) fn without_numbers(&self) -> Cow<'_, str> {
        if self.numbers.is_empty() {
            return Cow::Borrowed(&self.text);
        }
        let mut text = String::new();
        let mut previous = 0;
        for number in &self.numbers {
            text.push_str(&self.text[previous..number.start]);
            previous = number.end;
        }
        text.push_str(&self.text[previous..]);
        Cow::Owned(text)
    }

    fn words(&self) -> Vec<Word<'_>> {
        fn push_words<'a>(words: &mut Vec<Word<'a>>, text: &'a str) {
            words.extend(split_words(text).into_iter().map(Word::text));
        }

        let mut words = Vec::new();
        let mut previous = 0;
        for number in &self.numbers {
            push_words(&mut words, &self.text[previous..number.start]);
            words.push(Word {
                text: &self.text[number.clone()],
                number: true,
            });
            previous = number.end;
        }
        push_words(&mut words, &self.text[previous..]);
        words
    }

    fn source_span(&self, visible: Range<usize>) -> Range<usize> {
        let first = &self.pieces[self
            .pieces
            .partition_point(|p| p.visible.end <= visible.start)];
        let last = &self.pieces[self.pieces.partition_point(|p| p.visible.end < visible.end)];
        let start =
            first.source.start + (visible.start - first.visible.start).min(first.source.len());
        let end = last.source.end - (last.visible.end - visible.end).min(last.source.len());
        start..end
    }

    fn visible_span(&self, source: Range<usize>) -> Range<usize> {
        let offset = |source: usize| {
            let i = self.pieces.partition_point(|p| p.source.end <= source);
            self.pieces.get(i).map_or(self.text.len(), |piece| {
                piece.visible.start
                    + source
                        .saturating_sub(piece.source.start)
                        .min(piece.visible.len())
            })
        };
        offset(source.start)..offset(source.end)
    }

    fn word_spans(&self, words: &[Word<'_>]) -> Vec<Range<usize>> {
        let mut visible = 0;
        words
            .iter()
            .map(|word| {
                let start = visible;
                visible += word.text.len();
                self.source_span(start..visible)
            })
            .collect()
    }
}

struct Segment {
    old: Range<usize>,
    new: Range<usize>,
    changed: bool,
}

#[derive(Default)]
struct Segments(Vec<Segment>);

struct WordDiff<'a> {
    source: &'a str,
    spans: Vec<Range<usize>>,
    body: &'a Range<usize>,
    previous: usize,
}

impl<'a> WordDiff<'a> {
    fn new(source: &'a str, spans: Vec<Range<usize>>, body: &'a Range<usize>) -> Self {
        Self {
            source,
            spans,
            body,
            previous: 0,
        }
    }

    fn gap(&self, next: usize) -> Range<usize> {
        let start = self
            .previous
            .checked_sub(1)
            .map_or(self.body.start, |i| self.spans[i].end);
        let end = self
            .spans
            .get(next)
            .map_or(self.body.end, |span| span.start);
        start..end
    }

    fn gap_edges(&self, next: usize, gap: &Range<usize>) -> (usize, usize) {
        if self.previous == next {
            return (gap.end, gap.start);
        }
        (self.spans[self.previous].start, self.spans[next - 1].end)
    }
}

impl Segments {
    fn push(&mut self, old: Range<usize>, new: Range<usize>, changed: bool) {
        if !old.is_empty() || !new.is_empty() {
            self.0.push(Segment { old, new, changed });
        }
    }

    fn gap(&mut self, old: &WordDiff<'_>, a: usize, new: &WordDiff<'_>, b: usize) {
        let mut left = old.gap(a);
        let mut right = new.gap(b);
        if same(&old.source[left.clone()], &new.source[right.clone()]) {
            self.push(left, right, false);
            return;
        }

        // Match unchanged syntax before and after the changed visible words.
        // Leave the words themselves intact, even when they share a prefix.
        let (prefix_a, suffix_a) = old.gap_edges(a, &left);
        let (prefix_b, suffix_b) = new.gap_edges(b, &right);
        let (x, y) = common_prefix(
            &old.source[left.start..prefix_a],
            &new.source[right.start..prefix_b],
        );
        self.push(
            left.start..left.start + x,
            right.start..right.start + y,
            false,
        );
        left.start += x;
        right.start += y;
        let (x, y) = common_suffix(
            &old.source[suffix_a.max(left.start)..left.end],
            &new.source[suffix_b.max(right.start)..right.end],
        );
        let suffix_a = left.end - x..left.end;
        let suffix_b = right.end - y..right.end;
        left.end -= x;
        right.end -= y;
        self.push(left, right, true);
        self.push(suffix_a, suffix_b, false);
    }

    /// The segments that consume any bytes of the span, including insertions
    /// into its interior. Segment boundaries pair positions in both sources.
    fn overlapping(&self, span: &Range<usize>, old: bool) -> Range<usize> {
        let start = self.0.partition_point(|s| {
            let range = if old { &s.old } else { &s.new };
            range.end <= span.start
        });
        let end = self.0.partition_point(|s| {
            let range = if old { &s.old } else { &s.new };
            range.start < span.end
        });
        start..end.max(start)
    }

    fn source_spans(&self, group: Range<usize>) -> (Range<usize>, Range<usize>) {
        let first = &self.0[group.start];
        let last = &self.0[group.end - 1];
        (first.old.start..last.old.end, first.new.start..last.new.end)
    }

    fn markup_groups(&self, block: &Block<'_>, old: bool, joins: &mut [usize], changed: &[usize]) {
        let touches = |span| {
            let indices = self.overlapping(&span, old);
            changed[indices.end] != changed[indices.start]
        };
        for node in block.nodes() {
            let span = node.span();
            let join = match node.kind() {
                Kind::Bold
                | Kind::Italic
                | Kind::Underline
                | Kind::Strike
                | Kind::Superscript
                | Kind::Subscript
                | Kind::Highlight
                | Kind::Styled
                | Kind::Code => {
                    let mut children = node.children();
                    let opening = children.next().unwrap().span();
                    let closing = children.last().unwrap().span();
                    touches(opening) || touches(closing)
                }
                Kind::Link | Kind::CrossReference => {
                    if let Some(label) = node.child(Kind::LinkText) {
                        let label = label.span();
                        touches(span.start..label.start) || touches(label.end..span.end)
                    } else {
                        touches(span.clone())
                    }
                }
                Kind::CodeFence => {
                    if let Some(text) = node.child(Kind::CodeText) {
                        let text = text.span();
                        touches(span.start..text.start) || touches(text.end..span.end)
                    } else {
                        touches(span.clone())
                    }
                }
                Kind::Attributes
                | Kind::Escape
                | Kind::Field
                | Kind::Formula
                | Kind::RecordValue
                | Kind::Repeat
                | Kind::Box
                | Kind::BlockEnd
                | Kind::Autolink
                | Kind::Footnote
                | Kind::Picture
                | Kind::Figure => touches(span.clone()),
                _ => false,
            };
            if join {
                let group = self.overlapping(&span, old);
                joins[group.start] = joins[group.start].max(group.end);
            }
        }
    }

    fn edits(
        &self,
        old_source: &str,
        old: &Block<'_>,
        new_source: &str,
        new: &Block<'_>,
    ) -> Vec<Range<usize>> {
        let count = self.0.len();
        let mut joins = vec![0; count];
        let mut changed = Vec::with_capacity(count + 1);
        changed.push(0);
        for segment in &self.0 {
            changed.push(changed.last().unwrap() + usize::from(segment.changed));
        }
        self.markup_groups(old, true, &mut joins, &changed);
        self.markup_groups(new, false, &mut joins, &changed);

        let mut groups: Vec<Range<usize>> = Vec::new();
        let mut start = 0;
        while start < count {
            let mut end = start + 1;
            let mut i = start;
            while i < end {
                end = end.max(joins[i]);
                i += 1;
            }
            if changed[end] != changed[start] {
                if let Some(prev) = groups.last_mut() {
                    let a = self.0[prev.end - 1].old.end..self.0[start].old.start;
                    let b = self.0[prev.end - 1].new.end..self.0[start].new.start;
                    if prev.end == start || (&old_source[a] == " " && &new_source[b] == " ") {
                        prev.end = end;
                        start = end;
                        continue;
                    }
                }
                groups.push(start..end);
            }
            start = end;
        }
        groups
    }
}

// A repeated word can belong to either side of a pure insertion or deletion.
// Prefer keeping complete sentences when shifting that boundary costs no words.
fn sentence_shift(words: &[Word<'_>], gap: Range<usize>, left: usize, right: usize) -> isize {
    let terminal = |word: Word<'_>| matches!(word.text, "." | "?" | "!" | "。" | "？" | "！");
    if !words[gap.clone()].iter().copied().any(terminal) {
        return 0;
    }
    let boundary = |index: usize| {
        index == 0
            || index == words.len()
            || words[..index]
                .iter()
                .rev()
                .find(|word| !word.text.chars().all(char::is_whitespace))
                .is_some_and(|&word| terminal(word))
    };
    let score = |start, end| u8::from(boundary(start)) + u8::from(boundary(end));
    let mut best = score(gap.start, gap.end);
    let mut shift = 0;
    for distance in 1..=left {
        if words[gap.start - distance] != words[gap.end - distance] || best == 2 {
            break;
        }
        let candidate = score(gap.start - distance, gap.end - distance);
        if candidate > best {
            best = candidate;
            shift = -(distance as isize);
        }
    }
    for distance in 0..right {
        if words[gap.start + distance] != words[gap.end + distance] || best == 2 {
            break;
        }
        let candidate = score(gap.start + distance + 1, gap.end + distance + 1);
        if candidate > best {
            best = candidate;
            shift = (distance + 1) as isize;
        }
    }
    shift
}

/// Equal ranges, with an empty range at each end.
fn matching_words(
    old_words: &[Word<'_>],
    new_words: &[Word<'_>],
) -> Vec<(Range<usize>, Range<usize>)> {
    let mut matches = vec![(0..0, 0..0)];
    matches.extend(
        capture_diff_slices(Algorithm::Myers, old_words, new_words)
            .into_iter()
            .filter_map(|op| {
                let (tag, old, new) = op.as_tag_tuple();
                (tag == DiffTag::Equal).then_some((old, new))
            }),
    );
    matches.push((
        old_words.len()..old_words.len(),
        new_words.len()..new_words.len(),
    ));
    for i in 1..matches.len() {
        let (left, right) = matches.split_at_mut(i);
        let (a, b) = &mut left[i - 1];
        let (c, d) = &mut right[0];
        let shift = match (a.end == c.start, b.end == d.start) {
            (false, true) => sentence_shift(old_words, a.end..c.start, a.len(), c.len()),
            (true, false) => sentence_shift(new_words, b.end..d.start, b.len(), d.len()),
            _ => 0,
        };
        a.end = a.end.checked_add_signed(shift).unwrap();
        b.end = b.end.checked_add_signed(shift).unwrap();
        c.start = c.start.checked_add_signed(shift).unwrap();
        d.start = d.start.checked_add_signed(shift).unwrap();
    }
    matches
}

pub(super) fn compare_block(
    old_source: &str,
    old: &Block<'_>,
    new_source: &str,
    new: &Block<'_>,
    changes: &mut Vec<Change>,
) {
    let push = |changes: &mut Vec<Change>, a: Range<usize>, b: Range<usize>| {
        let old_visible = old.projection.visible_span(a.clone());
        let new_visible = new.projection.visible_span(b.clone());
        let kind = if old.projection.text[old_visible.clone()]
            == new.projection.text[new_visible.clone()]
        {
            ChangeKind::Format
        } else if old.projection.numbers.contains(&old_visible)
            && new.projection.numbers.contains(&new_visible)
        {
            ChangeKind::Renumber
        } else if a.is_empty() {
            ChangeKind::Insert
        } else if b.is_empty() {
            ChangeKind::Delete
        } else {
            ChangeKind::Replace
        };
        changes.push(Change {
            old: a,
            new: b,
            kind,
        });
    };

    if old.node.kind() != new.node.kind() {
        push(changes, old.body.clone(), new.body.clone());
        return;
    }

    let old_words = old.projection.words();
    let new_words = new.projection.words();
    let matches = matching_words(&old_words, &new_words);

    let mut left = WordDiff::new(old_source, old.projection.word_spans(&old_words), &old.body);
    let mut right = WordDiff::new(new_source, new.projection.word_spans(&new_words), &new.body);
    let mut segments = Segments::default();
    for (old, new) in matches {
        for (a, b) in old.zip(new) {
            segments.gap(&left, a, &right, b);
            let from = left.spans[a].clone();
            let to = right.spans[b].clone();
            let changed = !same(&old_source[from.clone()], &new_source[to.clone()]);
            segments.push(from, to, changed);
            left.previous = a + 1;
            right.previous = b + 1;
        }
    }
    segments.gap(&left, old_words.len(), &right, new_words.len());
    for group in segments.edits(old_source, old, new_source, new) {
        let (a, b) = segments.source_spans(group);
        push(changes, a, b);
    }
}
