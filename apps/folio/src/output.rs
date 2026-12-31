//! The printed pages, beside the text or filling the window.
//!
//! Each change lays the folio out again and draws the pages in view, away from
//! the main thread. The last good pages stay until the new ones are ready.
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    io,
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use fluent_bundle::FluentArgs;
use folio_editor::{BufferSnapshot, PAGE_INSET, PageScrollbar, ReadingPlace, Sheet};
use folio_format::{Fields, Lists};
use folio_print::{PrintError, PrintLayout, TextLine};
use gpui_kit::{
    accesskit::{Action, ActionData},
    base::{ScrollBounce, ScrollbarHandle, VirtualListScrollHandle, v_virtual_list},
    component::{
        ActiveTheme,
        resizable::{HandleEdge, resize_handle},
    },
    prelude::*,
    *,
};

use crate::{
    document_view::DocumentView,
    documents::Mode,
    l10n::{tr, tr_args},
    metrics,
    palette::Palette,
    preferences::{OutputPane, Settings},
    workspace::Workspace,
    zoom::ZoomOf,
};

/// Paper at true size: 100% zoom shows a point as 96/72 px, as Rich Text does.
pub(crate) const PAGE_SCALE: f32 = crate::preferences::PIXELS_PER_POINT;

/// Two of the largest pages: one may leave the view while the next comes in.
const CACHE_BYTES: usize = 2 * PAGE_BYTES;
/// A page at the largest zoom, sharp on a screen of double density.
const PAGE_BYTES: usize = 64 * 1024 * 1024;
const CACHE_PAGES: usize = 64;
/// The space above each page, so the first one is level with the text's page.
const PAGE_GAP: Pixels = metrics::S8;
/// The space kept between the caret's line and the edge of the output.
const REVEAL_MARGIN: Pixels = metrics::S24;

/// Where the output is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Beside,
    Window,
}

/// What has printed pages to show: a document, a presentation or the sheets of a book.
pub(crate) trait Paged: Render + EventEmitter<OutputJump> {
    /// Whether a double click on a page goes to what prints there.
    const JUMPS: bool;

    fn output(&mut self) -> &mut Output;
    fn output_focus(&self) -> &FocusHandle;
    /// Lays out and draws again where the pages are not those of now.
    fn update_output(&mut self, fit: Fit, window: &mut Window, cx: &mut Context<Self>);
    /// Moves one side to where the other went.
    fn scroll_together(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

pub(crate) struct Output {
    pub shown: Option<Shown>,
    /// The size the reader chose, in percent. Without one the pages are as
    /// wide as their room, up to their true size.
    pub zoom: Option<u16>,
    error: Option<SharedString>,
    scroll: PageScrollbar<VirtualListScrollHandle>,
    /// The page the reader asked for, while it is in view.
    page: Option<usize>,
    /// What the last layout was made from, also when it failed.
    made_from: Option<MadeFrom>,
    /// Something outside this document's text changed.
    stale: bool,
    drawing: Option<Task<()>>,
    /// The size of the output when it was last drawn.
    size: Size<Pixels>,
    /// Where the two sides were when they were last lined up.
    lined_up: Option<LinedUp>,
    /// The page of the slide that was last on the screen.
    slide: Option<usize>,
    /// The next move of the text came from the output, which stays still.
    hold: bool,
    /// Where in the window the pages stay while their size changes.
    focal: Option<Point<Pixels>>,
    /// Where the output is in the window.
    origin: Point<Pixels>,
}

struct LinedUp {
    text: ReadingPlace,
    caret: usize,
    /// How far down the pages the reader is.
    top: Pixels,
}

pub(crate) struct Shown {
    pub layout: Arc<PrintLayout>,
    /// The text that prints there. A sheet has none.
    text: Option<BufferSnapshot>,
    pub pages: Pages,
    /// Of each page.
    scales: Vec<Scale>,
    /// Where each page's row starts, and after them where the last one ends.
    starts: Vec<Pixels>,
}

/// Pixels for each point, on screen and in the pictures of the pages.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scale {
    screen: f32,
    raster: f32,
}

/// What decides the size of a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fit {
    /// The size the reader chose, in percent.
    zoom: Option<u16>,
    /// The room for a page.
    width: Pixels,
    display: f32,
}

impl Fit {
    fn scales(self, layout: &PrintLayout) -> Vec<Scale> {
        (0..layout.page_count())
            .map(|page| self.scale(layout.page_size(page)))
            .collect()
    }

    fn scale(self, (width, height): (f32, f32)) -> Scale {
        let screen = match self.zoom {
            Some(percent) => PAGE_SCALE * f32::from(percent) / 100.,
            None => PAGE_SCALE.min(f32::from(self.width) / width),
        };
        Scale {
            screen,
            // Within the memory a page may use.
            raster: (screen * self.display).min((PAGE_BYTES as f32 / (4. * width * height)).sqrt()),
        }
    }
}

struct MadeFrom {
    text: BufferSnapshot,
    fields: Option<Arc<Fields>>,
    lists: Arc<Lists>,
    fit: Fit,
}

/// Pages laid out and drawn away from the main thread.
struct Drawn {
    from: MadeFrom,
    /// The page the caret prints on.
    caret: usize,
    layout: Laid,
}

/// Pages that are laid out, with the pictures of those in view.
pub(crate) type Laid = io::Result<(Arc<PrintLayout>, Vec<(usize, PageRaster)>)>;

pub(crate) type PageRaster = Result<Arc<RenderImage>, PrintError>;

pub(crate) type Pages = Rc<RefCell<PageCache>>;

pub(crate) enum PageImage {
    Ready(Arc<RenderImage>),
    Failed(SharedString),
}

pub(crate) struct CachedPage {
    pub image: PageImage,
    bytes: usize,
    used: u64,
}

#[derive(Default)]
pub(crate) struct PageCache {
    pub entries: HashMap<usize, CachedPage>,
    bytes: usize,
    clock: u64,
    retired: bool,
}

impl PageCache {
    fn insert(&mut self, index: usize, result: PageRaster, window: &mut Window) {
        let (image, bytes) = match result {
            Ok(image) => {
                let size = image.size(0);
                let bytes = size.width.0 as usize * size.height.0 as usize * 4;
                debug_assert!(bytes <= PAGE_BYTES);
                (PageImage::Ready(image), bytes)
            }
            Err(error) => (
                PageImage::Failed(output_error(crate::diagnostics::print_diagnostic(&error))),
                0,
            ),
        };
        while self.bytes + bytes > CACHE_BYTES || self.entries.len() >= CACHE_PAGES {
            let (&oldest, _) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .unwrap();
            let entry = self.entries.remove(&oldest).unwrap();
            self.bytes -= entry.bytes;
            release_image(entry.image, window);
        }
        self.clock += 1;
        self.entries.insert(
            index,
            CachedPage {
                image,
                bytes,
                used: self.clock,
            },
        );
        self.bytes += bytes;
    }

    fn retire(&mut self, window: &mut Window) {
        self.retired = true;
        self.bytes = 0;
        for (_, entry) in self.entries.drain() {
            release_image(entry.image, window);
        }
    }
}

fn release_image(image: PageImage, window: &mut Window) {
    if let PageImage::Ready(image) = image {
        let _ = window.drop_image(image);
    }
}

/// A retired raster may still be rendering. Keep its slot until it finishes,
/// including across zoom changes, tab changes and reopening the output.
#[derive(Default)]
struct RasterJobs(HashSet<WindowId>);

impl Global for RasterJobs {}

/// A double click, or a key, on a page: show the text that prints there.
pub(crate) struct OutputJump {
    pub page: usize,
    pub file: Option<String>,
    pub offset: usize,
}

impl OutputJump {
    fn page(layout: &PrintLayout, index: usize) -> Self {
        let source = layout.page_source(index);
        Self {
            page: index,
            file: source
                .and_then(|source| source.part.as_deref())
                .map(str::to_owned),
            offset: source.map_or(0, |source| source.bytes.start),
        }
    }
}

impl Default for Output {
    fn default() -> Self {
        Self {
            shown: None,
            zoom: None,
            error: None,
            scroll: PageScrollbar::new(VirtualListScrollHandle::new()),
            page: None,
            made_from: None,
            stale: false,
            drawing: None,
            size: Size::default(),
            lined_up: None,
            slide: None,
            hold: false,
            focal: None,
            origin: Point::default(),
        }
    }
}

impl Output {
    pub fn clear(&mut self, window: &mut Window) {
        if let Some(shown) = &self.shown {
            shown.pages.borrow_mut().retire(window);
        }
        *self = Self {
            zoom: self.zoom,
            ..Self::default()
        };
    }

    /// The size of the pages, in percent of their true size.
    pub fn percent(&self) -> u16 {
        self.zoom.unwrap_or_else(|| {
            let scale = self.shown.as_ref().zip(self.current_page());
            scale.map_or(100, |(shown, page)| {
                (shown.scales[page].screen / PAGE_SCALE * 100.).round() as u16
            })
        })
    }

    /// Another size, with what is at a place of the window left there.
    pub fn zoom_around(&mut self, percent: u16, at: Point<Pixels>) {
        self.zoom = Some(percent);
        self.focal = Some(at - self.origin);
    }

    /// Lay out again for a change outside this document's text.
    pub fn refresh(&mut self) {
        self.stale = true;
    }

    /// Bring the pages to the text at the next chance.
    pub fn line_up(&mut self) {
        self.lined_up = None;
    }

    /// Let the text move without the output following, once.
    pub fn hold(&mut self) {
        self.hold = self.shown.is_some();
    }

    /// The pages as another document of the folio left them.
    pub fn handed_over(self) -> Self {
        Self {
            made_from: None,
            drawing: None,
            lined_up: None,
            ..self
        }
    }

    /// The page at the top of the view, from zero, and the number of pages.
    pub fn ready_page(&self) -> Option<(usize, usize)> {
        Some((
            self.current_page()?,
            self.shown.as_ref()?.layout.page_count(),
        ))
    }

    pub fn current_page(&self) -> Option<usize> {
        let shown = self.shown.as_ref()?;
        let top = -self.scroll.handle().offset().y;
        if let Some(page) = self.page
            && let Some((start, end)) = shown.row(page)
            && end > top
            && start < top + self.size.height
        {
            return Some(page);
        }
        // Allow for rounding at a scrolled page boundary.
        Some(shown.page_at(top + metrics::SEPARATOR))
    }

    pub(crate) fn select_page(&mut self, index: usize) {
        self.page = Some(index);
        if let Some((start, _)) = self.shown.as_ref().and_then(|shown| shown.row(index)) {
            self.scroll_to(start);
        }
    }

    /// The pages at least partly in view, as it was last drawn.
    pub fn pages_in_view(&self) -> Range<usize> {
        let Some(shown) = &self.shown else {
            return 0..0;
        };
        let top = -self.scroll.handle().offset().y;
        shown.page_at(top)..shown.page_at(top + self.size.height) + 1
    }

    #[cfg(test)]
    pub fn scroll(&self) -> &VirtualListScrollHandle {
        self.scroll.handle()
    }

    /// Where on the way down the pages the text at `offset` is.
    fn height_of(&self, file: Option<&str>, offset: usize) -> Option<Pixels> {
        let shown = self.shown.as_ref()?;
        let (page, down) = shown.layout.place_of(file, offset)?;
        Some(shown.starts[page] + PAGE_GAP + px(down * shown.scales[page].screen))
    }

    /// The text at this height on the way down the pages.
    fn text_at(&self, height: Pixels) -> Option<(Option<&str>, usize)> {
        let shown = self.shown.as_ref()?;
        let page = shown.page_at(height);
        let down = height - shown.starts[page] - PAGE_GAP;
        shown
            .layout
            .text_at(page, down / px(shown.scales[page].screen))
    }

    /// How far down the pages can scroll.
    fn end(&self) -> Pixels {
        self.shown.as_ref().map_or(Pixels::ZERO, |shown| {
            let length = shown.starts.last().unwrap();
            (*length + PAGE_GAP - self.size.height).max(Pixels::ZERO)
        })
    }

    /// How far down the pages the reader is.
    fn top(&self) -> Pixels {
        (-self.scroll.handle().offset().y).clamp(Pixels::ZERO, self.end())
    }

    fn scroll_to(&mut self, top: Pixels) {
        let scroll = self.scroll.handle();
        let top = top.clamp(Pixels::ZERO, self.end());
        scroll.set_offset(point(scroll.offset().x, -top));
        if let Some(lined_up) = &mut self.lined_up {
            lined_up.top = top;
        }
    }

    fn fit(&self, window: &Window) -> Fit {
        Fit {
            zoom: self.zoom,
            width: self.size.width - PAGE_INSET * 2.,
            display: window.scale_factor(),
        }
    }

    /// Whether the pages would have another size than those that are shown.
    pub fn is_resized(&self, from: Fit, fit: Fit) -> bool {
        from != fit
            && self
                .shown
                .as_ref()
                .is_none_or(|shown| shown.scales != fit.scales(&shown.layout))
    }

    /// Shows new pages at the place where the reader is.
    pub fn show(
        &mut self,
        laid: Laid,
        text: Option<BufferSnapshot>,
        fit: Fit,
        window: &mut Window,
    ) {
        let (layout, images) = match laid {
            Ok(laid) => laid,
            // The last good pages stay while this cannot be laid out.
            Err(error) => {
                self.error = Some(output_error(crate::diagnostics::file_diagnostic(&error)));
                return;
            }
        };
        self.error = None;
        let pages = Pages::default();
        for (page, image) in images {
            pages.borrow_mut().insert(page, image, window);
        }
        let shown = Shown::new(layout, text, fit, pages);
        let Some(before) = self.shown.replace(shown) else {
            return;
        };
        before.pages.borrow_mut().retire(window);
        // The same place on the page, at another size.
        let offset = self.scroll.handle().offset();
        let focal = self.focal.take().unwrap_or_default();
        let top = focal.y - offset.y;
        let page = before.page_at(top);
        // With every slide hidden there was none.
        let Some((start, end)) = before.row(page) else {
            return;
        };
        let now = self.shown.as_ref().and_then(|shown| shown.row(page));
        if let Some(now) = now.filter(|now| *now != (start, end)) {
            let ratio = (now.1 - now.0) / (end - start);
            // The margin beside a page has one size.
            let along = (focal.x - offset.x - PAGE_INSET).max(Pixels::ZERO);
            let left = PAGE_INSET + along * ratio - focal.x;
            if focal.x > Pixels::ZERO {
                let left = left.max(Pixels::ZERO);
                self.scroll.handle().set_offset(point(-left, offset.y));
            }
            self.scroll_to(now.0 + (top - start) * ratio - focal.y);
        }
    }
}

/// Draws the pages in view.
pub(crate) fn draw_pages(
    layout: &PrintLayout,
    in_view: impl Fn(usize) -> bool,
    fit: Fit,
) -> Vec<(usize, PageRaster)> {
    (0..layout.page_count())
        .filter(|page| in_view(*page))
        .map(|page| {
            let raster = fit.scale(layout.page_size(page)).raster;
            (page, draw_page(layout, page, raster))
        })
        .collect()
}

impl Shown {
    fn new(layout: Arc<PrintLayout>, text: Option<BufferSnapshot>, fit: Fit, pages: Pages) -> Self {
        let scales = fit.scales(&layout);
        let mut end = Pixels::ZERO;
        let rows = scales.iter().enumerate().map(|(page, scale)| {
            end += px(layout.page_size(page).1 * scale.screen) + PAGE_GAP;
            end
        });
        let starts = std::iter::once(Pixels::ZERO).chain(rows).collect();
        Self {
            layout,
            text,
            pages,
            scales,
            starts,
        }
    }

    /// Where a page's row starts and ends on the way down.
    fn row(&self, page: usize) -> Option<(Pixels, Pixels)> {
        Some((*self.starts.get(page)?, *self.starts.get(page + 1)?))
    }

    /// The page at this height on the way down, or the one closest to it.
    fn page_at(&self, height: Pixels) -> usize {
        let after = self.starts.partition_point(|start| *start <= height);
        after.min(self.layout.page_count()).saturating_sub(1)
    }
}

impl DocumentView {
    /// Where this document's output is, if it shows.
    pub(crate) fn output_place(&self, cx: &App) -> Option<Place> {
        if self.mode == Mode::Output {
            Some(Place::Window)
        } else {
            (cx.global::<Settings>().output.open && !self.is_plain_file()).then_some(Place::Beside)
        }
    }

    /// Lay out the text as it is now and draw the pages in view.
    fn draw_output(&mut self, fit: Fit, cx: &mut Context<Self>) -> Task<Drawn> {
        let editor = self.editor.read(cx);
        let text = editor.snapshot().clone();
        let fields = editor.package_fields().cloned();
        let lists = editor.records().clone();
        let caret = editor.selections()[0].head;
        let file = self.document_file();
        let kind = self.text_kind();
        let resources = self.resource_loader(cx);
        let mut output = self.output_sources.clone();
        let in_view = self.output.pages_in_view();
        // At another size the pages say the same.
        let made = self.output.made_from.as_ref().filter(|from| {
            let is_same = match (&fields, &from.fields) {
                (Some(new), Some(old)) => Arc::ptr_eq(new, old),
                (new, old) => new.is_none() && old.is_none(),
            };
            let is_same = is_same && Arc::ptr_eq(&lists, &from.lists);
            is_same && from.fit != fit && from.text.is_same(&text)
        });
        let made = made.filter(|_| !self.output.stale && self.output.error.is_none());
        let made = made.and(self.output.shown.as_ref());
        let made = made.map(|shown| shown.layout.clone());
        self.output.stale = false;
        cx.background_spawn(async move {
            let source = text.text();
            let mut caret_page = 0;
            if let Some(file) = &file {
                output.open.insert(file.clone(), source.clone());
            }
            let layout = resources().and_then(|resources| {
                let layout = if let Some(layout) = made {
                    layout
                } else {
                    output.read_closed(&resources)?;
                    Arc::new(output.pdf_layout(&source, &resources, kind)?)
                };
                // The caret's page too: it may be about to come into view.
                let page = layout.page_map().page_at(file.as_deref(), caret);
                caret_page = page.unwrap_or_default();
                let is_seen = |page| in_view.contains(&page) || page == caret_page;
                let images = draw_pages(&layout, is_seen, fit);
                Ok((layout, images))
            });
            Drawn {
                from: MadeFrom {
                    text,
                    fields,
                    lists,
                    fit,
                },
                caret: caret_page,
                layout,
            }
        })
    }

    fn show_drawn(&mut self, drawn: Drawn, window: &mut Window, cx: &mut Context<Self>) {
        let output = &mut self.output;
        let is_first = output.shown.is_none();
        let text = Some(drawn.from.text.clone());
        output.show(drawn.layout, text, drawn.from.fit, window);
        // Open at the page the reader was writing on.
        if is_first && drawn.caret > 0 && self.mode == Mode::Output {
            output.select_page(drawn.caret);
        }
        output.made_from = Some(drawn.from);
        cx.notify();
    }

    /// Show the pages at once, before the capture's only frame.
    #[cfg(debug_assertions)]
    pub(crate) fn stage_output_capture(
        &mut self,
        mut room: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != Mode::Output {
            room.width *= f32::from(cx.global::<Settings>().output.percent) / 100.;
            room.height -= metrics::RIBBON_CARD * 2.;
        }
        self.output.size = room;
        let drawn = self.draw_output(self.output.fit(window), cx);
        let drawn = cx.foreground_executor().block_on(drawn);
        self.show_drawn(drawn, window, cx);
    }
}

impl EventEmitter<OutputJump> for DocumentView {}

impl Paged for DocumentView {
    const JUMPS: bool = true;

    fn output(&mut self) -> &mut Output {
        &mut self.output
    }

    fn output_focus(&self) -> &FocusHandle {
        &self.output_focus
    }

    /// Lay the folio out with the latest text, one layout at a time.
    fn update_output(&mut self, fit: Fit, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let current = self.output.made_from.as_ref().is_some_and(|from| {
            !self.output.is_resized(from.fit, fit)
                && from.text.is_same(editor.snapshot())
                && Arc::ptr_eq(editor.records(), &from.lists)
                && match (editor.package_fields(), &from.fields) {
                    (Some(new), Some(old)) => Arc::ptr_eq(new, old),
                    (new, old) => new.is_none() && old.is_none(),
                }
        });
        if self.output.drawing.is_some() || (current && !self.output.stale) {
            return;
        }
        let drawn = self.draw_output(fit, cx);
        self.output.drawing = Some(cx.spawn_in(window, async move |view, cx| {
            let drawn = drawn.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.output.drawing = None;
                view.show_drawn(drawn, window, cx);
            });
        }));
    }

    /// Move the side the reader left alone to where the other one went, once
    /// the pages show the text as it is now.
    fn scroll_together(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &self.output.shown else {
            return;
        };
        let editor = self.editor.read(cx);
        let text = shown.text.as_ref();
        if !text.is_some_and(|text| text.is_same(editor.snapshot())) {
            return;
        }
        if self.is_slides() {
            let page = self.printed_page(self.slide_at_caret(cx));
            if self.output.slide != page {
                self.output.slide = page;
                if let Some(page) = page.filter(|_| cx.global::<Settings>().output.linked) {
                    self.output.select_page(page);
                }
            }
            return;
        }
        let Some(text) = editor.reading_place() else {
            return;
        };
        let height = self.output.size.height;
        // Both sides line up at a place that goes down with the reader, from
        // the first line at the start to the last one at the end.
        let page = shown.page_at(self.output.top());
        let lead = PAGE_GAP + px(shown.layout.top_margin(page) * shown.scales[page].screen);
        let lead = lead.min(height / 3.);
        let level = |down: f32| lead + (height - lead * 2.) * down;
        let caret = editor.selections()[0].head;
        let top = self.output.top();
        let file = self.document_file();
        let before = self.output.lined_up.replace(LinedUp {
            text: text.clone(),
            caret,
            top,
        });
        if std::mem::take(&mut self.output.hold) || !cx.global::<Settings>().output.linked {
            return;
        }
        // A line can stand where the other side has nothing, as between two
        // pages. The side that follows then waits, and never turns back.
        if before
            .as_ref()
            .is_none_or(|before| !before.text.same_scroll(&text))
        {
            if let Some(start) = self.output.height_of(file.as_deref(), text.row.start)
                && let Some(end) = self.output.height_of(file.as_deref(), text.row.end)
            {
                let to = start + (end - start) * text.within - level(text.down);
                self.output.scroll_to(match &before {
                    Some(before) if text.is_after(&before.text) => to.max(top),
                    Some(_) => to.min(top),
                    None => to,
                });
            }
        } else if let Some(before) = before.as_ref().filter(|before| before.top != top) {
            let end = self.output.end();
            let down = if end > Pixels::ZERO { top / end } else { 0. };
            let Some((part, offset)) = self.output.text_at(top + level(down)) else {
                return;
            };
            // Below the last line there is only the end of the text.
            let ended = self.output.text_at(end + height) == Some((part, offset));
            let down = if ended { 1. } else { down };
            // Another document of the folio may print there.
            if part == file.as_deref() {
                let ahead = top > before.top;
                let moved = self.editor.update(cx, |editor, _| {
                    editor
                        .scroll_to_text(offset, down, ahead, window)
                        .then(|| editor.reading_place())
                });
                if let (Some(Some(text)), Some(lined_up)) = (moved, &mut self.output.lined_up) {
                    lined_up.text = text;
                    window.request_animation_frame();
                }
            }
            return;
        }
        if before.is_some_and(|before| before.caret != caret)
            && let Some(at) = self.output.height_of(file.as_deref(), caret)
        {
            let top = self.output.top();
            let line = REVEAL_MARGIN * 2.;
            if at - REVEAL_MARGIN < top {
                self.output.scroll_to(at - REVEAL_MARGIN);
            } else if at + line > top + height {
                self.output.scroll_to(at + line - height);
            }
        }
    }
}

/// The pages, with the keys that turn them.
pub(crate) fn render_output<T: Paged>(
    host: &mut T,
    place: Place,
    window: &mut Window,
    cx: &mut Context<T>,
) -> AnyElement {
    let dark = cx.theme().is_dark();
    // The first frame finds out how much room there is.
    if host.output().size.width > Pixels::ZERO {
        let fit = host.output().fit(window);
        host.update_output(fit, window, cx);
    }
    let focus = host.output_focus().clone();
    let output = host.output();
    let body = match (&output.shown, &output.error) {
        (Some(shown), _) => {
            pages(shown, place, &output.scroll, cx.entity(), dark).into_any_element()
        }
        (None, Some(error)) => output_message(error.clone()).into_any_element(),
        (None, None) => output_message(tr("preparing-output")).into_any_element(),
    };
    let view = cx.entity();
    let measure = canvas(
        move |bounds, window, cx| {
            view.update(cx, |view, cx| {
                view.output().origin = bounds.origin;
                if view.output().size != bounds.size {
                    view.output().size = bounds.size;
                    window.request_animation_frame();
                }
                if place == Place::Beside {
                    view.scroll_together(window, cx);
                }
            })
        },
        |_, _, _, _| {},
    );
    let p = Palette::shade(dark, cx);
    div()
        .id("output")
        .role(Role::ScrollView)
        .aria_label(tr("output"))
        .track_focus(&focus)
        .test_support()
        .size_full()
        .relative()
        .on_key_down(cx.listener(output_key::<T>))
        // Before the pages, so they are drawn where the text is now.
        .child(measure.absolute().inset(Pixels::ZERO))
        .child(body)
        .when_some(
            output.error.clone().filter(|_| output.shown.is_some()),
            |output, error| {
                output.child(
                    output_message(error)
                        .id("output-error")
                        .test_support()
                        .h_auto()
                        .absolute()
                        .bottom(Pixels::ZERO)
                        .bg(p.surround),
                )
            },
        )
        .when_some(
            output.ready_page().filter(|(_, count)| *count > 0),
            |output, (current, count)| output.child(page_picker(current, count, cx.weak_entity())),
        )
        .into_any_element()
}

fn output_key<T: Paged>(
    host: &mut T,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    if event.keystroke.modifiers != Modifiers::none() {
        return;
    }
    let Some((current, count)) = host.output().ready_page() else {
        return;
    };
    let last = count.saturating_sub(1);
    let target = match event.keystroke.key.as_str() {
        "pageup" => current.saturating_sub(1),
        "pagedown" => (current + 1).min(last),
        "home" => 0,
        "end" => last,
        "enter" if T::JUMPS => {
            jump_from_page(host, current, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        _ => return,
    };
    host.output().select_page(target);
    cx.notify();
    window.prevent_default();
    cx.stop_propagation();
}

fn jump_from_page<T: Paged>(host: &mut T, index: usize, cx: &mut Context<T>) {
    if let Some(shown) = &host.output().shown {
        let jump = OutputJump::page(&shown.layout, index);
        cx.emit(jump);
    }
}

impl Workspace {
    /// The output of what is in front, and where it is if it shows.
    pub(crate) fn output_in_front<'a>(
        &'a self,
        cx: &'a App,
    ) -> Option<(&'a Output, Option<Place>)> {
        if let Some(book) = self.active_book() {
            let output = book.output.read(cx);
            return Some((&output.pages, output.place(cx)));
        }
        let view = self.document_tab()?.read(cx);
        Some((&view.output, view.output_place(cx)))
    }

    pub(crate) fn output_fills(&self, cx: &App) -> bool {
        self.output_in_front(cx)
            .is_some_and(|(_, place)| place == Some(Place::Window))
    }

    pub(crate) fn change_output(&self, cx: &mut App, change: impl FnOnce(&mut Output)) {
        if let Some(book) = self.active_book() {
            book.output.update(cx, |output, cx| {
                change(&mut output.pages);
                cx.notify();
            });
        } else if let Some(tab) = self.document_tab() {
            tab.update(cx, |view, cx| {
                change(&mut view.output);
                cx.notify();
            });
        }
    }

    /// The output's part of the document's room.
    pub(crate) fn output_share(&self, cx: &App) -> f32 {
        let percent = self
            .output_resize
            .unwrap_or(cx.global::<Settings>().output.percent);
        f32::from(OutputPane::fit(percent.into())) / 100.
    }

    /// The output beside the text, with a header of its own and an edge to drag
    /// between them.
    pub(crate) fn output_pane(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<shell::workspace::Beside> {
        let pages = if let Some(book) = self.active_book() {
            // It is another one after Save As.
            let (output, folio) = (book.output.clone(), book.folio());
            let is_beside = output.update(cx, |output, cx| {
                output.folio = folio;
                output.place(cx) == Some(Place::Beside)
            });
            if !is_beside {
                return None;
            }
            output.update(cx, |output, cx| {
                render_output(output, Place::Beside, window, cx)
            })
        } else {
            let tab = self
                .document_tab()
                .filter(|tab| tab.read(cx).output_place(cx) == Some(Place::Beside))?
                .clone();
            tab.update(cx, |view, cx| {
                render_output(view, Place::Beside, window, cx)
            })
        };
        let share = self.output_share(cx);
        let finish = |workspace: &mut Self,
                      event: &MouseUpEvent,
                      window: &mut Window,
                      cx: &mut Context<Self>| {
            if event.button == MouseButton::Left
                && let Some(percent) = workspace.output_resize.take()
            {
                workspace.change_settings(|settings| settings.output.percent = percent, window, cx);
            }
        };
        Some(shell::workspace::Beside {
            ribbon: div()
                .w(relative(share))
                .flex_shrink_0()
                .child(self.output_header(p, cx))
                .into_any_element(),
            content: div()
                .id("output-pane")
                .test_support()
                .relative()
                .flex_shrink_0()
                .h_full()
                .w(relative(share))
                .on_drag_move(cx.listener(
                    move |workspace, event: &DragMoveEvent<OutputEdge>, _, cx| {
                        let room = event.bounds.size.width / share;
                        let width = event.bounds.right() - event.event.position.x;
                        let percent = OutputPane::fit(width / room * 100.);
                        if workspace.output_resize != Some(percent) {
                            workspace.output_resize = Some(percent);
                            cx.notify();
                        }
                    },
                ))
                .capture_any_mouse_up(cx.listener(finish))
                .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
                .child(self.zoom_gestures(ZoomOf::Pages, cx))
                .child(pages)
                .child(
                    resize_handle("resize-output", Axis::Horizontal)
                        .inside(HandleEdge::Leading)
                        .on_drag(OutputEdge, |_, _, _, cx| cx.new(|_| OutputEdge)),
                )
                .into_any_element(),
        })
    }
}

/// The edge between the text and the output, while it is dragged.
#[derive(Clone, Copy)]
struct OutputEdge;

impl Render for OutputEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn pages<T: Paged>(
    shown: &Shown,
    place: Place,
    scroll: &PageScrollbar<VirtualListScrollHandle>,
    entity: Entity<T>,
    dark: bool,
) -> impl IntoElement + use<T> {
    let layout = shown.layout.clone();
    let pages = shown.pages.clone();
    let scales = shown.scales.clone();
    let count = layout.page_count();
    let width = |page: &usize| layout.page_size(*page).0 * scales[*page].screen;
    let widest = (0..count).max_by(|a, b| width(a).total_cmp(&width(b)));
    let rows = shown.starts.windows(2).enumerate().map(|(page, row)| {
        let below = if page + 1 == count {
            PAGE_GAP
        } else {
            Pixels::ZERO
        };
        size(Pixels::ZERO, row[1] - row[0] + below)
    });
    let rows = Rc::new(rows.collect());
    let view = entity.downgrade();
    let list = v_virtual_list(entity, "print-pages", rows, move |_, range, _, _| {
        range
            .map(|index| {
                let entity = view.clone();
                let Scale {
                    screen: scale,
                    raster,
                } = scales[index];
                let (width, height) = layout.page_size(index);
                let page_size = size(px(width * scale), px(height * scale));
                let bounds = Rc::new(Cell::new(Bounds::default()));
                let origin = bounds.clone();
                let view = entity.clone();
                let access_view = entity.clone();
                let click_layout = layout.clone();
                let page_layout = layout.clone();
                let pages = pages.clone();
                let error = match pages.borrow().entries.get(&index).map(|page| &page.image) {
                    Some(PageImage::Failed(error)) => Some(error.clone()),
                    _ => None,
                };
                let mut args = FluentArgs::new();
                args.set("page", index + 1);

                div()
                    .w_full()
                    .min_w(page_size.width + PAGE_INSET * 2.)
                    .h(page_size.height + PAGE_GAP)
                    .px(PAGE_INSET)
                    .pt(PAGE_GAP)
                    .child(
                        div()
                            .id(("print-page", index))
                            .test_support()
                            .role(Role::Button)
                            .aria_label(tr_args("print-page-number", &args))
                            .aria_position_in_set(index + 1)
                            .aria_size_of_set(layout.page_count())
                            .when(T::JUMPS, |page| {
                                page.aria_description(tr("output-jump-to-source"))
                                    .on_a11y_action(Action::Click, move |_, _, cx| {
                                        let _ = access_view.update(cx, |view, cx| {
                                            jump_from_page(view, index, cx);
                                        });
                                    })
                            })
                            .relative()
                            // Beside the text, next to it.
                            .when(place == Place::Window, |page| page.mx_auto())
                            .w(page_size.width)
                            .h(page_size.height)
                            .child(
                                canvas(
                                    move |bounds, _, _| origin.set(bounds),
                                    move |bounds, _, window, cx| {
                                        let sheet = Sheet::new(bounds, metrics::RADIUS_CARD);
                                        sheet.paint_paper(white(), window);
                                        paint_page(
                                            &pages,
                                            page_layout,
                                            index,
                                            raster,
                                            &sheet,
                                            window,
                                            cx,
                                        );
                                        sheet.paint_edge(dark, window);
                                    },
                                )
                                .absolute()
                                .inset(Pixels::ZERO),
                            )
                            .children(formula_tooltips(&layout, index, scale))
                            .when_some(error, |page, error| {
                                page.child(output_message(error).text_color(black()))
                            })
                            // A click only focuses the output, so reading never
                            // leaves it. A double click edits the text there.
                            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                                if !T::JUMPS || event.click_count != 2 {
                                    return;
                                }
                                let local = event.position - bounds.get().origin;
                                let Some(line) = hit_line(
                                    click_layout.lines(index),
                                    f32::from(local.x) / scale,
                                    f32::from(local.y) / scale,
                                ) else {
                                    return;
                                };
                                let jump = OutputJump {
                                    page: index,
                                    offset: click_offset(line, f32::from(local.x) / scale),
                                    file: line.source.part.as_deref().map(str::to_owned),
                                };
                                let _ = view.update(cx, |_, cx| cx.emit(jump));
                            })
                            .children(page_links(layout.page_links(index), scale, {
                                let view = entity.clone();
                                move |target, cx| {
                                    let _ = view.update(cx, |view, cx| {
                                        view.output().select_page(target);
                                        cx.notify();
                                    });
                                }
                            })),
                    )
            })
            .collect()
    })
    .with_item_to_measure_index(widest.unwrap_or_default())
    .track_scroll(scroll.handle());
    div()
        .size_full()
        .relative()
        .child(ScrollBounce::new("print-scroll", scroll.handle(), list).enabled(true))
        .child(scroll.overlay())
}

fn page_picker<T: Paged>(current: usize, count: usize, view: WeakEntity<T>) -> impl IntoElement {
    let pick = move |action, data: Option<&ActionData>, _: &mut Window, cx: &mut App| {
        let _ = view.update(cx, |view, cx| {
            let Some((current, count)) = view.output().ready_page() else {
                return;
            };
            let index = match (action, data) {
                (Action::Increment, _) => current + 1,
                (Action::Decrement, _) => current.saturating_sub(1),
                (Action::SetValue, Some(ActionData::NumericValue(page)))
                    if *page >= 1. && *page <= count as f64 && page.fract() == 0. =>
                {
                    (*page as usize) - 1
                }
                _ => return,
            };
            if index != current && index < count {
                view.output().select_page(index);
                cx.notify();
            }
        });
    };
    div()
        .id("output-page-picker")
        .accessibility_id("output-page-picker")
        .role(Role::SpinButton)
        .aria_label(tr("output-page-picker"))
        .aria_numeric_value((current + 1) as f64)
        .aria_min_numeric_value(1.)
        .aria_max_numeric_value(count as f64)
        .aria_numeric_value_step(1.)
        .absolute()
        .size(Pixels::ZERO)
        .when(current > 0, {
            let pick = pick.clone();
            |picker| {
                picker.on_a11y_action(Action::Decrement, move |data, window, cx| {
                    pick(Action::Decrement, data, window, cx)
                })
            }
        })
        .when(current + 1 < count, {
            let pick = pick.clone();
            |picker| {
                picker.on_a11y_action(Action::Increment, move |data, window, cx| {
                    pick(Action::Increment, data, window, cx)
                })
            }
        })
        .on_a11y_action(Action::SetValue, move |data, window, cx| {
            pick(Action::SetValue, data, window, cx)
        })
}

/// Areas over a page's links to other pages, such as the table of contents.
fn page_links(
    links: Vec<(folio_print::Rect, usize)>,
    scale: f32,
    go: impl Fn(usize, &mut App) + Clone + 'static,
) -> Vec<AnyElement> {
    links
        .into_iter()
        .enumerate()
        .map(|(index, (bounds, target))| {
            let go = go.clone();
            div()
                .id(("print-link", index))
                .test_support()
                .absolute()
                .left(px(bounds.left * scale))
                .top(px(bounds.top * scale))
                .w(px(bounds.width * scale))
                .h(px(bounds.height * scale))
                .cursor_pointer()
                .block_mouse_except_scroll()
                .on_click(move |_, _, cx| go(target, cx))
                .into_any_element()
        })
        .collect()
}

fn formula_tooltips(layout: &PrintLayout, page: usize, scale: f32) -> Vec<AnyElement> {
    let mut hints = Vec::new();
    for line in layout.lines(page) {
        for clusters in line.clusters.chunk_by(|a, b| a.source == b.source) {
            let first = &clusters[0];
            let Some(hint) = layout.formula_hint(&first.source) else {
                continue;
            };
            let right = clusters.last().unwrap().right;
            let label: SharedString = match &hint.error {
                Some(error) => format!("{}\n{error}", hint.expression).into(),
                None => hint.expression.clone().into(),
            };
            hints.push(
                div()
                    .id(("print-formula", hints.len()))
                    .absolute()
                    .left(px(first.left * scale))
                    .top(px(line.bounds.top * scale))
                    .w(px((right - first.left) * scale))
                    .h(px(line.bounds.height * scale))
                    .tooltip(move |window, cx| {
                        crate::chrome::tooltip(label.clone(), cx).build(window, cx)
                    })
                    .into_any_element(),
            );
        }
    }
    hints
}

fn paint_page(
    pages: &Pages,
    layout: Arc<PrintLayout>,
    index: usize,
    scale: f32,
    sheet: &Sheet,
    window: &mut Window,
    cx: &mut App,
) {
    let bounds = sheet.bounds;
    if !window.content_mask().bounds.intersects(&bounds) {
        return;
    }
    let mut cache = pages.borrow_mut();
    if cache.retired {
        return;
    }
    cache.clock += 1;
    let used = cache.clock;
    if let Some(page) = cache.entries.get_mut(&index) {
        page.used = used;
        if let PageImage::Ready(image) = &page.image {
            let _ = window.paint_image(bounds, bounds, sheet.corners(), image.clone(), 0, false);
        }
        return;
    }
    let handle = window.window_handle();
    let id = handle.window_id();
    if !cx.default_global::<RasterJobs>().0.insert(id) {
        return;
    }
    let raster = cx.background_spawn(async move { draw_page(&layout, index, scale) });
    let pages = Rc::downgrade(pages);
    cx.spawn(async move |cx| {
        let image = raster.await;
        cx.update(|cx| {
            cx.global_mut::<RasterJobs>().0.remove(&id);
            let _ = handle.update(cx, |_, window, _| {
                if let Some(pages) = pages.upgrade() {
                    let mut cache = pages.borrow_mut();
                    if !cache.retired {
                        cache.insert(index, image, window);
                    }
                }
                window.refresh();
            });
        });
    })
    .detach();
}

pub(crate) fn draw_page(layout: &PrintLayout, index: usize, scale: f32) -> PageRaster {
    let mut pixels = layout.rasterize(index, scale)?;
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

fn output_message(message: SharedString) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(metrics::S16)
        .child(
            div()
                .id("output-status")
                .role(Role::Status)
                .aria_label(message.clone())
                .child(message),
        )
}

fn output_error(detail: crate::diagnostics::Message<'_>) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("error", detail.render().to_string());
    tr_args("output-error", &args)
}

fn hit_line(lines: &[TextLine], x: f32, y: f32) -> Option<&TextLine> {
    lines.iter().find(|line| {
        let bounds = line.bounds;
        (bounds.top..bounds.top + bounds.height).contains(&y)
            && (bounds.left..bounds.left + bounds.width).contains(&x)
    })
}

pub(crate) fn click_offset(line: &TextLine, x: f32) -> usize {
    let distance = |left: f32, right: f32| (left - x).max(x - right).max(0.);
    line.clusters
        .iter()
        .min_by(|a, b| distance(a.left, a.right).total_cmp(&distance(b.left, b.right)))
        .map_or(line.source.bytes.start, |cluster| {
            if (x < (cluster.left + cluster.right) / 2.) != cluster.rtl {
                cluster.source.bytes.start
            } else {
                cluster.source.bytes.end
            }
        })
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use folio_print::PrintLayout;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Entity, Modifiers, MouseButton, MouseDownEvent,
        PlatformInput, TestAppContext, point, px, test::TestWindowExt as _,
    };

    use super::{CACHE_BYTES, CachedPage, PAGE_SCALE, PageImage, Pages, RasterJobs};
    use crate::{
        commands,
        document_view::DocumentView,
        documents::{DocumentResources, Mode},
        tests::{open_document, open_workspace},
    };
    use std::sync::Arc;

    fn output_fixture(root: &std::path::Path, pages: usize) -> std::path::PathBuf {
        let path = root.join("Preview.folio");
        let mut folio = folio_package::Folio::create(&path, "# Agreement\n").unwrap();
        let annex = "annex.fdoc";
        let documents = [
            folio.documents()[0].clone(),
            folio_package::FolioDocument::new(annex.into()).unwrap(),
        ];
        let source = std::iter::repeat_n("Annex text\n", pages - 1)
            .collect::<Vec<_>>()
            .join("[page break]\n");
        folio
            .write_documents(&documents, &[(annex, source.as_bytes())], None)
            .unwrap();
        path
    }

    fn ready(
        cx: &mut TestAppContext,
        window: AnyWindowHandle,
        tab: &Entity<DocumentView>,
    ) -> (Pages, Arc<PrintLayout>) {
        cx.update_window(window, |_, window, cx| {
            window.set_scale_factor(2.);
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.read(|cx| {
            let output = &tab.read(cx).output;
            let shown = output.shown.as_ref().expect("the pages");
            (shown.pages.clone(), shown.layout.clone())
        })
    }

    #[gpui_kit::test]
    fn changing_scale_and_leaving_the_output_retires_rasters(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let path = output_fixture(root.path(), 2);
        let (window, workspace) = open_workspace(cx, &root.path().join("profile"));
        open_document(cx, window, &workspace, &path);
        let tab = cx.read(|cx| workspace.read(cx).tabs.active().unwrap().clone());
        cx.dispatch_action(window, commands::ExpandOutput);
        let (_, layout) = ready(cx, window, &tab);

        let original = cx.read(|cx| tab.read(cx).output.shown.as_ref().unwrap().pages.clone());
        cx.update_window(window, |_, window, cx| {
            tab.update(cx, |view, cx| {
                view.output.zoom = Some(75);
                cx.notify();
            });
            window.render_frame(cx);
            // The pages at the old size stay until the new ones are drawn.
            assert!(!original.borrow().entries.is_empty());
        })
        .unwrap();
        let (resized, _) = ready(cx, window, &tab);
        assert!(original.borrow().retired && original.borrow().entries.is_empty());
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let cache = resized.borrow();
            let PageImage::Ready(image) = &cache.entries[&0].image else {
                panic!("expected raster");
            };
            let expected = (layout.page_size(0).0 * PAGE_SCALE * 0.75 * 2.) as i32;
            assert!((image.size(0).width.0 - expected).abs() <= 1);
        })
        .unwrap();

        cx.update(|cx| tab.update(cx, |view, _| view.output.select_page(1)));
        let line = layout
            .lines(1)
            .iter()
            .find(|line| line.text.starts_with("Annex"))
            .unwrap();
        let cluster = &line.clusters[3];
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let scale = PAGE_SCALE * 0.75;
            let position = window.find(("print-page", 1_usize)).bounds().origin
                + point(
                    px((cluster.left + (cluster.right - cluster.left) / 4.) * scale),
                    px((line.bounds.top + line.bounds.height / 2.) * scale),
                );
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position,
                    modifiers: Modifiers::default(),
                    click_count: 2,
                    first_mouse: false,
                }),
                cx,
            );
        })
        .unwrap();
        cx.read(|cx| {
            let annex = workspace.read(cx).tabs.active().unwrap().read(cx);
            assert_eq!(annex.document_file().as_deref(), Some("annex.fdoc"));
            assert_eq!(annex.mode, Mode::RichText);
            assert_eq!(
                annex.editor.read(cx).selections()[0].head,
                cluster.source.bytes.start
            );
        });
        cx.run_until_parked();
        assert!(resized.borrow().retired);
        assert_eq!(resized.borrow().bytes, 0);
    }

    #[gpui_kit::test]
    #[ignore = "300-page raster memory qualification"]
    fn traverses_and_reverses_through_300_retina_pages(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let path = output_fixture(root.path(), 300);
        let (window, workspace) = open_workspace(cx, &root.path().join("profile"));
        open_document(cx, window, &workspace, &path);
        let tab = cx.read(|cx| workspace.read(cx).tabs.active().unwrap().clone());
        cx.dispatch_action(window, commands::ExpandOutput);
        let (_, layout) = ready(cx, window, &tab);
        assert_eq!(layout.page_count(), 300);

        let mut high_water = 0;
        let mut first = None;
        for (step, index) in (0..300).chain((0..300).rev()).enumerate() {
            cx.update(|cx| tab.update(cx, |view, _| view.output.select_page(index)));
            for _ in 0..3 {
                cx.update_window(window, |_, window, cx| window.render_frame(cx))
                    .unwrap();
                cx.run_until_parked();
            }
            cx.update_window(window, |_, window, cx| {
                let shown = tab.read(cx).output.shown.as_ref().unwrap();
                let cache = shown.pages.borrow();
                let Some(CachedPage {
                    image: PageImage::Ready(image),
                    ..
                }) = cache.entries.get(&index)
                else {
                    panic!("no raster for page {index}");
                };
                assert!(cache.bytes <= CACHE_BYTES);
                high_water = high_water.max(cache.bytes);
                if step == 0 {
                    assert!(window.has_image_atlas_entry(image));
                    first = Some(image.clone());
                } else if step == 10 {
                    let first = first.take().unwrap();
                    assert!(!window.has_image_atlas_entry(&first));
                    assert_eq!(Arc::strong_count(&first), 1);
                }
                assert!(
                    !cx.global::<RasterJobs>()
                        .0
                        .contains(&window.window_handle().window_id())
                );
            })
            .unwrap();
        }
        let pages = cx.read(|cx| tab.read(cx).output.shown.as_ref().unwrap().pages.clone());
        cx.dispatch_action(window, commands::ShowRichText);
        assert!(pages.borrow().retired);
        assert_eq!(pages.borrow().bytes, 0);
        eprintln!("300-page Retina output, peak cached BGRA: {high_water} bytes");
    }

    #[test]
    fn layout_thirty_pages() {
        let page = "# Agreement\n\n".to_owned()
            + &"The buyer shall inspect the equipment within ten business days.\n\n".repeat(12);
        let source = std::iter::repeat_n(page, 30)
            .collect::<Vec<_>>()
            .join("[page break]\n\n");
        let doc = folio_format::parse(&source);
        let start = Instant::now();
        let layout = folio_print::layout(&doc, &DocumentResources::Empty).unwrap();
        let elapsed = start.elapsed();
        assert_eq!(layout.page_count(), 30);
        eprintln!("30-page print layout: {:.2?}", elapsed);
        let start = Instant::now();
        let image = layout.rasterize(0, 2. * PAGE_SCALE).unwrap();
        eprintln!(
            "Cold first-page raster including PDF generation: {:.2?}",
            start.elapsed()
        );
        assert!(image.width() > 0);
    }
}
