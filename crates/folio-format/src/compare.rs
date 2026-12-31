//! Word-level comparisons of two Folio source revisions, aligned line by line.

mod cache;
mod words;

use crate::commands::{Part, consequences, holds_lines, is_block, lead_end, replace_parts};
use crate::{Document, Kind, Node, Syntax};
pub use cache::ComparisonCache;
use similar::{Algorithm, DiffTag, DiffableStr, capture_diff_slices};
use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use words::Projection;
pub use words::{match_words, split_words};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Comparison {
    /// Changes in source order in both revisions. Ranges never overlap.
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub old: Range<usize>,
    pub new: Range<usize>,
    pub kind: ChangeKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeKind {
    Insert,
    Delete,
    Replace,
    /// Same visible text with different formatting or hidden source syntax.
    Format,
    /// A replacement of just a literal clause number.
    Renumber,
}

/// Compare the source revisions. LF and CRLF are equivalent in the redline.
pub fn compare(old: &Document, new: &Document) -> Comparison {
    compare_with(old, new, None)
}

fn compare_with(
    old: &Document,
    new: &Document,
    mut previous: Option<&mut ComparisonCache>,
) -> Comparison {
    if old.source() == new.source() {
        if let Some(previous) = previous {
            previous.0.clear();
        }
        return Comparison::default();
    }

    let old_blocks = blocks(old);
    let new_blocks = blocks(new);
    let old_keys: Vec<_> = old_blocks.iter().map(|block| block.key.as_str()).collect();
    let new_keys: Vec<_> = new_blocks.iter().map(|block| block.key.as_str()).collect();
    let mut pairs = Vec::new();
    let mut cached = ComparisonCache::default();
    // The most lines that can stay. Each decision about one of the others then
    // brings the versions closer, even when a clause is there twice.
    let (same, changed): (Vec<_>, Vec<_>) =
        capture_diff_slices(Algorithm::Myers, &old_keys, &new_keys)
            .into_iter()
            .partition(|op| op.tag() == DiffTag::Equal);
    // A clause with a copy that does not stay could stay in that place instead.
    // `align_gap` chooses where the lines around it are most alike.
    let loose: HashSet<_> = changed
        .iter()
        .flat_map(|op| {
            old_keys[op.old_range()]
                .iter()
                .chain(&new_keys[op.new_range()])
        })
        .collect();
    let settled = same
        .iter()
        .flat_map(|op| op.old_range().zip(op.new_range()))
        .filter(|&(line, _)| !loose.contains(&old_keys[line]));
    let ends = (old_blocks.len(), new_blocks.len());
    let mut start = (0, 0);
    for end in settled.chain([ends]) {
        let (old, new) = (start.0..end.0, start.1..end.1);
        if let Some(previous) = previous.as_deref_mut()
            && old.len() == 1
            && new.len() == 1
        {
            let pair = (old.start, new.start);
            let (before, after) = (&old_blocks[pair.0], &new_blocks[pair.1]);
            let result = previous
                .0
                .remove(&pair)
                .filter(|result| result.matches(before, after))
                .unwrap_or_else(|| {
                    let count = pairs.len();
                    align_gap(&old_keys, old, &new_keys, new, &mut pairs);
                    let paired = pairs.len() != count;
                    pairs.truncate(count);
                    cache::BlockResult::new(before, after, paired)
                });
            if result.changes.is_some() {
                pairs.push(pair);
            }
            cached.0.insert(pair, result);
        } else {
            align_gap(&old_keys, old, &new_keys, new, &mut pairs);
        }
        if end != ends {
            pairs.push(end);
        }
        start = (end.0 + 1, end.1 + 1);
    }

    let mut changes = Vec::new();
    let (mut prev_old, mut prev_new) = (0, 0);
    let (mut end_old, mut end_new) = (0, 0);
    for &(a, b) in &pairs {
        let before = &old_blocks[a];
        let after = &new_blocks[b];
        let old_gap = end_old..before.body.start;
        let new_gap = end_new..after.body.start;
        compare_gap(
            Gap::new(old, old_gap, &old_blocks[prev_old..a]),
            Gap::new(new, new_gap, &new_blocks[prev_new..b]),
            true,
            &mut changes,
        );
        if let Some(result) = cached.0.get(&(a, b)) {
            result.append_changes(before, after, &mut changes);
        } else {
            compare_block(before, after, &mut changes);
        }
        (prev_old, prev_new) = (a + 1, b + 1);
        (end_old, end_new) = (before.body.end, after.body.end);
    }
    compare_gap(
        Gap::new(old, end_old..old.source().len(), &old_blocks[prev_old..]),
        Gap::new(new, end_new..new.source().len(), &new_blocks[prev_new..]),
        false,
        &mut changes,
    );
    if let Some(previous) = previous {
        *previous = cached;
    }
    Comparison { changes }
}

/// A block, or the lead line of an item. What an item contains is compared on
/// its own, because the same clause can be in an item in one version only.
struct Block<'a> {
    node: Node<'a>,
    body: Range<usize>,
    projection: Projection,
    key: String,
}

fn compare_block(old: &Block<'_>, new: &Block<'_>, changes: &mut Vec<Change>) {
    let (a, b) = (old.node.source, new.node.source);
    if !same(&a[old.body.clone()], &b[new.body.clone()]) {
        words::compare_block(a, old, b, new, changes);
    }
}

impl<'a> Block<'a> {
    fn new(source: &'a str, node: Node<'a>) -> Self {
        let mut body = node.span();
        if holds_lines(node.kind()) {
            body.end = lead_end(node);
        }
        // The final physical terminator travels with inter-block trivia.
        if let Some(text) = source[body.clone()].strip_suffix('\n') {
            body.end = body.start + text.strip_suffix('\r').unwrap_or(text).len();
        }
        let projection = Projection::new(source, node, &body);
        let visible = projection.without_numbers();
        let text = if visible.trim().is_empty() {
            &source[body.clone()]
        } else {
            &visible
        };
        let mut key = String::new();
        for word in text.split_whitespace() {
            if !key.is_empty() {
                key.push(' ');
            }
            key.push_str(word);
        }
        Self {
            node,
            body,
            projection,
            key,
        }
    }

    /// The node and what is in it, except for the blocks that an item contains.
    fn nodes(&self) -> impl Iterator<Item = Node<'a>> + use<'a> {
        let end = self.body.end;
        std::iter::once(self.node)
            .chain(self.node.descendants())
            .take_while(move |node| node.span().start < end)
    }

    /// The syntax of [`Self::nodes`].
    fn syntax(&self) -> &'a [Syntax] {
        let end = self.body.end - self.node.base;
        let nodes = self.node.nodes;
        &nodes[..nodes.partition_point(|node| node.start < end)]
    }
}

fn blocks(document: &Document) -> Vec<Block<'_>> {
    let mut blocks = Vec::new();
    for root in document.blocks() {
        if matches!(root.kind(), Kind::Blank | Kind::Bom) {
            continue;
        }
        blocks.push(Block::new(document.source(), root));
        // Only items contain blocks that are lines of their own.
        if !holds_lines(root.kind()) {
            continue;
        }
        let mut end = root.span().start;
        for node in root.descendants() {
            let span = node.span();
            if span.start >= end && is_block(node.kind()) {
                blocks.push(Block::new(document.source(), node));
                if !holds_lines(node.kind()) {
                    end = span.end;
                }
            }
        }
    }
    blocks
}

/// Pairs of paragraphs that are the same or an edit of each other, in order.
/// Each string is the text of one paragraph.
pub fn align(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for op in capture_diff_slices(Algorithm::Patience, old, new) {
        let (tag, a, b) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            pairs.extend(a.zip(b));
        } else {
            align_gap(old, a, new, b, &mut pairs);
        }
    }
    pairs
}

/// Weighted LCS inside the gaps between the exact matches: the most equal
/// blocks first, then the most alike. Use word overlap to pair edited blocks,
/// with a threshold of half the combined words.
fn align_gap(
    old_keys: &[&str],
    old: Range<usize>,
    new_keys: &[&str],
    new: Range<usize>,
    pairs: &mut Vec<(usize, usize)>,
) {
    if old.is_empty() || new.is_empty() {
        return;
    }
    fn words(key: &str) -> Vec<&str> {
        let mut words = key.tokenize_unicode_words();
        words.retain(|word| word.chars().any(char::is_alphanumeric));
        words.sort_unstable();
        words
    }
    fn similarity(mut a: &[&str], mut b: &[&str]) -> usize {
        let size = a.len() + b.len();
        let mut common = 0;
        while let (Some((left, tail_a)), Some((right, tail_b))) = (a.split_first(), b.split_first())
        {
            match left.cmp(right) {
                std::cmp::Ordering::Less => a = tail_a,
                std::cmp::Ordering::Greater => b = tail_b,
                std::cmp::Ordering::Equal => {
                    common += 1;
                    a = tail_a;
                    b = tail_b;
                }
            }
        }
        if common > 0 && 4 * common >= size {
            200 * common / size
        } else {
            0
        }
    }

    #[derive(Clone, Copy)]
    enum Step {
        SkipOld,
        SkipNew,
        Pair,
    }
    let old_words: Vec<_> = old_keys[old.clone()].iter().map(|key| words(key)).collect();
    let new_words: Vec<_> = new_keys[new.clone()].iter().map(|key| words(key)).collect();
    let width = new.len();
    // More than all the edited pairs together can score.
    let equal = 100 * (old.len().min(width) + 1);
    let mut scores = vec![0; width + 1];
    let mut steps = vec![Step::SkipOld; old.len() * width];
    for (i, a) in old_words.iter().enumerate().rev() {
        let mut diagonal = 0;
        for (j, b) in new_words.iter().enumerate().rev() {
            let below = scores[j];
            let right = scores[j + 1];
            let score = if old_keys[old.start + i] == new_keys[new.start + j] {
                equal
            } else {
                similarity(a, b)
            };
            let (best, step) = if score > 0 && diagonal + score >= below.max(right) {
                (diagonal + score, Step::Pair)
            } else if below >= right {
                (below, Step::SkipOld)
            } else {
                (right, Step::SkipNew)
            };
            steps[i * width + j] = step;
            scores[j] = best;
            diagonal = below;
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < width {
        match steps[i * width + j] {
            Step::SkipOld => i += 1,
            Step::SkipNew => j += 1,
            Step::Pair => {
                pairs.push((old.start + i, new.start + j));
                i += 1;
                j += 1;
            }
        }
    }
}

struct Gap<'a, 'b> {
    source: &'a str,
    span: Range<usize>,
    blocks: &'b [Block<'a>],
}

impl<'a, 'b> Gap<'a, 'b> {
    fn new(document: &'a Document, span: Range<usize>, blocks: &'b [Block<'a>]) -> Self {
        Self {
            source: document.source(),
            span,
            blocks,
        }
    }

    fn trivia_before(&self) -> &str {
        let end = self
            .blocks
            .first()
            .map_or(self.span.end, |block| block.body.start);
        &self.source[self.span.start..end.min(self.span.end)]
    }

    fn trivia_after(&self) -> &str {
        let start = self
            .blocks
            .last()
            .map_or(self.span.start, |block| block.body.end);
        &self.source[start.max(self.span.start)..self.span.end]
    }

    fn chunks(&self, before_block: bool) -> impl Iterator<Item = Range<usize>> {
        let blocks = self.blocks;
        (0..blocks.len().max(1)).map(move |i| {
            let start = if i == 0 {
                self.span.start
            } else if before_block {
                blocks[i].body.start
            } else {
                blocks[i - 1].body.end
            };
            let end = if i + 1 >= blocks.len() {
                self.span.end
            } else if before_block {
                blocks[i + 1].body.start
            } else {
                blocks[i].body.end
            };
            start..end
        })
    }
}

/// Keep shared separators outside the changes. At EOF carry separators with
/// the block on their right, so an inserted final block can stand on its own.
fn compare_gap(
    mut old: Gap<'_, '_>,
    mut new: Gap<'_, '_>,
    before_block: bool,
    changes: &mut Vec<Change>,
) {
    for prefix in [before_block, !before_block] {
        if prefix {
            let (a, b) = common_prefix(old.trivia_before(), new.trivia_before());
            old.span.start += a;
            new.span.start += b;
        } else {
            let (a, b) = common_suffix(old.trivia_after(), new.trivia_after());
            old.span.end -= a;
            new.span.end -= b;
        }
    }
    if old.blocks.is_empty() && new.blocks.is_empty() {
        if !old.span.is_empty() || !new.span.is_empty() {
            changes.push(Change {
                old: old.span,
                new: new.span,
                kind: ChangeKind::Format,
            });
        }
        return;
    }
    // Paragraphs deleted and inserted in the same gap are one replacement, as
    // Word shows a rewritten paragraph. Separate changes would each cover only
    // block text, so accepting just one would fuse or strand paragraphs.
    if !old.blocks.is_empty() && !new.blocks.is_empty() {
        changes.push(Change {
            old: old.span,
            new: new.span,
            kind: ChangeKind::Replace,
        });
        return;
    }

    for span in old.chunks(before_block).filter(|span| !span.is_empty()) {
        changes.push(Change {
            old: span,
            new: new.span.start..new.span.start,
            kind: ChangeKind::Delete,
        });
    }
    for span in new.chunks(before_block).filter(|span| !span.is_empty()) {
        changes.push(Change {
            old: old.span.end..old.span.end,
            new: span,
            kind: ChangeKind::Insert,
        });
    }
}

/// Edits in the original coordinates of `old`, sorted in source order.
/// Apply them from right to left, including edits sharing an insertion point.
/// Duplicate and out-of-range indices are ignored. Selecting every change
/// also copies LF/CRLF differences, including for an empty comparison.
/// Pass the same revisions used to build the comparison. A partial selection
/// can change block or word boundaries when the resulting source is reparsed.
pub fn apply(
    old: &Document,
    new: &Document,
    cmp: &Comparison,
    which: &[usize],
) -> Vec<(Range<usize>, String)> {
    edits(old.source(), new.source(), cmp, which, false)
}

/// Edits in the original coordinates of `new`, sorted in source order.
/// See [`apply`] for ordering and selection semantics.
pub fn revert(
    old: &Document,
    new: &Document,
    cmp: &Comparison,
    which: &[usize],
) -> Vec<(Range<usize>, String)> {
    edits(new.source(), old.source(), cmp, which, true)
}

/// The changes that only follow from the others: a clause got its next number,
/// and what it contains got the indentation for it, because clauses came or went
/// before it. A number that someone chose is not one of them.
pub fn shifted(old: &Document, new: &Document, cmp: &Comparison) -> Vec<usize> {
    let parts = cmp.changes.iter().map(|c| (c.old.clone(), c.new.clone()));
    let parts: Vec<Part> = parts.collect();
    consequences(old, new, &parts, |index| {
        cmp.changes[index].kind == ChangeKind::Renumber
    })
}

/// [`apply`] some of the changes. Numbers that followed from the ones before them
/// still do afterwards.
pub fn apply_renumbered(
    old: &Document,
    new: &Document,
    cmp: &Comparison,
    which: &[usize],
) -> Vec<(Range<usize>, String)> {
    let parts = which.iter().map(|&index| &cmp.changes[index]);
    let parts: Vec<_> = parts.map(|c| (c.old.clone(), c.new.clone())).collect();
    replace_parts(old, new, &parts)
}

/// [`revert`] some of the changes. See [`apply_renumbered`].
pub fn revert_renumbered(
    old: &Document,
    new: &Document,
    cmp: &Comparison,
    which: &[usize],
) -> Vec<(Range<usize>, String)> {
    let parts = which.iter().map(|&index| &cmp.changes[index]);
    let parts: Vec<_> = parts.map(|c| (c.new.clone(), c.old.clone())).collect();
    replace_parts(new, old, &parts)
}

/// Replace parts of `from` with parts of `to`, given in source order as a change
/// gives them. See [`apply_renumbered`].
pub fn replace(
    from: &Document,
    to: &Document,
    parts: &[(Range<usize>, Range<usize>)],
) -> Vec<(Range<usize>, String)> {
    replace_parts(from, to, parts)
}

fn edits(
    from: &str,
    to: &str,
    cmp: &Comparison,
    which: &[usize],
    reverse: bool,
) -> Vec<(Range<usize>, String)> {
    let mut selected = vec![false; cmp.changes.len()];
    for &index in which {
        if let Some(flag) = selected.get_mut(index) {
            *flag = true;
        }
    }
    let all = selected.iter().all(|&flag| flag);
    let mut edits = Vec::new();
    let (mut end_from, mut end_to) = (0, 0);
    for (change, selected) in cmp.changes.iter().zip(selected) {
        let (a, b) = if reverse {
            (&change.new, &change.old)
        } else {
            (&change.old, &change.new)
        };
        if all {
            line_endings(from, end_from..a.start, to, end_to..b.start, &mut edits);
        }
        if selected {
            edits.push((a.clone(), to[b.clone()].to_owned()));
        }
        (end_from, end_to) = (a.end, b.end);
    }
    if all {
        line_endings(from, end_from..from.len(), to, end_to..to.len(), &mut edits);
    }
    edits
}

// Gaps between changes have identical bytes after CRLF normalization.
fn line_endings(
    from: &str,
    a: Range<usize>,
    to: &str,
    b: Range<usize>,
    edits: &mut Vec<(Range<usize>, String)>,
) {
    let left = &from[a.clone()];
    let right = &to[b];
    if left == right {
        return;
    }
    debug_assert!(same(left, right));
    let mut offset = a.start;
    for (line_a, line_b) in left.split_inclusive('\n').zip(right.split_inclusive('\n')) {
        offset += line_a.len();
        match (line_a.ends_with("\r\n"), line_b.ends_with("\r\n")) {
            (false, true) => edits.push((offset - 1..offset - 1, "\r".into())),
            (true, false) => edits.push((offset - 2..offset - 1, String::new())),
            _ => {}
        }
    }
}

fn normalized(text: &str) -> Cow<'_, str> {
    if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

fn same(a: &str, b: &str) -> bool {
    a == b || normalized(a) == normalized(b)
}

fn common_prefix(a: &str, b: &str) -> (usize, usize) {
    fn first(text: &str) -> Option<(char, usize)> {
        if text.starts_with("\r\n") {
            Some(('\n', 2))
        } else {
            text.chars().next().map(|c| (c, c.len_utf8()))
        }
    }
    let (mut i, mut j) = (0, 0);
    while let (Some((x, dx)), Some((y, dy))) = (first(&a[i..]), first(&b[j..])) {
        if x != y {
            break;
        }
        i += dx;
        j += dy;
    }
    (i, j)
}

fn common_suffix(a: &str, b: &str) -> (usize, usize) {
    fn last(text: &str) -> Option<(char, usize)> {
        if text.ends_with("\r\n") {
            Some(('\n', 2))
        } else {
            text.chars().next_back().map(|c| (c, c.len_utf8()))
        }
    }
    let (mut i, mut j) = (a.len(), b.len());
    while let (Some((x, dx)), Some((y, dy))) = (last(&a[..i]), last(&b[..j])) {
        if x != y {
            break;
        }
        i -= dx;
        j -= dy;
    }
    (a.len() - i, b.len() - j)
}
