//! Which row or column is which, for as long as a book is open: it says where a line is after
//! others were put in, taken away or moved. None of it is in the file.

use std::{
    ops::Range,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use sheet_format::{MAX_COLUMNS, MAX_ROWS};

/// A number of something new that only one book knows, and that makes no difference to anybody
/// else. The first time that the thing is made gives it, so that it gets the same one again.
#[derive(Clone, Debug)]
pub(crate) struct Local<T>(OnceLock<T>);

impl<T> Default for Local<T> {
    fn default() -> Self {
        Self(OnceLock::new())
    }
}

impl<T> From<T> for Local<T> {
    fn from(value: T) -> Self {
        Self(OnceLock::from(value))
    }
}

impl<T> Local<T> {
    pub fn get(&self) -> Option<&T> {
        self.0.get()
    }

    pub fn get_or(&self, make: impl FnOnce() -> T) -> &T {
        self.0.get_or_init(make)
    }
}

impl<T> PartialEq for Local<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Gives each number once, also after going back to an earlier state.
#[derive(Clone, Debug, Default)]
pub(crate) struct Counters {
    /// Of columns and tabs, items, and sections.
    pub key: Arc<AtomicU32>,
    pub item: Arc<AtomicU32>,
    pub section: Arc<AtomicU32>,
    line: Arc<AtomicU64>,
}

impl PartialEq for Counters {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

pub(crate) fn next(counter: &AtomicU32) -> u32 {
    counter.fetch_add(1, Ordering::Relaxed) + 1
}

/// The keys of lines that were there at first are their numbers.
const LATER: u64 = 1 << 32;

/// How far the numbers of what is in a section were given.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Counts {
    key: u32,
    item: u32,
    line: u64,
}

impl Counters {
    pub fn counts(&self) -> Counts {
        Counts {
            key: self.key.load(Ordering::Relaxed),
            item: self.item.load(Ordering::Relaxed),
            line: self.line.load(Ordering::Relaxed),
        }
    }

    /// Gives these numbers again, for the same thing as the first time.
    pub fn go_back_to(&self, counts: Counts) {
        self.key.store(counts.key, Ordering::Relaxed);
        self.item.store(counts.item, Ordering::Relaxed);
        self.line.store(counts.line, Ordering::Relaxed);
    }

    /// Goes on after these numbers.
    pub fn go_on_from(&self, counts: Counts) {
        self.key.fetch_max(counts.key, Ordering::Relaxed);
        self.item.fetch_max(counts.item, Ordering::Relaxed);
        self.line.fetch_max(counts.line, Ordering::Relaxed);
    }

    pub fn lines(&self, count: u32) -> u64 {
        LATER + self.line.fetch_add(u64::from(count), Ordering::Relaxed)
    }

    pub fn new_section(&self) -> u32 {
        next(&self.section) + 1
    }

    pub fn new_lines(&self, count: u32) -> Vec<(u64, u32)> {
        vec![(self.lines(count), count)]
    }

    /// Whether they are those of the same book.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.line, &other.line)
    }
}

/// Neighbours whose keys follow each other.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    key: u64,
    len: u32,
    /// It was deleted. Where it was still says where something beside it is.
    gone: bool,
}

/// The rows or the columns of a section, in order, from 1. A grid has as many as there can be, so
/// that one after its end is the same one for everybody.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Lines(Vec<Run>);

/// Where a line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum At {
    Here(u32),
    /// It is gone. The first one after it that is there, or one past the end.
    Before(u32),
}

impl Lines {
    pub fn first(count: u32) -> Self {
        Self::of(1, count)
    }

    fn of(key: u64, len: u32) -> Self {
        let gone = false;
        Self(vec![Run { key, len, gone }])
    }

    pub fn from_keys(keys: impl Iterator<Item = u64>) -> Self {
        let mut lines = Self::default();
        for key in keys {
            lines.push(key, 1, false);
        }
        lines
    }

    /// The key of each.
    pub fn all(&self) -> Vec<u64> {
        let there = self.0.iter().filter(|run| !run.gone);
        there.flat_map(|run| run.key..run.end()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn count(&self) -> u32 {
        let there = self.0.iter().filter(|run| !run.gone);
        there.map(|run| run.len).sum()
    }

    fn push(&mut self, key: u64, len: u32, gone: bool) {
        match self.0.last_mut() {
            _ if len == 0 => {}
            Some(last) if last.gone == gone && last.key + u64::from(last.len) == key => {
                last.len += len;
            }
            _ => self.0.push(Run { key, len, gone }),
        }
    }

    fn tidy(&mut self) {
        for run in std::mem::take(&mut self.0) {
            self.push(run.key, run.len, run.gone);
        }
    }

    /// Where the run is that has the line `at`, or the place after all that are there, cut there.
    fn cut(&mut self, at: u32) -> usize {
        let mut left = at - 1;
        for index in 0..self.0.len() {
            let run = &self.0[index];
            if run.gone {
                continue;
            }
            if left == 0 {
                return index;
            }
            if left < run.len {
                let rest = Run {
                    key: run.key + u64::from(left),
                    len: run.len - left,
                    gone: false,
                };
                self.0[index].len = left;
                self.0.insert(index + 1, rest);
                return index + 1;
            }
            left -= run.len;
        }
        self.0.len()
    }

    /// Where something goes that stands right after the line before `at`.
    fn after(&mut self, at: u32) -> usize {
        let mut index = self.cut(at);
        while index > 0 && self.0[index - 1].gone {
            index -= 1;
        }
        index
    }

    pub fn insert(&mut self, at: u32, keys: &[(u64, u32)]) {
        // One that comes back leaves no place behind.
        for (key, len) in keys {
            self.forget(*key..*key + u64::from(*len));
        }
        let index = self.after(at);
        let new = keys.iter().map(|&(key, len)| Run {
            key,
            len,
            gone: false,
        });
        self.0.splice(index..index, new);
        self.tidy();
    }

    fn forget(&mut self, keys: Range<u64>) {
        if !self
            .0
            .iter()
            .any(|run| run.gone && run.key < keys.end && keys.start < run.end())
        {
            return;
        }
        for run in std::mem::take(&mut self.0) {
            if !run.gone {
                self.0.push(run);
                continue;
            }
            let before = run.key..run.end().min(keys.start);
            let after = run.key.max(keys.end)..run.end();
            for left in [before, after] {
                if left.start < left.end {
                    self.push(left.start, (left.end - left.start) as u32, true);
                }
            }
        }
    }

    /// Where a line is that is there.
    pub fn position(&self, key: u64) -> Option<u32> {
        let mut at = 1;
        for run in self.0.iter().filter(|run| !run.gone) {
            if (run.key..run.end()).contains(&key) {
                return Some(at + (key - run.key) as u32);
            }
            at += run.len;
        }
        None
    }

    /// The keys of some lines, from one on.
    pub fn keys(&self, at: u32, count: u32) -> Vec<(u64, u32)> {
        let mut keys = Vec::new();
        let (from, to) = (at - 1, at - 1 + count);
        let mut passed = 0;
        for run in self.0.iter().filter(|run| !run.gone) {
            let first = from.max(passed);
            let last = to.min(passed + run.len);
            if first < last {
                keys.push((run.key + u64::from(first - passed), last - first));
            }
            passed += run.len;
            if passed >= to {
                break;
            }
        }
        keys
    }

    pub fn delete(&mut self, at: u32, count: u32) {
        let first = self.cut(at);
        let end = self.cut(at + count);
        for run in &mut self.0[first..end] {
            run.gone = true;
        }
        self.tidy();
    }

    /// `to` is where the first of them is afterwards.
    pub fn move_to(&mut self, first: u32, count: u32, to: u32) {
        let start = self.cut(first);
        let end = self.cut(first + count);
        let mut moved = Vec::new();
        let mut stay = Vec::new();
        for run in self.0.drain(start..end) {
            match run.gone {
                true => stay.push(run),
                false => moved.push(run),
            }
        }
        self.0.splice(start..start, stay);
        let index = self.after(to);
        self.0.splice(index..index, moved);
        self.tidy();
    }

    /// Those from `first` on stand in another order: `order` says which of them is in each place.
    pub fn order(&mut self, first: u32, order: &[u32]) {
        let start = self.cut(first);
        let end = self.cut(first + order.len() as u32);
        // One that is gone goes along with the one before it.
        let mut each: Vec<(u64, Vec<Run>)> = Vec::new();
        let mut head = Vec::new();
        for run in self.0.drain(start..end) {
            match (run.gone, each.last_mut()) {
                (true, Some((_, after))) => after.push(run),
                (true, None) => head.push(run),
                (false, _) => {
                    let keys = run.key..run.end();
                    each.extend(keys.map(|key| (key, Vec::new())));
                }
            }
        }
        let mut new = Self(head);
        for old in order {
            let Some((key, after)) = each.get_mut(*old as usize) else {
                continue;
            };
            new.push(*key, 1, false);
            for run in std::mem::take(after) {
                new.push(run.key, run.len, true);
            }
        }
        self.0.splice(start..start, new.0);
        self.tidy();
    }
}

impl Run {
    fn end(&self) -> u64 {
        self.key + u64::from(self.len)
    }
}

/// Where the lines of one state are in another one.
pub(crate) struct Way {
    /// Whether every line is where it was.
    pub is_same: bool,
    /// By the numbers of the lines in the first state.
    from: Vec<(u32, u32, u64)>,
    /// By key, with the number of the first one, or of what comes after it if it is gone.
    to: Vec<(u64, u32, At)>,
    back: Vec<(u32, u32, u64)>,
}

fn numbered(lines: &Lines) -> Vec<(u32, u32, u64)> {
    let mut at = 1;
    let there = lines.0.iter().filter(|run| !run.gone);
    let there = there.map(|run| {
        at += run.len;
        (at - run.len, run.len, run.key)
    });
    there.collect()
}

fn key_of(numbered: &[(u32, u32, u64)], line: u32) -> Option<u64> {
    let index = numbered.partition_point(|(at, _, _)| *at <= line);
    let (at, len, key) = *numbered.get(index.checked_sub(1)?)?;
    (line - at < len).then(|| key + u64::from(line - at))
}

impl Way {
    pub fn new(from: &Lines, to: &Lines) -> Self {
        if from == to {
            return Self {
                is_same: true,
                from: Vec::new(),
                to: Vec::new(),
                back: Vec::new(),
            };
        }
        let mut at = 1;
        let places = to.0.iter().map(|run| match run.gone {
            true => (run.key, run.len, At::Before(at)),
            false => {
                at += run.len;
                (run.key, run.len, At::Here(at - run.len))
            }
        });
        let mut places: Vec<_> = places.collect();
        places.sort_unstable_by_key(|(key, _, _)| *key);
        Self {
            is_same: false,
            from: numbered(from),
            to: places,
            back: numbered(to),
        }
    }

    pub fn place(&self, line: u32) -> Option<At> {
        if self.is_same {
            return Some(At::Here(line));
        }
        let key = key_of(&self.from, line)?;
        let index = self.to.partition_point(|(first, _, _)| *first <= key);
        let (first, len, at) = *self.to.get(index.checked_sub(1)?)?;
        let along = key - first;
        (along < u64::from(len)).then(|| match at {
            At::Here(at) => At::Here(at + along as u32),
            gone => gone,
        })
    }

    pub fn here(&self, line: u32) -> Option<u32> {
        match self.place(line)? {
            At::Here(line) => Some(line),
            At::Before(_) => None,
        }
    }

    /// A stretch of lines: what is left of it.
    pub fn stretch(&self, first: u32, last: u32) -> Option<(u32, u32)> {
        if self.is_same {
            return Some((first, last));
        }
        let start = match self.place(first)? {
            At::Here(at) | At::Before(at) => at,
        };
        let end = match self.place(last) {
            Some(At::Here(at)) => at,
            Some(At::Before(at)) => at - 1,
            // It went past the end of the sheet.
            None => self.back.last().map(|(at, len, _)| at + len - 1)?,
        };
        let both_moved = self.here(first).is_some() && self.here(last).is_some();
        if start <= end {
            return Some((start, end));
        }
        if both_moved {
            return Some((end, start));
        }
        self.left(first, last)
    }

    /// The first and the last line that is still there of some that went to other places.
    pub fn left(&self, first: u32, last: u32) -> Option<(u32, u32)> {
        let left = self.split(first, last);
        let start = left.iter().map(|(first, _, _)| *first).min()?;
        Some((start, left.iter().map(|(_, last, _)| *last).max()?))
    }

    /// Where lines that stand together are now, in stretches: the first and the last of each,
    /// and where its first one was.
    pub fn split(&self, first: u32, last: u32) -> Vec<(u32, u32, u32)> {
        if self.is_same {
            return vec![(first, last, first)];
        }
        let mut out: Vec<(u32, u32, u32)> = Vec::new();
        let index = self.from.partition_point(|(at, len, _)| at + len <= first);
        for (at, len, key) in &self.from[index..] {
            if *at > last {
                break;
            }
            let start = key + u64::from(first.max(*at) - at);
            let end = key + u64::from(last.min(at + len - 1) - at);
            let index = self
                .to
                .partition_point(|(key, len, _)| key + u64::from(*len) <= start);
            for (there, len, place) in &self.to[index..] {
                if *there > end {
                    break;
                }
                let At::Here(place) = *place else { continue };
                let (one, other) = (start.max(*there), end.min(there + u64::from(*len) - 1));
                let from = at + (one - key) as u32;
                let (one, other) = ((one - there) as u32 + place, (other - there) as u32 + place);
                match out.last_mut() {
                    Some((first, last, was)) if *last + 1 == one && from - *was == one - *first => {
                        *last = other;
                    }
                    _ => out.push((one, other, from)),
                }
            }
        }
        out
    }

    /// The lines from which on others are somewhere else than those before them.
    pub fn cuts(&self) -> Vec<u32> {
        let Some((at, len, _)) = self.from.last() else {
            return Vec::new();
        };
        let end = at + len;
        let mut cuts = vec![end];
        for (first, last, was) in self.split(1, end - 1) {
            cuts.extend([was, was + last - first + 1]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        cuts
    }

    /// Where something goes that stands right after the line before `at`.
    pub fn insertion(&self, at: u32) -> u32 {
        // A line that only the first state has leaves the one before it.
        match (1..at).rev().find_map(|line| self.place(line)) {
            Some(At::Here(line)) => line + 1,
            Some(At::Before(line)) => line,
            None => 1,
        }
    }

    /// The same, after those that are only in the second state and were put there.
    pub fn insertion_after_new(&self, at: u32) -> u32 {
        let mut line = self.insertion(at);
        let index = self.back.partition_point(|(at, len, _)| at + len <= line);
        for (first, len, key) in &self.back[index..] {
            if *first > line {
                break;
            }
            let start = key + u64::from(line - first);
            let end = key + u64::from(*len);
            // The first one of these that the first state has.
            let there = self.from.iter().filter_map(|(_, len, key)| {
                let first = start.max(*key);
                (first < end.min(key + u64::from(*len))).then_some(first)
            });
            let new = there.min().unwrap_or(end) - start;
            line += new as u32;
            if start + new < end {
                break;
            }
        }
        line
    }

    /// A line past the last one is as far from that as it was.
    pub fn beyond(&self, line: u32) -> u32 {
        let end = |lines: &[(u32, u32, u64)]| lines.last().map_or(0, |(at, len, _)| at + len - 1);
        (line + end(&self.back)).saturating_sub(end(&self.from))
    }
}

/// Something that is done to the lines of a section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LineOp {
    Insert {
        rows: bool,
        at: u32,
        count: u32,
        /// Those that they had, when they come back.
        #[serde(skip)]
        keys: Local<Vec<(u64, u32)>>,
    },
    Delete {
        rows: bool,
        at: u32,
        count: u32,
    },
    /// `to` is where the first of them is afterwards.
    Move {
        rows: bool,
        first: u32,
        count: u32,
        to: u32,
    },
    /// Which record of a table stands in each place, from 0.
    Order(Vec<u32>),
    AddColumn {
        at: u32,
        name: String,
        #[serde(skip)]
        key: Local<u32>,
    },
    DeleteColumn {
        at: u32,
    },
    RenameColumn {
        at: u32,
        name: String,
    },
}

/// The lines of a section.
#[derive(Clone, Debug, Default)]
pub(crate) struct Kept {
    pub rows: Lines,
    pub columns: Lines,
}

/// Two books that hold the same are the same, however they came to it.
impl PartialEq for Kept {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Kept {
    pub fn of_grid() -> Self {
        Self {
            rows: Lines::first(MAX_ROWS),
            columns: Lines::first(MAX_COLUMNS),
        }
    }

    pub fn of(&self, rows: bool) -> &Lines {
        if rows { &self.rows } else { &self.columns }
    }

    fn of_mut(&mut self, rows: bool) -> &mut Lines {
        if rows {
            &mut self.rows
        } else {
            &mut self.columns
        }
    }

    /// Does it to the lines, with new keys for those that have none.
    pub fn apply(&mut self, op: &LineOp, counters: &Counters) {
        match op {
            LineOp::Insert {
                rows,
                at,
                count,
                keys,
            } => {
                let keys = keys.get_or(|| counters.new_lines(*count));
                self.of_mut(*rows).insert(*at, keys);
            }
            LineOp::Delete { rows, at, count } => self.of_mut(*rows).delete(*at, *count),
            LineOp::Move {
                rows,
                first,
                count,
                to,
            } => self.of_mut(*rows).move_to(*first, *count, *to),
            LineOp::Order(order) => self.rows.order(2, order),
            LineOp::AddColumn { at, key, .. } => {
                let key = *key.get_or(|| next(&counters.key));
                self.columns.insert(*at, &[(u64::from(key), 1)]);
            }
            LineOp::DeleteColumn { at } => self.columns.delete(*at, 1),
            LineOp::RenameColumn { .. } => {}
        }
    }
}

/// More pieces than this are a table that was sorted.
const PIECES: usize = 64;

/// What makes some lines of others: they move, then new ones come, and then others go.
pub(crate) fn steps(from: &Lines, to: &Lines, rows: bool) -> Vec<LineOp> {
    if from == to {
        return Vec::new();
    }
    let count = to.count();
    let pieces = match count {
        0 => Vec::new(),
        _ => Way::new(to, from).split(1, count),
    };
    let mut now = from.clone();
    let mut ops = Vec::new();
    let keys_of = |(first, last, _): &(u32, u32, u32)| from.keys(*first, last - first + 1);
    let is_in_order = pieces.windows(2).all(|pair| pair[0].1 < pair[1].0);
    if !is_in_order && pieces.len() > PIECES && rows {
        let there: Vec<u32> = pieces.iter().flat_map(|(a, b, _)| *a..=*b).collect();
        let mut is_there = vec![false; from.count() as usize + 1];
        there
            .iter()
            .for_each(|line| is_there[*line as usize] = true);
        let gone = (1..=from.count()).filter(|line| !is_there[*line as usize]);
        // The first row of a table has the names of its columns.
        let order = there.iter().copied().chain(gone).skip(1);
        let order: Vec<u32> = order.map(|line| line - 2).collect();
        now.order(2, &order);
        ops.push(LineOp::Order(order));
    } else if !is_in_order {
        let stay = longest(&pieces);
        let mut before = 0;
        for (piece, stays) in pieces.iter().zip(stay) {
            for (key, len) in keys_of(piece) {
                let first = now.position(key).expect("it is there");
                let to = if first < before {
                    before + 1 - len
                } else {
                    before + 1
                };
                if !stays && first != to {
                    now.move_to(first, len, to);
                    let count = len;
                    ops.push(LineOp::Move {
                        rows,
                        first,
                        count,
                        to,
                    });
                }
                before = now.position(key).expect("it is there") + len - 1;
            }
        }
    }
    let mut at = 1;
    let mut old = pieces
        .iter()
        .map(|(first, last, was)| (*was, was + last - first));
    let mut next = old.next();
    while at <= count {
        match next {
            Some((first, last)) if first == at => {
                at = last + 1;
                next = old.next();
            }
            _ => {
                let end = next.map_or(count + 1, |(first, _)| first);
                let keys = to.keys(at, end - at);
                // After the one that is before it, which can have others after it that go.
                let place = match at {
                    1 => 1,
                    _ => {
                        let (key, _) = to.keys(at - 1, 1)[0];
                        now.position(key).expect("it is there") + 1
                    }
                };
                now.insert(place, &keys);
                let count = end - at;
                let keys = keys.into();
                ops.push(LineOp::Insert {
                    rows,
                    at: place,
                    count,
                    keys,
                });
                at = end;
            }
        }
    }
    let total = now.count();
    let left = Way::new(to, &now).split(1, count.max(1));
    let mut left: Vec<(u32, u32)> = left.into_iter().map(|(a, b, _)| (a, b)).collect();
    left.sort_unstable();
    let mut end = total + 1;
    for (first, last) in left.into_iter().rev().chain([(0, 0)]) {
        if last + 1 < end {
            let (at, count) = (last + 1, end - last - 1);
            ops.push(LineOp::Delete { rows, at, count });
        }
        end = first;
    }
    ops
}

/// Which of some pieces stay where they are while the others move: many lines, in order.
fn longest(pieces: &[(u32, u32, u32)]) -> Vec<bool> {
    let mut best: Vec<(u32, Option<usize>)> = Vec::with_capacity(pieces.len());
    for (index, (first, last, _)) in pieces.iter().enumerate() {
        let before = (0..index).filter(|before| pieces[*before].1 < *first);
        let before = before.max_by_key(|before| best[*before].0);
        let length = before.map_or(0, |before| best[before].0);
        best.push((length + last - first + 1, before));
    }
    let mut stays = vec![false; pieces.len()];
    let mut at = (0..best.len()).max_by_key(|index| best[*index].0);
    while let Some(index) = at {
        stays[index] = true;
        at = best[index].1;
    }
    stays
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_found_after_others_moved() {
        let first = Lines::first(10);
        let mut now = first.clone();
        now.insert(3, &[(100, 2)]);
        assert_eq!(now.all(), [1, 2, 100, 101, 3, 4, 5, 6, 7, 8, 9, 10]);
        now.delete(6, 2);
        assert_eq!(now.all(), [1, 2, 100, 101, 3, 6, 7, 8, 9, 10]);
        let way = Way::new(&first, &now);
        assert_eq!(way.place(3), Some(At::Here(5)));
        assert_eq!(way.place(4), Some(At::Before(6)));
        assert_eq!(way.stretch(2, 5), Some((2, 5)));
        assert_eq!(way.stretch(4, 5), None);
        assert_eq!(way.insertion(6), 6, "beside what is gone");
        assert_eq!(
            way.insertion_after_new(3),
            5,
            "after others that came there"
        );
        assert_eq!(way.insertion_after_new(4), 6);
        now.move_to(1, 2, 4);
        assert_eq!(now.all(), [100, 101, 3, 1, 2, 6, 7, 8, 9, 10]);
        now.move_to(4, 2, 1);
        assert_eq!(now.all(), [1, 2, 100, 101, 3, 6, 7, 8, 9, 10]);
        // What was deleted comes back in its place.
        now.insert(6, &[(4, 2)]);
        assert_eq!(now.all(), [1, 2, 100, 101, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!(Way::new(&first, &now).place(5), Some(At::Here(7)));
        now.order(2, &[2, 0, 1]);
        assert_eq!(now.all(), [1, 101, 2, 100, 3, 4, 5, 6, 7, 8, 9, 10]);
    }

    #[test]
    fn what_was_done_is_found() {
        let counters = Counters::default();
        let first = Lines::first(9);
        let mut now = first.clone();
        now.move_to(2, 3, 5);
        now.insert(4, &[(100, 2)]);
        now.delete(8, 1);
        now.insert(1, &[(200, 1)]);
        for (from, to) in [(&first, &now), (&now, &first), (&now, &now)] {
            let mut kept = Kept {
                rows: from.clone(),
                ..Default::default()
            };
            for op in steps(from, to, true) {
                kept.apply(&op, &counters);
            }
            assert_eq!(kept.rows.all(), to.all());
        }
        assert_eq!(steps(&first, &now, true).len(), 5);
        assert!(steps(&now, &now, true).is_empty());
    }
}
