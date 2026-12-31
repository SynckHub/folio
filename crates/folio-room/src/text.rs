//! The text of a document in a room.

use crop::Rope;
use folio_format::{
    commands::Edit,
    edits::{self, apply, transform},
    merge::rebase,
};

/// The edits in a text, or a new one.
pub(crate) fn edited(rope: &Rope, edits: &[Edit]) -> Rope {
    let mut rope = rope.clone();
    for (range, with) in edits.iter().rev() {
        rope.replace(range.clone(), with);
    }
    rope
}

/// Whether these are edits of this text, in order, whoever they come from.
pub(crate) fn fits(rope: &Rope, edits: &[Edit]) -> bool {
    let is_edge = |at: usize| at <= rope.byte_len() && rope.is_char_boundary(at);
    let mut last = 0;
    edits.iter().all(|(range, _)| {
        let is_after = last <= range.start && range.start <= range.end;
        last = range.end;
        is_after && is_edge(range.start) && is_edge(range.end)
    })
}

/// The first and the last line that each edit touches.
fn lines(rope: &Rope, edits: &[Edit]) -> Vec<(usize, usize)> {
    let line = |at: usize| rope.line_of_byte(at);
    let lines = edits.iter();
    lines.map(|(r, _)| (line(r.start), line(r.end))).collect()
}

/// Whether both touch some line.
fn meet(rope: &Rope, theirs: &[Edit], mine: &[Edit]) -> bool {
    let (theirs, mine) = (lines(rope, theirs), lines(rope, mine));
    let mut theirs = theirs.iter().peekable();
    mine.iter().any(|mine| {
        while theirs.peek().is_some_and(|theirs| theirs.1 < mine.0) {
            theirs.next();
        }
        theirs.peek().is_some_and(|theirs| theirs.0 <= mine.1)
    })
}

/// My edits of `base` after theirs. What both did to the same lines is brought together by its
/// meaning, and elsewhere mine only have to find their place.
pub(crate) fn over(base: &Rope, theirs: &[Edit], mine: &[Edit]) -> Vec<Edit> {
    match meet(base, theirs, mine) {
        true => rebase(&base.to_string(), theirs, mine),
        false => transform(mine, theirs),
    }
}

/// What turns one state into another, as `guess` says if that is right: from the texts alone
/// nobody can tell which of two equal words was written.
pub fn edits_between(old: &str, new: &str, guess: Vec<Edit>) -> Vec<Edit> {
    match old == new {
        true => Vec::new(),
        false => between(&Rope::from(old), &Rope::from(new), guess),
    }
}

/// The same.
pub(crate) fn between(old: &Rope, new: &Rope, guess: Vec<Edit>) -> Vec<Edit> {
    if old == new {
        return Vec::new();
    }
    if fits(old, &guess) && edited(old, &guess) == *new {
        return guess;
    }
    let (old, new) = (old.to_string(), new.to_string());
    let edits = edits::difference(&old, &new);
    debug_assert_eq!(apply(&old, &edits), new);
    edits
}
