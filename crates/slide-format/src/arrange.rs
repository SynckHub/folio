//! Gives a slide the outline of another one.

use crate::{Id, Kind, Side, Slide, Thing};

/// What a slide says, by where it goes in any outline.
#[derive(Default)]
struct Said {
    title: Option<Thing>,
    subtitle: Option<Thing>,
    /// What stood in the layout.
    rest: Vec<Thing>,
    /// What has a place of its own, and keeps it.
    placed: Vec<Thing>,
    source: Vec<Thing>,
    speaker: Vec<Thing>,
}

impl Said {
    fn sort(&mut self, things: Vec<Thing>) {
        for mut thing in things {
            let is_loose = !thing.is_placed();
            match thing.kind {
                Kind::Title if self.title.is_none() => self.title = Some(thing),
                Kind::Subtitle if self.subtitle.is_none() => self.subtitle = Some(thing),
                Kind::Source => self.source.push(thing),
                Kind::Speaker => self.speaker.push(thing),
                _ if !is_loose => self.placed.push(thing),
                Kind::Row | Kind::Column if crate::edit::can_dissolve(&thing) => {
                    self.sort(std::mem::take(&mut thing.things));
                }
                _ if thing.kind.is_text() && !thing.has_words() => {}
                _ => self.rest.push(thing),
            }
        }
    }
}

impl Slide {
    /// Gives the slide the outline of another one, whose texts are empty. What it says goes
    /// into those in its order, what has a place of its own stays there, and what finds no
    /// text to fill stands below the last one. Nothing that somebody wrote is lost.
    pub fn arrange_as(&mut self, like: &Slide) -> bool {
        let was = self.text();
        for kind in ["cover", "section"] {
            self.root.attributes.remove(kind);
            if like.root.attributes.has(kind) {
                self.root.attributes.set(kind, None);
            }
        }
        let mut said = Said::default();
        said.sort(std::mem::take(&mut self.root.things));
        let mut things = Vec::new();
        for (kind, own) in [(Kind::Title, said.title), (Kind::Subtitle, said.subtitle)] {
            let new = like.root.things.iter().find(|thing| thing.kind == kind);
            let own = own.filter(|own| new.is_some() || own.has_words());
            let thing = own.or_else(|| new.map(|new| self.adopt(new.clone())));
            things.extend(thing);
        }
        let rooms = like.root.things.iter();
        let rooms = rooms.filter(|thing| !matches!(thing.kind, Kind::Title | Kind::Subtitle));
        let mut rooms: Vec<_> = rooms.map(|thing| self.adopt(thing.clone())).collect();
        let is_plain = |thing: &&Thing| thing.kind == Kind::Text && !thing.has_fill();
        let has_plain = rooms
            .iter()
            .flat_map(Thing::all)
            .any(|thing| is_plain(&thing));
        fill(&mut rooms, &mut said.rest, has_plain);
        let mut all = rooms.iter().flat_map(Thing::all);
        let last = all.rfind(|thing| !thing.kind.is_group());
        let last = last.map(|thing| thing.id);
        things.extend(rooms);
        self.root.things = things;
        self.add_below(said.rest, last);
        self.root.things.extend(said.placed);
        self.root.things.extend(said.source);
        self.root.things.extend(said.speaker);
        self.text() != was
    }

    fn add_below(&mut self, things: Vec<Thing>, mut last: Option<Id>) {
        for mut thing in things {
            leave_part(&mut thing);
            let id = thing.id;
            match last {
                Some(last) => {
                    self.join_thing(thing, last, Side::Below, false);
                }
                None => self.root.things.push(thing),
            }
            last = Some(id);
        }
    }
}

/// Puts what was said into the empty texts. A big number and a text with a colour behind it
/// go where there is one, if there are others for the rest.
fn fill(rooms: &mut [Thing], said: &mut Vec<Thing>, has_plain: bool) {
    for room in rooms {
        if room.kind.is_group() {
            fill(&mut room.things, said, has_plain);
            continue;
        }
        let fits = |thing: &Thing| match room.kind {
            Kind::Number => thing.kind == Kind::Number,
            _ if room.has_fill() && has_plain => thing.kind == Kind::Text && thing.has_fill(),
            _ => thing.kind != Kind::Line,
        };
        let Some(at) = said.iter().position(fits) else {
            continue;
        };
        let mut thing = said.remove(at);
        leave_part(&mut thing);
        for name in ["width", "height"] {
            if let Some(value) = room.attributes.get(name) {
                thing.attributes.set(name, Some(value));
            }
        }
        *room = thing;
    }
}

/// A part of another row or column says nothing here.
fn leave_part(thing: &mut Thing) {
    thing.attributes.remove("width");
    thing.attributes.remove("height");
}
