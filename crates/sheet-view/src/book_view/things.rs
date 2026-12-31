//! What lies on the cells of a grid, on the screen: how it is painted, and how the pointer takes
//! it, moves it, sizes it and turns it.
use std::{collections::HashMap, rc::Rc, sync::Arc};

use folio_format::{Resources, Seen};
use folio_print::{Over, OverLook, OverPlace, Rect as Room, chart_over, paint_over, turned_room};
use gpui_kit::{prelude::*, *};
use sheet_core::over::{Lies, Point as At, lies, put, resized, snap};
use sheet_core::{Id, OnCells};
use sheet_format::Area;
use shell::{metrics, palette::Palette, panels::tools::TextField};
use slide_format::{Kind, Thing};

use super::{BookEvent, BookView, thing_crop::Cropping, thing_words::Writing};
use crate::{
    chart,
    frame::GridFrame,
    paint::Outline,
    shape::{Shape, Sort},
};

/// A pixel of a cell has this many points.
pub(super) const POINTS: f32 = 0.75;
/// Around the picture of one, for its border and the heads of a line, in points.
const AROUND: f32 = 12.;
/// The most pixels that the picture of one has.
const MOST: f32 = 12_000_000.;
const HANDLE: f32 = 8.;
/// How far above one the circle is that turns it.
const TURN: f64 = 22.;
/// As small as one can be made, in pixels.
const LEAST: f64 = 8.;
/// How near a line the pointer takes it.
const NEAR: f64 = 5.;

/// Without a package there are no pictures.
struct NoPictures;

impl Resources for NoPictures {
    fn asset(&self, _: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::ErrorKind::NotFound.into())
    }
}

/// What is chosen of the things on a grid.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chosen {
    pub id: Id,
    pub keys: Vec<i32>,
}

struct Painted {
    of: (Thing, Option<Seen>, (u32, u32), u32, bool),
    image: Option<Arc<RenderImage>>,
    /// Its left upper corner from the one of the thing, and its size, in pixels.
    from: (f32, f32),
    size: (f32, f32),
}

type Key = (Id, i32);

pub(super) struct Things {
    pub chosen: Option<Chosen>,
    pub writing: Option<Writing>,
    pub cropping: Option<Cropping>,
    /// The alt text of the picture that is chosen, in the Format panel.
    pub alt: Option<TextField>,
    pub resources: Rc<dyn Resources>,
    all: HashMap<Id, Rc<Vec<OnCells>>>,
    seen: HashMap<Key, Option<Seen>>,
    painted: HashMap<Key, Painted>,
    old: Vec<Arc<RenderImage>>,
}

impl Default for Things {
    fn default() -> Self {
        Self {
            chosen: None,
            writing: None,
            cropping: None,
            alt: None,
            resources: Rc::new(NoPictures),
            all: HashMap::new(),
            seen: HashMap::new(),
            painted: HashMap::new(),
            old: Vec::new(),
        }
    }
}

impl Things {
    /// The book is not as it was.
    pub fn forget(&mut self) {
        self.all.clear();
        self.seen.clear();
    }

    /// Pictures are read again.
    fn forget_painted(&mut self) {
        let painted = self.painted.drain();
        self.old.extend(painted.filter_map(|(_, one)| one.image));
    }
}

/// What the pointer has of a thing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Hold {
    Body,
    /// The sides that go with the pointer: -1 for the left or the top, 1 for the others.
    Side(i8, i8),
    /// An end of a line.
    Tip(usize),
    Turn,
}

pub(super) struct Held {
    pub id: Id,
    hold: Hold,
    /// Where the pointer took it, from the corner of the first cell.
    from: At,
    start: Vec<(i32, Lies)>,
    now: Vec<(i32, Lies)>,
    turned: Option<f32>,
    is_moved: bool,
    copies: bool,
    /// It was chosen already, so that a click writes in it.
    again: Option<(i32, bool)>,
    /// Charts that stand side by side go between others.
    gap: Option<Gap>,
}

/// Where a chart goes among those that stand side by side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Gap {
    /// The chart after it, or none after the last one.
    before: Option<i32>,
    /// The line that shows it.
    from: At,
    height: f64,
}

/// The gap that is nearest to the pointer.
fn gap_at(charts: &[(i32, [f64; 4])], at: At, zoom: f64) -> Option<Gap> {
    let bottom = |top: f64| {
        let row = charts.iter().filter(|(_, room)| room[1] == top);
        row.map(|(_, room)| room[3]).fold(top, f64::max)
    };
    let is_before =
        |room: &[f64; 4]| bottom(room[1]) < at.1 || room[1] <= at.1 && middle(*room).0 < at.0;
    let index = charts
        .iter()
        .take_while(|(_, room)| is_before(room))
        .count();
    let half = sheet_core::over::BETWEEN * zoom / 2.;
    let next = charts.get(index);
    let last = index.checked_sub(1).map(|last| charts[last].1);
    // At the end of a row the line is there, and not where the next one begins.
    let (x, room) = match (last, next) {
        (Some(last), next) if next.is_none_or(|(_, next)| next[1] > at.1) => (last[2] + half, last),
        (_, Some((_, next))) => (next[0] - half, *next),
        _ => return None,
    };
    Some(Gap {
        before: next.map(|(key, _)| *key),
        from: (x.max(1.), room[1]),
        height: room[3] - room[1],
    })
}

/// A part of the screen that shows a part of a grid, and where its first cell is or would be.
#[derive(Clone, Copy)]
pub(super) struct Pane {
    pub clip: Bounds<Pixels>,
    pub origin: At,
}

impl Pane {
    pub fn point(&self, at: Point<Pixels>) -> At {
        (
            f64::from(at.x) - self.origin.0,
            f64::from(at.y) - self.origin.1,
        )
    }

    /// From the corner of what it shows.
    pub fn in_clip(&self, at: At) -> Point<Pixels> {
        point(
            px((at.0 + self.origin.0) as f32) - self.clip.left(),
            px((at.1 + self.origin.1) as f32) - self.clip.top(),
        )
    }
}

/// The parts of a grid whose rows and columns stay, and the part that scrolls, which is the last.
pub(super) fn panes(frame: &GridFrame) -> Vec<Pane> {
    let (left, top) = (frame.numbers_right(), frame.letters_bottom());
    let body = frame.body();
    let end = frame.clip.bottom_right();
    let across = [
        (left, body.x, f64::from(left)),
        (body.x, end.x, f64::from(left) - frame.scroll),
    ];
    let down = [
        (top, body.y, f64::from(top)),
        (body.y, end.y, frame.top + frame.shape.letters),
    ];
    let mut panes = Vec::new();
    for (top, bottom, y) in down {
        for (left, right, x) in across {
            if right > left && bottom > top {
                panes.push(Pane {
                    clip: Bounds::from_corners(point(left, top), point(right, bottom)),
                    origin: (x, y),
                });
            }
        }
    }
    panes
}

pub(super) fn turned((x, y): At, (middle_x, middle_y): At, degrees: f64) -> At {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = (x - middle_x, y - middle_y);
    (middle_x + x * cos - y * sin, middle_y + x * sin + y * cos)
}

pub(super) fn middle([left, top, right, bottom]: [f64; 4]) -> At {
    ((left + right) / 2., (top + bottom) / 2.)
}

/// Where one takes it to change it.
fn handles(thing: &Thing, lies: Lies, sort: Sort) -> Vec<(Hold, At)> {
    if let Lies::Line(from, to) = lies {
        return vec![(Hold::Tip(0), from), (Hold::Tip(1), to)];
    }
    let room = lies.room();
    let [left, top, right, bottom] = room;
    let center = middle(room);
    let (across, down) = ([left, center.0, right], [top, center.1, bottom]);
    let mut handles = Vec::new();
    // The corners come last, which are over the others when there is little room.
    let sides = [-1i8, 0, 1];
    for is_corner in [false, true] {
        for x in sides {
            for y in sides {
                let is_long = match (x, y) {
                    (0, 0) => false,
                    (0, _) => right - left > 28.,
                    (_, 0) => bottom - top > 28.,
                    _ => true,
                };
                // Charts side by side begin where the one before ends.
                let is_free = sort != Sort::Charts || (x >= 0 && y >= 0);
                if (x != 0 && y != 0) == is_corner && is_long && is_free {
                    let at = (across[(x + 1) as usize], down[(y + 1) as usize]);
                    handles.push((Hold::Side(x, y), at));
                }
            }
        }
    }
    if can_turn(thing) {
        handles.push((Hold::Turn, (center.0, top - TURN)));
    }
    let degrees = f64::from(turn(thing));
    for (_, at) in &mut handles {
        *at = turned(*at, center, degrees);
    }
    handles
}

fn can_turn(thing: &Thing) -> bool {
    matches!(thing.kind, Kind::Text | Kind::Number | Kind::Picture(_))
}

pub(super) fn turn(thing: &Thing) -> f32 {
    Over::turn_of(thing)
}

/// How far a point is from a line.
fn from_line(at: At, from: At, to: At) -> f64 {
    let (x, y) = (to.0 - from.0, to.1 - from.1);
    let length = x * x + y * y;
    let along = ((at.0 - from.0) * x + (at.1 - from.1) * y) / length.max(1.);
    let along = along.clamp(0., 1.);
    (at.0 - from.0 - along * x).hypot(at.1 - from.1 - along * y)
}

fn is_over(thing: &Thing, lies: Lies, at: At) -> bool {
    if let Lies::Line(from, to) = lies {
        return from_line(at, from, to) <= NEAR;
    }
    let room = lies.room();
    let at = turned(at, middle(room), -f64::from(turn(thing)));
    (room[0]..=room[2]).contains(&at.0) && (room[1]..=room[3]).contains(&at.1)
}

pub(super) fn rgb_of(color: Hsla) -> [u8; 3] {
    let color = color.to_rgb();
    [color.r, color.g, color.b].map(|part| (part * 255.).round() as u8)
}

/// How somebody holds the keys while the pointer has something.
#[derive(Clone, Copy)]
struct Keys {
    exact: bool,
    straight: bool,
}

/// One with other sides, turned as it was: the sides that nobody took stay where they are.
fn sized(shape: &Shape, thing: &Thing, start: Lies, sides: (i8, i8), by: At, keys: Keys) -> Lies {
    let room = start.room();
    let degrees = f64::from(turn(thing));
    let by = turned(by, (0., 0.), -degrees);
    let [mut left, mut top, mut right, mut bottom] = room;
    match sides.0 {
        -1 => left += by.0,
        1 => right += by.0,
        _ => {}
    }
    match sides.1 {
        -1 => top += by.1,
        1 => bottom += by.1,
        _ => {}
    }
    if !keys.exact && degrees == 0. {
        let (x, y) = snap(
            shape.axes(),
            &match sides.0 {
                0 => vec![],
                side => vec![if side < 0 { left } else { right }],
            },
            &match sides.1 {
                0 => vec![],
                side => vec![if side < 0 { top } else { bottom }],
            },
        );
        match sides.0 {
            -1 => left += x,
            _ => right += x * f64::from(sides.0),
        }
        match sides.1 {
            -1 => top += y,
            _ => bottom += y * f64::from(sides.1),
        }
    }
    let (width, height) = (room[2] - room[0], room[3] - room[1]);
    let is_corner = sides.0 != 0 && sides.1 != 0;
    // A picture is not pulled out of shape by its corners.
    let keeps = is_corner && (keys.straight != matches!(thing.kind, Kind::Picture(_)));
    let (mut wide, mut high) = ((right - left).max(LEAST), (bottom - top).max(LEAST));
    if keeps {
        let scale = (wide / width).max(high / height);
        (wide, high) = (width * scale, height * scale);
    }
    if sides.0 < 0 {
        left = right - wide
    } else {
        right = left + wide
    }
    if sides.1 < 0 {
        top = bottom - high
    } else {
        bottom = top + high
    }
    // What is turned goes around another middle now, and the side that stays does stay.
    let was = middle(room);
    let now = middle([left, top, right, bottom]);
    let is = turned(now, was, degrees);
    Lies::Room((left, top), (right, bottom)).moved((is.0 - now.0, is.1 - now.1))
}

impl BookView {
    pub(crate) fn resources(&self) -> &dyn Resources {
        &*self.things.resources
    }

    /// Where the pictures are that lie on the cells.
    pub fn set_resources(&mut self, resources: Rc<dyn Resources>, cx: &mut Context<Self>) {
        self.things.resources = resources;
        self.things.forget_painted();
        cx.notify();
    }

    pub(super) fn things_of(&mut self, id: Id) -> Rc<Vec<OnCells>> {
        let all = self.things.all.entry(id);
        let all = Rc::clone(all.or_insert_with(|| Rc::new(self.book.things(id))));
        match self.sizes_now(id) {
            Some(sizes) => Rc::new(resized(&all, &sizes)),
            None => all,
        }
    }

    /// Of charts side by side, whose places follow from them, while the pointer has a side.
    fn sizes_now(&self, id: Id) -> Option<Vec<(i32, [f64; 2])>> {
        let held = self.held_on(id)?;
        let is_sized = matches!(held.hold, Hold::Side(..)) && held.is_moved && self.is_charts(id);
        let sizes = held.now.iter();
        is_sized.then(|| {
            sizes
                .map(|(key, lies)| (*key, self.size_of(lies)))
                .collect()
        })
    }

    /// As it is written.
    fn size_of(&self, lies: &Lies) -> [f64; 2] {
        let [left, top, right, bottom] = lies.room();
        [right - left, bottom - top].map(|side| (side / f64::from(self.zoom)).round().max(1.))
    }

    /// What the pointer has of the things of a section.
    fn held_on(&self, id: Id) -> Option<&Held> {
        match &self.drag {
            Some(super::Drag::Things(held)) if held.id == id => Some(held),
            _ => None,
        }
    }

    /// The room of a section of charts. It gets smaller only when the pointer lets go: else the
    /// page would move under it.
    pub(super) fn shape_of_charts(&mut self, id: Id) -> Rc<Shape> {
        let mut shape = Shape::of_charts(&self.things_of(id), id, f64::from(self.zoom));
        if let Some(last) = self.pane.shapes.get(&id)
            && self.held_on(id).is_some()
        {
            shape = shape.no_smaller(last);
        }
        let shape = Rc::new(shape);
        self.pane.shapes.insert(id, Rc::clone(&shape));
        shape
    }

    /// Those that were read when the page was placed.
    pub(super) fn read_things(&self, id: Id) -> &[OnCells] {
        self.things.all.get(&id).map_or(&[], |all| all)
    }

    pub(crate) fn chosen_things(&self) -> Option<&Chosen> {
        self.things.chosen.as_ref()
    }

    /// The things that are chosen, from the back to the front.
    pub(super) fn chosen_on(&self) -> Vec<&OnCells> {
        let Some(chosen) = &self.things.chosen else {
            return Vec::new();
        };
        let all = self.read_things(chosen.id).iter();
        all.filter(|on| chosen.keys.contains(&on.key)).collect()
    }

    pub(super) fn is_chosen(&self, id: Id, key: i32) -> bool {
        let chosen = self.things.chosen.as_ref();
        chosen.is_some_and(|chosen| chosen.id == id && chosen.keys.contains(&key))
    }

    pub(crate) fn choose_things(&mut self, id: Id, keys: Vec<i32>, cx: &mut Context<Self>) {
        self.things.chosen = (!keys.is_empty()).then_some(Chosen { id, keys });
        // What is done next is done on the same grid.
        if self
            .selected
            .as_ref()
            .is_none_or(|selected| selected.id != id)
        {
            self.selected = Some(super::Selected::cell(id, 1, 1));
            self.pane.reveal = false;
        }
        cx.emit(BookEvent::Selected);
        cx.notify();
    }

    /// After a change some may be gone.
    pub(super) fn keep_chosen(&mut self) {
        let Some(chosen) = self.things.chosen.take() else {
            return;
        };
        let all = self.things_of(chosen.id);
        let is_there = |key: &i32| all.iter().any(|on| on.key == *key);
        let keys: Vec<_> = chosen.keys.into_iter().filter(is_there).collect();
        self.things.chosen = (!keys.is_empty()).then_some(Chosen {
            id: chosen.id,
            keys,
        });
    }

    /// How many rows and columns the things of a grid lie on. While the pointer has one there are
    /// not fewer than before, as for charts side by side.
    pub(super) fn under_things(&mut self, id: Id, shape: &Shape) -> (u32, u32) {
        let things = self.things_of(id);
        let ends = things.iter().filter_map(|on| self.lies_now(shape, on));
        let least = self.held_on(id).map_or((0, 0), |_| shape.size());
        ends.fold(least, |(rows, columns), lies| {
            let [_, _, right, bottom] = lies.room();
            (
                rows.max(shape.rows.reach(bottom - 0.5)),
                columns.max(shape.columns.reach(right - 0.5)),
            )
        })
    }

    /// Where one is now, also while the pointer has it.
    pub(super) fn lies_now(&self, shape: &Shape, on: &OnCells) -> Option<Lies> {
        if let Some(held) = self.held_on(shape.id)
            && self.sizes_now(shape.id).is_none()
            && let Some((_, lies)) = held.now.iter().find(|(key, _)| *key == on.key)
        {
            return Some(*lies);
        }
        lies(shape.axes(), on, f64::from(self.zoom))
    }

    pub(super) fn seen_in(&mut self, id: Id, on: &OnCells) -> Option<Seen> {
        let seen = self.things.seen.entry((id, on.key));
        let read = || sheet_links::windows::on_cells(&self.book, &on.thing, chart::WRITER);
        seen.or_insert_with(read).clone()
    }

    /// One for who paints it, in points from its own left upper corner.
    pub(super) fn over(&mut self, id: Id, on: &OnCells, lies: Lies) -> Over {
        let [left, top, ..] = lies.room();
        let seen = self.seen_in(id, on);
        over(
            self.thing_now(id, on),
            seen,
            lies,
            (left, top),
            f64::from(self.zoom),
        )
    }

    /// As it is while the pointer turns it.
    fn thing_now(&self, id: Id, on: &OnCells) -> Thing {
        let mut thing = on.thing.clone();
        if let Some(held) = self.held_on(id)
            && held.now.iter().any(|(key, _)| *key == on.key)
            && let Some(degrees) = held.turned
        {
            set_turn(&mut thing, degrees);
        }
        thing
    }

    /// The things of a grid over its cells, in each part of it, and what one takes them by.
    pub(super) fn thing_layers(
        &mut self,
        frame: &GridFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(Point<Pixels>, Size<AvailableSpace>, AnyElement)> {
        let id = frame.id();
        let things = self.things_of(id);
        if self
            .things
            .chosen
            .as_ref()
            .is_none_or(|chosen| chosen.id == id)
        {
            self.check_cropping();
        }
        if things.is_empty() || frame.clip.size.height <= Pixels::ZERO {
            return Vec::new();
        }
        let placed: Vec<_> = things
            .iter()
            .filter_map(|on| Some((on, self.lies_now(&frame.shape, on)?)))
            .collect();
        let p = Palette::interface(cx);
        let mut layers = Vec::new();
        for (index, pane) in panes(frame).into_iter().enumerate() {
            let mut children: Vec<AnyElement> = Vec::new();
            for (on, lies) in &placed {
                if self.crops(id, on.key) {
                    let layer = self.cropping_layer(&frame.shape, &pane, index, window, cx);
                    children.extend(layer.into_iter().flatten());
                    continue;
                }
                let thing = self.thing_now(id, on);
                let room = around(&thing, *lies);
                let seen = Bounds::from_corners(
                    pane.in_clip((room[0], room[1])),
                    pane.in_clip((room[2], room[3])),
                )
                .dilate(px(AROUND / POINTS * self.zoom));
                if !seen.intersects(&Bounds::new(Point::default(), pane.clip.size)) {
                    continue;
                }
                let at = pane.in_clip((lies.room()[0], lies.room()[1]));
                children.push(self.thing_element(id, on, *lies, at, index, window, cx));
            }
            for (on, lies) in &placed {
                if self.is_chosen(id, on.key) && !self.crops(id, on.key) {
                    let thing = self.thing_now(id, on);
                    children.extend(self.marks_of(&thing, *lies, frame.shape.sort, &pane, p));
                }
            }
            if let Some(gap) = self.held_on(id).and_then(|held| held.gap) {
                let at = pane.in_clip(gap.from);
                children.push(
                    div()
                        .absolute()
                        .left(at.x - px(1.))
                        .top(at.y)
                        .w(px(2.))
                        .h(px(gap.height as f32))
                        .bg(p.accent)
                        .into_any_element(),
                );
            }
            if children.is_empty() {
                continue;
            }
            let layer = div()
                .relative()
                .size_full()
                .overflow_hidden()
                .children(children);
            layers.push((
                pane.clip.origin,
                pane.clip.size.into(),
                layer.into_any_element(),
            ));
        }
        for old in self.things.old.drain(..) {
            let _ = window.drop_image(old);
        }
        layers
    }

    pub(super) fn thing_element(
        &mut self,
        id: Id,
        on: &OnCells,
        lies: Lies,
        at: Point<Pixels>,
        pane: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let over = self.over(id, on, lies);
        let [left, top, right, bottom] = lies.room();
        let size = size(px((right - left) as f32), px((bottom - top) as f32));
        if let Some(chart) = chart_over(&over) {
            let p = Palette::interface(cx);
            return self.chart_on_cells((id, on.key, pane), &over.thing, chart, at, size, p);
        }
        let has_words = !self.is_writing(id, on.key);
        let Some((image, from, size)) = self.painted(id, on.key, over, has_words, window, cx)
        else {
            return div().into_any_element();
        };
        img(ImageSource::Render(image))
            .absolute()
            .left(at.x + px(from.0))
            .top(at.y + px(from.1))
            .w(px(size.0))
            .h(px(size.1))
            .into_any_element()
    }

    fn chart_on_cells(
        &self,
        (id, key, pane): (Id, i32, usize),
        thing: &Thing,
        chart: &folio_format::Chart,
        at: Point<Pixels>,
        size: Size<Pixels>,
        p: Palette,
    ) -> AnyElement {
        let color = |[r, g, b]: [u8; 3]| -> Hsla { rgb(u32::from_be_bytes([0, r, g, b])).into() };
        let ground = match thing.attributes.get("fill") {
            Some("none") => None,
            Some(_) => thing
                .attributes
                .color("fill", folio_format::ACCENT)
                .map(color),
            None => Some(p.paper),
        };
        let border = match thing.attributes.border() {
            None => Some((px(1.), p.border)),
            Some(line) => line.map(|line| {
                let width = px(line.style.width() / POINTS * self.zoom).max(px(1.));
                let ink = line.color.map(|ink| ink.rgb());
                (width, ink.map_or(p.document_ink, color))
            }),
        };
        let pad = px(10. * self.zoom)
            .min(size.width / 8.)
            .min(size.height / 8.);
        let inner = gpui_kit::size(size.width - pad * 2., size.height - pad * 2.);
        div()
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(size.width)
            .h(size.height)
            .overflow_hidden()
            .p(pad)
            .font_family(super::FAMILY)
            .children(ground.map(|ground| div().absolute().inset_0().bg(ground)))
            .child(chart::chart(
                ElementId::NamedInteger(format!("on-cells-{id}-{pane}").into(), key as u64),
                Rc::new(chart.clone()),
                inner,
                self.zoom,
                p,
            ))
            .children(border.map(|(width, color)| {
                let frame = div().absolute().inset_0().border_color(color);
                frame.border(width)
            }))
            // While it is held it does not say its numbers.
            .children(
                self.drag
                    .is_some()
                    .then(|| div().absolute().inset_0().occlude()),
            )
            .into_any_element()
    }

    /// The colours of a thing on the page. Its words can be read on what fills it, as in a cell.
    pub(super) fn over_look(&self, thing: &Thing, p: Palette) -> OverLook {
        let fill = thing.attributes.color("fill", folio_format::ACCENT);
        let fill = fill.map(|[r, g, b]| rgb(u32::from_be_bytes([0, r, g, b])).into());
        OverLook {
            ink: rgb_of(self.painter.text_color(None, fill)),
            paper: rgb_of(p.paper),
            border: rgb_of(p.border),
            // On dark paper it is lighter, to be seen as well.
            accent: match p.dark {
                true => folio_format::ACCENT.map(|part| part + (255 - part) / 5 * 2),
                false => folio_format::ACCENT,
            },
            ..OverLook::PAPER
        }
    }

    /// The picture of one, where it is from its corner, and how large.
    fn painted(
        &mut self,
        id: Id,
        key: i32,
        over: Over,
        has_words: bool,
        window: &Window,
        cx: &App,
    ) -> Option<(Arc<RenderImage>, (f32, f32), (f32, f32))> {
        let p = Palette::interface(cx);
        let look = self.over_look(&over.thing, p);
        let room = over.place.rect();
        let room = turned_room(room, turn(&over.thing));
        // What is as large as it was keeps its picture, wherever it goes.
        let steps = |size: f32| (size * 8.).round() as u32;
        let size = (steps(room.width), steps(room.height));
        let screen = window.scale_factor();
        let scale = self.zoom / POINTS * screen;
        let colors = [look.ink, look.paper, look.border].concat();
        let seed = colors.iter().fold(scale.to_bits(), |seed, part| {
            seed.wrapping_mul(31).wrapping_add(u32::from(*part))
        });
        let of = (over.thing.clone(), over.seen.clone(), size, seed, has_words);
        let is_line = matches!(over.place, OverPlace::Line(_));
        if let Some(there) = self.things.painted.get(&(id, key))
            && there.of == of
            // A line of the same size can go the other way.
            && !is_line
        {
            return Some((there.image.clone()?, there.from, there.size));
        }
        let (width, height) = (room.width + 2. * AROUND, room.height + 2. * AROUND);
        let scale = scale.min((MOST / (width * height)).sqrt());
        let moved = Over {
            place: over.place.moved((AROUND - room.left, AROUND - room.top)),
            ..over
        };
        let resources = &*self.things.resources;
        let pixels = paint_over(&moved, (width, height), scale, &look, resources, has_words);
        let image = pixels.ok().map(|mut pixels| {
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Arc::new(RenderImage::new([image::Frame::new(pixels)]))
        });
        let on_screen = |points: f32| points / POINTS * self.zoom;
        let painted = Painted {
            of,
            image: image.clone(),
            from: (on_screen(room.left - AROUND), on_screen(room.top - AROUND)),
            size: (on_screen(width), on_screen(height)),
        };
        let (from, size) = (painted.from, painted.size);
        let old = self.things.painted.insert((id, key), painted);
        self.things.old.extend(old.and_then(|old| old.image));
        Some((image?, from, size))
    }

    /// The line around a chosen one, and what one takes to change it.
    fn marks_of(
        &self,
        thing: &Thing,
        lies: Lies,
        sort: Sort,
        pane: &Pane,
        p: Palette,
    ) -> Vec<AnyElement> {
        let mut marks = Vec::new();
        let degrees = turn(thing);
        if !lies.is_line() {
            let [left, top, right, bottom] = lies.room();
            let at = pane.in_clip((left, top));
            let frame = |bounds: Bounds<Pixels>| {
                div()
                    .absolute()
                    .left(bounds.left())
                    .top(bounds.top())
                    .w(bounds.size.width)
                    .h(bounds.size.height)
                    .border_1()
                    .border_color(p.accent)
            };
            let bounds = Bounds::new(
                at,
                size(px((right - left) as f32), px((bottom - top) as f32)),
            );
            if degrees == 0. {
                // Around charts side by side there is no room for it at the left and the top.
                let out = px(if sort == Sort::Charts { 0. } else { 1. });
                marks.push(frame(bounds.dilate(out)).into_any_element());
            } else {
                let middle = middle(lies.room());
                let corners = [(left, top), (right, top), (right, bottom), (left, bottom)];
                let corners = corners.map(|at| turned(at, middle, f64::from(degrees)));
                let points = corners.map(|at| pane.in_clip(at));
                let color = p.accent;
                let around = canvas(
                    |bounds, _, _| bounds.origin,
                    move |_, origin, window, _| {
                        let mut path = PathBuilder::stroke(px(1.));
                        path.move_to(origin + points[0]);
                        for at in &points[1..] {
                            path.line_to(origin + *at);
                        }
                        path.close();
                        if let Ok(path) = path.build() {
                            window.paint_path(path, color);
                        }
                    },
                );
                marks.push(around.absolute().inset_0().into_any_element());
            }
        }
        let chosen = self.things.chosen.as_ref();
        let is_busy = matches!(&self.drag, Some(super::Drag::Things(held)) if held.is_moved);
        if chosen.is_none_or(|chosen| chosen.keys.len() > 1) || is_busy {
            return marks;
        }
        for (hold, at) in handles(thing, lies, sort) {
            let half = px(if hold == Hold::Turn { 5. } else { HANDLE / 2. });
            let at = pane.in_clip(at);
            marks.push(
                div()
                    .absolute()
                    .left(at.x - half)
                    .top(at.y - half)
                    .size(half * 2.)
                    .rounded(match hold {
                        Hold::Turn | Hold::Tip(_) => metrics::RADIUS_FULL,
                        _ => px(1.5),
                    })
                    .bg(p.paper)
                    .border_1()
                    .border_color(p.accent)
                    .into_any_element(),
            );
        }
        marks
    }

    /// The cells that a chosen chart shows are marked on their grid.
    pub(super) fn chart_outlines(&self, id: Id, cx: &App) -> Vec<Outline> {
        let [on] = self.chosen_on()[..] else {
            return Vec::new();
        };
        let Some(window) = on.thing.window() else {
            return Vec::new();
        };
        let words = window
            .words
            .iter()
            .chain(window.series.iter().flat_map(|series| &series.words));
        let named = words.filter_map(|(name, value)| match name.as_str() {
            "labels" | "names" | "x" => value.clone(),
            _ => None,
        });
        let series = window.series.iter().map(|series| series.from.clone());
        let places = [window.from.clone()].into_iter().chain(series).chain(named);
        let dark = Palette::interface(cx).dark;
        let mut outlines: Vec<Outline> = Vec::new();
        for place in places.filter(|place| !place.is_empty()) {
            if let Ok((of, Some(Area::Cells(cells)))) = self.book.place_of(&place)
                && of == id
                && outlines.iter().all(|there| there.cells != cells)
            {
                outlines.push(Outline {
                    cells,
                    color: super::typing::color(outlines.len(), dark),
                    filled: true,
                    dashed: false,
                });
            }
        }
        outlines
    }

    // The pointer ------------------------------------------------------------

    /// The part of a grid that is here, if things can lie there.
    fn pane_at(&self, at: Point<Pixels>) -> Option<(Rc<GridFrame>, Pane)> {
        let mut frames = self.pane.frame.with_things();
        let frame = frames.find(|frame| frame.clip.contains(&at))?;
        let pane = panes(frame)
            .into_iter()
            .find(|pane| pane.clip.contains(&at))?;
        Some((Rc::clone(frame), pane))
    }

    /// The part of its grid that something in the hand of the pointer is seen in.
    pub(super) fn pane_of(&self, id: Id, at: Point<Pixels>) -> Option<(Rc<GridFrame>, Pane)> {
        let mut frames = self.pane.frame.with_things();
        let frame = Rc::clone(frames.find(|frame| frame.id() == id)?);
        let panes = panes(&frame);
        let here = panes.iter().find(|pane| pane.clip.contains(&at));
        let pane = *here.or(panes.last())?;
        Some((frame, pane))
    }

    /// What is under the pointer, and how it would take it.
    pub(super) fn thing_at(&self, at: Point<Pixels>) -> Option<(Id, i32, Hold)> {
        let (frame, pane) = self.pane_at(at)?;
        let id = frame.id();
        let here = pane.point(at);
        if let [on] = self.chosen_on()[..]
            && self.is_chosen(id, on.key)
            && let Some(lies) = self.lies_now(&frame.shape, on)
        {
            let handles = handles(&on.thing, lies, frame.shape.sort);
            let near = |(_, (x, y)): &&(Hold, At)| {
                let reach = f64::from(HANDLE) * 0.75 + 1.;
                (x - here.0).abs() <= reach && (y - here.1).abs() <= reach
            };
            if let Some((hold, _)) = handles.iter().rev().find(near) {
                return Some((id, on.key, *hold));
            }
        }
        let mut things = self.read_things(id).iter().rev();
        let on = things.find(|on| {
            let lies = self.lies_now(&frame.shape, on);
            lies.is_some_and(|lies| is_over(&on.thing, lies, here))
        })?;
        Some((id, on.key, Hold::Body))
    }

    /// Whether the press was for a thing.
    pub(super) fn press_thing(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.can_pick(cx) || self.brush != super::Brush::Down {
            return false;
        }
        if self.press_crop(event.position, cx) {
            window.prevent_default();
            return true;
        }
        let Some((id, key, hold)) = self.thing_at(event.position) else {
            self.finish_words(window, cx);
            self.let_go_of_things(cx);
            return false;
        };
        window.prevent_default();
        if self.typing.is_some() && !self.commit(window, cx) {
            return true;
        }
        self.leave_texts(window, cx);
        if self.is_writing(id, key) && hold == Hold::Body {
            return true;
        }
        self.finish_words(window, cx);
        self.focus_view(window, cx);
        let is_chosen = self.is_chosen(id, key);
        let mut keys = match &self.things.chosen {
            Some(chosen) if chosen.id == id => chosen.keys.clone(),
            _ => Vec::new(),
        };
        let adds = event.modifiers.shift || event.modifiers.secondary(cx);
        if event.button == MouseButton::Right {
            if !is_chosen {
                self.choose_things(id, vec![key], cx);
            }
            self.thing_menu(event.position, window, cx);
            return true;
        }
        if event.button != MouseButton::Left {
            return true;
        }
        if !is_chosen {
            keys.retain(|_| adds);
            keys.push(key);
            self.choose_things(id, keys, cx);
        }
        if event.click_count == 2 && hold == Hold::Body {
            self.open_thing(window, cx);
            return true;
        }
        let Some((frame, pane)) = self.pane_of(id, event.position) else {
            return true;
        };
        let start: Vec<_> = self
            .chosen_on()
            .into_iter()
            .filter_map(|on| Some((on.key, self.lies_now(&frame.shape, on)?)))
            .collect();
        self.drag = Some(super::Drag::Things(Held {
            id,
            hold,
            from: pane.point(event.position),
            now: start.clone(),
            start,
            turned: None,
            is_moved: false,
            copies: event.modifiers.alt,
            again: is_chosen.then_some((key, adds)),
            gap: None,
        }));
        cx.notify();
        true
    }

    pub(super) fn let_go_of_things(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.things.chosen.take().is_some();
        if had {
            cx.emit(BookEvent::Selected);
            cx.notify();
        }
        had
    }

    pub(super) fn drag_things(
        &self,
        held: &mut Held,
        at: Point<Pixels>,
        window: &Window,
        cx: &App,
    ) {
        let Some((frame, pane)) = self.pane_of(held.id, at) else {
            return;
        };
        let shape = &frame.shape;
        let modifiers = window.modifiers();
        let keys = Keys {
            // Charts side by side have no cells to stand on.
            exact: modifiers.secondary(cx) || shape.sort == Sort::Charts,
            straight: modifiers.shift,
        };
        let here = pane.point(at);
        let mut by = (here.0 - held.from.0, here.1 - held.from.1);
        if !held.is_moved && by.0.hypot(by.1) < 3. {
            return;
        }
        held.is_moved = true;
        held.copies = modifiers.alt && held.hold == Hold::Body;
        match held.hold {
            Hold::Body => {
                if keys.straight {
                    match by.0.abs() > by.1.abs() {
                        true => by.1 = 0.,
                        false => by.0 = 0.,
                    }
                }
                let rooms = held.start.iter().map(|(_, lies)| lies.moved(by).room());
                let all = rooms.reduce(|a, b| {
                    [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ]
                });
                let Some([left, top, right, bottom]) = all else {
                    return;
                };
                if !keys.exact {
                    let (x, y) = snap(shape.axes(), &[left, right], &[top, bottom]);
                    if by.0 != 0. {
                        by.0 += x;
                    }
                    if by.1 != 0. {
                        by.1 += y;
                    }
                }
                // Nothing goes over the first cell.
                let was = (left - (here.0 - held.from.0), top - (here.1 - held.from.1));
                if !keys.straight {
                    by = (by.0.max(-was.0), by.1.max(-was.1));
                }
                let moved = held.start.iter();
                held.now = moved.map(|(key, lies)| (*key, lies.moved(by))).collect();
                if shape.sort == Sort::Charts {
                    let zoom = f64::from(self.zoom);
                    let charts = self.read_things(held.id).iter();
                    let charts: Vec<_> = charts
                        .filter_map(|on| Some((on.key, lies(shape.axes(), on, zoom)?.room())))
                        .collect();
                    held.gap = gap_at(&charts, here, zoom);
                }
            }
            Hold::Tip(tip) => {
                for ((_, now), (_, start)) in held.now.iter_mut().zip(&held.start) {
                    let mut ends = start.ends();
                    let other = ends[1 - tip];
                    let mut end = (ends[tip].0 + by.0, ends[tip].1 + by.1);
                    if !keys.exact {
                        let (x, y) = snap(shape.axes(), &[end.0], &[end.1]);
                        end = (end.0 + x, end.1 + y);
                    }
                    if keys.straight {
                        let (x, y) = ((end.0 - other.0).abs(), (end.1 - other.1).abs());
                        match x > y {
                            true => end.1 = other.1,
                            false => end.0 = other.0,
                        }
                    }
                    ends[tip] = (end.0.max(0.), end.1.max(0.));
                    *now = Lies::Line(ends[0], ends[1]);
                }
            }
            Hold::Side(x, y) => {
                let things = self.read_things(held.id);
                for ((key, now), (_, start)) in held.now.iter_mut().zip(&held.start) {
                    if let Some(on) = things.iter().find(|on| on.key == *key) {
                        *now = sized(shape, &on.thing, *start, (x, y), by, keys);
                    }
                }
            }
            Hold::Turn => {
                let Some((_, lies)) = held.start.first() else {
                    return;
                };
                let center = middle(lies.room());
                let degrees = (here.0 - center.0).atan2(center.1 - here.1).to_degrees();
                let step = if keys.exact { 1. } else { 15. };
                held.turned = Some(((degrees / step).round() * step).rem_euclid(360.) as f32);
            }
        }
    }

    pub(super) fn drop_things(&mut self, held: Held, window: &mut Window, cx: &mut Context<Self>) {
        let id = held.id;
        if !held.is_moved {
            match held.again.filter(|_| held.hold == Hold::Body) {
                Some((key, true)) => {
                    let mut keys = self
                        .chosen_things()
                        .map_or(vec![], |chosen| chosen.keys.clone());
                    keys.retain(|there| *there != key);
                    self.choose_things(id, keys, cx);
                }
                Some(_) => self.click_thing(window, cx),
                None => {}
            }
            return;
        }
        let Some(shape) = self.pane.shapes.get(&id).cloned() else {
            return;
        };
        if shape.sort == Sort::Charts {
            return self.drop_charts(held, cx);
        }
        let zoom = f64::from(self.zoom);
        let step = match (held.copies, held.hold) {
            (true, _) => "step-duplicate",
            (_, Hold::Body) => "step-move",
            (_, Hold::Turn) => "step-turn",
            _ => "step-resize",
        };
        let changed = held.now.iter().zip(&held.start);
        let changed: Vec<_> = changed
            .filter(|(now, start)| now != start || held.turned.is_some())
            .map(|(now, _)| *now)
            .collect();
        let done = self.edit(step, cx, |book| {
            let mut keys = Vec::new();
            for (key, lies) in &changed {
                let mut thing = book.thing(id, *key).ok_or("it is not there")?;
                match held.turned {
                    Some(degrees) => set_turn(&mut thing, degrees),
                    None => put(shape.axes(), &mut thing, *lies, zoom),
                }
                keys.push(match held.copies {
                    true => book.add_thing(id, thing)?,
                    false => {
                        book.set_thing(id, *key, thing)?;
                        *key
                    }
                });
            }
            Ok(keys)
        });
        if let Some(keys) = done.filter(|_| held.copies) {
            self.choose_things(id, keys, cx);
        }
    }

    /// Charts that stand side by side have an order and a size, and no other place.
    fn drop_charts(&mut self, held: Held, cx: &mut Context<Self>) {
        let id = held.id;
        let keys: Vec<i32> = held.start.iter().map(|(key, _)| *key).collect();
        if let Some(gap) = held.gap {
            self.move_charts(id, keys, gap.before, held.copies, cx);
            return;
        }
        let sizes = |all: &[(i32, Lies)]| -> Vec<_> {
            all.iter().map(|(_, lies)| self.size_of(lies)).collect()
        };
        let (now, start) = (sizes(&held.now), sizes(&held.start));
        self.edit("step-resize", cx, |book| {
            for ((key, now), start) in keys.iter().zip(now).zip(start) {
                let mut thing = book.thing(id, *key).ok_or("it is not there")?;
                for ((name, now), was) in ["width", "height"].iter().zip(now).zip(start) {
                    if now != was {
                        thing.attributes.set(name, Some(&now.to_string()));
                    }
                }
                book.set_thing(id, *key, thing)?;
            }
            Ok(())
        });
    }

    /// Puts charts before another one of their section, or after all.
    fn move_charts(
        &mut self,
        id: Id,
        keys: Vec<i32>,
        before: Option<i32>,
        copies: bool,
        cx: &mut Context<Self>,
    ) {
        let order: Vec<i32> = self.read_things(id).iter().map(|on| on.key).collect();
        let at = before.and_then(|key| order.iter().position(|there| *there == key));
        let after = &order[at.unwrap_or(order.len())..];
        // One does not go before itself.
        let before = after
            .iter()
            .copied()
            .find(|key| copies || !keys.contains(key));
        if copies {
            let new = self.edit("step-duplicate", cx, |book| {
                let mut new = Vec::new();
                for key in &keys {
                    let thing = book.thing(id, *key).ok_or("it is not there")?;
                    new.push(book.add_thing(id, thing)?);
                }
                book.move_things(id, &new, before)?;
                Ok(new)
            });
            if let Some(new) = new {
                self.choose_things(id, new, cx);
            }
            return;
        }
        let (moved, mut now): (Vec<i32>, Vec<i32>) =
            order.iter().partition(|key| keys.contains(key));
        let at = before.and_then(|key| now.iter().position(|there| *there == key));
        let at = at.unwrap_or(now.len());
        now.splice(at..at, moved);
        if now != order {
            self.edit("step-move", cx, |book| book.move_things(id, &keys, before));
        }
    }

    pub(super) fn thing_cursor(&self) -> Option<CursorStyle> {
        let of = |id: Id, key: i32, hold: Hold| {
            let degrees = self.read_things(id).iter().find(|on| on.key == key);
            let degrees = degrees.map_or(0., |on| turn(&on.thing));
            match hold {
                Hold::Body => CursorStyle::OpenHand,
                Hold::Tip(_) => CursorStyle::Crosshair,
                Hold::Turn => CursorStyle::PointingHand,
                Hold::Side(x, y) => {
                    // The way of the side as it is seen, in eighths of a circle.
                    let way = f32::from(x).atan2(-f32::from(y)).to_degrees() + degrees;
                    match (way / 45.).round().rem_euclid(4.) as u32 {
                        0 => CursorStyle::ResizeUpDown,
                        1 => CursorStyle::ResizeUpRightDownLeft,
                        2 => CursorStyle::ResizeLeftRight,
                        _ => CursorStyle::ResizeUpLeftDownRight,
                    }
                }
            }
        };
        if let Some(super::Drag::Things(held)) = &self.drag {
            let (key, _) = held.start.first()?;
            return Some(match held.hold {
                Hold::Body if held.is_moved => CursorStyle::ClosedHand,
                hold => of(held.id, *key, hold),
            });
        }
        if self.is_cropping() && self.popup.is_none() {
            return self.crop_cursor();
        }
        if self.drag.is_some() || self.popup.is_some() {
            return None;
        }
        let (id, key, hold) = self.thing_at(self.pointer?)?;
        Some(of(id, key, hold))
    }

    /// Moves what is chosen by so many pixels of the sheet.
    pub(super) fn nudge_things(&mut self, by: (f64, f64), cx: &mut Context<Self>) {
        let Some(chosen) = self.things.chosen.clone() else {
            return;
        };
        let Some(shape) = self.pane.shapes.get(&chosen.id).cloned() else {
            return;
        };
        if shape.sort == Sort::Charts {
            let order: Vec<i32> = self
                .read_things(chosen.id)
                .iter()
                .map(|on| on.key)
                .collect();
            let is_chosen = |key: &i32| chosen.keys.contains(key);
            let (Some(first), Some(last)) = (
                order.iter().position(is_chosen),
                order.iter().rposition(is_chosen),
            ) else {
                return;
            };
            let before = match by.0 + by.1 < 0. {
                true => order.get(first.saturating_sub(1)),
                false => order.get(last + 2),
            };
            return self.move_charts(chosen.id, chosen.keys, before.copied(), false, cx);
        }
        let zoom = f64::from(self.zoom);
        let places: Vec<_> = self
            .chosen_on()
            .into_iter()
            .filter_map(|on| Some((on.key, lies(shape.axes(), on, zoom)?)))
            .collect();
        let least = |of: fn([f64; 4]) -> f64| {
            let sides = places.iter().map(|(_, lies)| of(lies.room()));
            sides.fold(f64::INFINITY, f64::min)
        };
        let by = (
            (by.0 * zoom).max(-least(|room| room[0])),
            (by.1 * zoom).max(-least(|room| room[1])),
        );
        if by == (0., 0.) {
            return;
        }
        self.edit_on("step-move", cx, |book| {
            for (key, lies) in &places {
                let mut thing = book.thing(chosen.id, *key).ok_or("it is not there")?;
                put(shape.axes(), &mut thing, lies.moved(by), zoom);
                book.set_thing(chosen.id, *key, thing)?;
            }
            Ok(())
        });
    }
}

/// One for who paints it, in points from this place.
pub(super) fn over(thing: Thing, seen: Option<Seen>, lies: Lies, corner: At, zoom: f64) -> Over {
    let points = |at: At| {
        let part = |at: f64, from: f64| ((at - from) / zoom) as f32 * POINTS;
        (part(at.0, corner.0), part(at.1, corner.1))
    };
    let [from, to] = lies.ends().map(points);
    Over {
        thing,
        place: match lies.is_line() {
            true => OverPlace::Line([from, to]),
            false => OverPlace::Room(Room {
                left: from.0,
                top: from.1,
                width: to.0 - from.0,
                height: to.1 - from.1,
            }),
        },
        seen,
    }
}

fn set_turn(thing: &mut Thing, degrees: f32) {
    let degrees = degrees.round();
    match degrees == 0. || degrees == 360. {
        true => thing.attributes.remove("turn"),
        false => thing.attributes.set("turn", Some(&degrees.to_string())),
    }
}

/// The room that one takes once it is turned.
fn around(thing: &Thing, lies: Lies) -> [f64; 4] {
    let [left, top, right, bottom] = lies.room();
    let room = Room {
        left: left as f32,
        top: top as f32,
        width: (right - left) as f32,
        height: (bottom - top) as f32,
    };
    let room = turned_room(room, turn(thing));
    [
        f64::from(room.left),
        f64::from(room.top),
        f64::from(room.left + room.width),
        f64::from(room.top + room.height),
    ]
}
