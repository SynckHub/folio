//! An open book: the page with its texts and sections, what is selected in it,
//! and what is being typed.
mod ask;
mod charts;
mod conditions;
mod dictation;
mod edits;
mod filling;
mod filter_buttons;
mod filters;
mod find;
mod finding;
mod fold;
mod functions;
mod input;
mod languages;
mod links;
mod names;
mod notes;
mod number_panel;
mod outline;
mod page;
mod panes;
mod papers;
pub(crate) mod paste;
mod people;
mod places;
mod plain;
mod pointer;
mod printing;
mod questions;
mod records;
mod report_panel;
mod select;
mod spelling;
mod text;
mod thing_crop;
mod thing_edits;
mod thing_lists;
mod thing_words;
mod things;
mod trace;
mod typing;

use std::{
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
};

use folio_editor::Editor;
use gpui_kit::{prelude::*, *};
use sheet_core::{Block, Book, Id};
use sheet_format::{Area, Cells, Documents};
use shell::{
    agent::Assistants, metrics, page_scrollbar::PageScrollbar, palette::Palette,
    panels::tools::TextField,
};

use crate::{
    Look,
    answers::{Answers, Sign},
    asking::Run,
    cells::Painter,
    comments::Comments,
    paint::{Outline, Overlay},
    shape::{Shape, Sort},
};
use ask::Popup;
pub(crate) use ask::Question;
pub use dictation::spoken_cells;
use edits::Kept;
pub(crate) use edits::sentence;
use find::Find;
pub(crate) use functions::function_help;
pub(crate) use input::bind_keys;
pub use input::fixed_keys;
pub use languages::LanguageOf;
pub(crate) use notes::SIGN;
pub(crate) use outline::{Entry, Part};
use panes::{Pane, Split, WasSplit};
pub use paste::ClipboardCells;
pub(crate) use people::Guest;
pub use people::{Fixed, Other};
pub use places::{Place, Places};
use plain::Plain;
use pointer::Drag;
pub(crate) use pointer::cells_label;
pub(crate) use printing::{printed, printed_words};
pub(crate) use select::Selected;
use text::TextBlock;
pub(crate) use thing_lists::{ThingList, ThingsNow, thing_items};
use typing::Typing;

pub(crate) const CONTEXT: &str = "Cells";
/// The font of the cells and of the texts between them.
pub(crate) const FAMILY: &str = "Inter";

/// What is selected next gets the looks that were copied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Brush {
    #[default]
    Down,
    /// It stays for more than one place after a double click.
    InHand { stays: bool },
    /// The pointer selects.
    Painting { stays: bool },
}

/// The line that the next borders get.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pen {
    pub style: &'static str,
    /// Black without one.
    pub color: Option<String>,
}

impl Default for Pen {
    fn default() -> Self {
        Self {
            style: "thin",
            color: None,
        }
    }
}

impl Pen {
    /// A line of it as a look says it, or of its colour in another style.
    fn line(&self, style: Option<&str>) -> String {
        let style = style.unwrap_or(self.style);
        match &self.color {
            Some(color) => format!("{style} {color}"),
            None => style.into(),
        }
    }
}

/// Where one was in a sheet.
#[derive(Default)]
struct Left {
    top: f64,
    selected: Option<Selected>,
    split: Option<WasSplit>,
}

/// Something the window has to know or do.
pub enum BookEvent {
    /// The book is not as it was, or its sheets are other ones.
    Changed,
    /// Another place or another sheet is in front, or it says something new.
    Selected,
    /// Someone wants to choose from `places_to_go`.
    GoTo,
    /// Someone wants to look for something, or to replace it.
    Find(bool),
    /// Someone writes a comment, or clicked the sign of one.
    ShowComments,
    /// Questions are being answered: how it goes is seen beside the page.
    ShowAnswers,
    /// Someone wants to see what is wrong in the book.
    ShowChecks,
    /// Someone clicked a picture twice, writes what it shows, or formats a number.
    ShowFormat,
    /// Someone made a report or wants to change one.
    ShowReport,
    /// Someone wants to see all names.
    ShowNames,
    /// Nobody is there to answer yet.
    SetUpAssistant,
    /// Someone wants to see a document of the same folio, by its file.
    OpenDocument(String),
    /// The lines around what is printed are to be shown, or not any more.
    PrintLines,
    /// A slide is to show this part of the book.
    ShowOnSlide(folio_format::Window),
    /// Someone wants to put pictures on the cells.
    ChoosePictures,
    /// Or the one that was copied.
    PastePicture,
    /// Pictures came with cells, and the folio is to have them, by their paths.
    KeepPictures(Vec<(String, std::sync::Arc<[u8]>)>),
    /// Or some that were dropped here.
    DropPictures(Vec<std::path::PathBuf>, Point<Pixels>),
    /// Someone wants the AI of this computer to work on the selected plain text.
    LocalAi(shell::local_ai::Action),
    /// The book needs a file before it can do that.
    SaveFirst,
    /// Someone chose how many lines the bar above the page has.
    BarLines(u16),
}

pub struct BookView {
    pub focus: FocusHandle,
    pub book: Book,
    /// The sheet that is shown, by its place in the book.
    pub(crate) tab: usize,
    /// The sheets of the book in their order, as they were the last time.
    sheets: Vec<u32>,
    zoom: f32,
    painter: Painter,
    /// What the filter buttons of a section offer.
    choices: HashMap<Id, Vec<filter_buttons::Choice>>,
    /// What lies on the cells.
    things: things::Things,
    /// The code of the number format, in the format panel.
    format_code: Option<TextField>,
    /// What the panel of a report shows of it.
    reporting: report_panel::ReportPanel,
    /// Around which place the zoom changes next.
    zoom_at: Option<Point<Pixels>>,
    folded: HashSet<text::Key>,
    /// The text behind the page, while it is shown instead.
    plain: Option<Plain>,
    /// What is in the book, for one state of it.
    kept_outline: Option<(u64, Rc<[Entry]>)>,
    /// What is said of the texts of an AI.
    about_notes: HashMap<Id, notes::About>,
    pub(crate) selected: Option<Selected>,
    /// Where one was in the other sheets.
    places: HashMap<u32, Left>,
    /// The part of the page where one is, and the other one of two.
    pane: Pane,
    split: Option<Split>,
    typing: Option<Typing>,
    /// It is there while someone speaks into the cells.
    listening: Weak<()>,
    /// The lower edge of the bar is dragged: from where, with how many lines, and
    /// how many it has now.
    bar_drag: Option<(Pixels, u16, u16)>,
    drag: Option<Drag>,
    brush: Brush,
    pub(crate) pen: Pen,
    pointer: Option<Point<Pixels>>,
    popup: Option<(Point<Pixels>, Popup, Vec<Subscription>)>,
    /// The section whose name is being written.
    renaming: Option<(Id, Entity<component::input::InputState>, Subscription)>,
    /// Why the last thing could not be done.
    pub notice: Option<SharedString>,
    /// What was pasted last, which can be pasted another way.
    last_paste: Option<paste::LastPaste>,
    last_fill: Option<filling::LastFill>,
    /// What the cells of the selection are read by, and read.
    pub(crate) traced: bool,
    arrows: trace::Arrows,
    /// Cells show their formulas and not their results.
    pub(crate) shows_formulas: bool,
    find: Option<Find>,
    spelling: spelling::Spelling,
    /// The version that this one is compared with.
    pub(crate) review: Option<crate::review::Review>,
    /// Cells that an assistant or another program just changed.
    pub(crate) changed: Vec<(Id, Cells)>,
    /// Who else is in the cells.
    others: people::Others,
    /// The book takes what others did, and the texts follow it.
    takes: bool,
    /// Why nobody can change the book here.
    fixed: Option<Fixed>,
    /// Where the bar to dictate with stands, unless it was moved: beside what can be added.
    pub dictation_bar: shell::dictation::Stand,
    /// Someone went on typing in the same text.
    typed_at: Option<std::time::Instant>,
    kept: Kept,
    pub(crate) comments: Comments,
    /// The questions that are being answered, or were the last time.
    pub(crate) asking: Option<Run>,
    pub(crate) answers: Answers,
    /// The column over which files are held.
    drop_on: Option<(Id, u32)>,
    pub(crate) outline_scroll: ScrollHandle,
    pub(crate) checks_scroll: ScrollHandle,
    names_scroll: ScrollHandle,
    _watches: [Subscription; 3],
}

impl EventEmitter<BookEvent> for BookView {}

impl Focusable for BookView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match (&self.plain, &self.typing) {
            (Some(plain), _) => plain.editor.focus_handle(cx),
            // A formula goes on in another sheet.
            (None, Some(typing)) => typing.editor.focus_handle(cx),
            (None, None) => self.focus.clone(),
        }
    }
}

impl BookView {
    pub fn new(mut book: Book, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let p = Palette::interface(cx);
        // The interface never waits for the documents that a table names.
        book.read_files_later();
        book.set_usual_numbers(cx.global::<Look>().numbers);
        let watches = [
            cx.observe_global::<Look>(|view, cx| {
                view.set_zoom(zoom(cx), cx);
                if view.book.set_usual_numbers(cx.global::<Look>().numbers) {
                    view.refresh(cx);
                }
                cx.notify();
            }),
            cx.observe_global::<Assistants>(|_, cx| cx.notify()),
            cx.subscribe_in(&cx.entity(), window, |view, _, event, window, cx| {
                if matches!(event, BookEvent::Selected) {
                    view.follow_comment(window, cx);
                }
            }),
        ];
        let mut view = Self {
            focus: cx.focus_handle(),
            sheets: keys(&book),
            book,
            tab: 0,
            zoom: zoom(cx),
            painter: Painter::new(zoom(cx), FAMILY.into(), p),
            choices: HashMap::new(),
            things: things::Things::default(),
            format_code: None,
            reporting: Default::default(),
            zoom_at: None,
            folded: HashSet::new(),
            plain: None,
            kept_outline: None,
            about_notes: HashMap::new(),
            selected: None,
            places: HashMap::new(),
            pane: Pane::new(false, 0.),
            split: None,
            typing: None,
            listening: Weak::new(),
            bar_drag: None,
            drag: None,
            brush: Brush::default(),
            pen: Pen::default(),
            pointer: None,
            popup: None,
            renaming: None,
            notice: None,
            last_paste: None,
            last_fill: None,
            traced: false,
            arrows: trace::Arrows::default(),
            shows_formulas: false,
            find: None,
            spelling: Default::default(),
            review: None,
            changed: Vec::new(),
            others: people::Others::default(),
            takes: false,
            fixed: None,
            dictation_bar: Default::default(),
            typed_at: None,
            kept: Kept::default(),
            comments: Comments::default(),
            asking: None,
            answers: Answers::default(),
            drop_on: None,
            outline_scroll: ScrollHandle::new(),
            checks_scroll: ScrollHandle::new(),
            names_scroll: ScrollHandle::new(),
            _watches: watches,
        };
        view.select_first();
        view
    }

    /// The documents of the folio as they are now, whose settings say how numbers look.
    pub fn set_documents(&mut self, documents: Documents, cx: &mut Context<Self>) {
        let numbers = self.book.numbers();
        let is_other = self.book.set_documents(documents);
        if is_other || self.book.numbers() != numbers {
            self.refresh(cx);
        }
    }

    /// The formulas call fields by their new names.
    pub fn rename_fields(
        &mut self,
        renamed: impl Fn(&str) -> Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.edit("rename-field", cx, |book| book.rename_fields(renamed));
    }

    /// Something in the book is not as it was.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.painter.forget();
        self.forget_shapes();
        self.choices.clear();
        self.things.forget();
        self.follow_sheets();
        self.keep_selection();
        self.in_each_pane(Self::keep_pointer);
        self.keep_chosen();
        cx.emit(BookEvent::Changed);
        cx.notify();
    }

    fn forget_shapes(&mut self) {
        self.in_each_pane(|view| view.pane.shapes.clear());
    }

    /// The sheets by their keys, in their order.
    pub fn sheets(&self) -> &[u32] {
        &self.sheets
    }

    /// The sheet that is shown, which stays the same one after sheets came, went
    /// or moved.
    pub fn sheet(&self) -> u32 {
        self.sheets.get(self.tab).copied().unwrap_or_default()
    }

    /// Without the sheet that was shown, the one after it takes its place.
    fn follow_sheets(&mut self) {
        let now = keys(&self.book);
        if now == self.sheets {
            return;
        }
        let shown = self.sheet();
        self.sheets = now;
        match self.sheets.iter().position(|key| *key == shown) {
            Some(tab) => self.tab = tab,
            None => {
                self.tab = self.tab.min(self.sheets.len().saturating_sub(1));
                self.come_back();
            }
        }
    }

    /// To where one was in the sheet that is shown now, or to its beginning.
    fn come_back(&mut self) {
        self.pane.tails.clear();
        self.take_split();
        let left = self.places.remove(&self.sheet()).unwrap_or_default();
        self.pane.scroll.set_top(left.top);
        self.selected = left.selected;
        if let Some(was) = left.split {
            self.split_as(was);
        }
        self.keep_selection();
        if self.selected.is_none() {
            self.select_first();
        }
    }

    fn blocks(&self) -> &[Block] {
        self.blocks_of(self.tab)
    }

    fn blocks_of(&self, tab: usize) -> &[Block] {
        let tabs = &self.book.doc().tabs;
        tabs.get(tab).map_or(&[], |tab| &tab.blocks)
    }

    /// The section that a text stands after.
    fn section_before(&self, block: usize) -> Option<Id> {
        self.blocks()[..block]
            .iter()
            .rev()
            .find_map(|block| match block {
                Block::Section(section) => Some(section.id),
                _ => None,
            })
    }

    pub(crate) fn shape(&mut self, id: Id, window: &Window) -> Option<Rc<Shape>> {
        if self.is_charts(id) {
            return Some(self.shape_of_charts(id));
        }
        if let Some(shape) = self.pane.shapes.get(&id) {
            return Some(Rc::clone(shape));
        }
        let shape = Shape::new(&self.book, id, &self.painter, window)?;
        let shape = Rc::new(shape);
        self.pane.shapes.insert(id, Rc::clone(&shape));
        Some(shape)
    }

    /// The last row and column of what is selected in a grid, if one is there, or of what a
    /// formula takes from it.
    fn last_selected(&self, id: Id) -> Option<(u32, u32)> {
        let picked = self.picked().filter(|(of, _)| *of == id);
        let picked = picked.map(|(_, cell)| cell);
        let Some(selected) = self.selected.as_ref().filter(|s| s.id == id) else {
            let (rows, columns) = self.book.section(id).ok()?.size();
            return picked.filter(|(row, column)| *row > rows || *column > columns);
        };
        let head = Area::Cells(Cells::cell(selected.head.0, selected.head.1));
        let mut last = picked.unwrap_or((1, 1));
        last = (last.0.max(selected.active.0), last.1.max(selected.active.1));
        for area in selected.areas.iter().chain([&head]) {
            let (row, column) = match *area {
                Area::Cells(cells) => (cells.last_row, cells.last_column),
                Area::Rows { last, .. } => (last, 1),
                Area::Columns { last, .. } => (1, last),
            };
            last = (last.0.max(row), last.1.max(column));
        }
        Some(last)
    }

    /// The next change of the zoom leaves what is at this place where it is.
    pub fn zoom_at(&mut self, at: Point<Pixels>) {
        self.zoom_at = Some(at);
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        if self.zoom == zoom {
            return;
        }
        let ratio = f64::from(zoom / self.zoom);
        let at = self.zoom_at.take();
        self.in_each_pane(|view| {
            for sideways in view.pane.sideways.values().map(PageScrollbar::handle) {
                sideways.set(sideways.at() * ratio);
            }
            let is_other =
                |at: &Point<Pixels>| view.is_split() && !view.pane.frame.card.contains(at);
            match at.filter(|at| !is_other(at)) {
                Some(at) => view.stay_at(at, ratio),
                // What is at the top stays there.
                None => view.pane.scroll.set_top(view.pane.scroll.top() * ratio),
            }
        });
        self.zoom = zoom;
        cx.notify();
    }

    /// Goes to another sheet, and comes back to the same place in it.
    pub(crate) fn show_tab(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        if tab == self.tab || tab >= self.book.doc().tabs.len() {
            return;
        }
        // A formula goes on in another sheet.
        if self
            .typing
            .as_ref()
            .is_some_and(|typing| !typing.is_formula(cx))
        {
            self.commit(window, cx);
        }
        self.take_plain(cx);
        self.finish_words(window, cx);
        self.things.chosen = None;
        let left = Left {
            top: self.pane.scroll.top(),
            selected: self.selected.take(),
            split: self.take_split(),
        };
        self.places.insert(self.sheet(), left);
        self.tab = tab;
        self.come_back();
        if self.typing.is_none() {
            self.focus_view(window, cx);
        }
        cx.emit(BookEvent::Selected);
        cx.notify();
    }

    pub fn show_sheet(&mut self, sheet: u32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.sheets.iter().position(|key| *key == sheet) {
            self.show_tab(tab, window, cx);
        }
    }

    /// Shows the sheet that is in this file of the package.
    pub fn show_file(&mut self, file: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut tabs = self.book.doc().tabs.iter();
        if let Some(tab) = tabs.position(|tab| tab.file == file) {
            self.show_tab(tab, window, cx);
        }
    }

    pub fn go_to(&mut self, id: Id, cells: Cells, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, block)) = self.book.doc().place(id) else {
            return;
        };
        self.show_tab(tab, window, cx);
        self.select_cells(id, cells, cx);
        if self.is_plain() {
            self.go_to_block(block, window, cx);
        }
        self.focus_view(window, cx);
    }

    pub(crate) fn sort_of(&self, id: Id) -> Option<Sort> {
        let section = self.book.section(id).ok()?;
        Some(match section.kind {
            sheet_core::Kind::Text(_) => Sort::Text,
            sheet_core::Kind::Grid(_) => Sort::Grid,
            sheet_core::Kind::Table(_) => Sort::Table,
            sheet_core::Kind::Report(_) => Sort::Report,
            sheet_core::Kind::Charts(_) => Sort::Charts,
            sheet_core::Kind::Buttons(_) => Sort::Buttons,
        })
    }

    fn overlay(&self, id: Id, window: &Window, cx: &App) -> Overlay {
        let mut overlay = Overlay::default();
        let has_focus = self.focus.is_focused(window) || self.typing.is_some();
        if let Some(selected) = &self.selected
            && selected.id == id
            && self.focused_text(window, cx).is_none()
            && self.things.chosen.is_none()
        {
            overlay.selected = self.selected_cells();
            // Whole columns and rows go on over the empty cells that are shown.
            if let Some(shape) = self.pane.shapes.get(&id).filter(|s| s.sort == Sort::Grid) {
                let (rows, columns) = shape.size();
                for (cells, area) in overlay.selected.iter_mut().zip(&selected.areas) {
                    match area {
                        Area::Columns { .. } => cells.last_row = rows,
                        Area::Rows { .. } => cells.last_column = columns,
                        Area::Cells(_) => {}
                    }
                }
            }
            overlay.active = Some(selected.active);
            overlay.has_focus = has_focus;
            overlay.has_handle = self.typing.is_none()
                && overlay.selected.len() == 1
                && self.sort_of(id) != Some(Sort::Report);
        }
        let typing = self.typing.as_ref().filter(|typing| typing.at.0 == id);
        overlay.written = typing.map(|typing| (typing.at.1, typing.at.2));
        overlay.outlines = self.outlines(id, cx);
        overlay.guests = self.guests(id);
        let grid = self
            .book
            .section(id)
            .ok()
            .and_then(|section| section.grid());
        overlay.paper = grid
            .filter(|_| cx.global::<Look>().print_lines)
            .map(|grid| grid.paper.clone())
            .unwrap_or_default();
        if let Some((_, column)) = self.drop_on.filter(|(of, _)| *of == id)
            && let Some(shape) = self.pane.shapes.get(&id)
        {
            overlay.outlines.push(Outline {
                cells: Cells {
                    row: 1,
                    last_row: shape.size().0,
                    column,
                    last_column: column,
                },
                color: Palette::interface(cx).accent,
                filled: true,
                dashed: false,
            });
        }
        overlay.marks = self.marks(id);
        overlay.signs = self.signs(id);
        overlay.row_signs = self.row_signs(id);
        overlay.changed = self
            .changed
            .iter()
            .filter(|(of, _)| *of == id)
            .map(|(_, cells)| *cells)
            .collect();
        if let Some(find) = &self.find
            && let Some(frame) = self.pane.frame.grid(id)
        {
            let rows = 1..=*frame.rows().end();
            (overlay.found, overlay.found_now) = find.hits_in(id, rows);
        }
        if self.is_here() {
            overlay.guide = self.guide(id);
            overlay.tip = self.drag_tip(id);
        }
        overlay.carried = self.carried(id);
        overlay.heads = self
            .pane
            .frame
            .hovered
            .filter(|(of, _)| *of == id && self.drag.is_none() && self.typing.is_none())
            .map(|(_, hit)| hit);
        overlay
    }

    /// The signs of the records that are seen, beside their numbers.
    fn row_signs(&self, id: Id) -> Vec<(u32, Sign)> {
        let frame = self.pane.frame.grid(id);
        let Some(frame) = frame.filter(|_| self.found_of(id).is_some()) else {
            return Vec::new();
        };
        let rows = (1..=frame.frozen.0).chain(frame.rows());
        rows.filter_map(|row| Some((row, self.row_sign(id, row)?)))
            .collect()
    }

    /// The signs of the cells that are seen.
    fn signs(&self, id: Id) -> Vec<((u32, u32), Sign)> {
        let Some(frame) = self
            .pane
            .frame
            .grid(id)
            .filter(|_| self.sort_of(id) == Some(Sort::Table))
        else {
            return Vec::new();
        };
        let last = self.book.section(id).map_or(0, |section| section.size().1);
        let columns = (1..=frame.frozen.1).chain(frame.columns());
        let columns = columns.filter(|column| *column <= last);
        let has_some =
            |column: &u32| self.holds_files(id, *column) || self.question_of(id, *column).is_some();
        let found = self.records_of(id);
        let found = found.map_or(Vec::new(), |found| found.sought.columns.clone());
        let mut signs = Vec::new();
        for column in columns {
            if !has_some(&column) && !found.contains(&column) {
                let sign = self.sign_at((id, 1, column));
                signs.extend(sign.map(|sign| ((1, column), sign)));
                continue;
            }
            for row in (1..=frame.frozen.0).chain(frame.rows()) {
                let sign = self.sign_at((id, row, column));
                signs.extend(sign.map(|sign| ((row, column), sign)));
            }
        }
        signs
    }

    pub(crate) fn area_cells(&self, id: Id, area: Area) -> Option<Cells> {
        let (rows, columns) = self.book.section(id).ok()?.size();
        area.within(rows, columns)
    }
}

impl Render for BookView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let plain = self.plain_page(window, cx);
        let on_page =
            plain.is_none() && self.typing.is_none() && self.focused_text(window, cx).is_none();
        let on_page = on_page && !self.is_in_words(window, cx);
        let bar = plain.is_none().then(|| self.formula_bar(p, window, cx));
        div()
            .id("book")
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .track_focus(&self.focus)
            .when(on_page, |view| view.key_context(CONTEXT))
            .font_family(FAMILY)
            .text_size(metrics::text(cx))
            .on_key_down(cx.listener(Self::key_down))
            // The pointer shows whether a click opens a link.
            .on_modifiers_changed(cx.listener(|view, _, _, cx| {
                if view.hovered_cell().is_some() {
                    cx.notify();
                }
            }))
            // One card for the bar and the page, which goes on below the window.
            .when(bar.is_some(), |view| {
                view.child(
                    div()
                        .absolute()
                        .inset(metrics::S8)
                        .top(Pixels::ZERO)
                        .bottom(Pixels::ZERO)
                        .rounded_t(metrics::RADIUS_CARD)
                        .bg(p.paper)
                        .shadow_sm(),
                )
            })
            .children(bar)
            .child(
                div()
                    .flex_1()
                    .min_h(Pixels::ZERO)
                    .relative()
                    .map(|body| match plain {
                        Some(plain) => body.child(plain),
                        None => body.child(self.panes(cx)),
                    }),
            )
            .children(self.mark_note(p, cx))
            .children(self.paste_button(p, cx))
            .children(self.fill_button(p, cx))
            .children(self.popup_layer(p, window, cx))
            .test_support()
    }
}

fn zoom(cx: &App) -> f32 {
    f32::from(cx.global::<Look>().zoom) / 100.
}

fn keys(book: &Book) -> Vec<u32> {
    book.doc().tabs.iter().map(|tab| tab.key).collect()
}

/// The editor that has the caret.
fn is_in(editor: &Entity<Editor>, window: &Window, cx: &App) -> bool {
    editor.focus_handle(cx).is_focused(window)
}
