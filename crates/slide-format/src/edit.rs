//! What people do to a slide with the mouse. Each takes the slide from one state
//! that can be written to another, and says whether it did something.

use crate::{End, Id, Kind, Slide, Thing, identity::Ids};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

/// Where somebody put a thing, in squares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What a thing has only where somebody put it.
pub(crate) const OF_PLACE: [&str; 7] = ["at", "box", "to", "arrow", "layer", "turn", "group"];

impl Thing {
    pub(crate) fn leave_place(&mut self) {
        for name in OF_PLACE {
            self.attributes.remove(name);
        }
    }
}

impl Slide {
    pub fn thing(&self, id: Id) -> Option<&Thing> {
        self.root.find(id)
    }

    /// Puts a new thing beside another one, and gives its identity.
    pub fn insert(&mut self, thing: Thing, to: Id, side: Side) -> Option<Id> {
        let thing = self.adopt(thing);
        let id = thing.id;
        self.join_thing(thing, to, side, true).then_some(id)
    }

    /// Puts a new thing after all others that stand directly in the slide.
    pub fn add(&mut self, thing: Thing) -> Id {
        let thing = self.adopt(thing);
        let id = thing.id;
        // What one says to a slide stays at its end.
        let things = &mut self.root.things;
        let end = things.iter().rposition(|thing| thing.kind != Kind::Speaker);
        things.insert(end.map_or(0, |last| last + 1), thing);
        id
    }

    /// Writes what the one who presents says to the slide. Nothing leaves nothing.
    pub fn write_notes(&mut self, text: &str) -> bool {
        let lines = match text.trim().is_empty() {
            true => Vec::new(),
            false => text.split('\n').map(str::to_owned).collect(),
        };
        if self.notes() == lines.join("\n") {
            return false;
        }
        let all = self.root.all().into_iter();
        let all = all.filter(|thing| thing.kind == Kind::Speaker);
        let all: Vec<_> = all.map(|thing| thing.id).collect();
        let kept = all.first().filter(|_| !lines.is_empty());
        for id in all.iter().filter(|id| Some(*id) != kept) {
            self.remove(*id);
        }
        match kept {
            Some(id) => {
                self.write(*id, lines);
            }
            None if lines.is_empty() => {}
            None => {
                let mut thing = Thing::new(Kind::Speaker);
                thing.lines = lines;
                let thing = self.adopt(thing);
                self.root.things.push(thing);
            }
        }
        true
    }

    /// Hides the slide from others, or shows it again.
    pub fn hide(&mut self, is_hidden: bool) -> bool {
        if self.is_hidden() == is_hidden {
            return false;
        }
        let root = self.root.id;
        match is_hidden {
            true => self.mark(root, "hidden"),
            false => self.set(root, "hidden", None),
        }
    }

    /// Moves a thing beside another: in the group where that one is, or in a new
    /// group of the two.
    pub fn join(&mut self, id: Id, to: Id, side: Side) -> bool {
        let Some(thing) = self.thing(id) else {
            return false;
        };
        if id == to || thing.find(to).is_some() || thing.kind.is_mark() || !self.can_join(to) {
            return false;
        }
        // Another place in the same group keeps its part of it.
        let is_same_group = self.group_for(to, side).is_some()
            && self.root.parent_of(id).map(|(of, _)| of.id)
                == self.root.parent_of(to).map(|(of, _)| of.id);
        let mut thing = self.take(id);
        if !is_same_group {
            thing.attributes.remove("width");
            thing.attributes.remove("height");
        }
        // The others there keep their parts too: nobody comes to share the room.
        let done = self.join_thing(thing, to, side, !is_same_group);
        self.tidy();
        done
    }

    /// Gives a thing a place of its own. It stays where it is in the text.
    pub fn place(&mut self, id: Id, place: Place) -> bool {
        let Some(thing) = self.movable(id) else {
            return false;
        };
        if let Some(ends) = thing.line_ends() {
            // It still goes from the same corner to the other one. One that holds on to
            // something goes where that goes.
            let [End::At(x, y), End::At(to_x, to_y)] = ends else {
                return false;
            };
            let end =
                |is_far: bool, near: f64, length: f64| near + if is_far { length } else { 0. };
            let (right, down) = (to_x >= x, to_y >= y);
            let at = |right: bool, down: bool| {
                End::At(
                    end(right, place.x, place.width),
                    end(down, place.y, place.height),
                )
            };
            thing.set_ends([&at(!right, !down), &at(right, down)]);
            return true;
        }
        let (width, height) = (place.width.max(0.01), place.height.max(0.01));
        let size = format!("{}x{}", spell(width), spell(height));
        let at = point((place.x, place.y));
        thing.attributes.set("at", Some(&at));
        thing.attributes.set("box", Some(&size));
        true
    }

    /// Puts what has a place of its own on top of everything that it can cover.
    pub fn bring_to_front(&mut self, id: Id) -> bool {
        self.set_layer(id, |others, is_last| {
            let top = others.max().unwrap_or(0).max(0);
            if is_last { top } else { top + 1 }
        })
    }

    /// Puts what has a place of its own behind everything, also behind the layout.
    pub fn send_to_back(&mut self, id: Id) -> bool {
        self.set_layer(id, |others, _| others.min().unwrap_or(0).min(0) - 1)
    }

    fn set_layer(
        &mut self,
        id: Id,
        layer: impl FnOnce(&mut dyn Iterator<Item = i32>, bool) -> i32,
    ) -> bool {
        let others = self.beside_it(id);
        if others.is_empty() {
            return false;
        }
        let is_last = others.last().is_some_and(|(last, _)| *last == id);
        let mut layers = others.iter().filter(|(other, _)| *other != id);
        let layer = layer(&mut layers.by_ref().map(|(_, layer)| *layer), is_last);
        self.write_layer(id, layer)
    }

    fn write_layer(&mut self, id: Id, layer: i32) -> bool {
        let layer = (layer != 0).then(|| layer.to_string());
        self.set(id, "layer", layer.as_deref())
    }

    /// The thing and all that can be on top of it or behind it, with their layers, in the order
    /// of the text. Nothing if it has no place of its own.
    fn beside_it(&self, id: Id) -> Vec<(Id, i32)> {
        if !self.thing(id).is_some_and(Thing::is_placed) {
            return Vec::new();
        }
        let holder = self.root.parent_of(id).map(|(of, _)| of);
        let holder = holder.filter(|of| of.kind.is_ground());
        let things: Vec<_> = match holder {
            Some(ground) => ground.things.iter().collect(),
            None => {
                let all = self.root.all().into_iter();
                let is_free = |thing: &&Thing| {
                    let of = self.root.parent_of(thing.id);
                    thing.is_placed() && of.is_some_and(|(of, _)| of.kind.is_group())
                };
                all.filter(is_free).collect()
            }
        };
        let things = things.iter();
        things
            .map(|thing| (thing.id, thing.attributes.layer()))
            .collect()
    }

    /// Puts what has a place of its own on top of the next thing, or behind the one before. The
    /// layout as a whole counts as one of them.
    pub fn step_layer(&mut self, id: Id, to_front: bool) -> bool {
        let texts = self.beside_it(id);
        let place = |id: Id| texts.iter().position(|(other, _)| *other == id);
        let mut order: Vec<_> = texts
            .iter()
            .map(|(id, layer)| Some((*id, *layer)))
            .collect();
        order.sort_by_key(|thing| thing.map(|(_, layer)| layer));
        // Only what stands freely on the slide can be behind the layout.
        let holder = self.root.parent_of(id).map(|(of, _)| of);
        let has_layout = holder.is_some_and(|of| !of.kind.is_ground());
        if has_layout {
            let behind = order.iter().flatten().filter(|(_, layer)| *layer < 0);
            let behind = behind.count();
            order.insert(behind, None);
        }
        let is_it = |thing: &Option<(Id, i32)>| thing.is_some_and(|(other, _)| other == id);
        let Some(at) = order.iter().position(is_it) else {
            return false;
        };
        let other = if to_front {
            Some(at + 1).filter(|other| *other < order.len())
        } else {
            at.checked_sub(1)
        };
        let Some(other) = other else {
            return false;
        };
        order.swap(at, other);
        // Each layer changes only as far as it has to. In the same one the text decides.
        let (behind, front) = match order.iter().position(Option::is_none) {
            Some(layout) => (&order[..layout], &order[layout + 1..]),
            None => (&[][..], &order[..]),
        };
        let mut layers = Vec::new();
        let mut before: Option<(Id, i32)> = None;
        for (id, layer) in front.iter().flatten().copied() {
            let least = match before {
                Some((other, layer)) => layer + i32::from(place(id) < place(other)),
                None if has_layout => 0,
                None => layer,
            };
            before = Some((id, layer.max(least)));
            layers.extend(before);
        }
        let mut after: Option<(Id, i32)> = None;
        for (id, layer) in behind.iter().flatten().rev().copied() {
            let most = match after {
                Some((other, layer)) => layer - i32::from(place(id) > place(other)),
                None => -1,
            };
            after = Some((id, layer.min(most)));
            layers.extend(after);
        }
        for (id, layer) in layers {
            if !texts.contains(&(id, layer)) {
                self.write_layer(id, layer);
            }
        }
        true
    }

    /// All that is moved together with a thing, and at least the thing.
    pub fn grouped(&self, id: Id) -> Vec<Id> {
        let group = self.thing(id).and_then(Thing::group);
        let all = self.root.all().into_iter();
        let mut ids: Vec<_> = all
            .filter(|thing| group.is_some() && thing.group() == group)
            .map(|thing| thing.id)
            .collect();
        if ids.is_empty() {
            ids.push(id);
        }
        ids
    }

    /// Has these things move together, or each by itself again.
    pub fn group(&mut self, ids: &[Id], together: bool) -> bool {
        let taken: Vec<_> = self
            .root
            .all()
            .into_iter()
            .filter_map(Thing::group)
            .collect();
        let free = (1..).map(|number: u32| number.to_string());
        let mut free = free.filter(|name| !taken.contains(&name.as_str()));
        let name = free.next().filter(|_| together);
        let placed = ids
            .iter()
            .filter(|id| self.thing(**id).is_some_and(Thing::is_placed));
        let placed: Vec<_> = placed.copied().collect();
        if together && placed.len() < 2 {
            return false;
        }
        for id in &placed {
            self.set(*id, "group", name.as_deref());
        }
        !placed.is_empty()
    }

    /// Has copies be groups of their own, and not a part of the groups that they come from. Their
    /// lines hold on to the copies.
    pub fn regroup(&mut self, ids: &[Id]) {
        self.rename(ids);
        let mut groups: Vec<(String, Vec<Id>)> = Vec::new();
        for id in ids {
            let Some(name) = self.thing(*id).and_then(Thing::group) else {
                continue;
            };
            match groups.iter_mut().find(|(other, _)| other == name) {
                Some((_, ids)) => ids.push(*id),
                None => groups.push((name.to_owned(), vec![*id])),
            }
        }
        for (_, ids) in groups {
            for id in &ids {
                self.set(*id, "group", None);
            }
            self.group(&ids, true);
        }
    }

    /// Lays a thing on a window, a table or a picture, so that it moves along. Its
    /// place is measured from the corner of that one.
    pub fn lay(&mut self, id: Id, on: Id, place: Place) -> bool {
        let is_ground = |thing: &Thing| thing.kind.is_ground();
        let is_inside = self.thing(id).is_none_or(|thing| thing.find(on).is_some());
        if is_inside || !self.thing(on).is_some_and(is_ground) {
            return false;
        }
        self.put_on(id, on);
        let done = self.place(id, place);
        self.tidy();
        done
    }

    /// Has a mark point at something on what it lies on. A circle and a frame go around that,
    /// and so they have no place of their own.
    pub fn point_at(&mut self, id: Id, on: Id, words: &str) -> bool {
        let is_mark = self.thing(id).is_some_and(|thing| thing.kind.is_mark());
        if !is_mark || !self.thing(on).is_some_and(|thing| thing.kind.is_ground()) {
            return false;
        }
        self.put_on(id, on);
        let mark = self.root.find_mut(id).expect("it is there");
        mark.attributes.set("on", Some(words));
        if mark.kind != Kind::Note {
            mark.attributes.remove("at");
            mark.attributes.remove("box");
        }
        self.tidy();
        true
    }

    fn put_on(&mut self, id: Id, on: Id) {
        if self.root.parent_of(id).is_none_or(|(of, _)| of.id != on) {
            let mut thing = self.take(id);
            thing.attributes.remove("width");
            thing.attributes.remove("height");
            let on = self.root.find_mut(on).expect("it is not in what was taken");
            on.things.push(thing);
        }
    }

    /// Puts a copy of a thing where that is now, behind it, so that the thing can go elsewhere.
    pub fn leave_copy(&mut self, id: Id) -> bool {
        let Some((of, at)) = self.root.parent_of(id).map(|(of, at)| (of.id, at)) else {
            return false;
        };
        let copy = self.thing(id).expect("it is in that").clone();
        let copy = self.adopt(copy);
        let of = self.root.find_mut(of).expect("it is there");
        of.things.insert(at, copy);
        true
    }

    /// Takes away the place that somebody gave it.
    pub fn back_to_layout(&mut self, id: Id) -> bool {
        // What lies on another thing has no layout to go back to.
        let lies = self
            .root
            .parent_of(id)
            .is_none_or(|(of, _)| of.kind.is_ground());
        let Some(thing) = self.movable(id) else {
            return false;
        };
        if (lies && !thing.attributes.has("on")) || !thing.attributes.has("at") {
            return false;
        }
        thing.leave_place();
        true
    }

    pub fn remove(&mut self, id: Id) -> bool {
        if self.root.parent_of(id).is_none() {
            return false;
        }
        self.take(id);
        self.tidy();
        true
    }

    /// Changes one attribute, or takes it away.
    pub fn set(&mut self, id: Id, name: &str, value: Option<&str>) -> bool {
        let Some(thing) = self.root.find_mut(id) else {
            return false;
        };
        match value {
            Some(value) => thing.attributes.set(name, Some(value)),
            None => {
                thing.attributes.remove(name);
                if name == "fill" {
                    // Nothing goes into its other colour any more.
                    thing.attributes.remove("fade");
                }
            }
        }
        true
    }

    /// Gives a thing a word that stands alone, such as `arrow`.
    pub fn mark(&mut self, id: Id, name: &str) -> bool {
        let thing = self.root.find_mut(id);
        thing.is_some_and(|thing| {
            thing.attributes.set(name, None);
            true
        })
    }

    /// Gives a thing another text, or a table other rows.
    pub fn flip(&mut self, id: Id, flips: (bool, bool)) -> bool {
        let Some(thing) = self.root.find_mut(id) else {
            return false;
        };
        thing.attributes.set_flips(flips);
        true
    }

    pub fn write(&mut self, id: Id, lines: Vec<String>) -> bool {
        let Some(thing) = self.root.find_mut(id) else {
            return false;
        };
        let is_other = thing.lines != lines;
        thing.lines = lines;
        is_other
    }

    /// Shows another picture in the place of one, with its look.
    pub fn show_picture(&mut self, id: Id, picture: &str) -> bool {
        let thing = self.root.find_mut(id);
        let Some(thing) = thing.filter(|thing| matches!(thing.kind, Kind::Picture(_))) else {
            return false;
        };
        thing.kind = Kind::Picture(picture.to_owned());
        true
    }

    /// Gives a new thing, and what is in it, their identities.
    pub(crate) fn adopt(&mut self, mut thing: Thing) -> Thing {
        fn number(thing: &mut Thing, ids: &Ids) {
            thing.id = ids.next();
            thing.was = None;
            for thing in &mut thing.things {
                number(thing, ids);
            }
        }
        number(&mut thing, &self.ids);
        thing
    }

    fn movable(&mut self, id: Id) -> Option<&mut Thing> {
        let thing = self.root.find_mut(id)?;
        (thing.kind != Kind::Slide).then_some(thing)
    }

    fn can_join(&self, to: Id) -> bool {
        self.root
            .parent_of(to)
            .is_some_and(|(of, _)| of.kind.is_group())
    }

    /// The group of `to`, if things go to that side in it.
    fn group_for(&self, to: Id, side: Side) -> Option<Id> {
        let (group, _) = self.root.parent_of(to)?;
        let is_row = group.kind == Kind::Row;
        let is_beside = matches!(side, Side::Left | Side::Right);
        (is_row == is_beside).then_some(group.id)
    }

    pub(crate) fn join_thing(
        &mut self,
        mut thing: Thing,
        to: Id,
        side: Side,
        is_new: bool,
    ) -> bool {
        if !self.can_join(to) {
            return false;
        }
        thing.leave_place();
        let after = usize::from(matches!(side, Side::Right | Side::Below));
        if self.group_for(to, side).is_none() {
            let is_beside = matches!(side, Side::Left | Side::Right);
            let kind = if is_beside { Kind::Row } else { Kind::Column };
            let mut group = self.adopt(Thing::new(kind));
            let (of, at) = self.root.parent_of(to).expect("it is in a group");
            let of = of.id;
            let of = self.root.find_mut(of).expect("it is there");
            let mut other = of.things.remove(at);
            // The two have the part that the one had, and its place.
            for name in ["width", "height", "at", "box", "layer"] {
                if let Some(value) = other.attributes.get(name).map(str::to_owned) {
                    group.attributes.set(name, Some(&value));
                    other.attributes.remove(name);
                }
            }
            group.things.push(other);
            of.things.insert(at, group);
        }
        let (of, at) = self.root.parent_of(to).expect("it is in a group");
        let of = of.id;
        let of = self.root.find_mut(of).expect("it is there");
        let name = if of.kind == Kind::Row {
            "width"
        } else {
            "height"
        };
        if is_new && !thing.attributes.has(name) {
            make_room(&mut of.things, name);
        }
        of.things.insert(at + after, thing);
        true
    }

    pub(crate) fn take(&mut self, id: Id) -> Thing {
        let (of, at) = self.root.parent_of(id).expect("it is in the slide");
        let of = of.id;
        let of = self.root.find_mut(of).expect("it is there");
        let mut thing = of.things.remove(at);
        if let Some(was) = &mut thing.was {
            // Blank lines are of the place, and not of the thing.
            let before = std::mem::take(&mut was.before);
            if at == 0
                && let Some(next) = of.things.first_mut().and_then(|next| next.was.as_mut())
            {
                next.before = before;
            }
        }
        thing
    }

    /// A group of one is no group, an empty one is nothing, and a row in a row is
    /// the same row.
    fn tidy(&mut self) {
        while tidy_in(&mut self.root) {}
        fix_shares(&mut self.root);
    }
}

fn tidy_in(of: &mut Thing) -> bool {
    for at in 0..of.things.len() {
        let is_column_of_slide = of.kind == Kind::Slide && of.things[at].kind == Kind::Column;
        let thing = &mut of.things[at];
        if matches!(thing.kind, Kind::Row | Kind::Column) {
            let is_same = thing.kind == of.kind || is_column_of_slide;
            match thing.things.len() {
                0 => {
                    of.things.remove(at);
                    return true;
                }
                1 if can_dissolve(thing) => {
                    let mut only = thing.things.remove(0);
                    for name in ["width", "height"] {
                        only.attributes.remove(name);
                        if let Some(value) = thing.attributes.get(name) {
                            only.attributes.set(name, Some(value));
                        }
                    }
                    if !only.is_placed() {
                        for name in ["at", "box", "layer"] {
                            if let Some(value) = thing.attributes.get(name) {
                                only.attributes.set(name, Some(value));
                            }
                        }
                    }
                    of.things[at] = only;
                    return true;
                }
                _ if is_same && thing.attributes.is_empty() => {
                    let inner = std::mem::take(&mut thing.things);
                    of.things.splice(at..=at, inner);
                    return true;
                }
                _ => {}
            }
        }
        if tidy_in(&mut of.things[at]) {
            return true;
        }
    }
    false
}

/// A group with a title or a colour is there for more than its place.
pub(crate) fn can_dissolve(group: &Thing) -> bool {
    let mut words = group.attributes.iter();
    words.all(|(name, _)| ["width", "height", "at", "box", "layer"].contains(&name))
}

/// A part of a row says nothing outside it, and one of a column nothing in a row.
fn fix_shares(of: &mut Thing) {
    let is_row = of.kind == Kind::Row;
    let is_group = of.kind.is_group();
    for thing in &mut of.things {
        if !is_row {
            thing.attributes.remove("width");
        }
        if is_row || !is_group {
            thing.attributes.remove("height");
        }
        fix_shares(thing);
    }
}

/// One more comes: those with a part of the whole give it some of theirs.
fn make_room(things: &mut [Thing], name: &str) {
    let count = things.len() as f64;
    for thing in things {
        if let Some(share) = thing.attributes.share(name) {
            let share = (share * count / (count + 1.)).round().max(1.);
            thing.attributes.set(name, Some(&format!("{share}%")));
        }
    }
}

/// Two decimals at most, and none that say nothing.
fn spell(number: f64) -> String {
    let rounded = (number * 100.).round() / 100.;
    // There is no place `-0`.
    (rounded + 0.).to_string()
}

pub(crate) fn point((x, y): (f64, f64)) -> String {
    format!("{},{}", spell(x), spell(y))
}
