//! Where the slides are on the screen. Somebody works on them one after another, with what lies
//! beside each, and the zoom only makes them larger or smaller. All Slides is another view: small
//! pictures of all of them, to see the whole and to change their order.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::Arc,
    time::Duration,
};

use folio_print::Rect;
use gpui_kit::{prelude::*, *};
use slide_format::{Deck, Id, Slide};

use super::{Key, Picture, Shown, Slides, stage::Sheet};
use crate::{
    chrome::{ButtonLabel, button, icon},
    commands::Command,
    document_view::DocumentView,
    l10n::{tr, tr_args},
    metrics,
    output::PAGE_SCALE,
    palette::Palette,
    ui_assets::regular,
};

const MARGIN: f32 = 28.;
/// The room above a slide for its number, by which it is taken.
const CAPTION: f32 = 22.;
const GAP: f32 = 20.;
/// How wide the pictures are at most in the view of all slides, before somebody enlarges them.
const SMALL: f32 = 240.;
const SMALLEST: f32 = 100.;
/// What is seen of the next slide where one has the whole height.
const PEEK: f32 = 14.;
/// The height of what adds a slide after the last one.
const TILE: f32 = 40.;
const LARGEST: u16 = 400;
const LEAST: u16 = 10;
/// How long a slide rests before its old picture is drawn again.
const REST: Duration = Duration::from_millis(250);

/// Where the slides are on the surface, in pixels from its corner.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Grid {
    pub columns: usize,
    pub zoom: f32,
    pub pages: Vec<Rect>,
    /// The same with what lies beside each.
    cells: Vec<Rect>,
    tile: Rect,
    /// Where it starts and ends across, and where it ends below.
    start: f32,
    length: (f32, f32),
    room: (f32, f32),
}

/// The slides as they are to be put on the screen.
#[derive(Clone, Copy)]
struct Plan<'a> {
    size: (f32, f32),
    /// Each slide with what lies beside it, in points.
    bounds: &'a [Rect],
    /// The view of all slides.
    all: bool,
    room: (f32, f32),
}

impl Plan<'_> {
    fn free(&self) -> (f32, f32) {
        let (width, height) = self.room;
        (
            (width - 2. * MARGIN).max(1.),
            (height - 2. * MARGIN).max(1.),
        )
    }

    /// How large the slides are when so many of them are side by side.
    fn across(&self, columns: usize) -> f32 {
        let free = self.free();
        let gaps = (columns - 1) as f32 * GAP;
        let across = (free.0 - gaps) / columns as f32 / self.size.0;
        across.min((free.1 - PEEK) / self.size.1).max(0.05)
    }

    /// The size at first: one slide, or all of them if they are not too small then.
    fn fit(&self) -> f32 {
        /// When they do not fit, they are large enough to be told apart.
        const APART: f32 = 168.;
        if !self.all {
            return self.across(1);
        }
        let largest = SMALL.min(self.across(1) * self.size.0) as u16;
        let sizes = (140..=largest).rev();
        let zoom = |width: u16| f32::from(width) / self.size.0;
        let mut fitting = sizes.map(zoom);
        fitting
            .find(|zoom| self.grid(Some(*zoom)).length.1 <= self.room.1 - GAP)
            .unwrap_or(APART / self.size.0)
    }

    fn grid(&self, own: Option<f32>) -> Grid {
        let zoom = own.unwrap_or_else(|| self.fit());
        if self.all {
            self.all_slides(zoom)
        } else {
            self.one_after_another(zoom)
        }
    }

    fn one_after_another(&self, zoom: f32) -> Grid {
        let (width, height) = (self.size.0 * zoom, self.size.1 * zoom);
        // The slides stay in the middle, whatever lies beside them.
        let left = MARGIN + ((self.free().0 - width) / 2.).max(0.);
        let mut grid = Grid {
            columns: 1,
            zoom,
            room: self.room,
            ..Grid::default()
        };
        let mut top = 0.;
        for bounds in self.bounds {
            top += CAPTION;
            grid.pages.push(Rect {
                left,
                top: top - bounds.top * zoom,
                width,
                height,
            });
            let cell = Rect {
                left: left + bounds.left * zoom,
                top,
                width: bounds.width * zoom,
                height: bounds.height * zoom,
            };
            grid.cells.push(cell);
            top += cell.height + GAP;
        }
        grid.tile = Rect {
            left,
            top,
            width,
            height: TILE,
        };
        // All that lies beside any of them can be reached.
        let first = grid.cells.iter().map(|cell| cell.left);
        let last = grid.cells.iter().map(|cell| cell.left + cell.width);
        grid.start = (first.fold(MARGIN, f32::min) - MARGIN).min(0.);
        grid.length = (last.fold(0., f32::max) + MARGIN, top + TILE);
        grid
    }

    fn all_slides(&self, zoom: f32) -> Grid {
        let (width, height) = (self.size.0 * zoom, self.size.1 * zoom);
        let (free, count) = (self.free(), self.bounds.len());
        let most = ((free.0 + GAP) / (width + GAP) + 0.001) as usize;
        // The one after the last is where a new one goes.
        let columns = most.clamp(1, count + 1);
        let all = columns as f32 * (width + GAP) - GAP;
        let left = MARGIN + (free.0 - all) / 2.;
        let place = |index: usize| Rect {
            left: left + (index % columns) as f32 * (width + GAP),
            top: (index / columns) as f32 * (CAPTION + height + GAP) + CAPTION,
            width,
            height,
        };
        let pages: Vec<_> = (0..count).map(place).collect();
        let tile = place(count);
        Grid {
            columns,
            zoom,
            cells: pages.clone(),
            pages,
            tile,
            start: 0.,
            length: (0., tile.top + height),
            room: self.room,
        }
    }

    /// The smallest and the largest size.
    fn range(&self) -> (f32, f32) {
        if self.all {
            let least = SMALLEST / self.size.0;
            (least, self.across(2).max(least))
        } else {
            (zoom_of(LEAST), zoom_of(LARGEST))
        }
    }

    /// The next size: ten percent, and in the view of all slides one more or less in a line.
    fn step(&self, now: &Grid, larger: bool) -> u16 {
        let (least, most) = self.range();
        let next = if self.all {
            let columns = match larger {
                true => now.columns.saturating_sub(1).max(1),
                false => now.columns + 1,
            };
            self.across(columns)
        } else {
            let tens = percent_of(now.zoom) / 10.;
            let tens = match larger {
                true => (tens + 0.05).floor() + 1.,
                false => (tens - 0.05).ceil() - 1.,
            };
            tens * 10. / 100. * PAGE_SCALE
        };
        // Rounded up, so many would not fit in a line.
        percent_of(next.clamp(least, most)) as u16
    }
}

fn percent_of(zoom: f32) -> f32 {
    // A size that somebody chose comes back as the same number.
    (zoom / PAGE_SCALE * 100. * 100.).round() / 100.
}

fn zoom_of(percent: u16) -> f32 {
    f32::from(percent) / 100. * PAGE_SCALE
}

impl Grid {
    /// Where the surface is when a slide is in the middle.
    fn middle(&self, index: usize) -> f32 {
        let Some(cell) = self.cells.get(index) else {
            return self.tile.top - self.room.1 / 2.;
        };
        let free = self.room.1 - 2. * MARGIN;
        if cell.height > free {
            cell.top - MARGIN
        } else {
            cell.top + cell.height / 2. - MARGIN - free / 2.
        }
    }

    /// How far the surface goes, across and down.
    fn clamp(&self, all: bool, (x, y): (f32, f32)) -> (f32, f32) {
        let x = x.clamp(self.start, (self.length.0 - self.room.0).max(0.));
        let view = self.room.1;
        let end = self.length.1 + GAP - view;
        let (first, last) = if !all && !self.cells.is_empty() {
            /// The most that is empty above the first slide and below the last one.
            const EMPTY: f32 = 60.;
            let last = self.middle(self.cells.len() - 1);
            (self.middle(0).max(-EMPTY), last.min(end + EMPTY).max(end))
        } else if end <= -GAP / 2. {
            // All of it is there, and in the middle.
            let middle = (self.length.1 - view) / 2.;
            (middle, middle)
        } else {
            (-GAP / 2., end)
        };
        (x, y.clamp(first, last.max(first)))
    }

    /// The least that the surface moves to show a slide.
    fn nearest(&self, index: usize, y: f32) -> f32 {
        let Some(cell) = self.cells.get(index) else {
            return y;
        };
        let most = cell.top - CAPTION - GAP / 2.;
        let least = cell.top + cell.height + GAP / 2. - self.room.1;
        if least > most {
            return self.middle(index);
        }
        y.clamp(least, most)
    }

    /// The slides that are between two heights.
    fn between(&self, top: f32, bottom: f32) -> Range<usize> {
        let is_above = |cell: &Rect| cell.top + cell.height < top;
        let is_seen = |cell: &Rect| cell.top - CAPTION <= bottom;
        let first = self.cells.iter().take_while(|cell| is_above(cell)).count();
        let seen = self.cells[first..].iter().take_while(|cell| is_seen(cell));
        first..first + seen.count()
    }

    /// The slide that is nearest to a point of the surface.
    fn at(&self, (x, y): (f32, f32)) -> Option<usize> {
        let away = |cell: &Rect| {
            let across = (cell.left - x).max(x - cell.left - cell.width).max(0.);
            let down = (cell.top - y).max(y - cell.top - cell.height).max(0.);
            // Beside a slide is nearer than another line.
            if self.columns == 1 {
                down
            } else {
                across.hypot(down)
            }
        };
        let cells = self.cells.iter().enumerate();
        let nearest = cells.min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)));
        nearest.map(|(index, _)| index)
    }
}

/// What a slide needs to be shown again without being made again.
#[derive(Default)]
pub(super) struct Seen {
    /// Its text, by which it is found when it moved.
    text: u64,
    /// All that its picture depends on.
    pub mark: u64,
    pub shown: Option<Shown>,
    /// As large as it is on the surface, and as large as in the view of all slides.
    pub large: Option<Picture>,
    small: Option<Picture>,
    /// Drawing it takes too long to do that within a frame.
    pub is_slow: bool,
    /// How many things lie beside it, and whether somebody wants to see them.
    pub beside: usize,
    pub is_open: bool,
    /// The slide with all that lies beside it, once that was seen.
    bounds: Option<Rect>,
}

impl Seen {
    fn drop_large(&mut self, cx: &mut App) {
        self.shown = None;
        if let Some(picture) = self.large.take() {
            cx.drop_image(picture.image, None);
        }
    }
}

/// Where the surface is moved for a slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reveal {
    Middle,
    Nearest,
}

#[derive(Default)]
pub(super) struct Surface {
    pub grid: Grid,
    /// The corner of the room on the surface.
    scroll: (f32, f32),
    pub reveal: Option<Reveal>,
    /// The view of all slides, where each is one thing.
    all: bool,
    /// The size that somebody chose, in percent. Without one it fits the room.
    pub zoom: Option<u16>,
    /// The same of the view that is not on the screen.
    other: Option<u16>,
    /// The place in the window that stays when the size changes.
    focal: Option<Point<Pixels>>,
    /// How large two fingers want it, between two sizes.
    pinch: f32,
    /// How many device pixels a pixel has.
    factor: f32,
    pub seen: Vec<Seen>,
    /// The state of the text that these are of.
    of: Option<u64>,
    drawing: Option<Task<()>>,
    /// Something changed, so the next old picture waits a while.
    waits: bool,
}

/// A slide on its way to another place.
#[derive(Clone)]
pub(super) struct SlideDrag {
    pub view: EntityId,
    pub index: usize,
    pub image: Option<Arc<RenderImage>>,
    pub size: Size<Pixels>,
}

impl Render for SlideDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let image = self.image.clone();
        let picture = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                if let Some(image) = image {
                    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
                }
            },
        );
        div()
            .w(self.size.width)
            .h(self.size.height)
            .opacity(0.85)
            .bg(white())
            .shadow_md()
            .child(picture.size_full())
    }
}

fn hash(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

/// What a slide shows. What one says to it is not on the picture.
fn words(slide: &Slide) -> String {
    slide.without_notes().text()
}

/// All that the picture of a slide depends on, but for the pictures and the fields.
pub(super) fn mark(deck: &Deck, index: usize) -> u64 {
    let text = deck.slide(index).map(words);
    let look = deck.look().map(|look| format!("{look:?}"));
    hash((text, index, deck.number(index), look))
}

impl Slides {
    /// What was seen of each slide goes where the slide went.
    pub(super) fn follow(&mut self, cx: &mut App) {
        let surface = &mut self.surface;
        if surface.of == Some(self.generation) {
            return;
        }
        surface.of = Some(self.generation);
        surface.waits = true;
        let count = self.deck.slides().count();
        let look = self.deck.look().map(|look| format!("{look:?}"));
        let mut old: Vec<_> = std::mem::take(&mut surface.seen)
            .into_iter()
            .map(Some)
            .collect();
        let texts: Vec<_> = self.deck.slides().map(words).collect();
        let is_of = |old: Option<&Option<Seen>>, text: u64| {
            old.and_then(Option::as_ref)
                .is_some_and(|seen| seen.text == text)
        };
        let mut new: Vec<_> = Vec::with_capacity(count);
        for (index, words) in texts.iter().enumerate() {
            let text = hash(words);
            let from = if is_of(old.get(index), text) {
                Some(index)
            } else {
                old.iter().position(|seen| is_of(Some(seen), text))
            };
            let seen = from.and_then(|from| old[from].take());
            let mark = hash((Some(words), index, self.deck.number(index), &look));
            new.push((text, mark, seen));
        }
        let seen = new
            .into_iter()
            .enumerate()
            .map(|(index, (text, mark, seen))| {
                // A slide that somebody changed keeps its picture until there is a new one.
                let seen = seen.or_else(|| old.get_mut(index).and_then(Option::take));
                Seen {
                    text,
                    mark,
                    ..seen.unwrap_or_default()
                }
            });
        surface.seen = seen.collect();
        for mut seen in old.into_iter().flatten() {
            seen.drop_large(cx);
            if let Some(small) = seen.small {
                cx.drop_image(small.image, None);
            }
        }
    }

    /// The small picture of a slide, without what lies beside it.
    pub(super) fn small_picture(&self, index: usize) -> Option<Arc<RenderImage>> {
        let picture = self.surface.seen.get(index)?.small.as_ref()?;
        Some(picture.image.clone())
    }

    /// Whether this is the view of all slides, in which nobody works on one.
    pub(super) fn is_all(&self) -> bool {
        self.surface.all
    }

    /// Where a slide is in the window.
    pub(super) fn page_of(&self, index: usize) -> Bounds<Pixels> {
        let page = self.surface.grid.pages.get(index);
        self.on_window(page.copied().unwrap_or(self.surface.grid.tile))
    }

    fn on_window(&self, rect: Rect) -> Bounds<Pixels> {
        let surface = &self.surface;
        // A picture has whole pixels, and so its place has them too.
        let whole = |at: f32| px((at * surface.factor).round() / surface.factor);
        let (x, y) = surface.scroll;
        Bounds::new(
            self.room.get().origin + point(whole(rect.left - x), whole(rect.top - y)),
            size(px(rect.width), px(rect.height)),
        )
    }

    fn on_surface(&self, position: Point<Pixels>) -> (f32, f32) {
        let at = position - self.room.get().origin;
        let (x, y) = self.surface.scroll;
        (f32::from(at.x) + x, f32::from(at.y) + y)
    }

    /// The slide at a place in the window, or the nearest one.
    pub(super) fn slide_at(&self, position: Point<Pixels>) -> usize {
        let at = self.surface.grid.at(self.on_surface(position));
        at.unwrap_or(self.slide)
    }

    /// Whether the number of a slide is at a place in the window.
    pub(super) fn is_caption(&self, position: Point<Pixels>) -> bool {
        let (x, y) = self.on_surface(position);
        let grid = &self.surface.grid;
        let mut cells = grid.cells.iter().zip(&grid.pages);
        cells.any(|(cell, page)| {
            (cell.top - CAPTION..cell.top).contains(&y)
                && (page.left..page.left + page.width).contains(&x)
        })
    }

    /// The slides that can be seen.
    pub(super) fn in_view(&self) -> Range<usize> {
        let (_, y) = self.surface.scroll;
        let grid = &self.surface.grid;
        grid.between(y, y + grid.room.1)
    }

    /// Moves the surface as far as it goes. `false` if it does not move.
    pub(super) fn scroll_by(&mut self, x: f32, y: f32) -> bool {
        let surface = &mut self.surface;
        let was = surface.scroll;
        surface.scroll = surface.grid.clamp(surface.all, (was.0 + x, was.1 + y));
        surface.scroll != was
    }

    /// How fast the surface moves under a mouse that takes something over its edge.
    pub(super) fn pull(&self, mouse: Point<Pixels>) -> f32 {
        const RIM: f32 = 28.;
        let room = self.room.get();
        let page = self.page_of(self.slide_at(mouse));
        let (top, bottom) = (room.top(), room.bottom());
        let up = f32::from(top - mouse.y) + RIM;
        let down = f32::from(mouse.y - bottom) + RIM;
        // Where the whole slide can be seen, somebody puts something at its edge.
        let is_on = page.contains(&mouse);
        let by = if up > 0. && !(is_on && page.top() >= top) {
            -up
        } else if down > 0. && !(is_on && page.bottom() <= bottom) {
            down
        } else {
            0.
        };
        (by / 4.).clamp(-16., 16.)
    }

    /// What there is to put on the surface. What lies beside a slide has room there only while
    /// somebody wants to see it, so the slides stand close together.
    fn bounds(&self) -> Vec<Rect> {
        let seen = self.surface.seen.iter();
        let bounds = seen.map(|seen| seen.bounds.filter(|_| seen.is_open));
        bounds
            .map(|bounds| bounds.unwrap_or(self.paper()))
            .collect()
    }

    /// The colour around a slide of which one sees what lies beside it.
    pub(super) fn around(&self, index: usize) -> Option<[u8; 3]> {
        let seen = self.surface.seen.get(index)?;
        self.around.filter(|_| seen.is_open)
    }

    /// Keeps in mind what lies beside a slide. What is chosen there is seen.
    fn look_beside(&mut self, index: usize) {
        let is_current = index == self.slide;
        let slide = self.deck.slide(index);
        let Some((seen, slide)) = self.surface.seen.get_mut(index).zip(slide) else {
            return;
        };
        let Some(layout) = seen.shown.as_ref().map(|shown| &shown.layout) else {
            return;
        };
        let is_beside = |id: Id| {
            let placed = layout.get(id);
            placed.is_some_and(|placed| folio_print::is_beside(placed.rect, layout.size))
        };
        let things = slide.root.all().into_iter();
        let things = things.filter(|thing| !thing.kind.is_group());
        seen.beside = things.filter(|thing| is_beside(thing.id)).count();
        let is_chosen = is_current && self.chosen.iter().any(|id| is_beside(*id));
        seen.is_open = seen.beside > 0 && (seen.is_open || is_chosen);
        if seen.is_open {
            seen.bounds = Some(layout.bounds);
        }
    }

    /// Puts the slides on the surface, for the size that somebody chose.
    fn arrange(&mut self, own: Option<u16>) {
        let room = self.room.get();
        let bounds = self.bounds();
        let grid = self.plan(&bounds).grid(own.map(zoom_of));
        let surface = &mut self.surface;
        let focal = surface.focal.take();
        let is_first = surface.grid.columns == 0;
        let reveal = surface.reveal.take();
        let reveal = reveal.or(is_first.then_some(Reveal::Middle));
        if surface.grid != grid {
            let was = std::mem::replace(&mut surface.grid, grid);
            surface.waits |= was.zoom != surface.grid.zoom;
            let middle = point(room.size.width / 2., room.size.height / 2.);
            let stays = focal.map_or(middle, |at| at - room.origin);
            let (x, y) = (f32::from(stays.x), f32::from(stays.y));
            // What is under the mouse stays there, and else the slide that somebody works on.
            let at = (surface.scroll.0 + x, surface.scroll.1 + y);
            let index = focal.and_then(|_| was.at(at)).unwrap_or(self.slide);
            if let (Some(old), Some(new)) = (was.pages.get(index), surface.grid.pages.get(index)) {
                surface.scroll =
                    if was.zoom == surface.grid.zoom && was.columns == surface.grid.columns {
                        (
                            surface.scroll.0 + new.left - old.left,
                            surface.scroll.1 + new.top - old.top,
                        )
                    } else {
                        let part = |at: f32, start: f32, length: f32| {
                            ((at - start) / length.max(1.)).clamp(0., 1.)
                        };
                        let across = part(at.0, old.left, old.width);
                        let down = part(at.1, old.top, old.height);
                        (
                            new.left + across * new.width - x,
                            new.top + down * new.height - y,
                        )
                    };
            }
        }
        let is_across = surface
            .grid
            .pages
            .first()
            .is_some_and(|page| page.width <= surface.grid.room.0 - 2. * MARGIN + 1.);
        if is_across && reveal == Some(Reveal::Middle) {
            surface.scroll.0 = 0.;
        }
        let y = surface.scroll.1;
        surface.scroll.1 = match reveal {
            Some(Reveal::Middle) if !surface.all => surface.grid.middle(self.slide),
            Some(_) => surface.grid.nearest(self.slide, y),
            None => y,
        };
        surface.scroll = surface.grid.clamp(surface.all, surface.scroll);
    }
}

impl Surface {
    fn swap_zoom(&mut self) {
        std::mem::swap(&mut self.zoom, &mut self.other);
    }
}

impl DocumentView {
    /// Gives every slide its place, and draws what can be seen of them.
    pub(super) fn arrange_slides(
        &mut self,
        around: [u8; 3],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let factor = window.scale_factor();
        let Some(slides) = &mut self.slides else {
            return;
        };
        let own = slides.surface.zoom;
        slides.surface.factor = factor;
        slides.around = (!slides.is_all()).then_some(around);
        slides.follow(cx);
        let index = slides.slide;
        // While the mouse has something, nothing else moves.
        let is_held = slides.is_held();
        self.lay_out_slide(index, cx);
        if !is_held {
            if let Some(slides) = &mut self.slides {
                slides.look_beside(index);
            }
            // It may be another picture now, with what lies beside it.
            self.lay_out_slide(index, cx);
            if let Some(slides) = &mut self.slides {
                slides.look_beside(index);
                slides.arrange(own);
            }
        }
        let is_seen = self.slides.as_ref().is_some_and(|slides| {
            !slides.is_all() && (is_held || slides.in_view().contains(&index))
        });
        if is_seen {
            self.draw_slide(window, cx);
        }
        self.draw_others(window, cx);
    }

    /// Draws the pictures that are missing or old, one after another beside the frames.
    fn draw_others(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (_, with) = self.assets(cx);
        let factor = window.scale_factor();
        let Some(slides) = &mut self.slides else {
            return;
        };
        let (current, is_all) = (slides.slide, slides.is_all());
        let zoom = slides.surface.grid.zoom;
        let is_small = slides.has_small();
        let seen = slides.in_view();
        let (_, y) = slides.surface.scroll;
        let height = slides.surface.grid.room.1;
        let near = slides.surface.grid.between(y - height, y + 2. * height);
        for (index, seen) in slides.surface.seen.iter_mut().enumerate() {
            let is_near = !is_small && near.contains(&index) || index.abs_diff(current) <= 1;
            if !is_near && seen.large.is_some() {
                seen.drop_large(cx);
            }
        }
        if slides.surface.drawing.is_some() || slides.is_held() {
            return;
        }
        let small = SMALL * factor / slides.size().0;
        let key = |mark: u64, around| Key {
            mark,
            hidden: Vec::new(),
            with,
            around,
        };
        // What has to be drawn, and how urgent it is.
        let mut next: Option<(u8, usize, bool, Key)> = None;
        for (index, slide) in slides.surface.seen.iter().enumerate() {
            let is_seen = seen.contains(&index);
            let is_near = !is_small && near.contains(&index) && (is_all || index != current);
            for (is_large, scale) in [(true, zoom * factor), (false, small)] {
                if is_large && !is_near {
                    continue;
                }
                let picture = if is_large { &slide.large } else { &slide.small };
                let around = slides.around(index).filter(|_| is_large);
                let key = key(slide.mark, around);
                let is_there = |picture: &Picture| picture.key == key && picture.scale == scale;
                if picture.as_ref().is_some_and(is_there) {
                    continue;
                }
                let rank = match (is_seen, is_large == !is_small) {
                    (true, true) => u8::from(picture.is_some()),
                    (_, true) => 2,
                    (_, false) => 3,
                };
                if next.as_ref().is_none_or(|(least, ..)| rank < *least) {
                    next = Some((rank, index, is_large, key));
                }
            }
        }
        let Some((_, index, is_large, key)) = next else {
            return;
        };
        let scale = if is_large { zoom * factor } else { small };
        let slot = &slides.surface.seen[index];
        // Somebody who types or zooms does not need to see each step here. When something else
        // changed, such as with an undo, all that can be seen changes at once.
        let has_old = match is_large {
            true => slot.large.as_ref().is_some_and(|old| old.scale != scale),
            false => slot.small.is_some(),
        };
        let generation = slides.generation;
        if has_old && std::mem::take(&mut slides.surface.waits) {
            slides.surface.drawing = Some(cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(REST).await;
                let _ = view.update(cx, |view, cx| {
                    if let Some(slides) = &mut view.slides {
                        slides.surface.drawing = None;
                        cx.notify();
                    }
                });
            }));
            return;
        }
        let print = if is_large {
            self.lay_out_slide(index, cx);
            if let Some(slides) = &mut self.slides {
                slides.look_beside(index);
            }
            let slides = self.slides.as_ref();
            let shown = slides.and_then(|slides| slides.surface.seen.get(index)?.shown.as_ref());
            shown.map(|shown| (shown.print.clone(), shown.layout.bounds))
        } else {
            let (assets, _) = self.assets(cx);
            let deck = self.slides.as_ref().map(|slides| &slides.deck);
            let out = deck
                .and_then(|deck| folio_print::layout_slide(deck, index, &assets, &[], None).ok());
            out.and_then(|mut out| Some((Arc::new(out.print), out.slides.pop()?.bounds)))
        };
        let Some((print, bounds)) = print else {
            return;
        };
        let drawn =
            cx.background_spawn(async move { crate::output::draw_page(&print, 0, scale).ok() });
        let task = cx.spawn_in(window, async move |view, cx| {
            let image = drawn.await;
            let _ = view.update(cx, |view, cx| {
                let Some(slides) = &mut view.slides else {
                    return;
                };
                slides.surface.drawing = None;
                cx.notify();
                let Some(image) = image else {
                    return;
                };
                // If something changed, the next turn sees what is where now.
                let slot = slides.surface.seen.get_mut(index);
                match slot.filter(|_| slides.generation == generation) {
                    Some(slot) => {
                        let slot = if is_large {
                            &mut slot.large
                        } else {
                            &mut slot.small
                        };
                        let picture = Picture {
                            key,
                            scale,
                            image,
                            bounds,
                        };
                        if let Some(old) = slot.replace(picture) {
                            cx.drop_image(old.image, None);
                        }
                    }
                    None => cx.drop_image(image, None),
                }
            });
        });
        if let Some(slides) = &mut self.slides {
            slides.surface.drawing = Some(task);
        }
    }

    // ---- Getting around ----

    /// Works on another slide, wherever that is on the screen.
    pub(super) fn turn_to(&mut self, slide: usize, window: &mut Window, cx: &mut Context<Self>) {
        let is_other = |slides: &Slides| slides.slide != slide;
        if self.slides.as_deref().is_some_and(is_other) {
            if self.slides_writing().is_some() {
                self.finish_writing(window, cx);
                // The words are on the picture again before another slide is drawn first.
                self.lay_out(cx);
                self.draw_slide(window, cx);
            }
            if let Some(slides) = &mut self.slides {
                slides.slide = slide.min(slides.count().saturating_sub(1));
                slides.choose(None);
                slides.hover = None;
                self.lay_out(cx);
            }
            cx.notify();
        }
    }

    pub(super) fn slides_scrolled(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let by = event.delta.pixel_delta(window.line_height());
        if event.modifiers.secondary(cx) {
            self.pinch_slides((f32::from(by.y) * 0.008).exp(), event.position, cx);
            return;
        }
        let Some(slides) = &mut self.slides else {
            return;
        };
        if !slides.scroll_by(-f32::from(by.x), -f32::from(by.y)) {
            return;
        }
        cx.notify();
        if slides.hold.is_some() || slides.is_all() {
            return;
        }
        // The slide in the middle is the one that somebody reads. Who chose something or writes
        // stays with that as long as it can be seen.
        let room = slides.room.get();
        let middle = point(room.center().x, room.center().y);
        let nearest = slides.slide_at(middle);
        let is_busy = slides.writing.is_some() || !slides.chosen.is_empty();
        if !is_busy || !slides.in_view().contains(&slides.slide) {
            self.turn_to(nearest, window, cx);
        }
    }

    /// Two fingers, or the wheel with the key of the zoom.
    pub(super) fn pinch_slides(&mut self, by: f32, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        if slides.hold.is_some() {
            return;
        }
        let bounds = slides.bounds();
        let plan = slides.plan(&bounds);
        let (now, fit, (least, most)) = (slides.surface.grid.zoom, plan.fit(), plan.range());
        let surface = &mut slides.surface;
        if (surface.pinch / now - 1.).abs() > 0.04 {
            surface.pinch = now;
        }
        surface.pinch = (surface.pinch * by).clamp(least.min(fit), most.max(fit));
        surface.focal = Some(at);
        let percent = percent_of(surface.pinch) as u16;
        let is_fit = (surface.pinch / fit - 1.).abs() < 0.015;
        slides.surface.zoom = (!is_fit).then_some(percent);
        cx.notify();
    }

    pub(crate) fn zoom_slides(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let bounds = slides.bounds();
        let plan = slides.plan(&bounds);
        let zoom = match command {
            Command::ZoomIn => Some(plan.step(&slides.surface.grid, true)),
            Command::ZoomOut => Some(plan.step(&slides.surface.grid, false)),
            _ if slides.is_all() => None,
            _ => Some(100),
        };
        slides.surface.zoom = zoom;
        cx.notify();
    }

    /// Without a size they fit the room.
    pub(crate) fn set_slides_zoom(&mut self, zoom: Option<u16>, cx: &mut Context<Self>) {
        if let Some(slides) = &mut self.slides {
            slides.surface.zoom = zoom;
            cx.notify();
        }
    }

    pub(crate) fn slides_zoom(&self) -> Option<u16> {
        self.slides.as_ref()?.surface.zoom
    }

    pub(crate) fn shows_all_slides(&self) -> bool {
        self.slides.as_ref().is_some_and(|slides| slides.is_all())
    }

    /// To the view of all slides, and back.
    pub(crate) fn toggle_all_slides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        if slides.is_all() {
            let slide = slides.slide;
            self.go_into_slide(slide, window, cx);
            return;
        }
        slides.surface.all = true;
        slides.surface.reveal = Some(Reveal::Nearest);
        slides.choose(None);
        slides.hover = None;
        slides.surface.swap_zoom();
        cx.notify();
    }

    /// Leaves the view of all slides, to work on one.
    pub(super) fn go_into_slide(
        &mut self,
        slide: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(slides) = &mut self.slides
            && std::mem::take(&mut slides.surface.all)
        {
            slides.surface.swap_zoom();
        }
        self.go_to_slide(slide, window, cx);
    }

    /// Shows what lies beside a slide, or only the slide.
    fn toggle_beside(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_writing(window, cx);
        self.turn_to(index, window, cx);
        if let Some(slides) = &mut self.slides {
            slides.choose(None);
            if let Some(seen) = slides.surface.seen.get_mut(index) {
                seen.is_open = !seen.is_open;
            }
        }
        cx.notify();
    }

    // ---- What is on the screen ----

    /// The slides with their numbers, and where a new one goes.
    pub(super) fn render_pages(
        &self,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(slides) = &self.slides else {
            return Vec::new();
        };
        let room = slides.room.get();
        let (is_all, is_small) = (slides.is_all(), slides.has_small());
        let seen = slides.in_view();
        let mut shown = Vec::new();
        let mut pictures = Vec::new();
        for index in seen.clone() {
            let sheet = slides.sheet(index);
            shown.push(
                sheet
                    .place(slides.paper())
                    .bg(white())
                    .shadow_md()
                    .into_any_element(),
            );
            let slot = &slides.surface.seen[index];
            let picture = match is_small {
                true => slot.small.as_ref().or(slot.large.as_ref()),
                false => slot.large.as_ref().or(slot.small.as_ref()),
            };
            if let Some(picture) = picture {
                let mut bounds = sheet.on_screen(picture.bounds);
                if picture.scale == slides.surface.grid.zoom * slides.surface.factor {
                    let factor = slides.surface.factor;
                    let whole = |at: Pixels| px((f32::from(at) * factor).round() / factor);
                    bounds.origin = bounds.origin.map(whole);
                }
                let mask = if is_all { sheet.page } else { bounds };
                pictures.push((picture.image.clone(), bounds, mask));
            }
        }
        let pictures = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                for (image, bounds, mask) in pictures {
                    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                        let corners = Corners::default();
                        let _ = window.paint_image(bounds, bounds, corners, image, 0, false);
                    });
                }
            },
        );
        shown.push(pictures.absolute().size_full().into_any_element());
        let has_focus = slides.focus.is_focused(window);
        for index in seen {
            shown.push(self.render_caption(index, room, has_focus, p, cx));
        }
        let tile = slides.on_window(slides.surface.grid.tile);
        if tile.top() < room.bottom() {
            let new = button("slides-new", p, cx)
                .when(!is_all, |new| new.h(tile.size.height))
                .when(is_all, |new| new.size_full())
                .icon(icon(regular::ADD, metrics::ICON, p.muted))
                .label_text(Command::NewSlide.label(), cx)
                .on_click(cx.listener(|view, _, window, cx| {
                    if let Some(slides) = &mut view.slides {
                        slides.slide = slides.count().saturating_sub(1);
                    }
                    view.run_for_slides(Command::NewSlide, window, cx);
                }));
            shown.push(
                div()
                    .absolute()
                    .left(tile.left() - room.left())
                    .top(tile.top() - room.top())
                    .w(tile.size.width)
                    .h(tile.size.height)
                    .flex()
                    .justify_center()
                    .when(is_all, |tile| {
                        tile.border(metrics::SEPARATOR)
                            .border_dashed()
                            .border_color(p.border)
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(new)
                    .into_any_element(),
            );
        }
        shown
    }

    /// The number of a slide, by which it is taken to another place. In the view of all slides
    /// it is taken by all of it.
    fn render_caption(
        &self,
        index: usize,
        room: Bounds<Pixels>,
        has_focus: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slides = self.slides.as_ref().expect("slides");
        let is_all = slides.is_all();
        let page = slides.page_of(index);
        let cell = slides.on_window(slides.surface.grid.cells[index]);
        let is_current = slides.slide == index;
        let slot = &slides.surface.seen[index];
        let picture = slot.small.as_ref().or(slot.large.as_ref());
        let width = page.size.width.min(px(SMALL));
        let drag = SlideDrag {
            view: cx.entity_id(),
            index,
            image: picture.map(|picture| picture.image.clone()),
            size: size(width, page.size.height * (width / page.size.width)),
        };
        let beside = (!is_all && slot.beside > 0).then(|| {
            let mut args = fluent_bundle::FluentArgs::new();
            args.set("count", slot.beside);
            let label = match slot.is_open {
                true => tr("slides-beside-hide"),
                false => tr_args("slides-beside-show", &args),
            };
            let toggle = button(("slides-beside", index), p, cx)
                .h(px(CAPTION - 4.))
                .text_color(p.muted)
                .label_text(label, cx)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.toggle_beside(index, window, cx);
                }));
            div()
                .absolute()
                // Right above the slide, also when something lies there.
                .top(page.top() - cell.top())
                .right(Pixels::ZERO)
                .rounded(metrics::S4)
                .when(slot.is_open, |toggle| toggle.bg(p.surround))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(toggle)
        });
        let is_hidden = slides.is_hidden(index);
        let number = slides.number_of(index);
        let handle = div()
            .id(("slide-number", index))
            .role(Role::ListItem)
            .aria_label(number.clone())
            .test_support()
            .absolute()
            .top(Pixels::ZERO)
            .left(Pixels::ZERO)
            .w_full()
            .h(if is_all {
                cell.size.height + px(CAPTION)
            } else {
                px(CAPTION)
            })
            .cursor(if is_all {
                CursorStyle::PointingHand
            } else {
                CursorStyle::OpenHand
            })
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                let modifiers = event.modifiers();
                if is_all && (modifiers.secondary(cx) || modifiers.shift) {
                    if let Some(slides) = &mut view.slides {
                        slides.pick(index, modifiers.shift, modifiers.secondary(cx));
                    }
                    view.go_to_slide(index, window, cx);
                } else if is_all {
                    view.go_into_slide(index, window, cx);
                } else {
                    view.go_to_slide(index, window, cx);
                }
            }));
        let ring = (is_all && slides.picked().contains(&index)).then(|| {
            let color = if has_focus {
                p.accent_ink
            } else {
                p.accent_ink.opacity(0.55)
            };
            div()
                .absolute()
                .top(px(CAPTION - 3.))
                .left(-metrics::S3)
                .right(-metrics::S3)
                .bottom(-metrics::S3)
                .rounded(metrics::S4)
                .border(metrics::S2)
                .border_color(color)
        });
        div()
            .absolute()
            .left(page.left() - room.left())
            .top(cell.top() - room.top() - px(CAPTION))
            .w(page.size.width)
            .h(cell.size.height + px(CAPTION))
            .child(
                div()
                    .h(px(CAPTION))
                    .flex()
                    .items_center()
                    .text_size(metrics::text_small(cx))
                    .text_color(if is_current { p.ink } else { p.muted })
                    .when(is_current, |number| {
                        number.font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(is_hidden, |number| {
                        number.gap(metrics::S4).child(icon(
                            regular::EYE_OFF,
                            metrics::SMALL_ICON,
                            p.muted,
                        ))
                    })
                    .child(number),
            )
            .children(ring)
            .children(self.drop_zones(index, is_all, p, cx))
            .child(handle)
            .children(beside)
            .into_any_element()
    }

    /// The two halves of a slide, where another one can be put before or after it.
    pub(super) fn drop_zones(
        &self,
        index: usize,
        is_across: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> [AnyElement; 2] {
        let view = cx.entity_id();
        [false, true].map(|after| {
            let half = px(-GAP / 2.);
            div()
                .id((if after { "slide-after" } else { "slide-before" }, index))
                .absolute()
                .map(|zone| match (is_across, after) {
                    (true, true) => zone
                        .top(px(CAPTION))
                        .bottom(Pixels::ZERO)
                        .left(relative(0.5))
                        .right(half),
                    (true, false) => zone
                        .top(px(CAPTION))
                        .bottom(Pixels::ZERO)
                        .right(relative(0.5))
                        .left(half),
                    (false, true) => zone
                        .left(Pixels::ZERO)
                        .right(Pixels::ZERO)
                        .top(relative(0.5))
                        .bottom(half),
                    (false, false) => zone
                        .left(Pixels::ZERO)
                        .right(Pixels::ZERO)
                        .bottom(relative(0.5))
                        .top(half),
                })
                .drag_over(move |style, drag: &SlideDrag, _, _| {
                    if drag.view != view || target(drag.index, index, after) == drag.index {
                        return style;
                    }
                    let style = style.border_color(p.accent_ink);
                    match (is_across, after) {
                        (true, true) => style.border_r(metrics::S3),
                        (true, false) => style.border_l(metrics::S3),
                        (false, true) => style.border_b(metrics::S3),
                        (false, false) => style.border_t(metrics::S3),
                    }
                })
                .on_drop(cx.listener(move |shown, drag: &SlideDrag, window, cx| {
                    if drag.view != view {
                        return;
                    }
                    let picked = shown.slides.as_ref().map(|slides| slides.picked());
                    let picked = picked.filter(|picked| picked.contains(&drag.index));
                    let moved = picked.unwrap_or_else(|| vec![drag.index]);
                    shown.move_slides(&moved, index + usize::from(after), window, cx);
                }))
                .into_any_element()
        })
    }

    /// Moves the surface while a slide is taken over its edge.
    pub(super) fn watch_slide_drag(stage: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        stage.on_drag_move(
            cx.listener(|view, event: &DragMoveEvent<SlideDrag>, _, cx| {
                let Some(slides) = &mut view.slides else {
                    return;
                };
                let by = slides.pull(event.event.position);
                if by != 0. && slides.scroll_by(0., by) {
                    cx.notify();
                }
            }),
        )
    }
}

impl Slides {
    fn plan<'a>(&self, bounds: &'a [Rect]) -> Plan<'a> {
        let room = self.room.get().size;
        Plan {
            size: self.size(),
            bounds,
            all: self.surface.all,
            room: (f32::from(room.width), f32::from(room.height)),
        }
    }

    /// Whether the small pictures are enough for the size of the slides.
    fn has_small(&self) -> bool {
        self.is_all() && self.size().0 * self.zoom() <= SMALL + 1.
    }

    pub(super) fn paper(&self) -> Rect {
        let (width, height) = self.size();
        Rect {
            left: 0.,
            top: 0.,
            width,
            height,
        }
    }

    pub(super) fn sheet(&self, index: usize) -> Sheet {
        Sheet {
            page: self.page_of(index),
            zoom: self.zoom(),
            room: self.room.get(),
        }
    }

    pub(super) fn zoom(&self) -> f32 {
        // Before the first frame there is no surface.
        match self.surface.grid.zoom {
            0. => 1.,
            zoom => zoom,
        }
    }
}

/// The number that a slide gets when it goes before or after another one.
pub(crate) fn target(from: usize, at: usize, after: bool) -> usize {
    let to = at + usize::from(after);
    if to > from { to - 1 } else { to }
}
