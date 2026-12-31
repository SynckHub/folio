//! The page that holds the sections of a tab, one under another.
use std::{
    cell::Cell,
    panic,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    base::{ScrollBounce, ScrollbarHandle},
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};
use sheet_core::{Axis, Block, Id, Searched};
use sheet_format::{Cells, MAX_COLUMNS, MAX_ROWS};
use shell::{
    PageScrollbar,
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{CommandIcon, button, icon, tooltip},
};

use super::{
    BookView, Brush,
    panes::Pane,
    pointer::{Drag, is_click},
};
use crate::{
    Look,
    commands::Command,
    frame::{GridFrame, Hit},
    l10n::{tr, tr_count},
    paint::{Overlay, Paint},
    shape::Sort,
};

/// The paper, inside the desk around it.
const DESK: f32 = 8.;
const RIGHT: f32 = 20.;
const TOP: f64 = 14.;
const GAP: f64 = 24.;
/// Under what is folded away.
const FOLDED_GAP: f64 = 6.;
pub(super) const TITLE: f64 = 30.;
const END: f64 = 200.;
/// The button to insert something and the bar to dictate with float over the end of the page. Where one is stays above them.
const DOCK: f64 = DOCK_HEIGHT + 2. * DOCK_GAP;
const DOCK_HEIGHT: f64 = 32.;
const DOCK_GAP: f64 = 8.;
/// How many empty rows one sees after the end of the grid where one is. Whoever goes down to
/// the last of them gets one more at a time.
const TAIL: u32 = 5;

#[derive(Clone, Default)]
pub(crate) struct PageScroll(Rc<Scrolled>);

#[derive(Default)]
struct Scrolled {
    viewport: Cell<Bounds<Pixels>>,
    top: Cell<f64>,
    height: Cell<f64>,
    /// The top that was seen last.
    seen: Cell<f64>,
    swipe: Cell<Swipe>,
    /// When the wheel or the trackpad last said something.
    swiped: Cell<Option<Instant>>,
}

/// Where a swipe goes, until the next one begins.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Swipe {
    /// Down the page, or nowhere yet.
    #[default]
    Page,
    /// Sideways over a grid. It began so, and keeps to it.
    Grid,
    /// Sideways for as long as the shift key is held.
    Shift,
}

/// A pause this long begins another swipe, as in the kit's own scrolling. A
/// mouse says nothing else about where one ends.
const SWIPE_GAP: Duration = Duration::from_millis(250);

/// The page as [`ScrollBounce`] sees it. While a swipe goes sideways it has
/// nowhere to scroll, so it takes no part in it. One must not stop a swipe that
/// it has taken: it would wait for the rest of it, and never scroll again.
#[derive(Clone)]
struct DownThePage(PageScroll);

impl ScrollbarHandle for DownThePage {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        self.0.offset()
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.0.set_offset(offset);
    }

    fn content_size(&self) -> Size<Pixels> {
        match self.0.swipe() {
            Swipe::Page => self.0.content_size(),
            Swipe::Grid | Swipe::Shift => self.0.viewport_bounds().size,
        }
    }
}

/// How far a grid went sideways.
#[derive(Clone, Default)]
pub(super) struct SidewaysScroll(Rc<Along>);

#[derive(Default)]
struct Along {
    at: Cell<f64>,
    most: Cell<f64>,
    viewport: Cell<Bounds<Pixels>>,
}

impl SidewaysScroll {
    pub fn at(&self) -> f64 {
        self.0.at.get()
    }

    pub fn set(&self, at: f64) {
        self.0.at.set(at);
    }
}

impl ScrollbarHandle for SidewaysScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.viewport.get()
    }

    fn offset(&self) -> Point<Pixels> {
        point(px(-self.at() as f32), Pixels::ZERO)
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        self.set(f64::from(-offset.x).clamp(0., self.0.most.get()));
    }

    fn content_size(&self) -> Size<Pixels> {
        let seen = self.viewport_bounds().size;
        size(seen.width + px(self.0.most.get() as f32), seen.height)
    }
}

impl PageScroll {
    pub fn top(&self) -> f64 {
        self.0.top.get()
    }

    pub fn height_seen(&self) -> f64 {
        f64::from(self.0.viewport.get().size.height)
    }

    pub fn set_top(&self, top: f64) {
        self.0.top.set(top.max(0.));
    }

    pub(super) fn swipe(&self) -> Swipe {
        self.0.swipe.get()
    }

    pub(super) fn set_swipe(&self, swipe: Swipe) {
        self.0.swipe.set(swipe);
    }

    /// Notes that the wheel moved, and whether another swipe began with it.
    pub(super) fn begins_swipe(&self, event: &ScrollEvent, now: Instant) -> bool {
        let last = self.0.swiped.replace(Some(now));
        event.touch_phase == TouchPhase::Started
            || last.is_none_or(|last| now.saturating_duration_since(last) >= SWIPE_GAP)
    }

    fn fit(&self, viewport: Bounds<Pixels>, height: f64) {
        self.0.viewport.set(viewport);
        self.0.height.set(height);
        let most = (height - f64::from(viewport.size.height)).max(0.);
        self.0.top.set(self.top().clamp(0., most));
    }
}

impl ScrollbarHandle for PageScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.viewport.get()
    }

    fn offset(&self) -> Point<Pixels> {
        point(Pixels::ZERO, px(-self.top() as f32))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        // By how much, so that nothing is lost far down a long list.
        let by = f64::from(self.offset().y - offset.y);
        self.set_top(self.top() + by);
    }

    fn content_size(&self) -> Size<Pixels> {
        size(
            self.0.viewport.get().size.width,
            px(self.0.height.get() as f32),
        )
    }
}

/// Where a block stands, from the top of the page.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    pub block: usize,
    pub id: Option<Id>,
    pub top: f64,
    pub height: f64,
    pub folded: bool,
}

/// What stays at a height of the page while the zoom changes.
#[derive(Clone, Copy)]
pub(super) struct Stays {
    block: usize,
    place: Within,
    /// How far down the page one sees it.
    down: f64,
}

#[derive(Clone, Copy)]
enum Within {
    /// So far down the block.
    Block(f64),
    /// In the cells: a row and a column, and which part of the way into each. The cells are in
    /// whole pixels, so that only they say where the same place is at another size.
    Cells {
        id: Id,
        row: (u32, f64),
        column: (u32, f64),
        /// How far from the left one sees it.
        along: f64,
    },
}

/// What the last frame showed.
#[derive(Default)]
pub(crate) struct PageFrame {
    pub card: Bounds<Pixels>,
    pub places: Vec<Place>,
    pub grids: Vec<Rc<GridFrame>>,
    /// Where the sections of charts stand, which have no cells.
    pub charts: Vec<Rc<GridFrame>>,
    /// Where the box is in which one types.
    pub typing: Option<Bounds<Pixels>>,
    pub hovered: Option<(Id, Hit)>,
    pub on_arrow: bool,
}

impl PageFrame {
    pub fn grid(&self, id: Id) -> Option<&Rc<GridFrame>> {
        self.grids.iter().find(|frame| frame.id() == id)
    }

    /// What things lie on: the grids, and the sections of charts.
    pub fn with_things(&self) -> impl Iterator<Item = &Rc<GridFrame>> {
        let grids = self.grids.iter();
        let grids = grids.filter(|frame| frame.shape.sort == Sort::Grid);
        grids.chain(&self.charts)
    }
}

/// What stands over a block.
struct Heading {
    sign: (&'static str, CommandFamily),
    name: SharedString,
    about: SharedString,
    problem: Option<SharedString>,
}

type Child = (Point<Pixels>, Size<AvailableSpace>, AnyElement);

impl BookView {
    pub(super) fn page(&self, pane: &Pane, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (view, is_low) = (cx.entity(), pane.is_low);
        // Before the page, so that it knows of a swipe first.
        let swipes = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        view.update(cx, |view, cx| {
                            view.in_pane(is_low, |view| view.wheel_turns(event, cx));
                        });
                    }
                });
            },
        );
        let page = ScrollBounce::new(
            ("page-scroll", usize::from(is_low)),
            &DownThePage(pane.scroll.clone()),
            PageElement {
                view: cx.entity(),
                is_low,
            },
        );
        div()
            .id(if is_low { "lower-page" } else { "page" })
            .size_full()
            .on_drag_move(
                cx.listener(move |view, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    let at = event.event.position;
                    if event.bounds.contains(&at) {
                        view.in_pane(is_low, |view| view.files_over(Some(at), cx));
                    }
                }),
            )
            .on_file_drop_exit(cx.listener(|view, _, _, cx| view.files_over(None, cx)))
            .on_drop(cx.listener(move |view, files: &ExternalPaths, window, cx| {
                view.go_to_pane(is_low, window, cx);
                view.drop_files(files.paths().to_vec(), window.mouse_position(), window, cx);
            }))
            .child(swipes.absolute().size_0())
            .child(page)
    }

    fn left(&self) -> Pixels {
        px(super::fold::MARGIN) + metrics::S8
    }

    /// Leaves what is at a place there, although all is so many times larger.
    pub(super) fn stay_at(&mut self, at: Point<Pixels>, ratio: f64) {
        let stays = self.pane.stays.take().or_else(|| {
            let down = f64::from(at.y - self.pane.frame.card.top());
            let y = self.pane.scroll.top() + down;
            let mut places = self.pane.frame.places.iter().rev();
            let place = places.find(|place| place.top <= y && place.height > 0.)?;
            let mut grids = self.pane.frame.grids.iter();
            let body = |frame: &&Rc<GridFrame>| {
                let body = frame.body();
                frame.clip.contains(&at) && at.x > body.x && at.y > body.y
            };
            let cells = grids.find(body).map(|frame| {
                let part = |axis: &Axis, far: f64| {
                    let index = axis.at(far);
                    let size = axis.size(index).max(1.);
                    (index, (far - axis.start(index)) / size)
                };
                let shape = &frame.shape;
                let along = f64::from(at.x - frame.left);
                let far = f64::from(at.y) - frame.top - shape.letters;
                Within::Cells {
                    id: frame.id(),
                    row: part(&shape.rows, far),
                    column: part(&shape.columns, along + frame.scroll - shape.numbers),
                    along,
                }
            });
            Some(Stays {
                block: place.block,
                place: cells.unwrap_or(Within::Block(y - place.top)),
                down,
            })
        });
        self.pane.stays = stays.map(|mut stays| {
            // The title over a block has one size.
            if let Within::Block(down) = &mut stays.place {
                *down = down.min(TITLE) + (*down - TITLE).max(0.) * ratio;
            }
            stays
        });
    }

    /// How far down its block something is at the zoom now. A grid goes sideways to it.
    fn within(&mut self, place: Within, window: &Window) -> Option<f64> {
        let (id, row, column, along) = match place {
            Within::Block(down) => return Some(down),
            Within::Cells {
                id,
                row,
                column,
                along,
            } => (id, row, column, along),
        };
        let shape = self.shape(id, window)?;
        let far =
            |axis: &Axis, (index, part): (u32, f64)| axis.start(index) + axis.size(index) * part;
        let sideways = shape.numbers + far(&shape.columns, column) - along;
        self.along(id).set(sideways.max(0.));
        Some(TITLE + shape.letters + far(&shape.rows, row))
    }

    /// Finds the place of everything and makes the elements that are seen.
    fn place(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Child> {
        self.set_painter(cx);
        self.keep_arrows();
        self.sync_texts(window, cx);
        self.sync_marks(cx);
        self.refresh_find(window, cx);
        self.unfold_focused(window, cx);
        if self.pane.reveal
            && let Some(selected) = &self.selected
        {
            self.unfold_section(selected.id);
        }
        let card = Bounds::from_corners(
            bounds.origin + point(px(DESK), Pixels::ZERO),
            point(bounds.right() - px(DESK), bounds.bottom()),
        );
        let left = card.left() + self.left();
        let right = (card.right() - px(RIGHT)).max(left + px(80.));
        let text_width = match cx.global::<Look>().text_width {
            Some(width) => (right - left).min(px(width * self.zoom)),
            None => right - left,
        };

        let blocks: Vec<_> = self
            .blocks()
            .iter()
            .enumerate()
            .filter_map(|(index, block)| match block {
                Block::Section(section) => Some((index, Some(section.id))),
                Block::Broken(..) => Some((index, None)),
                Block::Space(_) => None,
            })
            .collect();
        // The grid where one is goes on to the right and down, for ever if
        // nothing stands under it.
        let here = self.selected.as_ref().map(|selected| selected.id);
        let last_block = blocks.last().and_then(|(_, id)| *id);
        let open = here.filter(|id| {
            last_block == Some(*id)
                && self.sort_of(*id) == Some(Sort::Grid)
                && !self.is_section_folded(*id)
        });
        let height_seen = f64::from(card.size.height);
        let mut is_under = false;
        let mut top = TOP;
        let mut places = Vec::new();
        for (index, id) in &blocks {
            let (index, folded) = (*index, self.is_folded(*index));
            let height = match id {
                _ if folded => TITLE,
                Some(id) if self.is_buttons(*id) => {
                    is_under |= here == Some(*id);
                    let room = size((right - left).into(), AvailableSpace::MinContent);
                    let mut lines = self.buttons_element(*id, cx);
                    TITLE + f64::from(lines.layout_as_root(room, window, cx).height)
                }
                Some(id) if !self.is_words(*id) => {
                    // What one clicks stays under the pointer: a grid above it
                    // has the rows it had, until it is out of sight.
                    if is_under {
                        self.pane.tails.remove(id);
                    }
                    is_under |= here == Some(*id);
                    let mut height =
                        self.section_height(*id, open, top, card, right - left, window);
                    if here != Some(*id)
                        && top + height <= self.pane.scroll.top()
                        && self.pane.tails.remove(id).is_some()
                    {
                        let with_tail = height;
                        height = self.section_height(*id, open, top, card, right - left, window);
                        self.pane
                            .scroll
                            .set_top(self.pane.scroll.top() + height - with_tail);
                    }
                    height
                }
                _ => {
                    is_under |= here.is_some() && here == *id;
                    TITLE + self.text_height(self.key(index), text_width, window, cx)
                }
            };
            places.push(Place {
                block: index,
                id: *id,
                top,
                height,
                folded,
            });
            top += height + if folded { FOLDED_GAP } else { GAP };
        }
        let fit = |view: &Self| {
            let further = match open {
                Some(_) => view.pane.scroll.top() + 2. * height_seen,
                // Nothing moves because the page got shorter, if one still sees
                // the end of it.
                None => view.pane.scroll.0.seen.get().min(top - height_seen / 2.) + height_seen,
            };
            view.pane.scroll.fit(card, (top + END).max(further));
        };
        fit(self);
        if self.is_here() {
            self.pull(card, window, cx);
            fit(self);
        }
        self.show_selection(&places, card, (left, right), window);
        if let Some(block) = self.pane.added.take()
            && let Some(place) = places.iter().find(|place| place.block == block)
        {
            self.show_block(place, DOCK);
        }
        if let Some(block) = self.pane.to_top.take()
            && let Some(place) = places.iter().find(|place| place.block == block)
        {
            self.pane.scroll.set_top(place.top - TOP);
        }
        if let Some(stays) = self.pane.stays.take()
            && let Some(place) = places.iter().find(|place| place.block == stays.block)
        {
            let top = place.top - stays.down;
            if let Some(within) = self.within(stays.place, window) {
                self.pane.scroll.set_top(top + within);
            }
        }
        fit(self);
        if let Some(id) = open
            && let Some(place) = places.iter().find(|place| place.id == Some(id))
        {
            self.show_more(id, true, place.top, height_seen, right - left, window);
        }

        let scrolled = self.pane.scroll.top();
        self.pane.scroll.0.seen.set(scrolled);
        let on_screen = |top: f64| f64::from(card.top()) + top - scrolled;
        let (first, last) = (scrolled, scrolled + f64::from(card.size.height));
        let with_caret = self.block_with_caret(window, cx);
        let mut children: Vec<Child> = Vec::new();
        let (mut grids, mut charts, mut bars) = (Vec::new(), Vec::new(), Vec::new());
        let mut after_folded = false;
        for place in &places {
            // The strip above a block, where something can be put.
            if !after_folded && place.top > first - GAP && place.top - GAP < last {
                let at = point(left, px((on_screen(place.top) - GAP) as f32));
                let strip = self.insert_strip(place.block, cx);
                children.push((at, fixed(right - left, px(GAP as f32)), strip));
            }
            after_folded = place.folded;
            if place.top + place.height < first || place.top > last {
                continue;
            }
            let y = on_screen(place.top);
            let title = px(TITLE as f32);
            let is_here = with_caret == Some(place.block);
            let margin = self.margin(place.block, cx);
            let room = fixed(px(super::fold::MARGIN), px(place.height as f32));
            children.push((point(card.left(), px(y as f32)), room, margin));
            if let Some(id) = place.id.filter(|id| self.is_note(*id)) {
                self.know_note(id, window, cx);
            }
            if y + TITLE > f64::from(card.top()) {
                let at = point(left, px(y as f32));
                let element = self.title(place.block, is_here, cx);
                children.push((at, fixed(right - left, title), element));
            }
            if place.folded {
                continue;
            }
            if let Some(id) = place.id.filter(|id| self.is_buttons(*id)) {
                let at = point(left, px((y + TITLE) as f32));
                let room = fixed(right - left, px((place.height - TITLE) as f32));
                children.push((at, room, self.buttons_element(id, cx)));
                continue;
            }
            let Some(id) = place.id.filter(|id| !self.is_words(*id)) else {
                let at = point(left, px((y + TITLE) as f32));
                let room = fixed(text_width, px((place.height - TITLE) as f32));
                let element = self.text_element(self.key(place.block), place.block, cx);
                children.push((at, room, element));
                continue;
            };
            let Some(shape) = self.shape(id, window) else {
                continue;
            };
            let sideways = self.along(id);
            let most = GridFrame::most_scroll(&shape, right - left);
            sideways.set(sideways.at().clamp(0., most));
            let foot = px(shape.foot(self.zoom) as f32);
            let mut room = card;
            room.size.height -= foot;
            let along = sideways.at();
            let frame = GridFrame::new(shape, (left, right), y + TITLE, room, along);
            if let Some(track) = frame.bar() {
                sideways.0.most.set(most);
                sideways.0.viewport.set(track);
                bars.push((
                    track.origin,
                    track.size.into(),
                    self.pane.sideways[&id]
                        .sideways(("sideways", place.block))
                        .into_any_element(),
                ));
            }
            if foot > Pixels::ZERO && frame.clip.size.height > Pixels::ZERO {
                let at = point(left, frame.clip.bottom());
                let element = self.totals(&frame, cx);
                children.push((at, fixed(frame.clip.size.width, foot), element));
            }
            match frame.shape.sort {
                Sort::Charts => charts.push(Rc::new(frame)),
                _ => grids.push(Rc::new(frame)),
            }
        }
        self.pane.frame.card = card;
        self.pane.frame.places = places;
        self.pane.frame.grids = grids;
        self.pane.frame.charts = charts;
        self.pane.frame.typing = None;
        let with_things: Vec<_> = self.pane.frame.with_things().cloned().collect();
        for frame in with_things {
            children.extend(self.thing_layers(&frame, window, cx));
        }
        if self.is_here() {
            children.extend(self.words_element(window, cx));
        }
        children.extend(bars);
        if self.is_here() {
            if let Some((bounds, element)) = self.cell_box(cx) {
                self.pane.frame.typing = Some(bounds);
                children.push((bounds.origin, bounds.size.into(), element));
            }
            children.extend(self.suggestions(window, cx));
            children.extend(self.lifted(cx));
        }
        if self.is_split() && !self.pane.is_low {
            return children;
        }
        // As high as the bar to dictate with.
        let height = shell::dictation::bar_height(cx);
        let low = card.bottom() - px(DOCK_GAP as f32);
        let round = metrics::control(cx);
        let margin = px(super::fold::MARGIN);
        let at = point(
            card.left() + (margin - round) / 2.,
            low - (height + round) / 2.,
        );
        let add = self.insert_button(cx).into_any_element();
        children.push((at, fixed(round, round), add));
        children
    }

    fn set_painter(&mut self, cx: &App) {
        let p = Palette::interface(cx);
        let painter = &self.painter;
        if painter.zoom != self.zoom
            || painter.dark != p.dark
            || painter.ink != p.document_ink
            || painter.shows_formulas != self.shows_formulas
        {
            self.painter = crate::cells::Painter::new(self.zoom, super::FAMILY.into(), p);
            self.painter.shows_formulas = self.shows_formulas;
            self.forget_shapes();
        }
    }

    fn section_height(
        &mut self,
        id: Id,
        open: Option<Id>,
        top: f64,
        card: Bounds<Pixels>,
        width: Pixels,
        window: &Window,
    ) -> f64 {
        let height_seen = f64::from(card.size.height);
        self.show_more(id, open == Some(id), top, height_seen, width, window);
        self.shape(id, window).map_or(0., |shape| {
            TITLE + shape.height() + shape.foot(self.zoom) + GridFrame::tail(&shape, width)
        })
    }

    /// Shows the empty cells after those of the grid where one is: to the right a
    /// page more than one sees, and down to the end of the page if it is open
    /// there, or else a few more than the last one that is selected.
    fn show_more(
        &mut self,
        id: Id,
        is_open: bool,
        top: f64,
        height: f64,
        width: Pixels,
        window: &Window,
    ) {
        let Some(shape) = self.shape(id, window) else {
            return;
        };
        let real = shape.real;
        if shape.sort == Sort::Table {
            // One that is alone in its sheet has lines to the end of the page.
            let mut rows = real.0 + 1;
            if self.blocks().len() == 1 {
                let around = top
                    + TITLE
                    + shape.letters
                    + shape.foot(self.zoom)
                    + crate::shape::ROW * f64::from(self.zoom);
                rows = rows.max(shape.rows.filling((height - around).max(0.)));
            }
            if shape.size().0 != rows {
                let shape = self.pane.shapes.get_mut(&id).expect("it is there");
                Rc::make_mut(shape).show(rows, real.1);
            }
            return;
        }
        if shape.sort != Sort::Grid {
            return;
        }
        let (rows, columns) = match self.last_selected(id) {
            Some(last) => {
                let columns = real.1.max(last.1);
                let sideways = self.along(id).at();
                let along = sideways + 2. * f64::from(width);
                let rows = if is_open {
                    let down = self.pane.scroll.top() + height - top - TITLE - shape.letters;
                    shape.rows.filling(down.max(0.)).max(real.0.max(last.0))
                } else {
                    let rows = (real.0 + TAIL).max(last.0 + 1);
                    self.pane.tails.insert(id, rows - real.0);
                    rows
                };
                (rows, shape.columns.filling(along).max(columns))
            }
            None => (
                real.0 + self.pane.tails.get(&id).copied().unwrap_or_default(),
                real.1,
            ),
        };
        let under = self.under_things(id, &shape);
        let (rows, columns) = (rows.max(under.0), columns.max(under.1));
        let size = (rows.min(MAX_ROWS), columns.min(MAX_COLUMNS));
        if shape.size() != size {
            let shape = self.pane.shapes.get_mut(&id).expect("it is there");
            Rc::make_mut(shape).show(size.0, size.1);
        }
    }

    /// While something is dragged past an edge, the page goes on by itself.
    fn pull(&mut self, card: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(at), true) = (self.pointer, self.pulls()) else {
            return;
        };
        let past = |at: Pixels, first: Pixels, last: Pixels| {
            let by = if at < first {
                at - first
            } else if at > last {
                at - last
            } else {
                return 0.;
            };
            f64::from(by).clamp(-160., 160.) * 0.18
        };
        let edge = px(14.);
        let down = past(at.y, card.top() + edge, card.bottom() - edge);
        let along = match self.drag {
            Some(Drag::Block { .. }) => 0.,
            _ => past(at.x, card.left() + edge, card.right() - edge),
        };
        if down == 0. && along == 0. {
            return;
        }
        self.pane.scroll.set_top(self.pane.scroll.top() + down);
        if let Some(id) = self.selected.as_ref().map(|selected| selected.id) {
            let sideways = self.along(id);
            sideways.set(sideways.at() + along);
        }
        self.drag_to(at, window, cx);
        self.pane.reveal = false;
        window.request_animation_frame();
    }

    /// Brings all of a block into view, with some room under it, or the beginning of one that is
    /// too tall.
    fn show_block(&self, place: &Place, under: f64) {
        let now = self.pane.scroll.top();
        let seen = self.pane.scroll.height_seen();
        let bottom = place.top + place.height + under;
        let start = place.top - 6.;
        let end = bottom - seen;
        if place.top < now {
            self.pane.scroll.set_top(start);
        } else if bottom > now + seen {
            self.pane.scroll.set_top(end.min(start));
        }
    }

    fn show_selection(
        &mut self,
        places: &[Place],
        card: Bounds<Pixels>,
        (left, right): (Pixels, Pixels),
        window: &Window,
    ) {
        if !std::mem::take(&mut self.pane.reveal) {
            return;
        }
        let Some(selected) = self.selected.clone() else {
            return;
        };
        // What a formula takes is seen, and not the cell where it is written.
        let picked = self.picked();
        let id = picked.map_or(selected.id, |(id, _)| id);
        let place = places.iter().find(|place| place.id == Some(id));
        let Some(place) = place else {
            return;
        };
        if self.is_charts(id) || self.is_buttons(id) {
            // All of it, or its beginning.
            self.show_block(place, DOCK);
            return;
        }
        let Some(shape) = self.shape(id, window) else {
            return;
        };
        let many = selected.anchor != selected.head;
        let (row, column) = match picked {
            Some((_, head)) => head,
            None if many => selected.head,
            None => selected.active,
        };
        let cells = shape.joined(row, column);
        let height = f64::from(card.size.height) - shape.foot(self.zoom);
        let frozen = GridFrame::frozen(&shape, f64::from(right - left), height);
        let (whole_columns, whole_rows) = match picked {
            Some(_) => (false, false),
            None => self.whole(),
        };
        if !whole_columns {
            let start = place.top + TITLE;
            let head = shape.letters + shape.rows.start(frozen.0 + 1);
            let top = start + shape.letters + shape.rows.start(cells.row);
            let bottom = start + shape.letters + shape.rows.start(cells.last_row + 1);
            let now = self.pane.scroll.top();
            let above = if row == 1 {
                TITLE + shape.letters
            } else {
                head
            };
            if cells.row > frozen.0 || row == 1 {
                if top - above < now {
                    self.pane.scroll.set_top(top - above - 6.);
                } else if bottom + DOCK > now + height {
                    self.pane
                        .scroll
                        .set_top((bottom + DOCK - height).min(top - above));
                }
            }
        }
        if !whole_rows && cells.column > frozen.1 {
            let room = f64::from(right - left) - shape.numbers;
            let frozen = shape.columns.start(frozen.1 + 1);
            let from = shape.columns.start(cells.column);
            let to = shape.columns.start(cells.last_column + 1);
            let sideways = self.along(id);
            if from - sideways.at() < frozen {
                sideways.set(from - frozen);
            } else if to - sideways.at() > room {
                sideways.set((to - room + 12.).min(from - frozen));
            }
        }
    }

    /// The cell under the pointer, if nothing else is going on.
    pub(crate) fn hovered_cell(&self) -> Option<(Id, (u32, u32))> {
        match self.pane.frame.hovered? {
            (id, Hit::Cell(row, column))
                if self.typing.is_none() && self.drag.is_none() && self.popup.is_none() =>
            {
                Some((id, (row, column)))
            }
            _ => None,
        }
    }

    /// The name of a column under the pointer.
    pub(crate) fn hovered_name(&self) -> Option<(Id, u32)> {
        let (id, hit) = self.pane.frame.hovered?;
        let is_busy = self.typing.is_some() || self.drag.is_some() || self.popup.is_some();
        match hit {
            Hit::Cell(1, column) | Hit::Column(column) if !is_busy => Some((id, column)),
            _ => None,
        }
    }

    /// The top of the page that one sees, and how much of it.
    #[cfg(test)]
    pub(crate) fn seen(&self) -> std::ops::Range<f64> {
        let top = self.pane.scroll.top();
        top..top + self.pane.scroll.height_seen()
    }

    #[cfg(test)]
    pub(crate) fn frame_places(&self) -> &[Place] {
        &self.pane.frame.places
    }

    /// Down the page and sideways in one grid.
    #[cfg(test)]
    pub(crate) fn scroll_far(&mut self, id: Id, (down, along): (f64, f64), cx: &mut Context<Self>) {
        self.pane.scroll.set_top(down);
        self.along(id).set(along);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn outlined(&self, id: Id, cx: &App) -> Vec<sheet_format::Cells> {
        let outlines = self.outlines(id, cx).into_iter();
        outlines.map(|outline| outline.cells).collect()
    }

    #[cfg(test)]
    pub(crate) fn frame_of(&self, id: Id) -> std::rc::Rc<crate::frame::GridFrame> {
        std::rc::Rc::clone(self.pane.frame.grid(id).expect("it is seen"))
    }

    /// The room of the first section of charts, where its first chart begins.
    #[cfg(test)]
    pub(crate) fn frame_of_charts(&self) -> Bounds<Pixels> {
        self.pane.frame.charts[0].clip
    }

    pub(crate) fn cell_rect(&self, id: Id, (row, column): (u32, u32)) -> Option<Bounds<Pixels>> {
        let frame = self.pane.frame.grid(id)?;
        Some(frame.rect(Cells::cell(row, column)))
    }

    /// A text caret that left the page is brought back.
    fn follow_caret(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(editor) = self.focused_text(window, cx) else {
            return;
        };
        let (moved, caret) = editor.update(cx, |editor, _| {
            (editor.take_caret_moved(), editor.caret_bounds())
        });
        let (true, Some(caret)) = (moved, caret) else {
            return;
        };
        let card = self.pane.frame.card;
        let (margin, under) = (px(12.), px(DOCK as f32));
        let by = if caret.top() < card.top() + margin {
            caret.top() - card.top() - margin
        } else if caret.bottom() > card.bottom() - under {
            caret.bottom() - card.bottom() + under
        } else {
            return;
        };
        self.pane
            .scroll
            .set_top(self.pane.scroll.top() + f64::from(by));
        cx.notify();
    }

    /// The totals under a table. They stay in view while it goes on.
    fn totals(&self, frame: &GridFrame, cx: &App) -> AnyElement {
        let p = Palette::interface(cx);
        let size = crate::cells::text_size(crate::cells::USUAL_POINTS, self.zoom);
        let numbers = frame.numbers_right() - frame.left;
        let font = font(super::FAMILY);
        let system = cx.text_system();
        let letter = system.ch_advance(system.resolve_font(&font), size);
        let letter = letter.unwrap_or(size * 0.6);
        let cells = frame.shape.totals.iter().map(|(column, which, text)| {
            let name = match &**which {
                "average" => tr("total-average"),
                "count" => tr("total-count"),
                "min" => tr("total-min"),
                "max" => tr("total-max"),
                _ => tr("total-sum"),
            };
            let letters = name.chars().count() as f32 * 0.85 + text.chars().count() as f32;
            let has_room = letter * letters + px(18. * self.zoom) < frame.width_of(*column);
            div()
                .absolute()
                .left(frame.x(*column) - frame.numbers_right())
                .w(frame.width_of(*column))
                .h_full()
                .px(px(6. * self.zoom))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6. * self.zoom))
                .overflow_hidden()
                .children(has_room.then(|| {
                    div()
                        .flex_shrink_0()
                        .text_size(size * 0.85)
                        .text_color(p.muted)
                        .child(name)
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(text.clone())),
                )
        });
        div()
            .id(("totals", frame.id() as usize))
            .size_full()
            .flex()
            .bg(p.paper)
            .border_1()
            .border_t_2()
            .border_color(p.border)
            .text_size(size)
            .text_color(p.document_ink)
            .child(div().flex_shrink_0().w(numbers - px(1.)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .overflow_hidden()
                    .children(cells),
            )
            .into_any_element()
    }

    /// What stands over a block: its sign, its name and how much is in it.
    fn heading(&self, block: usize) -> Heading {
        match &self.blocks()[block] {
            Block::Section(section) => {
                let shape = self.pane.shapes.get(&section.id);
                let sort = self.sort_of(section.id).unwrap_or(Sort::Grid);
                Heading {
                    sign: match section.note() {
                        Some(_) => super::SIGN,
                        None => sort.sign(),
                    },
                    name: section.name.clone().into(),
                    about: match section.words() {
                        Some(words) => about_words(words),
                        None => shape.map_or_else(SharedString::default, |shape| {
                            self.about_section(section.id, shape)
                        }),
                    },
                    problem: section
                        .report()
                        .and_then(|report| report.problem.clone())
                        .map(SharedString::from),
                }
            }
            Block::Space(text) | Block::Broken(text, _) => {
                let first = text.lines().find(|line| !line.trim().is_empty());
                let first = first.filter(|_| self.is_folded(block)).map(|line| {
                    let line = line.trim().trim_start_matches('#').trim_start();
                    SharedString::from(line.to_owned())
                });
                Heading {
                    sign: Sort::Text.sign(),
                    name: first.unwrap_or_else(|| tr("text")),
                    about: about_words(text),
                    problem: self.text_problem(block),
                }
            }
        }
    }

    /// The name of a block, with what can be done with all of it.
    fn title(&self, block: usize, is_here: bool, cx: &Context<Self>) -> AnyElement {
        let p = Palette::interface(cx);
        let heading = self.heading(block);
        let id = match &self.blocks()[block] {
            Block::Section(section) => Some(section.id),
            _ => None,
        };
        let renamed = match &self.renaming {
            Some((renamed, input, _)) if Some(*renamed) == id => Some(input),
            _ => None,
        };
        let is_renamed = renamed.is_some();
        let name = match renamed {
            Some(input) => div()
                .w(px(220.))
                .child(shell::widgets::input(input, cx))
                .into_any_element(),
            None => div()
                .id(("block-name", block))
                .min_w(Pixels::ZERO)
                .truncate()
                .text_size(metrics::text(cx))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if is_here { p.accent_ink } else { p.ink })
                .child(heading.name)
                .when(id.is_some(), |name| {
                    name.tooltip(|_, cx| cx.new(|cx| tooltip(tr("rename-section"), cx)).into())
                })
                .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                    if !is_click(event) {
                        return;
                    }
                    match id.filter(|_| event.click_count() > 1) {
                        Some(id) => view.rename_section(id, window, cx),
                        None => view.select_block(block, window, cx),
                    }
                }))
                .into_any_element(),
        };
        let group = SharedString::from(format!("title-{block}"));
        let (glyph, family) = heading.sign;
        let question = id.filter(|id| self.sort_of(*id) == Some(Sort::Report));
        div()
            .id(("title", block))
            .group(group.clone())
            .size_full()
            .flex()
            .items_center()
            .gap(metrics::S6)
            .when(!is_renamed, |title| {
                title.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, event, window, cx| {
                        view.take_block(block, event, window, cx);
                    }),
                )
            })
            .child(CommandIcon::new(glyph, family, p).render(metrics::ICON))
            .child(name)
            .child(
                match (
                    question.and_then(|id| self.note_line(id, cx)),
                    heading.problem,
                ) {
                    (Some(line), _) => line,
                    (None, Some(problem)) => div()
                        .min_w(Pixels::ZERO)
                        .truncate()
                        .text_size(metrics::text_small(cx))
                        .text_color(CommandFamily::Red.color(p))
                        .child(problem)
                        .into_any_element(),
                    (None, None) => div()
                        .flex_shrink_0()
                        .text_size(metrics::text_small(cx))
                        .text_color(p.muted)
                        .child(heading.about)
                        .into_any_element(),
                },
            )
            .children(
                id.filter(|id| self.is_charts(*id))
                    .map(|id| self.add_chart_button(id, cx)),
            )
            .children(
                id.filter(|id| self.is_buttons(*id))
                    .map(|id| self.buttons_tools(id, cx)),
            )
            .children(id.and_then(|id| self.find_again_button(id, cx)))
            .when_some(question, |title, id| {
                title.child(
                    button(("question", id as usize), p, cx)
                        .h(metrics::control_mini())
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_size(metrics::text_small(cx))
                                .text_color(p.accent_ink)
                                .child(tr("edit-question")),
                        )
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.select_section(id, window, cx);
                            view.run(Command::EditQuestion, window, cx);
                        })),
                )
            })
            .child(
                div()
                    .when(!is_here, |more| {
                        more.invisible().group_hover(group, |more| more.visible())
                    })
                    .child(
                        button(("block-more", block), p, cx)
                            .size(metrics::control_mini())
                            .p(Pixels::ZERO)
                            .accessibility_label(tr("section-menu"))
                            .tooltip(tr("section-menu"))
                            .child(icon(regular::MORE_HORIZONTAL, metrics::ICON, p.muted))
                            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                                if let Some(id) = id {
                                    view.select_section(id, window, cx);
                                }
                                view.block_menu(block, event.position(), window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// Beside the name of a table whose records come from documents: whether they
    /// are out of date, and what finds them again.
    fn find_again_button(&self, id: Id, cx: &Context<Self>) -> Option<AnyElement> {
        let there = self.records_of(id)?;
        let p = Palette::interface(cx);
        let small = metrics::text_small(cx);
        let state = |text: SharedString, ink| {
            let state = div().flex_shrink_0().text_size(small).text_color(ink);
            state.child(text).into_any_element()
        };
        if self.asking.as_ref().is_some_and(|run| run.is_searching(id)) {
            return Some(state(tr("found-searching"), p.accent_ink));
        }
        if there.sought.problem.is_some() {
            return None;
        }
        let label = match there.state {
            Searched::ToAsk => tr("find-rows-now"),
            _ => Command::FindAgain.label(),
        };
        let old = there.state == Searched::OutOfDate;
        let old = old.then(|| state(tr("found-old"), CommandFamily::Orange.color(p)));
        let again = button(("find-again", id as usize), p, cx)
            .h(metrics::control_mini())
            .flex_shrink_0()
            .child(state(label, p.accent_ink))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.find_records(id, window, cx);
            }));
        let both = div().flex().items_center().gap(metrics::S4);
        Some(both.children(old).child(again).into_any_element())
    }

    /// While one drags a block: it is pale where it stands, its name is at the
    /// pointer, and a line says where it goes.
    fn lifted(&self, cx: &Context<Self>) -> Vec<Child> {
        let (Some(Drag::Block { block, to, .. }), true) = (&self.drag, self.is_lifted()) else {
            return Vec::new();
        };
        let p = Palette::interface(cx);
        let card = self.pane.frame.card;
        let on_page = |top: f64| card.top() + px((top - self.pane.scroll.top()) as f32);
        let mut children: Vec<Child> = Vec::new();
        if let Some(place) = self.pane.frame.places.iter().find(|at| at.block == *block) {
            let at = point(card.left(), on_page(place.top));
            let room = fixed(card.size.width, px(place.height as f32));
            let veil = div().size_full().bg(p.paper.opacity(0.7));
            children.push((at, room, veil.into_any_element()));
        }
        if let Some((_, line)) = to {
            let at = point(card.left() + px(8.), on_page(*line) - px(1.5));
            let room = fixed(card.size.width - px(8. + RIGHT), px(3.));
            let line = div().size_full().rounded(px(1.5)).bg(p.accent);
            children.push((at, room, line.into_any_element()));
        }
        if let Some(pointer) = self.pointer {
            let heading = self.heading(*block);
            let (glyph, family) = heading.sign;
            let name = div()
                .max_w(px(260.))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(heading.name);
            let about = div()
                .text_size(metrics::text_small(cx))
                .text_color(p.muted)
                .child(heading.about);
            let element = div()
                .h(px(TITLE as f32))
                .px(metrics::S8)
                .flex()
                .items_center()
                .gap(metrics::S6)
                .whitespace_nowrap()
                .rounded(metrics::RADIUS)
                .border_1()
                .border_color(p.accent)
                .bg(p.paper)
                .shadow_md()
                .text_size(metrics::text(cx))
                .text_color(p.ink)
                .child(CommandIcon::new(glyph, family, p).render(metrics::ICON))
                .child(name)
                .child(about);
            let room = size(AvailableSpace::MaxContent, AvailableSpace::MinContent);
            let mut at = pointer + point(px(14.), px(6.));
            // It is seen at the edges of the page too, where the page goes on.
            let lowest = card.bottom() - px(TITLE as f32) - metrics::S8;
            at.y = at.y.min(lowest).max(card.top() + metrics::S8);
            children.push((at, room, element.into_any_element()));
        }
        children
    }

    /// Between two blocks: a line that opens the list of what can go there.
    fn insert_strip(&self, block: usize, cx: &Context<Self>) -> AnyElement {
        let p = Palette::interface(cx);
        let group = SharedString::from(format!("insert-{block}"));
        div()
            .id(("insert", block))
            .group(group.clone())
            .size_full()
            .child(
                div()
                    .invisible()
                    .group_hover(group, |strip| strip.visible())
                    .size_full()
                    .flex()
                    .items_center()
                    .gap(metrics::S6)
                    .child(
                        button(("insert-here", block), p, cx)
                            .size(px(18.))
                            .p(Pixels::ZERO)
                            .rounded(metrics::RADIUS_FULL)
                            .bg(p.accent)
                            .accessibility_label(tr("insert-here"))
                            .tooltip(tr("insert-here"))
                            .child(icon(regular::ADD, metrics::SMALL_ICON, white()))
                            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                                view.insert_menu(block, event.position(), window, cx);
                            })),
                    )
                    .child(div().flex_1().h(px(1.)).bg(p.accent.opacity(0.45))),
            )
            .into_any_element()
    }

    pub(super) fn along(&mut self, id: Id) -> SidewaysScroll {
        let bar = self.pane.sideways.entry(id);
        let bar = bar.or_insert_with(|| PageScrollbar::new(SidewaysScroll::default()));
        bar.handle().clone()
    }

    /// Over the end of the margin, where it is always seen: a grid goes on for ever, so that there
    /// is no end to scroll to. What can be added goes under everything.
    fn insert_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::interface(cx);
        let at = self.blocks().len();
        let add = button("insert-at-end", p, cx)
            .size_full()
            .p(Pixels::ZERO)
            .rounded(metrics::RADIUS_FULL)
            .accessibility_label(tr("insert-here"))
            .tooltip(tr("insert-here"))
            .child(icon(regular::ADD, metrics::ICON, p.ink))
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                view.insert_menu(at, event.position(), window, cx);
            }));
        shell::interaction::floating_surface(p)
            .occlude()
            .size_full()
            .rounded(metrics::RADIUS_FULL)
            .child(add)
    }

    pub(super) fn insert_menu(
        &mut self,
        block: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = Palette::interface(cx);
        let view = cx.weak_entity();
        self.open_popup(at, window, cx, move |mut menu, _, _| {
            for command in INSERTS {
                let (command, view) = (*command, view.clone());
                let glyph = command.icon(p).expect("what is inserted has an icon");
                menu = menu.item(
                    PopupMenuItem::new(command.short_label())
                        .icon(glyph.menu())
                        .on_click(move |_, window, cx| {
                            let _ = view.update(cx, |view, cx| {
                                view.insert_block(command, block, window, cx);
                            });
                        }),
                );
            }
            menu
        });
    }

    pub(crate) fn open_popup(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) {
        let focus = self.focus.clone();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            let menu = shell::widgets::tall_menu(menu, window);
            build(menu.action_context(focus), window, cx)
        });
        let closed = cx.subscribe_in(&menu, window, |view, _, _: &DismissEvent, window, cx| {
            // What was chosen may have opened another box or taken the caret.
            if matches!(view.popup, Some((_, super::ask::Popup::Menu(_), _))) {
                view.popup = None;
                if view.typing.is_none() && view.renaming.is_none() {
                    view.focus_view(window, cx);
                }
            }
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.popup = Some((at, super::ask::Popup::Menu(menu), vec![closed]));
        cx.notify();
    }

    fn cursor(&self, window: &Window, cx: &App) -> CursorStyle {
        if let Some(cursor) = self.thing_cursor() {
            return cursor;
        }
        match &self.drag {
            Some(Drag::Size { column: true, .. }) => return CursorStyle::ResizeColumn,
            Some(Drag::Size { column: false, .. }) => return CursorStyle::ResizeRow,
            Some(Drag::Move { .. } | Drag::Block { .. } | Drag::Lines { .. }) => {
                return CursorStyle::ClosedHand;
            }
            Some(Drag::Fill { .. }) => return CursorStyle::Crosshair,
            Some(Drag::End { .. }) => return CursorStyle::ResizeUpLeftDownRight,
            _ => {}
        }
        match self.pane.frame.hovered.map(|(_, hit)| hit) {
            _ if self.pane.frame.on_arrow => CursorStyle::PointingHand,
            Some(Hit::ColumnEdge(_)) => CursorStyle::ResizeColumn,
            Some(Hit::RowEdge(_)) => CursorStyle::ResizeRow,
            Some(Hit::Handle) => CursorStyle::Crosshair,
            Some(Hit::Border | Hit::ColumnGrip(_) | Hit::RowGrip(_)) => CursorStyle::OpenHand,
            Some(Hit::End) => CursorStyle::ResizeUpLeftDownRight,
            Some(
                Hit::Menu(_)
                | Hit::Filter(..)
                | Hit::RowGroup(_)
                | Hit::Level(..)
                | Hit::ColumnGroup(_)
                | Hit::AddColumn(_)
                | Hit::AddRow(_),
            ) => CursorStyle::PointingHand,
            Some(Hit::Cell(..)) if self.is_on_link(window, cx) => CursorStyle::PointingHand,
            _ if self.brush != Brush::Down => CursorStyle::Crosshair,
            _ => CursorStyle::Arrow,
        }
    }
}

pub(crate) const INSERTS: &[Command] = &[
    Command::InsertText,
    Command::InsertGrid,
    Command::InsertTable,
    Command::InsertReport,
    Command::InsertChart,
    Command::InsertButtons,
];

fn about_words(text: &str) -> SharedString {
    let words = text.split_whitespace();
    let words = words.filter(|word| word.contains(char::is_alphanumeric));
    tr_count("about-text", words.count())
}

fn fixed(width: Pixels, height: Pixels) -> Size<AvailableSpace> {
    size(width, height).into()
}

struct PageElement {
    view: Entity<BookView>,
    is_low: bool,
}

struct Prepared {
    hitbox: Hitbox,
    card: Bounds<Pixels>,
    children: Vec<AnyElement>,
    grids: Vec<(Rc<GridFrame>, Overlay)>,
}

impl Element for PageElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        Some(("page", usize::from(self.is_low)).into())
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: Size::full(),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepared {
        let (children, card, grids) = self.view.update(cx, |view, cx| {
            let prepared = view.in_pane(self.is_low, |view| {
                let children = view.place(bounds, window, cx);
                let grids = view.pane.frame.grids.iter();
                let grids =
                    grids.map(|frame| (Rc::clone(frame), view.overlay(frame.id(), window, cx)));
                (children, view.pane.frame.card, grids.collect())
            });
            if view.book.reader(false).is_some() {
                view.read_documents(false, cx);
            }
            prepared
        });
        let hitbox = window.insert_hitbox(card, HitboxBehavior::Normal);
        let children = window.with_content_mask(Some(ContentMask { bounds: card }), |window| {
            children
                .into_iter()
                .map(|(at, room, mut child)| {
                    child.prepaint_as_root(at, room, window, cx);
                    child
                })
                .collect()
        });
        Prepared {
            hitbox,
            card,
            children,
            grids,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        prepared: &mut Prepared,
        window: &mut Window,
        cx: &mut App,
    ) {
        let p = Palette::interface(cx);
        let card = prepared.card;
        let strip = size(px(super::fold::MARGIN), card.size.height);
        window.paint_quad(fill(Bounds::new(card.origin, strip), p.gutter));
        self.listen(&prepared.hitbox, window, cx);
        window.with_content_mask(Some(ContentMask { bounds: card }), |window| {
            let paint = |view: &mut BookView, window: &mut Window, cx: &mut Context<BookView>| {
                for (frame, overlay) in &prepared.grids {
                    let paint = Paint {
                        book: &view.book,
                        painter: &view.painter,
                        p,
                        frame,
                        overlay,
                    };
                    paint.paint(window, cx);
                }
                view.paint_arrows(window, cx);
            };
            self.view.update(cx, |view, cx| {
                view.in_pane(self.is_low, |view| paint(view, window, cx));
            });
            for child in &mut prepared.children {
                child.paint(window, cx);
            }
        });
        let cursor = self.view.update(cx, |view, cx| {
            view.in_pane(self.is_low, |view| view.cursor(window, cx))
        });
        let view = self.view.read(cx);
        if view.is_lifted() {
            window.set_window_cursor_style(CursorStyle::ClosedHand);
        } else {
            window.set_cursor_style(cursor, &prepared.hitbox);
        }
        if view.pane.is_low != self.is_low {
            return;
        }
        let focus = view.focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(card, self.view.clone()),
            cx,
        );
        self.view
            .update(cx, |view, cx| view.follow_caret(window, cx));
    }
}

impl PageElement {
    fn listen(&self, hitbox: &Hitbox, window: &mut Window, _: &App) {
        let on_page = |event: Bounds<Pixels>, at: Point<Pixels>| event.contains(&at);
        let (bounds, is_low) = (hitbox.bounds, self.is_low);
        let (view, over) = (self.view.clone(), hitbox.clone());
        // Before what stands on the page gets the click.
        window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && over.is_hovered(window) {
                view.update(cx, |view, cx| view.go_to_pane(is_low, window, cx));
            }
        });
        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.is_hovered(window) {
                view.update(cx, |view, cx| view.mouse_down(event, window, cx));
            }
        });
        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                let inside = on_page(bounds, event.position) && over.is_hovered(window);
                view.update(cx, |view, cx| {
                    // What is dragged came from the part where one is.
                    if view.drag.is_none() || view.pane.is_low == is_low {
                        view.in_pane(is_low, |view| view.mouse_move(event, inside, window, cx));
                    }
                });
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && view.read(cx).pane.is_low == is_low {
                view.update(cx, |view, cx| {
                    view.mouse_up(event, window, cx);
                    if let Brush::Painting { stays } = view.brush {
                        view.paste_looks(cx);
                        view.brush = match stays {
                            true => Brush::InHand { stays },
                            false => Brush::Down,
                        };
                    }
                });
            }
        });
        let (view, over) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && over.should_handle_scroll(window) {
                view.update(cx, |view, cx| {
                    view.in_pane(is_low, |view| view.wheel(event, cx));
                });
            }
        });
    }
}

impl BookView {
    /// How many cells a section has, and what else is worth knowing.
    fn about_section(&self, id: Id, shape: &crate::shape::Shape) -> SharedString {
        let mut args = fluent_bundle::FluentArgs::new();
        let (rows, columns) = shape.real;
        args.set("rows", rows);
        args.set("columns", columns);
        let records = self.book.section(id).map_or(0, |section| section.records());
        args.set("records", records);
        let key = match shape.sort {
            Sort::Grid => {
                let hidden = self.book.rows_left_out(id).len();
                if hidden > 0 {
                    args.set("hidden", hidden);
                    return crate::l10n::tr_args("about-filtered-grid", &args);
                }
                "about-grid"
            }
            Sort::Charts => {
                args.set("count", self.read_things(id).len());
                "about-charts"
            }
            Sort::Table | Sort::Report | Sort::Text | Sort::Buttons => {
                let hidden = self.book.rows_left_out(id).len();
                if hidden > 0 {
                    args.set("shown", rows as usize - 1 - hidden);
                    return crate::l10n::tr_args("about-filtered", &args);
                }
                "about-records"
            }
        };
        crate::l10n::tr_args(key, &args)
    }

    /// One clicked on the name of a block or beside it.
    pub(super) fn select_block(
        &mut self,
        block: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.blocks().get(block) {
            Some(Block::Section(section)) => self.select_section(section.id, window, cx),
            Some(_) => self.write_in(self.key(block), window, cx),
            None => {}
        }
    }

    pub(crate) fn select_section(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.is_some() {
            self.commit(window, cx);
        }
        self.focus_view(window, cx);
        if self
            .selected
            .as_ref()
            .is_none_or(|selected| selected.id != id)
        {
            self.select_cells(id, Cells::cell(1, 1), cx);
            // One can choose a folded section by its name, and it stays so.
            self.pane.reveal = !self.is_section_folded(id);
        }
    }
}

#[cfg(test)]
impl BookView {
    /// The fold sign of a block, on the screen.
    pub(crate) fn beside(&self, block: usize) -> Point<Pixels> {
        let places = &self.pane.frame.places;
        let place = places.iter().find(|place| place.block == block);
        let down = place.expect("a block").top - self.pane.scroll.top() + TITLE / 2.;
        self.pane.frame.card.origin + point(px(super::fold::MARGIN / 2.), px(down as f32))
    }

    pub(crate) fn height_of(&self, block: usize) -> f64 {
        self.pane.frame.places[block].height
    }

    pub(crate) fn typing_bounds(&self) -> Option<Bounds<Pixels>> {
        self.pane.frame.typing
    }

    pub(crate) fn card(&self) -> Bounds<Pixels> {
        self.pane.frame.card
    }

    pub(crate) fn page_bottom(&self) -> Pixels {
        self.pane.frame.card.bottom()
    }
}
