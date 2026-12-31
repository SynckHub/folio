//! What a hand does to a slide: what is under it, where a drop would go, and what a side or
//! a corner that is pulled changes. All lengths are points of the slide.

use folio_format::Resources;
use folio_print::{LineUp, PlacedThing, Rect, SlideLayout};
use slide_format::{Deck, Dot, End, Id, Kind, Place, Side, Slide, Thing};

/// How near a line the side of a thing goes to it.
const SNAP: f32 = 5.;
/// How many degrees from level or upright a thing that is turned gets so.
const UPRIGHT: f32 = 2.;
/// How far from a side of another thing a drop still joins it.
const NEAR: f32 = 22.5;
/// How far inside a thing its side goes.
const EDGE: f32 = 45.;
/// The outer rim of a group is the group, and further in is what it holds.
const RIM: f32 = 18.;
/// How far from a dot the end of a line holds on to it.
const HOLDS: f32 = 13.;
/// How far from a thing its dots are seen.
const SHOWS: f32 = 26.;
const LEAST_WIDTH: f32 = 60.;
const LEAST_HEIGHT: f32 = 30.;

pub(super) type Point = (f32, f32);

/// A slide as it is laid out.
#[derive(Clone, Copy)]
pub(super) struct Scene<'a> {
    pub slide: &'a Slide,
    pub layout: &'a SlideLayout,
    pub size: (f32, f32),
    /// The lines that somebody put over the slides, where they can be seen: across, and down.
    pub guides: &'a Lines,
}

pub(super) type Lines = (Vec<f32>, Vec<f32>);
pub(super) static NO_GUIDES: Lines = (Vec::new(), Vec::new());

pub(super) fn right(rect: Rect) -> f32 {
    rect.left + rect.width
}

pub(super) fn bottom(rect: Rect) -> f32 {
    rect.top + rect.height
}

pub(super) fn middle(rect: Rect) -> Point {
    (rect.left + rect.width / 2., rect.top + rect.height / 2.)
}

pub(super) fn grown(rect: Rect, by: f32) -> Rect {
    Rect {
        left: rect.left - by,
        top: rect.top - by,
        width: rect.width + 2. * by,
        height: rect.height + 2. * by,
    }
}

pub(super) fn holds(rect: Rect, (x, y): Point) -> bool {
    (rect.left..=right(rect)).contains(&x) && (rect.top..=bottom(rect)).contains(&y)
}

/// A line between things that are in line with one another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Guide {
    pub is_upright: bool,
    pub at: f32,
    pub from: f32,
    pub to: f32,
}

/// Two of them say that two lengths are the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Arrow {
    pub is_upright: bool,
    pub at: f32,
    pub from: f32,
    pub to: f32,
}

/// Where the end of a line is let go of, and what it holds on to there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Tip {
    pub at: Point,
    pub on: Option<(Id, Dot)>,
}

/// What happens when the hand lets go.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Drop {
    Join {
        to: Id,
        side: Side,
        line: Rect,
    },
    /// It was hardly moved.
    Back,
    Place(Rect),
    /// A circle or a frame goes around cells.
    Around {
        on: Id,
        cells: String,
        rect: Rect,
    },
    /// A line goes from one place to another. An end without one stays.
    Ends([Option<Tip>; 2]),
    /// It is turned to the right by this many degrees.
    Turn(f32),
}

/// The keys that are held while the mouse has something.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Keys {
    /// ⌘, or Ctrl: what is moved goes into the layout, and all else stays exactly where it is
    /// let go of.
    pub command: bool,
    /// It moves straight across or down, a line gets straight, and a thing keeps its form.
    pub straight: bool,
    /// A copy stays where it was.
    pub copies: bool,
}

pub(super) struct Moved {
    /// Where the thing is in the hand.
    pub rect: Rect,
    pub drop: Drop,
    pub guides: Vec<Guide>,
    pub arrows: Vec<Arrow>,
    /// What a line can hold on to near the mouse, and whether it does.
    pub dots: Vec<(Point, bool)>,
}

impl Moved {
    pub fn new(rect: Rect, drop: Drop) -> Self {
        Self {
            rect,
            drop,
            guides: Vec::new(),
            arrows: Vec::new(),
            dots: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sides {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// Two neighbours in a row, whose boundary can be moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pair {
    pub row: Id,
    pub first: Id,
    pub second: Id,
}

impl<'a> Scene<'a> {
    pub fn square(self) -> f32 {
        self.size.0 / 16.
    }

    pub fn placed(self, id: Id) -> Option<&'a PlacedThing> {
        self.layout.get(id)
    }

    /// In the order in which they are drawn.
    fn leaves(self) -> Vec<(&'a Thing, &'a PlacedThing)> {
        let painted = self.slide.root.painted().into_iter();
        painted
            .filter(|thing| !thing.kind.is_group())
            .filter_map(|thing| Some((thing, self.placed(thing.id)?)))
            .collect()
    }

    /// The two ends of a line that goes from one place to another.
    pub fn ends(self, id: Id) -> Option<[Point; 2]> {
        self.placed(id)?.ends
    }

    /// The corner that the place of a thing is measured from.
    fn corner(self, id: Id) -> Point {
        let holder = self.slide.root.parent_of(id).map(|(of, _)| of);
        let ground = holder.filter(|of| of.kind.is_ground());
        let ground = ground.and_then(|of| self.placed(of.id));
        ground.map_or((0., 0.), |of| (of.inner.left, of.inner.top))
    }

    /// A point as the text says it, for something that is measured from this corner.
    fn in_squares(self, (x, y): Point, corner: Point) -> (f64, f64) {
        let square = self.square();
        let of = |at: f32, corner: f32| f64::from((at - corner) / square);
        (of(x, corner.0), of(y, corner.1))
    }

    /// Where the ends of a line are, as the text says it.
    pub fn places(self, id: Id) -> Option<[(f64, f64); 2]> {
        let corner = self.corner(id);
        let ends = self.ends(id)?;
        Some(ends.map(|end| self.in_squares(end, corner)))
    }

    /// Copies of things, whose lines hold on only to what is copied too.
    pub fn copies(self, ids: &[Id]) -> Vec<Thing> {
        let things = ids.iter().filter_map(|id| self.slide.thing(*id));
        let names: Vec<_> = things
            .clone()
            .flat_map(|thing| thing.all())
            .filter_map(Thing::name)
            .collect();
        let copy = |thing: &Thing| {
            let mut copy = thing.clone();
            if let Some(places) = self.places(thing.id) {
                copy.let_go(places, |name| names.contains(&name));
            }
            copy
        };
        things.map(copy).collect()
    }

    /// Copies that have the places which the things have now, also those in the layout.
    pub fn placed_copies(self, ids: &[Id]) -> Vec<Thing> {
        let square = self.square();
        let place = |mut copy: Thing| {
            let holder = self.slide.root.parent_of(copy.id);
            let lies = holder.is_some_and(|(of, _)| of.kind.is_ground());
            let is_free = !lies && !copy.is_placed() && has_free_place(&copy.kind);
            if let Some(placed) = self.placed(copy.id).filter(|_| is_free) {
                let rect = placed.rect;
                let at = (rect.left / square, rect.top / square);
                put_at(&mut copy, at, (rect.width / square, rect.height / square));
            }
            copy
        };
        self.copies(ids).into_iter().map(place).collect()
    }

    /// The lines that go by themselves where these things go.
    pub fn followers(self, ids: &[Id]) -> Vec<Id> {
        let is_in = |id: Id| {
            let mut things = ids.iter().filter_map(|id| self.slide.thing(*id));
            things.any(|thing| thing.find(id).is_some())
        };
        let follows = |line: &&Thing| {
            let Some(ends) = line.line_ends() else {
                return false;
            };
            let holds = ends.iter().filter_map(|end| self.slide.named(end.name()?));
            let holds: Vec<_> = holds.map(|on| is_in(on.id)).collect();
            holds.contains(&true) && (holds.len() == 2 || !is_in(line.id))
        };
        let lines = self.slide.root.all().into_iter();
        lines.filter(follows).map(|line| line.id).collect()
    }

    /// The thing at a point, and otherwise the group that has its room there.
    pub fn at(self, point: Point, zoom: f32) -> Option<Id> {
        let slop = 3. / zoom;
        let leaf = self.leaves().into_iter().rev().find(|(thing, placed)| {
            if let Some([from, to]) = self.ends(thing.id) {
                return distance(point, from, to) <= 5. / zoom;
            }
            let rim = match thing.kind {
                // What it goes around can be taken too.
                Kind::Circle | Kind::Frame => 6. / zoom,
                _ => {
                    // As if it was not turned.
                    let point = folio_print::turned(point, middle(placed.rect), -thing.turn());
                    return holds(grown(placed.rect, slop), point);
                }
            };
            holds(grown(placed.rect, rim), point) && !holds(grown(placed.rect, -rim), point)
        });
        if let Some((thing, _)) = leaf {
            return Some(thing.id);
        }
        let groups = self.slide.root.all().into_iter().skip(1).rev();
        let mut groups = groups.filter(|thing| thing.kind.is_group());
        let is_here = |thing: &&Thing| {
            let placed = self.placed(thing.id);
            placed.is_some_and(|placed| holds(placed.rect, point))
        };
        groups.find(is_here).map(|thing| thing.id)
    }

    /// What a frame touches, where `room` says how large each thing is. What lies on another
    /// one goes with that.
    pub fn touched(self, frame: Rect, room: impl Fn(Id) -> Option<Rect>) -> Vec<Id> {
        let touches = |rect: Rect| {
            rect.left <= right(frame)
                && right(rect) >= frame.left
                && rect.top <= bottom(frame)
                && bottom(rect) >= frame.top
        };
        let leaves = self.leaves().into_iter().map(|(thing, _)| thing);
        let all: Vec<_> = leaves
            .filter(|thing| room(thing.id).is_some_and(touches))
            .collect();
        let is_on = |id: Id| {
            let mut others = all.iter().filter(|other| other.id != id);
            others.any(|other| other.find(id).is_some())
        };
        let free = all.iter().map(|thing| thing.id);
        free.filter(|id| !is_on(*id)).collect()
    }

    /// Whether the thing, or a group that it is in, was put somewhere.
    pub fn is_placed(self, id: Id) -> bool {
        let mut at = Some(id);
        while let Some(id) = at {
            if self.slide.thing(id).is_some_and(Thing::is_placed) {
                return true;
            }
            at = self.slide.root.parent_of(id).map(|(of, _)| of.id);
        }
        false
    }

    fn gap(self, group: &Thing) -> f32 {
        let gap = match group.kind {
            Kind::Slide => 16.,
            Kind::Row => 24.,
            _ => 12.,
        };
        gap * self.size.0 / 960.
    }

    /// Where a drop would join another thing.
    fn join(self, point: Point, ids: &[Id]) -> Option<Drop> {
        let moved: Vec<_> = ids.iter().filter_map(|id| self.slide.thing(*id)).collect();
        // A mark lies on something, and a source is at the foot of the slide.
        let stays = |thing: &&Thing| thing.kind.is_mark() || thing.kind == Kind::Source;
        if moved.iter().any(stays) {
            return None;
        }
        let mut best: Option<(f32, Drop)> = None;
        for thing in self.slide.root.all().into_iter().skip(1) {
            let Some((of, _)) = self.slide.root.parent_of(thing.id) else {
                continue;
            };
            if moved.iter().any(|moved| moved.find(thing.id).is_some())
                || !of.kind.is_group()
                || thing.kind == Kind::Source
                || self.is_placed(thing.id)
            {
                continue;
            }
            let Some(placed) = self.placed(thing.id) else {
                continue;
            };
            let room = placed.room;
            let (x, y) = point;
            let dx = (room.left - x).max(x - right(room)).max(0.);
            let dy = (room.top - y).max(y - bottom(room)).max(0.);
            let is_inside = dx == 0. && dy == 0.;
            if dx > NEAR || dy > NEAR || (dx > 0. && dy > 0.) {
                continue;
            }
            for (side, distance) in [
                (Side::Left, (x - room.left).abs()),
                (Side::Right, (x - right(room)).abs()),
                (Side::Above, (y - room.top).abs()),
                (Side::Below, (y - bottom(room)).abs()),
            ] {
                let is_across = matches!(side, Side::Left | Side::Right);
                let is_same = (of.kind == Kind::Row) == is_across;
                if is_across && matches!(thing.kind, Kind::Title | Kind::Subtitle) {
                    continue;
                }
                let is_group = thing.kind.is_group();
                let is_there = if is_inside {
                    let length = if is_across { room.width } else { room.height };
                    if is_group {
                        is_same && distance <= RIM.min(length * 0.2)
                    } else {
                        distance <= EDGE.min(length * 0.3)
                    }
                } else {
                    let outside = if is_across { dx } else { dy };
                    is_same && outside > 0. && distance == outside
                };
                if !is_there {
                    continue;
                }
                let score = distance + if is_same { 0. } else { 4.5 }
                    - match (is_group, is_inside) {
                        (true, true) => 30.,
                        (true, false) => 0.75,
                        _ => 0.,
                    };
                if best.as_ref().is_some_and(|(least, _)| *least <= score) {
                    continue;
                }
                let gap = if is_same { self.gap(of) / 2. } else { 3. };
                let at = match side {
                    Side::Left => room.left - gap,
                    Side::Right => right(room) + gap,
                    Side::Above => room.top - gap,
                    Side::Below => bottom(room) + gap,
                };
                let line = if is_across {
                    Rect {
                        left: at,
                        width: 0.,
                        ..room
                    }
                } else {
                    Rect {
                        top: at,
                        height: 0.,
                        ..room
                    }
                };
                let to = thing.id;
                best = Some((score, Drop::Join { to, side, line }));
            }
        }
        best.map(|(_, drop)| drop)
    }

    /// What a thing can line up with: across, and down.
    pub fn lines(self, ids: &[Id]) -> Lines {
        let (width, height) = self.size;
        let side = 42. * width / 960.;
        let mut across = vec![side, width / 2., width - side];
        let mut down = vec![height / 2.];
        let moved: Vec<_> = ids.iter().filter_map(|id| self.slide.thing(*id)).collect();
        for (thing, placed) in self.leaves() {
            if moved.iter().any(|moved| moved.find(thing.id).is_some()) {
                continue;
            }
            let rect = placed.rect;
            let (x, y) = middle(rect);
            across.extend([rect.left, x, right(rect)]);
            down.extend([rect.top, y, bottom(rect)]);
        }
        across.extend(&self.guides.0);
        down.extend(&self.guides.1);
        (across, down)
    }

    /// The rooms of the things that others are compared with: neither lines nor marks.
    fn rooms(self, ids: &[Id]) -> Vec<Rect> {
        let moved: Vec<_> = ids.iter().filter_map(|id| self.slide.thing(*id)).collect();
        let is_one = |thing: &Thing| {
            thing.kind != Kind::Line
                && !thing.kind.is_mark()
                && !moved.iter().any(|moved| moved.find(thing.id).is_some())
        };
        let leaves = self.leaves().into_iter();
        let rooms = leaves.filter(|(thing, _)| is_one(thing));
        rooms.map(|(_, placed)| placed.rect).collect()
    }

    /// The lines that these places are on, each as long as what is on it.
    fn guides(self, ids: &[Id], rect: Rect, places: &[f32], is_upright: bool) -> Vec<Guide> {
        let lines = self.lines(ids);
        let lines = if is_upright { lines.0 } else { lines.1 };
        let mut guides: Vec<Guide> = Vec::new();
        for at in places {
            let is_here = |line: f32| (line - at).abs() < SAME;
            if !lines.iter().any(|line| is_here(*line)) {
                continue;
            }
            let (mut from, mut to) = span(rect, !is_upright);
            let mut is_on_one = false;
            for room in self.rooms(ids) {
                let (first, last) = span(room, is_upright);
                if [first, (first + last) / 2., last].into_iter().any(is_here) {
                    let (first, last) = span(room, !is_upright);
                    from = from.min(first);
                    to = to.max(last);
                    is_on_one = true;
                }
            }
            if !is_on_one {
                // It is the middle or the side of the slide.
                (from, to) = (0., if is_upright { self.size.1 } else { self.size.0 });
            }
            let at = *at;
            guides.push(Guide {
                is_upright,
                at,
                from,
                to,
            });
        }
        guides
    }

    /// Where a thing could start so that the room beside it is the same as another one next to
    /// it, and the arrows that say so.
    fn gaps(self, ids: &[Id], rect: Rect, is_across: bool) -> Vec<(f32, [Arrow; 2])> {
        let (start, end) = span(rect, is_across);
        let length = end - start;
        let side = |rect: Rect| span(rect, !is_across);
        let meets = |a: (f32, f32), b: (f32, f32)| a.0 < b.1 - SAME && b.0 < a.1 - SAME;
        let mut row = self.rooms(ids);
        row.retain(|room| meets(side(*room), side(rect)));
        let arrow = |from: f32, to: f32, one: Rect, two: Rect| {
            let (one, two) = (side(one), side(two));
            let (first, last) = (one.0.max(two.0), one.1.min(two.1));
            let at = if first < last {
                (first + last) / 2.
            } else {
                (side(rect).0 + side(rect).1) / 2.
            };
            Arrow {
                is_upright: !is_across,
                at,
                from,
                to,
            }
        };
        let mut fits = Vec::new();
        for next in &row {
            let (next_start, next_end) = span(*next, is_across);
            let before = row
                .iter()
                .filter(|room| span(**room, is_across).1 <= next_start);
            let before = before.max_by(|a, b| {
                let end = |room: &Rect| span(*room, is_across).1;
                end(a).total_cmp(&end(b))
            });
            let Some(before) = before else {
                continue;
            };
            let (first, last) = span(*before, is_across);
            let gap = next_start - last;
            if gap < 3. {
                continue;
            }
            let there = arrow(last, next_start, *before, *next);
            if gap - length >= 6. {
                let start = last + (gap - length) / 2.;
                let arrows = [
                    arrow(last, start, *before, rect),
                    arrow(start + length, next_start, rect, *next),
                ];
                fits.push((start, arrows));
            }
            let after = arrow(next_end, next_end + gap, *next, rect);
            fits.push((next_end + gap, [there, after]));
            let ahead = arrow(first - gap, first, rect, *before);
            fits.push((first - gap - length, [ahead, there]));
        }
        // Not where another thing is.
        let is_free = |start: f32| {
            let mut spans = row.iter().map(|room| span(*room, is_across));
            !spans.any(|other| meets(other, (start, start + length)))
        };
        fits.retain(|(start, _)| is_free(*start));
        fits
    }

    /// The arrows for the lengths that a thing has in common with others.
    fn same_lengths(self, ids: &[Id], rect: Rect, is_across: bool) -> Vec<Arrow> {
        let length = |rect: Rect| if is_across { rect.width } else { rect.height };
        let mut same = self.rooms(ids);
        same.retain(|room| (length(*room) - length(rect)).abs() < SAME);
        if same.is_empty() {
            return Vec::new();
        }
        same.push(rect);
        let arrow = |room: Rect| {
            let (from, to) = span(room, is_across);
            Arrow {
                is_upright: !is_across,
                at: span(room, !is_across).1 + 7.,
                from,
                to,
            }
        };
        same.into_iter().map(arrow).collect()
    }

    /// The end of a line is at a point: it holds on to a dot that is near. Gives all the dots
    /// that are near, too.
    pub fn tip(self, ids: &[Id], at: Point) -> (Tip, Vec<(Point, bool)>) {
        let is_one = |thing: &Thing| {
            thing.kind != Kind::Line && !thing.kind.is_mark() && !ids.contains(&thing.id)
        };
        let leaves = self.leaves().into_iter().rev();
        let leaves =
            leaves.filter(|(thing, placed)| is_one(thing) && holds(grown(placed.rect, SHOWS), at));
        let far = |dot: Point| (dot.0 - at.0).hypot(dot.1 - at.1);
        let mut best: Option<(f32, Tip)> = None;
        let mut dots = Vec::new();
        // The dots of the one in front, and of any other whose dot is near.
        for (thing, placed) in leaves {
            let own = folio_print::dots(thing, placed.rect);
            let near = own.map(|(dot, place)| (far(place), dot, place));
            let near = near.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
            let near = near.filter(|(far, ..)| *far <= HOLDS);
            if dots.is_empty() || near.is_some() && best.is_none() {
                dots = own.map(|(_, place)| (place, false)).to_vec();
            }
            if let Some((far, dot, place)) = near
                && best.is_none_or(|(least, _)| far < least)
            {
                let on = Some((thing.id, dot));
                best = Some((far, Tip { at: place, on }));
                dots = own.map(|(own, place)| (place, own == dot)).to_vec();
            }
        }
        let free = Tip { at, on: None };
        (best.map_or(free, |(_, tip)| tip), dots)
    }

    /// The topmost table, picture or window at a point, but not one that is in the thing.
    fn ground_at(self, point: Point, id: Id) -> Option<&'a Thing> {
        let moved = self.slide.thing(id);
        let grounds = self.leaves().into_iter().rev();
        let mut grounds = grounds.filter(|(thing, placed)| {
            thing.kind.is_ground()
                && holds(placed.rect, point)
                && moved.is_none_or(|moved| moved.find(thing.id).is_none())
        });
        grounds.next().map(|(thing, _)| thing)
    }

    /// The cells whose middle is in a room, and else the one at its middle.
    fn cells_in(self, on: Id, rect: Rect) -> Option<(String, Rect)> {
        let cells = &self.placed(on)?.cells;
        let mut inside: Vec<_> = cells
            .iter()
            .filter(|cell| holds(rect, middle(cell.rect)))
            .collect();
        if inside.is_empty() {
            let at = middle(rect);
            inside.extend(cells.iter().find(|cell| holds(cell.rect, at)));
        }
        let first = (
            inside.iter().map(|cell| cell.row).min()?,
            inside.iter().map(|cell| cell.column).min()?,
        );
        let last = (
            inside.iter().map(|cell| cell.row).max()?,
            inside.iter().map(|cell| cell.column).max()?,
        );
        let mut words = address(first);
        if last != first {
            words = format!("{words}:{}", address(last));
        }
        Some((words, whole(inside.iter().map(|cell| cell.rect))?))
    }

    /// A circle or a frame that is over cells goes around them.
    fn around(self, id: Id, rect: Rect) -> Option<Drop> {
        let kind = &self.slide.thing(id)?.kind;
        if !matches!(kind, Kind::Circle | Kind::Frame) {
            return None;
        }
        let on = self.ground_at(middle(rect), id)?;
        let (cells, rect) = self.cells_in(on.id, rect)?;
        let on = on.id;
        Some(Drop::Around { on, cells, rect })
    }

    /// The end of the arrow of a note is at a point, over a cell.
    pub fn pointing(self, id: Id, point: Point) -> Option<Drop> {
        let at = Rect {
            left: point.0,
            top: point.1,
            width: 0.,
            height: 0.,
        };
        let on = self.ground_at(point, id)?;
        let (cells, rect) = self.cells_in(on.id, at)?;
        let on = on.id;
        Some(Drop::Around { on, cells, rect })
    }

    /// Where the arrow of a note ends.
    pub fn pointed(self, id: Id) -> Option<Point> {
        let words = self.slide.thing(id)?.attributes.get("on")?;
        let (ground, _) = self.slide.root.parent_of(id)?;
        let (first, last) = words.split_once(':').unwrap_or((words, words));
        let cells = &self.placed(ground.id)?.cells;
        let middle_of = |words: &str| {
            let is_it = |cell: &&folio_print::PlacedCell| {
                address((cell.row, cell.column)).eq_ignore_ascii_case(words)
            };
            cells.iter().find(is_it).map(|cell| middle(cell.rect))
        };
        let (first, last) = (middle_of(first)?, middle_of(last)?);
        Some(((first.0 + last.0) / 2., (first.1 + last.1) / 2.))
    }

    /// The hand is at `to` with things that it took at `from`. `start` is where they were. They
    /// go where they are let go of, or beside something in the layout when the key is held.
    pub fn moving(self, ids: &[Id], start: Rect, from: Point, to: Point, keys: Keys) -> Moved {
        let (mut dx, mut dy) = (to.0 - from.0, to.1 - from.1);
        let is_across = dx.abs() >= dy.abs();
        if keys.straight {
            *(if is_across { &mut dy } else { &mut dx }) = 0.;
        }
        let rect = Rect {
            left: start.left + dx,
            top: start.top + dy,
            ..start
        };
        let (width, height) = self.size;
        let drop = if !(0. ..=width).contains(&to.0) || !(0. ..=height).contains(&to.1) {
            Drop::Place(self.beside(rect, to))
        } else if keys.command
            && let Some(join) = self.join(to, ids)
        {
            join
        } else if keys.command && !ids.iter().any(|id| self.is_placed(*id)) && dx.hypot(dy) < 10.5 {
            return Moved::new(start, Drop::Back);
        } else if let [id] = ids
            && let Some(around) = self.around(*id, rect)
        {
            around
        } else {
            return self.lining_up(ids, rect, keys.straight.then_some(is_across));
        };
        Moved::new(rect, drop)
    }

    /// A thing that is moved goes to a line with others, or as far from its neighbours as they
    /// are from one another, and elsewhere it follows the mouse. With `only` it moves only
    /// across, or only down.
    fn lining_up(self, ids: &[Id], mut rect: Rect, only: Option<bool>) -> Moved {
        let (across, down) = self.lines(ids);
        let sides = |length: f32| [0., length / 2., length];
        if only != Some(false) {
            let starts = self.gaps(ids, rect, true);
            let starts: Vec<_> = starts.iter().map(|(start, _)| *start).collect();
            let left = snap(rect.left, &sides(rect.width), &across, &starts);
            rect.left = left;
        }
        if only != Some(true) {
            let starts = self.gaps(ids, rect, false);
            let starts: Vec<_> = starts.iter().map(|(start, _)| *start).collect();
            let top = snap(rect.top, &sides(rect.height), &down, &starts);
            rect.top = top;
        }
        let mut moved = Moved::new(rect, Drop::Place(rect));
        let (x, y) = middle(rect);
        for (is_upright, sides, middle) in [
            (true, [rect.left, right(rect)], x),
            (false, [rect.top, bottom(rect)], y),
        ] {
            let mut guides = self.guides(ids, rect, &sides, is_upright);
            if guides.is_empty() {
                guides = self.guides(ids, rect, &[middle], is_upright);
            }
            moved.guides.extend(guides);
            let start = if is_upright { rect.left } else { rect.top };
            for (at, arrows) in self.gaps(ids, rect, is_upright) {
                if (at - start).abs() < SAME {
                    for arrow in arrows {
                        if !moved.arrows.contains(&arrow) {
                            moved.arrows.push(arrow);
                        }
                    }
                }
            }
        }
        moved
    }

    /// The mouse is beside the slide with something, which then lies there as a whole.
    fn beside(self, mut rect: Rect, to: Point) -> Rect {
        let (width, height) = self.size;
        let gap = self.square() / 4.;
        let over = |at: f32, length: f32| (-at).max(at - length);
        // At the side that the mouse went over, and no further than half a slide away.
        let put = |at: &mut f32, own: f32, is_before: bool, length: f32| {
            *at = if is_before {
                let last = -own - gap;
                at.max(-length / 2.).min(last)
            } else {
                let first = length + gap;
                at.min(length * 1.5 - own).max(first)
            };
        };
        if over(to.0, width) >= over(to.1, height) {
            put(&mut rect.left, rect.width, to.0 < 0., width);
            rect.top = rect.top.clamp(-rect.height, height);
        } else {
            put(&mut rect.top, rect.height, to.1 < 0., height);
            rect.left = rect.left.clamp(-rect.width, width);
        }
        rect
    }

    /// Some sides of a thing are pulled, or of several as if they were one.
    pub fn sizing(self, ids: &[Id], sides: Sides, start: Rect, by: Point, keys: Keys) -> Moved {
        let one = match ids {
            [id] => self.slide.thing(*id),
            _ => None,
        };
        let turn = one.map_or(0., Thing::turn);
        // Its sides are where they would be if it was not turned, and nothing lines up with them.
        let by = folio_print::turned(by, (0., 0.), -turn);
        let exact = keys.command || turn != 0.;
        let (across, down) = self.lines(ids);
        let rooms = self.rooms(ids);
        // A side goes to a line with others, or where the thing is as large as another one.
        let pull = |at: f32, by: f32, other: f32, is_upright: bool| {
            let at = at + by;
            if exact {
                return at;
            }
            let lines = if is_upright { &across } else { &down };
            let same = lengths(&rooms, is_upright, other, at >= other);
            snap(at, &[0.], lines, &same)
        };
        let (mut left, mut top) = (start.left, start.top);
        let (mut far, mut low) = (right(start), bottom(start));
        if sides.left {
            left = pull(left, by.0, far, true).min(far - LEAST_WIDTH);
        }
        if sides.right {
            far = pull(far, by.0, left, true).max(left + LEAST_WIDTH);
        }
        if sides.top {
            top = pull(top, by.1, low, false).min(low - LEAST_HEIGHT);
        }
        if sides.bottom {
            low = pull(low, by.1, top, false).max(top + LEAST_HEIGHT);
        }
        // A picture keeps its form, unless the key is held that has others keep theirs.
        let is_picture = one.is_some_and(|thing| {
            matches!(thing.kind, Kind::Picture(_)) && thing.outline(1., 1.).is_none()
        });
        let is_corner = sides.left != sides.right && sides.top != sides.bottom;
        let keeps_form =
            is_corner && keys.straight != is_picture && start.width > 0. && start.height > 0.;
        if keeps_form {
            let part = ((far - left) / start.width).max((low - top) / start.height);
            let (width, height) = (start.width * part, start.height * part);
            match sides.left {
                true => left = far - width,
                false => far = left + width,
            }
            match sides.top {
                true => top = low - height,
                false => low = top + height,
            }
        }
        let mut rect = Rect {
            left,
            top,
            width: far - left,
            height: low - top,
        };
        if turn != 0. {
            // The side across from the one that is pulled stays where it is seen.
            let now = folio_print::turned(middle(rect), middle(start), turn);
            rect.left = now.0 - rect.width / 2.;
            rect.top = now.1 - rect.height / 2.;
        }
        let around = one.filter(|_| !exact);
        let around = around.and_then(|thing| self.around(thing.id, rect));
        let is_around = around.is_some();
        let mut moved = Moved::new(rect, around.unwrap_or(Drop::Place(rect)));
        if !exact && !is_around {
            let pulled = |sides: [(bool, f32); 2]| {
                let pulled = sides.into_iter().filter(|(is_pulled, _)| *is_pulled);
                pulled.map(|(_, at)| at).collect::<Vec<_>>()
            };
            let across = pulled([(sides.left, rect.left), (sides.right, right(rect))]);
            let down = pulled([(sides.top, rect.top), (sides.bottom, bottom(rect))]);
            self.say_same(&mut moved, ids, &across, &down);
        }
        moved
    }

    /// What the sides that are pulled are in line with, and what is as large as the thing now.
    fn say_same(self, moved: &mut Moved, ids: &[Id], across: &[f32], down: &[f32]) {
        for (is_upright, places) in [(true, across), (false, down)] {
            let guides = self.guides(ids, moved.rect, places, is_upright);
            moved.guides.extend(guides);
            if !places.is_empty() {
                let arrows = self.same_lengths(ids, moved.rect, is_upright);
                moved.arrows.extend(arrows);
            }
        }
    }

    /// A thing that is turned by `was` degrees turns as far as the mouse goes around it.
    pub fn turning(start: Rect, was: f32, from: Point, to: Point, keys: Keys) -> Moved {
        let around = middle(start);
        let angle = |(x, y): Point| (x - around.0).atan2(around.1 - y).to_degrees();
        let degrees = was + angle(to) - angle(from);
        let quarter = (degrees / 90.).round() * 90.;
        let degrees = if keys.straight {
            (degrees / 15.).round() * 15.
        } else if !keys.command && (degrees - quarter).abs() <= UPRIGHT {
            quarter
        } else {
            degrees.round()
        };
        Moved::new(start, Drop::Turn(degrees.rem_euclid(360.)))
    }

    /// Something new is drawn from one point to another.
    pub fn drawing(self, from: Point, to: Point, is_line: bool, keys: Keys) -> Moved {
        let from = match keys.command {
            true => Tip { at: from, on: None },
            false => {
                let near = self.tip(&[], from).0;
                if is_line && near.on.is_some() {
                    near
                } else {
                    let (across, down) = self.lines(&[]);
                    let x = snap(from.0, &[0.], &across, &[]);
                    let y = snap(from.1, &[0.], &down, &[]);
                    Tip {
                        at: (x, y),
                        on: None,
                    }
                }
            }
        };
        let to = if keys.straight && !is_line {
            // As wide as it is high.
            let (x, y) = from.at;
            let (dx, dy) = (to.0 - x, to.1 - y);
            let side = dx.abs().max(dy.abs());
            (x + side.copysign(dx), y + side.copysign(dy))
        } else {
            to
        };
        self.pulled(&[], from, to, is_line, keys)
    }

    /// One end of a line is pulled to a point.
    pub fn pulling(self, id: Id, is_last: bool, point: Point, keys: Keys) -> Option<Moved> {
        let [from, to] = self.ends(id)?;
        let at = if is_last { from } else { to };
        let other = Tip { at, on: None };
        let mut moved = self.pulled(&[id], other, point, true, keys);
        if let Drop::Ends(ends) = &mut moved.drop {
            // The other one stays, also where it holds on to something.
            ends[0] = None;
            if !is_last {
                ends.swap(0, 1);
            }
        }
        Some(moved)
    }

    /// What goes from a point that stays to one that is pulled.
    fn pulled(self, ids: &[Id], other: Tip, point: Point, is_line: bool, keys: Keys) -> Moved {
        let exact = keys.command;
        let from = other.at;
        let (mut across, mut down) = self.lines(ids);
        if is_line {
            // So a line gets straight.
            across.push(from.0);
            down.push(from.1);
        }
        let rooms = if is_line { Vec::new() } else { self.rooms(ids) };
        let pull = |at: f32, lines: &[f32], other: f32, is_upright: bool| {
            if exact {
                return at;
            }
            let same = lengths(&rooms, is_upright, other, at >= other);
            snap(at, &[0.], lines, &same)
        };
        let mut end = Tip {
            at: (
                pull(point.0, &across, from.0, true),
                pull(point.1, &down, from.1, false),
            ),
            on: None,
        };
        let mut dots = Vec::new();
        if is_line && keys.straight {
            // Across, down, or halfway between them.
            let (x, y) = (point.0 - from.0, point.1 - from.1);
            let part = std::f32::consts::FRAC_PI_4;
            let angle = (y.atan2(x) / part).round() * part;
            let length = x * angle.cos() + y * angle.sin();
            end.at = (from.0 + length * angle.cos(), from.1 + length * angle.sin());
        } else if is_line && !exact {
            let (tip, near) = self.tip(ids, point);
            dots = near;
            if tip.on.is_some() {
                end = tip;
            }
        }
        let rect = framed(from, end.at);
        let mut moved = Moved::new(rect, Drop::Ends([Some(other), Some(end)]));
        moved.dots = dots;
        if !exact && end.on.is_none() && !(is_line && keys.straight) {
            self.say_same(&mut moved, ids, &[end.at.0], &[end.at.1]);
        }
        if is_line {
            moved.arrows.clear();
        }
        moved
    }

    /// Whether this very thing can be moved among the others.
    pub fn can_arrange(self, id: Id) -> bool {
        self.slide.thing(id).is_some_and(|thing| {
            let points = thing.kind.is_mark() && thing.attributes.has("on");
            thing.is_placed() || has_free_place(&thing.kind) && !points
        })
    }

    /// What is lined up, turned or mirrored as one: a thing, or a group of which all is chosen.
    /// With the room that one sees of it.
    fn wholes(self, ids: &[Id]) -> Vec<(Vec<(Id, Rect)>, Rect)> {
        let mut wholes: Vec<(Option<&str>, Vec<(Id, Rect)>, Vec<Rect>)> = Vec::new();
        for id in ids.iter().copied().filter(|id| self.can_arrange(*id)) {
            let Some((thing, placed)) = self.slide.thing(id).zip(self.placed(id)) else {
                continue;
            };
            let has_all = |_: &&str| self.slide.grouped(id).iter().all(|id| ids.contains(id));
            let group = thing.group().filter(has_all);
            let own = (id, placed.rect);
            let seen = folio_print::turned_room(placed.rect, thing.turn());
            let mut others = wholes.iter_mut();
            match others.find(|(name, ..)| group.is_some() && *name == group) {
                Some((_, things, rooms)) => {
                    things.push(own);
                    rooms.push(seen);
                }
                None => wholes.push((group, vec![own], vec![seen])),
            }
        }
        let wholes = wholes.into_iter();
        wholes
            .filter_map(|(_, things, rooms)| Some((things, whole(rooms)?)))
            .collect()
    }

    fn whole_slide(self) -> Rect {
        Rect {
            left: 0.,
            top: 0.,
            width: self.size.0,
            height: self.size.1,
        }
    }

    /// Where things go so that they line up: with one another, or with the slide.
    pub fn lined_up(self, ids: &[Id], how: LineUp, to_slide: bool) -> Vec<(Id, Rect)> {
        let wholes = self.wholes(ids);
        let of = if to_slide || wholes.len() == 1 {
            self.whole_slide()
        } else {
            match whole(wholes.iter().map(|(_, rect)| *rect)) {
                Some(of) => of,
                None => return Vec::new(),
            }
        };
        let put = |(things, rect): (Vec<(Id, Rect)>, Rect)| {
            let (x, y) = folio_print::lined_up(rect, how, of);
            shifted(things, x, y)
        };
        wholes.into_iter().flat_map(put).collect()
    }

    /// Where things go so that the room between each two is the same. The first and the last
    /// stay, or go to the edges of the slide.
    pub fn spaced(self, ids: &[Id], is_across: bool, to_slide: bool) -> Vec<(Id, Rect)> {
        let wholes = self.wholes(ids);
        let rooms: Vec<Rect> = wholes.iter().map(|(_, rect)| *rect).collect();
        let slide = to_slide.then(|| self.whole_slide());
        let moves = folio_print::spaced(&rooms, is_across, slide);
        let put = |((things, _), (x, y))| shifted(things, x, y);
        wholes.into_iter().zip(moves).flat_map(put).collect()
    }

    /// The two neighbours whose boundary this side of a thing is, if one of the groups that it
    /// is in stands in a row.
    pub fn pair(self, id: Id, on_right: bool) -> Option<Pair> {
        let mut id = id;
        loop {
            let (of, _) = self.slide.root.parent_of(id)?;
            if self.slide.thing(id)?.is_placed() || !of.kind.is_group() {
                return None;
            }
            if of.kind == Kind::Row {
                let kids: Vec<_> = shared(of).map(|kid| kid.id).collect();
                let at = kids.iter().position(|kid| *kid == id)?;
                let other = if on_right {
                    Some(at + 1)
                } else {
                    at.checked_sub(1)
                };
                if let Some(other) = other.and_then(|at| kids.get(at)) {
                    let (first, second) = if on_right { (id, *other) } else { (*other, id) };
                    let row = of.id;
                    return Some(Pair { row, first, second });
                }
            }
            id = of.id;
        }
    }

    /// The boundary of two neighbours in a row is pulled to `x`. Gives the parts of the two in
    /// percent.
    pub fn sharing(self, pair: Pair, x: f32) -> Option<(f32, f32)> {
        let row = self.slide.thing(pair.row)?;
        let count = shared(row).count();
        let lines = row.things.iter().filter(|kid| kid.kind == Kind::Line);
        let gaps = self.gap(row) * row.things.len().saturating_sub(1) as f32;
        let whole = (self.placed(pair.row)?.inner.width - gaps - lines.count() as f32).max(1.);
        let (first, second) = (
            self.placed(pair.first)?.room,
            self.placed(pair.second)?.room,
        );
        let both = first.width + second.width;
        let least = 75_f32.min(both / 2.);
        let width = (x - first.left).clamp(least, both - least);
        let percent = |width: f32| (width / whole * 100.).round();
        let total = if count == 2 { 100. } else { percent(both) };
        let mut part = percent(width);
        for round in [25., 33., 40., 50., 60., 67., 75.] {
            if (part - round).abs() == 1. {
                part = round;
            }
        }
        Some((part, total - part))
    }
}

/// The chosen things as they are moved: a group of which all is chosen goes as one, and
/// so keeps how it is laid out.
pub(super) fn units(slide: &Slide, chosen: &[Id]) -> Vec<Id> {
    fn is_whole(thing: &Thing, chosen: &[Id]) -> bool {
        let kids = &thing.things;
        let is_whole = |kid: &Thing| !kid.is_placed() && is_whole(kid, chosen);
        chosen.contains(&thing.id)
            || (thing.kind.is_group() && !kids.is_empty() && kids.iter().all(is_whole))
    }
    fn collect(of: &Thing, chosen: &[Id], units: &mut Vec<Id>) {
        for thing in &of.things {
            if is_whole(thing, chosen) {
                units.push(thing.id);
            } else {
                collect(thing, chosen, units);
            }
        }
    }
    if let [_] = chosen {
        return chosen.to_vec();
    }
    let mut units = Vec::new();
    collect(&slide.root, chosen, &mut units);
    units
}

/// How far a point is from a line between two others.
fn distance(point: Point, from: Point, to: Point) -> f32 {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let (x, y) = (point.0 - from.0, point.1 - from.1);
    let length = dx * dx + dy * dy;
    let part = if length == 0. {
        0.
    } else {
        ((x * dx + y * dy) / length).clamp(0., 1.)
    };
    (x - part * dx).hypot(y - part * dy)
}

/// The room that holds all of these.
pub(super) fn whole(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(|a, b| {
        let (left, top) = (a.left.min(b.left), a.top.min(b.top));
        Rect {
            left,
            top,
            width: right(a).max(right(b)) - left,
            height: bottom(a).max(bottom(b)) - top,
        }
    })
}

/// What has a part of the width of a row.
fn shared(row: &Thing) -> impl Iterator<Item = &Thing> {
    row.things.iter().filter(|kid| kid.kind != Kind::Line)
}

/// `C4`, for the row 3 and the column 2.
pub(super) fn address((row, column): (usize, usize)) -> String {
    let mut letters = Vec::new();
    let mut column = column + 1;
    while column > 0 {
        column -= 1;
        letters.insert(0, char::from(b'A' + (column % 26) as u8));
        column /= 26;
    }
    format!("{}{}", letters.into_iter().collect::<String>(), row + 1)
}

fn shifted(things: Vec<(Id, Rect)>, x: f32, y: f32) -> impl Iterator<Item = (Id, Rect)> {
    things.into_iter().map(move |(id, rect)| {
        let rect = Rect {
            left: rect.left + x,
            top: rect.top + y,
            ..rect
        };
        (id, rect)
    })
}

/// Gives things in the layout the place that they have there, for their own.
pub(super) fn pin(scene: Scene<'_>, slide: &mut Slide, ids: &[Id]) {
    for id in ids {
        let is_loose =
            scene.can_arrange(*id) && !scene.slide.thing(*id).is_some_and(Thing::is_placed);
        if let Some(placed) = scene.placed(*id).filter(|_| is_loose) {
            put(scene, slide, (*id, placed.rect), placed.rect, ids);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Turning {
    /// By a quarter.
    Right,
    Left,
    /// Left and right change places, or above and below.
    Across,
    Down,
}

/// Turns or mirrors what is chosen, each around its own middle, and a group around its middle.
pub(super) fn turn(scene: Scene<'_>, slide: &mut Slide, ids: &[Id], how: Turning) -> bool {
    let mut is_done = false;
    for (things, whole) in scene.wholes(ids) {
        let (x, y) = middle(whole);
        let go = |at: Point| match how {
            Turning::Right => (x - (at.1 - y), y + (at.0 - x)),
            Turning::Left => (x + (at.1 - y), y - (at.0 - x)),
            Turning::Across => (2. * x - at.0, at.1),
            Turning::Down => (at.0, 2. * y - at.1),
        };
        let is_one = things.len() == 1;
        for (id, rect) in things {
            let Some(thing) = scene.slide.thing(id) else {
                continue;
            };
            if let Some((ends, places)) = thing.line_ends().zip(scene.ends(id)) {
                // What it holds on to it goes on holding.
                let corner = scene.corner(id);
                let at = |index: usize| {
                    let (x, y) = scene.in_squares(go(places[index]), corner);
                    matches!(ends[index], End::At(..)).then_some(End::At(x, y))
                };
                is_done |= slide.stretch(id, [at(0), at(1)]);
                continue;
            }
            let was = thing.turn();
            let can_turn = matches!(thing.kind, Kind::Text | Kind::Number | Kind::Picture(_));
            let has_form = thing.shape().is_some() || matches!(thing.kind, Kind::Picture(_));
            let is_mirrored = matches!(how, Turning::Across | Turning::Down);
            let changes = match is_mirrored {
                true => has_form || was != 0.,
                false => can_turn,
            };
            if is_one && !changes {
                continue;
            }
            let to = go(middle(rect));
            let rect_now = Rect {
                left: to.0 - rect.width / 2.,
                top: to.1 - rect.height / 2.,
                ..rect
            };
            is_done |= put(scene, slide, (id, rect), rect_now, ids);
            if !can_turn {
                continue;
            }
            let now = match how {
                Turning::Right => was + 90.,
                Turning::Left => was - 90.,
                _ => -was,
            };
            // From -180 to 180.
            let now = 180. - (180. - now).rem_euclid(360.);
            slide.set(id, "turn", (now != 0.).then(|| now.to_string()).as_deref());
            if is_mirrored && has_form {
                let (across, down) = thing.attributes.flips();
                slide.flip(
                    id,
                    match how {
                        Turning::Across => (!across, down),
                        _ => (across, !down),
                    },
                );
            }
        }
    }
    is_done
}

/// What stands where somebody puts it. A source stays at the foot, and a line without ends is
/// only for the layout.
pub(super) fn has_free_place(kind: &Kind) -> bool {
    !matches!(kind, Kind::Source | Kind::Speaker | Kind::Line)
}

/// Gives a thing that is not on the slide yet its place there, in squares.
pub(super) fn put_at(thing: &mut Thing, (x, y): Point, (width, height): (f32, f32)) {
    let spell = |length: f32| (f64::from(length) * 100.).round() / 100.;
    let at = format!("{},{}", spell(x), spell(y));
    let size = format!("{}x{}", spell(width.max(0.01)), spell(height.max(0.01)));
    thing.attributes.set("at", Some(&at));
    thing.attributes.set("box", Some(&size));
}

/// What stands directly in the slide and in its layout, and where.
pub(super) fn laid(scene: Scene<'_>) -> Vec<(Id, Rect)> {
    let things = scene.slide.root.things.iter();
    let things = things.filter(|thing| !thing.is_placed() && has_free_place(&thing.kind));
    things
        .filter_map(|thing| Some((thing.id, scene.placed(thing.id)?.rect)))
        .collect()
}

/// What was in the layout stays where it was when something else leaves it: a thing that would
/// move gets that place for its own.
pub(super) fn keep_still(
    deck: &mut Deck,
    index: usize,
    was: &[(Id, Rect)],
    assets: &dyn Resources,
) {
    // One that gets its own place can have others move, until nothing does.
    for _ in 0..was.len() {
        let Ok(out) = folio_print::layout_slide(deck, index, assets, &[], None) else {
            return;
        };
        let Some((slide, layout)) = deck.slide_mut(index).zip(out.slides.first()) else {
            return;
        };
        let square = layout.size.0 / 16.;
        let has_moved = |(id, was): &&(Id, Rect)| {
            let mut things = slide.root.things.iter();
            let is_laid = things.any(|thing| thing.id == *id && !thing.is_placed());
            let near = |a: f32, b: f32| (a - b).abs() < 0.5;
            is_laid
                && layout.get(*id).is_some_and(|now| {
                    let now = now.rect;
                    !(near(now.left, was.left)
                        && near(now.top, was.top)
                        && near(now.width, was.width)
                        && near(now.height, was.height))
                })
        };
        let moved: Vec<_> = was.iter().filter(has_moved).copied().collect();
        if moved.is_empty() {
            return;
        }
        for (id, rect) in moved {
            let place = Place {
                x: f64::from(rect.left / square),
                y: f64::from(rect.top / square),
                width: f64::from(rect.width / square),
                height: f64::from(rect.height / square),
            };
            slide.place(id, place);
        }
    }
}

/// The room between two corners.
pub(super) fn framed(from: Point, to: Point) -> Rect {
    Rect {
        left: from.0.min(to.0),
        top: from.1.min(to.1),
        width: (to.0 - from.0).abs(),
        height: (to.1 - from.1).abs(),
    }
}

/// What is this near is the same.
const SAME: f32 = 0.3;

/// Where a room starts and ends, across or down.
fn span(rect: Rect, is_across: bool) -> (f32, f32) {
    match is_across {
        true => (rect.left, right(rect)),
        false => (rect.top, bottom(rect)),
    }
}

/// Where a side would be so that the thing is as large as one of these. `other` is its other
/// side.
fn lengths(rooms: &[Rect], is_across: bool, other: f32, is_far: bool) -> Vec<f32> {
    let length = |room: &Rect| if is_across { room.width } else { room.height };
    let side = |room| other + if is_far { length(room) } else { -length(room) };
    rooms.iter().map(side).collect()
}

/// Moves a value so that one of the sides that are measured from it meets a line, or to one of
/// `places`, if one is near.
pub(super) fn snap(value: f32, sides: &[f32], lines: &[f32], places: &[f32]) -> f32 {
    let lines = sides
        .iter()
        .flat_map(|side| lines.iter().map(move |line| line - side));
    let near = lines
        .chain(places.iter().copied())
        .filter(|at| (at - value).abs() <= SNAP)
        .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()));
    near.unwrap_or(value)
}

/// Gives a thing its place: on the slide, or on what it lies on. `was` is its room so far, and
/// `with` is all that is moved.
pub(super) fn put(
    scene: Scene<'_>,
    slide: &mut Slide,
    (id, was): (Id, Rect),
    rect: Rect,
    with: &[Id],
) -> bool {
    let Some(thing) = scene.slide.thing(id) else {
        return false;
    };
    if let Some(ends) = thing.line_ends() {
        return put_line(scene, slide, (id, was), rect, ends, with);
    }
    let square = scene.square();
    let place = |corner: Point| Place {
        x: f64::from((rect.left - corner.0) / square),
        y: f64::from((rect.top - corner.1) / square),
        width: f64::from(rect.width / square),
        height: f64::from(rect.height / square),
    };
    let holder = scene.slide.root.parent_of(id).map(|(of, _)| of);
    let holder = holder.filter(|of| of.kind.is_ground());
    // What points at something stays with that, wherever its own place is.
    let stays = holder.is_some() && thing.kind == Kind::Note && thing.attributes.has("on");
    let under = (thing.kind.is_mark() && !stays)
        .then(|| scene.ground_at(middle(rect), id))
        .flatten();
    let Some(on) = under.or(holder) else {
        return slide.place(id, place((0., 0.)));
    };
    let Some(ground) = scene.placed(on.id) else {
        return false;
    };
    if thing.kind != Kind::Note {
        slide.set(id, "on", None);
    }
    slide.lay(id, on.id, place((ground.inner.left, ground.inner.top)))
}

/// The ends of a line go along with its room. What it holds on to it lets go of, unless some of
/// that is moved too.
fn put_line(
    scene: Scene<'_>,
    slide: &mut Slide,
    (id, was): (Id, Rect),
    rect: Rect,
    ends: [End; 2],
    with: &[Id],
) -> bool {
    let is_moved = |name: &str| {
        let on = scene.slide.named(name);
        let mut with = with.iter().filter_map(|id| scene.slide.thing(*id));
        on.is_some_and(|on| with.any(|thing| thing.find(on.id).is_some()))
    };
    let stays = ends.iter().filter_map(End::name).any(is_moved);
    let corner = scene.corner(id);
    let square = scene.square();
    let seen = scene.ends(id);
    let part = |now: f32, was: f32| if was > 0. { now / was } else { 1. };
    let (across, down) = (part(rect.width, was.width), part(rect.height, was.height));
    let put = |index: usize| {
        let (x, y) = match ends[index] {
            End::At(x, y) => (corner.0 + x as f32 * square, corner.1 + y as f32 * square),
            End::On(..) if stays => return None,
            End::On(..) => seen?[index],
        };
        let at = (
            rect.left + (x - was.left) * across,
            rect.top + (y - was.top) * down,
        );
        let (x, y) = scene.in_squares(at, corner);
        Some(End::At(x, y))
    };
    let ends = [put(0), put(1)];
    ends.iter().any(Option::is_some) && slide.stretch(id, ends)
}

/// Lines whose thing is not there any more end where they ended.
pub(super) fn let_go(scene: Scene<'_>, slide: &mut Slide) {
    for id in slide.loose_ends() {
        if let Some(places) = scene.places(id) {
            let names: Vec<_> = slide
                .root
                .all()
                .into_iter()
                .filter_map(Thing::name)
                .collect();
            let names: Vec<_> = names.into_iter().map(str::to_owned).collect();
            slide.let_go(id, places, |name| names.iter().any(|own| own == name));
        }
    }
}

/// Has the ends of a line hold on to things.
pub(super) fn hold_on(slide: &mut Slide, line: Id, on: [Option<(Id, Dot)>; 2]) {
    let ends = on.map(|on| {
        let (id, dot) = on?;
        Some(End::On(slide.name(id)?, dot))
    });
    slide.stretch(line, ends);
}

/// Does what a hand let go of.
fn drop(scene: Scene<'_>, slide: &mut Slide, (id, was): (Id, Rect), drop: &Drop) -> bool {
    match drop {
        Drop::Join { to, side, .. } => slide.join(id, *to, *side),
        Drop::Back => false,
        Drop::Place(rect) => put(scene, slide, (id, was), *rect, &[id]),
        Drop::Around { on, cells, .. } => slide.point_at(id, *on, cells),
        Drop::Turn(degrees) => {
            let turn = (*degrees != 0.).then(|| degrees.to_string());
            slide.set(id, "turn", turn.as_deref())
        }
        Drop::Ends(ends) => {
            let corner = scene.corner(id);
            let at = |tip: Tip| {
                let (x, y) = scene.in_squares(tip.at, corner);
                End::At(x, y)
            };
            let is_done = slide.stretch(id, ends.map(|tip| tip.map(at)));
            hold_on(slide, id, ends.map(|tip| tip?.on));
            is_done
        }
    }
}

/// The same for several things, each with the room that it had. They keep their distances, or
/// join something and stand there as they stood before.
pub(super) fn drop_all(
    scene: Scene<'_>,
    slide: &mut Slide,
    things: &[(Id, Rect)],
    drop: &Drop,
) -> bool {
    if let [thing] = things {
        return self::drop(scene, slide, *thing, drop);
    }
    let ids: Vec<_> = things.iter().map(|(id, _)| *id).collect();
    match drop {
        Drop::Join { to, side, .. } => {
            let (mut to, mut side) = (*to, *side);
            for (at, (id, rect)) in things.iter().enumerate() {
                if !slide.join(*id, to, side) {
                    return false;
                }
                // The next one goes where it was beside this one.
                if let Some((_, next)) = things.get(at + 1) {
                    let is_beside = next.top < bottom(*rect) && rect.top < bottom(*next);
                    side = match is_beside {
                        true if next.left < rect.left => Side::Left,
                        true => Side::Right,
                        false if next.top < rect.top => Side::Above,
                        false => Side::Below,
                    };
                }
                to = *id;
                // A row that joined a row is a part of that one now.
                while slide.thing(to).is_none() {
                    let last = scene.slide.thing(to).and_then(|thing| thing.things.last());
                    let Some(last) = last else {
                        return false;
                    };
                    to = last.id;
                }
            }
            true
        }
        Drop::Place(rect) => {
            let Some(start) = whole(things.iter().map(|(_, rect)| *rect)) else {
                return false;
            };
            let part = |now: f32, was: f32| if was > 0. { now / was } else { 1. };
            let across = part(rect.width, start.width);
            let down = part(rect.height, start.height);
            for (id, own) in things {
                let rect = Rect {
                    left: rect.left + (own.left - start.left) * across,
                    top: rect.top + (own.top - start.top) * down,
                    width: own.width * across,
                    height: own.height * down,
                };
                put(scene, slide, (*id, *own), rect, &ids);
            }
            true
        }
        Drop::Back | Drop::Around { .. } | Drop::Ends(..) | Drop::Turn(_) => false,
    }
}

/// Writes the parts of two neighbours. When they are the only ones, one of them says it all.
pub(super) fn share(slide: &mut Slide, pair: Pair, (first, second): (f32, f32)) {
    let has = |id: Id| {
        slide
            .thing(id)
            .is_some_and(|thing| thing.attributes.has("width"))
    };
    let is_only = slide
        .thing(pair.row)
        .is_some_and(|row| shared(row).count() == 2);
    let (keeps_first, keeps_second) = match is_only {
        true => (!has(pair.second) || has(pair.first), false),
        false => (true, true),
    };
    let keeps_second = keeps_second || !keeps_first;
    for (id, part, keeps) in [
        (pair.first, first, keeps_first),
        (pair.second, second, keeps_second),
    ] {
        let part = format!("{part}%");
        slide.set(id, "width", keeps.then_some(&part));
    }
}

#[cfg(test)]
mod tests {
    use slide_format::Deck;

    use super::*;

    struct Nothing;

    impl folio_format::Resources for Nothing {
        fn fields(&self) -> Option<&folio_format::Fields> {
            None
        }

        fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    const TWO: &str = "::: slide\n# Title\n[row]\n  [text] {width=40%}\n    Left\n  [text]\n    \
                       Right\n\n[table]\n  |= A |= B |\n  | 1 | 2 |\n  [circle] {at=0,0 box=1x1}\n:::\n";

    /// Takes a thing to a point, and gives what the slide says then.
    fn after(
        text: &str,
        kind: &Kind,
        nth: usize,
        to: impl Fn(Scene<'_>) -> Point,
        command: bool,
    ) -> String {
        let mut deck = Deck::parse(text);
        let out = folio_print::layout_slide(&deck, 0, &Nothing, &[], None).unwrap();
        let old = deck.slide(0).unwrap().clone();
        let scene = Scene {
            slide: &old,
            layout: &out.slides[0],
            size: (960., 540.),
            guides: &NO_GUIDES,
        };
        let things = old.root.all();
        let id = things
            .iter()
            .filter(|thing| thing.kind == *kind)
            .nth(nth)
            .unwrap()
            .id;
        let start = scene.placed(id).unwrap().rect;
        let keys = Keys {
            command,
            ..Keys::default()
        };
        let moved = scene.moving(&[id], start, middle(start), to(scene), keys);
        drop(scene, deck.slide_mut(0).unwrap(), (id, start), &moved.drop);
        deck.text()
    }

    fn place(scene: Scene<'_>, words: &str) -> Rect {
        let things = scene.slide.root.all();
        let thing = things
            .iter()
            .find(|thing| thing.lines.first().is_some_and(|line| line.contains(words)));
        scene.placed(thing.unwrap().id).unwrap().room
    }

    #[test]
    fn a_drop_stays_where_it_is_or_joins_with_the_key_held_or_goes_around_cells() {
        // With the key held, on the right side of the other text it changes places with it.
        let right_of = |scene: Scene<'_>| {
            let room = place(scene, "Right");
            (right(room) - 4., middle(room).1)
        };
        let text = after(TWO, &Kind::Text, 0, right_of, true);
        assert!(
            text.contains("[row]\n  [text]\n    Right\n  [text] {width=40%}\n    Left\n"),
            "{text}"
        );
        // Without the key the same place is its own.
        let text = after(TWO, &Kind::Text, 0, right_of, false);
        assert!(text.contains("[text] {width=40% at="), "{text}");
        // Away from the lines of others it goes where the mouse is, and not in steps.
        let free = |to: f32| after(TWO, &Kind::Circle, 0, move |_| (to, 480.), false);
        let places = [700., 701.5, 703.].map(free);
        for (text, at) in places.iter().zip(["10.47,", "10.49,", "10.52,"]) {
            assert!(text.contains(&format!("[circle] {{at={at}")), "{text}");
        }
        // When the mouse leaves the slide, all of it lies beside the slide.
        let out = |scene: Scene<'_>| (scene.size.0 + 5., 200.);
        let text = after(TWO, &Kind::Text, 0, out, false);
        assert!(text.contains("[text] {width=40% at=16.25,"), "{text}");
        // A circle over a cell goes around it, and has no place of its own.
        let on_cell = |scene: Scene<'_>| {
            let table = place(scene, "= A");
            (right(table) - 20., bottom(table) - 8.)
        };
        let text = after(TWO, &Kind::Circle, 0, on_cell, false);
        assert!(text.contains("  [circle] {on=B2}\n"), "{text}");
    }

    #[test]
    fn the_boundary_of_two_in_a_row_moves_in_whole_parts() {
        let deck = Deck::parse(TWO);
        let out = folio_print::layout_slide(&deck, 0, &Nothing, &[], None).unwrap();
        let mut slide = deck.slide(0).unwrap().clone();
        let old = slide.clone();
        let scene = Scene {
            slide: &old,
            layout: &out.slides[0],
            size: (960., 540.),
            guides: &NO_GUIDES,
        };
        let left = old.root.things[1].things[0].id;
        let pair = scene.pair(left, true).unwrap();
        assert_eq!(scene.pair(left, false), None);
        let room = scene.placed(pair.row).unwrap().inner;
        let parts = scene
            .sharing(pair, room.left + (room.width - 24.) * 0.602)
            .unwrap();
        assert_eq!(parts, (60., 40.));
        share(&mut slide, pair, parts);
        assert_eq!(slide.text(), old.text().replace("40%", "60%"));
    }

    #[test]
    fn a_thing_keeps_the_gap_of_its_neighbours_and_a_line_follows_it() {
        let text = "::: slide\n[text] {at=1,1 box=2x1 name=a}\n  A\n[text] {at=4.4,1 box=2x1}\n  \
                    B\n[text] {at=10,1.1 box=2x1 name=c}\n  C\n[line] {at=a.bottom to=c.left}\n:::\n";
        // The gap is 1.4 squares, and 1.4 beside B is 7.8.
        let near = |_: Scene<'_>| (8.75 * 60., 1.6 * 60.);
        let moved = after(text, &Kind::Text, 2, near, false);
        assert!(moved.contains("[text] {at=7.8,"), "{moved}");
        assert!(moved.contains("{at=a.bottom to=c.left}"), "{moved}");
        // By itself the line lets go of both.
        let up = |scene: Scene<'_>| {
            let line = scene.slide.root.things.last().unwrap().id;
            let (x, y) = middle(scene.placed(line).unwrap().rect);
            (x, y + 60.)
        };
        let moved = after(text, &Kind::Line, 0, up, false);
        assert!(moved.contains("[line] {at=2,3 to=10,2.6}"), "{moved}");
    }
}
