//! Which part and which thing of a presentation it is, also after others have moved, and who is
//! who after the text is read again.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};

use crate::{Deck, Part, Slide, Thing};

/// Unique in the whole presentation. Zero is nothing.
///
/// It is the number of the person who made it and how many they had made. With [`MADE`] it follows
/// from another one, so that it is the same for everybody without being sent.
pub type Id = u64;

const MADE: Id = 1 << 63;

/// The look: there is one, so two people who add it at the same time have the same.
pub(crate) const LOOK: Id = MADE | 1;

pub(crate) fn made(from: Id, number: u64) -> Id {
    let mut mixed = from ^ number.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (mixed ^ (mixed >> 31)) | MADE
}

/// The text after a part, or before the first one, which is zero here.
pub(crate) fn text_after(part: Id) -> Id {
    made(part, 0)
}

/// Gives new identities. Copies of a presentation go on counting together, so that what is made
/// in one never has the identity of something else in another.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ids {
    site: u32,
    last: Arc<AtomicU32>,
}

impl Ids {
    pub fn next(&self) -> Id {
        let count = self.last.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        Id::from(self.site) << 32 | Id::from(count)
    }
}

/// The identities of a presentation, for somebody who gets its text: for each part that is not
/// text its own and those of its things, in the order of the text.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct Identities(pub(crate) Vec<Vec<Id>>);

impl Part {
    pub fn id(&self) -> Id {
        match self {
            Self::Text(id, _) | Self::Look(id, ..) | Self::Broken(id, ..) => *id,
            Self::Slide(slide) => slide.root.id,
        }
    }

    pub(crate) fn is_text(&self) -> bool {
        matches!(self, Self::Text(..))
    }

    /// Its own identity and those of its things.
    pub(crate) fn ids(&self) -> Vec<Id> {
        match self {
            Self::Slide(slide) => slide.root.all().iter().map(|thing| thing.id).collect(),
            _ => vec![self.id()],
        }
    }
}

impl Deck {
    /// Each person in a room has a number that nobody else ever had there, and zero is for
    /// outside of rooms. What they add from now on has it in its identity. In a room the count
    /// goes on from the clock, as something that is gone had an identity that others still know.
    pub fn set_site(&mut self, site: u32) {
        let site = site & (u32::MAX >> 1);
        let all = self.parts.iter().flat_map(Part::ids);
        let own = all.filter(|id| (id >> 32) as u32 == site);
        let seconds = UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| since.as_secs() as u32);
        let least = if site == 0 { 0 } else { seconds };
        self.ids = Ids {
            site,
            last: Arc::new(AtomicU32::new(
                own.map(|id| id as u32).fold(least, u32::max),
            )),
        };
        self.share_ids();
    }

    pub(crate) fn share_ids(&mut self) {
        for part in &mut self.parts {
            if let Part::Slide(slide) = part {
                Arc::make_mut(slide).ids = self.ids.clone();
            }
        }
    }

    pub fn identities(&self) -> Identities {
        let parts = self.parts.iter().filter(|part| !part.is_text());
        Identities(parts.map(Part::ids).collect())
    }

    /// Reads a presentation of somebody else, with the identities that it has there. `None` if
    /// they are not those of this text.
    pub fn with_identities(text: &str, identities: &Identities) -> Option<Self> {
        let mut deck = Self::parse(text);
        let mut all = HashSet::new();
        let mut known = identities.0.iter();
        for part in deck.parts.iter_mut().filter(|part| !part.is_text()) {
            let ids = known.next()?;
            if !ids.iter().all(|id| *id != 0 && all.insert(*id)) {
                return None;
            }
            match part {
                Part::Slide(slide) => {
                    if !Arc::make_mut(slide).root.set_ids(ids) {
                        return None;
                    }
                }
                Part::Look(id, ..) | Part::Broken(id, ..) => match ids[..] {
                    [own] => *id = own,
                    _ => return None,
                },
                Part::Text(..) => {}
            }
        }
        deck.name_parts();
        known.next().is_none().then_some(deck)
    }

    /// After an edit of the parts: two texts side by side are one, an empty one is none, and what
    /// has an identity that follows from others gets it.
    pub(crate) fn name_parts(&mut self) {
        let mut parts: Vec<Part> = Vec::with_capacity(self.parts.len());
        let mut before = 0;
        let mut has_look = self.parts.iter().any(|part| part.id() == LOOK);
        for mut part in self.parts.drain(..) {
            match (&mut part, parts.last_mut()) {
                (Part::Text(_, text), _) if text.is_empty() => continue,
                (Part::Text(_, text), Some(Part::Text(_, last))) => {
                    last.push_str(text);
                    continue;
                }
                (Part::Text(id, _), _) => *id = text_after(before),
                (Part::Look(id, ..), _) if !has_look => {
                    *id = LOOK;
                    has_look = true;
                }
                _ => {}
            }
            if !part.is_text() {
                before = part.id();
            }
            parts.push(part);
        }
        self.parts = parts;
    }

    /// After the text was read again, what is there already keeps its identity, so that what was
    /// chosen stays chosen and others know what it is.
    pub fn keep_ids(&mut self, was: &Deck) {
        self.ids = was.ids.clone();
        let old: Vec<_> = was.parts.iter().filter(|part| !part.is_text()).collect();
        let new: Vec<_> = self.parts.iter().filter(|part| !part.is_text()).collect();
        let mut from = same_parts(&old, &new).into_iter();
        for part in self.parts.iter_mut().filter(|part| !part.is_text()) {
            let from = from.next().flatten().map(|index| old[index]);
            match (part, from) {
                (Part::Slide(slide), Some(Part::Slide(old))) => {
                    if slide.is_written_as(old) && slide.root.is_on_same_lines(&old.root) {
                        *slide = old.clone();
                    } else {
                        Arc::make_mut(slide).keep_ids(old, &mut || was.ids.next());
                    }
                    if !Arc::ptr_eq(&slide.ids.last, &was.ids.last) {
                        Arc::make_mut(slide).ids = was.ids.clone();
                    }
                }
                (Part::Slide(slide), _) => {
                    let slide = Arc::make_mut(slide);
                    slide.ids = was.ids.clone();
                    let count = slide.root.all().len();
                    let ids: Vec<_> = (0..count).map(|_| was.ids.next()).collect();
                    slide.root.set_ids(&ids);
                }
                (Part::Look(id, ..) | Part::Broken(id, ..), from) => {
                    *id = from.map_or_else(|| was.ids.next(), Part::id);
                }
                (Part::Text(..), _) => {}
            }
        }
        self.name_parts();
    }
}

/// Which of the old parts each new one is: one that says the same, or else the one between the
/// same neighbours. No part of another kind.
fn same_parts(old: &[&Part], new: &[&Part]) -> Vec<Option<usize>> {
    let is_kind = |a: &Part, b: &Part| std::mem::discriminant(a) == std::mem::discriminant(b);
    let same = |(a, b): &(&&Part, &&Part)| match (a, b) {
        (Part::Slide(a), Part::Slide(b)) => Arc::ptr_eq(a, b) || a.is_written_as(b),
        (Part::Look(_, _, a), Part::Look(_, _, b)) => a == b,
        (Part::Broken(_, a, _), Part::Broken(_, b, _)) => a == b,
        _ => false,
    };
    let start = old.iter().zip(new).take_while(same).count();
    let most = old.len().min(new.len()) - start;
    let ends = old.iter().rev().zip(new.iter().rev());
    let end = ends.take(most).take_while(same).count();
    let mut from: Vec<Option<usize>> = vec![None; new.len()];
    for (index, from) in from.iter_mut().enumerate().take(start) {
        *from = Some(index);
    }
    for index in 0..end {
        from[new.len() - 1 - index] = Some(old.len() - 1 - index);
    }
    let (olds, news) = (start..old.len() - end, start..new.len() - end);
    // Those between that say the same went somewhere else.
    if olds.len() > 1 || news.len() > 1 {
        let mut texts: HashMap<String, Vec<usize>> = HashMap::new();
        for index in olds.clone().rev() {
            texts.entry(old[index].text()).or_default().push(index);
        }
        for index in news.clone() {
            from[index] = texts.get_mut(&new[index].text()).and_then(Vec::pop);
        }
    }
    let taken: HashSet<usize> = from.iter().copied().flatten().collect();
    let mut at = news.start;
    while at < news.end {
        if from[at].is_some() {
            at += 1;
            continue;
        }
        let gap = at..(at..news.end)
            .find(|at| from[*at].is_some())
            .unwrap_or(news.end);
        at = gap.end;
        let first = gap.start.checked_sub(1).and_then(|before| from[before]);
        let first = first.map_or(0, |before| before + 1);
        let left = (first..olds.end).take_while(|index| !taken.contains(index));
        let left: Vec<_> = left.collect();
        // Each is the one that it has the most words of, and then the one in the same place.
        let lines = |part: &Part| {
            let text = part.text();
            let lines = text.lines().map(|line| line.trim_start_matches(['#', ' ']));
            let is_mark = |line: &str| line.starts_with('[') && line.ends_with(']');
            let lines = lines.filter(|line| {
                line.contains(char::is_alphanumeric) && !line.starts_with(":::") && !is_mark(line)
            });
            lines.map(str::to_owned).collect::<HashSet<_>>()
        };
        let was: Vec<_> = left.iter().map(|index| lines(old[*index])).collect();
        let mut pairs = Vec::new();
        let is_as_many = left.len() == gap.len();
        for (place, new_index) in gap.enumerate() {
            let now = lines(new[new_index]);
            for (other, (old_index, was)) in left.iter().zip(&was).enumerate() {
                if is_kind(old[*old_index], new[new_index]) {
                    let shared = now.intersection(was).count();
                    let far = if is_as_many { place.abs_diff(other) } else { 0 };
                    pairs.push((Reverse(shared), far, new_index, *old_index));
                }
            }
        }
        pairs.sort_unstable();
        for (.., new_index, old_index) in pairs {
            if from[new_index].is_none() && !from.contains(&Some(old_index)) {
                from[new_index] = Some(old_index);
            }
        }
    }
    from
}

impl Slide {
    /// Whether it has the same bytes. This is for slides as they were read.
    pub(crate) fn is_written_as(&self, other: &Self) -> bool {
        self.head == other.head
            && self.tail == other.tail
            && self.was == other.was
            && self.root.is_written_as(&other.root)
    }

    /// Things that were read again are the ones that they were: all of them if they have the
    /// same outline, and else those that say the same, or have a likely place. `next` gives the
    /// identities of new ones.
    pub(crate) fn keep_ids(&mut self, was: &Slide, next: &mut dyn FnMut() -> Id) {
        let old = was.root.all();
        let new = self.root.all();
        let is_same_outline = old.len() == new.len()
            && old
                .iter()
                .zip(&new)
                .all(|(old, new)| old.kind == new.kind && old.things.len() == new.things.len());
        if is_same_outline {
            let ids: Vec<_> = old.iter().map(|thing| thing.id).collect();
            self.root.set_ids(&ids);
            return;
        }
        let mut ids: Vec<Option<Id>> = vec![None; new.len()];
        let mut left: Vec<&Thing> = old;
        let says_same = |old: &Thing, new: &Thing| {
            old.kind == new.kind && !new.lines.is_empty() && old.lines == new.lines
        };
        let is_like = |old: &Thing, new: &Thing| {
            std::mem::discriminant(&old.kind) == std::mem::discriminant(&new.kind)
        };
        let is_same = |old: &Thing, new: &Thing| !new.kind.is_group() && old == new;
        let rules: [&dyn Fn(&Thing, &Thing) -> bool; 4] = [
            &is_same,
            &says_same,
            &|old, new| old.kind == new.kind,
            &is_like,
        ];
        for rule in rules {
            for (id, new) in ids.iter_mut().zip(&new) {
                if id.is_none()
                    && let Some(at) = left.iter().position(|old| rule(old, new))
                {
                    *id = Some(left.remove(at).id);
                }
            }
        }
        let ids: Vec<_> = ids
            .into_iter()
            .map(|id| id.unwrap_or_else(&mut *next))
            .collect();
        self.root.set_ids(&ids);
    }
}

impl Thing {
    /// Whether it has the same bytes, on whatever line.
    fn is_written_as(&self, other: &Self) -> bool {
        let is_spelled = match (&self.was, &other.was) {
            (Some(a), Some(b)) => {
                (a.is_bare, &a.indent, &a.before, &a.raw)
                    == (b.is_bare, &b.indent, &b.before, &b.raw)
                    && a.kind == b.kind
                    && a.attributes == b.attributes
                    && a.lines == b.lines
                    && a.things.len() == b.things.len()
            }
            (None, None) => true,
            _ => false,
        };
        is_spelled
            && self.kind == other.kind
            && self.attributes == other.attributes
            && self.lines == other.lines
            && self.things.len() == other.things.len()
            && (self.things.iter().zip(&other.things)).all(|(a, b)| a.is_written_as(b))
    }

    fn is_on_same_lines(&self, other: &Self) -> bool {
        self.line() == other.line()
            && (self.things.iter().zip(&other.things)).all(|(a, b)| a.is_on_same_lines(b))
    }

    /// Gives it and all in it these identities, in the order of the text. False if there are not
    /// as many.
    pub(crate) fn set_ids(&mut self, ids: &[Id]) -> bool {
        fn set(thing: &mut Thing, ids: &mut dyn Iterator<Item = Id>) {
            thing.id = ids.next().unwrap_or(thing.id);
            for kid in &mut thing.things {
                set(kid, ids);
            }
            if let Some(was) = &mut thing.was {
                was.things = thing.things.iter().map(|thing| thing.id).collect();
            }
        }
        let is_right = self.all().len() == ids.len();
        if is_right {
            set(self, &mut ids.iter().copied());
        }
        is_right
    }
}
