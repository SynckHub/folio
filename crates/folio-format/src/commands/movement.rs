use super::block::{
    columns, content_column, holds_lines, indentation, is_blank, is_block, is_item, lead_end,
    shift_lines, touched,
};
use super::numbering::renumber_after_move;
use super::{Change, Edit, Selection, dominant_ending, line_ending, relocate};
use crate::{ClauseCounter, Document, Kind, Node, Number, parse};
use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Up,
    Down,
}

/// A target identifies a block by its start byte. Before and After also
/// accept the start of an individual blank line (or the final empty row).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Before(usize),
    /// After the block and its descendants.
    After(usize),
    /// At the end of a clause or bullet's contents.
    LastChild(usize),
}

/// Structure commands use the counters immediately before this member.
pub struct Movement<'a> {
    pub doc: &'a Document,
    pub before: &'a ClauseCounter,
}

/// Move each run of selected siblings past an adjacent clause, bullet or section.
pub fn move_block(doc: &Document, selections: &[Selection], direction: Direction) -> Change {
    Movement {
        doc,
        before: &ClauseCounter::default(),
    }
    .move_block(selections, direction)
}

impl Movement<'_> {
    pub fn move_block(&self, selections: &[Selection], direction: Direction) -> Change {
        let doc = self.doc;
        let outline = Outline::new(doc, self.before);
        let mut splices = Vec::new();
        for group in outline.selected(doc, selections, false) {
            let neighbor = match direction {
                Direction::Up => outline.blocks[group.start].previous,
                Direction::Down => outline.blocks.get(group.end).and_then(|block| {
                    (block.parent == outline.blocks[group.start].parent).then_some(group.end)
                }),
            };
            let Some(neighbor) =
                neighbor.filter(|&index| movable(outline.blocks[index].node.kind()))
            else {
                continue;
            };
            let sibling = outline.subtree(neighbor);
            let (left, right) = match direction {
                Direction::Up => (sibling, group),
                Direction::Down => (group, sibling),
            };
            let shift = indent_delta(
                outline.blocks[left.start].node,
                outline.blocks[right.start].node,
            );
            splices.push(swap(
                outline.body(&left),
                outline.body(&right),
                -shift,
                shift,
            ));
        }
        finish(doc, selections, &outline, splices, None)
    }
}

/// Move a contiguous group of selected siblings to the specified target.
pub fn move_block_to(doc: &Document, selections: &[Selection], target: Target) -> Change {
    Movement {
        doc,
        before: &ClauseCounter::default(),
    }
    .move_block_to(selections, target)
}

impl Movement<'_> {
    pub fn move_block_to(&self, selections: &[Selection], target: Target) -> Change {
        let doc = self.doc;
        let outline = Outline::new(doc, self.before);
        let groups = outline.selected(doc, selections, true);
        if let [group] = groups.as_slice() {
            return move_to(doc, selections, &outline, group.clone(), target);
        }
        unchanged(selections)
    }
}

/// Outdent a clause or bullet subtree and place it immediately after its parent.
pub fn promote(doc: &Document, selections: &[Selection]) -> Change {
    Movement {
        doc,
        before: &ClauseCounter::default(),
    }
    .promote(selections)
}

/// Indent a clause or bullet subtree as the preceding item's last child.
pub fn demote(doc: &Document, selections: &[Selection]) -> Change {
    Movement {
        doc,
        before: &ClauseCounter::default(),
    }
    .demote(selections)
}

impl Movement<'_> {
    pub fn promote(&self, selections: &[Selection]) -> Change {
        self.change_level(selections, false)
    }

    pub fn demote(&self, selections: &[Selection]) -> Change {
        self.change_level(selections, true)
    }

    fn change_level(&self, selections: &[Selection], deeper: bool) -> Change {
        let doc = self.doc;
        let outline = Outline::new(doc, self.before);
        let groups = outline.selected(doc, selections, false);
        if let [group] = groups.as_slice() {
            let block = &outline.blocks[group.start];
            let target = if deeper {
                block.previous
            } else {
                block.item_parent
            };
            if let Some(target) = target.filter(|&index| is_item(outline.blocks[index].node.kind()))
                && outline
                    .roots(group.clone())
                    .all(|index| is_item(outline.blocks[index].node.kind()))
            {
                let at = outline.blocks[target].body.start;
                let target = if deeper {
                    Target::LastChild(at)
                } else {
                    Target::After(at)
                };
                return move_to(doc, selections, &outline, group.clone(), target);
            }
        }
        unchanged(selections)
    }
}

fn unchanged(selections: &[Selection]) -> Change {
    Change::new(Vec::new(), selections)
}

fn movable(kind: Kind) -> bool {
    is_item(kind) || matches!(kind, Kind::Heading(_))
}

struct Block<'a> {
    node: Node<'a>,
    // The lead excludes child blocks and separates its last terminator from
    // its body. The terminator stays in the gap between positions.
    body: Range<usize>,
    lead_end: usize,
    end: usize,
    previous: Option<usize>,
    parent: Option<usize>,
    item_parent: Option<usize>,
}

struct Outline<'a> {
    before: &'a ClauseCounter,
    blocks: Vec<Block<'a>>,
}

impl<'a> Outline<'a> {
    fn new(doc: &'a Document, before: &'a ClauseCounter) -> Self {
        let mut blocks: Vec<Block<'_>> = Vec::new();
        let mut ancestors: Vec<(usize, usize)> = Vec::new();
        let mut previous = vec![None];
        for node in doc
            .nodes()
            .filter(|node| is_block(node.kind()) && node.kind() != Kind::Quote)
        {
            let start = node.span().start;
            let index = blocks.len();
            while let Some(&(parent, limit)) = ancestors.last() {
                if start < limit
                    && !matches!((node.kind(), blocks[parent].node.kind()),
                        (Kind::Heading(level), Kind::Heading(outer)) if level <= outer)
                {
                    break;
                }
                blocks[parent].end = index;
                ancestors.pop();
            }
            let parent = ancestors.last().map(|&(parent, _)| parent);
            let item_parent = parent.and_then(|parent| {
                let block = &blocks[parent];
                if is_item(block.node.kind()) {
                    Some(parent)
                } else {
                    block.item_parent
                }
            });
            let siblings = &mut previous[parent.map_or(0, |parent| parent + 1)];
            let lead = lead_end(node);
            let end = lead - line_ending(&doc.source()[start..lead]).len();
            blocks.push(Block {
                node,
                body: start..end,
                lead_end: lead,
                end: index + 1,
                previous: siblings.replace(index),
                parent,
                item_parent,
            });
            previous.push(None);
            if movable(node.kind()) || node.is_apart() {
                let limit = if holds_lines(node.kind()) {
                    node.span().end
                } else {
                    item_parent.map_or(doc.source().len(), |parent| blocks[parent].node.span().end)
                };
                ancestors.push((index, limit));
            }
        }
        for (index, _) in ancestors {
            blocks[index].end = blocks.len();
        }
        Self { before, blocks }
    }

    fn subtree(&self, index: usize) -> Range<usize> {
        index..self.blocks[index].end
    }

    fn body(&self, group: &Range<usize>) -> Range<usize> {
        self.blocks[group.start].body.start..self.blocks[group.end - 1].body.end
    }

    fn roots(&self, group: Range<usize>) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(group.start), move |&index| {
            let end = self.blocks[index].end;
            (end < group.end).then_some(end)
        })
    }

    fn selected(
        &self,
        doc: &Document,
        selections: &[Selection],
        direct: bool,
    ) -> Vec<Range<usize>> {
        let mut chosen = vec![false; self.blocks.len()];
        for (index, block) in self.blocks.iter().enumerate() {
            if touched(doc, &(block.body.start..block.lead_end), selections) {
                // A handle identifies its block by its start byte. Movement
                // from an interior caret still acts on the enclosing list item.
                let direct_block = direct
                    && matches!(block.node.kind(), Kind::Paragraph | Kind::Figure)
                    && selections.iter().any(|selection| {
                        selection.anchor == block.body.start && selection.head == block.body.start
                    });
                let root = (movable(block.node.kind()) || direct_block)
                    .then_some(index)
                    .or(block.item_parent);
                if let Some(root) = root {
                    chosen[root] = true;
                }
            }
        }
        let mut groups: Vec<Range<usize>> = Vec::new();
        let mut index = 0;
        while index < chosen.len() {
            if !chosen[index] {
                index += 1;
                continue;
            }
            let block = &self.blocks[index];
            if let Some(group) = groups.last_mut()
                && group.end == index
                && self.blocks[group.start].parent == block.parent
            {
                group.end = block.end;
            } else {
                groups.push(self.subtree(index));
            }
            index = block.end;
        }
        groups
    }
}

enum Part {
    Copy(Range<usize>, isize),
    Gap(String),
}

fn copy(range: Range<usize>) -> Part {
    Part::Copy(range, 0)
}

struct Splice {
    range: Range<usize>,
    parts: Vec<Part>,
}

fn indent_delta(from: Node<'_>, to: Node<'_>) -> isize {
    columns(indentation(to.text())) as isize - columns(indentation(from.text())) as isize
}

fn swap(left: Range<usize>, right: Range<usize>, right_shift: isize, left_shift: isize) -> Splice {
    Splice {
        range: left.start..right.end,
        parts: vec![
            Part::Copy(right.clone(), right_shift),
            copy(left.end..right.start),
            Part::Copy(left, left_shift),
        ],
    }
}

fn move_to(
    doc: &Document,
    selections: &[Selection],
    outline: &Outline<'_>,
    group: Range<usize>,
    target: Target,
) -> Change {
    let (at, before, child) = match target {
        Target::Before(at) => (at, true, false),
        Target::After(at) => (at, false, false),
        Target::LastChild(at) => (at, false, true),
    };
    if !child {
        let source = doc.source();
        if at == source.len() && source.ends_with('\n') {
            return move_to_gap(doc, selections, outline, group, at, !before);
        }
        if let Some(blank) = doc.block_at(at).filter(|node| node.kind() == Kind::Blank)
            && (at == blank.span().start || source.as_bytes()[at - 1] == b'\n')
        {
            let destination = if before {
                at
            } else {
                at + source[at..blank.span().end]
                    .split_inclusive('\n')
                    .next()
                    .unwrap()
                    .len()
            };
            return move_to_gap(doc, selections, outline, group, destination, false);
        }
    }
    let blocks = &outline.blocks;
    let Ok(index) = blocks.binary_search_by_key(&at, |block| block.body.start) else {
        return unchanged(selections);
    };
    if group.contains(&index) || (child && !is_item(blocks[index].node.kind())) {
        return unchanged(selections);
    }
    let target = &blocks[index];
    let last = &blocks[target.end - 1];
    let destination = if before { at } else { last.body.end };
    let old = &blocks[group.start];
    if !child
        && old.node.kind() == Kind::Paragraph
        && target.node.kind() == Kind::Paragraph
        && old.item_parent.is_none()
        && target.item_parent.is_none()
    {
        // Paragraphs land at the line boundary. Swapping their bodies would
        // carry blank rows across the document with the moved paragraph.
        let boundary = if before { at } else { last.lead_end };
        return move_to_gap(doc, selections, outline, group, boundary, false);
    }
    let parent = if child {
        // A heading at this item's level can still own the end of the item.
        // Heading rank limits which such section can contain a moved heading.
        std::iter::successors(Some(target.end - 1), |&index| blocks[index].parent)
            .take_while(|&descendant| descendant != index)
            .find(|&descendant| {
                blocks[descendant].item_parent == Some(index)
                    && matches!(blocks[descendant].node.kind(), Kind::Heading(level)
                        if !matches!(old.node.kind(), Kind::Heading(moved) if moved <= level))
            })
            .or(Some(index))
    } else {
        target.parent
    };
    let body = outline.body(&group);
    // An ancestor is also a valid drop target, but only at one of its outer
    // boundaries, or as its last child.
    if body.contains(&destination) && destination != body.start {
        return unchanged(selections);
    }

    let source = doc.source();
    let splices = if parent == old.parent {
        let shift = indent_delta(old.node, target.node);
        let splice = if destination < body.start {
            let first = if before { index } else { target.end };
            if first >= group.start {
                return unchanged(selections);
            }
            let passed = outline.body(&(first..group.start));
            swap(passed, body, shift, 0)
        } else if destination > body.end {
            let end = if before { index } else { target.end };
            if end <= group.end {
                return unchanged(selections);
            }
            let passed = outline.body(&(group.end..end));
            swap(body, passed, 0, shift)
        } else {
            return unchanged(selections);
        };
        vec![splice]
    } else {
        let column = if child {
            content_column(target.node)
        } else {
            columns(indentation(target.node.text()))
        };
        let previous = group
            .start
            .checked_sub(1)
            .map(|index| blocks[index].body.end);
        let next = blocks.get(group.end).map(|block| block.body.start);
        let blank_before = previous.is_some_and(|at| has_blank(&source[at..body.start]));
        let blank_after = next.is_some_and(|at| has_blank(&source[body.end..at]));
        let remove_before = previous.is_some_and(|at| {
            destination == at
                || Some(destination) != next
                    && (next.is_none()
                        || old.item_parent.is_some()
                            && blocks[group.end].item_parent != old.item_parent
                        || blank_after && !blank_before)
        });
        let cut = if remove_before {
            previous.unwrap()..body.end
        } else {
            body.start..next.unwrap_or(body.end)
        };
        let neighbor_gap = if before {
            index
                .checked_sub(1)
                .map(|previous| &source[blocks[previous].body.end..at])
        } else {
            blocks
                .get(target.end)
                .map(|next| &source[last.body.end..next.body.start])
        };
        let ending = neighbor_gap
            .and_then(|gap| gap.split_inclusive('\n').next())
            .map(line_ending)
            .or_else(|| {
                if before {
                    target
                        .node
                        .text()
                        .split_inclusive('\n')
                        .next()
                        .map(line_ending)
                } else {
                    Some(&source[last.body.end..last.lead_end])
                }
            })
            .filter(|ending| !ending.is_empty())
            .unwrap_or_else(|| dominant_ending(source));
        let item_parent = if child {
            Some(index)
        } else {
            target.item_parent
        };
        // At either end of the document there is no neighbouring gap to
        // copy; a top-level block keeps the blank row it was separated by.
        let count = if item_parent.is_none()
            && neighbor_gap.map_or(
                old.item_parent.is_none() && (blank_before || blank_after),
                has_blank,
            ) {
            2
        } else {
            1
        };
        let mut parts = Vec::new();
        let mut end = body.start;
        for root in outline.roots(group.clone()) {
            let block = &blocks[root];
            let subtree = outline.body(&outline.subtree(root));
            if end < subtree.start {
                let gap = end..subtree.start;
                let width = if item_parent.is_some() {
                    // Inside an item the first blank would end the hierarchy.
                    source[gap.clone()]
                        .split_inclusive('\n')
                        .next()
                        .unwrap()
                        .len()
                } else {
                    gap.len()
                };
                parts.push(copy(end..end + width));
            }
            end = subtree.end;
            let shift = column as isize - columns(indentation(block.node.text())) as isize;
            parts.push(Part::Copy(subtree, shift));
        }
        let separator = Part::Gap(ending.repeat(count));
        if before {
            parts.push(separator);
        } else {
            parts.insert(0, separator);
        }
        vec![
            Splice {
                range: cut,
                parts: Vec::new(),
            },
            Splice {
                range: destination..destination,
                parts,
            },
        ]
    };
    finish(doc, selections, outline, splices, Some((group, parent)))
}

fn move_to_gap(
    doc: &Document,
    selections: &[Selection],
    outline: &Outline<'_>,
    group: Range<usize>,
    at: usize,
    after_final_empty: bool,
) -> Change {
    let source = doc.source();
    let blocks = &outline.blocks;
    let body = outline.body(&group);
    let old = &blocks[group.start];
    let end = blocks[group.end - 1].lead_end;
    if (body.start..end).contains(&at) || (at == end && !after_final_empty) {
        return unchanged(selections);
    }
    let previous = blocks.partition_point(|block| block.body.start < at);
    let parent = std::iter::successors(previous.checked_sub(1), |&index| blocks[index].parent)
        .find(|&index| {
            !group.contains(&index)
                && blocks[index].item_parent.is_none()
                && matches!(blocks[index].node.kind(), Kind::Heading(level)
                    if !matches!(old.node.kind(), Kind::Heading(moved) if moved <= level))
        });
    let shift = if old.item_parent.is_some() {
        -(columns(indentation(old.node.text())) as isize)
    } else {
        0
    };

    // Keep the surrounding blank rows in place. At an unterminated EOF,
    // carry the separator from the preceding row instead of adding one.
    let (cut, ending) = if end > body.end {
        (body.start..end, &source[body.end..end])
    } else {
        let ending = line_ending(&source[..body.start]);
        (body.start - ending.len()..end, ending)
    };
    if cut.start < at && at < cut.end {
        return unchanged(selections);
    }
    let append_unterminated = at == source.len() && (after_final_empty || !source.ends_with('\n'));
    let ending = if ending.is_empty() {
        dominant_ending(source)
    } else {
        ending
    };
    let insert = |blank_before: bool, blank_after: bool, spare: Option<Range<usize>>| {
        let cut = spare.map_or(cut.clone(), |spare| {
            cut.start.min(spare.start)..cut.end.max(spare.end)
        });
        let mut parts = Vec::new();
        let before = usize::from(append_unterminated) + usize::from(blank_before);
        let after = usize::from(!append_unterminated) + usize::from(blank_after);
        if before > 0 {
            parts.push(Part::Gap(ending.repeat(before)));
        }
        parts.push(Part::Copy(body.clone(), shift));
        if after > 0 {
            parts.push(Part::Gap(ending.repeat(after)));
        }
        finish(
            doc,
            selections,
            outline,
            vec![
                Splice {
                    range: cut,
                    parts: Vec::new(),
                },
                Splice {
                    range: at..at,
                    parts,
                },
            ],
            Some((group.clone(), parent)),
        )
    };
    // The separator added at the destination comes from the origin when the
    // moved block leaves blank rows on both of its sides, so the page keeps
    // its blank rows and the departure leaves no double gap.
    let following = source[cut.end..]
        .split_inclusive('\n')
        .next()
        .filter(|line| line.ends_with('\n') && is_blank(line))
        .map(|line| cut.end..cut.end + line.len());
    let preceding = if end > body.end {
        source[..cut.start]
            .strip_suffix('\n')
            .map(|before| before.rfind('\n').map_or(0, |at| at + 1))
            .filter(|&start| is_blank(&source[start..cut.start]))
            .map(|start| start..cut.start)
    } else {
        // At an unterminated EOF the cut already holds the blank row before
        // the paragraph. The spare is the ending of the row above it.
        let before = &source[..cut.start];
        Some(cut.start - line_ending(before).len()..cut.start)
            .filter(|spare| before.ends_with('\n') && !spare.is_empty())
    };
    let spare = if cut.start == 0 || preceding.is_some() {
        following.or(preceding.filter(|_| cut.end == source.len()))
    } else {
        None
    };
    // Dropping a paragraph where it already stands changes nothing.
    let unmoved = |blank_before: bool, blank_after: bool| {
        let cut = spare.clone().map_or(cut.clone(), |spare| {
            cut.start.min(spare.start)..cut.end.max(spare.end)
        });
        let gaps = |count: usize| ending.repeat(count);
        let moved = gaps(usize::from(append_unterminated) + usize::from(blank_before))
            + &source[body.clone()]
            + &gaps(usize::from(!append_unterminated) + usize::from(blank_after));
        let mut text = source.to_owned();
        let (first, second) = if at <= cut.start {
            ((cut.clone(), ""), (at..at, moved.as_str()))
        } else {
            ((at..at, moved.as_str()), (cut.clone(), ""))
        };
        for (range, replacement) in [first, second] {
            text.replace_range(range, replacement);
        }
        shift == 0 && text == source
    };
    let before = &source[..at];
    let after = &source[at..];
    let has_text = |line: &str| !is_blank(line);
    let previous_text = before
        .split_inclusive('\n')
        .next_back()
        .is_some_and(has_text);
    let next_text = after.split_inclusive('\n').next().is_some_and(has_text);
    // A paragraph that stood between blank rows keeps one beside any text it
    // lands next to, even where the grammar would not require it (under a
    // heading). That blank row comes from its old place.
    if spare.is_some() && (previous_text || next_text) {
        if unmoved(previous_text, next_text) {
            return unchanged(selections);
        }
        // A single spare row can separate the moved line from either
        // neighbor. Between adjacent lines, keep it with the preceding text.
        let change = insert(previous_text, next_text && !previous_text, spare);
        if !change.edits.is_empty() {
            return change;
        }
    }
    let change = insert(false, false, None);
    if !change.edits.is_empty() {
        return change;
    }
    // A blank can still be structural when landing near an item.
    if previous_text {
        insert(true, false, None)
    } else if next_text {
        insert(false, true, None)
    } else {
        change
    }
}

fn has_blank(gap: &str) -> bool {
    gap.split_inclusive('\n').nth(1).is_some()
}

struct Placement {
    original: Range<usize>,
    start: usize,
    indents: Vec<Edit>,
}

impl Placement {
    fn map(&self, offset: usize, right: bool) -> usize {
        self.start + relocate(&self.indents, offset - self.original.start, right)
    }
}

fn place(
    source: &str,
    code: &[Range<usize>],
    range: Range<usize>,
    shift: isize,
    text: &mut String,
    placements: &mut Vec<Placement>,
) {
    if range.is_empty() {
        return;
    }
    let start = text.len();
    let mut indents = Vec::new();
    if shift != 0 {
        shift_lines(&source[range.clone()], 0..range.len(), shift, &mut indents);
        indents.retain(|(indent, _)| {
            let at = range.start + indent.start;
            let rest = &source[range.start + indent.end..range.end];
            let index = code.partition_point(|span| span.end <= at);
            !code.get(index).is_some_and(|span| span.contains(&at))
                && !rest.is_empty()
                && !rest.starts_with("\r\n")
                && !rest.starts_with('\n')
        });
    }
    let mut cursor = range.start;
    for (indent, replacement) in &indents {
        text.push_str(&source[cursor..range.start + indent.start]);
        text.push_str(replacement);
        cursor = range.start + indent.end;
    }
    text.push_str(&source[cursor..range.end]);
    placements.push(Placement {
        original: range,
        start,
        indents,
    });
}

fn finish(
    doc: &Document,
    selections: &[Selection],
    outline: &Outline<'_>,
    mut splices: Vec<Splice>,
    reparent: Option<(Range<usize>, Option<usize>)>,
) -> Change {
    if splices.is_empty() {
        return unchanged(selections);
    }
    if selections
        .iter()
        .any(|selection| !selection.valid(doc.source()))
    {
        return unchanged(selections);
    }
    splices.sort_by_key(|splice| (splice.range.start, splice.range.end));
    let source = doc.source();
    let code: Vec<_> = doc
        .nodes()
        .filter(|node| node.kind() == Kind::CodeText)
        .map(Node::span)
        .collect();
    let mut placements = Vec::new();
    let mut patches = Vec::new();
    let mut text = String::with_capacity(source.len());
    let mut cursor = 0;
    for Splice { range, parts } in splices {
        if range.start < cursor {
            return unchanged(selections);
        }
        place(
            source,
            &code,
            cursor..range.start,
            0,
            &mut text,
            &mut placements,
        );
        let start = text.len();
        for part in parts {
            match part {
                Part::Copy(range, shift) => {
                    place(source, &code, range, shift, &mut text, &mut placements)
                }
                Part::Gap(gap) => text.push_str(&gap),
            }
        }
        cursor = range.end;
        patches.push((range, start..text.len()));
    }
    place(
        source,
        &code,
        cursor..source.len(),
        0,
        &mut text,
        &mut placements,
    );
    placements.sort_by_key(|piece| piece.original.start);

    let map = |offset, next, right| {
        let after = placements.partition_point(|piece| {
            piece.original.start < offset || next && piece.original.start == offset
        });
        if let Some(piece) = after.checked_sub(1).map(|index| &placements[index]) {
            piece.map(offset.min(piece.original.end), right)
        } else {
            0
        }
    };
    let candidate = parse(&text);
    let actual = Outline::new(&candidate, outline.before);
    let mut order: Vec<_> = outline
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (map(block.body.start, true, false), index))
        .collect();
    order.sort_unstable();
    let mut parents: Vec<_> = outline.blocks.iter().map(|block| block.parent).collect();
    if let Some((group, parent)) = &reparent {
        for root in outline.roots(group.clone()) {
            parents[root] = *parent;
        }
    }
    if order.len() != actual.blocks.len()
        || !order
            .iter()
            .zip(&actual.blocks)
            .all(|(&(at, index), block)| {
                let old = &outline.blocks[index];
                at == block.body.start
                    && block.node.kind() == old.node.kind()
                    && block.parent.map(|parent| order[parent].1) == parents[index]
                    && lead_tokens(old.node).eq(lead_tokens(block.node))
            })
    {
        return unchanged(selections);
    }

    // The EOL at a splice boundary stays in its slot. A selection that
    // includes the line ending follows the corresponding line instead.
    let map_ending = |offset, include_end: bool| {
        let after = outline
            .blocks
            .partition_point(|block| block.body.end <= offset);
        let block = outline.blocks.get(after.checked_sub(1)?)?;
        let lead = block.lead_end;
        if lead == block.body.end || offset > lead || (offset == lead && !include_end) {
            return None;
        }
        let at = map(block.body.end, false, false);
        let suffix = &text[at..];
        let width = if suffix.starts_with("\r\n") {
            2
        } else {
            usize::from(suffix.starts_with('\n'))
        };
        Some(
            at + if offset == lead {
                width
            } else {
                width.min(offset - block.body.end)
            },
        )
    };
    let selections: Vec<_> = selections
        .iter()
        .map(|&selection| {
            let range = selection.range();
            let start = map_ending(range.start, range.start == source.len())
                .unwrap_or_else(|| map(range.start, true, true));
            let end = if range.is_empty() {
                start
            } else {
                map_ending(range.end, true).unwrap_or_else(|| map(range.end, false, false))
            };
            selection.with_range(start.min(end)..start.max(end))
        })
        .collect();
    let affected = affected_numbers(outline, &actual, &order);
    let automatic = changed_automatic(doc, &candidate, outline, &order);
    let numbering = renumber_after_move(
        &candidate,
        outline.before,
        |clause| affected.contains(&clause.node.span().start),
        &automatic,
    );
    let selections = selections
        .into_iter()
        .map(|selection| {
            let range = selection.range();
            let start = map_numbering(&numbering.edits, range.start, true);
            let end = if range.is_empty() {
                start
            } else {
                map_numbering(&numbering.edits, range.end, false).max(start)
            };
            selection.with_range(start..end)
        })
        .collect();
    let edits = compose(source, &text, patches, numbering.edits);
    Change { edits, selections }
}

fn map_numbering(edits: &[Edit], offset: usize, right: bool) -> usize {
    let index = edits.partition_point(|(range, _)| range.start <= offset);
    if let Some((range, replacement)) = index.checked_sub(1).map(|index| &edits[index])
        && range.contains(&offset)
    {
        // Moving a clause should leave the caret at the same place in its
        // number where possible. The replacement text is always ASCII.
        return relocate(edits, range.start, false) + (offset - range.start).min(replacement.len());
    }
    relocate(edits, offset, right)
}

// Ignore structural indentation and ordinary terminators, but keep inline
// syntax and literal code so a move cannot silently change them.
fn lead_tokens(node: Node<'_>) -> impl Iterator<Item = (Kind, Option<&str>)> {
    let end = lead_end(node);
    node.descendants()
        .take_while(move |node| node.span().start < end)
        .filter(|node| node.kind() != Kind::Markup)
        .map(|node| {
            (
                node.kind(),
                node.children().next().is_none().then(|| node.text()),
            )
        })
}

fn affected_numbers(
    old: &Outline<'_>,
    new: &Outline<'_>,
    order: &[(usize, usize)],
) -> HashSet<usize> {
    let mut old_groups = BTreeMap::<_, Vec<_>>::new();
    let mut new_groups = BTreeMap::<_, Vec<_>>::new();
    for (index, block) in old.blocks.iter().enumerate() {
        if block.node.number().is_some() {
            old_groups.entry(block.item_parent).or_default().push(index);
        }
    }
    let mut ancestry_changed = Vec::new();
    for (index, block) in new.blocks.iter().enumerate() {
        let parent = block.item_parent;
        let previous_parent = old.blocks[order[index].1].item_parent;
        ancestry_changed.push(
            parent.map(|parent| order[parent].1) != previous_parent
                || parent.is_some_and(|parent| ancestry_changed[parent]),
        );
        if block.node.number().is_some() {
            new_groups.entry(block.item_parent).or_default().push(index);
        }
    }
    new_groups
        .into_iter()
        .filter(|(parent, siblings)| {
            let original_parent = parent.map(|parent| order[parent].1);
            parent.is_some_and(|parent| ancestry_changed[parent])
                || old_groups.get(&original_parent).is_none_or(|original| {
                    original
                        .iter()
                        .copied()
                        .ne(siblings.iter().map(|&index| order[index].1))
                })
        })
        .flat_map(|(_, siblings)| {
            siblings
                .into_iter()
                .map(|index| new.blocks[index].body.start)
        })
        .collect()
}

fn changed_automatic(
    original: &Document,
    candidate: &Document,
    outline: &Outline<'_>,
    order: &[(usize, usize)],
) -> HashSet<usize> {
    let before: BTreeMap<_, _> = outline
        .before
        .clone()
        .numbers(original)
        .into_iter()
        .filter(|number| number.clause.number == Number::Automatic)
        .map(|number| (number.clause.node.span().start, number.display))
        .collect();
    outline
        .before
        .clone()
        .numbers(candidate)
        .into_iter()
        .filter(|number| number.clause.number == Number::Automatic)
        .filter_map(|number| {
            let at = number.clause.node.span().start;
            let index = order.binary_search_by_key(&at, |&(at, _)| at).unwrap();
            let old = outline.blocks[order[index].1].body.start;
            (before[&old] != number.display).then_some(at)
        })
        .collect()
}

// The second pass edits only tokens and indentation. Those ranges either fall
// within a splice or still refer to a contiguous slice of the original source.
pub(super) fn compose(
    original: &str,
    staged: &str,
    patches: Vec<(Range<usize>, Range<usize>)>,
    numbering: Vec<Edit>,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut numbers = numbering.into_iter().peekable();
    let (mut old, mut new) = (0, 0);
    for (range, staged_range) in patches {
        while let Some((span, text)) = numbers.next_if(|(span, _)| span.start < staged_range.start)
        {
            edits.push((old + (span.start - new)..old + (span.end - new), text));
        }
        let mut replacement = staged[staged_range.clone()].to_owned();
        let mut local = Vec::new();
        while let Some((span, text)) = numbers.next_if(|(span, _)| span.start < staged_range.end) {
            debug_assert!(span.end <= staged_range.end);
            local.push((
                span.start - staged_range.start..span.end - staged_range.start,
                text,
            ));
        }
        for (span, text) in local.into_iter().rev() {
            replacement.replace_range(span, &text);
        }
        old = range.end;
        new = staged_range.end;
        if original[range.clone()] != replacement {
            edits.push((range, replacement));
        }
    }
    edits.extend(
        numbers.map(|(span, text)| (old + (span.start - new)..old + (span.end - new), text)),
    );
    edits
}
