//! Copying cells, and all the ways to paste them: at once, chosen in a box, or
//! another way after it is done.
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Duration,
};

use fluent_bundle::FluentArgs;
use folio_editor::{ClipboardHtml, ClipboardRichText, RichText};
use gpui_kit::{component::menu::PopupMenuItem, prelude::*, *};
use sheet_core::{Clip, Id, Math, Paste, What};
use sheet_excel::FromExcel;
use sheet_format::{Area, Cells};
use shell::{
    clipboard::Embedded,
    icons::regular,
    metrics,
    palette::Palette,
    widgets::{ButtonLabel as _, button, icon, primary_button},
};

use super::{
    BookEvent, BookView,
    conditions::chip,
    questions::{label, surface},
    sentence,
};
use crate::{
    commands::Command,
    l10n::{tr, tr_args},
    shape::Sort,
    typed::{self, Habits},
};

/// The workbook with the cells that Excel copied.
pub struct ClipboardCells(pub fn() -> Option<Embedded>);
impl Global for ClipboardCells {}

/// What was copied from here, with the text that others got.
pub(super) struct Copied {
    pub clip: Rc<Clip>,
    /// The same for the other workbooks, whose sections have the same numbers.
    outside: Rc<Clip>,
    /// Of the workbook that they are from.
    pub focus: FocusHandle,
    text: String,
    cut: bool,
}

#[derive(Default)]
pub(super) struct CopiedCells(pub Option<Copied>);
impl Global for CopiedCells {}

/// The looks of cells that were copied, to give them to others.
struct CopiedLooks(Rc<Clip>);
impl Global for CopiedLooks {}

/// The last cells of Excel, which are read once.
pub(crate) struct ExcelCells(pub Embedded, pub Rc<FromExcel>);
impl Global for ExcelCells {}

/// Reading the cells of Excel is waited for so long. After that one sees what is going on.
const SHORT: Duration = Duration::from_millis(400);

/// What there is to paste.
#[derive(Clone)]
struct Source {
    clip: Rc<Clip>,
    cut: bool,
    excel: Option<Rc<FromExcel>>,
}

/// What was pasted last, until something else is changed.
pub(super) struct LastPaste {
    /// Of the book after it.
    state: u64,
    id: Id,
    to: Cells,
    cells: Cells,
    how: Paste,
    source: Source,
    /// The sheets of the other workbook that its formulas would need.
    missing: BTreeSet<String>,
}

impl LastPaste {
    /// Whether a whole sheet of Excel is in the place that it had there.
    fn is_whole(&self) -> bool {
        let clip = &self.source.clip;
        clip.whole == (true, true) && (self.to.row, self.to.column) == (1, 1) && !self.how.turned
    }

    /// Those that can come too, so that all formulas stay, by their places in the workbook.
    fn sheets(&self) -> Vec<usize> {
        let Some(excel) = &self.source.excel else {
            return Vec::new();
        };
        let mut sheets: Vec<usize> = excel.book.sheets_for(&self.missing).into_iter().collect();
        if let Some(outside) = &excel.clip.outside
            && self.is_whole()
        {
            // It is here already.
            let is_it = |at: usize| {
                let mut sections = excel.book.doc().tabs[at].sections();
                sections.any(|section| section.name == outside.section)
            };
            sheets.retain(|at| !is_it(*at));
        }
        sheets
    }

    /// Asks for them, by their names if they are few.
    fn bring_label(&self) -> Option<SharedString> {
        let excel = self.source.excel.as_ref()?;
        let sheets = self.sheets();
        let names = sheets.iter().map(|at| excel.files[*at].name.clone());
        let mut args = FluentArgs::new();
        args.set("count", sheets.len());
        args.set("sheets", list(&names.collect()));
        (!sheets.is_empty()).then(|| tr_args("paste-bring", &args))
    }
}

impl BookView {
    pub(super) fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        let Some((id, _)) = self.range() else {
            return;
        };
        if self.is_words(id) {
            return self.copy_words(id, cx);
        }
        let size = self.book.section(id).map_or((0, 0), |s| s.size());
        let areas = self.selected_cells();
        let areas: Vec<Cells> = areas
            .into_iter()
            .filter_map(|cells| Area::Cells(cells).within(size.0, size.1))
            .collect();
        if areas.is_empty() {
            return;
        }
        let Some((mut rows, columns)) = lines_of(&areas).filter(|_| !cut || areas.len() == 1)
        else {
            self.notice = Some(tr(if cut { "cut-together" } else { "copy-together" }));
            cx.notify();
            return;
        };
        let cells = Cells {
            row: rows[0],
            column: columns[0],
            last_row: rows[rows.len() - 1],
            last_column: columns[columns.len() - 1],
        };
        // Records that a filter leaves out are not copied.
        let hidden = self.book.rows_left_out(id);
        rows.retain(|row| !hidden.contains(row));
        let mut clip = match self.book.copy(id, cells) {
            Ok(clip) => clip,
            Err(error) => {
                self.notice = Some(sentence(&error).into());
                return;
            }
        };
        let is_all =
            (cells.row, cells.column) == (1, 1) && (cells.last_row, cells.last_column) == size;
        clip.whole = if is_all { (true, true) } else { self.whole() };
        let mut outside = match self.book.copy_outside(id, cells) {
            Ok(outside) => outside,
            Err(error) => {
                self.notice = Some(sentence(&error).into());
                return;
            }
        };
        outside.whole = clip.whole;
        let is_whole = rows.len() as u32 == cells.rows() && columns.len() as u32 == cells.columns();
        if !is_whole {
            for clip in [&mut clip, &mut outside] {
                clip.keep(
                    |row| rows.binary_search(&(cells.row + row as u32)).is_ok(),
                    |column| {
                        columns
                            .binary_search(&(cells.column + column as u32))
                            .is_ok()
                    },
                );
            }
        }
        let text = self.text_of(id, &rows, &columns);
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        if let Some(ClipboardHtml(write)) = cx.try_global() {
            // Without those between them, formulas would be about others.
            let formulas = match is_whole {
                true => sheet_excel::copied_formulas(&self.book, id, cells),
                false => Default::default(),
            };
            write(&sheet_excel::write_html(&clip, |row, column| {
                let at = (rows[row], columns[column]);
                sheet_excel::Seen {
                    text: self.book.shown_text(id, at.0, at.1),
                    by_value: self.book.look_over(id, at.0, at.1),
                    link: self.book.link(id, at.0, at.1),
                    formula: formulas.get(&(row as u32 + 1, column as u32 + 1)).cloned(),
                }
            }));
        }
        cx.set_global(CopiedCells(Some(Copied {
            clip: Rc::new(clip),
            outside: Rc::new(outside),
            focus: self.focus.clone(),
            text,
            cut,
        })));
        cx.notify();
    }

    /// Cells for other programs, with a tab between each two.
    fn text_of(&self, id: Id, rows: &[u32], columns: &[u32]) -> String {
        let mut text = String::new();
        for (index, row) in rows.iter().enumerate() {
            if index > 0 {
                text.push('\n');
            }
            for (index, column) in columns.iter().enumerate() {
                if index > 0 {
                    text.push('\t');
                }
                let cell = self.book.shown_text(id, *row, *column);
                if cell.contains(['\n', '\t', '"']) {
                    text += &format!("\"{}\"", cell.replace('"', "\"\""));
                } else {
                    text += &cell;
                }
            }
        }
        text
    }

    /// Finds what there is to paste, which takes a moment for a large workbook of Excel.
    fn with_source(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Source, &mut Context<Self>) + 'static,
    ) {
        let excel = cx.try_global().and_then(|read: &ClipboardCells| read.0());
        let Some(embedded) = excel else {
            if let Some(source) = self.source_of_text(cx) {
                then(self, source, cx);
            }
            return;
        };
        if let Some(ExcelCells(known, excel)) = cx.try_global()
            && *known == embedded
            && self.has_place_for(&excel.pictures)
        {
            let source = Source::excel(excel);
            return then(self, source, cx);
        }
        let text = cx.read_from_clipboard().and_then(|item| item.text());
        let text = text.unwrap_or_default();
        let taken = self.things.resources.assets().into_iter();
        let taken: BTreeSet<String> = taken.map(|path| path.to_lowercase()).collect();
        let read = cx.background_executor().spawn(async move {
            let rows = rows_of(&text);
            let count = rows.len();
            let least = count - usize::from(count > 1 && text.ends_with('\n'));
            let size = (least..=count, rows.iter().map(Vec::len).max().unwrap_or(1));
            let is_taken = |path: &str| taken.contains(&path.to_lowercase());
            let read = sheet_excel::read_copied(&embedded.file, &embedded.about, size, &is_taken);
            (embedded, read)
        });
        let done = |view: &mut Self, (embedded, read), cx: &mut Context<Self>| {
            view.notice = None;
            let source = match read {
                Some(read) => {
                    let excel = Rc::new(read);
                    let source = Source::excel(&excel);
                    cx.set_global(ExcelCells(embedded, excel));
                    Some(source)
                }
                None => view.source_of_text(cx),
            };
            if let Some(source) = source {
                then(view, source, cx);
            }
        };
        match cx.foreground_executor().block_with_timeout(SHORT, read) {
            Ok(read) => done(self, read, cx),
            Err(read) => {
                self.notice = Some(tr("paste-reading"));
                cx.notify();
                cx.spawn(async move |view, cx| {
                    let read = read.await;
                    let _ = view.update(cx, |view, cx| done(view, read, cx));
                })
                .detach();
            }
        }
    }

    /// Whether the folio has nothing else where these pictures go.
    fn has_place_for(&self, pictures: &[(String, Vec<u8>)]) -> bool {
        let resources = &self.things.resources;
        pictures.iter().all(|(path, bytes)| {
            let there = resources.asset(path);
            there.map_or(true, |there| there == *bytes)
        })
    }

    fn source_of_text(&self, cx: &App) -> Option<Source> {
        let text = cx.read_from_clipboard()?.text()?;
        if let Some(CopiedCells(Some(copied))) = cx.try_global()
            && copied.text == text
        {
            // What was cut stays in the other workbook, which has steps of its own.
            let is_here = copied.focus == self.focus;
            let clip = if is_here {
                &copied.clip
            } else {
                &copied.outside
            };
            return Some(Source {
                clip: clip.clone(),
                cut: copied.cut && is_here,
                excel: None,
            });
        }
        // What Excel and others say beside the text has the looks too.
        let rich = cx
            .try_global()
            .and_then(|read: &ClipboardRichText| read.0());
        let clip = match rich {
            Some(RichText::Html {
                fragment, context, ..
            }) => {
                let habits = Habits::of(&self.book);
                let read = |text: &str| typed::read(text, habits);
                sheet_excel::read_html(&fragment, context.as_deref(), read)
            }
            _ => None,
        };
        Some(Source {
            clip: Rc::new(clip.unwrap_or_else(|| clip_of(&text, Habits::of(&self.book)))),
            cut: false,
            excel: None,
        })
    }

    pub(super) fn paste(&mut self, how: Paste, cx: &mut Context<Self>) {
        self.with_source(cx, move |view, source, cx| view.put(source, how, cx));
    }

    fn put(&mut self, source: Source, how: Paste, cx: &mut Context<Self>) {
        let Some((id, mut to)) = self.range() else {
            return;
        };
        let (whole_columns, whole_rows) = self.whole();
        if whole_columns || whole_rows {
            to = Cells::cell(to.row, to.column);
        }
        if source.cut
            && let Some((from, cells)) = source.clip.source()
            && self.sort_of(from) == Some(Sort::Grid)
            && self.sort_of(id) == Some(Sort::Grid)
            && how == Paste::default()
        {
            let moved = self.edit("step-move", cx, |book| {
                book.move_cells(from, cells, id, (to.row, to.column))
            });
            if let Some(cells) = moved {
                cx.set_global(CopiedCells::default());
                self.select_cells(id, cells, cx);
            }
            return;
        }
        self.put_in((id, to), source, how, false, cx);
    }

    /// Pastes, with the other sheets that the formulas need if they are wanted.
    fn put_in(
        &mut self,
        (id, to): (Id, Cells),
        source: Source,
        how: Paste,
        sheets: bool,
        cx: &mut Context<Self>,
    ) {
        let clip = source.clip.clone();
        let cut_from = clip.source().filter(|_| source.cut);
        let (sheets, name) = match (&source.excel, &self.last_paste) {
            (Some(excel), Some(last)) if sheets => {
                let name = excel.clip.outside.as_ref().filter(|_| last.is_whole());
                let sheets = last.sheets().into_iter();
                let sheets = sheets.map(|at| excel.files[at].clone()).collect();
                (sheets, name.map(|outside| outside.section.clone()))
            }
            _ => (Vec::new(), None),
        };
        let done = self.edit("step-paste", cx, |book| {
            if !sheets.is_empty() {
                // The others read this one by its name.
                if let Some(name) = name
                    && !book.section(id)?.name.eq_ignore_ascii_case(&name)
                {
                    book.rename_section(id, &name)?;
                }
                book.add_files(&sheets)?;
            }
            if let Some((from, cells)) = cut_from {
                book.clear(from, cells)?;
            }
            book.paste(id, to, &clip, how)
        });
        let Some(pasted) = done else {
            return;
        };
        if cut_from.is_some() {
            cx.set_global(CopiedCells::default());
        }
        if let Some(excel) = &source.excel {
            let is_used = |path: &str| {
                clip.pictures().any(|picture| picture.contains(path))
                    || sheets.iter().any(|sheet| sheet.text.contains(path))
            };
            let used = excel.pictures.iter().filter(|(path, _)| is_used(path));
            let used = used.map(|(path, bytes)| (path.clone(), bytes.as_slice().into()));
            let used: Vec<_> = used.collect();
            if !used.is_empty() {
                cx.emit(BookEvent::KeepPictures(used));
            }
        }
        // One stays where one pasted, and does not go to the end.
        self.select_cells(id, pasted.cells, cx);
        self.pane.reveal = false;
        if pasted.values > 0 {
            let mut args = FluentArgs::new();
            args.set("count", pasted.values);
            args.set("sheets", list(&pasted.missing));
            args.set("sheets-count", pasted.missing.len());
            self.notice = Some(tr_args("paste-missing", &args));
        }
        self.last_paste = Some(LastPaste {
            state: self.book.state(),
            id,
            to,
            cells: pasted.cells,
            how,
            source,
            missing: pasted.missing,
        });
        cx.notify();
    }

    /// What was pasted, if nothing was changed since.
    fn just_pasted(&self) -> Option<&LastPaste> {
        let last = self.last_paste.as_ref();
        last.filter(|last| last.state == self.book.state() && self.typing.is_none())
    }

    /// The same in another way, as if it had been pasted so at first.
    pub(crate) fn paste_again(
        &mut self,
        how: Paste,
        sheets: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = self.just_pasted() else {
            return;
        };
        let (at, source) = ((last.id, last.to), last.source.clone());
        self.undo(false, window, cx);
        self.put_in(at, source, how, sheets, cx);
    }

    /// A small button at the end of what was just pasted, to paste it another way
    /// or with the sheets that its formulas need.
    pub(super) fn paste_button(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let last = self.just_pasted()?;
        let size = metrics::control_mini();
        let bring = last.bring_label();
        // If there is more to read it is under the cells.
        let beside = if bring.is_some() { 0. } else { 3. };
        let at = self.place_after((last.id, last.cells), beside)?;
        let options = button("paste-options", p, cx)
            .size(size)
            .p(px(0.))
            .child(icon(regular::CLIPBOARD_PASTE, metrics::ICON, p.ink))
            .tooltip(tr("paste-options"))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_paste_options(at + point(Pixels::ZERO, size + px(4.)), window, cx);
            }));
        let how = last.how;
        let bring = bring.map(|label| {
            button("paste-bring", p, cx)
                .h(size)
                .label_text(label, cx)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.paste_again(how, true, window, cx);
                }))
        });
        let anchor = match bring {
            Some(_) => Anchor::TopRight,
            None => Anchor::TopLeft,
        };
        let content = shell::interaction::floating_surface(p)
            .occlude()
            .flex()
            .children(bring)
            .child(options);
        let content = anchored().anchor(anchor).position(at).child(content);
        Some(content.into_any_element())
    }

    /// Where a small button goes that is about these cells: at their end, where it is seen.
    pub(super) fn place_after(
        &self,
        (id, cells): (Id, Cells),
        beside: f32,
    ) -> Option<Point<Pixels>> {
        let frame = self.pane.frame.grid(id)?;
        let rect = frame.rect(cells).intersect(&frame.clip);
        if rect.size.width <= Pixels::ZERO || rect.size.height <= Pixels::ZERO {
            return None;
        }
        let card = self.pane.frame.card;
        let edge = metrics::control_mini() + px(18.);
        Some(point(
            (rect.right() + px(beside)).min(card.right() - edge),
            (rect.bottom() + px(3.)).min(card.bottom() - edge),
        ))
    }

    fn open_paste_options(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = self.just_pasted() else {
            return;
        };
        let now = last.how;
        let can_link = last.source.can_link(self);
        let bring = last.bring_label();
        let view = cx.weak_entity();
        self.open_popup(at, window, cx, move |menu, _, _| {
            let item = |label: SharedString, how: Paste, sheets: bool| {
                let view = view.clone();
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        view.paste_again(how, sheets, window, cx);
                    });
                })
            };
            let mut menu = menu;
            if let Some(label) = bring {
                menu = menu.item(item(label, now, true)).separator();
            }
            let first: &[Command] = &[Command::Paste];
            for (index, group) in [first].iter().chain(Command::PASTES).enumerate() {
                let ways = group.iter().filter_map(|command| {
                    let how = command.paste()?;
                    let is_there = how.what != What::Links || can_link;
                    is_there.then(|| item(command.label(), how, false).checked(how == now))
                });
                let mut ways = ways.peekable();
                if index > 1 && ways.peek().is_some() {
                    menu = menu.separator();
                }
                menu = ways.fold(menu, |menu, way| menu.item(way));
            }
            menu
        });
    }

    /// Asks how to paste.
    pub(super) fn ask_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let window = window.window_handle();
        self.with_source(cx, move |_, source, cx| {
            // The window is in use until the command is done.
            cx.spawn(async move |view, cx| {
                let _ = cx.update_window(window, |_, window, cx| {
                    let _ = view.update(cx, |view, cx| {
                        let focus = cx.focus_handle();
                        focus.focus(window, cx);
                        let can_link = source.can_link(view);
                        let from = cx.weak_entity();
                        let content = cx.new(|_| PasteBox {
                            view: from,
                            source,
                            can_link,
                            how: Paste::default(),
                            focus,
                        });
                        view.show_box(content.into(), cx);
                    });
                });
            })
            .detach();
        });
    }

    /// The next cells that the pointer selects get the looks of these. After a double click the
    /// brush stays until one puts it down.
    pub(crate) fn take_brush(&mut self, stays: bool, cx: &mut Context<Self>) {
        if self.copy_looks(cx) {
            self.brush = super::Brush::InHand { stays };
            cx.notify();
        }
    }

    pub(super) fn copy_looks(&mut self, cx: &mut Context<Self>) -> bool {
        let areas = self.areas();
        let clip = self.active().and_then(|(id, row, column)| {
            let (rows, columns) = self.book.section(id).ok()?.size();
            Some(match areas.last()?.within(rows, columns) {
                Some(cells) => self.book.copy(id, cells).ok()?,
                // After the end there are only the looks of whole rows and columns.
                None => {
                    let look = Some(self.book.look(id, row, column));
                    let (input, value) = Default::default();
                    let cell = sheet_core::Copied { input, look, value };
                    Clip::new(vec![vec![cell]], Vec::new())
                }
            })
        });
        let has_looks = clip.is_some();
        if let Some(clip) = clip {
            cx.set_global(CopiedLooks(Rc::new(clip)));
        }
        has_looks
    }

    /// Gives the looks that were copied to all that is selected, over and over.
    pub(super) fn paste_looks(&mut self, cx: &mut Context<Self>) {
        let clip = cx.try_global::<CopiedLooks>().map(|looks| looks.0.clone());
        let (Some(clip), Some((id, _))) = (clip, self.range()) else {
            return;
        };
        let areas = self.selected_cells();
        self.edit("step-look", cx, |book| {
            for cells in areas {
                book.paste(id, cells, &clip, What::Looks.into())?;
            }
            Ok(())
        });
    }
}

impl Source {
    fn excel(excel: &Rc<FromExcel>) -> Self {
        Self {
            clip: Rc::new(excel.clip.clone()),
            cut: false,
            excel: Some(excel.clone()),
        }
    }

    /// Whether other cells can show these.
    fn can_link(&self, view: &BookView) -> bool {
        let from = self.clip.from.filter(|_| !self.cut);
        from.is_some_and(|(id, _)| view.sort_of(id) == Some(Sort::Grid))
    }
}

/// `Inputs and Macro`, or how it begins if there are many.
fn list(names: &BTreeSet<String>) -> String {
    const MOST: usize = 3;
    let mut shown: Vec<&str> = names.iter().take(MOST).map(String::as_str).collect();
    let more = tr("paste-more-sheets");
    if names.len() > MOST {
        shown.push(&more);
    }
    let last = shown.pop().unwrap_or_default();
    match shown.is_empty() {
        true => last.to_owned(),
        false => {
            let mut args = FluentArgs::new();
            args.set("first", shown.join(", "));
            args.set("last", last);
            tr_args("paste-sheets", &args).to_string()
        }
    }
}

/// Asks what of the cells is pasted, and how.
struct PasteBox {
    view: WeakEntity<BookView>,
    source: Source,
    can_link: bool,
    how: Paste,
    focus: FocusHandle,
}

/// With the letters that they have in Excel.
const LEFT: [(What, &str, &str); 8] = [
    (What::All, "paste-what-all", "a"),
    (What::AllAndWidths, "paste-what-widths-too", ""),
    (What::AllButBorders, "paste-what-but-borders", "x"),
    (What::AllAndRules, "paste-what-and-rules", "g"),
    (What::Looks, "paste-what-looks", "t"),
    (What::Widths, "paste-what-widths", "w"),
    (What::Comments, "paste-what-comments", "c"),
    (What::Choices, "paste-what-choices", "n"),
];
const RIGHT: [(What, &str, &str); 5] = [
    (What::Formulas, "paste-what-formulas", "f"),
    (What::FormulasAndFormats, "paste-what-formulas-formats", "r"),
    (What::Values, "paste-what-values", "v"),
    (What::ValuesAndFormats, "paste-what-values-formats", "u"),
    (What::ValuesAndLooks, "paste-what-values-looks", ""),
];
const MATH: [(Option<Math>, &str, &str); 5] = [
    (None, "paste-math-none", "o"),
    (Some(Math::Add), "paste-math-add", "d"),
    (Some(Math::Subtract), "paste-math-subtract", "s"),
    (Some(Math::Multiply), "paste-math-multiply", "m"),
    (Some(Math::Divide), "paste-math-divide", "i"),
];
const SKIP: &str = "b";
const TURN: &str = "e";
const LINKS: &str = "l";

impl PasteBox {
    fn done(&self, how: Paste, window: &mut Window, cx: &mut Context<Self>) {
        let (view, source) = (self.view.clone(), self.source.clone());
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                view.close_popup(window, cx);
                view.put(source, how, cx);
            });
        });
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.platform || modifiers.control {
            return;
        }
        let key = event.keystroke.key.as_str();
        let ways = || LEFT.iter().chain(&RIGHT);
        let step = |by: usize| {
            let count = LEFT.len() + RIGHT.len();
            let now = ways().position(|(what, ..)| *what == self.how.what);
            let (what, ..) = ways().nth((now.unwrap_or(0) + by) % count).expect("in it");
            *what
        };
        match key {
            "enter" => self.done(self.how, window, cx),
            "down" => self.how.what = step(1),
            "up" => self.how.what = step(LEFT.len() + RIGHT.len() - 1),
            SKIP => self.how.skips_empty = !self.how.skips_empty,
            TURN => self.how.turned = !self.how.turned,
            LINKS if self.can_link => self.done(What::Links.into(), window, cx),
            _ => {
                if let Some((what, ..)) = ways().find(|(.., letter)| *letter == key) {
                    self.how.what = *what;
                } else if let Some((math, ..)) = MATH.iter().find(|(.., letter)| *letter == key) {
                    self.how.math = *math;
                } else {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// A line to choose, with the letter that chooses it too.
fn choice(
    id: &'static str,
    letter: &'static str,
    is_on: bool,
    is_one: bool,
    p: Palette,
    cx: &App,
) -> Stateful<Div> {
    let mark = div()
        .flex_none()
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(if is_on { p.accent } else { p.muted })
        .map(|mark| match is_one {
            true => mark.rounded_full(),
            false => mark.rounded(px(3.)),
        })
        .when(is_on && is_one, |mark| {
            mark.child(div().size(px(8.)).rounded_full().bg(p.accent))
        })
        .when(is_on && !is_one, |mark| {
            mark.bg(p.accent)
                .child(icon(regular::CHECKMARK, px(12.), white()))
        });
    div()
        .id(id)
        .role(match is_one {
            true => Role::RadioButton,
            false => Role::CheckBox,
        })
        .aria_label(tr(id))
        .aria_toggled(is_on.into())
        .h(px(26.))
        .px(metrics::S6)
        .rounded(metrics::RADIUS)
        .flex()
        .items_center()
        .gap(metrics::S8)
        .cursor_pointer()
        .hover(|line| line.bg(p.hover))
        .child(mark)
        .child(div().flex_1().child(tr(id)))
        .child(label(letter.to_uppercase().into(), p, cx))
}

impl Focusable for PasteBox {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PasteBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let column = |ways: &[(What, &'static str, &'static str)], cx: &mut Context<Self>| {
            let ways = ways.iter().map(|(what, id, letter)| {
                let what = *what;
                choice(id, letter, self.how.what == what, true, p, cx).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.how.what = what;
                        cx.notify();
                    },
                ))
            });
            div().flex_1().flex().flex_col().children(ways)
        };
        let ways = div()
            .flex()
            .gap(metrics::S12)
            .child(column(&LEFT, cx))
            .child(column(&RIGHT, cx));
        let math = MATH.iter().map(|(math, id, _)| {
            let math = *math;
            chip(*id, tr(id), self.how.math == math, p, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.how.math = math;
                    cx.notify();
                },
            ))
        });
        let math = div()
            .flex()
            .flex_col()
            .gap(metrics::S4)
            .child(label(tr("paste-math"), p, cx))
            .child(div().flex().gap(metrics::S4).children(math));
        let skip = choice("paste-skip", SKIP, self.how.skips_empty, false, p, cx);
        let skip = skip.on_click(cx.listener(|this, _, _, cx| {
            this.how.skips_empty = !this.how.skips_empty;
            cx.notify();
        }));
        let turn = choice("paste-turn", TURN, self.how.turned, false, p, cx);
        let turn = turn.on_click(cx.listener(|this, _, _, cx| {
            this.how.turned = !this.how.turned;
            cx.notify();
        }));
        let title = tr("paste-special").trim_end_matches('…').to_owned();
        surface("paste-box", title.into(), 620., p, cx)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(ways)
            .child(math)
            .child(
                div()
                    .flex()
                    .gap(metrics::S12)
                    .child(skip.flex_1())
                    .child(turn.flex_1()),
            )
            .child(
                div()
                    .flex()
                    .gap(metrics::S8)
                    .when(self.can_link, |row| {
                        row.child(
                            button("paste-box-links", p, cx)
                                .label_text(tr("paste-links"), cx)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.done(What::Links.into(), window, cx);
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        button("paste-box-cancel", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let view = this.view.clone();
                                window.defer(cx, move |window, cx| {
                                    let _ =
                                        view.update(cx, |view, cx| view.close_popup(window, cx));
                                });
                            })),
                    )
                    .child(
                        primary_button("paste-box-done", p, cx)
                            .label_text(tr("paste"), cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.done(this.how, window, cx);
                            })),
                    ),
            )
    }
}

/// Cells that another program copied, with a tab between each two.
pub(super) fn clip_of(text: &str, habits: Habits) -> Clip {
    let rows = rows_of(text.trim_end_matches(['\n', '\r'])).into_iter();
    let cell = |cell: String| {
        let input = typed::read(&cell, habits);
        sheet_core::Copied {
            value: input.clone(),
            input,
            look: None,
        }
    };
    let rows = rows.map(|row| row.into_iter().map(cell).collect());
    Clip::new(rows.collect(), Vec::new())
}

fn rows_of(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![vec![String::new()]];
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let cell = rows
            .last_mut()
            .and_then(|row| row.last_mut())
            .expect("there is one");
        match c {
            '"' if cell.is_empty() && is_quoted(chars.clone()) => {
                while let Some(c) = chars.next() {
                    if c != '"' {
                        cell.push(c);
                    } else if chars.peek() == Some(&'"') {
                        chars.next();
                        cell.push('"');
                    } else {
                        break;
                    }
                }
            }
            '\t' => rows.last_mut().expect("there is one").push(String::new()),
            '\r' => {}
            '\n' => rows.push(vec![String::new()]),
            c => cell.push(c),
        }
    }
    rows
}

/// A cell in quotes ends with its last one, before a tab or a new line.
fn is_quoted(mut chars: std::iter::Peekable<std::str::Chars<'_>>) -> bool {
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        match chars.peek() {
            Some('"') => drop(chars.next()),
            None | Some('\t' | '\n' | '\r') => return true,
            Some(_) => return false,
        }
    }
    false
}

/// The rows and the columns of cells that can be copied together: each of these rows with each of
/// these columns.
fn lines_of(areas: &[Cells]) -> Option<(Vec<u32>, Vec<u32>)> {
    let mut bands: BTreeMap<(u32, u32), BTreeSet<u32>> = BTreeMap::new();
    for cells in areas {
        let columns = bands.entry((cells.row, cells.last_row)).or_default();
        columns.extend(cells.column..=cells.last_column);
    }
    let columns = bands.values().next()?.clone();
    let mut rows = Vec::new();
    for ((first, last), these) in &bands {
        if *these != columns || rows.last().is_some_and(|before| before >= first) {
            return None;
        }
        rows.extend(*first..=*last);
    }
    Some((rows, columns.into_iter().collect()))
}
