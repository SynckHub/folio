//! A presentation on the screen. Its text stays the document: each thing that somebody does
//! to a slide is one edit of that text, and one step to undo.
//!
//! A slide is laid out and drawn in a few milliseconds, so what is on the screen is made in
//! the frame that shows it.

mod animate;
mod cells;
mod commands;
mod crop;
mod format;
mod guides;
mod hand;
mod layouts;
mod motion;
mod notes;
mod player;
mod remarks;
mod shared;
mod show;
mod speech;
mod stage;
mod strip;
mod surface;
mod write;

pub(crate) use shared::Other;
pub(crate) use speech::spoken_slides;

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use folio_format::{Fields, Resources, commands::Change};
use folio_print::{Hidden, HiddenPart, PrintLayout, Rect, SlideLayout};
use gpui_kit::*;
use sheet_core::Book;
use sheet_links::windows::{self, Windows};
use slide_format::{Deck, Id, Kind, Slide};

use crate::{document_view::DocumentView, documents::Mode};

pub(crate) use animate::{effect_menu, transition_menu};
pub(crate) use commands::{
    Drawn, DrewShape, PastedPictures, SlidesState, ThingMenu, choices, slide_with, window_thing,
};
pub(crate) use format::{Paint, ShowFormat, color_name};
use hand::Scene;
pub(crate) use layouts::{Layout, layout_menu};
pub(crate) use remarks::ShowRemark;
pub(crate) use surface::target;
use surface::{Reveal, Surface};

/// A picture that takes longer is drawn beside the frame, so that nobody waits for it.
const LONG: Duration = Duration::from_millis(24);

pub(crate) struct Slides {
    /// What the text says.
    deck: Deck,
    /// The state of the text that it was read from.
    generation: u64,
    /// What the windows show of the sheets, once somebody looked.
    windows: Option<Arc<Windows>>,
    /// The one that somebody works on.
    slide: usize,
    chosen: Vec<Id>,
    /// The picture that the next one takes the place of.
    replaced: Option<Id>,
    /// The cells of the chosen table that somebody chose.
    cells: Option<cells::Cells>,
    /// The cell of a part of a sheet that somebody pointed at, for a mark.
    pointed: Option<(Id, (usize, usize))>,
    /// What the mouse is on, and on which slide.
    hover: Option<(usize, Id)>,
    /// Where all slides are, and what was made of each.
    surface: Surface,
    strip: strip::Strip,
    drawing: Option<Task<()>>,
    hold: Option<stage::Hold>,
    cropping: Option<crop::Cropping>,
    /// A line over the slides that the mouse has, the one that it is on, and the one that the
    /// menu is about.
    guide: Option<guides::Held>,
    over_guide: Option<guides::GuideAt>,
    pointed_guide: Option<guides::GuideAt>,
    /// Several slides that are chosen, in order, or none. The one on the screen is one of them.
    picked: Vec<usize>,
    /// Things line up with the slide, and not with one another.
    to_slide: bool,
    /// What was copied last, and where the one was that it is a copy of.
    copied: Option<(Id, hand::Point)>,
    writing: Option<write::Writing>,
    /// The box with what to say to the slide, and how high somebody made it.
    notes: Option<notes::Notes>,
    remarks: remarks::Remarks,
    notes_height: Option<f32>,
    show: Option<WeakEntity<show::Show>>,
    /// What the Format panel has in it, once it was open.
    format: Option<format::FormatPane>,
    animate: Option<animate::AnimatePane>,
    /// What is tried of the animations on the slide, and what draws and ends it.
    playing: Option<animate::Playing>,
    play: Option<Task<()>>,
    /// The slide says when each thing moves.
    shows_turns: bool,
    /// What the next drag over the slide draws.
    pen: Option<Drawn>,
    /// How something looks that was copied, to give that to others.
    look: Vec<(&'static str, Option<String>)>,
    /// The same of a cell, to give that to other cells.
    cell_look: Option<folio_format::CellLook>,
    /// The colour around a slide, where what lies beside it is shown.
    around: Option<[u8; 3]>,
    room: Rc<std::cell::Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    /// What was done here, while others change the slides too.
    steps: shared::Steps,
    others: Vec<Other>,
}

/// A slide in the outline.
pub(crate) struct SlideTitle {
    pub label: SharedString,
    /// It has no title, and this is what it says first.
    pub is_untitled: bool,
    /// Below the slide that starts a section.
    pub is_inside: bool,
}

/// What a picture is of.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    /// Its text and its number, and how the presentation looks.
    mark: u64,
    hidden: Vec<Hidden>,
    /// The pictures, the fields and what the windows show.
    with: [*const (); 3],
    around: Option<[u8; 3]>,
}

struct Shown {
    key: Key,
    print: Arc<PrintLayout>,
    layout: Rc<SlideLayout>,
}

struct Picture {
    key: Key,
    scale: f32,
    image: Arc<RenderImage>,
    /// What it shows: the slide, and what lies beside it.
    bounds: Rect,
}

/// The pictures of the document, with the fields as they are now.
struct Assets {
    from: Option<Rc<dyn Resources>>,
    fields: Option<Arc<Fields>>,
    windows: Option<Arc<Windows>>,
}

impl Resources for Assets {
    fn fields(&self) -> Option<&Fields> {
        self.fields.as_deref()
    }

    fn asset(&self, path: &str) -> std::io::Result<Vec<u8>> {
        match &self.from {
            Some(from) => from.asset(path),
            None => Err(std::io::ErrorKind::NotFound.into()),
        }
    }

    fn window(&self, window: &folio_format::Window) -> Option<folio_format::Seen> {
        self.windows.as_ref()?.get(window).cloned()
    }
}

/// The slides show a part of the sheets that nobody looked up yet.
pub(crate) struct SeeSheets;

impl EventEmitter<SeeSheets> for DocumentView {}

/// Somebody changed the slides, and others see it.
pub(crate) struct ChangedSlides;

impl EventEmitter<ChangedSlides> for DocumentView {}

/// Somebody wants to see the part of a sheet that a slide shows.
pub(crate) struct GoToNumbers {
    pub from: String,
    /// A row and a column of its section.
    pub cell: Option<(u32, u32)>,
}

impl EventEmitter<GoToNumbers> for DocumentView {}

/// The keys that a slide has as a text has them.
pub(crate) fn bindings() -> [KeyBinding; 4] {
    use folio_editor::command::{Copy, Cut, Paste, SelectAll};
    let [all, copy, cut, paste] = if cfg!(target_os = "macos") {
        ["cmd-a", "cmd-c", "cmd-x", "cmd-v"]
    } else {
        ["ctrl-a", "ctrl-c", "ctrl-x", "ctrl-v"]
    };
    let context = Some("Slides");
    [
        KeyBinding::new(all, SelectAll, context),
        KeyBinding::new(copy, Copy, context),
        KeyBinding::new(cut, Cut, context),
        KeyBinding::new(paste, Paste, context),
    ]
}

impl Slides {
    pub fn new(text: &str, generation: u64, cx: &mut App) -> Self {
        Self {
            deck: Deck::parse(text),
            generation,
            windows: None,
            slide: 0,
            chosen: Vec::new(),
            replaced: None,
            cells: None,
            pointed: None,
            hover: None,
            guide: None,
            over_guide: None,
            pointed_guide: None,
            picked: Vec::new(),
            to_slide: false,
            copied: None,
            surface: Surface::default(),
            strip: strip::Strip::new(cx),
            drawing: None,
            hold: None,
            cropping: None,
            writing: None,
            notes: None,
            remarks: remarks::Remarks::default(),
            notes_height: None,
            show: None,
            format: None,
            animate: None,
            play: None,
            playing: None,
            shows_turns: false,
            pen: None,
            look: Vec::new(),
            cell_look: None,
            around: Some([0xeb; 3]),
            room: Rc::default(),
            focus: cx.focus_handle().tab_stop(true),
            steps: shared::Steps::default(),
            others: Vec::new(),
        }
    }

    pub fn count(&self) -> usize {
        self.deck.slides().count()
    }

    fn current(&self) -> Option<&Slide> {
        self.deck.slide(self.slide)
    }

    /// The slide that somebody works on, as it was laid out.
    fn shown(&self) -> Option<&Shown> {
        self.surface.seen.get(self.slide)?.shown.as_ref()
    }

    /// All slides have the same size.
    fn size(&self) -> (f32, f32) {
        let mut seen = self.surface.seen.iter();
        let shown = self
            .shown()
            .or_else(|| seen.find_map(|seen| seen.shown.as_ref()));
        shown.map_or((960., 540.), |shown| shown.layout.size)
    }

    fn scene(&self) -> Option<Scene<'_>> {
        self.scene_of(self.slide)
    }

    fn scene_of(&self, slide: usize) -> Option<Scene<'_>> {
        Some(Scene {
            slide: self.deck.slide(slide)?,
            layout: &self.surface.seen.get(slide)?.shown.as_ref()?.layout,
            size: self.size(),
            guides: &hand::NO_GUIDES,
        })
    }

    /// The mouse has something and moves it.
    fn is_held(&self) -> bool {
        self.hold.as_ref().is_some_and(stage::Hold::is_moved)
    }

    /// What is chosen, if it is one thing.
    fn one(&self) -> Option<Id> {
        match self.chosen[..] {
            [id] => Some(id),
            _ => None,
        }
    }

    /// How a mark names a place in a part of a sheet: the cell that somebody pointed at, or the
    /// first number. Nothing if several have that name.
    fn place_in(&self, part: &slide_format::Thing) -> Option<String> {
        let windows = self.windows.as_deref()?;
        let shown = windows.get(&part.window()?)?.as_ref().ok()?;
        let pointed = self.pointed.filter(|(id, _)| *id == part.id);
        let is_chart = matches!(shown.body, folio_format::ShownBody::Chart(_));
        let first = if is_chart { (0, 0) } else { (1, 1) };
        let (row, column) = pointed.map_or(first, |(_, at)| at);
        let at =
            |lines: &[folio_format::ShownLine], at: usize| lines.get(at).or(lines.last()).cloned();
        let (row, column) = (at(&shown.rows, row)?, at(&shown.columns, column)?);
        if shown.is_grid {
            return Some(hand::address((
                row.number as usize - 1,
                column.number as usize - 1,
            )));
        }
        let is_one = |lines: &[folio_format::ShownLine], name: &str| {
            let alike = lines.iter().filter(|line| line.name == name);
            !name.is_empty() && alike.count() == 1
        };
        let column = Some(column.name).filter(|name| is_one(&shown.columns, name))?;
        // The line with the names has none.
        let record = Some(row.name).filter(|name| is_one(&shown.rows, name));
        let spot = slide_format::Spot {
            record,
            column: Some(column),
        };
        Some(spot.to_string())
    }

    pub(crate) fn chosen_thing(&self) -> Option<&slide_format::Thing> {
        self.current()?.thing(self.one()?)
    }

    fn chosen_things(&self) -> impl Iterator<Item = &slide_format::Thing> {
        let slide = self.current();
        let chosen = self.chosen.iter();
        chosen.filter_map(move |id| slide?.thing(*id))
    }

    /// What is chosen, as it is moved.
    fn units(&self) -> Vec<Id> {
        let slide = self.current();
        slide.map_or(Vec::new(), |slide| hand::units(slide, &self.chosen))
    }

    fn choose(&mut self, chosen: impl IntoIterator<Item = Id>) {
        let chosen: Vec<_> = chosen.into_iter().collect();
        if self.chosen != chosen {
            self.chosen = chosen;
            self.cells = None;
        }
    }

    /// The slides that a command for slides is about.
    fn picked(&self) -> Vec<usize> {
        let count = self.count();
        match self.picked.contains(&self.slide) && self.picked.iter().all(|at| *at < count) {
            true => self.picked.clone(),
            false => vec![self.slide],
        }
    }

    /// Takes a slide with a click: with others, or up to it, or alone.
    fn pick(&mut self, slide: usize, up_to: bool, with_others: bool) {
        let mut picked = self.picked();
        if up_to {
            picked = (self.slide.min(slide)..=self.slide.max(slide)).collect();
        } else if with_others {
            match picked.iter().position(|at| *at == slide) {
                Some(at) if picked.len() > 1 => {
                    picked.remove(at);
                }
                Some(_) => {}
                None => picked.push(slide),
            }
            picked.sort_unstable();
        } else {
            picked = Vec::new();
        }
        self.picked = picked;
    }

    /// What is not there any more is not chosen.
    fn forget(&mut self) {
        let chosen = self
            .chosen_things()
            .map(|thing| thing.id)
            .collect::<Vec<_>>();
        self.choose(chosen);
    }

    /// What is not on the picture, because it is in the hand, being cropped or written.
    fn hidden(&self) -> Vec<Hidden> {
        let lifted = self.hold.as_ref().filter(|hold| !hold.copies());
        let lifted = lifted.map_or(Vec::new(), stage::Hold::lifted);
        if !lifted.is_empty() {
            let part = HiddenPart::All;
            return lifted.into_iter().map(|id| Hidden { id, part }).collect();
        }
        if let Some(cropping) = &self.cropping {
            let (id, part) = (cropping.id, HiddenPart::All);
            return vec![Hidden { id, part }];
        }
        let Some(writing) = &self.writing else {
            return Vec::new();
        };
        let part = match &writing.cell {
            Some(cell) => HiddenPart::Cell {
                row: cell.row,
                column: cell.column,
            },
            None => HiddenPart::Words,
        };
        vec![Hidden {
            id: writing.id,
            part,
        }]
    }
}

impl DocumentView {
    pub(crate) fn is_slides(&self) -> bool {
        self.slides.is_some()
    }

    /// The slides are on the screen, and not their text.
    pub(crate) fn shows_slides(&self) -> bool {
        self.is_slides() && self.mode == Mode::RichText
    }

    /// Where the keys go while the slides are on the screen.
    pub(crate) fn slides_focus(&self, cx: &App) -> Option<FocusHandle> {
        let slides = self.slides.as_ref().filter(|_| self.shows_slides())?;
        Some(match self.slides_writing() {
            Some((_, editor)) => editor.focus_handle(cx),
            None => slides.focus.clone(),
        })
    }

    /// Where a point of one of the slides is in the window.
    #[cfg(test)]
    pub(crate) fn on_window(&self, slide: usize, x: f32, y: f32) -> Point<Pixels> {
        let slides = self.slides.as_ref().unwrap();
        slides.page_of(slide).origin + point(px(x * slides.zoom()), px(y * slides.zoom()))
    }

    /// The number of the slide on the screen, which a hidden one has not, and how many there are.
    pub(crate) fn slide_in_view(&self) -> Option<(Option<usize>, usize)> {
        let slides = self.slides.as_ref().filter(|_| self.shows_slides())?;
        let shown = slides.deck.slides().filter(|slide| !slide.is_hidden());
        Some((slides.deck.number(slides.slide), shown.count()))
    }

    /// What the slides say, one title after another.
    pub(crate) fn slide_titles(&self, cx: &App) -> Vec<SlideTitle> {
        let Some(slides) = &self.slides else {
            return Vec::new();
        };
        let fields = self.field_values(cx);
        let mut is_inside = false;
        let titles = slides.deck.slides().map(|slide| {
            let texts = slide.root.all().into_iter();
            let mut texts = texts.filter(|thing| {
                thing.kind.is_text() && thing.kind != Kind::Speaker && !thing.is_empty_text()
            });
            let title = texts.clone().find(|thing| thing.kind == Kind::Title);
            let is_section = slide.root.attributes.has("section");
            let is_first = slide.root.attributes.has("cover") || is_section;
            let label = title.or_else(|| texts.next());
            let label = label.map(|thing| words(thing, &fields));
            let label = label.filter(|label| !label.trim().is_empty());
            let row = SlideTitle {
                is_untitled: title.is_none(),
                label: label.map_or_else(|| crate::l10n::tr("slides-no-title"), Into::into),
                is_inside: is_inside && !is_first,
            };
            is_inside |= is_section;
            row
        });
        titles.collect()
    }

    pub(crate) fn deck(&self) -> Option<&Deck> {
        Some(&self.slides.as_ref()?.deck)
    }

    /// The slide after so many that are shown.
    pub(crate) fn printed_slide(&self, before: usize) -> Option<usize> {
        let slides = self.slides.as_ref()?.deck.slides().enumerate();
        let mut shown = slides.filter(|(_, slide)| !slide.is_hidden());
        Some(shown.nth(before)?.0)
    }

    /// The page that a slide has, counted from zero, unless it is hidden.
    pub(crate) fn printed_page(&self, slide: usize) -> Option<usize> {
        let slides = self.slides.as_ref()?.deck.slides().enumerate();
        let mut shown = slides.filter(|(_, slide)| !slide.is_hidden());
        shown.position(|(index, _)| index == slide)
    }

    /// The slide that is on the screen, or in whose text the caret is, and where its text starts.
    pub(crate) fn slide_at_caret(&self, cx: &App) -> usize {
        let Some(slides) = &self.slides else {
            return 0;
        };
        if self.shows_slides() {
            return slides.slide;
        }
        let caret = self.editor.read(cx).selections()[0].head;
        let spans = slides.deck.slide_spans();
        spans
            .iter()
            .rposition(|span| span.start <= caret)
            .unwrap_or(0)
    }

    pub(crate) fn slide_start(&self, slide: usize) -> usize {
        let spans = self.slides.as_ref().map(|slides| slides.deck.slide_spans());
        let span = spans.and_then(|spans| spans.get(slide).cloned());
        span.map_or(0, |span| span.start)
    }

    /// The slides show parts of the sheets.
    pub(crate) fn has_windows(&self) -> bool {
        let slides = self.slides.as_ref();
        slides.is_some_and(|slides| !slides.deck.windows().is_empty())
    }

    /// Text of the document repeats for the rows of a table.
    pub(crate) fn has_repeats(&self) -> bool {
        self.is_document() && !self.syntax.document.record_sources().is_empty()
    }

    /// Has the rows of a table looked up that text repeats for since the last edit.
    pub(crate) fn see_records(&mut self, cx: &mut Context<Self>) {
        let sources = self.syntax.document.record_sources().into_iter();
        let sources: BTreeSet<String> = sources.map(str::to_owned).collect();
        let is_new = !sources.is_subset(&self.record_sources);
        self.record_sources = sources;
        if is_new {
            cx.emit(SeeSheets);
        }
    }

    pub(crate) fn windows(&self) -> Option<Arc<Windows>> {
        self.slides.as_ref()?.windows.clone()
    }

    /// Has what slides ask of the sheets looked up, if that is new.
    fn see_sheets(&self, cx: &mut Context<Self>) {
        let Some(slides) = &self.slides else {
            return;
        };
        let known = slides.windows.as_deref();
        let is_known = |window| known.is_some_and(|known| known.contains_key(window));
        if !slides.deck.windows().iter().all(is_known) {
            cx.emit(SeeSheets);
        }
    }

    /// The slides follow the sheets: the new names of what they show, and what it is now. Gives
    /// the places that they name.
    pub(crate) fn follow_sheets(
        &mut self,
        book: &Book,
        renames: &BTreeMap<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> BTreeSet<String> {
        let Some(slides) = &self.slides else {
            return BTreeSet::new();
        };
        let mut deck = slides.deck.clone();
        // In a room the server writes them.
        if !self.is_shared() && deck.rename_sources(renames) {
            let (was, text) = (slides.deck.text(), deck.text());
            let edit = difference(&was, &text);
            let generation = self.editor.update(cx, |editor, cx| {
                editor.follow_edits(&[edit], window, cx);
                editor.snapshot().generation()
            });
            let mut read = Deck::parse(&text);
            read.keep_ids(&deck);
            self.have_deck(read, generation, &was, &text, cx);
        }
        let slides = self.slides.as_mut().expect("the slides are there");
        let now = windows::windows(book, &slides.deck, sheet_view::CHARTS);
        if slides.windows.as_deref() != Some(&now) {
            slides.windows = Some(Arc::new(now));
            cx.notify();
        }
        windows::sources(book, &slides.deck)
    }

    fn assets(&self, cx: &App) -> (Assets, [*const (); 3]) {
        let editor = self.editor.read(cx);
        let assets = Assets {
            from: editor.resources(),
            fields: editor.package_fields().cloned(),
            windows: self.windows(),
        };
        let from = assets.from.as_ref();
        let from = from.map_or(std::ptr::null(), |from| Rc::as_ptr(from).cast::<()>());
        let fields = assets.fields.as_ref();
        let fields = fields.map_or(std::ptr::null(), |fields| Arc::as_ptr(fields).cast::<()>());
        let windows = assets.windows.as_ref();
        let windows = windows.map_or(std::ptr::null(), |all| Arc::as_ptr(all).cast::<()>());
        (assets, [from, fields, windows])
    }

    /// The text changed in some other way than by [`Self::change_deck`]: it was undone, somebody
    /// wrote in it, or it was read from the disk.
    pub(crate) fn slides_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snapshot = self.editor.read(cx).snapshot();
        let generation = snapshot.generation();
        let Some(slides) = &mut self.slides else {
            return;
        };
        if slides.generation == generation {
            return;
        }
        let text = snapshot.text();
        let was = slides.deck.text();
        slides.generation = generation;
        if was == text {
            return;
        }
        let at = difference(&was, &text).0.start;
        let mut deck = Deck::parse(&text);
        deck.keep_ids(&slides.deck);
        // It shows where something changed.
        let spans = deck.slide_spans();
        let slide = spans.iter().rposition(|span| span.start <= at);
        let before = std::mem::replace(&mut slides.deck, deck);
        slides.hold = None;
        let is_writing = slides.writing.take().is_some();
        if let Some(slide) = slide.or(Some(slides.slide)) {
            let slide = slide.min(spans.len().saturating_sub(1));
            if slide != slides.slide {
                slides.slide = slide;
                slides.choose(None);
                slides.surface.reveal = Some(Reveal::Middle);
            }
        }
        slides.forget();
        slides.follow(cx);
        if is_writing {
            slides.focus.clone().focus(window, cx);
        }
        self.note_typed(before);
        self.move_remarks(&was, &text, cx);
        self.see_sheets(cx);
        cx.notify();
    }

    /// Changes the presentation with one edit of its text, which is one step to undo, or a part
    /// of the one before.
    fn change_deck(
        &mut self,
        continues: bool,
        change: impl FnOnce(&mut Deck) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let may_write = self.may_write();
        let Some(slides) = &mut self.slides else {
            return false;
        };
        let mut deck = slides.deck.clone();
        if !may_write || !change(&mut deck) {
            return false;
        }
        let was = slides.deck.text();
        let text = deck.text();
        if was == text {
            return false;
        }
        self.stop_playing(cx);
        let edit = difference(&was, &text);
        let caret = edit.0.start + edit.1.len();
        let is_shared = self.is_shared();
        let generation = self.editor.update(cx, |editor, cx| {
            if is_shared {
                editor.receive(vec![edit], window, cx);
            } else if continues {
                editor.continue_source_edit(edit.0, &edit.1, window, cx);
            } else {
                let change = Change {
                    edits: vec![edit],
                    selections: vec![folio_format::commands::Selection {
                        anchor: caret,
                        head: caret,
                    }],
                };
                editor.apply_format_change(change, window, cx);
            }
            editor.snapshot().generation()
        });
        let mut read = Deck::parse(&text);
        read.keep_ids(&deck);
        if is_shared && let Some(slides) = &mut self.slides {
            let before = slides.deck.clone();
            slides.steps.add(before, read.clone(), continues);
        }
        self.have_deck(read, generation, &was, &text, cx);
        if is_shared {
            cx.emit(ChangedSlides);
        }
        true
    }

    /// The editor has the text of this presentation now.
    fn have_deck(
        &mut self,
        deck: Deck,
        generation: u64,
        was: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        slides.deck = deck;
        slides.generation = generation;
        slides.forget();
        slides.follow(cx);
        self.move_remarks(was, text, cx);
        self.see_sheets(cx);
        cx.notify();
    }

    /// Where the slide on the screen is in another text of the presentation.
    fn slide_in(&self, deck: &Deck) -> usize {
        let Some(slides) = &self.slides else {
            return 0;
        };
        let here = slides.current().map(Slide::text);
        let all = deck.slides().map(Slide::text).enumerate();
        let same = all.filter(|(_, text)| Some(text) == here.as_ref());
        let nearest = same.min_by_key(|(index, _)| index.abs_diff(slides.slide));
        let last = deck.slides().count().saturating_sub(1);
        nearest.map_or(slides.slide.min(last), |(index, _)| index)
    }

    /// The text that somebody writes in is another one in this text of the presentation.
    pub(crate) fn is_writing_in_change(&self, text: &str) -> bool {
        let Some(slides) = &self.slides else {
            return false;
        };
        let Some(writing) = &slides.writing else {
            return false;
        };
        let mut deck = Deck::parse(text);
        deck.keep_ids(&slides.deck);
        let words = |slide: Option<&Slide>| {
            let thing = slide?.thing(writing.id)?;
            Some((thing.kind.clone(), thing.lines.clone()))
        };
        words(slides.current()) != words(deck.slide(self.slide_in(&deck)))
    }

    /// Gives the presentation a text that somebody else wrote. The one who works on it stays
    /// where they are.
    pub(crate) fn take_slides(
        &mut self,
        text: &str,
        continues: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was = self.editor.read(cx).snapshot().text();
        if was == text || !self.may_write() {
            return;
        }
        let mut deck = Deck::parse(text);
        let place = self.slide_in(&deck);
        let Some(slides) = &mut self.slides else {
            return;
        };
        deck.keep_ids(&slides.deck);
        slides.hold = None;
        // What is written next is another step to undo.
        if let Some(writing) = &mut slides.writing {
            writing.is_written = false;
        }
        if let Some(notes) = &mut slides.notes {
            notes.follow(slides.slide, place);
        }
        if slides.slide != place {
            slides.slide = place;
            slides.surface.reveal = Some(Reveal::Middle);
        }
        let is_shared = self.role.is_some();
        if is_shared {
            slides
                .steps
                .add(slides.deck.clone(), deck.clone(), continues);
            cx.emit(ChangedSlides);
        }
        let (range, new) = difference(&was, text);
        let generation = self.editor.update(cx, |editor, cx| {
            if is_shared {
                editor.receive(vec![(range, new)], window, cx);
            } else if continues {
                editor.continue_source_edit(range, &new, window, cx);
            } else {
                editor.replace_source_range(range, &new, window, cx);
            }
            editor.snapshot().generation()
        });
        self.have_deck(deck, generation, &was, text, cx);
    }

    /// What an assistant is told that the person has before them: what is chosen, or the slide.
    pub(crate) fn slide_context(&self) -> Option<shell::agent::Attachment> {
        use crate::l10n::{tr, tr_args};
        let slides = self.slides.as_ref()?;
        let text = slides.deck.text();
        let chosen = slides.chosen_things().filter_map(|thing| {
            let span = thing.span()?;
            let lines = text.split_inclusive('\n').skip(span.start - 1);
            Some(lines.take(span.len()).collect::<String>())
        });
        let chosen: String = chosen.collect();
        if !chosen.is_empty() {
            return Some(shell::agent::Attachment {
                label: tr("agent-selection"),
                text: chosen.into(),
            });
        }
        let label = match slides.deck.number(slides.slide) {
            Some(number) => {
                let mut args = fluent_bundle::FluentArgs::new();
                args.set("number", number.to_string());
                tr_args("agent-slide", &args)
            }
            None => tr("slides-slide"),
        };
        let text = slides.current()?.text().into();
        Some(shell::agent::Attachment { label, text })
    }

    fn change_slide(
        &mut self,
        change: impl FnOnce(&mut Slide) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self.slides.as_ref().map(|slides| slides.slide) else {
            return false;
        };
        let old = self.slides.as_ref().and_then(|slides| {
            let layout = slides.shown()?.layout.clone();
            Some((slides.current()?.clone(), layout, slides.size()))
        });
        let change = |deck: &mut Deck| {
            let Some(slide) = deck.slide_mut(index) else {
                return false;
            };
            let is_done = change(slide);
            if let Some((slide_was, layout, size)) = &old {
                let scene = hand::Scene {
                    slide: slide_was,
                    layout,
                    size: *size,
                    guides: &hand::NO_GUIDES,
                };
                hand::let_go(scene, slide);
            }
            is_done
        };
        self.change_deck(false, change, window, cx)
    }

    /// Changes the slide, and all in its layout stays where it is.
    fn change_slide_still(
        &mut self,
        change: impl FnOnce(&mut Slide) -> bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.lay_out(cx);
        let (assets, _) = self.assets(cx);
        let Some(slides) = &self.slides else {
            return false;
        };
        let index = slides.slide;
        let Some((old, shown)) = slides.current().cloned().zip(slides.shown()) else {
            return false;
        };
        let (layout, size) = (shown.layout.clone(), slides.size());
        let change = |deck: &mut Deck| {
            let scene = hand::Scene {
                slide: &old,
                layout: &layout,
                size,
                guides: &hand::NO_GUIDES,
            };
            let Some(slide) = deck.slide_mut(index) else {
                return false;
            };
            let is_done = change(slide);
            hand::let_go(scene, slide);
            if is_done {
                hand::keep_still(deck, index, &hand::laid(scene), &assets);
            }
            is_done
        };
        self.change_deck(false, change, window, cx)
    }

    /// Lays out the slide that somebody works on, as it is now.
    fn lay_out(&mut self, cx: &mut App) {
        if let Some(index) = self.slides.as_ref().map(|slides| slides.slide) {
            self.lay_out_slide(index, cx);
        }
    }

    fn lay_out_slide(&mut self, index: usize, cx: &mut App) {
        let (assets, with) = self.assets(cx);
        let Some(slides) = &mut self.slides else {
            return;
        };
        slides.follow(cx);
        let is_current = index == slides.slide;
        let preview = slides.hold.as_ref().and_then(stage::Hold::preview);
        let preview = preview.filter(|_| is_current);
        let Some(seen) = slides.surface.seen.get(index) else {
            return;
        };
        let key = Key {
            mark: preview.map_or(seen.mark, |deck| surface::mark(deck, index)),
            hidden: if is_current {
                slides.hidden()
            } else {
                Vec::new()
            },
            with,
            around: slides.around(index),
        };
        if seen.shown.as_ref().is_some_and(|shown| shown.key == key) {
            return;
        }
        let deck = preview.unwrap_or(&slides.deck);
        let out = folio_print::layout_slide(deck, index, &assets, &key.hidden, key.around);
        let shown = out.ok().and_then(|mut out| {
            Some(Shown {
                key,
                layout: Rc::new(out.slides.pop()?),
                print: Arc::new(out.print),
            })
        });
        slides.surface.seen[index].shown = shown;
    }

    /// Draws the slide that somebody works on in this frame, unless that takes long.
    fn draw_slide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let index = slides.slide;
        let scale = slides.zoom() * window.scale_factor();
        let Some(seen) = slides.surface.seen.get(index) else {
            return;
        };
        let Some(shown) = &seen.shown else {
            return;
        };
        let key = shown.key.clone();
        let is_there = |picture: &Picture| picture.key == key && picture.scale == scale;
        if seen.large.as_ref().is_some_and(is_there) || slides.drawing.is_some() {
            return;
        }
        // Nobody waits for the first picture of a slide, for example on the way through them.
        let is_slow = seen.is_slow || seen.large.is_none();
        let (print, bounds) = (shown.print.clone(), shown.layout.bounds);
        let draw = move || {
            let start = Instant::now();
            let image = crate::output::draw_page(&print, 0, scale);
            (image, start.elapsed() > LONG)
        };
        let take = move |slides: &mut Slides, (image, is_slow): (_, bool), window: &mut Window| {
            let image: Result<Arc<RenderImage>, _> = image;
            let slot = slides.surface.seen.get_mut(index);
            if let (Ok(image), Some(slot)) = (image, slot) {
                slot.is_slow = is_slow;
                let old = slot.large.replace(Picture {
                    key,
                    scale,
                    image,
                    bounds,
                });
                if let Some(old) = old {
                    let _ = window.drop_image(old.image);
                }
            }
        };
        if !is_slow {
            take(slides, draw(), window);
            return;
        }
        let count = slides.count();
        let drawn = cx.background_spawn(async move { draw() });
        slides.drawing = Some(cx.spawn_in(window, async move |view, cx| {
            let drawn = drawn.await;
            let _ = view.update_in(cx, |view, window, cx| {
                if let Some(slides) = &mut view.slides {
                    slides.drawing = None;
                    // What is a little older is better than what is there.
                    if slides.slide == index && slides.count() == count {
                        take(slides, drawn, window);
                    }
                    cx.notify();
                }
            });
        }));
    }

    /// Shows the slide of something that was found in the text, and what it is in.
    pub(crate) fn show_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shows_slides() {
            return;
        }
        let selection = self.editor.read(cx).selections()[0];
        if selection.anchor == selection.head {
            return;
        }
        let at = selection.anchor.min(selection.head);
        let snapshot = self.editor.read(cx).snapshot().clone();
        let Some(slides) = &self.slides else {
            return;
        };
        if slides.generation != snapshot.generation() {
            return;
        }
        let Some((slide, found)) = slides.thing_at(&snapshot.text(), at) else {
            return;
        };
        if slides.is_all() {
            self.go_into_slide(slide, window, cx);
        }
        self.go_to_slide(slide, window, cx);
        if let Some(slides) = &mut self.slides {
            slides.choose(found);
        }
    }

    pub(crate) fn go_to_slide(
        &mut self,
        slide: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        self.turn_to(slide, window, cx);
        if let Some(slides) = &mut self.slides {
            slides.surface.reveal = Some(Reveal::Middle);
        }
        cx.notify();
    }

    /// What a thing is called to a person: what it says first, and how many there are with it.
    fn name_of(&self, index: usize, id: Id) -> SharedString {
        use crate::l10n::{tr, tr_args};
        let Some((slides, slide)) = self
            .slides
            .as_deref()
            .and_then(|slides| Some((slides, slides.deck.slide(index)?)))
        else {
            return SharedString::default();
        };
        let Some(thing) = slide.thing(id) else {
            return SharedString::default();
        };
        let leaves = thing.all().into_iter().filter(|leaf| !leaf.kind.is_group());
        // What is in the hand is not a part of what it is held over.
        let held = slides.hold.as_ref().filter(|_| index == slides.slide);
        let held = held.map_or(Vec::new(), stage::Hold::lifted);
        let leaves: Vec<_> = leaves
            .filter(|leaf| leaf.id == id || !held.contains(&leaf.id))
            .collect();
        let Some(first) = leaves.first() else {
            return tr("slides-group");
        };
        let shown = slides.surface.seen.get(index);
        let lines = shown
            .and_then(|seen| seen.shown.as_ref())
            .and_then(|shown| {
                let placed = shown.layout.get(first.id)?;
                shown.print.lines(0).get(placed.lines.clone())
            });
        let said = lines
            .into_iter()
            .flatten()
            .map(|line| line.text.trim_start_matches(['•', ' ', '\u{a0}']).trim())
            .find(|text| !text.is_empty());
        let said = first.attributes.get("title").or(said);
        let name = match (&first.kind, said) {
            (Kind::Window(name), _) => name.clone(),
            (Kind::Picture(_), _) => return tr("picture"),
            (Kind::Line, _) => return tr("slides-line"),
            (Kind::Circle, _) => return tr("slides-circle"),
            (Kind::Frame, _) => return tr("slides-frame"),
            (_, None) if first.shape().is_some() => return tr("slides-shape"),
            (_, Some(said)) => said.to_owned(),
            (_, None) => return tr("slides-empty-text"),
        };
        let mut name = name;
        if name.chars().count() > 30 {
            name = name
                .chars()
                .take(29)
                .collect::<String>()
                .trim_end()
                .to_owned()
                + "…";
        }
        let mut args = fluent_bundle::FluentArgs::new();
        args.set("name", name);
        args.set("more", leaves.len() as i64 - 1);
        tr_args("slides-name", &args)
    }
}

/// The place where two texts differ, and what the second one has there.
pub(crate) fn difference(old: &str, new: &str) -> (Range<usize>, String) {
    let start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b);
    let mut start = start.count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let most = old.len().min(new.len()) - start;
    let ends = old.bytes().rev().zip(new.bytes().rev());
    let mut end = ends.take(most).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
        end -= 1;
    }
    (
        start..old.len() - end,
        new[start..new.len() - end].to_owned(),
    )
}

/// The titles of the slides that are shown, each with how many of them come before it.
pub(crate) fn printed_titles(deck: &Deck, fields: &Fields) -> Vec<(usize, String)> {
    let shown = deck.slides().filter(|slide| !slide.is_hidden());
    let titles = shown.enumerate().filter_map(|(index, slide)| {
        let all = slide.root.all();
        let title = all.into_iter().find(|thing| thing.kind == Kind::Title)?;
        let title = words(title, fields);
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        (!title.is_empty()).then_some((index, title))
    });
    titles.collect()
}

/// The words of a text in one line, as they are read.
fn words(thing: &slide_format::Thing, fields: &folio_format::Fields) -> String {
    let line = thing.lines.join(" ");
    let document = folio_format::parse(&format!("# {}", line.trim()));
    let title = document.headings().next();
    title.map_or(String::new(), |title| title.node.title_text(fields, None))
}
