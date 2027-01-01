//! Does a change to a presentation that others may have changed since it was made. The result
//! follows only from the two, and whatever has no place any more is left out.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use crate::{
    Attributes, Deck, DeckChange, Dot, End, Id, Kind, Part, Slide, Thing,
    change::{Gone, Hold, Put, Set, Spelled, Words, end_of},
    edit::OF_PLACE,
    identity::{Identities, Ids, LOOK, made, text_after},
    parse::{DEEPEST, head},
    slides::{end_line, write_look},
    tie::ENDS,
};

/// A part that is not text, and the text after it.
struct Solid {
    part: Part,
    after: String,
}

struct Work {
    ids: Ids,
    newline: &'static str,
    /// The text before the first part.
    start: String,
    solids: Vec<Solid>,
    /// The slide of each thing, and the part itself for each part.
    home: HashMap<Id, Id>,
    /// The slides that are not as they were, with what the ends of their lines held on to.
    touched: Vec<Id>,
    holds: BTreeMap<(Id, bool), Id>,
    /// Things that may say what they cannot say where they are now, and what was changed of them,
    /// which is nothing for one that moved.
    unsure: Vec<(Id, Vec<String>)>,
    /// Those whose name or group may be taken.
    named: Vec<Id>,
    grouped: Vec<Id>,
    /// Rows and columns that something was taken from.
    robbed: Vec<Id>,
    /// Where things were that are gone.
    went: HashMap<Id, Thing>,
}

impl Deck {
    /// Does what [`Self::difference`] gave. What it is about can be gone, and it can come from
    /// anywhere: what cannot be done is left out.
    pub fn apply(&mut self, change: &DeckChange) {
        self.try_change(change, true);
    }

    /// Without `counts` the things do not know their lines after it, which takes less time.
    pub(crate) fn try_change(&mut self, change: &DeckChange, counts: bool) {
        if change.is_empty() {
            return;
        }
        let newline = self.newline();
        let mut work = Work::new(self, newline);
        let last = work.solids.last();
        let last = last.map(|solid| (solid.part.id(), solid.after.clone()));
        for put in &change.put {
            match put.of {
                0 => work.put_part(put),
                _ => work.put_thing(put),
            }
        }
        for gone in &change.gone {
            work.go(gone);
        }
        work.end_parts(last, change);
        for set in &change.set {
            work.set(set);
        }
        for hold in &change.holds {
            work.hold(hold, change.says_end(hold));
        }
        for words in &change.words {
            work.write(words);
        }
        for words in &change.between {
            work.write_between(words);
        }
        work.settle_names(&change.groups);
        work.settle_unsure();
        work.settle_ends();
        work.read_again();
        work.end_lines();
        for spelled in change.spelled.iter().filter(|spelled| spelled.id != 0) {
            work.spell(spelled);
        }
        work.end_lines();
        if counts {
            work.count_lines();
        }
        self.parts = Vec::new();
        work.give_back(&mut self.parts);
        self.name_parts();
        for spelled in change.spelled.iter().filter(|spelled| spelled.id == 0) {
            let text = spelled.text(&self.text(), &self.all_ids());
            let whole = text.and_then(|text| Self::with_all_ids(&text, &spelled.ids));
            if let Some(whole) = whole {
                self.parts = whole.parts;
                self.share_ids();
            }
        }
    }

    fn with_all_ids(text: &str, mut ids: &[Id]) -> Option<Self> {
        let deck = Self::parse(text);
        let mut identities = Vec::new();
        for part in deck.parts.iter().filter(|part| !part.is_text()) {
            let (own, rest) = ids.split_at_checked(part.ids().len())?;
            identities.push(own.to_vec());
            ids = rest;
        }
        Self::with_identities(text, &Identities(identities)).filter(|_| ids.is_empty())
    }
}

/// Whether this can hold others. What is below the head of a text would be its words.
fn holds_things(thing: &Thing) -> bool {
    !thing.kind.is_text()
}

/// How many things hold one another in it.
fn height(thing: &Thing) -> usize {
    1 + thing.things.iter().map(height).max().unwrap_or(0)
}

fn depth_of(root: &Thing, id: Id) -> Option<usize> {
    if root.id == id {
        return Some(0);
    }
    root.things
        .iter()
        .find_map(|thing| Some(depth_of(thing, id)? + 1))
}

impl Work {
    fn new(deck: &mut Deck, newline: &'static str) -> Self {
        let mut work = Self {
            newline,
            ids: deck.ids.clone(),
            start: String::new(),
            solids: Vec::new(),
            home: HashMap::new(),
            touched: Vec::new(),
            holds: BTreeMap::new(),
            unsure: Vec::new(),
            named: Vec::new(),
            grouped: Vec::new(),
            robbed: Vec::new(),
            went: HashMap::new(),
        };
        for part in std::mem::take(&mut deck.parts) {
            match part {
                Part::Text(_, text) => *work.text_mut() += &text,
                part => {
                    work.settle_in(&part);
                    work.solids.push(Solid {
                        part,
                        after: String::new(),
                    });
                }
            }
        }
        work
    }

    fn give_back(self, parts: &mut Vec<Part>) {
        let text = |parts: &mut Vec<Part>, before: Id, text: String| {
            if !text.is_empty() {
                parts.push(Part::Text(text_after(before), text));
            }
        };
        text(parts, 0, self.start);
        for solid in self.solids {
            let id = solid.part.id();
            parts.push(solid.part);
            text(parts, id, solid.after);
        }
    }

    /// The text after the last part.
    fn text_mut(&mut self) -> &mut String {
        match self.solids.last_mut() {
            Some(solid) => &mut solid.after,
            None => &mut self.start,
        }
    }

    fn settle_in(&mut self, part: &Part) {
        fn settle(thing: &Thing, slide: Id, home: &mut HashMap<Id, Id>) {
            home.insert(thing.id, slide);
            for thing in &thing.things {
                settle(thing, slide, home);
            }
        }
        match part {
            Part::Slide(slide) => settle(&slide.root, slide.root.id, &mut self.home),
            part => {
                self.home.insert(part.id(), part.id());
            }
        }
    }

    fn at(&self, part: Id) -> Option<usize> {
        let mut solids = self.solids.iter();
        solids
            .position(|solid| solid.part.id() == part)
            .filter(|_| part != 0)
    }

    fn slide(&self, id: Id) -> Option<&Slide> {
        match &self.solids[self.at(id)?].part {
            Part::Slide(slide) => Some(slide),
            _ => None,
        }
    }

    /// The slide, to change it.
    fn slide_mut(&mut self, id: Id) -> Option<&mut Slide> {
        let at = self.at(id)?;
        let Part::Slide(slide) = &mut self.solids[at].part else {
            return None;
        };
        if !self.touched.contains(&id) {
            self.touched.push(id);
            for line in slide.root.all() {
                for name in ENDS {
                    let on = end_of(line, name);
                    let on = on
                        .as_ref()
                        .and_then(End::name)
                        .and_then(|name| slide.named(name));
                    if let Some(on) = on {
                        self.holds.entry((line.id, name == "to")).or_insert(on.id);
                    }
                }
            }
        }
        Some(Arc::make_mut(slide))
    }

    fn slide_of(&self, thing: Id) -> Option<&Slide> {
        self.slide(*self.home.get(&thing)?)
    }

    fn thing(&self, id: Id) -> Option<&Thing> {
        self.slide_of(id)?.root.find(id)
    }

    fn thing_mut(&mut self, id: Id) -> Option<&mut Thing> {
        let slide = *self.home.get(&id)?;
        self.slide_mut(slide)?.root.find_mut(id)
    }

    /// The identities that came with something new, or others where they cannot be.
    fn fresh(&self, seed: Id, ids: &[Id], count: usize) -> Vec<Id> {
        let mut taken: HashSet<Id> = HashSet::from([0, LOOK, seed]);
        let mut number = 0;
        let ids = (0..count).map(|index| {
            let mut id = ids.get(index).copied().unwrap_or(0);
            while self.home.contains_key(&id) || !taken.insert(id) {
                number += 1;
                id = made(seed, number);
            }
            id
        });
        ids.collect()
    }

    fn put_part(&mut self, put: &Put) {
        let is_look = put.id == LOOK;
        let is_known = self.home.contains_key(&put.id);
        let solid = match &put.text {
            Some(text) => {
                let mut parts = Deck::parse(text).parts.into_iter();
                let part = parts.next().filter(|part| !part.is_text());
                let Some(mut part) = part.filter(|_| put.id != 0) else {
                    return;
                };
                if is_known {
                    // Two people gave the presentation a look at the same time.
                    if let (true, Part::Look(_, look, _)) = (is_look, &part) {
                        let words = Attributes::default().difference(look).0;
                        self.set_look(LOOK, &words, &[]);
                    }
                    return;
                }
                if is_look && !matches!(part, Part::Look(..)) {
                    return;
                }
                match &mut part {
                    Part::Look(id, ..) | Part::Broken(id, ..) | Part::Text(id, _) => *id = put.id,
                    Part::Slide(slide) => {
                        let slide = Arc::make_mut(slide);
                        slide.ids = self.ids.clone();
                        let count = slide.root.all().len() - 1;
                        let mut ids = self.fresh(put.id, &put.ids, count);
                        ids.insert(0, put.id);
                        slide.root.set_ids(&ids);
                    }
                }
                let after = match parts.next() {
                    Some(Part::Text(_, text)) => text,
                    _ => String::new(),
                };
                self.settle_in(&part);
                Solid { part, after }
            }
            None => {
                let Some(at) = self.at(put.id) else {
                    return;
                };
                let mut solid = self.solids.remove(at);
                if !solid.after.trim().is_empty() {
                    // What stands between the slides stays there.
                    let text = std::mem::take(&mut solid.after);
                    self.text_before(at).push_str(&text);
                }
                solid
            }
        };
        let (after, before) = (self.at(put.after), self.at(put.before));
        let first = usize::from(self.at(LOOK) == Some(0));
        let at = match (after, before) {
            _ if is_look && put.after == 0 => 0,
            (after, Some(before)) if after.is_none_or(|after| after < before) => before,
            (Some(_), _) if put.before == 0 => self.solids.len(),
            (Some(after), _) => after + 1,
            _ if put.before == 0 => self.solids.len(),
            _ if put.after == 0 => first,
            _ => self.solids.len(),
        };
        self.solids.insert(at, solid);
    }

    fn text_before(&mut self, at: usize) -> &mut String {
        match at.checked_sub(1) {
            Some(before) => &mut self.solids[before].after,
            None => &mut self.start,
        }
    }

    fn put_thing(&mut self, put: &Put) {
        let mut new = match &put.text {
            Some(_) if put.id == 0 || self.home.contains_key(&put.id) => return,
            Some(text) => {
                let Some(mut thing) = read_one(text) else {
                    return;
                };
                let mut ids = self.fresh(put.id, &put.ids, thing.all().len() - 1);
                ids.insert(0, put.id);
                thing.set_ids(&ids);
                Some(thing)
            }
            None => None,
        };
        let Some(thing) = new.as_ref().or_else(|| self.thing(put.id)) else {
            return;
        };
        if thing.kind == Kind::Slide || self.at(put.id).is_some() {
            return;
        }
        // Where it is now, without it.
        let kind = thing.kind.clone();
        let height = height(thing);
        let is_inside = |id: Id| thing.find(id).is_some();
        let Some((of, _)) = self.place_for(put, &kind).filter(|(of, _)| !is_inside(*of)) else {
            return;
        };
        let depth = self
            .slide_of(of)
            .and_then(|slide| depth_of(&slide.root, of));
        if depth.is_none_or(|depth| depth + height > DEEPEST + 1) {
            return;
        }
        if new.is_none() {
            new = self.take(put.id);
        }
        // It could have stood before its new place.
        let (Some(mut thing), Some((of, at))) = (new, self.place_for(put, &kind)) else {
            return;
        };
        let to = self.home[&of];
        if self.home.get(&put.id) != Some(&to) {
            forget(&mut thing);
            for thing in thing.all() {
                self.home.insert(thing.id, to);
                self.named.push(thing.id);
                self.grouped.push(thing.id);
            }
        }
        self.unsure.push((put.id, Vec::new()));
        if let Some(of) = self.thing_mut(of) {
            of.things.insert(at.min(of.things.len()), thing);
        }
    }

    /// What holds it from now on, and its number there: beside its neighbours, or else beside
    /// them where they are now, or in the slide.
    fn place_for(&self, put: &Put, kind: &Kind) -> Option<(Id, usize)> {
        let can_hold = |of: &Thing| {
            let is_right = match kind {
                Kind::Series(_) => matches!(of.kind, Kind::Window(_)),
                Kind::Speaker => of.kind == Kind::Slide,
                _ => true,
            };
            is_right && holds_things(of)
        };
        if let Some(of) = self.thing(put.of) {
            let place = |id: Id| of.things.iter().position(|thing| thing.id == id && id != 0);
            let (after, before) = (place(put.after), place(put.before));
            // What one says to a slide stays at its end.
            let notes = of.things.iter().rev();
            let notes = notes
                .take_while(|thing| thing.kind == Kind::Speaker)
                .count();
            let end = match *kind == Kind::Speaker {
                true => of.things.len(),
                false => (of.things.len() - notes).max(after.map_or(0, |after| after + 1)),
            };
            let at = match (after, before) {
                (after, Some(before)) if after.is_none_or(|after| after < before) => before,
                _ if put.before == 0 => end,
                (Some(after), _) => after + 1,
                _ if put.after == 0 => 0,
                _ => end,
            };
            return can_hold(of).then_some((of.id, at));
        }
        // It was on something that went away.
        let slide = self.slide(put.slide)?;
        if kind.is_mark() {
            return None;
        }
        for (id, more) in [(put.after, 1), (put.before, 0)] {
            let place = slide
                .root
                .parent_of(id)
                .filter(|(of, _)| id != 0 && of.kind.is_group());
            if let Some((of, at)) = place.filter(|(of, _)| can_hold(of)) {
                return Some((of.id, at + more));
            }
        }
        let notes = slide.root.things.iter().rev();
        let notes = notes
            .take_while(|thing| thing.kind == Kind::Speaker)
            .count();
        can_hold(&slide.root).then_some((slide.root.id, slide.root.things.len() - notes))
    }

    fn take(&mut self, id: Id) -> Option<Thing> {
        let home = *self.home.get(&id)?;
        let of = self.slide(home)?.root.parent_of(id)?.0.id;
        self.robbed.push(of);
        Some(self.slide_mut(home)?.take(id))
    }

    fn go(&mut self, gone: &Gone) {
        if let Some(at) = self.at(gone.id) {
            let solid = self.solids.remove(at);
            for id in solid.part.ids() {
                self.home.remove(&id);
            }
            if !solid.after.trim().is_empty() {
                self.text_before(at).push_str(&solid.after);
            }
            return;
        }
        let place = |work: &Self| {
            let (of, at) = work.slide_of(gone.id)?.root.parent_of(gone.id)?;
            Some((of.id, at))
        };
        let Some((of, at)) = place(self) else {
            return;
        };
        let Some(mut thing) = self.take(gone.id) else {
            return;
        };
        self.home.remove(&thing.id);
        let left = match gone.leaves && thing.kind.is_group() {
            true => std::mem::take(&mut thing.things),
            false => Vec::new(),
        };
        for thing in &left {
            self.unsure.push((thing.id, Vec::new()));
        }
        if let Some(of) = self.thing_mut(of) {
            of.things.splice(at..at, left);
        }
        for thing in thing.all() {
            self.home.remove(&thing.id);
            let mut thing = thing.clone();
            thing.things.clear();
            self.went.insert(thing.id, thing);
        }
    }

    /// Rows that others left empty go away, and the parts have the lines between them that they
    /// need.
    fn end_parts(&mut self, last: Option<(Id, String)>, change: &DeckChange) {
        let mut robbed = std::mem::take(&mut self.robbed);
        while let Some(id) = robbed.pop() {
            let is_empty = self.thing(id).is_some_and(|thing| {
                matches!(thing.kind, Kind::Row | Kind::Column) && thing.things.is_empty()
            });
            if is_empty {
                self.take(id);
                self.home.remove(&id);
                robbed.append(&mut self.robbed);
            }
        }
        let now = self.solids.last().map(|solid| solid.part.id());
        if let (Some((was, after)), Some(now)) = (last, now)
            && was != now
        {
            if let Some(at) = self.at(was)
                && self.solids[at].after.is_empty()
                && !matches!(self.solids[at].part, Part::Broken(..))
            {
                self.solids[at].after = self.newline.into();
            }
            // The one that is the last now ends as the other did.
            let is_new = |put: &Put| put.id == now && put.text.is_some();
            let text = self.text_mut();
            if text.trim().is_empty() && !change.put.iter().any(is_new) {
                *text = match after.trim().is_empty() {
                    true => after,
                    false => String::new(),
                };
            }
        }
        self.end_lines();
    }

    /// Only the last line of the file can be without an end.
    fn end_lines(&mut self) {
        let newline = self.newline;
        let end = |text: &mut String| {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push_str(newline);
            }
        };
        let count = self.solids.len();
        if count > 0 {
            end(&mut self.start);
        }
        for (index, solid) in self.solids.iter_mut().enumerate() {
            if index + 1 < count {
                end(&mut solid.after);
            }
            if index + 1 < count || !solid.after.is_empty() {
                end_line(&mut solid.part, newline);
            }
        }
    }

    fn set_look(&mut self, id: Id, words: &str, less: &[String]) -> bool {
        let newline = self.newline;
        let Some(at) = self.at(id) else {
            return false;
        };
        let Part::Look(_, look, text) = &mut self.solids[at].part else {
            return false;
        };
        let was = look.clone();
        look.take(words, less);
        if *look != was {
            write_look(look, text, newline);
        }
        true
    }

    fn set(&mut self, set: &Set) {
        if self.set_look(set.id, &set.words, &set.less) {
            return;
        }
        let head = set
            .head
            .as_deref()
            .filter(|text| !text.contains(['\n', '\r']));
        let kind = head.and_then(head_of);
        let words = Attributes::read(&set.words);
        let Some(thing) = self.thing_mut(set.id) else {
            return;
        };
        if let Some(kind) = kind.filter(|_| thing.kind != Kind::Slide) {
            thing.kind = kind;
        }
        thing.attributes.take(&set.words, &set.less);
        for name in ENDS {
            if words.has(name) || set.less.iter().any(|less| less == name) {
                self.holds.remove(&(set.id, name == "to"));
            }
        }
        let names = words.iter().map(|(name, _)| name.to_owned());
        self.unsure
            .push((set.id, names.chain(set.less.iter().cloned()).collect()));
        if words.has("name") {
            self.named.push(set.id);
        }
        if words.has("group") {
            self.grouped.push(set.id);
        }
    }

    /// Where the line `is_said` to go there it does, whatever the name is now. Otherwise somebody
    /// else can have said where it goes, and then it has another name.
    fn hold(&mut self, hold: &Hold, is_said: bool) {
        let has_name = || {
            let end = end_of(self.thing(hold.line)?, ENDS[usize::from(hold.to)])?;
            Some(end.name()? == self.thing(hold.on)?.name()?)
        };
        if self.home.contains_key(&hold.line) && (is_said || has_name() == Some(true)) {
            self.holds.insert((hold.line, hold.to), hold.on);
        }
    }

    fn write(&mut self, words: &Words) {
        if let Some(at) = self.at(words.id)
            && let Part::Broken(_, text, _) = &mut self.solids[at].part
        {
            *text = change_text(text, words);
            return;
        }
        let Some(thing) = self.thing_mut(words.id) else {
            return;
        };
        if thing.kind.is_text() || thing.kind == Kind::Table {
            thing.lines = words.change(&thing.lines);
            for line in &mut thing.lines {
                if line.contains('\n') {
                    *line = line.replace('\n', " ");
                }
            }
        }
    }

    fn write_between(&mut self, words: &Words) {
        let text = match self.at(words.id) {
            Some(at) => &mut self.solids[at].after,
            None if words.id == 0 => &mut self.start,
            None => return,
        };
        *text = change_text(text, words);
    }

    /// Two people can give the same name or group to different things.
    fn settle_names(&mut self, groups: &[(Id, Id)]) {
        for id in std::mem::take(&mut self.named) {
            let Some(slide) = self.slide_of(id) else {
                continue;
            };
            let name = slide.root.find(id).and_then(Thing::name);
            let all = slide.root.all().into_iter();
            let is_taken = |name: &str| {
                all.clone()
                    .any(|other| other.id != id && other.name() == Some(name))
            };
            if name.is_some_and(is_taken) {
                let name = slide.free_name();
                if let Some(thing) = self.thing_mut(id) {
                    thing.attributes.set("name", Some(&name));
                }
            }
        }
        let grouped = std::mem::take(&mut self.grouped);
        let new: HashSet<Id> = grouped.iter().copied().collect();
        let with: HashMap<Id, Id> = groups.iter().copied().collect();
        let group_of = |thing: &Thing| thing.attributes.get("group").map(str::to_owned);
        // First those that begin a group, and then those that are in it with them.
        for id in grouped.iter().filter(|id| !with.contains_key(id)) {
            let Some(slide) = self.slide_of(*id) else {
                continue;
            };
            let Some(group) = slide.root.find(*id).and_then(group_of) else {
                continue;
            };
            let all = slide.root.all().into_iter();
            let others = all
                .filter(|thing| !new.contains(&thing.id))
                .filter_map(group_of);
            if others.collect::<HashSet<_>>().contains(&group) {
                let group = free_group(slide);
                if let Some(thing) = self.thing_mut(*id) {
                    thing.attributes.set("group", Some(&group));
                }
            }
        }
        for id in grouped {
            let Some(other) = with.get(&id) else {
                continue;
            };
            if self.home.get(&id) != self.home.get(other) {
                continue;
            }
            let group = self.thing(*other).and_then(group_of);
            if let (Some(group), Some(thing)) = (group, self.thing(id))
                && group_of(thing).is_some_and(|own| own != group)
                && let Some(thing) = self.thing_mut(id)
            {
                thing.attributes.set("group", Some(&group));
            }
        }
    }

    /// What somebody said of a thing can mean nothing where somebody else put it.
    fn settle_unsure(&mut self) {
        for (id, names) in std::mem::take(&mut self.unsure) {
            let Some(slide) = self.slide_of(id) else {
                continue;
            };
            let Some((of, _)) = slide.root.parent_of(id) else {
                continue;
            };
            let of = of.kind.clone();
            let Some(thing) = self.thing(id) else {
                continue;
            };
            let mut fixed = thing.clone();
            fixed.things = Vec::new();
            settle_thing(&mut fixed, &of, &names);
            if fixed.attributes != thing.attributes
                && let Some(thing) = self.thing_mut(id)
            {
                thing.attributes = fixed.attributes;
            }
        }
    }

    /// Lines still hold on to the same things, whatever their names are now, and let go of what
    /// is gone.
    fn settle_ends(&mut self) {
        for ((line, is_to), on) in std::mem::take(&mut self.holds) {
            let name = ENDS[usize::from(is_to)];
            let Some(End::On(called, dot)) = self.thing(line).and_then(|line| end_of(line, name))
            else {
                continue;
            };
            let slide = self.slide_of(line).expect("the line is in it");
            let end = match slide.root.find(on) {
                Some(thing) => match thing.name() {
                    Some(name) if name == called => continue,
                    Some(name) => End::On(name.into(), dot),
                    None => {
                        let name = match slide.named(&called) {
                            Some(_) => slide.free_name(),
                            None => called,
                        };
                        let Some(thing) = self.thing_mut(on) else {
                            continue;
                        };
                        thing.attributes.set("name", Some(&name));
                        if thing.name().is_none() {
                            continue;
                        }
                        End::On(name, dot)
                    }
                },
                None => {
                    let other = self
                        .thing(line)
                        .and_then(|line| end_of(line, ENDS[usize::from(!is_to)]));
                    let place = self.went.get(&on).and_then(|thing| place_of(thing, dot));
                    let (x, y) = place.unwrap_or(match other {
                        Some(End::At(x, y)) => (x + 2., y),
                        _ => (8., 4.),
                    });
                    End::At(x, y)
                }
            };
            if let Some(line) = self.thing_mut(line) {
                line.attributes.set(name, Some(&end.write()));
            }
        }
    }

    /// Each slide that changed is what its text says, with the same identities, and so is what
    /// somebody wrote outside of the slides.
    fn read_again(&mut self) {
        for id in std::mem::take(&mut self.touched) {
            let Some(slide) = self.slide(id) else {
                continue;
            };
            let mut number = 0;
            let mut taken = HashSet::new();
            let read = slide.read_again(&mut || loop {
                number += 1;
                let new = made(id, number);
                if !self.home.contains_key(&new) && taken.insert(new) {
                    return new;
                }
            });
            if let Some(slide) = read {
                self.exchange(id, slide);
            }
        }
        let mut at = 0;
        while at < self.solids.len() {
            let solid = &self.solids[at];
            let starts = |text: &str| text.starts_with(":::") || text.contains("\n:::");
            let (id, text, is_part) = match &solid.part {
                Part::Broken(id, text, _) => (*id, text.clone() + &solid.after, true),
                part if starts(&solid.after) => (part.id(), solid.after.clone(), false),
                _ => {
                    at += 1;
                    continue;
                }
            };
            let (before, new) = self.read_parts(id, &text, is_part);
            let count = new.len();
            if is_part {
                self.solids.splice(at..=at, new);
                at += count.max(1);
            } else {
                self.solids[at].after = before;
                self.solids.splice(at + 1..at + 1, new);
                at += count + 1;
            }
        }
        if self.start.contains(":::") {
            let text = std::mem::take(&mut self.start);
            let (before, new) = self.read_parts(0, &text, false);
            self.start = before;
            self.solids.splice(0..0, new);
        }
    }

    /// The parts that a text has, of which the first one can be known already.
    fn read_parts(&mut self, id: Id, text: &str, is_known: bool) -> (String, Vec<Solid>) {
        let mut before = String::new();
        let mut solids: Vec<Solid> = Vec::new();
        for mut part in Deck::parse(text).parts {
            if let Part::Text(_, text) = part {
                match solids.last_mut() {
                    Some(solid) => solid.after = text,
                    None => before = text,
                }
                continue;
            }
            let mut ids = self.fresh(id, &[], part.ids().len());
            if is_known && solids.is_empty() {
                ids[0] = id;
            }
            match &mut part {
                Part::Slide(slide) => {
                    let slide = Arc::make_mut(slide);
                    slide.ids = self.ids.clone();
                    slide.root.set_ids(&ids);
                }
                Part::Look(id, ..) | Part::Broken(id, ..) | Part::Text(id, _) => *id = ids[0],
            }
            self.settle_in(&part);
            solids.push(Solid {
                part,
                after: String::new(),
            });
        }
        (before, solids)
    }

    /// Puts a slide in the place of what it was.
    fn exchange(&mut self, id: Id, slide: Slide) {
        let Some(at) = self.at(id) else {
            return;
        };
        for id in self.solids[at].part.ids() {
            self.home.remove(&id);
        }
        let part = Part::Slide(Arc::new(slide));
        self.settle_in(&part);
        self.solids[at].part = part;
    }

    fn spell(&mut self, spelled: &Spelled) {
        let Some(at) = self.at(spelled.id) else {
            return;
        };
        let part = &self.solids[at].part;
        let Some(text) = spelled.text(&part.text(), &part.ids()) else {
            return;
        };
        let mut parts = Deck::parse(&text).parts;
        let Some(new) = parts.pop().filter(|_| parts.is_empty()) else {
            return;
        };
        match (part, new) {
            (Part::Look(..), Part::Look(_, look, text)) => {
                self.solids[at].part = Part::Look(spelled.id, look, text);
            }
            (Part::Slide(_), Part::Slide(new)) => {
                let mut new = Arc::unwrap_or_clone(new);
                let mut own = HashSet::new();
                let is_free = |id: &Id| {
                    let home = self.home.get(id);
                    *id != 0 && own.insert(*id) && home.is_none_or(|home| *home == spelled.id)
                };
                let is_right = spelled.ids.first() == Some(&spelled.id)
                    && spelled.ids.iter().all(is_free)
                    && new.root.set_ids(&spelled.ids);
                if is_right {
                    new.ids = self.ids.clone();
                    self.exchange(spelled.id, new);
                }
            }
            _ => {}
        }
    }

    /// The number of each line in the whole text.
    fn count_lines(&mut self) {
        let lines = |text: &str| text.matches('\n').count();
        let mut line = 1 + lines(&self.start);
        for solid in &mut self.solids {
            match &mut solid.part {
                Part::Slide(slide) => {
                    let by = line as isize - slide.root.line().unwrap_or(1) as isize;
                    if by != 0 {
                        Arc::make_mut(slide).root.move_lines(by);
                    }
                    line += slide.count_lines();
                }
                Part::Broken(_, text, problem) => {
                    problem.line = line;
                    line += lines(text);
                }
                Part::Look(_, _, text) | Part::Text(_, text) => line += lines(text),
            }
            line += lines(&solid.after);
        }
    }
}

impl Slide {
    /// How many lines end in it. This is for one as it was read.
    fn count_lines(&self) -> usize {
        fn count(thing: &Thing) -> usize {
            let own = thing.was.as_ref();
            let own = own.map_or(0, |was| was.before.matches('\n').count() + was.raw.len());
            own + thing.things.iter().map(count).sum::<usize>()
        }
        1 + count(&self.root) + self.tail.matches('\n').count()
    }
}

fn change_text(text: &str, words: &Words) -> String {
    let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    words.change(&lines).join("\n")
}

/// The thing that a text says, if it says one.
fn read_one(text: &str) -> Option<Thing> {
    let part = Deck::parse(&format!("::: slide\n{text}\n:::\n"))
        .parts
        .into_iter()
        .next()?;
    let Part::Slide(slide) = part else {
        return None;
    };
    let mut slide = Arc::unwrap_or_clone(slide);
    if slide.root.things.len() != 1 {
        return None;
    }
    let mut thing = slide.root.things.remove(0);
    forget(&mut thing);
    Some(thing)
}

/// How it was written is of another place.
pub(crate) fn forget(thing: &mut Thing) {
    thing.was = None;
    thing.things.iter_mut().for_each(forget);
}

fn head_of(text: &str) -> Option<Kind> {
    head(text).map(|(kind, _)| kind)
}

fn free_group(slide: &Slide) -> String {
    let all = slide.root.all().into_iter();
    let taken: HashSet<_> = all
        .filter_map(|thing| thing.attributes.get("group"))
        .collect();
    let mut free = (1..).map(|number: u32| number.to_string());
    free.find(|name| !taken.contains(&**name))
        .expect("numbers do not end")
}

/// Takes away what a thing cannot say in what holds it now, and gives it a place if it needs one.
/// Only what has to do with these names, or everything if there are none: what was wrong before
/// is not for others to correct.
fn settle_thing(thing: &mut Thing, of: &Kind, names: &[String]) {
    let is_about =
        |some: &[&str]| names.is_empty() || names.iter().any(|name| some.contains(&name.as_str()));
    let is_line = thing.kind == Kind::Line;
    let words = &mut thing.attributes;
    if *of != Kind::Row && is_about(&["width"]) {
        words.remove("width");
    }
    if !matches!(of, Kind::Column | Kind::Slide) && is_about(&["height"]) {
        words.remove("height");
    }
    if is_about(&["shape", "corner"]) && words.get("shape") != Some("rounded") {
        words.remove("corner");
    }
    if is_about(&OF_PLACE) {
        if !words.has("at") {
            thing.leave_place();
        } else if is_line && words.has("to") {
            words.remove("box");
        } else if is_line {
            words.remove("arrow");
        }
    }
    let words = &mut thing.attributes;
    let points = thing.kind.is_mark() && words.has("on");
    let lies = of.is_ground() && !points && !matches!(thing.kind, Kind::Series(_));
    if lies && is_about(&["at", "on"]) && !words.has("at") {
        words.set("at", Some("1,1"));
    }
}

/// Where one held on to a thing that had a place of its own.
fn place_of(thing: &Thing, dot: Dot) -> Option<(f64, f64)> {
    let ((x, y), (width, height)) = (thing.attributes.at()?, thing.attributes.box_size()?);
    let outline = thing.outline(width as f32, height as f32);
    let (right, down) = dot.on(outline.as_ref(), width as f32, height as f32);
    Some((x + f64::from(right), y + f64::from(down)))
}
