//! The slide that somebody works on: the mouse and the keys, and what is drawn over it.

use std::{rc::Rc, sync::Arc};

use fluent_bundle::FluentArgs;
use folio_editor::command::{Copy as CopyIt, Cut, Paste};
use folio_format::{LineStyle, Pattern};
use folio_print::{Rect, SlideLayout};
use gpui_kit::{
    component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};
use slide_format::{Deck, Id, Kind, Side, Slide, Thing};

use super::{
    Slides,
    cells::{self, Cells},
    commands::Drawn,
    format::Number,
    hand::{self, Drop, Keys, Moved, Pair, Scene, Sides, holds, right},
    surface::Reveal,
    write::Caret,
};
use crate::{
    chrome::{icon, tooltip},
    commands::Command,
    document_view::DocumentView,
    l10n::{tr, tr_args},
    metrics,
    palette::{CommandFamily, Palette},
    ui_assets::regular,
};

/// How far the mouse goes before it takes something along.
const TAKES: f32 = 4.;
pub(super) const RIM: f32 = 5.;
const HANDLE: f32 = 9.;
/// How near the mouse takes the edge of a column.
const EDGE: f32 = 4.;
/// How far above a thing the handle is that turns it, and how large.
const TURNS: f32 = 26.;
const TURNER: f32 = 20.;

/// Where a slide is in the window, and how large. All that is drawn over it is placed by this.
#[derive(Clone, Copy)]
pub(super) struct Sheet {
    pub page: Bounds<Pixels>,
    pub zoom: f32,
    pub room: Bounds<Pixels>,
}

impl Sheet {
    /// Where a room of the slide is in the window.
    pub fn on_screen(self, rect: Rect) -> Bounds<Pixels> {
        Bounds::new(
            self.at((rect.left, rect.top)),
            size(px(rect.width * self.zoom), px(rect.height * self.zoom)),
        )
    }

    fn at(self, (x, y): hand::Point) -> Point<Pixels> {
        self.page.origin + point(px(x * self.zoom), px(y * self.zoom))
    }

    fn point(self, position: Point<Pixels>) -> hand::Point {
        let at = position - self.page.origin;
        (f32::from(at.x) / self.zoom, f32::from(at.y) / self.zoom)
    }

    /// An element that stands over a room of the slide.
    pub fn place(self, rect: Rect) -> Div {
        let bounds = self.on_screen(rect);
        div()
            .absolute()
            .left(bounds.left() - self.room.left())
            .top(bounds.top() - self.room.top())
            .w(bounds.size.width)
            .h(bounds.size.height)
    }

    fn outline(self, rect: Rect, color: Hsla) -> Div {
        self.place(rect)
            .border(metrics::LINE)
            .border_color(color)
            .rounded(metrics::S3)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    /// `again` when it was chosen already: a click writes in it.
    Move {
        leaf: Id,
        again: bool,
        /// Its whole group was chosen already: a click chooses only this one of it.
        alone: bool,
    },
    Size(Sides),
    Share(Pair),
    /// Cells of the chosen table: a click writes in one, and a drag chooses several.
    Cells,
    /// The edge after a column of the chosen table.
    Column(usize),
    /// The end of the arrow of a note.
    Point,
    /// An end of a line: the first, or the last.
    End {
        is_last: bool,
    },
    /// What turns the thing.
    Turn,
    /// Something new is drawn.
    Draw(Drawn),
    /// A frame that is drawn over the slide and chooses what it touches. A click that draws
    /// none is for what is under it.
    Frame {
        under: Option<Id>,
    },
}

/// What the mouse has hold of.
pub(super) struct Hold {
    grip: Grip,
    /// What it has, and the room that each had.
    things: Vec<(Id, Rect)>,
    /// What was chosen before, and stays so.
    kept: Vec<Id>,
    /// The key was held that chooses more than one.
    adds: bool,
    from: hand::Point,
    to: hand::Point,
    /// Where the mouse is in the window.
    mouse: Point<Pixels>,
    start: Rect,
    is_moved: bool,
    keys: Keys,
    /// The slide as it was, where everything is measured.
    slide: Slide,
    layout: Rc<SlideLayout>,
    size: (f32, f32),
    guides: hand::Lines,
    moved: Option<Moved>,
    parts: Option<(f32, f32)>,
    /// The presentation as it would be, while a side is pulled.
    preview: Option<Deck>,
    /// The picture that it was taken from, and what that shows.
    image: Option<(Arc<RenderImage>, Rect)>,
    /// The colour of the presentation.
    accent: [u8; 3],
    /// The other slide that the mouse is on with it.
    over: Option<Over>,
}

/// Another slide, as it is with the things that somebody brings.
struct Over {
    index: usize,
    slide: Slide,
    layout: Rc<SlideLayout>,
    things: Vec<(Id, Rect)>,
}

impl Hold {
    pub fn is_moved(&self) -> bool {
        self.is_moved
    }

    /// What it has stays where it was, and a copy goes with the mouse.
    pub fn copies(&self) -> bool {
        self.keys.copies && self.over.is_none()
    }

    /// The things that are off the page, in the hand.
    pub fn lifted(&self) -> Vec<Id> {
        if !self.is_moved || !matches!(self.grip, Grip::Move { .. }) {
            return Vec::new();
        }
        let mut ids: Vec<_> = self.things.iter().map(|(id, _)| *id).collect();
        if self.preview.is_some() {
            // A line between two things is on the page, where it follows them.
            let followers = self.scene().followers(&ids);
            ids.retain(|id| !followers.contains(id));
        }
        ids
    }

    pub fn preview(&self) -> Option<&Deck> {
        self.preview.as_ref()
    }

    pub fn slide_id(&self) -> Id {
        self.slide.root.id
    }

    pub fn held(&self) -> impl Iterator<Item = Id> {
        self.things.iter().map(|(id, _)| *id)
    }

    /// The other slide that it is over.
    pub fn over_slide(&self) -> Option<usize> {
        self.over.as_ref().map(|over| over.index)
    }

    /// What is shown of it is made again with the next movement.
    pub fn forget_preview(&mut self) {
        self.preview = None;
        self.parts = None;
    }

    /// Without another movement it goes nowhere.
    pub fn forget_over(&mut self) {
        self.over = None;
        self.moved = None;
    }

    fn scene(&self) -> Scene<'_> {
        Scene {
            slide: &self.slide,
            layout: &self.layout,
            size: self.size,
            guides: &self.guides,
        }
    }

    /// The slide that a drop goes to, and what is dropped there.
    fn target(&self) -> (Scene<'_>, &[(Id, Rect)]) {
        match &self.over {
            Some(over) => {
                let scene = Scene {
                    slide: &over.slide,
                    layout: &over.layout,
                    size: self.size,
                    guides: &self.guides,
                };
                (scene, &over.things)
            }
            None => (self.scene(), &self.things),
        }
    }

    /// Whether ⌘, or Ctrl, does anything here.
    fn has_command(&self) -> bool {
        matches!(
            self.grip,
            Grip::Move { .. } | Grip::Size(_) | Grip::End { .. } | Grip::Turn | Grip::Draw(_)
        )
    }
}

fn keys(modifiers: Modifiers, cx: &App) -> Keys {
    Keys {
        command: modifiers.secondary(cx),
        straight: modifiers.shift,
        copies: modifiers.alt,
    }
}

impl DocumentView {
    pub(super) fn on_slide(&self, position: Point<Pixels>) -> hand::Point {
        let Some(slides) = &self.slides else {
            return (0., 0.);
        };
        slides.sheet(slides.slide).point(position)
    }

    fn slide_pressed(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_playing(cx);
        self.finish_writing(window, cx);
        self.finish_format(window, cx);
        if self.press_crop(event.position, cx) {
            return;
        }
        let Some(slides) = &mut self.slides else {
            return;
        };
        slides.focus.focus(window, cx);
        // Otherwise the slide takes the keys back from words that this press opens.
        window.prevent_default();
        slides.hover = None;
        cx.notify();
        let slide = slides.slide_at(event.position);
        // A slide is taken by its number, and a small one by all of it.
        let is_taken = slides.is_all() || slides.is_caption(event.position);
        if !slides.is_all() {
            self.turn_to(slide, window, cx);
        }
        let at = self.on_slide(event.position);
        let Some(slides) = self.slides.as_mut().filter(|_| !is_taken) else {
            return;
        };
        let zoom = slides.zoom();
        let adds = event.modifiers.shift;
        let pen = slides.pen.take();
        let grip = pen.map(Grip::Draw).or_else(|| slides.grip_at(at));
        let on_cell = slides.table().and_then(|placed| {
            let under = slides.under(slides.slide, at) == Some(placed.id);
            (under && cells::has_cell_at(placed, at)).then_some(Grip::Cells)
        });
        let grip = grip.or(on_cell);
        let Some(scene) = slides.scene() else {
            return;
        };
        let mut kept = Vec::new();
        let (grip, chosen) = match grip {
            Some(grip) => (grip, slides.chosen.clone()),
            None => {
                let under = slides.on_rim(at).or_else(|| slides.under(slides.slide, at));
                let mut chosen = slides.chosen_things();
                // A chosen group is taken by anything in it.
                let has = under.is_some_and(|id| chosen.any(|thing| thing.find(id).is_some()));
                // Beside its words, a text is an empty place.
                let is_solid = |id: &Id| {
                    let is_group = |thing: &Thing| thing.kind.is_group();
                    let is_turned = |thing: &Thing| thing.turn() != 0.;
                    let thing = scene.slide.thing(*id);
                    thing.is_some_and(is_turned)
                        || !thing.is_some_and(is_group)
                            && slides
                                .room_of(*id)
                                .is_some_and(|room| holds(hand::grown(room, RIM / zoom), at))
                };
                match under.filter(|id| has || is_solid(id)) {
                    Some(leaf) => {
                        // An empty text is there to be written.
                        let is_empty = scene.slide.thing(leaf).is_some_and(Thing::is_empty_text);
                        let again = (slides.one() == Some(leaf) || is_empty)
                            && !adds
                            && slides.has_words_at(leaf, at);
                        let mut chosen = slides.chosen.clone();
                        let group = scene.slide.grouped(leaf);
                        let is_group = chosen.len() == group.len()
                            && group.iter().all(|id| chosen.contains(id));
                        let alone = has && is_group;
                        if !has {
                            chosen.retain(|id| adds && !group.contains(id));
                            chosen.extend(group);
                        } else if adds {
                            // It is let go of, unless it is moved.
                            kept.clone_from(&chosen);
                        }
                        (Grip::Move { leaf, again, alone }, chosen)
                    }
                    None => {
                        kept.extend(slides.chosen.iter().filter(|_| adds));
                        (Grip::Frame { under }, kept.clone())
                    }
                }
            }
        };
        if matches!(grip, Grip::Frame { .. }) && slides.take_guide(at, event.modifiers.alt, cx) {
            slides.choose(None);
            return;
        }
        slides.choose(chosen);
        let is_moving = matches!(grip, Grip::Move { .. });
        let units = slides.units();
        let things: Vec<_> = units
            .into_iter()
            .filter_map(|id| {
                let room = if is_moving {
                    slides.room_of(id)?
                } else {
                    slides.scene()?.placed(id)?.rect
                };
                Some((id, room))
            })
            .collect();
        let start = hand::whole(things.iter().map(|(_, rect)| *rect));
        let Some(start) = start.or(match grip {
            Grip::Frame { .. } | Grip::Draw(_) => Some(hand::framed(at, at)),
            _ => None,
        }) else {
            return;
        };
        let Some((slide, shown)) = slides.current().cloned().zip(slides.shown()) else {
            return;
        };
        let hold = Hold {
            grip,
            things,
            kept,
            adds,
            from: at,
            to: at,
            mouse: event.position,
            start,
            is_moved: false,
            keys: keys(event.modifiers, cx),
            slide,
            layout: shown.layout.clone(),
            size: slides.size(),
            guides: slides.held_by(cx),
            moved: None,
            parts: None,
            preview: None,
            image: slides
                .surface
                .seen
                .get(slides.slide)
                .and_then(|seen| seen.large.as_ref())
                .map(|picture| (picture.image.clone(), picture.bounds)),
            accent: folio_print::accent(slides.deck.look()),
            over: None,
        };
        slides.hold = Some(hold);
        let id = match grip {
            Grip::Draw(_) => None,
            Grip::Frame { under } => under.filter(|_| event.click_count >= 2),
            Grip::Move { leaf, .. } if event.click_count >= 2 => Some(leaf),
            _ => slides.one(),
        };
        let Some(id) = id else {
            return;
        };
        if let Grip::Column(_) = grip {
            if event.click_count >= 2 {
                slides.hold = None;
                self.change_table(Command::TableFitColumns, window, cx);
            }
            return;
        }
        let cells = slides.scene().and_then(|scene| scene.placed(id));
        let cell = cells.and_then(|placed| placed.cells.iter().find(|cell| holds(cell.rect, at)));
        let thing = slides.current().and_then(|slide| slide.thing(id));
        if thing.is_some_and(|thing| matches!(thing.kind, Kind::Window(_))) {
            slides.pointed = cell.map(|cell| (id, (cell.row, cell.column)));
            if event.click_count >= 2 && !adds {
                slides.hold = None;
                slides.choose([id]);
                self.go_to_numbers(cx);
            }
            return;
        }
        let is_on = !matches!(grip, Grip::Size(_) | Grip::Share(_));
        if let Some(cell) = cell.filter(|_| is_on).map(|cell| (cell.row, cell.column)) {
            let from = slides.cells.filter(|_| adds && grip == Grip::Cells);
            slides.cells = Some(match from {
                Some(cells) => Cells { to: cell, ..cells },
                None => Cells::one(cell),
            });
        }
        // A quick second click writes where the words are, and formats the thing beside them.
        if event.click_count >= 2 && !adds {
            slides.hold = None;
            if !slides.has_words_at(id, at) || !self.write_at(id, at, window, cx) {
                if let Some(slides) = &mut self.slides {
                    slides.choose([id]);
                }
                self.show_format(None, window, cx);
            }
        }
    }

    /// The mouse, or the key that says how to let go, moved.
    fn slide_dragged(&mut self, mouse: Point<Pixels>, keys: Keys, cx: &mut Context<Self>) {
        let is_moving = |slides: &Slides| slides.hold.as_ref().is_some_and(Hold::is_moved);
        let was_moving = self.slides.as_deref().is_some_and(is_moving);
        self.drag_to(mouse, keys, cx);
        if !was_moving && self.slides.as_deref().is_some_and(is_moving) {
            self.lift_out(cx);
        }
    }

    /// Takes the picture of what is in the hand without the others that lie on it.
    fn lift_out(&mut self, cx: &mut Context<Self>) {
        let (assets, _) = self.assets(cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        let (index, around) = (slides.slide, slides.around(slides.slide));
        let large = slides.surface.seen.get(index);
        let scale = large.and_then(|seen| Some(seen.large.as_ref()?.scale));
        let Some((hold, scale)) = slides.hold.as_mut().zip(scale) else {
            return;
        };
        let lifted = hold.lifted();
        if lifted.is_empty() {
            return;
        }
        let all = hold.slide.root.all();
        let is_other = |thing: &&&Thing| {
            let mut lifted = lifted.iter().filter_map(|id| hold.slide.thing(*id));
            !lifted.any(|held| held.find(thing.id).is_some() || thing.find(held.id).is_some())
        };
        let part = folio_print::HiddenPart::All;
        let hidden: Vec<_> = all
            .iter()
            .filter(is_other)
            .map(|thing| folio_print::Hidden { id: thing.id, part })
            .collect();
        let out = folio_print::layout_slide(&slides.deck, index, &assets, &hidden, around);
        let Ok(out) = out else {
            return;
        };
        let bounds = out.slides.first().map(|slide| slide.bounds);
        let image = crate::output::draw_page(&out.print, 0, scale).ok();
        if let Some(alone) = image.zip(bounds) {
            hold.image = Some(alone);
        }
    }

    fn drag_to(&mut self, mouse: Point<Pixels>, keys: Keys, cx: &mut Context<Self>) {
        self.take_over(mouse, cx);
        let to = self.on_slide(mouse);
        let (assets, _) = self.assets(cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        if let Some(hold) = &mut slides.hold {
            hold.mouse = mouse;
        }
        if slides.draws_frame(to) || slides.draws_cells(to) {
            cx.notify();
            return;
        }
        let (zoom, index) = (slides.zoom(), slides.slide);
        let over = slides.hold.as_ref().and_then(|hold| hold.over.as_ref());
        let page = slides.sheet(over.map_or(index, |over| over.index));
        let Some(hold) = &mut slides.hold else {
            return;
        };
        let by = (to.0 - hold.from.0, to.1 - hold.from.1);
        if !hold.is_moved {
            if matches!(hold.grip, Grip::Frame { .. }) || by.0.hypot(by.1) * zoom < TAKES {
                return;
            }
            hold.is_moved = true;
        }
        hold.to = to;
        hold.keys = keys;
        cx.notify();
        let scene = Scene {
            slide: &hold.slide,
            layout: &hold.layout,
            size: hold.size,
            guides: &hold.guides,
        };
        if let Grip::Draw(drawn) = hold.grip {
            let moved = scene.drawing(hold.from, to, drawn.is_line(), keys);
            if let Drop::Ends([Some(from), Some(to)]) = moved.drop {
                let mut deck = slides.deck.clone();
                if let Some(slide) = deck.slide_mut(index) {
                    let new = slide.add(drawn.between(from.at, to.at, scene.square()));
                    hand::hold_on(slide, new, [from.on, to.on]);
                }
                hold.preview = Some(deck);
            }
            hold.moved = Some(moved);
            return;
        }
        let Some((id, _)) = hold.things.first().copied() else {
            return;
        };
        match hold.grip {
            Grip::Move { .. } => {
                let (scene, things) = hold.target();
                let ids: Vec<_> = things.iter().map(|(id, _)| *id).collect();
                let to = page.point(mouse);
                let moved = scene.moving(&ids, hold.start, hold.from, to, keys);
                // What holds on to it follows it on the page.
                let is_alone = hold.over.is_none() && !hold.copies();
                let has_place = ids.iter().all(|id| scene.is_placed(*id));
                let follows = is_alone
                    && has_place
                    && matches!(moved.drop, Drop::Place(_))
                    && !scene.followers(&ids).is_empty();
                let preview = follows.then(|| {
                    let mut deck = slides.deck.clone();
                    if let Some(slide) = deck.slide_mut(index) {
                        hand::drop_all(scene, slide, things, &moved.drop);
                    }
                    deck
                });
                hold.preview = preview;
                hold.moved = Some(moved);
            }
            Grip::Frame { .. } | Grip::Draw(_) | Grip::Cells => {}
            Grip::Column(column) => {
                let widths = scene
                    .placed(id)
                    .and_then(|placed| cells::pulled(placed, column, by.0));
                let Some(widths) = widths else {
                    return;
                };
                let parts = (f32::from(widths[column]), f32::from(widths[column + 1]));
                if hold.parts == Some(parts) {
                    return;
                }
                let mut deck = slides.deck.clone();
                if let Some(slide) = deck.slide_mut(index) {
                    cells::set_widths(slide, id, &widths);
                }
                hold.preview = Some(deck);
                hold.parts = Some(parts);
            }
            Grip::Point => {
                let rect = Rect {
                    left: to.0,
                    top: to.1,
                    width: 0.,
                    height: 0.,
                };
                hold.moved = scene.pointing(id, to).map(|drop| Moved::new(rect, drop));
            }
            Grip::Size(_) | Grip::End { .. } | Grip::Turn => {
                let ids: Vec<_> = hold.things.iter().map(|(id, _)| *id).collect();
                let moved = match hold.grip {
                    Grip::Size(sides) => Some(scene.sizing(&ids, sides, hold.start, by, keys)),
                    Grip::End { is_last } => scene.pulling(id, is_last, to, keys),
                    Grip::Turn => {
                        let was = hold.slide.thing(id).map_or(0., Thing::turn);
                        Some(Scene::turning(hold.start, was, hold.from, to, keys))
                    }
                    _ => None,
                };
                let Some(moved) = moved else {
                    return;
                };
                let mut deck = slides.deck.clone();
                if let Some(slide) = deck.slide_mut(index) {
                    hand::drop_all(scene, slide, &hold.things, &moved.drop);
                }
                hand::keep_still(&mut deck, index, &hand::laid(scene), &assets);
                hold.preview = Some(deck);
                hold.moved = Some(moved);
            }
            Grip::Share(pair) => {
                let edge = scene
                    .placed(pair.first)
                    .map_or(0., |first| right(first.room));
                let Some(parts) = scene.sharing(pair, edge + by.0) else {
                    return;
                };
                if hold.parts == Some(parts) {
                    return;
                }
                let mut deck = slides.deck.clone();
                if let Some(slide) = deck.slide_mut(index) {
                    hand::share(slide, pair, parts);
                }
                hold.preview = Some(deck);
                hold.parts = Some(parts);
            }
        }
    }

    /// Finds the slide that the mouse is on with what it has, which goes there.
    fn take_over(&mut self, mouse: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(slides) = &self.slides else {
            return;
        };
        let is_moving = |hold: &&Hold| hold.is_moved && matches!(hold.grip, Grip::Move { .. });
        let Some(hold) = slides.hold.as_ref().filter(is_moving) else {
            return;
        };
        let index = slides.slide_at(mouse);
        let is_other = index != slides.slide;
        if hold.over.as_ref().map(|over| over.index) == is_other.then_some(index) {
            return;
        }
        if is_other {
            self.lay_out_slide(index, cx);
        }
        let Some(slides) = &mut self.slides else {
            return;
        };
        let there = slides.deck.slide(index).cloned();
        let shown = slides.surface.seen.get(index);
        let layout = shown.and_then(|seen| Some(seen.shown.as_ref()?.layout.clone()));
        let Some(hold) = &mut slides.hold else {
            return;
        };
        hold.over = there
            .zip(layout)
            .filter(|_| is_other)
            .map(|(mut slide, layout)| {
                let ids: Vec<_> = hold.things.iter().map(|(id, _)| *id).collect();
                let copies = hold.scene().copies(&ids);
                let bring = |(mut thing, (_, rect)): (Thing, &(Id, Rect))| {
                    // What it was a part of and pointed at stays behind.
                    for name in ["on", "width", "height"] {
                        thing.attributes.remove(name);
                    }
                    if !thing.is_placed() {
                        thing.attributes.set("at", Some("0,0"));
                    }
                    (slide.add(thing), *rect)
                };
                let things: Vec<_> = copies.into_iter().zip(&hold.things).map(bring).collect();
                let ids: Vec<_> = things.iter().map(|(id, _)| *id).collect();
                slide.regroup(&ids);
                Over {
                    index,
                    slide,
                    layout,
                    things,
                }
            });
    }

    /// Puts what the mouse has on the other slide that it is on. Both change in one step.
    fn drop_over(
        &mut self,
        hold: &Hold,
        over: &Over,
        moved: &Moved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.slides.as_ref().map(|slides| slides.slide) else {
            return;
        };
        let (scene, things) = hold.target();
        let (assets, _) = self.assets(cx);
        let change = |deck: &mut Deck| {
            let mut slide = over.slide.clone();
            if !hand::drop_all(scene, &mut slide, things, &moved.drop) {
                return false;
            }
            let Some(there) = deck.slide_mut(over.index) else {
                return false;
            };
            *there = slide;
            let Some(slide) = deck.slide_mut(from) else {
                return false;
            };
            for (id, _) in &hold.things {
                if let Some(thing) = hold.slide.thing(*id) {
                    take_away(slide, thing);
                }
            }
            hand::let_go(hold.scene(), slide);
            hand::keep_still(deck, from, &hand::laid(hold.scene()), &assets);
            true
        };
        if self.change_deck(false, change, window, cx) {
            let new = things.iter().map(|(id, _)| *id).collect::<Vec<_>>();
            self.turn_to(over.index, window, cx);
            if let Some(slides) = &mut self.slides {
                slides.choose(new);
                slides.forget();
            }
        }
    }

    fn slide_released(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hold) = self.take_hold(window, cx) else {
            return;
        };
        if !hold.is_moved {
            let (leaf, again, alone) = match hold.grip {
                Grip::Move { leaf, again, alone } => (Some(leaf), again, alone),
                Grip::Frame { under } => (under, false, false),
                Grip::Cells if hold.adds => return,
                Grip::Cells => (hold.things.first().map(|(id, _)| *id), true, false),
                Grip::Draw(drawn) => {
                    // A click puts it there as it usually is.
                    let square = hold.scene().square();
                    let thing = drawn.around(hold.from, square);
                    self.draw(thing, [None; 2], window, cx);
                    return;
                }
                _ => return,
            };
            let group = leaf.map(|leaf| hold.slide.grouped(leaf));
            let group = group.unwrap_or_default();
            if again
                && !self.brush
                && let Some(leaf) = leaf
                && self.write_at(leaf, hold.to, window, cx)
            {
                return;
            }
            let Some(slides) = &mut self.slides else {
                return;
            };
            let is_new = hold.kept.is_empty() && matches!(hold.grip, Grip::Move { .. });
            if !hold.adds {
                match leaf.filter(|_| alone) {
                    Some(leaf) => slides.choose([leaf]),
                    None => slides.choose(group),
                }
            } else if let Some(leaf) = leaf.filter(|_| !is_new) {
                // With the key held, one that was chosen is let go of, and another one is added.
                let mut chosen = slides.chosen.clone();
                let has = |id: &Id| {
                    let thing = hold.slide.thing(*id);
                    thing.is_some_and(|thing| thing.find(leaf).is_some())
                };
                match chosen.iter().position(has) {
                    Some(at) => {
                        chosen.remove(at);
                        chosen.retain(|id| !group.contains(id));
                    }
                    None => chosen.extend(group),
                }
                slides.choose(chosen);
            }
            return;
        }
        if let (Grip::Draw(drawn), Some(moved)) = (hold.grip, &hold.moved) {
            if let Drop::Ends([Some(from), Some(to)]) = moved.drop {
                let square = hold.scene().square();
                let thing = drawn.between(from.at, to.at, square);
                self.draw(thing, [from.on, to.on], window, cx);
            }
            return;
        }
        match (hold.grip, &hold.moved, hold.parts) {
            (Grip::Column(column), _, Some(_)) => {
                let Some((id, _)) = hold.things.first().copied() else {
                    return;
                };
                let by = hold.to.0 - hold.from.0;
                let scene = hold.scene();
                let old = scene.placed(id);
                let was = old.and_then(|placed| cells::pulled(placed, column, 0.));
                let widths = old.and_then(|placed| cells::pulled(placed, column, by));
                if let Some(widths) = widths.filter(|new| Some(new) != was.as_ref()) {
                    let change = |slide: &mut Slide| cells::set_widths(slide, id, &widths);
                    self.change_slide(change, window, cx);
                }
            }
            (Grip::Share(pair), _, Some(parts)) => {
                let change = |slide: &mut Slide| {
                    hand::share(slide, pair, parts);
                    true
                };
                self.change_slide(change, window, cx);
            }
            (Grip::Size(sides), Some(moved), _) => {
                let mut drop = moved.drop.clone();
                // A text has at least the height that it needs in its new width.
                if let (Drop::Place(rect), Some(needs)) = (&mut drop, self.needs(&hold, cx)) {
                    if sides.top {
                        rect.top -= (needs - rect.height).max(0.);
                    }
                    rect.height = rect.height.max(needs);
                }
                let change =
                    |slide: &mut Slide| hand::drop_all(hold.scene(), slide, &hold.things, &drop);
                self.change_slide_still(change, window, cx);
            }
            (_, Some(moved), _) if let Some(over) = &hold.over => {
                self.drop_over(&hold, over, moved, window, cx);
            }
            (_, Some(moved), _) => {
                let is_copy = hold.copies()
                    && matches!(hold.grip, Grip::Move { .. })
                    && moved.drop != Drop::Back;
                if is_copy && let Some(slides) = &mut self.slides {
                    // Another copy goes as far again.
                    slides.copied = Some((hold.things[0].0, (hold.start.left, hold.start.top)));
                }
                let change = |slide: &mut Slide| {
                    if is_copy {
                        for (id, _) in &hold.things {
                            slide.leave_copy(*id);
                        }
                        let ids: Vec<_> = hold.things.iter().map(|(id, _)| *id).collect();
                        slide.regroup(&ids);
                    }
                    hand::drop_all(hold.scene(), slide, &hold.things, &moved.drop)
                };
                if let Drop::Join { .. } = moved.drop {
                    self.change_slide(change, window, cx);
                } else {
                    self.change_slide_still(change, window, cx);
                }
            }
            _ => {}
        }
    }

    /// The height that the thing needs as it was pulled to.
    fn needs(&self, hold: &Hold, cx: &App) -> Option<f32> {
        let slides = self.slides.as_ref()?;
        let deck = hold.preview.as_ref()?;
        let (assets, _) = self.assets(cx);
        let out = folio_print::layout_slide(deck, slides.slide, &assets, &[], None).ok()?;
        let [(id, _)] = hold.things[..] else {
            return None;
        };
        Some(out.slides.first()?.get(id)?.needs)
    }

    /// Lets go of what the mouse has, without doing anything.
    fn take_hold(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Hold> {
        let slides = self.slides.as_mut()?;
        let mut hold = slides.hold.take()?;
        if let Some((image, _)) = hold.image.take() {
            let seen = slides.surface.seen.get(slides.slide);
            let is_shown = seen
                .and_then(|seen| seen.large.as_ref())
                .is_some_and(|picture| Arc::ptr_eq(&picture.image, &image));
            if !is_shown {
                let _ = window.drop_image(image);
            }
        }
        cx.notify();
        Some(hold)
    }

    /// Writes in a thing, where somebody clicked in it. `false` if nothing can be written there.
    fn write_at(
        &mut self,
        id: Id,
        at: hand::Point,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(slides) = &self.slides else {
            return false;
        };
        let Some((thing, placed)) = slides
            .current()
            .and_then(|slide| slide.thing(id))
            .zip(slides.shown().and_then(|shown| shown.layout.get(id)))
        else {
            return false;
        };
        let at = folio_print::turned(at, hand::middle(placed.rect), -thing.turn());
        let cell = placed.cells.iter().find(|cell| holds(cell.rect, at));
        if !(thing.kind.is_text() || thing.kind == Kind::Table && cell.is_some()) {
            return false;
        }
        let lines = slides
            .shown()
            .map_or(&[][..], |shown| &shown.print.lines(0)[placed.lines.clone()]);
        // The line that is nearest, and the letter in it.
        let near = |line: &&folio_print::TextLine| {
            let bounds = line.bounds;
            let down = (bounds.top - at.1)
                .max(at.1 - bounds.top - bounds.height)
                .max(0.);
            let across = (bounds.left - at.0)
                .max(at.0 - bounds.left - bounds.width)
                .max(0.);
            down * 4. + across
        };
        let is_in = |line: &&folio_print::TextLine| {
            cell.is_none_or(|cell| {
                let source = &line.source.bytes;
                source.start >= cell.source.start && source.end <= cell.source.end
            })
        };
        let lines = lines.iter().filter(is_in);
        let line = lines.min_by(|a, b| near(a).total_cmp(&near(b)));
        let caret = line.map_or(Caret::End, |line| {
            Caret::At(crate::output::click_offset(line, at.0))
        });
        let cell = cell.map(|cell| (cell.row, cell.column));
        self.write_in(id, cell, caret, window, cx)
    }

    fn slide_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        if !slides.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        if slides.hold.is_some() {
            if key == "escape" {
                if let Some(hold) = self.take_hold(window, cx)
                    && matches!(hold.grip, Grip::Frame { .. })
                    && let Some(slides) = &mut self.slides
                {
                    slides.choose(hold.kept);
                }
                cx.stop_propagation();
            }
            return;
        }
        if slides.is_cropping() && matches!(key, "escape" | "enter") {
            slides.cropping = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let modifiers = keystroke.modifiers;
        let is_exact = modifiers.secondary(cx) && !modifiers.alt && !modifiers.shift;
        let arrow = match key {
            "left" => Some((-1, 0)),
            "right" => Some((1, 0)),
            "up" => Some((0, -1)),
            "down" => Some((0, 1)),
            _ => None,
        };
        if let Some(arrow) = arrow.filter(|_| is_exact && !slides.chosen.is_empty()) {
            // The key for an exact place has them go by a point.
            self.nudge(arrow, 1. / 60., window, cx);
            cx.stop_propagation();
            return;
        }
        if modifiers.secondary(cx) || modifiers.alt || modifiers.control {
            return;
        }
        let last = slides.count().saturating_sub(1);
        let slide = slides.slide;
        if slides.is_all() {
            let line = slides.surface.grid.columns;
            match key {
                "left" | "pageup" => self.reach_slide(slide.saturating_sub(1), window, cx),
                "right" | "pagedown" => self.reach_slide((slide + 1).min(last), window, cx),
                "up" if slide >= line => self.reach_slide(slide - line, window, cx),
                "down" if slide + line <= last => self.reach_slide(slide + line, window, cx),
                "home" => self.reach_slide(0, window, cx),
                "end" => self.reach_slide(last, window, cx),
                "enter" | "escape" => self.go_into_slide(slide, window, cx),
                "backspace" | "delete" => {
                    self.run_for_slides(Command::DeleteSlide, window, cx);
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let one = slides.one();
        let is_any = !slides.chosen.is_empty();
        if let Some(drawn) = slides.pen.filter(|_| matches!(key, "escape" | "enter")) {
            slides.pen = None;
            if key == "enter" {
                // Without a mouse it goes in the middle.
                let (width, height) = slides.size();
                let thing = drawn.around((width / 2., height / 2.), width / 16.);
                self.draw(thing, [None; 2], window, cx);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let has_cells = slides.block().is_some();
        if let Some((x, y)) = arrow.filter(|_| has_cells) {
            slides.step_cell((x, y), modifiers.shift);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        match (key, one) {
            ("escape", _) if has_cells => slides.cells = None,
            ("escape", _) if is_any => slides.choose(None),
            ("escape", _) => self.toggle_all_slides(window, cx),
            ("enter", Some(id)) => {
                let cell = slides.cell();
                self.write_in(id, cell, Caret::All, window, cx);
            }
            ("backspace" | "delete", _) if is_any => {
                if !self.clear_cells(window, cx) {
                    self.delete_thing(window, cx);
                }
            }
            ("tab", _) => {
                let by = if modifiers.shift { -1 } else { 1 };
                if !slides.step_cell((by, 0), false) {
                    slides.choose_next(!modifiers.shift);
                }
            }
            (_, _) if is_any && let Some(arrow) = arrow => {
                let squares = if modifiers.shift { 1. } else { 0.25 };
                self.nudge(arrow, squares, window, cx);
            }
            ("up" | "left" | "pageup", _) => {
                self.go_to_slide(slide.saturating_sub(1), window, cx);
            }
            ("down" | "right" | "pagedown", _) => {
                self.go_to_slide((slide + 1).min(last), window, cx);
            }
            ("home", None) => self.go_to_slide(0, window, cx),
            ("end", None) => self.go_to_slide(last, window, cx),
            _ => {
                // Somebody who has chosen a text and types writes another one.
                let typed = keystroke
                    .key_char
                    .clone()
                    .filter(|typed| !typed.is_empty() && !typed.chars().any(char::is_control));
                let Some((typed, id)) = typed.zip(one) else {
                    return;
                };
                let cell = slides.cell();
                if self.write_in(id, cell, Caret::All, window, cx) {
                    self.type_text(&typed, window, cx);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The arrow keys move what is chosen.
    fn nudge(
        &mut self,
        (x, y): (i32, i32),
        squares: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slides) = &self.slides else {
            return;
        };
        let Some((scene, shown)) = slides.scene().zip(slides.shown()) else {
            return;
        };
        let units = slides.units().into_iter();
        let placed: Vec<_> = units
            .filter_map(|id| Some((id, scene.placed(id)?.rect)))
            .collect();
        if let Some(mut rect) = hand::whole(placed.iter().map(|(_, rect)| *rect)) {
            let step = scene.square() * squares;
            let most = (scene.size.0 - rect.width, scene.size.1 - rect.height);
            // On the slide it stays there.
            let is_on = (0. ..=most.0.max(0.)).contains(&rect.left)
                && (0. ..=most.1.max(0.)).contains(&rect.top);
            rect.left += x as f32 * step;
            rect.top += y as f32 * step;
            if is_on {
                rect.left = rect.left.min(most.0).max(0.);
                rect.top = rect.top.min(most.1).max(0.);
            }
            let (old, layout, size) = (scene.slide.clone(), shown.layout.clone(), scene.size);
            let change = |slide: &mut Slide| {
                let scene = Scene {
                    slide: &old,
                    layout: &layout,
                    size,
                    guides: &hand::NO_GUIDES,
                };
                hand::drop_all(scene, slide, &placed, &Drop::Place(rect))
            };
            self.change_slide_still(change, window, cx);
        }
    }

    pub(crate) fn render_slides(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.follow_remarks(cx);
        let strip = self.render_strip(p, window, cx);
        let notes = self.render_notes(p, window, cx);
        let stage = self.render_stage(p, window, cx);
        let room = Self::watch_notes_edge(div(), cx);
        div()
            .size_full()
            .flex()
            .children(strip)
            .child(
                room.flex_1()
                    .min_w(Pixels::ZERO)
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h(Pixels::ZERO)
                            .w_full()
                            .child(stage)
                            .child(
                                // Above the notes.
                                div()
                                    .absolute()
                                    .inset(metrics::S8)
                                    .child(self.dictation_bar.ground()),
                            ),
                    )
                    .children(notes),
            )
            .into_any_element()
    }

    fn render_stage(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(slides) = &mut self.slides else {
            return div().into_any_element();
        };
        slides.check_cropping();
        let room = slides.room.get();
        let (focus, seen) = (slides.focus.clone(), slides.room.clone());
        if room.size.width > Pixels::ZERO {
            let around = Rgba::from(p.surround);
            let around = [around.r, around.g, around.b].map(|part| (part * 255.).round() as u8);
            self.pull_surface(window, cx);
            self.arrange_slides(around, window, cx);
        }
        let view = cx.entity();
        let watch = canvas(
            move |bounds, window, _| {
                if seen.replace(bounds) != bounds {
                    // The next frame has the room that this one found.
                    window.on_next_frame(move |_, cx| view.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        let stage = div();
        let stage = Self::watch_slide_drag(stage.id("slide"), cx)
            .role(Role::Group)
            .aria_label(tr("slides-slide"))
            .test_support()
            .relative()
            .size_full()
            .bg(p.surround)
            .overflow_hidden()
            .track_focus(&focus)
            .key_context("Slides")
            .on_key_down(cx.listener(Self::slide_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::slide_pressed))
            // A quick tap ends before the next frame, from which on the whole window is watched.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    view.slide_released(window, cx);
                    view.paint_look(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    view.finish_writing(window, cx);
                    let slide = view.slides.as_mut();
                    let slide = slide.map_or(0, |slides| {
                        slides.cropping = None;
                        slides.slide_at(event.position)
                    });
                    view.turn_to(slide, window, cx);
                    let at = view.on_slide(event.position);
                    if let Some(slides) = &mut view.slides {
                        slides.focus.focus(window, cx);
                        slides.pointed_guide = slides.guide_at(at, cx);
                        let is_taken = slides.is_all() || slides.is_caption(event.position);
                        let under = slides.under(slides.slide, at).filter(|_| !is_taken);
                        let mut chosen = slides.chosen_things();
                        let has =
                            under.is_some_and(|id| chosen.any(|thing| thing.find(id).is_some()));
                        drop(chosen);
                        // The menu is for all that is chosen.
                        if !has || slides.chosen.len() == 1 {
                            let slide = slides.current();
                            let group = under.zip(slide).map(|(id, slide)| match has {
                                true => vec![id],
                                false => slide.grouped(id),
                            });
                            slides.choose(group.unwrap_or_default());
                            // It is for the cells that are chosen, or for the one below.
                            let cells = slides.chosen_cells();
                            let is_in = cells.iter().any(|cell| holds(cell.rect, at));
                            let cell = slides
                                .table()
                                .filter(|placed| !is_in && cells::has_cell_at(placed, at))
                                .and_then(|_| slides.nearest_cell(at));
                            if let Some(cell) = cell {
                                slides.cells = Some(Cells::one(cell));
                            }
                        }
                        slides.pen = None;
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(Self::slides_scrolled))
            .on_pinch(cx.listener(|view, event: &PinchEvent, _, cx| {
                view.pinch_slides(1. + event.delta, event.position, cx);
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                let Some(slides) = &mut view.slides else {
                    return;
                };
                if slides.hold.is_some() || slides.writing.is_some() || slides.guide.is_some() {
                    return;
                }
                let index = slides.slide_at(event.position);
                let is_taken = slides.is_all() || slides.is_caption(event.position);
                let at = slides.sheet(index).point(event.position);
                let under = slides.under(index, at).filter(|_| !is_taken);
                let is_guide = !is_taken && under.is_none();
                let guide = slides.guide_at(at, cx).filter(|_| is_guide);
                if slides.over_guide != guide {
                    slides.over_guide = guide;
                    cx.notify();
                }
                let under = under.map(|id| (index, id));
                if slides.hover != under {
                    slides.hover = under;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|view, _: &CopyIt, _, cx| {
                // When nothing on it is chosen, it is the slide.
                if !view.copy_thing(cx) {
                    view.copy_slide(cx);
                }
            }))
            .on_action(cx.listener(|view, _: &Cut, window, cx| {
                if view.copy_thing(cx) {
                    view.delete_thing(window, cx);
                } else if view.slides.as_ref().is_some_and(|slides| slides.is_all())
                    && view.copy_slide(cx)
                {
                    view.run_for_slides(Command::DeleteSlide, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &Paste, window, cx| {
                view.paste_things(window, cx);
            }))
            .on_action(
                cx.listener(|view, _: &folio_editor::command::SelectAll, _, cx| {
                    let slides = view.slides.as_mut();
                    if let Some(slides) = slides.filter(|slides| !slides.is_all()) {
                        let is_cells = slides.cells.is_some() && slides.choose_all_cells();
                        if !is_cells {
                            slides.choose_all();
                        }
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
                cx.emit(crate::images::DroppedFiles {
                    paths: paths.clone(),
                    boundary: None,
                });
            }))
            .child(watch);
        if room.size.width == Pixels::ZERO {
            return stage.into_any_element();
        }
        let pages = self.render_pages(p, window, cx);
        let writing = self.render_writing(room, window, cx);
        let slides = self.slides.as_ref().expect("slides");
        let menu = Slides::menu(cx.entity(), p);
        let is_all = slides.is_all();
        let lines = (!is_all).then(|| self.render_guides(p, cx));
        let texts = slides.in_view().filter(|_| !is_all);
        let texts: Vec<_> = texts
            .flat_map(|index| slides.render_empty(index, p, cx))
            .collect();
        let is_cropping = slides.is_cropping();
        let marks =
            (!is_all && !is_cropping).then(|| slides.render_marks(Palette::shade(false, cx)));
        let others = (!is_all).then(|| slides.render_others(cx));
        let turns = slides.render_turns(p, cx).into_iter().filter(|_| !is_all);
        let turns: Vec<_> = turns.collect();
        let playing = slides.render_playing(window, cx);
        let is_calm = !is_all && !is_cropping && slides.hold.is_none();
        let remarks = is_calm.then(|| self.render_remarks(p, cx));
        let remarks = remarks.into_iter().flatten();
        stage
            .children(pages)
            .children(lines.into_iter().flatten())
            .children(texts)
            .children(turns)
            .children(others.into_iter().flatten())
            .children(marks.into_iter().flatten())
            .children(remarks)
            .children(playing)
            .children(writing)
            .children(self.render_hold(cx))
            .children(self.render_cropping(cx))
            .context_menu(menu)
            .into_any_element()
    }

    /// Shows another slide where the slides are small, and moves no more than that needs.
    fn reach_slide(&mut self, slide: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.turn_to(slide, window, cx);
        if let Some(slides) = &mut self.slides {
            slides.surface.reveal = Some(Reveal::Nearest);
        }
        cx.notify();
    }

    /// Moves the surface while the mouse has a thing at its edge, so that it can go to a slide
    /// that is further away.
    fn pull_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let is_moving = |hold: &&Hold| hold.is_moved && matches!(hold.grip, Grip::Move { .. });
        let hold = slides.hold.as_ref().filter(is_moving);
        let Some((mouse, keys)) = hold.map(|hold| (hold.mouse, hold.keys)) else {
            return;
        };
        let by = slides.pull(mouse);
        if by != 0. && slides.scroll_by(0., by) {
            self.slide_dragged(mouse, keys, cx);
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
    }

    /// What the mouse has in it: the thing, where it would go, and a label that says so.
    fn render_hold(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(slides) = &self.slides else {
            return Vec::new();
        };
        let Some(hold) = &slides.hold else {
            return Vec::new();
        };
        let mut shown = vec![self.watch_mouse(cx).into_any_element()];
        if !hold.is_moved {
            return shown;
        }
        let light = Palette::shade(false, cx);
        let green = CommandFamily::Green.color(light);
        let own = slides.sheet(slides.slide);
        // Where it goes.
        let index = hold.over.as_ref().map_or(slides.slide, |over| over.index);
        let sheet = slides.sheet(index);
        let place = |rect: Rect| sheet.place(rect);
        if let Grip::Frame { .. } = hold.grip {
            let frame = place(hand::framed(hold.from, hold.to))
                .bg(light.accent.opacity(0.1))
                .border(metrics::SEPARATOR)
                .border_color(light.accent.opacity(0.7));
            shown.push(frame.into_any_element());
            return shown;
        }
        let mut said = None;
        let unit = self.field_values(cx).length_unit();
        let written = |length: f32| Number::Left.written(length, unit);
        let size_of = |rect: Rect| {
            let mut args = FluentArgs::new();
            args.set("width", written(rect.width));
            args.set("height", written(rect.height));
            args
        };
        if let Some(moved) = &hold.moved {
            for guide in &moved.guides {
                let length = guide.to - guide.from;
                let rect = if guide.is_upright {
                    Rect {
                        left: guide.at,
                        top: guide.from,
                        width: 0.,
                        height: length,
                    }
                } else {
                    Rect {
                        left: guide.from,
                        top: guide.at,
                        width: length,
                        height: 0.,
                    }
                };
                let line = place(rect).bg(PINK);
                let line = if guide.is_upright {
                    line.w(metrics::SEPARATOR)
                } else {
                    line.h(metrics::SEPARATOR)
                };
                shown.push(line.into_any_element());
            }
            shown.push(arrows(sheet, &moved.arrows));
            shown.extend(dots(sheet, &moved.dots, light));
            for id in hold.lifted() {
                // Its place stays free until it goes somewhere else.
                let scene = hold.scene();
                if !scene.is_placed(id)
                    && let Some(placed) = scene.placed(id)
                {
                    let slot = own
                        .place(placed.rect)
                        .border(metrics::LINE)
                        .border_dashed()
                        .border_color(light.muted.opacity(0.6))
                        .rounded(metrics::RADIUS);
                    shown.push(slot.into_any_element());
                }
            }
            match &moved.drop {
                Drop::Join { to, side, line } => {
                    let thick = 5. / sheet.zoom;
                    let rect = if matches!(side, Side::Left | Side::Right) {
                        Rect {
                            left: line.left - thick / 2.,
                            width: thick,
                            ..*line
                        }
                    } else {
                        Rect {
                            top: line.top - thick / 2.,
                            height: thick,
                            ..*line
                        }
                    };
                    shown.push(
                        place(rect)
                            .bg(green)
                            .rounded(metrics::S2)
                            .into_any_element(),
                    );
                    let mut args = FluentArgs::new();
                    args.set("name", self.name_of(index, *to).to_string());
                    said = Some(tr_args(
                        match side {
                            Side::Left => "slides-join-left",
                            Side::Right => "slides-join-right",
                            Side::Above => "slides-join-above",
                            Side::Below => "slides-join-below",
                        },
                        &args,
                    ));
                }
                Drop::Back => said = Some(tr("slides-back")),
                Drop::Place(rect) => {
                    if let Grip::Move { .. } = hold.grip {
                        let is_beside = folio_print::is_beside(*rect, hold.size);
                        if !is_beside {
                            let turn = slides.one().map_or(0., |id| slides.turn_of(id));
                            shown.push(outlined(sheet, *rect, turn, light.accent));
                        }
                        said = Some(if is_beside {
                            tr("slides-beside")
                        } else {
                            let mut args = FluentArgs::new();
                            args.set("left", written(rect.left));
                            args.set("top", written(rect.top));
                            tr_args("slides-at", &args)
                        });
                    } else {
                        said = Some(tr_args("slides-measures", &size_of(*rect)));
                    }
                }
                Drop::Ends(_) => {
                    let one = slides.one().and_then(|id| hold.slide.thing(id));
                    let is_line = match hold.grip {
                        Grip::Draw(drawn) => drawn.is_line(),
                        _ => one.is_some_and(|thing| thing.kind == Kind::Line),
                    };
                    said = Some(if is_line {
                        let mut args = FluentArgs::new();
                        let rect = moved.rect;
                        args.set("length", written(rect.width.hypot(rect.height)));
                        tr_args("slides-length", &args)
                    } else {
                        tr_args("slides-measures", &size_of(moved.rect))
                    });
                }
                Drop::Turn(degrees) => {
                    let mut args = FluentArgs::new();
                    args.set("degrees", degrees.to_string());
                    said = Some(tr_args("slides-turned", &args));
                }
                Drop::Around { rect, .. } => {
                    shown.push(sheet.outline(*rect, green).into_any_element());
                    let key = match hold.grip {
                        Grip::Point => "slides-points",
                        _ => "slides-around",
                    };
                    said = Some(tr(key));
                }
            }
            if let Some(image) = &hold.image {
                let lifted = hold.lifted();
                for thing in hold.things.iter().filter(|(id, _)| lifted.contains(id)) {
                    shown.push(ghost(hold, *thing, moved, image.clone(), own, sheet));
                }
            }
        }
        if let Some((first, second)) = hold.parts {
            let mut args = FluentArgs::new();
            args.set("first", first.to_string());
            args.set("second", second.to_string());
            said = Some(tr_args("slides-parts", &args));
        }
        if let Some(said) = said {
            let turns = matches!(hold.grip, Grip::Turn);
            let is_held = if turns {
                hold.keys.straight
            } else {
                hold.keys.command
            };
            let hint = (hold.has_command() && !is_held).then(|| {
                let mut args = FluentArgs::new();
                args.set(
                    "key",
                    if cfg!(target_os = "macos") {
                        "⌘"
                    } else {
                        "Ctrl"
                    },
                );
                let hint = match hold.grip {
                    Grip::Turn => "slides-turn-hint",
                    Grip::Move { .. } => "slides-layout-hint",
                    _ => "slides-exact-hint",
                };
                tr_args(hint, &args)
            });
            shown.push(label(said, hint, hold.mouse, cx));
        }
        shown
    }

    /// While the mouse has something, it has it in the whole window.
    fn watch_mouse(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moves = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    moves.update(cx, |view, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            view.slide_dragged(event.position, keys(event.modifiers, cx), cx);
                        } else {
                            // The button went up where the window did not see it.
                            view.slide_released(window, cx);
                            view.paint_look(window, cx);
                        }
                    });
                    cx.stop_propagation();
                });
                let ends = view.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        ends.update(cx, |view, cx| {
                            view.slide_dragged(event.position, keys(event.modifiers, cx), cx);
                            view.slide_released(window, cx);
                            view.paint_look(window, cx);
                        });
                        cx.stop_propagation();
                    }
                });
                let changes = view.clone();
                window.on_modifiers_changed(move |event, _, cx| {
                    changes.update(cx, |view, cx| {
                        let hold = view.slides.as_ref().and_then(|slides| slides.hold.as_ref());
                        let hold = hold.filter(|hold| hold.is_moved);
                        if let Some(mouse) = hold.map(|hold| hold.mouse) {
                            view.slide_dragged(mouse, keys(event.modifiers, cx), cx);
                        }
                    });
                });
            },
        )
        .absolute()
        .size_full()
    }
}

impl Slides {
    /// A click there is about the words of a thing, and not about how it looks.
    fn has_words_at(&self, id: Id, at: hand::Point) -> bool {
        let thing = self.current().and_then(|slide| slide.thing(id));
        let Some((thing, shown)) = thing.zip(self.shown()) else {
            return false;
        };
        let Some(placed) = shown.layout.get(id) else {
            return false;
        };
        if thing.kind == Kind::Table {
            return placed.cells.iter().any(|cell| holds(cell.rect, at));
        }
        if thing.is_empty_text() || !thing.is_framed() {
            return thing.kind.is_text();
        }
        let at = folio_print::turned(at, hand::middle(placed.rect), -thing.turn());
        let lines = &shown.print.lines(0)[placed.lines.clone()];
        let near = 4. / self.zoom();
        thing.has_words()
            && lines
                .iter()
                .any(|line| holds(hand::grown(line.bounds, near), at))
    }

    /// The handle of what is chosen at a point.
    fn grip_at(&self, at: hand::Point) -> Option<Grip> {
        let handles = self.handles();
        let handle = handles.into_iter().find(|(grip, (x, y))| {
            let near = match grip {
                Grip::Turn => TURNER / 2. + 2.,
                _ => HANDLE,
            };
            let near = near / self.zoom();
            (at.0 - x).abs() <= near && (at.1 - y).abs() <= near
        });
        let column = || self.column_edge_at(at, EDGE / self.zoom());
        handle
            .map(|(grip, _)| grip)
            .or_else(|| column().map(Grip::Column))
    }

    /// The handles of several things that have places of their own, around all of them.
    fn handles_of_all(&self) -> Vec<(Grip, hand::Point)> {
        let ids = self.free();
        let rooms = self.scene().map(|scene| {
            let rooms = ids.iter().filter_map(|id| scene.placed(*id));
            rooms.map(|placed| placed.rect).collect::<Vec<_>>()
        });
        let whole = hand::whole(rooms.unwrap_or_default());
        let whole = whole.filter(|_| ids.len() > 1 && ids.len() == self.chosen.len());
        whole.map_or(Vec::new(), |rect| {
            let rect = hand::grown(rect, RIM / self.zoom());
            [corners(rect), middles(rect)].concat()
        })
    }

    /// How far a thing is turned, also while the mouse turns it.
    fn turn_of(&self, id: Id) -> f32 {
        let held = self.hold.as_ref().and_then(Hold::preview);
        let slide = held.unwrap_or(&self.deck).slide(self.slide);
        let thing = slide.and_then(|slide| slide.thing(id));
        thing.map_or(0., Thing::turn)
    }

    /// The handles of what is chosen, and where they are.
    fn handles(&self) -> Vec<(Grip, hand::Point)> {
        let mut handles = Vec::new();
        if self.chosen.len() > 1 {
            return self.handles_of_all();
        }
        let Some((id, scene)) = self.one().zip(self.scene()) else {
            return handles;
        };
        let Some((thing, placed)) = scene.slide.thing(id).zip(scene.placed(id)) else {
            return handles;
        };
        let rect = hand::grown(placed.rect, RIM / self.zoom());
        let (x, y) = hand::middle(rect);
        let far = right(rect);
        if let Some([from, to]) = scene.ends(id) {
            // They are just beyond the ends, so that a head can be seen.
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let by = HANDLE * 0.75 / self.zoom() / dx.hypot(dy).max(1.);
            let beyond = |(x, y): hand::Point, by: f32| (x + dx * by, y + dy * by);
            for (is_last, at) in [(false, beyond(from, -by)), (true, beyond(to, by))] {
                handles.push((Grip::End { is_last }, at));
            }
            return handles;
        }
        if thing.kind == Kind::Note
            && let Some(end) = scene.pointed(id)
        {
            handles.push((Grip::Point, end));
        }
        for (is_right, at) in [(false, rect.left), (true, far)] {
            if thing.is_placed() {
                let sides = Sides {
                    left: !is_right,
                    right: is_right,
                    ..Sides::default()
                };
                handles.push((Grip::Size(sides), (at, y)));
            } else if let Some(pair) = scene.pair(id, is_right) {
                handles.push((Grip::Share(pair), (at, y)));
            }
        }
        if thing.is_placed() && (!thing.kind.is_text() || thing.shape().is_some()) {
            handles.extend(middles(rect).into_iter().skip(2));
        }
        if thing.kind != Kind::Line {
            handles.extend(corners(rect));
        }
        if thing.can_turn() {
            let above = rect.top - TURNS / self.zoom();
            handles.push((Grip::Turn, (x, above)));
        }
        let around = hand::middle(placed.rect);
        for (_, at) in &mut handles {
            *at = folio_print::turned(*at, around, self.turn_of(id));
        }
        handles
    }

    /// Draws the frame to a point and chooses what it touches. `false` if the mouse has something
    /// else.
    fn draws_frame(&mut self, to: hand::Point) -> bool {
        let Some(hold) = &self.hold else {
            return false;
        };
        let from = hold.from;
        if !matches!(hold.grip, Grip::Frame { .. }) {
            return false;
        }
        if !hold.is_moved && (to.0 - from.0).hypot(to.1 - from.1) * self.zoom() < TAKES {
            return true;
        }
        let mut chosen = hold.kept.clone();
        let touched = self.scene().map_or(Vec::new(), |scene| {
            scene.touched(hand::framed(from, to), |id| self.seen_room(id))
        });
        // A group is chosen as a whole.
        let touched = touched.into_iter().flat_map(|id| match self.current() {
            Some(slide) => slide.grouped(id),
            None => vec![id],
        });
        for id in touched {
            if !chosen.contains(&id) {
                chosen.push(id);
            }
        }
        self.choose(chosen);
        if let Some(hold) = &mut self.hold {
            hold.to = to;
            hold.is_moved = true;
        }
        true
    }

    /// Chooses the cells between where the mouse began and a point. `false` if the mouse has
    /// something else.
    fn draws_cells(&mut self, to: hand::Point) -> bool {
        let Some(hold) = self.hold.as_ref().filter(|hold| hold.grip == Grip::Cells) else {
            return false;
        };
        let by = (to.0 - hold.from.0).hypot(to.1 - hold.from.1);
        if !hold.is_moved && by * self.zoom() < TAKES {
            return true;
        }
        if let Some((cells, to)) = self.cells.zip(self.nearest_cell(to)) {
            self.cells = Some(Cells { to, ..cells });
        }
        if let Some(hold) = &mut self.hold {
            hold.is_moved = true;
        }
        true
    }

    fn choose_all(&mut self) {
        let everywhere = Rect {
            left: f32::MIN / 4.,
            top: f32::MIN / 4.,
            width: f32::MAX / 2.,
            height: f32::MAX / 2.,
        };
        let all = self
            .scene()
            .map(|scene| scene.touched(everywhere, |id| self.seen_room(id)));
        self.choose(all.unwrap_or_default());
    }

    /// Whether it lies beside a slide of which one only sees the slide.
    pub(super) fn is_out_of_sight(&self, index: usize, id: Id) -> bool {
        let shown = self.surface.seen.get(index);
        let layout = shown.and_then(|seen| Some(&seen.shown.as_ref()?.layout));
        let is_beside = |layout: &std::rc::Rc<folio_print::SlideLayout>| {
            let placed = layout.get(id);
            placed.is_some_and(|placed| folio_print::is_beside(placed.rect, layout.size))
        };
        self.around(index).is_none() && layout.is_some_and(is_beside)
    }

    /// What can be seen at a point of a slide.
    fn under(&self, index: usize, at: hand::Point) -> Option<Id> {
        let under = self.scene_of(index)?.at(at, self.zoom());
        under.filter(|id| !self.is_out_of_sight(index, *id))
    }

    fn seen_room(&self, id: Id) -> Option<Rect> {
        self.room_of(id)
            .filter(|_| !self.is_out_of_sight(self.slide, id))
    }

    /// The room that a thing takes along.
    fn room_of(&self, id: Id) -> Option<Rect> {
        self.hugged(id)
            .or_else(|| Some(self.shown()?.layout.get(id)?.rect))
    }

    /// The room of a thing, and only that of its words if it is a text in the layout: a text that
    /// leaves the layout does not take a whole column along.
    fn hugged(&self, id: Id) -> Option<Rect> {
        let shown = self.shown()?;
        let placed = shown.layout.get(id)?;
        let thing = self.current()?.thing(id)?;
        let is_framed = thing.is_framed() || thing.attributes.has("title");
        if !thing.kind.is_text() || is_framed || thing.is_placed() {
            return None;
        }
        let lines = &shown.print.lines(0)[placed.lines.clone()];
        let first = lines
            .iter()
            .map(|line| line.bounds.left)
            .fold(f32::MAX, f32::min);
        let last = lines
            .iter()
            .map(|line| right(line.bounds))
            .fold(0., f32::max);
        if last <= first {
            return None;
        }
        let rect = placed.rect;
        let is_left = placed.text.is_none_or(|text| text.alignment.is_none());
        let left = if is_left { rect.left } else { first };
        let step = self.size().0 / 64.;
        let width = ((last - left + 2.) / step).ceil() * step;
        Some(Rect {
            left,
            width: width.min(rect.width),
            ..rect
        })
    }

    fn choose_next(&mut self, forward: bool) {
        let Some(slide) = self.current() else {
            return;
        };
        let leaves = slide.root.all().into_iter();
        let leaves: Vec<_> = leaves
            .filter(|thing| !thing.kind.is_group())
            .map(|thing| thing.id)
            .collect();
        if leaves.is_empty() {
            return;
        }
        let at = leaves.iter().position(|id| Some(id) == self.chosen.last());
        let next = match (at, forward) {
            (Some(at), true) => (at + 1) % leaves.len(),
            (Some(at), false) => (at + leaves.len() - 1) % leaves.len(),
            (None, true) => 0,
            (None, false) => leaves.len() - 1,
        };
        self.choose([leaves[next]]);
    }

    /// What can be written where a text is still empty.
    fn render_empty(
        &self,
        index: usize,
        p: Palette,
        cx: &Context<DocumentView>,
    ) -> Vec<AnyElement> {
        let seen = self.surface.seen.get(index);
        let shown = seen.and_then(|seen| seen.shown.as_ref());
        let Some((slide, shown)) = self.deck.slide(index).zip(shown) else {
            return Vec::new();
        };
        let (sheet, layout) = (self.sheet(index), &shown.layout);
        let is_current = index == self.slide;
        let mut shown_texts = Vec::new();
        for thing in slide.root.all() {
            let hold = self.hold.as_ref().filter(|_| is_current);
            let held = hold.map_or(Vec::new(), Hold::lifted);
            let is_held = held.iter().any(|id| {
                let held = slide.thing(*id);
                held.is_some_and(|held| held.find(thing.id).is_some())
            });
            // The words of a shape that somebody put somewhere are not missed.
            let waits = thing.shape().is_some() && !thing.is_placed() && !thing.has_words();
            if !(thing.is_empty_text() || waits) || is_held {
                continue;
            }
            let Some(text) = shown.layout.get(thing.id).and_then(|placed| placed.text) else {
                continue;
            };
            let words = tr(match thing.kind {
                Kind::Title => "slides-write-title",
                Kind::Subtitle => "slides-write-subtitle",
                Kind::Source => "slides-write-source",
                Kind::Number => "slides-write-number",
                Kind::Note => "slides-write-note",
                _ => "slides-write-text",
            });
            let [r, g, b] = text.ink;
            let ink = rgb(u32::from_be_bytes([0, r, g, b]));
            let zoom = sheet.zoom;
            let lead = text.lead.map_or(1., |(lead, _)| lead);
            let line = folio_print::line_height(text.style) * lead;
            let mut rect = text.rect;
            if waits {
                // A shape has its words in the middle, and there are none yet.
                rect.top -= (line - rect.height) / 2.;
            }
            let shown = sheet
                .place(rect)
                .h_auto()
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(text.style.font.family())
                .when(text.bold, |text| text.font_weight(FontWeight::BOLD))
                .text_size(px(text.style.size * lead * zoom))
                .line_height(px(line * zoom))
                .text_color(Hsla::from(ink).opacity(0.38))
                .map(|shown| match text.alignment {
                    Some(folio_format::BlockAlignment::Center) => shown.text_center(),
                    Some(folio_format::BlockAlignment::Right) => shown.text_right(),
                    _ => shown,
                })
                .child(words);
            shown_texts.push(shown.into_any_element());
            let is_room = thing.kind == Kind::Text && !thing.has_fill() && !thing.is_placed();
            let is_written = self.writing.as_ref().is_some_and(|of| of.id == thing.id);
            if is_room
                && !is_written
                && self.hold.is_none()
                && let Some(room) = room_of(slide, layout, thing.id, self.size())
            {
                let below = text.rect.top + text.rect.height;
                let rooms = render_room(sheet, room, below, (index, thing.id), p, cx);
                shown_texts.splice(0..0, rooms);
            }
        }
        shown_texts
    }

    /// Around what is chosen, and around what the mouse is on.
    fn render_marks(&self, light: Palette) -> Vec<AnyElement> {
        let mut marks = Vec::new();
        let sheet = self.sheet(self.slide);
        let is_busy = self.hold.as_ref().is_some_and(|hold| hold.is_moved);
        let Some(scene) = self.scene() else {
            return marks;
        };
        let rim = RIM / sheet.zoom;
        let is_chosen = |index: usize, id| index == self.slide && self.chosen.contains(&id);
        if let Some((index, id)) = self.hover.filter(|(index, id)| !is_chosen(*index, *id))
            && !is_busy
            && self.writing.is_none()
            && let Some(placed) = self.scene_of(index).and_then(|scene| scene.placed(id))
        {
            let rect = hand::grown(placed.rect, rim);
            let slide = self.deck.slide(index);
            let turn = slide.and_then(|slide| Some(slide.thing(id)?.turn()));
            let color = light.accent.opacity(0.45);
            marks.push(outlined(self.sheet(index), rect, turn.unwrap_or(0.), color));
        }
        if let Some((index, id)) = self.hover
            && !is_busy
            && self.pen.is_some_and(Drawn::is_line)
            && let Some(scene) = self.scene_of(index)
            && let Some((thing, placed)) = scene.slide.thing(id).zip(scene.placed(id))
            && thing.kind != Kind::Line
        {
            // A line can start there.
            let places = folio_print::dots(thing, placed.rect).map(|(_, at)| (at, false));
            marks.extend(dots(self.sheet(index), &places, light));
        }
        if self
            .hold
            .as_ref()
            .is_some_and(|hold| !hold.lifted().is_empty())
        {
            return marks;
        }
        let chosen = self.chosen.iter().filter_map(|id| scene.placed(*id));
        let chosen: Vec<_> = chosen.collect();
        // The ends of one line say enough.
        let is_line = self.one().is_some_and(|id| scene.ends(id).is_some());
        for placed in chosen.iter().filter(|_| !is_line) {
            let rect = hand::grown(placed.rect, rim);
            let turn = match self.writing {
                Some(_) => 0.,
                None => self.turn_of(placed.id),
            };
            marks.push(outlined(sheet, rect, turn, light.accent));
        }
        if !self.handles_of_all().is_empty()
            && let Some(rect) = hand::whole(chosen.iter().map(|placed| placed.rect))
        {
            // They are pulled as one.
            let color = light.accent.opacity(0.5);
            let all = sheet.outline(hand::grown(rect, rim), color).border_dashed();
            marks.push(all.into_any_element());
        }
        if chosen.is_empty() {
            return marks;
        }
        let cells = match self.writing {
            Some(_) => Vec::new(),
            None => self.chosen_cells(),
        };
        if let Some(rect) = hand::whole(cells.iter().map(|cell| cell.rect)) {
            let tint = light
                .accent
                .opacity(if cells.len() > 1 { 0.12 } else { 0. });
            let around = sheet.place(rect).bg(tint).border(metrics::LINE);
            marks.push(around.border_color(light.accent).into_any_element());
        }
        if self.writing.is_some() {
            return marks;
        }
        // A note or a circle goes to this cell.
        if let Some((id, at)) = self.pointed.filter(|(id, _)| self.one() == Some(*id))
            && let Some(placed) = self.shown().and_then(|shown| shown.layout.get(id))
            && let Some(cell) = placed
                .cells
                .iter()
                .find(|cell| (cell.row, cell.column) == at)
        {
            let around = sheet.place(cell.rect).border(metrics::LINE);
            marks.push(around.border_color(light.accent).into_any_element());
        }
        marks.extend(self.render_column_edges(sheet, light));
        for (grip, (x, y)) in self.handles() {
            if let Grip::Turn = grip {
                marks.extend(
                    self.render_turner(sheet, (x, y), light)
                        .into_iter()
                        .flatten(),
                );
                continue;
            }
            let cursor = match grip {
                Grip::Size(sides) if sides.left == sides.right => CursorStyle::ResizeUpDown,
                Grip::Size(sides) if sides.top == sides.bottom => CursorStyle::ResizeLeftRight,
                Grip::Size(sides) if sides.left == sides.top => CursorStyle::ResizeUpLeftDownRight,
                Grip::Size(_) => CursorStyle::ResizeUpRightDownLeft,
                Grip::Share(_) => CursorStyle::ResizeColumn,
                _ => CursorStyle::PointingHand,
            };
            let (width, height) = match grip {
                Grip::Share(_) => (6., 24.),
                _ => (HANDLE, HANDLE),
            };
            let at = Rect {
                left: x - width / 2. / sheet.zoom,
                top: y - height / 2. / sheet.zoom,
                width: width / sheet.zoom,
                height: height / sheet.zoom,
            };
            // An end that holds on to something is full.
            let ends = self.chosen_thing().and_then(Thing::line_ends);
            let is_full = match grip {
                Grip::End { is_last } => {
                    ends.is_some_and(|ends| ends[usize::from(is_last)].name().is_some())
                }
                _ => false,
            };
            marks.push(
                sheet
                    .place(at)
                    .rounded(metrics::RADIUS_FULL)
                    .bg(if is_full { light.accent } else { white() })
                    .border(metrics::LINE)
                    .border_color(if is_full { white() } else { light.accent })
                    .cursor(cursor)
                    .into_any_element(),
            );
        }
        marks
    }

    /// The handle that turns the chosen thing, on a line that comes out of it.
    fn render_turner(&self, sheet: Sheet, at: hand::Point, p: Palette) -> Option<[AnyElement; 2]> {
        let id = self.one()?;
        let turn = self.turn_of(id);
        let foot = folio_print::turned((at.0, at.1 + TURNS / sheet.zoom), at, turn);
        let room = hand::framed(at, foot);
        let from = |(x, y): hand::Point| {
            point(
                px((x - room.left) * sheet.zoom),
                px((y - room.top) * sheet.zoom),
            )
        };
        let (top, low, color) = (from(at), from(foot), p.accent);
        let stem = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let mut line = PathBuilder::stroke(metrics::SEPARATOR);
                line.move_to(bounds.origin + top);
                line.line_to(bounds.origin + low);
                if let Ok(line) = line.build() {
                    window.paint_path(line, color);
                }
            },
        );
        let half = TURNER / 2. / sheet.zoom;
        let around = Rect {
            left: at.0 - half,
            top: at.1 - half,
            width: 2. * half,
            height: 2. * half,
        };
        let is_held = matches!(&self.hold, Some(hold) if matches!(hold.grip, Grip::Turn));
        let (ground, ink) = if is_held {
            (p.accent, white())
        } else {
            (white(), p.accent)
        };
        let handle = sheet
            .place(around)
            .flex()
            .items_center()
            .justify_center()
            .rounded(metrics::RADIUS_FULL)
            .bg(ground)
            .border(metrics::SEPARATOR)
            .border_color(p.accent)
            .cursor(CursorStyle::OpenHand)
            .child(icon(regular::TURN, metrics::S12, ink));
        Some([
            sheet.place(room).child(stem.size_full()).into_any_element(),
            handle.into_any_element(),
        ])
    }

    /// The chosen table, when a point is on its edge. What is inside is for its cells.
    fn on_rim(&self, at: hand::Point) -> Option<Id> {
        let placed = self.table()?;
        let rim = hand::grown(placed.rect, 2. * RIM / self.zoom());
        (holds(rim, at) && !cells::has_cell_at(placed, at)).then_some(placed.id)
    }

    /// The edges of the columns of the chosen table, which can be pulled.
    fn render_column_edges(&self, sheet: Sheet, light: Palette) -> Vec<AnyElement> {
        let held = self.hold.as_ref().map(|hold| hold.grip);
        let Some(placed) = self.table() else {
            return Vec::new();
        };
        let accent = light.accent;
        let edges = placed.cells.iter().filter_map(|cell| {
            let edge = right(cell.rect);
            let at = (edge, cell.rect.top + cell.rect.height / 2.);
            let column = self.column_edge_at(at, 0.5)?;
            let is_held = held == Some(Grip::Column(column));
            let width = if is_held { 2. } else { 2. * EDGE } / sheet.zoom;
            let rect = Rect {
                left: edge - width / 2.,
                width,
                ..cell.rect
            };
            let edge = sheet.place(rect).cursor(CursorStyle::ResizeColumn);
            Some(
                edge.when(is_held, |edge| edge.bg(accent))
                    .into_any_element(),
            )
        });
        let rect = placed.rect;
        let rim = 2. * RIM / sheet.zoom;
        let around = hand::grown(rect, rim);
        let beside = [rect.left - rim, right(rect)].map(|left| Rect {
            left,
            width: rim,
            ..around
        });
        let above = [rect.top - rim, hand::bottom(rect)].map(|top| Rect {
            top,
            height: rim,
            ..around
        });
        let rims = beside.into_iter().chain(above);
        let rims = rims.map(|rim| {
            let rim = sheet.place(rim).cursor(CursorStyle::OpenHand);
            rim.into_any_element()
        });
        rims.chain(edges).collect()
    }

    /// What the right button offers for what is chosen when it is pressed.
    fn menu(
        view: Entity<DocumentView>,
        p: Palette,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static + use<>
    {
        move |menu, window, cx| {
            let menu = shell::widgets::tall_menu(menu, window);
            let Some(slides) = &view.read(cx).slides else {
                return menu;
            };
            let can_comment = view.read(cx).comments_enabled();
            let is_placed = slides.has_placed();
            let cells = slides.chosen_cells();
            let (is_table, has_several) = (!cells.is_empty(), cells.len() > 1);
            let is_joined = cells.iter().any(|cell| cell.covers != (1, 1));
            let has_thing = !slides.chosen.is_empty();
            let is_all = slides.is_all();
            let has_look = slides.has_look();
            let is_grouped = slides.chosen_things().any(|thing| thing.group().is_some());
            let can_arrange = !slides.free().is_empty();
            let can_group = slides.free().len() > 1;
            let is_hidden = slides.is_hidden(slides.slide);
            let settings = cx.global::<crate::preferences::Settings>();
            let (has_guides, has_grid) = (settings.slide_guides, settings.slide_gridlines);
            let on_guide = slides.pointed_guide.is_some();
            let (has_notes, has_thumbs) = (settings.slide_notes, settings.slide_thumbnails);
            let one = slides.chosen_thing();
            let picture = one.and_then(folio_print::picture_path);
            let can_write = one.is_some_and(|thing| thing.kind.is_text());
            let is_window = one.is_some_and(|thing| thing.window().is_some());
            let item = |command: Command| command.popup_item(command.label(), p);
            let clipboard = |menu: PopupMenu| {
                menu.item(PopupMenuItem::new(tr("cut")).action(Box::new(Cut)))
                    .item(PopupMenuItem::new(tr("copy")).action(Box::new(CopyIt)))
                    .item(PopupMenuItem::new(tr("paste")).action(Box::new(Paste)))
                    .separator()
            };
            let of_slide = |menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| {
                let menu = menu.item(item(Command::NewSlide));
                super::layouts::layout_menus(menu, &view, p, window, cx)
                    .item(item(Command::DuplicateSlide))
                    .item(item(Command::HideSlide).checked(is_hidden))
                    .item(item(Command::DeleteSlide))
                    .separator()
                    .item(item(Command::Present))
                    .item(item(Command::AllSlides).checked(is_all))
            };
            if is_all {
                return of_slide(clipboard(menu), window, cx);
            }
            if !has_thing {
                let menu = menu
                    .item(PopupMenuItem::new(tr("paste")).action(Box::new(Paste)))
                    .separator()
                    .item(item(Command::InsertText))
                    .item(item(Command::InsertNumber))
                    .item(item(Command::InsertTable))
                    .item(item(Command::InsertFromSheet))
                    .item(item(Command::InsertPicture))
                    .item(item(Command::InsertSource))
                    .separator()
                    .item(item(Command::ShowFormat))
                    .item(item(Command::NewComment).disabled(!can_comment))
                    .separator();
                let menu = menu
                    .item(item(Command::SlideGuides).checked(has_guides))
                    .item(item(Command::SlideGridlines).checked(has_grid))
                    .item(item(Command::AddUprightGuide))
                    .item(item(Command::AddLevelGuide))
                    .when(on_guide, |menu| menu.item(item(Command::DeleteGuide)))
                    .separator();
                return of_slide(menu, window, cx)
                    .item(item(Command::SlideNotes).checked(has_notes))
                    .item(item(Command::SlideThumbnails).checked(has_thumbs));
            }
            let menu = clipboard(menu);
            let menu = if is_table {
                let menu = menu
                    .item(item(Command::TableInsertRowAbove))
                    .item(item(Command::TableInsertRowBelow))
                    .item(item(Command::TableInsertColumnLeft))
                    .item(item(Command::TableInsertColumnRight))
                    .separator()
                    .item(item(Command::TableDeleteRow))
                    .item(item(Command::TableDeleteColumn))
                    .separator()
                    .item(item(Command::TableSelectRow))
                    .item(item(Command::TableSelectColumn))
                    .item(item(Command::TableSelectAll))
                    .item(item(Command::TableEqualColumns))
                    .item(item(Command::TableFitColumns))
                    .separator()
                    .item(item(Command::SortUp))
                    .item(item(Command::SortDown))
                    .separator();
                match (has_several, is_joined) {
                    (false, false) => menu,
                    _ => menu
                        .item(item(Command::TableMerge).disabled(!has_several))
                        .item(item(Command::TableSplit).disabled(!is_joined))
                        .separator(),
                }
            } else {
                menu
            };
            let menu = match picture {
                Some(path) => {
                    let (view, crop) = (view.clone(), item(Command::CropPicture));
                    let (reset, alt) = (
                        item(Command::ResetPictureSize),
                        item(Command::EditPictureAlt),
                    );
                    let item = item(Command::ReplacePicture);
                    let logo = PopupMenuItem::new(tr("slides-use-as-logo"));
                    menu.item(crop)
                        .item(item)
                        .item(reset)
                        .item(alt)
                        .item(logo.on_click(move |_, window, cx| {
                            view.update(cx, |view, cx| {
                                view.set_slides_look("logo", Some(&path), window, cx);
                            });
                        }))
                        .separator()
                }
                None => menu,
            };
            let menu = menu
                .when(is_window, |menu| {
                    menu.item(item(Command::GoToNumbers))
                        .item(item(Command::InsertNote))
                        .item(item(Command::InsertCircle))
                        .separator()
                })
                .when(can_write, |menu| {
                    menu.item(item(Command::WriteInThing))
                        .item(item(Command::InsertLink))
                })
                .item(item(Command::ShowFormat))
                .item(item(Command::CopyLook))
                .item(item(Command::PasteLook).disabled(!has_look))
                .separator()
                .item(item(Command::NewComment).disabled(!can_comment))
                .separator();
            let menu = if can_arrange {
                let menu = menu
                    .item(item(Command::BringToFront))
                    .item(item(Command::BringForward))
                    .item(item(Command::SendBackward))
                    .item(item(Command::SendToBack))
                    .separator();
                let line_up = tr("slides-line-up");
                let menu = commands(menu, line_up, &crate::ribbon::LINE_UPS, p, window, cx);
                commands(menu, tr("slides-rotate"), &TURNINGS, p, window, cx)
            } else {
                menu
            };
            let menu = menu
                .when(can_group, |menu| menu.item(item(Command::GroupThings)))
                .when(is_grouped, |menu| menu.item(item(Command::UngroupThings)))
                .when(can_arrange || is_grouped, |menu| menu.separator());
            menu.when(is_placed, |menu| menu.item(item(Command::BackToLayout)))
                .item(item(Command::DuplicateThing))
                .item(item(Command::DeleteThing))
        }
    }
}

/// The room that an empty text can have: down to the next thing below it, or to the foot of
/// the slide.
fn room_of(slide: &Slide, layout: &SlideLayout, id: Id, size: (f32, f32)) -> Option<Rect> {
    let scale = size.0 / 960.;
    let rect = layout.get(id)?.rect;
    let below = slide
        .root
        .all()
        .into_iter()
        .filter(|thing| thing.id != id && !thing.kind.is_group() && !thing.is_placed());
    let below = below.filter_map(|thing| Some(layout.get(thing.id)?.rect));
    let below = below.filter(|other| {
        let is_beside = other.left >= right(rect) || right(*other) <= rect.left;
        other.top >= hand::bottom(rect) - 1. && !is_beside
    });
    let foot = size.1 - 46. * scale;
    let end = below
        .map(|other| other.top - 10. * scale)
        .fold(foot, f32::min);
    let height = end - rect.top;
    (height > rect.height + 24. * scale).then_some(Rect { height, ..rect })
}

/// Shows that room: a click in it writes there, and it can also become something else.
fn render_room(
    sheet: Sheet,
    room: Rect,
    below: f32,
    (index, id): (usize, Id),
    p: Palette,
    cx: &Context<DocumentView>,
) -> Vec<AnyElement> {
    let choose = move |view: &mut DocumentView, window: &mut Window, cx: &mut Context<_>| {
        cx.stop_propagation();
        view.finish_writing(window, cx);
        view.go_to_slide(index, window, cx);
        if let Some(slides) = &mut view.slides {
            slides.choose([id]);
        }
    };
    let others = [
        Command::InsertTable,
        Command::InsertFromSheet,
        Command::InsertPicture,
    ];
    let others = others.into_iter().map(|command| {
        let label = command.label();
        let hint = label.clone();
        div()
            .id((label.clone(), id as usize))
            .role(Role::Button)
            .aria_label(label)
            .p(metrics::S8)
            .rounded(metrics::RADIUS)
            .hover(|other| other.bg(gpui_kit::black().opacity(0.06)))
            .cursor_pointer()
            .tooltip(move |window, cx| tooltip(hint.clone(), cx).build(window, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, window, cx| {
                    choose(view, window, cx);
                    window.dispatch_action(command.action(), cx);
                }),
            )
            .children(command.icon(p).map(|icon| icon.render(metrics::S24)))
    });
    let inner = Rect {
        top: below,
        height: room.top + room.height - below,
        ..room
    };
    let line = gpui_kit::black().opacity(0.14);
    let around = hand::grown(room, metrics::S6.as_f32() / sheet.zoom);
    let around = sheet.outline(around, line).border_dashed();
    let inner = sheet
        .place(inner)
        .flex()
        .items_center()
        .justify_center()
        .gap(metrics::S4)
        .cursor_text()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, window, cx| {
                choose(view, window, cx);
                view.write_in(id, None, Caret::End, window, cx);
            }),
        )
        .children(others.collect::<Vec<_>>());
    vec![around.into_any_element(), inner.into_any_element()]
}

const TURNINGS: [Command; 4] = [
    Command::RotateRight,
    Command::RotateLeft,
    Command::FlipAcross,
    Command::FlipDown,
];

/// Commands that are in a menu of their own.
fn commands(
    menu: PopupMenu,
    label: SharedString,
    commands: &'static [Command],
    p: Palette,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    menu.submenu(label, window, cx, move |menu, _, _| {
        commands.iter().fold(menu, |menu, command| {
            menu.item(command.popup_item(command.label(), p))
        })
    })
}

/// The handles at the corners of a room.
fn corners(rect: Rect) -> Vec<(Grip, hand::Point)> {
    let mut handles = Vec::new();
    for (is_right, across) in [(false, rect.left), (true, right(rect))] {
        for (is_low, down) in [(false, rect.top), (true, hand::bottom(rect))] {
            let sides = Sides {
                left: !is_right,
                right: is_right,
                top: !is_low,
                bottom: is_low,
            };
            handles.push((Grip::Size(sides), (across, down)));
        }
    }
    handles
}

/// The handles in the middle of its sides: left, right, top and bottom.
fn middles(rect: Rect) -> Vec<(Grip, hand::Point)> {
    let none = Sides::default();
    let (x, y) = hand::middle(rect);
    let (left, top) = (Sides { left: true, ..none }, Sides { top: true, ..none });
    let far = Sides {
        right: true,
        ..none
    };
    let low = Sides {
        bottom: true,
        ..none
    };
    vec![
        (Grip::Size(left), (rect.left, y)),
        (Grip::Size(far), (right(rect), y)),
        (Grip::Size(top), (x, rect.top)),
        (Grip::Size(low), (x, hand::bottom(rect))),
    ]
}

/// What says that things are in line, or of the same size.
const PINK: Hsla = Hsla {
    h: 0.91,
    s: 0.72,
    l: 0.56,
    a: 1.,
};

/// Lengths that are the same, each with a head at both ends.
fn arrows(sheet: Sheet, arrows: &[hand::Arrow]) -> AnyElement {
    let ends = |arrow: &hand::Arrow| {
        let point = |along: f32| match arrow.is_upright {
            true => (arrow.at, along),
            false => (along, arrow.at),
        };
        let bounds = sheet.on_screen(hand::framed(point(arrow.from), point(arrow.to)));
        (arrow.is_upright, bounds.origin, bounds.bottom_right())
    };
    let arrows: Vec<_> = arrows.iter().map(ends).collect();
    let paint = move |_: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        for (is_upright, from, to) in arrows {
            let mut line = PathBuilder::stroke(metrics::SEPARATOR);
            line.move_to(from);
            line.line_to(to);
            let length = if is_upright {
                to.y - from.y
            } else {
                to.x - from.x
            };
            let head = metrics::S4.min(length / 2.);
            let mut heads = PathBuilder::fill();
            for (tip, back) in [(from, head), (to, -head)] {
                let (along, half) = (back, head / 2.);
                let corner = |half: Pixels| match is_upright {
                    true => tip + point(half, along),
                    false => tip + point(along, half),
                };
                heads.move_to(tip);
                heads.line_to(corner(half));
                heads.line_to(corner(-half));
                heads.close();
            }
            for path in [line, heads] {
                if let Ok(path) = path.build() {
                    window.paint_path(path, PINK);
                }
            }
        }
    };
    canvas(|_, _, _| (), paint)
        .absolute()
        .size_full()
        .into_any_element()
}

/// Where a line can hold on to a thing. One that it holds on to is full.
fn dots(sheet: Sheet, dots: &[(hand::Point, bool)], light: Palette) -> Vec<AnyElement> {
    let dot = |((x, y), is_on): &(hand::Point, bool)| {
        let radius = if *is_on { 5. } else { 3.5 } / sheet.zoom;
        let rect = Rect {
            left: x - radius,
            top: y - radius,
            width: 2. * radius,
            height: 2. * radius,
        };
        let dot = sheet.place(rect).rounded(metrics::RADIUS_FULL);
        let dot = dot.border(metrics::LINE).border_color(light.accent);
        dot.bg(if *is_on { light.accent } else { white() })
            .into_any_element()
    };
    dots.iter().map(dot).collect()
}

/// An outline around a room, which may be turned.
pub(super) fn outlined(sheet: Sheet, rect: Rect, turn: f32, color: Hsla) -> AnyElement {
    if turn == 0. {
        return sheet.outline(rect, color).into_any_element();
    }
    let middle = hand::middle(rect);
    let room = folio_print::turned_room(rect, turn);
    let corners = [
        (rect.left, rect.top),
        (right(rect), rect.top),
        (right(rect), hand::bottom(rect)),
        (rect.left, hand::bottom(rect)),
    ];
    let corners = corners.map(|corner| {
        let (x, y) = folio_print::turned(corner, middle, turn);
        let at = |at: f32, from: f32| px((at - from) * sheet.zoom);
        point(at(x, room.left), at(y, room.top))
    });
    let paint = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let mut line = PathBuilder::stroke(metrics::LINE);
            line.move_to(bounds.origin + corners[0]);
            for corner in &corners[1..] {
                line.line_to(bounds.origin + *corner);
            }
            line.close();
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        },
    );
    sheet
        .place(room)
        .child(paint.size_full())
        .into_any_element()
}

/// Takes a thing from a slide. A group may have become a part of another one when the thing
/// before it went, and then its things go.
fn take_away(slide: &mut Slide, thing: &Thing) {
    if !slide.remove(thing.id) {
        for thing in &thing.things {
            take_away(slide, thing);
        }
    }
}

/// A thing in the hand: the part of the page that it was. When it would join others it gets
/// smaller, so that they can be seen.
fn ghost(
    hold: &Hold,
    (id, start): (Id, Rect),
    moved: &Moved,
    (image, shows): (Arc<RenderImage>, Rect),
    own: Sheet,
    sheet: Sheet,
) -> AnyElement {
    let room = sheet.room;
    let turn = hold.slide.thing(id).map_or(0., Thing::turn);
    let kind = hold.slide.thing(id).map(|thing| &thing.kind);
    let is_joining = matches!(moved.drop, Drop::Join { .. });
    // It is as far from the others as it was.
    let to = Rect {
        left: start.left + moved.rect.left - hold.start.left,
        top: start.top + moved.rect.top - hold.start.top,
        ..start
    };
    let flat = sheet.on_screen(to);
    let start = own.on_screen(folio_print::turned_room(start, turn));
    let rect = sheet.on_screen(folio_print::turned_room(to, turn));
    if let Some(thing) = hold.slide.thing(id)
        && matches!(kind, Some(Kind::Circle | Kind::Frame))
        && let Some(line) = thing.border()
    {
        // Only the line, and not what it goes around.
        let color = line.color.map_or([0; 3], |color| color.with(hold.accent));
        let color = super::format::ink(color);
        let thickness = line.style.weight.points();
        return div()
            .absolute()
            .left(rect.left() - room.left())
            .top(rect.top() - room.top())
            .w(rect.size.width)
            .h(rect.size.height)
            .border(px(thickness * sheet.zoom))
            .border_color(color)
            .when(kind == Some(&Kind::Circle), |ghost| {
                ghost.rounded(metrics::RADIUS_FULL)
            })
            .when(line.style.pattern != Pattern::Solid, |ghost| {
                ghost.border_dashed()
            })
            .into_any_element();
    }
    if let Some(form) = hold.slide.thing(id).filter(|_| !is_joining)
        && let Some(ghost) = ghost_of_form(hold, form, flat, &image, own.on_screen(shows), own)
    {
        return ghost
            .left(flat.left() - room.left())
            .top(flat.top() - room.top())
            .into_any_element();
    }
    let longest = moved.rect.width.max(moved.rect.height) * sheet.zoom;
    let small = if is_joining {
        (190. / longest).min(0.6)
    } else {
        1.
    };
    // It shrinks towards the mouse.
    let mouse = hold.mouse;
    let origin = mouse + (rect.origin - mouse) * small;
    let shows = own.on_screen(shows);
    let offset = (shows.origin - start.origin) * small;
    let page = shows.size;
    div()
        .absolute()
        .left(origin.x - room.left())
        .top(origin.y - room.top())
        .w(rect.size.width * small)
        .h(rect.size.height * small)
        .opacity(if is_joining { 0.6 } else { 0.94 })
        .bg(white())
        .shadow_md()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let whole = Bounds::new(bounds.origin + offset, page.map(|side| side * small));
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        let _ =
                            window.paint_image(whole, whole, Corners::default(), image, 0, false);
                    });
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// A shape or a line in the hand has nothing around it: its form, and its words from the page.
fn ghost_of_form(
    hold: &Hold,
    thing: &Thing,
    rect: Bounds<Pixels>,
    image: &Arc<RenderImage>,
    page: Bounds<Pixels>,
    own: Sheet,
) -> Option<Div> {
    let scene = hold.scene();
    let placed = scene.placed(thing.id)?;
    let accent = hold.accent;
    let border = thing.border();
    let color = border.map(|line| line.color.map_or([0; 3], |color| color.with(accent)));
    let color = color.map(super::format::ink);
    let style = border.map_or(LineStyle::THIN, |line| line.style);
    let (thickness, dash) = (style.weight.points(), style.pattern);
    let ghost = div().absolute().w(rect.size.width).h(rect.size.height);
    let zoom = own.zoom;
    if let Some([from, to]) = scene.ends(thing.id) {
        let color = color?;
        let of = move |(x, y): hand::Point| (x - placed.rect.left, y - placed.rect.top);
        let (from, to) = (of(from), of(to));
        let (has_first, has_last) = thing.heads();
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            let at = |(x, y): hand::Point| bounds.origin + point(px(x * zoom), px(y * zoom));
            let mut line = pen(thickness, dash, zoom);
            line.move_to(at(from));
            line.line_to(at(to));
            let mut paths = vec![line];
            for (has_head, from, to) in [(has_last, from, to), (has_first, to, from)] {
                let head = folio_print::arrow_head(from, to, thickness);
                if let Some([tip, left, right]) = head.filter(|_| has_head) {
                    let mut path = PathBuilder::fill();
                    path.move_to(at(tip));
                    path.line_to(at(left));
                    path.line_to(at(right));
                    path.close();
                    paths.push(path);
                }
            }
            for path in paths.into_iter().filter_map(|path| path.build().ok()) {
                window.paint_path(path, color);
            }
        };
        return Some(ghost.child(canvas(|_, _, _| (), paint).size_full()));
    }
    thing.shape()?;
    let turn = thing.turn();
    let opacity = thing.attributes.opacity();
    let fill = thing.attributes.fill(accent).map(|fill| {
        let ink = |color| super::format::ink(color).opacity(opacity);
        let fade = fill
            .fade
            .and_then(|(to, way)| super::format::fade_paint(ink(fill.color), ink(to), way));
        fade.unwrap_or_else(|| ink(fill.mean()).into())
    });
    let outline = thing.outline(placed.rect.width, placed.rect.height)?;
    let middle = (placed.rect.width / 2., placed.rect.height / 2.);
    let start = own.on_screen(placed.rect).origin;
    // The words are a part of the picture of the page, in pieces if they are turned.
    let text = placed.text.filter(|_| thing.has_words());
    let text = text.map(|text| hand::grown(text.rect, 1.));
    let pieces = text.map_or(Vec::new(), |text| match turn {
        0. => vec![text],
        _ => pieces(text),
    });
    let words = pieces.into_iter().map(|piece| {
        let middle = hand::middle(placed.rect);
        let at = folio_print::turned(hand::middle(piece), middle, turn);
        let from = hand::middle(piece);
        let piece = Rect {
            left: piece.left + at.0 - from.0,
            top: piece.top + at.1 - from.1,
            ..piece
        };
        let room = own.on_screen(folio_print::turned_room(piece, turn));
        Bounds::new(room.origin - start, room.size)
    });
    let words: Vec<_> = words.collect();
    let (offset, size) = (page.origin - start, page.size);
    let image = image.clone();
    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        use slide_format::Step;
        let at = |at: hand::Point| {
            let (x, y) = folio_print::turned(at, middle, turn);
            bounds.origin + point(px(x * zoom), px(y * zoom))
        };
        let way = |mut path: PathBuilder| {
            path.move_to(at(outline.start));
            for step in &outline.steps {
                match *step {
                    Step::Line(to) => path.line_to(at(to)),
                    Step::Curve(a, b, to) => path.cubic_bezier_to(at(to), at(a), at(b)),
                }
            }
            if !outline.is_open {
                path.close();
            }
            path.build().ok()
        };
        if let Some((path, fill)) = way(PathBuilder::fill()).zip(fill) {
            window.paint_path(path, fill);
        }
        if let Some((path, border)) = way(pen(thickness, dash, zoom)).zip(color) {
            window.paint_path(path, border);
        }
        for words in &words {
            let bounds_of = Bounds::new(bounds.origin + words.origin, words.size);
            let whole = Bounds::new(bounds.origin + offset, size);
            let mask = ContentMask { bounds: bounds_of };
            window.with_content_mask(Some(mask), |window| {
                let image = image.clone();
                let _ = window.paint_image(whole, whole, Corners::default(), image, 0, false);
            });
        }
    };
    Some(ghost.child(canvas(|_, _, _| (), paint).size_full()))
}

/// A room in small pieces.
fn pieces(room: Rect) -> Vec<Rect> {
    let side = (room.width * room.height / 200.).sqrt().max(6.);
    let (across, down) = ((room.width / side).ceil(), (room.height / side).ceil());
    let (width, height) = (room.width / across, room.height / down);
    let all = (0..down as usize).flat_map(|y| (0..across as usize).map(move |x| (x, y)));
    let piece = |(x, y)| Rect {
        left: room.left + x as f32 * width,
        top: room.top + y as f32 * height,
        width,
        height,
    };
    all.map(piece).collect()
}

/// A line as thick as it is on the page.
fn pen(thickness: f32, dash: Pattern, zoom: f32) -> PathBuilder {
    let line = PathBuilder::stroke(px(thickness * zoom));
    match dash.lengths(thickness) {
        Some(lengths) => line.dash_array(&lengths.map(|length| px(length * zoom))),
        None => line,
    }
}

/// Says beside the mouse what happens when it lets go, and which key does something else.
fn label(
    said: SharedString,
    hint: Option<SharedString>,
    mouse: Point<Pixels>,
    cx: &App,
) -> AnyElement {
    let at = mouse + point(metrics::S16, metrics::S24);
    let ink = hsla(0., 0., 0.13, 0.95);
    let shown = div()
        .id("slide-drag-label")
        .test_support()
        .px(metrics::S8)
        .py(metrics::S4)
        .rounded(metrics::RADIUS_POPOVER)
        .bg(ink)
        .shadow_md()
        .text_size(metrics::text_small(cx))
        .text_color(white())
        .whitespace_nowrap()
        .child(said)
        .children(hint.map(|hint| div().text_color(white().opacity(0.7)).child(hint)));
    deferred(
        anchored()
            .position(at)
            .snap_to_window_with_margin(metrics::S8)
            .child(shown),
    )
    .into_any_element()
}
