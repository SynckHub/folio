//! Yrs gives reinserted text new item IDs. Folio keeps each run's original
//! ID so undo can remove its own text after a later undo has restored it.
//! Aliases point old anchors to the fresh Yrs items. The run order keeps
//! deleted anchors in their gap even when neighboring text gets fresh IDs.

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::BTreeMap,
    ops::{Deref, Range},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use yrs::{
    Any, Assoc, ClientID, Doc, ID, In, Observable, OffsetKind, Options, Out, ReadTxn, StickyIndex,
    Text, TextRef, Transact, TransactionMut, types::Delta,
};

pub(crate) use crop::Rope;

const TEXT: &str = "markdown";
const LOCAL: &str = "folio";
/// The client of composed text, which is no part of the document. Yrs draws
/// random ones for documents.
const PREEDIT: ClientID = ClientID::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bias {
    Left,
    Right,
}

impl From<Bias> for Assoc {
    fn from(bias: Bias) -> Self {
        match bias {
            Bias::Left => Self::Before,
            Bias::Right => Self::After,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    pub row: u32,
    pub column: u32,
}

impl Point {
    pub fn new(row: u32, column: u32) -> Self {
        Self { row, column }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Edit {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// A document-relative Yrs StickyIndex. The root is implicit because Folio
/// uses one named Y.Text. Item IDs and association keep the handle copyable.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Anchor {
    document: u64,
    item: Option<ID>,
    assoc: Assoc,
}

impl Anchor {
    pub(crate) fn to_offset(self, buffer: &Buffer) -> usize {
        buffer
            .resolve(self)
            .expect("anchor belongs to this document")
    }

    pub(crate) fn to_point(self, buffer: &Buffer) -> Point {
        buffer.offset_to_point(self.to_offset(buffer))
    }
}

/// An immutable, independently owned read projection in LF-normalized bytes.
/// It keeps the order of its items, so places in it can be found again later.
#[derive(Clone)]
pub struct BufferSnapshot {
    document: u64,
    rope: Rope,
    generation: u64,
    /// The composition this shows over the committed text, or 0.
    preedit: u64,
    order: Arc<Order>,
}

impl BufferSnapshot {
    pub(crate) fn as_rope(&self) -> &Rope {
        &self.rope
    }

    /// This text with a composition in place of `range`. `preedit` must be new
    /// for each state of a composition.
    pub(crate) fn with_preedit(&self, range: Range<usize>, text: &str, preedit: u64) -> Self {
        let mut view = self.clone();
        let units = self.utf16_range(range.clone());
        let len = text.encode_utf16().count() as u32;
        let composed = Run {
            id: ID::new(PREEDIT, 0),
            len,
        };
        Arc::make_mut(&mut view.order).splice(&[(
            units.start as u32..units.end as u32,
            (len > 0).then_some(composed),
        )]);
        view.rope.replace(range, text);
        view.preedit = preedit;
        view
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether both are the same state of the same document.
    pub fn is_same(&self, other: &Self) -> bool {
        (self.document, self.generation, self.preedit)
            == (other.document, other.generation, other.preedit)
    }

    pub(crate) fn anchor_at(&self, byte: usize, bias: Bias) -> Anchor {
        let offset = self.byte_to_utf16(byte) as u32;
        anchor(self.document, &self.order, offset, bias.into())
    }

    pub fn anchor_before(&self, byte: usize) -> Anchor {
        self.anchor_at(byte, Bias::Left)
    }

    pub fn anchor_after(&self, byte: usize) -> Anchor {
        self.anchor_at(byte, Bias::Right)
    }

    pub fn anchor_range_inside(&self, range: Range<usize>) -> Range<Anchor> {
        self.anchor_after(range.start)..self.anchor_before(range.end)
    }

    pub fn len(&self) -> usize {
        self.rope.byte_len()
    }

    pub fn is_empty(&self) -> bool {
        self.rope.is_empty()
    }

    pub fn is_char_boundary(&self, byte: usize) -> bool {
        self.rope.is_char_boundary(byte)
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn text_for_range(&self, range: Range<usize>) -> TextChunks<'_> {
        TextChunks(self.rope.byte_slice(range).chunks())
    }

    pub fn contains_str_at(&self, start: usize, text: &str) -> bool {
        start.checked_add(text.len()).is_some_and(|end| {
            end <= self.len()
                && self.rope.is_char_boundary(start)
                && self.rope.is_char_boundary(end)
                && self.text_for_range(start..end).equals_str(text)
        })
    }

    pub fn offset_to_point(&self, offset: usize) -> Point {
        let offset = offset.min(self.len());
        let row = self.rope.line_of_byte(offset);
        Point::new(row as u32, (offset - self.rope.byte_of_line(row)) as u32)
    }

    pub fn point_to_offset(&self, point: Point) -> usize {
        let row = point.row as usize;
        if row >= self.rope.line_len() {
            self.len()
        } else {
            (self.rope.byte_of_line(row) + point.column as usize).min(self.len())
        }
    }

    pub fn max_point(&self) -> Point {
        self.offset_to_point(self.len())
    }

    pub fn row_count(&self) -> u32 {
        self.rope.line_of_byte(self.len()) as u32 + 1
    }

    pub fn line_len(&self, row: u32) -> u32 {
        let row = row as usize;
        if row < self.rope.line_len() {
            self.rope.line(row).byte_len() as u32
        } else {
            self.max_point().column
        }
    }

    pub(crate) fn clip_point(&self, point: Point, bias: Bias) -> Point {
        if point.row >= self.row_count() {
            return self.max_point();
        }
        let offset = self.point_to_offset(Point::new(
            point.row,
            point.column.min(self.line_len(point.row)),
        ));
        self.offset_to_point(self.clip_offset(offset, bias))
    }

    pub(crate) fn clip_offset(&self, offset: usize, bias: Bias) -> usize {
        let mut offset = offset.min(self.len());
        while !self.rope.is_char_boundary(offset) {
            offset = match bias {
                Bias::Left => offset - 1,
                Bias::Right => offset + 1,
            };
        }
        offset
    }

    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        self.rope.utf16_code_unit_of_byte(byte)
    }

    pub(crate) fn utf16_range(&self, range: Range<usize>) -> Range<usize> {
        self.byte_to_utf16(range.start)..self.byte_to_utf16(range.end)
    }

    pub(crate) fn byte_range(&self, range: Range<usize>) -> Range<usize> {
        byte_range(&self.rope, range)
    }

    pub(crate) fn char_before(&self, offset: usize) -> Option<char> {
        let start = self.clip_offset(offset.saturating_sub(1), Bias::Left);
        self.rope.byte_slice(start..offset).chars().next()
    }
}

pub struct TextChunks<'a>(crop::iter::Chunks<'a>);

impl<'a> Iterator for TextChunks<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

impl TextChunks<'_> {
    pub fn equals_str(self, mut text: &str) -> bool {
        for chunk in self {
            let Some(rest) = text.strip_prefix(chunk) else {
                return false;
            };
            text = rest;
        }
        text.is_empty()
    }
}

pub(crate) fn normalize_newlines(text: Cow<'_, str>) -> Cow<'_, str> {
    if !text.contains('\r') {
        return text;
    }
    let mut normalized = String::with_capacity(text.len());
    let mut parts = text.split('\r');
    normalized.push_str(parts.next().unwrap());
    for part in parts {
        normalized.push('\n');
        normalized.push_str(part.strip_prefix('\n').unwrap_or(part));
    }
    Cow::Owned(normalized)
}

/// Crop's UTF-16 metric lands at the start of a split surrogate. Snap
/// nonempty range ends across the scalar when the input method requests it.
fn byte_at_utf16(rope: &Rope, offset: usize, bias: Bias) -> usize {
    let offset = offset.min(rope.utf16_len());
    let byte = rope.byte_of_utf16_code_unit(offset);
    if bias == Bias::Right && rope.utf16_code_unit_of_byte(byte) < offset {
        byte + rope.byte_slice(byte..).chars().next().unwrap().len_utf8()
    } else {
        byte
    }
}

pub(crate) fn byte_range(rope: &Rope, range: Range<usize>) -> Range<usize> {
    let start = byte_at_utf16(rope, range.start, Bias::Left);
    let end = if range.is_empty() {
        start
    } else {
        byte_at_utf16(rope, range.end.max(range.start), Bias::Right)
    };
    start..end
}

/// A contiguous run of visible UTF-16 item IDs. The canonical ID survives
/// undo/redo. Yrs assigns fresh IDs to the actual reinserted text.
#[derive(Clone, Copy)]
struct Run {
    id: ID,
    len: u32,
}

impl Run {
    fn slice(self, range: Range<u32>) -> Self {
        Self {
            id: ID::new(self.id.client, self.id.clock + range.start),
            len: range.end - range.start,
        }
    }

    fn last(self) -> ID {
        ID::new(self.id.client, self.id.clock + self.len - 1)
    }
}

/// Replaces a range of the text, in UTF-16 units before any splice of its batch.
struct Splice {
    range: Range<u32>,
    text: String,
    /// The items that `text` brings back. Empty for new text.
    restored: Vec<Run>,
}

/// A reversal owns the removed bytes and names only its own inserted items.
/// Peer items interleaved with those IDs would survive the reversal.
struct Inverse {
    /// The item before the change.
    at: Option<ID>,
    remove: Vec<Run>,
    insert: String,
    restored: Vec<Run>,
}

/// The changes made at once are reversed at once.
#[derive(Default)]
pub(crate) struct Inverses(Vec<Vec<Inverse>>);

impl Inverses {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn append(&mut self, mut other: Self) {
        self.0.append(&mut other.0);
    }
}

#[derive(Clone, Copy)]
struct Slot {
    run: Run,
    live: bool,
}

impl Slot {
    /// What is left past the first `len` items.
    fn after(self, len: u32) -> Option<Self> {
        (len < self.run.len).then(|| Self {
            run: self.run.slice(len..self.run.len),
            ..self
        })
    }
}

/// Every item the document ever held, in place.
#[derive(Clone, Default)]
struct Order(Vec<Slot>);

#[derive(Default)]
struct Ids {
    order: Arc<Order>,
    aliases: BTreeMap<ID, (u32, ID)>,
}

impl Ids {
    fn latest(&self, id: ID) -> ID {
        if let Some((&start, &(len, actual))) = self.aliases.range(..=id).next_back()
            && start.client == id.client
            && id.clock - start.clock < len
        {
            return ID::new(actual.client, actual.clock + (id.clock - start.clock));
        }
        id
    }

    fn alias(&mut self, run: Run, actual: ID) {
        let start = run.id.clock;
        let end = start + run.len;
        let affected: Vec<_> = self
            .aliases
            .range(..ID::new(run.id.client, end))
            .rev()
            .take_while(|(id, (len, _))| id.client == run.id.client && id.clock + len > start)
            .map(|(&id, &(len, actual))| (id, len, actual))
            .collect();
        for (id, len, previous) in affected {
            self.aliases.remove(&id);
            if id.clock < start {
                self.aliases.insert(id, (start - id.clock, previous));
            }
            if id.clock + len > end {
                self.aliases.insert(
                    ID::new(id.client, end),
                    (
                        id.clock + len - end,
                        ID::new(previous.client, previous.clock + (end - id.clock)),
                    ),
                );
            }
        }
        self.aliases.insert(run.id, (run.len, actual));
    }
}

impl Order {
    fn at(&self, mut offset: u32) -> Option<ID> {
        for slot in self.0.iter().filter(|slot| slot.live) {
            let run = slot.run;
            if offset < run.len {
                return Some(ID::new(run.id.client, run.id.clock + offset));
            }
            offset -= run.len;
        }
        None
    }

    fn location(&self, id: ID) -> (u32, bool) {
        let mut offset = 0;
        for &Slot { run, live } in &self.0 {
            if run.id.client == id.client
                && (run.id.clock..run.id.clock + run.len).contains(&id.clock)
            {
                return (offset, live);
            }
            if live {
                offset += run.len;
            }
        }
        unreachable!("Folio item ID");
    }

    /// Delete ranges and put new runs in their place, in one pass. The ranges
    /// are sorted, disjoint offsets before the change. Returns the item before
    /// each range and the runs deleted from it.
    fn splice(&mut self, splices: &[(Range<u32>, Option<Run>)]) -> Vec<(Option<ID>, Vec<Run>)> {
        let mut old = std::mem::take(&mut self.0).into_iter();
        let mut next = old.next();
        let new = &mut self.0;
        new.reserve(old.len() + 1 + 2 * splices.len());
        let mut offset = 0;
        let mut before = None;
        let mut output = Vec::with_capacity(splices.len());
        for (range, run) in splices {
            let mut removed = Vec::new();
            let mut at = before;
            while let Some(slot) = next
                && offset < range.end
            {
                if !slot.live {
                    new.push(slot);
                    next = old.next();
                    continue;
                }
                let kept = offset < range.start;
                let end = if kept { range.start } else { range.end };
                let part = slot.run.slice(0..slot.run.len.min(end - offset));
                new.push(Slot {
                    run: part,
                    live: kept,
                });
                before = Some(part.last());
                if kept {
                    at = before;
                } else {
                    removed.push(part);
                }
                offset += part.len;
                next = slot.after(part.len).or_else(|| old.next());
            }
            if let &Some(run) = run {
                // New text goes after what was deleted here before.
                while let Some(slot) = next
                    && !slot.live
                {
                    new.push(slot);
                    next = old.next();
                }
                // Sequential typing allocates successive IDs.
                if let Some(left) = new.last_mut()
                    && left.live
                    && left.run.id.client == run.id.client
                    && left.run.id.clock + left.run.len == run.id.clock
                {
                    left.run.len += run.len;
                } else {
                    new.push(Slot { run, live: true });
                }
            }
            output.push((at, removed));
        }
        new.extend(next);
        new.extend(old);
        output
    }

    /// Bring back deleted runs, where they were. The runs are sorted.
    fn restore(&mut self, runs: &[Run]) {
        let old = std::mem::take(&mut self.0);
        self.0.reserve(old.len() + 2 * runs.len());
        for slot in old {
            let mut rest = Some(slot);
            while let Some(slot) = rest {
                let (id, len) = (slot.run.id, slot.run.len);
                let run = runs.get(first_past(runs, id)).filter(|run| {
                    !slot.live && run.id.client == id.client && run.id.clock < id.clock + len
                });
                let (len, live) = match run {
                    None => (len, slot.live),
                    Some(run) if run.id.clock > id.clock => (run.id.clock - id.clock, false),
                    Some(run) => (len.min(run.id.clock + run.len - id.clock), true),
                };
                self.0.push(Slot {
                    run: slot.run.slice(0..len),
                    live,
                });
                rest = slot.after(len);
            }
        }
    }

    /// What reverses a batch of changes, as splices of the text as it is now.
    fn reversal(&self, batch: Vec<Inverse>) -> Vec<Splice> {
        let mut runs = Vec::new();
        let mut places = Vec::new();
        for (index, inverse) in batch.iter().enumerate() {
            runs.extend(inverse.remove.iter().map(|&run| (run, index)));
            // What comes back stands where it was, also if others wrote around it.
            let own = inverse.restored.first().map(|run| run.id);
            places.extend(own.or(inverse.at).map(|at| (at, index)));
        }
        runs.sort_unstable_by_key(|(run, _)| run.id);
        places.sort_unstable();
        let (runs, owners): (Vec<Run>, Vec<usize>) = runs.into_iter().unzip();
        let mut found = vec![(0, Vec::<Range<u32>>::new()); batch.len()];
        let mut offset = 0;
        for &Slot { run, live } in &self.0 {
            let start = run.id.clock;
            let end = start + run.len;
            for &(id, index) in &places[places.partition_point(|&(id, _)| id < run.id)..] {
                if id.client != run.id.client || id.clock >= end {
                    break;
                }
                found[index].0 = offset + if live { id.clock - start + 1 } else { 0 };
            }
            if !live {
                continue;
            }
            for index in first_past(&runs, run.id)..runs.len() {
                let target = runs[index];
                if target.id.client != run.id.client || target.id.clock >= end {
                    break;
                }
                let from = target.id.clock.max(start) - start;
                let to = (target.id.clock + target.len).min(end) - start;
                let range = offset + from..offset + to;
                let ranges = &mut found[owners[index]].1;
                match ranges.last_mut() {
                    Some(last) if last.end == range.start => last.end = range.end,
                    _ => ranges.push(range),
                }
            }
            offset += run.len;
        }
        let mut splices = Vec::with_capacity(batch.len());
        for (inverse, (at, ranges)) in batch.into_iter().zip(found) {
            let mut ranges = ranges.into_iter().peekable();
            let range = ranges.next_if(|range| range.start == at).unwrap_or(at..at);
            splices.push(Splice {
                range,
                text: inverse.insert,
                restored: inverse.restored,
            });
            splices.extend(ranges.map(|range| Splice {
                range,
                text: String::new(),
                restored: Vec::new(),
            }));
        }
        splices.sort_by_key(|splice| splice.range.start);
        // Text that comes back inside a range that goes stands at its end.
        let mut end = 0;
        for splice in &mut splices {
            splice.range.start = splice.range.start.max(end);
            splice.range.end = splice.range.end.max(splice.range.start);
            end = splice.range.end;
        }
        splices
    }
}

/// The first of the sorted runs that does not end before an item.
fn first_past(runs: &[Run], id: ID) -> usize {
    runs.partition_point(|run| (run.id.client, run.id.clock + run.len) <= (id.client, id.clock))
}

pub(crate) struct Buffer {
    doc: Doc,
    text: TextRef,
    delta: Rc<RefCell<Vec<Delta>>>,
    snapshot: BufferSnapshot,
    ids: Ids,
}

impl Deref for Buffer {
    type Target = BufferSnapshot;

    fn deref(&self) -> &Self::Target {
        &self.snapshot
    }
}

impl Buffer {
    pub(crate) fn new(source: &str) -> Self {
        static NEXT_DOCUMENT: AtomicU64 = AtomicU64::new(1);
        let doc = Doc::with_options(Options {
            offset_kind: OffsetKind::Utf16,
            ..Options::default()
        });
        let text = doc.get_or_insert_text(TEXT);
        let mut ids = Ids::default();
        let rope = Rope::from(source);
        if !source.is_empty() {
            text.insert(&mut doc.transact_mut_with(LOCAL), 0, source);
            let run = Run {
                id: ID::new(doc.client_id(), 0),
                len: rope.utf16_len() as u32,
            };
            Arc::make_mut(&mut ids.order).splice(&[(0..0, Some(run))]);
        }
        let delta = Rc::new(RefCell::new(Vec::new()));
        text.observe("folio-projection", {
            let delta = delta.clone();
            move |txn, event| *delta.borrow_mut() = event.delta(txn).to_vec()
        });
        Self {
            doc,
            text,
            delta,
            snapshot: BufferSnapshot {
                document: NEXT_DOCUMENT.fetch_add(1, Ordering::Relaxed),
                rope,
                generation: 0,
                preedit: 0,
                order: ids.order.clone(),
            },
            ids,
        }
    }

    pub(crate) fn snapshot(&self) -> &BufferSnapshot {
        &self.snapshot
    }

    pub(crate) fn resolve_visible(&self, anchor: Anchor) -> Option<usize> {
        if anchor.document != self.document
            || anchor.item.is_some_and(|id| !self.ids.order.location(id).1)
        {
            return None;
        }
        self.resolve(anchor)
    }

    pub(crate) fn resolve(&self, anchor: Anchor) -> Option<usize> {
        if anchor.document != self.document {
            return None;
        }
        let offset = match anchor.item.map(|id| self.ids.order.location(id)) {
            Some((offset, false)) => offset,
            _ => resolve(anchor, &self.ids, &self.text, &self.doc.transact()),
        };
        Some(self.rope.byte_of_utf16_code_unit(offset as usize))
    }

    pub(crate) fn edit(
        &mut self,
        edits: Vec<(Range<usize>, Arc<str>)>,
        fusions: &[usize],
    ) -> (Vec<Edit>, Inverses) {
        self.transact(LOCAL, |txn| {
            let splices = edits.into_iter().map(|(range, text)| Splice {
                range: txn.units(range),
                text: text.as_ref().to_owned(),
                restored: Vec::new(),
            });
            let splices = splices.collect();
            txn.apply(splices);
            let fused = fusions.iter().map(|&at| Splice {
                range: txn.units(at..at + 1),
                text: String::new(),
                restored: Vec::new(),
            });
            let fused = fused.collect();
            txn.apply(fused);
        })
    }

    pub(crate) fn reverse(&mut self, changes: Inverses) -> (Vec<Edit>, Inverses) {
        if changes.is_empty() {
            return (Vec::new(), changes);
        }
        self.transact(LOCAL, |txn| {
            for batch in changes.0.into_iter().rev() {
                let splices = txn.ids.order.reversal(batch);
                txn.apply(splices);
            }
        })
    }

    #[cfg(test)]
    pub(crate) fn authoritative_text(&self) -> String {
        use yrs::GetString;

        self.text.get_string(&self.doc.transact())
    }

    #[cfg(test)]
    pub(crate) fn peer_delete(&mut self, range: Range<usize>) -> Vec<Edit> {
        self.transact("peer", |txn| {
            txn.apply(vec![Splice {
                range: txn.units(range),
                text: String::new(),
                restored: Vec::new(),
            }]);
        })
        .0
    }

    fn transact(
        &mut self,
        origin: &str,
        edit: impl FnOnce(&mut LocalEdit<'_>),
    ) -> (Vec<Edit>, Inverses) {
        // Unshared, so that an edit copies the order only for other snapshots.
        self.snapshot.order = Arc::default();
        let mut txn = LocalEdit {
            text: &self.text,
            yrs: self.doc.transact_mut_with(origin),
            ids: &mut self.ids,
            rope: self.snapshot.rope.clone(),
            inverses: Inverses::default(),
        };
        edit(&mut txn);
        let inverses = std::mem::take(&mut txn.inverses);
        // Dropping the transaction commits it, which reports the delta.
        drop(txn);
        self.snapshot.order = self.ids.order.clone();
        let delta = self.delta.take();
        let edits = apply_delta(&mut self.snapshot.rope, delta);
        if !edits.is_empty() {
            self.snapshot.generation += 1;
        }
        (edits, inverses)
    }
}

fn anchor(document: u64, order: &Order, offset: u32, assoc: Assoc) -> Anchor {
    let item = match assoc {
        Assoc::Before => offset.checked_sub(1).and_then(|offset| order.at(offset)),
        Assoc::After => order.at(offset),
    };
    Anchor {
        document,
        item,
        assoc,
    }
}

fn resolve(anchor: Anchor, ids: &Ids, text: &TextRef, txn: &impl ReadTxn) -> u32 {
    let sticky = match anchor.item {
        Some(id) => StickyIndex::from_id(ids.latest(id), anchor.assoc),
        None => StickyIndex::from_type(txn, text, anchor.assoc),
    };
    sticky.get_offset(txn).expect("Folio text anchor").index
}

struct LocalEdit<'a> {
    text: &'a TextRef,
    yrs: TransactionMut<'a>,
    ids: &'a mut Ids,
    rope: Rope,
    inverses: Inverses,
}

impl LocalEdit<'_> {
    fn units(&self, range: Range<usize>) -> Range<u32> {
        let unit = |byte| self.rope.utf16_code_unit_of_byte(byte) as u32;
        unit(range.start)..unit(range.end)
    }

    /// Apply sorted, disjoint splices in one pass over the text, however many
    /// there are.
    fn apply(&mut self, mut splices: Vec<Splice>) {
        splices.retain(|splice| !splice.range.is_empty() || !splice.text.is_empty());
        if splices.is_empty() {
            return;
        }
        let mut item = ID::new(
            self.yrs.doc().client_id(),
            ReadTxn::store(&self.yrs).get_local_state(),
        );
        let mut delta: Vec<Delta<In>> = Vec::with_capacity(3 * splices.len());
        let mut changes = Vec::with_capacity(splices.len());
        let mut restored = Vec::new();
        let mut at = 0;
        for splice in &splices {
            let Range { start, end } = splice.range;
            if start > at {
                delta.push(Delta::retain(start - at));
            }
            if end > start {
                delta.push(Delta::delete(end - start));
            }
            at = end;
            let len = splice.text.encode_utf16().count() as u32;
            if len > 0 {
                delta.push(Delta::insert(splice.text.as_str()));
            }
            let new = (len > 0 && splice.restored.is_empty()).then_some(Run { id: item, len });
            changes.push((start..end, new));
            if new.is_some() {
                item.clock += len;
            }
            for &run in &splice.restored {
                self.ids.alias(run, item);
                item.clock += run.len;
                restored.push(run);
            }
        }
        self.text.apply_delta(&mut self.yrs, delta);

        let order = Arc::make_mut(&mut self.ids.order);
        let removed = order.splice(&changes);
        if !restored.is_empty() {
            restored.sort_unstable_by_key(|run| run.id);
            order.restore(&restored);
        }

        let old = self.rope.clone();
        let mut shift = 0;
        let mut batch = Vec::with_capacity(splices.len());
        for ((splice, (_, new)), (at, removed)) in splices.into_iter().zip(changes).zip(removed) {
            let start = old.byte_of_utf16_code_unit(splice.range.start as usize);
            let end = old.byte_of_utf16_code_unit(splice.range.end as usize);
            let place = |byte: usize| byte.strict_add_signed(shift);
            self.rope.replace(place(start)..place(end), &splice.text);
            shift += splice.text.len() as isize - (end - start) as isize;
            batch.push(Inverse {
                at,
                remove: new.map_or(splice.restored, |run| vec![run]),
                insert: old.byte_slice(start..end).to_string(),
                restored: removed,
            });
        }
        self.inverses.0.push(batch);
    }
}

fn apply_delta(rope: &mut Rope, delta: Vec<Delta>) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut text = String::new();
    let mut old = 0;
    let mut new = 0;
    let mut deleted = 0;
    let mut flush = |rope: &mut Rope,
                     old: &mut usize,
                     new: &mut usize,
                     deleted: &mut usize,
                     text: &mut String| {
        if *deleted != 0 || !text.is_empty() {
            edits.push(Edit {
                old: *old..*old + *deleted,
                new: *new..*new + text.len(),
            });
            rope.replace(*new..*new + *deleted, text.as_str());
            *old += *deleted;
            *new += text.len();
            *deleted = 0;
            text.clear();
        }
    };
    for delta in delta {
        match delta {
            Delta::Retain(units, _) => {
                flush(rope, &mut old, &mut new, &mut deleted, &mut text);
                let utf16 = rope.utf16_code_unit_of_byte(new) + units as usize;
                let end = rope.byte_of_utf16_code_unit(utf16);
                old += end - new;
                new = end;
            }
            Delta::Deleted(units) => {
                let utf16 = rope.utf16_code_unit_of_byte(new + deleted) + units as usize;
                deleted = rope.byte_of_utf16_code_unit(utf16) - new;
            }
            Delta::Inserted(Out::Any(Any::String(insert)), _) => text.push_str(&insert),
            Delta::Inserted(_, _) => unreachable!("Folio Y.Text contains only plain text"),
        }
    }
    flush(rope, &mut old, &mut new, &mut deleted, &mut text);
    edits
}
