//! What two people did to the same thing, each without knowing of the other. In a room the later
//! one wins. Where two files come together there is no later one, so somebody can choose, and
//! nothing goes without a word.

use std::collections::{BTreeMap, HashMap};

use crate::{
    compare::align,
    edits::{hunks, words},
    merge::{disagree, merge},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Mine,
    Theirs,
}

/// One thing that both changed, and not to the same. `None` is what is not there.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Clash {
    /// The identity of the part of the folio, or nothing for the folio itself.
    pub part: String,
    /// `cell`, `words` and the like.
    pub what: &'static str,
    /// For a person.
    pub place: String,
    pub base: Option<String>,
    pub mine: Option<String>,
    pub theirs: Option<String>,
    /// Only they changed it. That is asked where somebody reviews all that they did.
    pub is_alone: bool,
}

impl Clash {
    /// What is taken if nobody says anything: mine, but what one changed and the other deleted
    /// stays.
    pub fn usual(&self) -> Side {
        match self.mine {
            None => Side::Theirs,
            Some(_) => Side::Mine,
        }
    }
}

/// Says which of the two stays.
pub type Choose<'a> = dyn FnMut(Clash) -> Side + 'a;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Done {
    Added,
    Changed,
    Deleted,
    Moved,
}

/// One thing that somebody did, for a person who reads what differs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Difference {
    pub part: String,
    pub what: &'static str,
    pub place: String,
    pub done: Done,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A line that both changed, by its number from 0 in the text from before. In a review it can be
/// new too, or several new ones that stand together, or none: then it is about their order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Line {
    pub at: usize,
    pub base: Option<String>,
    pub mine: Option<String>,
    pub theirs: Option<String>,
    /// Both can stay: only somebody who reviews what theirs has is asked.
    pub is_alone: bool,
}

impl Line {
    pub fn what(&self) -> &'static str {
        match (&self.base, &self.theirs) {
            (None, None) => "order",
            _ => "words",
        }
    }
}

/// Where a line is in another version.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Place {
    at: usize,
    is_moved: bool,
}

/// Which line each one of `old` is in `new`.
fn places(old: &[&str], new: &[&str]) -> Vec<Option<Place>> {
    let mut places = vec![None; old.len()];
    let mut is_taken = vec![false; new.len()];
    let pairs = align(old, new);
    for (from, at) in &pairs {
        is_taken[*at] = true;
        places[*from] = Some(Place {
            at: *at,
            is_moved: false,
        });
    }
    // A whole line that stands elsewhere.
    let mut left: HashMap<&str, Vec<usize>> = HashMap::new();
    for at in (0..new.len()).rev().filter(|at| !is_taken[*at]) {
        left.entry(new[at]).or_default().push(at);
    }
    for (from, place) in places.iter_mut().enumerate() {
        if place.is_none()
            && !old[from].trim().is_empty()
            && let Some(at) = left.get_mut(old[from]).and_then(Vec::pop)
        {
            is_taken[at] = true;
            *place = Some(Place { at, is_moved: true });
        }
    }
    // As many other lines in the place of these are these with other words.
    let (mut from, mut to) = (0, 0);
    for (end, there) in pairs.into_iter().chain([(old.len(), new.len())]) {
        let is_open = |line: &str| !line.trim().is_empty();
        let olds = (from..end).filter(|at| places[*at].is_none() && is_open(old[*at]));
        let olds: Vec<usize> = olds.collect();
        let news = (to..there).filter(|at| !is_taken[*at] && is_open(new[*at]));
        let news: Vec<usize> = news.collect();
        if olds.len() == news.len() {
            for (from, at) in olds.into_iter().zip(news) {
                let is_moved = false;
                places[from] = Some(Place { at, is_moved });
            }
        }
        (from, to) = (end + 1, there + 1);
    }
    places
}

/// Whether two made something else of the same words.
fn meet(base: &str, mine: &str, theirs: &str) -> bool {
    let [base, mine, theirs] = [base, mine, theirs].map(words);
    let others = hunks(&base, &theirs);
    hunks(&base, &mine).iter().any(|(old, new)| {
        others.iter().any(|(other, there)| {
            let is_near = old.start < other.end && other.start < old.end;
            is_near && (old != other || mine[new.clone()] != theirs[there.clone()])
        })
    })
}

/// `own` without the words that `theirs` made something else of too, if there are any.
pub fn without_same(base: &str, own: &str, theirs: &str) -> Option<String> {
    let [base, own, theirs] = [base, own, theirs].map(words);
    let others = hunks(&base, &theirs);
    let (mut line, mut at, mut is_less) = (String::new(), 0, false);
    for (old, new) in hunks(&base, &own) {
        line.extend(base[at..old.start].iter().copied());
        at = old.end;
        let mut others = others.iter().map(|(other, _)| other);
        if others.any(|other| old.start < other.end && other.start < old.end) {
            is_less = true;
            line.extend(base[old].iter().copied());
        } else {
            line.extend(own[new].iter().copied());
        }
    }
    line.extend(base[at..].iter().copied());
    is_less.then_some(line)
}

/// One of the two versions while lines of it are settled.
struct Version<'a> {
    lines: Vec<String>,
    places: Vec<Option<Place>>,
    base: &'a [&'a str],
    /// Lines that come back, after a line of this version or before all.
    back: BTreeMap<Option<usize>, Vec<usize>>,
}

impl<'a> Version<'a> {
    fn new(base: &'a [&'a str], text: &str) -> Self {
        let lines: Vec<&str> = text.split('\n').collect();
        Self {
            places: places(base, &lines),
            lines: lines.into_iter().map(str::to_owned).collect(),
            base,
            back: BTreeMap::new(),
        }
    }

    fn line(&self, at: usize) -> Option<&str> {
        self.places[at].map(|place| self.lines[place.at].as_str())
    }

    /// Makes the line say this, wherever it is, or puts it back where it was.
    fn set(&mut self, at: usize, line: &str) {
        if let Some(place) = self.places[at] {
            line.clone_into(&mut self.lines[place.at]);
            return;
        }
        let mut before = self.places[..at].iter().rev().flatten();
        let before = before.find(|place| !place.is_moved).map(|place| place.at);
        self.back.entry(before).or_default().push(at);
    }

    /// The new lines after each line of the text from before that stands where it stood.
    fn new_lines(&self) -> BTreeMap<Option<usize>, Vec<usize>> {
        let mut is_known = vec![false; self.lines.len()];
        let mut starts = BTreeMap::new();
        for (from, place) in self.places.iter().enumerate() {
            if let Some(place) = place {
                is_known[place.at] = true;
                if !place.is_moved {
                    starts.insert(place.at, from);
                }
            }
        }
        let mut new: BTreeMap<Option<usize>, Vec<usize>> = BTreeMap::new();
        let mut after = None;
        for (at, is_known) in is_known.into_iter().enumerate() {
            after = starts.get(&at).copied().or(after);
            if !is_known {
                new.entry(after).or_default().push(at);
            }
        }
        new
    }

    /// Leaves out the new lines that the other version has too in the same place. Says whether
    /// there are any.
    fn forget_same(&mut self, other: &Self) -> bool {
        let there = other.new_lines();
        let mut gone = Vec::new();
        for (after, own) in self.new_lines() {
            let Some(there) = there.get(&after) else {
                continue;
            };
            let own_lines: Vec<&String> = own.iter().map(|at| &self.lines[*at]).collect();
            let there: Vec<&String> = there.iter().map(|at| &other.lines[*at]).collect();
            let mut is_other = vec![false; own.len()];
            for (range, _) in hunks(&own_lines, &there) {
                is_other[range].fill(true);
            }
            let same = own.iter().zip(is_other).filter(|(_, is_other)| !is_other);
            gone.extend(same.map(|(at, _)| *at));
        }
        self.leave_out(&gone);
        !gone.is_empty()
    }

    /// Asks about the new lines, those that stand together as one. Gives those that are refused.
    fn refuse_new(&self, choose: &mut dyn FnMut(Line) -> Side) -> Vec<usize> {
        let mut refused = Vec::new();
        for (after, new) in self.new_lines() {
            let new: Vec<usize> = new.into_iter().collect();
            for run in new.chunk_by(|a, b| a + 1 == *b) {
                let text: Vec<&str> = run.iter().map(|at| self.lines[*at].as_str()).collect();
                let line = Line {
                    at: after.map_or(0, |after| after + 1),
                    base: None,
                    mine: None,
                    theirs: Some(text.join("\n")),
                    is_alone: true,
                };
                if !text.concat().trim().is_empty() && choose(line) == Side::Mine {
                    refused.extend(run);
                }
            }
        }
        refused
    }

    fn is_moved(&self) -> bool {
        self.places.iter().flatten().any(|place| place.is_moved)
    }

    /// Puts the lines that were there where they stood. New ones go with the line before them.
    fn put_in_order(&mut self) {
        let mut from = vec![None; self.lines.len()];
        for (base, place) in self.places.iter().enumerate() {
            if let Some(place) = place {
                from[place.at] = Some(base);
            }
        }
        let mut groups: Vec<(Option<usize>, Vec<usize>)> = vec![(None, Vec::new())];
        for (at, from) in from.iter().enumerate() {
            match from {
                Some(_) => groups.push((*from, vec![at])),
                None => groups.last_mut().expect("there is one").1.push(at),
            }
        }
        groups.sort_by_key(|(from, _)| *from);
        let order: Vec<usize> = groups.into_iter().flat_map(|(_, lines)| lines).collect();
        let mut now = vec![0; order.len()];
        for (at, was) in order.iter().enumerate() {
            now[*was] = at;
        }
        self.lines = order.iter().map(|at| self.lines[*at].clone()).collect();
        for place in self.places.iter_mut().flatten() {
            place.at = now[place.at];
            place.is_moved = false;
        }
        let back = std::mem::take(&mut self.back).into_iter();
        self.back = back
            .map(|(at, lines)| (at.map(|at| now[at]), lines))
            .collect();
    }

    /// Takes new lines out.
    fn leave_out(&mut self, gone: &[usize]) {
        let left = |at: usize| at - gone.iter().filter(|gone| **gone < at).count();
        let mut at = 0;
        self.lines.retain(|_| {
            at += 1;
            !gone.contains(&(at - 1))
        });
        for place in self.places.iter_mut().flatten() {
            place.at = left(place.at);
        }
        let back = std::mem::take(&mut self.back).into_iter();
        self.back = back.map(|(at, lines)| (at.map(left), lines)).collect();
    }

    fn text(&self) -> String {
        let back = |after: Option<usize>| {
            let lines = self.back.get(&after).into_iter().flatten();
            lines.map(|at| self.base[*at])
        };
        let mut lines: Vec<&str> = back(None).collect();
        for (at, line) in self.lines.iter().enumerate() {
            lines.push(line);
            lines.extend(back(Some(at)));
        }
        lines.join("\n")
    }
}

/// Has the lines settled that both changed. If there are any, gives both texts so that they no
/// longer say something of the same line: what stays is in one of them only. What both did alike
/// they did once. With `is_review` it asks about all that theirs has, also where both can stay and
/// where only they did something, and to take mine leaves out all that they did there.
pub fn settle(
    base: &str,
    mine: &str,
    theirs: &str,
    is_review: bool,
    choose: &mut dyn FnMut(Line) -> Side,
) -> Option<(String, String)> {
    if theirs == base || mine == base && !is_review {
        return None;
    }
    if mine == theirs {
        return Some((mine.to_owned(), base.to_owned()));
    }
    let lines: Vec<&str> = base.split('\n').collect();
    let mut own = Version::new(&lines, mine);
    let mut other = Version::new(&lines, theirs);
    let mut is_settled = other.forget_same(&own);
    let (mut is_taken, mut is_refused) = (false, false);
    let mut choose = |line: Line| {
        let side = choose(line);
        is_taken |= side == Side::Theirs;
        is_refused |= side == Side::Mine;
        side
    };
    let refused = match is_review {
        true => other.refuse_new(&mut choose),
        false => Vec::new(),
    };
    for (at, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let (mine, theirs) = (own.line(at), other.line(at));
        if theirs == Some(line) || mine == Some(line) && !is_review {
            continue;
        }
        if (mine, theirs) == (None, None) {
            // One takes it out for both, or what each wrote instead would be mixed.
            is_settled = true;
            other.set(at, line);
            continue;
        }
        is_settled = true;
        let is_clash = match (mine, theirs) {
            (Some(mine), _) if mine == *line => false,
            (Some(mine), Some(theirs)) => {
                mine != theirs && (meet(line, mine, theirs) || disagree(line, theirs, mine))
            }
            _ => true,
        };
        let (mine, theirs) = (mine.map(str::to_owned), theirs.map(str::to_owned));
        let mut ask = || {
            choose(Line {
                at,
                base: Some((*line).to_owned()),
                mine: mine.clone(),
                theirs: theirs.clone(),
                is_alone: !is_clash,
            })
        };
        let side = match (is_clash, is_review) {
            (false, false) => Side::Mine,
            (true, false) => ask(),
            (_, true) if ask() == Side::Mine => {
                other.set(at, line);
                continue;
            }
            (true, true) => Side::Theirs,
            (false, true) => Side::Mine,
        };
        if mine.as_deref() == Some(line) {
            continue;
        }
        let (winner, loser, stays, goes) = match side {
            Side::Mine => (mine, theirs, &mut own, &mut other),
            Side::Theirs => (theirs, mine, &mut other, &mut own),
        };
        if let (Some(winner), Some(loser)) = (&winner, &loser) {
            // The other words that the loser changed stay.
            let less = without_same(line, loser, winner);
            let less = less.as_deref().unwrap_or(loser);
            stays.set(at, &merge(line, less, winner));
        }
        // It is as it was there, so that only the winner did something.
        goes.set(at, line);
    }
    if !refused.is_empty() {
        is_settled = true;
        other.leave_out(&refused);
    }
    let order = Line {
        at: 0,
        base: None,
        mine: None,
        theirs: None,
        is_alone: true,
    };
    if is_review && other.is_moved() && choose(order) == Side::Mine {
        is_settled = true;
        other.put_in_order();
    }
    is_settled.then(|| {
        // If nothing of it stays, the empty lines are as before too.
        let theirs = match is_review && is_refused && !is_taken {
            true => base.to_owned(),
            false => other.text(),
        };
        (own.text(), theirs)
    })
}

/// The text from before with the lines that both made alike since then: what both have now is there
/// once, and nobody has to choose it. A line that `is_whole` says all by itself, such as a row, is
/// the same one also where only one of them put another one beside it.
pub fn common(base: &str, mine: &str, theirs: &str, is_whole: fn(&str) -> bool) -> String {
    let [base, mine, theirs] =
        [base, mine, theirs].map(|text| text.split_inclusive('\n').collect::<Vec<_>>());
    let own = hunks(&base, &mine);
    let mut others = hunks(&base, &theirs);
    let (mut text, mut at) = (String::new(), 0);
    let (mut gone, mut left): (Vec<&str>, Vec<&str>) = Default::default();
    for (old, new) in own {
        let new = &mine[new];
        let there = others.iter().position(|(other, there)| {
            *other == old && (old.is_empty() || theirs[there.clone()] == *new)
        });
        let Some(there) = there else {
            left.extend(new);
            continue;
        };
        let there = &theirs[others.remove(there).1];
        // Where each put in something else too, what they begin and end with is the same.
        let is_all = new == there;
        let is_same = |a: &str, b: &str| a == b && (is_all || is_whole(a));
        let both = new.iter().zip(there);
        let first = both.take_while(|(a, b)| is_same(a, b)).count();
        let both = new[first..].iter().rev().zip(there[first..].iter().rev());
        let last = both.take_while(|(a, b)| is_same(a, b)).count();
        text.extend(base[at..old.start].iter().copied());
        text.extend(new[..first].iter().copied());
        text.extend(new[new.len() - last..].iter().copied());
        left.extend(&new[first..new.len() - last]);
        left.extend(&there[first..there.len() - last]);
        gone.extend(&base[old.clone()]);
        at = old.end;
    }
    text.extend(base[at..].iter().copied());
    left.extend(others.iter().flat_map(|(_, new)| &theirs[new.clone()]));
    // What only stands somewhere else now was not deleted.
    let is_said = |line: &str| line.contains(char::is_alphanumeric);
    match gone.iter().any(|line| is_said(line) && left.contains(line)) {
        true => base.concat(),
        false => text,
    }
}

/// What differs between two texts, line by line in the order of the new one: what was done, the
/// number of the line from 0 there, and the line before and after.
pub fn lines_between(old: &str, new: &str) -> Vec<(Done, usize, Option<String>, Option<String>)> {
    let lines = |text| -> Vec<&str> {
        let lines = str::split(text, '\n');
        lines.map(|line| line.trim_end_matches('\r')).collect()
    };
    let (olds, news) = (lines(old), lines(new));
    let places = places(&olds, &news);
    let mut found = Vec::new();
    let mut is_known = vec![false; news.len()];
    let mut last = 0;
    for (line, place) in olds.iter().zip(&places) {
        let before = (!line.trim().is_empty()).then(|| (*line).to_owned());
        let Some(place) = place else {
            if before.is_some() {
                found.push((Done::Deleted, last, before, None));
            }
            continue;
        };
        is_known[place.at] = true;
        let after = || Some(news[place.at].to_owned());
        if news[place.at] != *line {
            found.push((Done::Changed, place.at, before, after()));
        } else if place.is_moved {
            found.push((Done::Moved, place.at, before, after()));
        }
        if !place.is_moved {
            last = place.at;
        }
    }
    let new = news.iter().enumerate();
    let new = new.filter(|(at, line)| !is_known[*at] && !line.trim().is_empty());
    found.extend(new.map(|(at, line)| (Done::Added, at, None, Some((*line).to_owned()))));
    found.sort_by_key(|(_, at, ..)| *at);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_refused_is_as_before() {
        let base = "One\nTwo\nThree\nFour";
        let theirs = "One\nNew\nMore\nTwo changed\nFour\nLast";
        let mut asked = Vec::new();
        let refuse = |theirs: &str, choose: &mut dyn FnMut(Line) -> Side| {
            settle(base, base, theirs, true, choose).map(|(_, theirs)| theirs)
        };
        let all = refuse(theirs, &mut |line| {
            asked.push((line.mine, line.theirs));
            Side::Mine
        });
        assert_eq!(all.as_deref(), Some(base));
        assert_eq!(asked.len(), 4);
        assert_eq!(
            refuse(theirs, &mut |_| Side::Theirs).as_deref(),
            Some(theirs)
        );
        let moved = "Three\nOne\nNew\nTwo\nFour";
        let order = refuse(moved, &mut |line| match line.theirs {
            Some(_) => Side::Theirs,
            None => Side::Mine,
        });
        assert_eq!(order.as_deref(), Some("One\nNew\nTwo\nThree\nFour"));
        for (refused, left) in [
            ("New\nMore", "One\nTwo changed\nFour\nLast"),
            ("Two changed", "One\nNew\nMore\nTwo\nFour\nLast"),
            ("Last", "One\nNew\nMore\nTwo changed\nFour"),
        ] {
            let text = refuse(
                theirs,
                &mut |line| match line.theirs.as_deref() == Some(refused) {
                    true => Side::Mine,
                    false => Side::Theirs,
                },
            );
            assert_eq!(text.as_deref(), Some(left));
        }
    }
    use crate::{
        edits::{apply, difference},
        merge::rebase,
    };

    /// What comes out, and what had to be chosen as base, mine and theirs.
    fn together([base, mine, theirs]: [&str; 3], side: Option<Side>) -> (String, Vec<[String; 3]>) {
        let mut asked = Vec::new();
        let settled = settle(base, mine, theirs, false, &mut |line| {
            let text = |text: &Option<String>| text.clone().unwrap_or_else(|| "-".into());
            asked.push([text(&line.base), text(&line.mine), text(&line.theirs)]);
            let clash = Clash {
                mine: line.mine,
                ..Clash::default()
            };
            side.unwrap_or_else(|| clash.usual())
        });
        let settled = settled.unwrap_or_else(|| (mine.into(), theirs.into()));
        let [mine, theirs] = [settled.0, settled.1].map(|text| difference(base, &text));
        let now = apply(base, &theirs);
        (apply(&now, &rebase(base, &theirs, &mine)), asked)
    }

    fn asked(all: &[[&str; 3]]) -> Vec<[String; 3]> {
        all.iter().map(|one| one.map(str::to_owned)).collect()
    }

    #[test]
    fn what_both_changed_is_chosen_and_the_rest_stays() {
        use Side::{Mine, Theirs};
        // The same words. What the loser did elsewhere in the line stays.
        let price = [
            "# Offer\nThe price is 100 euros.\nThe end\n",
            "# Offer\nThe price is 120 euros.\nThe end\n",
            "# Offer\nThe new price is 150 euros.\nThe end\n",
        ];
        let line = asked(&[[
            "The price is 100 euros.",
            "The price is 120 euros.",
            "The new price is 150 euros.",
        ]]);
        let (text, seen) = together(price, None);
        assert_eq!(text, "# Offer\nThe new price is 120 euros.\nThe end\n");
        assert_eq!(seen, line);
        let (text, seen) = together(price, Some(Theirs));
        assert_eq!(text, "# Offer\nThe new price is 150 euros.\nThe end\n");
        assert_eq!(seen, line);

        // Nothing else in the line tells that it is the same one.
        let number = ["100\n", "120\n", "150\n"];
        assert_eq!(together(number, None).0, "120\n");
        assert_eq!(together(number, Some(Theirs)).0, "150\n");

        // Values that are no words.
        for (base, mine, theirs) in [
            ("# One\n", "## One\n", "### One\n"),
            (
                "One two\n",
                "One two {align=left}\n",
                "One two {align=right}\n",
            ),
            ("One [two](a)\n", "One [two](b)\n", "One [two](c)\n"),
        ] {
            let (text, seen) = together([base, mine, theirs], Some(Mine));
            assert_eq!((text.as_str(), seen.len()), (mine, 1));
            let (text, seen) = together([base, mine, theirs], Some(Theirs));
            assert_eq!((text.as_str(), seen.len()), (theirs, 1));
        }
    }

    #[test]
    fn what_was_changed_does_not_go_with_a_line_that_was_deleted() {
        let texts = ["a\none two\nb\nc\n", "a\nc\n", "a\none three\nb\nc\n"];
        let (text, seen) = together(texts, None);
        assert_eq!(text, "a\none three\nc\n");
        assert_eq!(seen, asked(&[["one two", "-", "one three"]]));
        assert_eq!(together(texts, Some(Side::Mine)).0, "a\nc\n");
        let [base, mine, theirs] = texts;
        let turned = [base, theirs, mine];
        assert_eq!(together(turned, None).0, "a\none three\nc\n");
        assert_eq!(together(turned, Some(Side::Theirs)).0, "a\nc\n");
        // The first and the last line.
        assert_eq!(
            together(["one two", "", "one three"], None).0,
            "one three\n"
        );
    }

    #[test]
    fn nobody_is_asked_where_both_can_stay() {
        for ([base, mine, theirs], both) in [
            (["a b c\n", "x b c\n", "a b y\n"], "x b y\n"),
            (
                ["a\nb\n", "a\nnew\nb\n", "a\nother\nb\n"],
                "a\nother\nnew\nb\n",
            ),
            (["a b c\n", "x b c\n", "x b c\n"], "x b c\n"),
            (["a b c\n", "x b c\n", "x b y\n"], "x b y\n"),
            (["a\nb\n", "a\n", "a\n"], "a\n"),
            (
                ["a\nb\n", "a\nnew\nb\n", "a\nnew\nmore\nb\n"],
                "a\nmore\nnew\nb\n",
            ),
            // Each wrote it as other lines.
            (
                ["gone\n", "mine\none\n", "theirs\ntwo\n"],
                "mine\none\ntheirs\ntwo\n",
            ),
            (
                ["a\nb\n", "a\n\nnew\nb\nc\n", "a\n\nnew\nb\n"],
                "a\n\nnew\nb\nc\n",
            ),
            // Moved by one and changed by the other.
            (
                ["one two\nb\nc\n", "b\nc\none two\n", "one three\nb\nc\n"],
                "b\nc\none three\n",
            ),
            (
                ["one two\n", "**one** two\n", "one two {align=right}\n"],
                "**one** two {align=right}\n",
            ),
        ] {
            let (text, seen) = together([base, mine, theirs], None);
            assert_eq!((text.as_str(), seen.len()), (both, 0), "{base:?}");
        }
    }

    #[test]
    fn what_both_have_is_there_once() {
        let cases = [
            // Only what is the same, and what stands beside the other is not mixed.
            (["a\nb\n", "a\nx\nb\nc\n", "a\nx\nb\n"], "a\nx\nb\n"),
            (["a\nb\n", "a\nx\ny\nb\n", "a\nx\nz\nb\n"], "a\nx\nb\n"),
            (["a\nb\n", "b\n", "b\n"], "b\n"),
            (["a\nb\n", "x\nb\n", "y\nb\n"], "a\nb\n"),
            // Moved by both, and changed there by one.
            (["a\nb\nc\n", "b\nc\na\n", "b\nc\nx\n"], "a\nb\nc\n"),
            (["a\nb\nc\n", "b\nc\na\n", "b\nc\na\n"], "b\nc\na\n"),
        ];
        for ([base, mine, theirs], expect) in cases {
            assert_eq!(
                common(base, mine, theirs, |_| true),
                expect,
                "{base}{mine}{theirs}"
            );
            assert_eq!(
                common(base, theirs, mine, |_| true),
                expect,
                "{base}{mine}{theirs}"
            );
        }
    }

    #[test]
    fn lines_say_what_was_done() {
        let old = "one two\n\nfirst\ngone\nlast\nmoved\n";
        let new = "one three\nmoved\nfirst\nlast\nnew\n";
        let of = |text: &str| Some(text.to_owned());
        assert_eq!(
            lines_between(old, new),
            [
                (Done::Changed, 0, of("one two"), of("one three")),
                (Done::Moved, 1, of("moved"), of("moved")),
                (Done::Deleted, 2, of("gone"), None),
                (Done::Added, 4, None, of("new")),
            ]
        );
    }
}
