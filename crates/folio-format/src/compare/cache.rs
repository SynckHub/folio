use std::{collections::HashMap, ops::Range};

use super::{Block, Change, Comparison, compare_block, compare_with};
use crate::{Document, Syntax};

/// Reuse word-level results for isolated block pairs in successive comparisons.
/// Each call matches and aligns the current documents and retains only results
/// from that comparison.
#[derive(Default)]
pub struct ComparisonCache(pub(super) HashMap<(usize, usize), BlockResult>);

impl ComparisonCache {
    pub fn compare(&mut self, old: &Document, new: &Document) -> Comparison {
        compare_with(old, new, Some(self))
    }
}

struct BlockSource {
    text: String,
    syntax: Vec<Syntax>,
    start: usize,
}

impl BlockSource {
    fn new(block: &Block<'_>) -> Self {
        Self {
            text: block.node.source[block.body.clone()].to_owned(),
            syntax: block.syntax().to_vec(),
            start: block.body.start,
        }
    }

    fn matches(&self, block: &Block<'_>) -> bool {
        self.text == block.node.source[block.body.clone()] && self.syntax == block.syntax()
    }

    fn rebase(&self, range: &Range<usize>, start: usize) -> Range<usize> {
        start + (range.start - self.start)..start + (range.end - self.start)
    }
}

pub(super) struct BlockResult {
    old: BlockSource,
    new: BlockSource,
    pub(super) changes: Option<Vec<Change>>,
}

impl BlockResult {
    pub(super) fn new(old: &Block<'_>, new: &Block<'_>, paired: bool) -> Self {
        let changes = paired.then(|| {
            let mut changes = Vec::new();
            compare_block(old, new, &mut changes);
            changes
        });
        Self {
            old: BlockSource::new(old),
            new: BlockSource::new(new),
            changes,
        }
    }

    pub(super) fn matches(&self, old: &Block<'_>, new: &Block<'_>) -> bool {
        self.old.matches(old) && self.new.matches(new)
    }

    pub(super) fn append_changes(&self, old: &Block<'_>, new: &Block<'_>, out: &mut Vec<Change>) {
        out.extend(self.changes.as_ref().unwrap().iter().map(|change| Change {
            old: self.old.rebase(&change.old, old.body.start),
            new: self.new.rebase(&change.new, new.body.start),
            kind: change.kind,
        }));
    }
}
