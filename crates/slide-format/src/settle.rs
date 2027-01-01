//! Two presentations that were made from one, each without knowing of the other: what both
//! changed, for somebody who chooses, and what differs, for somebody who reads it.

mod review;

use std::collections::{HashMap, HashSet};

use folio_format::settle::{Choose, Clash, Difference, Done, Line, Side, lines_between, settle};

use crate::{
    Attributes, Deck, DeckChange, Id, Kind, Part, Thing,
    change::{Put, Set, Words, strs, texts_between},
    edit::OF_PLACE,
};

/// Something of a presentation, as a person finds it.
struct Named {
    what: &'static str,
    place: String,
    /// What it says.
    text: String,
    /// Its number in what holds it.
    number: usize,
    /// All that it holds.
    inside: Vec<Id>,
    /// Its place among all.
    order: usize,
}

fn label(thing: &Thing) -> String {
    if let Some(name) = thing.attributes.get("name") {
        return name.to_owned();
    }
    if let Kind::Picture(picture) = &thing.kind {
        let path = picture.trim_end_matches(')').rsplit_once("](");
        return path.map_or(picture.as_str(), |(_, path)| path).to_owned();
    }
    let head = thing.kind.head();
    head.trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned()
}

fn words_of(thing: &Thing) -> String {
    let all = thing.all().into_iter();
    let all = all.flat_map(|thing| &thing.lines);
    let lines: Vec<&str> = all.map(String::as_str).collect();
    match lines.is_empty() {
        true => label(thing),
        false => lines.join("\n"),
    }
}

fn names(deck: &Deck) -> HashMap<Id, Named> {
    let mut names = HashMap::new();
    let mut slides = 0;
    let mut put = |id: Id, mut named: Named| {
        named.order = names.len();
        names.insert(id, named);
    };
    for part in deck.parts.iter().filter(|part| !part.is_text()) {
        let slide = format!("Slide {}", slides + 1);
        let named = |what, place, text, number, inside| Named {
            what,
            place,
            text,
            number,
            inside,
            order: 0,
        };
        match part {
            Part::Slide(of) => {
                let root = &of.root;
                let title = root.all().into_iter();
                let mut title = title.filter(|thing| thing.kind == Kind::Title);
                let text = title.next().map_or_else(|| slide.clone(), words_of);
                let inside = root.all().iter().map(|thing| thing.id).collect();
                put(
                    root.id,
                    named("slide", slide.clone(), text, slides + 1, inside),
                );
                for holder in root.all() {
                    for (index, thing) in holder.things.iter().enumerate() {
                        let place = format!("{slide}, {}", label(thing));
                        let inside = thing.all().iter().map(|thing| thing.id).collect();
                        put(
                            thing.id,
                            named("object", place, words_of(thing), index + 1, inside),
                        );
                    }
                }
                slides += 1;
            }
            Part::Broken(id, text, _) => {
                put(
                    *id,
                    named("slide", slide, text.clone(), slides + 1, vec![*id]),
                );
                slides += 1;
            }
            Part::Look(id, _, text) => {
                put(
                    *id,
                    named("look", "Look".into(), text.clone(), 1, vec![*id]),
                );
            }
            Part::Text(..) => {}
        }
    }
    names
}

/// The attributes of the slides, of what they hold and of the look.
fn attributes(deck: &Deck) -> HashMap<Id, &Attributes> {
    let mut all = HashMap::new();
    for part in &deck.parts {
        match part {
            Part::Look(id, look, _) => drop(all.insert(*id, look)),
            Part::Slide(slide) => {
                let things = slide.root.all().into_iter();
                all.extend(things.map(|thing| (thing.id, &thing.attributes)));
            }
            _ => {}
        }
    }
    all
}

/// The lines of all that has some, and with `between` those after each part.
fn lines(deck: &Deck, between: bool) -> HashMap<Id, Vec<String>> {
    let split = |text: &str| text.split('\n').map(str::to_owned).collect();
    if between {
        let texts = texts_between(deck).into_iter();
        return texts.map(|(id, text)| (id, split(text))).collect();
    }
    let mut all = HashMap::new();
    for part in &deck.parts {
        match part {
            Part::Broken(id, text, _) => drop(all.insert(*id, split(text))),
            Part::Slide(slide) => {
                let things = slide.root.all().into_iter();
                all.extend(things.map(|thing| (thing.id, thing.lines.clone())));
            }
            _ => {}
        }
    }
    all
}

/// The lines of a text that was made from `was`, which can have had none. One empty line stood for
/// that in the text.
fn lines_in<'a>(text: &'a str, was: &[String]) -> Vec<&'a str> {
    let text = match was {
        [] => text.strip_suffix('\n').unwrap_or(text),
        _ => text,
    };
    match text.is_empty() && was.len() != 1 {
        true => Vec::new(),
        false => text.split('\n').collect(),
    }
}

/// What a change says of the attributes of one thing, by name. `None` for one that went away.
fn said(set: &Set) -> HashMap<String, Option<String>> {
    let words = Attributes::read(&set.words);
    let words = words.iter().map(|(name, value)| {
        let value = value.map_or_else(String::new, str::to_owned);
        (name.to_owned(), Some(value))
    });
    let less = set.less.iter().map(|name| (name.clone(), None));
    words.chain(less).collect()
}

/// Some attributes as a person writes them, or nothing if none is there.
fn written(of: Option<&&Attributes>, names: &[&str]) -> Option<String> {
    let of = of?;
    let there = names.iter().filter(|name| of.has(name));
    let words: Vec<String> = there
        .map(|name| match of.get(name) {
            Some(value) => format!("{name}={value}"),
            None => (*name).to_owned(),
        })
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The attributes that belong together, and what to call them.
fn together(names: &HashSet<&str>) -> Vec<(&'static str, Vec<String>)> {
    let mut all = Vec::new();
    let place = OF_PLACE.iter().filter(|name| names.contains(*name));
    let place: Vec<String> = place.map(|name| (*name).to_owned()).collect();
    if !place.is_empty() {
        all.push(("position", place));
    }
    let mut rest: Vec<&&str> = names
        .iter()
        .filter(|name| !OF_PLACE.contains(name))
        .collect();
    rest.sort_unstable();
    all.extend(
        rest.into_iter()
            .map(|name| ("look", vec![(*name).to_owned()])),
    );
    all
}

fn forget(change: &mut DeckChange, id: Id, names: &[String]) {
    for set in change.set.iter_mut().filter(|set| set.id == id) {
        let mut words = Attributes::read(&set.words);
        names.iter().for_each(|name| words.remove(name));
        set.words = Attributes::default().difference(&words).0;
        set.less.retain(|name| !names.contains(name));
    }
}

/// Which identities a change does something to, besides moving or deleting them.
fn touched(change: &DeckChange) -> HashSet<Id> {
    let set = change.set.iter().map(|set| set.id);
    let words = change.words.iter().map(|words| words.id);
    let new = change.put.iter().filter(|put| put.text.is_some());
    let new = new.map(|put| put.of);
    let mut all: HashSet<Id> = set.chain(words).chain(new).collect();
    all.remove(&0);
    all
}

impl Deck {
    /// What two made of this presentation, first `mine` and then `theirs`, without what lost
    /// where both changed the same. Then theirs can be applied, and mine after it. With
    /// `is_review` it asks about all that theirs has, also where nobody else did anything.
    pub fn settle(
        &self,
        mine: &Deck,
        theirs: &Deck,
        is_review: bool,
        choose: &mut Choose<'_>,
    ) -> [DeckChange; 2] {
        let mut own = self.difference(mine);
        let mut other = self.difference(theirs);
        if is_review && !other.is_empty() {
            // What both changed is mine there, so that the rest is what only they did.
            let [_, alone] = self.settle(mine, theirs, false, &mut |_| Side::Mine);
            self.refuse(theirs, &alone, &mut other, choose);
        }
        if own.is_empty() && !is_review || other.is_empty() {
            return [own, other];
        }
        let was = names(self);
        let now = [names(mine), names(theirs)];
        let text = |of: &HashMap<Id, Named>, id: &Id| of.get(id).map(|named| named.text.clone());
        let place = |id: &Id| was.get(id).map_or_else(String::new, |of| of.place.clone());

        // What one deleted, and the other put something in or changed.
        let changed = [touched(&own), touched(&other)];
        let [own_now, their_now] = &now;
        let sides = [
            (Side::Mine, &mut own.gone, &changed[1], their_now),
            (Side::Theirs, &mut other.gone, &changed[0], own_now),
        ];
        let mut lost: [HashSet<Id>; 2] = Default::default();
        let mut emptied: [HashSet<Id>; 2] = Default::default();
        for (by, gone, touched, now) in sides {
            gone.retain(|one| {
                let Some(named) = was.get(&one.id) else {
                    return true;
                };
                let inside: &[Id] = match one.leaves {
                    true => &[one.id],
                    false => &named.inside,
                };
                let loser = usize::from(by == Side::Mine);
                let mut there = inside.iter().filter(|id| touched.contains(id));
                // The other one can have taken what it was in away, and changed what was in it.
                let words = there.find_map(|id| text(now, id));
                let Some(words) = text(now, &one.id).filter(|_| words.is_some()).or(words) else {
                    if !one.leaves {
                        emptied[loser].extend(inside);
                    }
                    return true;
                };
                let (mine, theirs) = match by {
                    Side::Mine => (None, Some(words)),
                    Side::Theirs => (Some(words), None),
                };
                let is_gone = choose(Clash {
                    what: named.what,
                    place: named.place.clone(),
                    base: Some(named.text.clone()),
                    mine,
                    theirs,
                    ..Clash::default()
                }) == by;
                if is_gone {
                    lost[loser].extend(inside);
                    if !one.leaves {
                        emptied[loser].extend(inside);
                    }
                }
                is_gone
            });
        }
        // What is deleted takes with it what the other one did there.
        for (index, change) in [&mut own, &mut other].into_iter().enumerate() {
            let (lost, emptied) = (&lost[index], &emptied[index]);
            let is_in = |put: &Put| match put.text {
                Some(_) => emptied.contains(&put.of),
                None => lost.contains(&put.id),
            };
            change.put.retain(|put| !is_in(put));
            // Nor is it only taken apart, which would leave what was in it.
            change
                .gone
                .retain(|gone| !gone.leaves || !emptied.contains(&gone.id));
            change.set.retain(|set| !lost.contains(&set.id));
            change.words.retain(|words| !lost.contains(&words.id));
        }

        // What both put somewhere else.
        let theirs_moved: HashSet<Id> = {
            let moved = other.put.iter().filter(|put| put.text.is_none());
            moved.map(|put| put.id).collect()
        };
        own.put.retain(|put| {
            if put.text.is_some() || !theirs_moved.contains(&put.id) {
                return true;
            }
            let number = |of: &HashMap<Id, Named>| of.get(&put.id).map(|of| of.number.to_string());
            let (mine, theirs) = (number(&now[0]), number(&now[1]));
            if mine == theirs {
                return true;
            }
            choose(Clash {
                what: "order",
                place: place(&put.id),
                base: number(&was),
                mine,
                theirs,
                ..Clash::default()
            }) == Side::Mine
        });

        self.settle_attributes([mine, theirs], &was, [&mut own, &mut other], choose);
        for between in [false, true] {
            self.settle_words(
                [mine, theirs],
                (between, is_review),
                &was,
                [&mut own, &mut other],
                choose,
            );
        }
        [own, other]
    }

    fn settle_attributes(
        &self,
        [mine, theirs]: [&Deck; 2],
        was: &HashMap<Id, Named>,
        [own, other]: [&mut DeckChange; 2],
        choose: &mut Choose<'_>,
    ) {
        let there: HashMap<Id, Set> = {
            let sets = other.set.iter();
            sets.map(|set| (set.id, set.clone())).collect()
        };
        let [base, mine, theirs] = [self, mine, theirs].map(attributes);
        for set in own.set.clone() {
            let Some(their_set) = there.get(&set.id) else {
                continue;
            };
            let id = set.id;
            let place = was.get(&id).map_or("", |named| &named.place);
            let (a, b) = (said(&set), said(their_set));
            let both = a
                .iter()
                .filter(|(name, value)| b.get(*name).is_some_and(|there| there != *value));
            let both: HashSet<&str> = both.map(|(name, _)| name.as_str()).collect();
            for (what, mut names) in together(&both) {
                if what == "position" {
                    // Half of one place and half of another would be none.
                    let is_said = |name: &str| a.contains_key(name) || b.contains_key(name);
                    let all = OF_PLACE.iter().filter(|name| is_said(name));
                    names = all.map(|name| (*name).to_owned()).collect();
                }
                let strs: Vec<&str> = names.iter().map(String::as_str).collect();
                let value = |of: &HashMap<Id, &Attributes>| written(of.get(&id), &strs);
                let side = choose(Clash {
                    what,
                    place: place.to_owned(),
                    base: value(&base),
                    mine: value(&mine),
                    theirs: value(&theirs),
                    ..Clash::default()
                });
                match side {
                    Side::Mine => forget(other, id, &names),
                    Side::Theirs => forget(own, id, &names),
                }
            }
            if let (Some(a), Some(b)) = (&set.head, &their_set.head)
                && a != b
            {
                let side = choose(Clash {
                    what: "object",
                    place: place.to_owned(),
                    base: Some(place.to_owned()),
                    mine: Some(a.clone()),
                    theirs: Some(b.clone()),
                    ..Clash::default()
                });
                let loser = match side {
                    Side::Mine => &mut *other,
                    Side::Theirs => &mut *own,
                };
                let sets = loser.set.iter_mut().filter(|set| set.id == id);
                sets.for_each(|set| set.head = None);
            }
        }
        for change in [own, other] {
            change
                .set
                .retain(|set| !set.words.is_empty() || !set.less.is_empty() || set.head.is_some());
            change.forget_groups();
        }
    }

    fn settle_words(
        &self,
        [mine, theirs]: [&Deck; 2],
        (between, is_review): (bool, bool),
        was: &HashMap<Id, Named>,
        [own, other]: [&mut DeckChange; 2],
        choose: &mut Choose<'_>,
    ) {
        let of = |change: &DeckChange| -> Vec<Id> {
            let words = if between {
                &change.between
            } else {
                &change.words
            };
            words.iter().map(|words| words.id).collect()
        };
        let (mut both, own_ones) = (of(other), of(own));
        both.retain(|id| is_review || own_ones.contains(id));
        if both.is_empty() {
            return;
        }
        let [base, mine, theirs] = [self, mine, theirs].map(|deck| lines(deck, between));
        for id in both {
            let (Some(base), Some(theirs)) = (base.get(&id), theirs.get(&id)) else {
                continue;
            };
            // The text after a part stays when the part goes, and has another end when a part comes
            // after it. That is not what I did to the text.
            let is_as_before = between && !own_ones.contains(&id);
            let Some(mine) = (if is_as_before {
                Some(base)
            } else {
                mine.get(&id)
            }) else {
                continue;
            };
            let place = was.get(&id).map_or("Slides", |named| &named.place);
            let mut ask = |line: Line| {
                choose(Clash {
                    what: line.what(),
                    place: place.to_owned(),
                    base: line.base,
                    mine: line.mine,
                    theirs: line.theirs,
                    is_alone: line.is_alone,
                    ..Clash::default()
                })
            };
            let [old, a, b] = [base, mine, theirs].map(|lines| lines.join("\n"));
            let Some((a, b)) = settle(&old, &a, &b, is_review, &mut ask) else {
                continue;
            };
            for (change, text, was) in [(&mut *own, a, mine), (&mut *other, b, theirs)] {
                let lines = lines_in(&text, was);
                let words = if between {
                    &mut change.between
                } else {
                    &mut change.words
                };
                words.retain(|words| words.id != id);
                words.extend(Words::between(id, &strs(base), &lines));
            }
        }
    }

    /// What differs in `new`, which was made from this one, in its order.
    pub fn differences(&self, new: &Deck) -> Vec<Difference> {
        let change = self.difference(new);
        let (was, now) = (names(self), names(new));
        let mut found: Vec<(usize, Difference)> = Vec::new();
        let mut add = |id: &Id, what: Option<&'static str>, done, before, after| {
            let Some(named) = now.get(id).or(was.get(id)) else {
                return;
            };
            let difference = Difference {
                part: String::new(),
                what: what.unwrap_or(named.what),
                place: named.place.clone(),
                done,
                before,
                after,
            };
            found.push((named.order, difference));
        };
        let text = |of: &HashMap<Id, Named>, id: &Id| of.get(id).map(|named| named.text.clone());
        for put in &change.put {
            match &put.text {
                Some(_) => add(&put.id, None, Done::Added, None, text(&now, &put.id)),
                None => {
                    let number = |of: &HashMap<Id, Named>| {
                        of.get(&put.id).map(|named| named.number.to_string())
                    };
                    add(&put.id, None, Done::Moved, number(&was), number(&now));
                }
            }
        }
        for gone in &change.gone {
            add(&gone.id, None, Done::Deleted, text(&was, &gone.id), None);
        }
        let [old, new_ones] = [self, new].map(attributes);
        for set in &change.set {
            let words = said(set);
            let names: HashSet<&str> = words.keys().map(String::as_str).collect();
            for (what, names) in together(&names) {
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let value = |of: &HashMap<Id, &Attributes>| written(of.get(&set.id), &names);
                let (before, after) = (value(&old), value(&new_ones));
                add(&set.id, Some(what), Done::Changed, before, after);
            }
            if let Some(head) = &set.head {
                add(&set.id, None, Done::Changed, None, Some(head.clone()));
            }
        }
        let [old, new_ones] = [self, new].map(|deck| lines(deck, false));
        for words in &change.words {
            let text =
                |of: &HashMap<Id, Vec<String>>| of.get(&words.id).map(|lines| lines.join("\n"));
            let (old, new) = (text(&old).unwrap_or_default(), text(&new_ones));
            for (done, _, before, after) in lines_between(&old, &new.unwrap_or_default()) {
                add(&words.id, Some("words"), done, before, after);
            }
        }
        found.sort_by_key(|(order, _)| *order);
        found
            .into_iter()
            .map(|(_, difference)| difference)
            .collect()
    }
}
