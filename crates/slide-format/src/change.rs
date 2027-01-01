//! What differs between two states of a presentation, to send it to others who work on it.
//!
//! A server puts the changes of everybody in one order, and each program does them in that order,
//! and then its own that the server does not have yet once more. A change names parts and things
//! by their identity and never by their number, so it is right also where others changed something
//! before it. `apply.rs` does it.
//!
//! - Of two values for one attribute, the later one stays, whole.
//! - What two people type both stays.
//! - What is deleted is gone with all that it holds, also if somebody else changed it.
//! - What is moved twice is where the later one put it.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use folio_format::{edits::hunks, settle::without_same};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    Attributes, Deck, End, Id, Kind, Part, Slide, Thing, apply::forget, edit::OF_PLACE,
    identity::made, tie::ENDS,
};

/// What differs between two states of a presentation. As JSON it is small.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckChange {
    /// What is new and what has another place, those that hold others first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) put: Vec<Put>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) gone: Vec<Gone>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) set: Vec<Set>,
    /// What the ends of lines hold on to, as two things can get one name at the same time, and
    /// another thing can get the name that a line says.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) holds: Vec<Hold>,
    /// Things that have the group of another one, for the same reason.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) groups: Vec<(Id, Id)>,
    /// The words of things.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) words: Vec<Words>,
    /// The text after parts, or before the first one, which is zero here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) between: Vec<Words>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) spelled: Vec<Spelled>,
}

fn is_none(id: &Id) -> bool {
    *id == 0
}

/// A part or a thing that is new, or that moved.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Put {
    pub id: Id,
    /// The thing that holds it. Zero for a part.
    #[serde(skip_serializing_if = "is_none")]
    pub of: Id,
    /// What stands before it, if it is not the first.
    #[serde(skip_serializing_if = "is_none")]
    pub after: Id,
    /// The next one that was there already, if it is not the last.
    #[serde(skip_serializing_if = "is_none")]
    pub before: Id,
    /// Where it goes if the row or the column that it was put in is gone.
    #[serde(skip_serializing_if = "is_none")]
    pub slide: Id,
    /// What it is, if it is new, and the identities of all in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<Id>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Gone {
    pub id: Id,
    /// Only the row or the column went away. What is still in it takes its place.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub leaves: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Set {
    pub id: Id,
    /// `at=2,1 fill=red`, as they are written between braces.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub words: String,
    /// The names of those that went away.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub less: Vec<String>,
    /// `[window Buyers]`, if it shows something else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Hold {
    pub line: Id,
    /// Whether it is the end that `to` says, and not `at`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub to: bool,
    pub on: Id,
}

/// Lines that are other ones now, with what they were made from.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Words {
    pub id: Id,
    /// A number for each line that was there, by which it is found again among others.
    pub was: Vec<u32>,
    /// In their order. They do not overlap.
    pub edits: Vec<Lines>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Lines {
    pub at: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub was: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub now: Vec<String>,
}

/// How a part is written, where that is not how this program would write it. It only counts if
/// nobody else changed the part, and says nothing that would be lost.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Spelled {
    /// Zero for the whole presentation.
    #[serde(skip_serializing_if = "is_none")]
    pub id: Id,
    /// A number for the text and the identities without it.
    pub was: u64,
    /// Where, how many bytes, and what stands there.
    pub edits: Vec<(usize, usize, String)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<Id>,
}

impl DeckChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// What is not set any more has the group that somebody else said.
    pub(crate) fn forget_groups(&mut self) {
        let has_group = |set: &&Set| Attributes::read(&set.words).has("group");
        let said = self.set.iter().filter(has_group).map(|set| set.id);
        let new = self
            .put
            .iter()
            .flat_map(|put| std::iter::once(&put.id).chain(&put.ids));
        let said: HashSet<Id> = said.chain(new.copied()).collect();
        self.groups.retain(|(id, _)| said.contains(id));
    }

    /// Whether it says itself where this end goes. Otherwise only the thing is another one that
    /// has the name there.
    pub(crate) fn says_end(&self, hold: &Hold) -> bool {
        let name = ENDS[usize::from(hold.to)];
        let mut sets = self.set.iter().filter(|set| set.id == hold.line);
        let mut new = self.put.iter().filter(|put| put.text.is_some());
        sets.any(|set| Attributes::read(&set.words).has(name))
            || new.any(|put| put.id == hold.line || put.ids.contains(&hold.line))
    }

    /// Leaves the words that `theirs` changed too to that one. Between people what both typed
    /// stays, but an assistant does not know that somebody was faster. Gives whether something of
    /// this was left out.
    pub fn give_way(&mut self, theirs: &Self) -> bool {
        let mut gave_way = false;
        for (own, theirs) in [
            (&mut self.words, &theirs.words),
            (&mut self.between, &theirs.between),
        ] {
            let lines = |id| {
                let of = theirs.iter().filter(move |words| words.id == id);
                of.flat_map(|words| &words.edits)
            };
            for words in own {
                for edit in &mut words.edits {
                    let mut same = lines(words.id).filter(|other| other.at == edit.at);
                    let same = same.find(|other| other.was == edit.was);
                    let Some(other) = same else {
                        continue;
                    };
                    if let ([was], [now], [theirs]) = (&*edit.was, &*edit.now, &*other.now)
                        && let Some(less) = without_same(was, now, theirs)
                    {
                        edit.now = vec![less];
                        gave_way = true;
                    }
                }
            }
        }
        gave_way
    }
}

/// The words of a line, or of some lines, that two people changed at the same time. `earlier` is
/// what is there now, and `later` was made from `from` without knowing it. What both typed stays,
/// and of two values for one thing the one of `later`.
fn merge_words(from: &str, earlier: &str, later: &str) -> String {
    folio_format::merge::merge(from, earlier, later)
}

/// FNV-1a: the same on every computer.
fn number(text: &str) -> u64 {
    let bytes = text.bytes();
    bytes.fold(0xcbf2_9ce4_8422_2325, |number, byte| {
        (number ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn number_of_state(text: &str, ids: &[Id]) -> u64 {
    ids.iter()
        .fold(number(text), |number, id| made(number, *id))
}

fn number_of_line(line: &str) -> u32 {
    let number = number(line);
    (number ^ (number >> 32)) as u32
}

pub(crate) fn strs(lines: &[String]) -> Vec<&str> {
    lines.iter().map(String::as_str).collect()
}

impl Words {
    pub(crate) fn between(id: Id, old: &[&str], new: &[&str]) -> Option<Self> {
        if old == new {
            return None;
        }
        let owned = |lines: &[&str]| lines.iter().map(|line| line.to_string()).collect();
        let edits = hunks(old, new).into_iter().map(|(was, now)| Lines {
            at: was.start,
            was: owned(&old[was]),
            now: owned(&new[now]),
        });
        Some(Self {
            id,
            was: old.iter().map(|line| number_of_line(line)).collect(),
            edits: edits.collect(),
        })
    }

    /// Does the same to lines that others have perhaps changed since.
    pub(crate) fn change(&self, now: &[String]) -> Vec<String> {
        let mut last = 0;
        for edit in &self.edits {
            let end = edit.at.checked_add(edit.was.len());
            if edit.at < last || end.is_none_or(|end| end > self.was.len()) {
                return now.to_vec();
            }
            last = edit.at + edit.was.len();
        }
        let numbers: Vec<_> = now.iter().map(|line| number_of_line(line)).collect();
        // Each with the lines that were there, and how many there are more now. Of two in one
        // place, theirs came first.
        let theirs = hunks(&self.was, &numbers).into_iter();
        let theirs =
            theirs.map(|(was, new)| (was.clone(), new.len() as isize - was.len() as isize, None));
        let mine = self
            .edits
            .iter()
            .map(|edit| (edit.at..edit.at + edit.was.len(), 0, Some(edit)));
        let mut all: Vec<_> = theirs.chain(mine).collect();
        all.sort_by_key(|(range, _, edit)| (range.start, range.end, edit.is_some()));
        let mut lines = Vec::new();
        // The next line that is not done, in what was there and in what is there now.
        let (mut old, mut at) = (0, 0);
        let mut rest = &all[..];
        while let Some((first, ..)) = rest.first() {
            // All that touches the same lines goes together.
            let mut end = first.end;
            let mut count = 1;
            while let Some((range, ..)) = rest.get(count).filter(|(range, ..)| range.start < end) {
                end = end.max(range.end);
                count += 1;
            }
            let (together, after) = rest.split_at(count);
            rest = after;
            let start = at + (first.start - old);
            lines.extend_from_slice(&now[at..start]);
            let more: isize = together.iter().map(|(_, more, _)| more).sum();
            at = (start + (end - first.start)).saturating_add_signed(more);
            old = end;
            let own: Vec<_> = together.iter().filter_map(|(.., edit)| *edit).collect();
            if own.len() == together.len() {
                lines.extend(own.iter().flat_map(|edit| edit.now.iter().cloned()));
            } else {
                merge_lines(&own, &now[start..at], &mut lines);
            }
        }
        lines.extend_from_slice(&now[at..]);
        lines
    }
}

/// Puts the changed lines in the place of what others made of the same ones.
fn merge_lines(own: &[&Lines], now: &[String], lines: &mut Vec<String>) {
    let join = |of: fn(&Lines) -> &Vec<String>| -> Vec<&str> {
        own.iter()
            .flat_map(|edit| of(edit))
            .map(String::as_str)
            .collect()
    };
    let (from, later) = (join(|edit| &edit.was), join(|edit| &edit.now));
    if from.is_empty() || later.is_empty() {
        // Nothing of theirs was changed, or a line went away that others wrote in.
        lines.extend_from_slice(now);
        lines.extend(later.iter().map(|line| line.to_string()));
        return;
    }
    // They changed more lines than these: which are the same ones?
    let words = |line: &str| -> HashSet<String> {
        line.split_word_bounds()
            .filter(|word| !word.trim().is_empty())
            .map(str::to_owned)
            .collect()
    };
    let known: HashSet<String> = from.iter().flat_map(|line| words(line)).collect();
    let is_like = |line: &String| {
        let own = words(line);
        own.intersection(&known).count() * 2 > own.len()
    };
    let (start, end) = match now.len() <= from.len() {
        true => (0, now.len()),
        false => match (now.iter().position(is_like), now.iter().rposition(is_like)) {
            (Some(first), Some(last)) => (first, last + 1),
            _ => (now.len(), now.len()),
        },
    };
    lines.extend_from_slice(&now[..start]);
    if start == end {
        lines.extend(later.iter().map(|line| line.to_string()));
    } else {
        let merged = merge_words(
            &from.join("\n"),
            &now[start..end].join("\n"),
            &later.join("\n"),
        );
        lines.extend(merged.split('\n').map(str::to_owned));
    }
    lines.extend_from_slice(&now[end..]);
}

/// The things that the two ends of a line hold on to.
fn held(line: &Thing, slide: &Slide) -> [Option<Id>; 2] {
    let Some(ends) = line.line_ends() else {
        return [None; 2];
    };
    ends.map(|end| Some(slide.named(end.name()?)?.id))
}

/// What an attribute of a line or a thing says, if a change said it.
fn said(
    put: &Attributes,
    thing: &Thing,
    slide: &Slide,
    change: &mut DeckChange,
    groups: &mut Vec<Id>,
) {
    for (name, on) in ENDS.into_iter().zip(held(thing, slide)) {
        if let Some(on) = on.filter(|_| put.has(name)) {
            change.holds.push(Hold {
                line: thing.id,
                to: name == "to",
                on,
            });
        }
    }
    if put.get("group").is_some() {
        groups.push(thing.id);
    }
}

/// Which of these stay in their order, so that the fewest move. Each has its place before, if it
/// was there.
fn stays(was: &[Option<usize>]) -> Vec<bool> {
    // The last one of the best row of each length, and the one before each.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; was.len()];
    for (index, place) in was.iter().enumerate() {
        let Some(place) = place else {
            continue;
        };
        let length = ends.partition_point(|end| was[*end].is_some_and(|other| other < *place));
        before[index] = length.checked_sub(1).map(|shorter| ends[shorter]);
        match ends.get_mut(length) {
            Some(end) => *end = index,
            None => ends.push(index),
        }
    }
    let mut stays = vec![false; was.len()];
    let mut at = ends.last().copied();
    while let Some(index) = at {
        stays[index] = true;
        at = before[index];
    }
    stays
}

/// Where everything was: what held it, and its number there.
type Places = HashMap<Id, (Id, usize)>;

fn places_in(thing: &Thing, places: &mut Places) {
    for (index, kid) in thing.things.iter().enumerate() {
        places.insert(kid.id, (thing.id, index));
        places_in(kid, places);
    }
}

/// Only what is new in it, and not what was elsewhere before.
fn only_new(thing: &Thing, places: &Places) -> Thing {
    let mut new = thing.clone();
    new.things = (thing.things.iter())
        .filter(|kid| !places.contains_key(&kid.id))
        .map(|kid| only_new(kid, places))
        .collect();
    new
}

fn put_things(of: &Thing, is_new: bool, root: Id, places: &Places, change: &mut DeckChange) {
    let was = of.things.iter().map(|kid| match places.get(&kid.id) {
        Some((holder, index)) => (*holder == of.id).then_some(*index),
        None => None,
    });
    let stay = match is_new {
        // Its text says it.
        true => of
            .things
            .iter()
            .map(|kid| !places.contains_key(&kid.id))
            .collect(),
        false => stays(&was.collect::<Vec<_>>()),
    };
    for (index, kid) in of.things.iter().enumerate() {
        let is_known = places.contains_key(&kid.id);
        if !stay[index] {
            let mut next = (index + 1..of.things.len()).filter(|next| stay[*next]);
            let mut put = Put {
                id: kid.id,
                of: of.id,
                after: index
                    .checked_sub(1)
                    .map_or(0, |before| of.things[before].id),
                before: next.next().map_or(0, |next| of.things[next].id),
                slide: if of.kind.is_group() && of.id != root {
                    root
                } else {
                    0
                },
                ..Put::default()
            };
            if !is_known {
                let new = only_new(kid, places);
                put.ids = new.all().iter().skip(1).map(|thing| thing.id).collect();
                put.text = Some(text_of(new));
            }
            change.put.push(put);
        }
        put_things(kid, !is_known, root, places, change);
    }
}

/// A thing as this program writes it.
fn text_of(mut thing: Thing) -> String {
    forget(&mut thing);
    crate::write_thing(&thing).join("\n")
}

fn gone_things(of: &Thing, now: &HashSet<Id>, change: &mut DeckChange) {
    for kid in &of.things {
        if now.contains(&kid.id) {
            gone_things(kid, now, change);
            continue;
        }
        let leaves = kid.all().iter().any(|thing| now.contains(&thing.id));
        change.gone.push(Gone { id: kid.id, leaves });
        if leaves {
            gone_things(kid, now, change);
        }
    }
}

fn is_same(old: &Part, new: &Part) -> bool {
    match (old, new) {
        (Part::Slide(old), Part::Slide(new)) => {
            Arc::ptr_eq(old, new) || old.root.has_same_ids(&new.root) && old.is_written_as(new)
        }
        _ => old.id() == new.id() && old.text() == new.text(),
    }
}

/// The text after each part, with that before the first one.
pub(crate) fn texts_between(deck: &Deck) -> Vec<(Id, &str)> {
    let mut texts = vec![(0, "")];
    for part in &deck.parts {
        match (part, texts.last_mut()) {
            (Part::Text(_, text), Some(last)) => last.1 = text,
            _ => texts.push((part.id(), "")),
        }
    }
    texts
}

impl Deck {
    pub(crate) fn all_ids(&self) -> Vec<Id> {
        self.known().flat_map(Part::ids).collect()
    }

    fn known(&self) -> impl Iterator<Item = &Part> {
        self.parts.iter().filter(|part| !part.is_text())
    }

    /// What has to be done to this presentation to get `new`, which was made from it. Both are as
    /// they were read, or as [`Self::apply`] left them. What was edited since is read again here.
    pub fn difference(&self, new: &Deck) -> DeckChange {
        let was: HashMap<Id, &Part> = self.known().map(|part| (part.id(), part)).collect();
        // Most slides are the same.
        let changed = new.known().filter(|part| {
            let was = was.get(&part.id());
            !was.is_some_and(|was| is_same(was, part))
        });
        let changed: Vec<Part> = changed.map(Part::as_read).collect();
        let mut change = DeckChange::default();
        self.outline_difference(new, &was, &changed, &mut change);
        let mut now = self.clone();
        if !change.is_empty() {
            now.try_change(&change, false);
        }
        now.value_difference(new, &was, &changed, &mut change);
        let mut now = self.clone();
        now.try_change(&change, false);
        let other: Vec<_> = (now.parts.iter().zip(&new.parts))
            .filter(|(now, new)| !is_same(now, new))
            .collect();
        let homes: HashMap<Id, Id> = match other.is_empty() {
            true => HashMap::new(),
            false => (now.known())
                .flat_map(|part| part.ids().into_iter().map(|id| (id, part.id())))
                .collect(),
        };
        let is_at_home = |part: &Part| {
            let ids = part.ids();
            ids.iter()
                .all(|id| homes.get(id).is_none_or(|home| *home == part.id()))
        };
        let is_one_for_one = now.parts.len() == new.parts.len()
            && other.iter().all(|(now, new)| match (now, new) {
                (Part::Slide(_), Part::Slide(_)) | (Part::Look(..), Part::Look(..)) => {
                    now.id() == new.id() && is_at_home(new)
                }
                _ => false,
            });
        if is_one_for_one {
            let spell = |(now, new): (&Part, &Part)| {
                let was = number_of_state(&now.text(), &now.ids());
                Spelled::between(new.id(), was, &now.text(), &new.text(), new.ids())
            };
            change.spelled = other.into_iter().map(spell).collect();
        } else {
            // A slide without an end can take in what comes after it.
            let was = number_of_state(&now.text(), &now.all_ids());
            let whole = Spelled::between(0, was, &now.text(), &new.text(), new.all_ids());
            change.spelled.push(whole);
        }
        change
    }

    /// What is new, moved and gone.
    fn outline_difference(
        &self,
        new: &Deck,
        was: &HashMap<Id, &Part>,
        changed: &[Part],
        change: &mut DeckChange,
    ) {
        let now: HashSet<Id> = new.known().map(Part::id).collect();
        let different: HashSet<Id> = changed.iter().map(Part::id).collect();
        // Things go only from one slide that changed to another.
        let old = self
            .known()
            .filter(|part| !now.contains(&part.id()) || different.contains(&part.id()));
        let old: Vec<_> = old.collect();
        let mut places = Places::new();
        for part in &old {
            if let Part::Slide(slide) = part {
                places_in(&slide.root, &mut places);
            }
        }

        let numbers: HashMap<Id, usize> = (self.known().enumerate())
            .map(|(index, part)| (part.id(), index))
            .collect();
        let parts: Vec<_> = new.known().collect();
        let numbers: Vec<_> = parts
            .iter()
            .map(|part| numbers.get(&part.id()).copied())
            .collect();
        let stay = stays(&numbers);
        let mut next = 0;
        let mut nexts = vec![0; parts.len()];
        for index in (0..parts.len()).rev() {
            nexts[index] = next;
            if stay[index] {
                next = parts[index].id();
            }
        }
        let between: HashMap<Id, &str> = texts_between(new).into_iter().collect();
        for (index, part) in parts.iter().enumerate().filter(|(index, _)| !stay[*index]) {
            let id = part.id();
            let mut put = Put {
                id,
                after: index.checked_sub(1).map_or(0, |before| parts[before].id()),
                before: nexts[index],
                ..Put::default()
            };
            if !was.contains_key(&id) {
                let mut part = changed
                    .iter()
                    .find(|part| part.id() == id)
                    .unwrap_or(part)
                    .clone();
                if let Part::Slide(slide) = &mut part
                    && slide
                        .root
                        .all()
                        .iter()
                        .any(|thing| places.contains_key(&thing.id))
                {
                    let slide = Arc::make_mut(slide);
                    slide.root = only_new(&slide.root, &places);
                }
                put.ids = part.ids().split_off(1);
                put.text = Some(part.text() + between.get(&id).unwrap_or(&""));
            }
            change.put.push(put);
        }
        for part in changed {
            if let Part::Slide(slide) = part {
                let is_new = !was.contains_key(&slide.root.id);
                put_things(&slide.root, is_new, slide.root.id, &places, change);
            }
        }

        let mut things: HashSet<Id> = HashSet::new();
        for part in changed {
            things.extend(part.ids());
        }
        for part in old {
            if !now.contains(&part.id()) {
                change.gone.push(Gone {
                    id: part.id(),
                    leaves: false,
                });
            } else if let Part::Slide(slide) = part {
                gone_things(&slide.root, &things, change);
            }
        }
    }

    /// What the parts and the things say, when all are where they go.
    fn value_difference(
        &self,
        new: &Deck,
        was: &HashMap<Id, &Part>,
        changed: &[Part],
        change: &mut DeckChange,
    ) {
        let now: HashMap<Id, &Part> = self.known().map(|part| (part.id(), part)).collect();
        for part in changed {
            match (now.get(&part.id()), part) {
                (Some(Part::Look(_, now, _)), Part::Look(id, look, _)) => {
                    let (words, less) = now.difference(look);
                    if !words.is_empty() || !less.is_empty() {
                        change.set.push(Set {
                            id: *id,
                            words,
                            less,
                            head: None,
                        });
                    }
                }
                (Some(Part::Broken(_, now, _)), Part::Broken(id, text, _)) => {
                    let (now, text): (Vec<_>, Vec<_>) =
                        (now.split('\n').collect(), text.split('\n').collect());
                    change.words.extend(Words::between(*id, &now, &text));
                }
                (Some(Part::Slide(now)), Part::Slide(slide)) => {
                    let is_new = !was.contains_key(&slide.root.id);
                    let had = match was.get(&slide.root.id) {
                        Some(Part::Slide(had)) => had.root.all().iter().map(|it| it.id).collect(),
                        _ => HashSet::new(),
                    };
                    let things = now.root.all().into_iter().map(|thing| (thing.id, thing));
                    let things: HashMap<Id, &Thing> = things.collect();
                    let mut groups = Vec::new();
                    for thing in slide.root.all() {
                        // A slide that is new says itself what belongs together in it.
                        if !is_new && !had.contains(&thing.id) {
                            said(&thing.attributes, thing, slide, change, &mut groups);
                        }
                        let Some(was) = things.get(&thing.id) else {
                            continue;
                        };
                        let (words, less) = was.attributes.difference(&thing.attributes);
                        let head = (was.kind != thing.kind).then(|| thing.kind.head());
                        // Another thing can have the name that a line holds on to.
                        let on = held(was, now).into_iter().zip(held(thing, slide));
                        for (name, (was, on)) in ENDS.into_iter().zip(on) {
                            if let (Some(was), Some(on)) = (was, on)
                                && was != on
                                && !Attributes::read(&words).has(name)
                            {
                                change.holds.push(Hold {
                                    line: thing.id,
                                    to: name == "to",
                                    on,
                                });
                            }
                        }
                        if !words.is_empty() || !less.is_empty() || head.is_some() {
                            if had.contains(&thing.id) {
                                let put = Attributes::read(&words);
                                said(&put, thing, slide, change, &mut groups);
                            }
                            change.set.push(Set {
                                id: thing.id,
                                words,
                                less,
                                head,
                            });
                        }
                        let words =
                            Words::between(thing.id, &strs(&was.lines), &strs(&thing.lines));
                        change.words.extend(words);
                    }
                    for id in &groups {
                        let of = |thing: &Thing| thing.attributes.get("group").map(str::to_owned);
                        let Some(group) = slide.thing(*id).and_then(of) else {
                            continue;
                        };
                        let all = slide.root.all().into_iter();
                        let all = all.filter(|thing| of(thing).as_ref() == Some(&group));
                        let all: Vec<_> = all.map(|thing| thing.id).collect();
                        let other = all.iter().find(|other| !groups.contains(other));
                        let other = other.or(all.first()).filter(|other| *other != id);
                        change.groups.extend(other.map(|other| (*id, *other)));
                    }
                }
                _ => {}
            }
        }
        let now: HashMap<Id, &str> = texts_between(self).into_iter().collect();
        for (id, text) in texts_between(new) {
            let now = now.get(&id).copied().unwrap_or_default();
            let (now, text): (Vec<_>, Vec<_>) =
                (now.split('\n').collect(), text.split('\n').collect());
            change.between.extend(Words::between(id, &now, &text));
        }
    }

    /// What takes back what I did from `before` to `after`, on this presentation, which others may
    /// have changed since `after`. What somebody else changed since then stays as it is.
    pub fn undo(&self, before: &Deck, after: &Deck) -> DeckChange {
        let mut back = after.difference(before);
        let since = after.difference(self);
        if since.is_empty() {
            return back;
        }
        let moved: HashSet<Id> = since.put.iter().map(|put| put.id).collect();
        back.put
            .retain(|put| put.text.is_some() || !moved.contains(&put.id));
        // What I added stays if there is something of others in it.
        let set = since.set.iter().map(|set| set.id);
        let put = since.put.iter().flat_map(|put| [put.id, put.of]);
        let words = since.words.iter().map(|words| words.id);
        let gone = since.gone.iter().map(|gone| gone.id);
        let mut touched: HashSet<Id> = set.chain(put).chain(words).chain(gone).collect();
        touched.remove(&0);
        let all: HashMap<Id, &Thing> = (after.slides())
            .flat_map(|slide| slide.root.all())
            .map(|thing| (thing.id, thing))
            .collect();
        back.gone.retain(|gone| {
            let is_theirs =
                |thing: &&Thing| thing.all().iter().any(|thing| touched.contains(&thing.id));
            let thing = all.get(&gone.id);
            let leaves = gone.leaves && thing.is_some_and(|thing| thing.kind.is_group());
            !touched.contains(&gone.id) && (leaves || !thing.is_some_and(is_theirs))
        });
        // What a row or a column holds that stays, stays in it.
        let gone: HashSet<Id> = back.gone.iter().map(|gone| gone.id).collect();
        let was: HashSet<Id> = (before.slides())
            .flat_map(|slide| slide.root.all())
            .map(|thing| thing.id)
            .collect();
        let kept = all
            .values()
            .filter(|thing| thing.kind.is_group() && !was.contains(&thing.id));
        let kept = kept.filter(|thing| !gone.contains(&thing.id) && touched.contains(&thing.id));
        let kept: HashSet<Id> = kept
            .flat_map(|thing| &thing.things)
            .map(|kid| kid.id)
            .collect();
        back.put
            .retain(|put| put.text.is_some() || !kept.contains(&put.id));
        let theirs: HashMap<Id, &Set> = since.set.iter().map(|set| (set.id, set)).collect();
        for set in &mut back.set {
            let Some(theirs) = theirs.get(&set.id) else {
                continue;
            };
            let mut words = Attributes::read(&set.words);
            let changed = Attributes::read(&theirs.words);
            let changed: Vec<_> = (changed.iter().map(|(name, _)| name))
                .chain(theirs.less.iter().map(String::as_str))
                .collect();
            changed.iter().for_each(|name| words.remove(name));
            set.less.retain(|name| !changed.contains(&name.as_str()));
            // What they said needs the place that I gave it.
            if OF_PLACE.iter().any(|name| changed.contains(name)) {
                set.less.retain(|name| !OF_PLACE.contains(&name.as_str()));
            }
            // A thing has a size, or it is a line with two ends.
            if changed.contains(&"box") {
                words.remove("to");
                words.remove("arrow");
            } else if changed.contains(&"to") {
                words.remove("box");
            }
            set.words = Attributes::default().difference(&words).0;
            set.head = set.head.take().filter(|_| theirs.head.is_none());
        }
        back.set
            .retain(|set| !set.words.is_empty() || !set.less.is_empty() || set.head.is_some());
        back.forget_groups();
        back
    }

    /// Whether something of a change that was done to this presentation is not there any more,
    /// because somebody else changed the same.
    pub fn lacks(&self, change: &DeckChange) -> bool {
        let looks = self.parts.iter().filter_map(|part| match part {
            Part::Look(id, look, _) => Some((*id, look)),
            _ => None,
        });
        let things: Vec<_> = self.slides().flat_map(|slide| slide.root.all()).collect();
        let things = things.iter().map(|thing| (thing.id, &thing.attributes));
        let said: HashMap<Id, &Attributes> = looks.chain(things).collect();
        let parts: HashSet<Id> = self.known().map(Part::id).collect();
        let is_there = |id: &Id| said.contains_key(id) || parts.contains(id);
        // A name can be another one now, and then what holds on to it says that one.
        let is_name = |name: &str, value: Option<&str>| {
            let holds = || matches!(value.and_then(End::read), Some(End::On(..)));
            matches!(name, "name" | "group") || ENDS.contains(&name) && holds()
        };
        let has = |set: &Set| {
            said.get(&set.id).is_some_and(|now| {
                let words = Attributes::read(&set.words);
                let is_there = |(name, value): (&str, Option<&str>)| {
                    now.has(name) && (now.get(name) == value || is_name(name, value))
                };
                words.iter().all(is_there) && !set.less.iter().any(|name| now.has(name))
            })
        };
        !(change.put.iter().all(|put| is_there(&put.id))
            && change.words.iter().all(|words| is_there(&words.id))
            && !change.gone.iter().any(|gone| is_there(&gone.id))
            && change.set.iter().all(has))
    }
}

/// The places where two texts differ, with the bytes that go away and those that come.
fn spelled(old: &str, new: &str) -> Vec<(usize, usize, String)> {
    let lines =
        |text: &str| -> Vec<String> { text.split_inclusive('\n').map(str::to_owned).collect() };
    let (olds, news) = (lines(old), lines(new));
    let start_of = |at: usize| olds[..at].iter().map(String::len).sum::<usize>();
    let edits = hunks(&olds, &news).into_iter().map(|(was, now)| {
        let (from, to) = (olds[was.clone()].concat(), news[now].concat());
        let same = |pairs: &mut dyn Iterator<Item = (char, char)>| {
            let pairs = pairs.take_while(|(a, b)| a == b);
            pairs.map(|(c, _)| c.len_utf8()).sum::<usize>()
        };
        let start = same(&mut from.chars().zip(to.chars()));
        let mut ends = from[start..].chars().rev().zip(to[start..].chars().rev());
        let end = same(&mut ends);
        let length = from.len() - start - end;
        let new = to[start..to.len() - end].to_owned();
        (start_of(was.start) + start, length, new)
    });
    edits.collect()
}

impl Spelled {
    fn between(id: Id, was: u64, old: &str, new: &str, ids: Vec<Id>) -> Self {
        Self {
            id,
            was,
            edits: spelled(old, new),
            ids,
        }
    }

    /// The text with it, if text and identities are the ones that it was made for.
    pub(crate) fn text(&self, from: &str, ids: &[Id]) -> Option<String> {
        if number_of_state(from, ids) != self.was {
            return None;
        }
        let (mut text, mut last) = (String::new(), 0);
        for (at, length, new) in &self.edits {
            text += from.get(last..*at)?;
            text += new;
            last = at.checked_add(*length)?;
        }
        Some(text + from.get(last..)?)
    }
}

impl Part {
    /// The same after its text is read again.
    fn as_read(&self) -> Self {
        match self {
            Self::Slide(slide) => {
                let read = slide.read_again(&mut || slide.ids.next());
                Self::Slide(read.map_or_else(|| slide.clone(), Arc::new))
            }
            _ => self.clone(),
        }
    }
}

impl Slide {
    /// The slide that its text says, with the same identities. `next` gives those of new things.
    /// `None` if the text is no slide any more.
    pub(crate) fn read_again(&self, next: &mut dyn FnMut() -> Id) -> Option<Self> {
        let mut parts = Deck::parse(&self.text()).parts;
        let Some(Part::Slide(slide)) = parts.pop().filter(|_| parts.is_empty()) else {
            return None;
        };
        let mut slide = Arc::unwrap_or_clone(slide);
        slide.ids = self.ids.clone();
        slide.keep_ids(self, next);
        slide
            .root
            .move_lines(self.root.line().unwrap_or(1) as isize - 1);
        Some(slide)
    }
}

impl Thing {
    fn has_same_ids(&self, other: &Self) -> bool {
        self.id == other.id
            && self.things.len() == other.things.len()
            && self
                .things
                .iter()
                .zip(&other.things)
                .all(|(a, b)| a.has_same_ids(b))
    }

    /// The slide that it is in starts on another line of the text.
    pub(crate) fn move_lines(&mut self, by: isize) {
        if let Some(was) = &mut self.was {
            was.line = was.line.saturating_add_signed(by);
        }
        for thing in &mut self.things {
            thing.move_lines(by);
        }
    }
}

/// For `apply`: an end of a line, and what it holds on to.
pub(crate) fn end_of(line: &Thing, name: &str) -> Option<End> {
    End::read(line.attributes.get(name)?).filter(|_| line.kind == Kind::Line)
}
