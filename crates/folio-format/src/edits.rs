//! Edits of a text that other people edit too. A list of edits is sorted, and its ranges are
//! places in the text before all of them, which never overlap.

use std::{collections::HashMap, hash::Hash, ops::Range};

use similar::{Algorithm, DiffTag, capture_diff_slices};

use crate::{commands::Edit, compare::split_words};

/// The text after the edits.
pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, new) in edits {
        out.push_str(&text[at..range.start]);
        out.push_str(new);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Whether the edits can be made in this text.
pub fn fits(text: &str, edits: &[Edit]) -> bool {
    let mut at = 0;
    edits.iter().all(|(range, _)| {
        let fits = at <= range.start && text.get(range.clone()).is_some();
        at = range.end;
        fits
    })
}

/// Edits without those that do nothing, and with those that touch as one.
pub fn joined(edits: impl IntoIterator<Item = Edit>) -> Vec<Edit> {
    let mut out: Vec<Edit> = Vec::new();
    for (range, new) in edits {
        if range.is_empty() && new.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some((last, text)) if last.end == range.start => {
                last.end = range.end;
                text.push_str(&new);
            }
            _ => out.push((range, new)),
        }
    }
    out
}

/// `mine` as edits of the text that `theirs` left. Text that both put in one place stands in the
/// order theirs, mine. What one wrote inside of what the other deleted stays.
pub fn transform(mine: &[Edit], theirs: &[Edit]) -> Vec<Edit> {
    let mut out = Vec::with_capacity(mine.len());
    let mut before = 0;
    let mut shift = 0isize;
    let mut place = |at: usize| {
        while let Some((range, new)) = theirs.get(before).filter(|(range, _)| range.end <= at) {
            shift += new.len() as isize - range.len() as isize;
            before += 1;
        }
        let (at, new) = match theirs.get(before) {
            Some((range, new)) if range.start < at => (range.start, new.len()),
            _ => (at, 0),
        };
        at.checked_add_signed(shift).expect("a place") + new
    };
    for (range, new) in mine {
        let start = place(range.start);
        out.push((start..start, new.clone()));
        // Only what is still there goes.
        let mut at = range.start;
        let first = theirs.partition_point(|(their, _)| their.end <= at);
        let within = theirs[first..].iter().map(|(their, _)| their.clone());
        let within = within.take_while(|their| their.start < range.end);
        for their in within.chain([range.end..range.end]) {
            if at < their.start {
                let start = place(at);
                out.push((start..start + their.start - at, String::new()));
            }
            at = at.max(their.end);
        }
    }
    joined(out)
}

/// Two lists of edits as one: `second` starts from the text that `first` left.
pub fn compose(first: &[Edit], second: &[Edit]) -> Vec<Edit> {
    /// What stands in the text between the two.
    enum Piece {
        Kept(Range<usize>),
        New { goes: Range<usize>, text: String },
    }
    let mut out: Vec<Edit> = Vec::new();
    let mut firsts = first.iter();
    let mut old = 0;
    // The piece that comes next, and how much of it `second` has passed.
    let mut next = || match firsts.as_slice().first() {
        Some((range, _)) if old < range.start => {
            let kept = old..range.start;
            old = range.start;
            Piece::Kept(kept)
        }
        Some((range, text)) => {
            firsts.next();
            old = range.end;
            Piece::New {
                goes: range.clone(),
                text: text.clone(),
            }
        }
        None => {
            let kept = old..usize::MAX;
            Piece::Kept(kept)
        }
    };
    let mut piece = next();
    let mut at = 0;
    for (range, new) in second {
        for (end, is_kept) in [(range.start, true), (range.end, false)] {
            while at < end {
                match &mut piece {
                    Piece::Kept(kept) => {
                        let len = kept.len().min(end - at);
                        if !is_kept {
                            out.push((kept.start..kept.start + len, String::new()));
                        }
                        kept.start += len;
                        at += len;
                        if kept.start == kept.end {
                            piece = next();
                        }
                    }
                    Piece::New { goes, text } => {
                        let len = text.len().min(end - at);
                        let kept = if is_kept { &text[..len] } else { "" };
                        out.push((goes.clone(), kept.to_owned()));
                        goes.start = goes.end;
                        text.drain(..len);
                        at += len;
                        if text.is_empty() {
                            piece = next();
                        }
                    }
                }
            }
        }
        // It stands before what is left of the piece.
        let place = match &piece {
            Piece::Kept(kept) => kept.start,
            Piece::New { goes, .. } => goes.start,
        };
        out.push((place..place, new.clone()));
    }
    loop {
        match piece {
            Piece::New { goes, text } => out.push((goes, text)),
            Piece::Kept(kept) if kept.end == usize::MAX => break,
            Piece::Kept(_) => {}
        }
        piece = next();
    }
    joined(out)
}

/// Where a place in the text is after the edits. At the place of new text it is after it if
/// `is_after`, and what was deleted leaves its places at the end of the new text.
pub fn relocate(edits: &[Edit], at: usize, is_after: bool) -> usize {
    let mut shift = 0isize;
    for (range, new) in edits {
        if at < range.start || at == range.start && !is_after {
            break;
        }
        if at < range.end {
            return range.start.saturating_add_signed(shift) + new.len();
        }
        shift += new.len() as isize - range.len() as isize;
    }
    at.saturating_add_signed(shift)
}

/// Where two lists differ. Lines that changed one for one stand alone.
pub fn hunks<T: Eq + Hash + Ord>(old: &[T], new: &[T]) -> Vec<(Range<usize>, Range<usize>)> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let most = old.len().min(new.len()) - start;
    let ends = old.iter().rev().zip(new.iter().rev()).take(most);
    let end = ends.take_while(|(a, b)| a == b).count();
    let (olds, news) = (start..old.len() - end, start..new.len() - end);
    let mut hunks = Vec::new();
    let mut put = |old_lines: Range<usize>, new_lines: Range<usize>| {
        if old_lines.len() == new_lines.len() {
            let pairs = old_lines.zip(new_lines);
            let pairs = pairs.filter(|(a, b)| old[*a] != new[*b]);
            hunks.extend(pairs.map(|(a, b)| (a..a + 1, b..b + 1)));
        } else {
            hunks.push((old_lines, new_lines));
        }
    };
    // Nobody writes this many lines at once, and to compare them would take long.
    if olds.is_empty() || news.is_empty() || olds.len().saturating_mul(news.len()) > 4_000_000 {
        put(olds, news);
        return hunks;
    }
    // What stands between the lines that stay. The numbers that `similar` gives to the others can
    // overlap.
    let (mut old_at, mut new_at) = (olds.start, news.start);
    let changes = capture_diff_slices(Algorithm::Myers, &old[olds.clone()], &new[news.clone()]);
    for change in changes
        .iter()
        .filter(|change| change.tag() == DiffTag::Equal)
    {
        let (was, now) = (change.old_range(), change.new_range());
        let (was, now) = (
            was.start + start..was.end + start,
            now.start + start..now.end + start,
        );
        if was.start < old_at || now.start < new_at {
            continue;
        }
        put(old_at..was.start, new_at..now.start);
        (old_at, new_at) = (was.end, now.end);
    }
    put(old_at..olds.end, new_at..news.end);
    hunks
}

/// The edits that make one text of another: by lines, then by words, and within a word only what
/// differs.
pub fn difference(old: &str, new: &str) -> Vec<Edit> {
    fn lines(text: &str) -> Vec<&str> {
        text.split_inclusive('\n').collect()
    }
    let mut out = Vec::new();
    pairs(0, &lines(old), &lines(new), &mut |at, old, new| {
        pairs(at, &words(old), &words(new), &mut |at, old, new| {
            let place = |range: Range<usize>| at + range.start..at + range.end;
            let letters = letters(old, new).into_iter();
            out.extend(letters.map(|(range, new)| (place(range), new)));
        });
    });
    joined(out)
}

/// What stands before the name of a file that is in the folio.
const LINK: &str = "](assets/";

/// The words of a text, in which the name of a picture is one: half of one name and half of
/// another would be no picture.
pub(crate) fn words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(LINK) {
        let (before, name) = rest.split_at(at + "](".len());
        let mut is_escaped = false;
        let end = name.find(|c| {
            let is_end = c == '\n' || c == ')' && !is_escaped;
            is_escaped = c == '\\' && !is_escaped;
            is_end
        });
        let (name, after) = name.split_at(end.unwrap_or(name.len()));
        words.extend(split_words(before));
        words.push(name);
        rest = after;
    }
    words.extend(split_words(rest));
    words
}

/// Calls `each` with what differs between two lists of pieces, and where it was.
fn pairs(start: usize, old: &[&str], new: &[&str], each: &mut dyn FnMut(usize, &str, &str)) {
    let (mut from, mut to) = (0, 0);
    let mut at = start;
    let end = (old.len()..old.len(), new.len()..new.len());
    for (olds, news) in same(old, new).into_iter().chain([end]) {
        let gone = old[from..olds.start].concat();
        if from < olds.start || to < news.start {
            each(at, &gone, &new[to..news.start].concat());
        }
        let kept = old[olds.clone()].iter().map(|piece| piece.len());
        at += gone.len() + kept.sum::<usize>();
        (from, to) = (olds.end, news.end);
    }
}

/// With so many pieces that differ, finding the fewest of them takes too long.
const MOST: usize = 1000;

type Same = (Range<usize>, Range<usize>);

/// The stretches that are the same in both, in order. How long it takes hardly depends on what
/// is in them, and what comes out does not depend on how fast the computer is: several must come
/// to the same.
fn same(old: &[&str], new: &[&str]) -> Vec<Same> {
    let myers = |old: &[&str], new: &[&str], out: &mut Vec<Same>, (from, to): (usize, usize)| {
        let ops = similar::capture_diff_slices(similar::Algorithm::Myers, old, new);
        let same = ops
            .iter()
            .filter(|op| op.tag() == similar::DiffTag::Equal)
            .map(|op| (op.old_range(), op.new_range()));
        out.extend(same.map(|(olds, news)| {
            let olds = olds.start + from..olds.end + from;
            (olds, news.start + to..news.end + to)
        }));
    };
    let mut out = Vec::new();
    if old.len().min(new.len()) <= MOST || differ_little(old, new) {
        myers(old, new, &mut out, (0, 0));
        return out;
    }
    // Between the pieces that both have only once, each stretch by itself.
    let (mut from, mut to) = (0, 0);
    let end = [(old.len(), new.len())];
    for (at, there) in only_once(old, new).into_iter().chain(end) {
        let (olds, news) = (&old[from..at], &new[to..there]);
        let pairs = olds.iter().zip(news);
        let start = pairs.take_while(|(a, b)| a == b).count();
        if start > 0 {
            out.push((from..from + start, to..to + start));
        }
        let (olds, news) = (&olds[start..], &news[start..]);
        if olds.len().min(news.len()) <= MOST && olds.len().max(news.len()) <= 10 * MOST {
            myers(olds, news, &mut out, (from + start, to + start));
        }
        if at < old.len() {
            out.push((at..at + 1, there..there + 1));
        }
        (from, to) = (at + 1, there + 1);
    }
    out
}

/// Whether one list comes from the other with at most `MOST` pieces gone or new.
fn differ_little(old: &[&str], new: &[&str]) -> bool {
    let most = MOST as isize;
    // How far the longest way comes on each diagonal.
    let mut ways = vec![0usize; 2 * MOST + 3];
    let index = |diagonal: isize| (diagonal + most + 1) as usize;
    for steps in 0..=most {
        for diagonal in (-steps..=steps).step_by(2) {
            let (before, after) = (ways[index(diagonal - 1)], ways[index(diagonal + 1)]);
            let is_down = diagonal == -steps || diagonal != steps && before < after;
            let mut at = if is_down { after } else { before + 1 };
            let Some(mut there) = at.checked_add_signed(-diagonal) else {
                continue;
            };
            while at < old.len() && there < new.len() && old[at] == new[there] {
                at += 1;
                there += 1;
            }
            if at >= old.len() && there >= new.len() {
                return true;
            }
            ways[index(diagonal)] = at;
        }
    }
    false
}

/// Where the pieces are that each list has only once: the longest row of them that has the same
/// order in both.
fn only_once(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let mut places: HashMap<&str, [(usize, usize); 2]> = HashMap::new();
    for (list, pieces) in [old, new].into_iter().enumerate() {
        for (at, piece) in pieces.iter().enumerate() {
            let place = &mut places.entry(piece).or_default()[list];
            *place = (place.0 + 1, at);
        }
    }
    let both = old.iter().filter_map(|piece| match places[piece] {
        [(1, at), (1, there)] => Some((at, there)),
        _ => None,
    });
    let both: Vec<(usize, usize)> = both.collect();
    // The last of the best row of each length, and what is before each piece in its row.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; both.len()];
    for (index, (_, there)) in both.iter().enumerate() {
        let len = ends.partition_point(|end| both[*end].1 < *there);
        before[index] = len.checked_sub(1).map(|len| ends[len]);
        match ends.get_mut(len) {
            Some(end) => *end = index,
            None => ends.push(index),
        }
    }
    let row = std::iter::successors(ends.last().copied(), |index| before[*index]);
    let mut row: Vec<_> = row.map(|index| both[index]).collect();
    row.reverse();
    row
}

/// What differs between two words. Of words that have little in common only the start and the end
/// are the same.
fn letters(old: &str, new: &str) -> Vec<Edit> {
    if [old, new].iter().any(|text| text.contains("assets/")) {
        return vec![(0..old.len(), new.to_owned())];
    }
    let same = |pairs: &mut dyn Iterator<Item = (char, char)>| -> usize {
        let same = pairs.take_while(|(a, b)| a == b);
        same.map(|(c, _)| c.len_utf8()).sum()
    };
    let start = same(&mut old.chars().zip(new.chars()));
    let (old, new) = (&old[start..], &new[start..]);
    let end = same(&mut old.chars().rev().zip(new.chars().rev()));
    let (old, new) = (&old[..old.len() - end], &new[..new.len() - end]);
    if !old.is_empty() && old.len() + new.len() < 1000 {
        let each = |text| str::char_indices(text).map(|(at, c)| &text[at..at + c.len_utf8()]);
        let (olds, news): (Vec<_>, Vec<_>) = (each(old).collect(), each(new).collect());
        let mut out = Vec::new();
        pairs(start, &olds, &news, &mut |at, old, new| {
            out.push((at..at + old.len(), new.to_owned()));
        });
        let gone: usize = out.iter().map(|(range, _)| range.len()).sum();
        if gone * 2 <= old.len() {
            return out;
        }
    }
    vec![(start..start + old.len(), new.to_owned())]
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn text() -> impl Strategy<Value = String> {
        "[a-cé \n*]{0,12}"
    }

    /// Any large text comes out in a moment, also if hardly a line stays where it was.
    #[test]
    fn large_texts_take_no_time() {
        let text = |line: &dyn Fn(usize) -> String| (0..40_000).map(line).collect::<String>();
        let old = text(&|at| format!("line {at}\n"));
        let all = [
            text(&|at| format!("other {at}\n")),
            text(&|at| format!("line {}\n", at * 7919 % 40_000)),
            text(&|at| format!("line {}\n", at % 100)),
            text(&|at| match at % 20 {
                0 => "new\n".into(),
                _ => format!("line {at}\n"),
            }),
        ];
        for new in all {
            let began = std::time::Instant::now();
            let edits = difference(&old, &new);
            assert!(fits(&old, &edits));
            assert!(apply(&old, &edits) == new);
            assert!(began.elapsed().as_secs() < 10, "{:?}", began.elapsed());
        }
        // One line of many that are the same.
        let old = "same\n".repeat(20_000);
        let new = format!("{}new\n{}", "same\n".repeat(9_000), "same\n".repeat(11_000));
        assert_eq!(difference(&old, &new).len(), 1);
    }

    #[test]
    fn the_name_of_a_picture_is_one_word() {
        let old = "See ![Logo](assets/logo.png) here.";
        let new = "See ![Logo](assets/a \\(1\\).png) there.";
        assert_eq!(
            difference(old, new),
            [
                (12..27, "assets/a \\(1\\).png".to_owned()),
                (29..29, "t".to_owned())
            ]
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        #[test]
        fn edits_can_follow_one_another(a in text(), b in text(), c in text()) {
            let first = difference(&a, &b);
            let second = difference(&b, &c);
            prop_assert_eq!(apply(&a, &first), b.clone());
            let both = compose(&first, &second);
            prop_assert!(fits(&a, &both), "{:?}", both);
            prop_assert_eq!(apply(&a, &both), c);
        }

        /// Letters of both stay, and what either deleted goes.
        #[test]
        fn edits_can_be_made_beside_others(base in text(), theirs in text(), mine in text()) {
            let theirs = difference(&base, &theirs.to_uppercase());
            let mine = difference(&base, &mine.replace('a', "1").replace('b', "2"));
            let now = apply(&base, &theirs);
            let after = transform(&mine, &theirs);
            prop_assert!(fits(&now, &after), "{:?}", after);
            let result = apply(&now, &after);
            let mut kept = vec![true; base.len()];
            for (range, _) in mine.iter().chain(&theirs) {
                kept[range.clone()].fill(false);
            }
            let kept = kept.iter().filter(|kept| **kept).count();
            let new = |edits: &[Edit]| edits.iter().map(|(_, new)| new.len()).sum::<usize>();
            prop_assert_eq!(result.len(), kept + new(&mine) + new(&theirs));
        }
    }
}
