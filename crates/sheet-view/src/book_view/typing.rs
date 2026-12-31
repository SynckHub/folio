//! Writing in a cell, which one does in the bar above the page: the
//! references of a formula in colours, taken with a click or an arrow, and
//! help with functions and names.
use std::{borrow::Cow, ops::Range};

use fluent_bundle::FluentArgs;
use folio_editor::{Editor, EditorEvent, Selection, SourceStyle};
use folio_format::{
    Evaluation,
    commands::{InlineStyle, Selection as Selected, toggle_inline},
};
use gpui_kit::{component::Disableable as _, prelude::*, *};
use sheet_core::{Filling, Id, Part, Piece, Way, part, pieces, quote, unquote};
use sheet_format::{Area, Attribute, Cells, Emphasis, Input, cell_name, read_typed};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::icon,
};

use super::{
    BookView,
    functions::{HELP, Help, help},
    select::between,
    text::{Key, bare_editor},
};
use crate::{
    Look,
    commands::Command,
    l10n::{tr, tr_args},
    paint::Outline,
    shape::Sort,
    typed::{self, Habits},
};

/// For the references of a formula, in their order.
const COLORS: [(u32, u32); 7] = [
    (0x1f6fe5, 0x6ca8ff),
    (0xc0392b, 0xff8a7a),
    (0x7d3cb5, 0xc59bff),
    (0x1e8449, 0x6fd08c),
    (0xb9770e, 0xf0b45a),
    (0xb03a75, 0xff94c8),
    (0x148f97, 0x6cd6dd),
];
const SHOWN_SUGGESTIONS: usize = 9;
/// How wide the name of the place is in the bar.
const PLACE: Pixels = px(168.);
const BAR_LINE: Pixels = px(20.);

/// A reference that is being taken from the page.
struct Pick {
    range: Range<usize>,
    id: Id,
    anchor: (u32, u32),
    head: (u32, u32),
}

/// What was typed with the rest of an entry of its column.
struct Completed {
    text: String,
    entry: String,
}

pub(super) struct Typing {
    pub at: (Id, u32, u32),
    pub editor: Entity<Editor>,
    original: String,
    /// Arrows move the caret and not the selection.
    pub is_editing: bool,
    pick: Option<Pick>,
    chosen: usize,
    /// The person moved in the list, so Enter takes from it.
    has_chosen: bool,
    is_list_closed: bool,
    /// The text before the last key, and the entry of the column that was put after it.
    written: String,
    completed: Option<Completed>,
    /// Words in it were dictated.
    pub is_spoken: bool,
    _edited: Subscription,
}

impl Typing {
    pub fn is_formula(&self, cx: &App) -> bool {
        self.text(cx).starts_with('=')
    }

    pub fn text(&self, cx: &App) -> String {
        self.editor.read(cx).snapshot().text()
    }

    /// What goes in the cell: `madrid` is `Madrid` if that is what was taken of the column.
    fn result(&self, cx: &App) -> String {
        let text = self.text(cx);
        match &self.completed {
            Some(completed) if completed.text == text => completed.entry.clone(),
            _ if self.is_spoken => typed::spoken(&text).unwrap_or(text),
            _ => text,
        }
    }

    pub fn is_original(&self, text: &str) -> bool {
        text == self.original
    }

    fn caret(&self, cx: &App) -> usize {
        let selections = self.editor.read(cx).selections();
        selections.first().map_or(0, |selection| selection.head)
    }
}

/// Cells that a formula names, and where in its text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Named {
    pub range: Range<usize>,
    pub id: Id,
    pub cells: Cells,
    pub color: usize,
}

/// Something that can complete what is being written.
struct Suggestion {
    label: SharedString,
    about: SharedString,
    glyph: &'static str,
    /// It takes the place of this part of the text.
    range: Range<usize>,
    insert: String,
}

/// The function that the caret is inside of, and which argument it is at.
fn call_at(text: &str, caret: usize) -> Option<(String, usize)> {
    let mut calls: Vec<(String, usize)> = Vec::new();
    let mut word = String::new();
    let mut quoted = None;
    let mut braces = 0;
    for c in text[..caret].chars() {
        if let Some(quote) = quoted {
            if c == quote {
                quoted = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quoted = Some(c),
            '(' => calls.push((std::mem::take(&mut word), 0)),
            ')' => {
                calls.pop();
            }
            '{' | '[' => braces += 1,
            '}' | ']' => braces -= 1,
            ',' if braces == 0 => {
                if let Some((_, argument)) = calls.last_mut() {
                    *argument += 1;
                }
            }
            _ => {}
        }
        if c.is_alphanumeric() || c == '.' || c == '_' {
            word.push(c);
        } else {
            word.clear();
        }
    }
    calls.into_iter().rev().find(|(name, _)| !name.is_empty())
}

/// Whether a reference can stand at the caret.
fn takes_reference(text: &str, caret: usize) -> bool {
    text.starts_with(['=', '+', '-'])
        && text[..caret].trim_end().ends_with([
            '=', '(', ',', '+', '-', '*', '/', '^', '&', '<', '>', ':', ';', '{',
        ])
}

/// The word before the caret, which a suggestion takes the place of.
fn word_before(text: &str, caret: usize) -> Range<usize> {
    let start = text[..caret]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '.'))
        .last()
        .map_or(caret, |(at, _)| at);
    start..caret
}

/// The letters before the caret, if they can be the start of the name of a function.
fn begun_name(text: &str, caret: usize) -> Option<Range<usize>> {
    let word = word_before(text, caret);
    let is_name = !word.is_empty() && text[word.clone()].chars().all(char::is_alphabetic);
    (is_name && text.starts_with('=')).then_some(word)
}

impl BookView {
    /// Opens a cell to write in it, in the bar above the page, with this text or
    /// with what it has.
    pub(crate) fn type_in(
        &mut self,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_cell(text, false, window, cx);
    }

    pub(super) fn open_cell(
        &mut self,
        text: Option<&str>,
        is_spoken: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, row, column)) = self.active() else {
            return;
        };
        if let Some(fixed) = &self.fixed {
            self.notice = Some(fixed.why.clone());
            cx.notify();
            return;
        }
        if self.is_words(id) {
            if text.is_some() && self.is_note(id) {
                self.notice = Some(tr("note-press-enter"));
                cx.notify();
                return;
            }
            self.write_in(Key::Section(id), window, cx);
            if let (Some(text), Some(editor)) = (text, self.focused_text(window, cx)) {
                editor.update(cx, |editor, cx| editor.insert(text, window, cx));
            }
            return;
        }
        if self.is_charts(id) || self.is_buttons(id) {
            return;
        }
        if self.sort_of(id) == Some(Sort::Report) {
            self.notice = Some(tr("report-read-only"));
            cx.notify();
            return;
        }
        if self.book.trial(id, row, column).is_some() {
            self.notice = Some(tr("vary-read-only"));
            cx.notify();
            return;
        }
        let original = self.text_to_edit(id, row, column);
        let text = text.unwrap_or(&original).to_owned();
        let is_editing = text == original;
        let editor = cx.new(|cx| {
            let mut editor = bare_editor(&text, cx);
            editor.set_accessible_names(tr("cell-text"), tr("cell-text"));
            editor.set_selections(vec![Selection::caret(text.len())], window, cx);
            editor
        });
        let edited = cx.subscribe_in(&editor, window, |view, _, event, window, cx| {
            if let Some(typing) = &mut view.typing {
                if matches!(event, EditorEvent::Edited { .. }) {
                    typing.pick = None;
                    typing.chosen = 0;
                    typing.has_chosen = false;
                    typing.is_list_closed = false;
                    view.color_references(cx);
                    view.complete(window, cx);
                }
                cx.notify();
            }
        });
        editor.focus_handle(cx).focus(window, cx);
        self.typing = Some(Typing {
            at: (id, row, column),
            editor,
            original,
            is_editing,
            pick: None,
            chosen: 0,
            has_chosen: false,
            is_list_closed: false,
            written: String::new(),
            completed: None,
            is_spoken,
            _edited: edited,
        });
        self.complete(window, cx);
        self.pane.reveal = true;
        self.color_references(cx);
        cx.notify();
    }

    /// Puts the rest of the one entry of the column that starts with what was typed after it,
    /// selected, so that the next key takes its place.
    fn complete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = &mut self.typing else {
            return;
        };
        let text = typing.text(cx);
        if typing
            .completed
            .as_ref()
            .is_some_and(|completed| completed.text == text)
        {
            return;
        }
        typing.completed = None;
        let before = std::mem::replace(&mut typing.written, text.clone());
        let is_composing = typing.editor.read(cx).marked().is_some();
        if typing.is_editing
            || typing.is_spoken
            || is_composing
            || text.len() <= before.len()
            || typing.caret(cx) != text.len()
            || !text.contains(char::is_alphabetic)
            || text.starts_with(['=', '+', '-', '\''])
        {
            return;
        }
        let (at, editor) = (typing.at, typing.editor.clone());
        let Some((entry, rest)) = self.entry_beside(at, &text) else {
            return;
        };
        let whole = text.clone() + &rest;
        self.typing.as_mut().expect("it was there").completed = Some(Completed {
            text: whole.clone(),
            entry,
        });
        editor.update(cx, |editor, cx| {
            editor.replace_source_range(text.len()..text.len(), &rest, window, cx);
            let rest = Selection {
                anchor: text.len(),
                head: whole.len(),
            };
            editor.set_selections(vec![rest], window, cx);
        });
    }

    /// The only text that starts so among the cells that are filled right above and below, and
    /// what comes after its start.
    fn entry_beside(
        &self,
        (id, row, column): (Id, u32, u32),
        start: &str,
    ) -> Option<(String, String)> {
        const FAR: usize = 5000;
        if self.book.choices(id, row, column).is_some() {
            return None;
        }
        let first = 1 + u32::from(self.sort_of(id) == Some(Sort::Table));
        let is_filled = |row: &u32| self.book.is_filled(id, *row, column);
        let above = (first..row).rev().take_while(is_filled).take(FAR);
        let below = (row + 1..).take_while(is_filled).take(FAR);
        let (letters, lower) = (start.chars().count(), start.to_lowercase());
        let mut found: Option<(String, String)> = None;
        for row in above.chain(below) {
            let input = self.book.input(id, row, column);
            let Some(entry) = input.as_text() else {
                continue;
            };
            let end = entry
                .char_indices()
                .nth(letters)
                .map_or(entry.len(), |(at, _)| at);
            if entry[..end].to_lowercase() != lower
                || found.as_ref().is_some_and(|(same, _)| same == entry)
            {
                continue;
            }
            if found.is_some() || end == entry.len() || entry.contains('\n') {
                return None;
            }
            found = Some((entry.to_owned(), entry[end..].to_owned()));
        }
        let is_text = |entry: &str| {
            let read = typed::read(entry, Habits::of(&self.book));
            matches!(read, Input::Text(_))
        };
        found.filter(|(entry, _)| is_text(entry))
    }

    pub(crate) fn text_to_edit(&self, id: Id, row: u32, column: u32) -> String {
        if self.is_words(id) || self.is_charts(id) || self.is_buttons(id) {
            return String::new();
        }
        if self.sort_of(id) == Some(Sort::Table)
            && row > 1
            && let Some(formula) = self.book.column_formula(id, column)
        {
            let formula = typed::as_typed(formula.trim_start_matches('='), self.book.numbers());
            return format!("={formula}");
        }
        typed::text_to_edit(&self.book, (id, row, column))
    }

    pub fn is_typing(&self) -> bool {
        self.typing.is_some()
    }

    /// What the bar above the page shows: what the selected cell has, and
    /// nothing while the caret is in a text.
    pub(crate) fn bar_text(&self, window: &Window, cx: &App) -> String {
        if let Some(typing) = &self.typing {
            return typing.text(cx);
        }
        if self.focused_text(window, cx).is_some() {
            return String::new();
        }
        self.active()
            .map(|(id, row, column)| self.text_to_edit(id, row, column))
            .unwrap_or_default()
    }

    /// Where the number in a cell of a sensitivity table comes from.
    pub(crate) fn trial_text(&self) -> Option<SharedString> {
        let (id, row, column) = self.active()?;
        let trial = self.book.trial(id, row, column)?;
        let mut args = FluentArgs::new();
        args.set("formula", trial.formula);
        let mut inputs = trial.inputs.into_iter();
        let (cell, value) = inputs.next()?;
        args.set("cell", cell);
        args.set("value", value);
        let Some((other, second)) = inputs.next() else {
            return Some(tr_args("vary-one", &args));
        };
        args.set("other", other);
        args.set("second", second);
        Some(tr_args("vary-two", &args))
    }

    fn color_references(&mut self, cx: &mut Context<Self>) {
        let Some(typing) = &self.typing else {
            return;
        };
        let text = typing.text(cx);
        let id = typing.at.0;
        let named = self.named_cells(&text, id, typing.at.1);
        let dark = Palette::interface(cx).dark;
        let styles: Vec<_> = named
            .into_iter()
            .map(|named| {
                let style = SourceStyle {
                    color: Some(color(named.color, dark)),
                    ..SourceStyle::default()
                };
                (named.range, style)
            })
            .collect();
        let length = text.len();
        self.typing
            .as_ref()
            .expect("it was there")
            .editor
            .update(cx, |editor, cx| {
                editor.update_styles(0..usize::MAX, length, styles, cx);
            });
    }

    /// The cells that a formula written in a section names.
    pub(super) fn named_cells(&self, text: &str, id: Id, row: u32) -> Vec<Named> {
        let Some(formula) = text.strip_prefix('=') else {
            return Vec::new();
        };
        let doc = self.book.doc();
        let find = |name: Option<&str>| match name {
            Some(name) => doc.named(&unquote(name)).map(|section| section.id),
            None => Some(id),
        };
        let mut named: Vec<Named> = Vec::new();
        let mut at = 1;
        for piece in pieces(formula) {
            let written = piece.to_string();
            let range = at..at + written.len();
            at = range.end;
            if text.get(range.clone()) != Some(&*written) {
                break;
            }
            let found = match piece {
                Piece::Reference { sheet, cells } => find(sheet).and_then(|of| {
                    let cells = match Area::parse(&cells.replace('$', ""))? {
                        // Also those to come.
                        Area::Cells(cells) if self.sort_of(of) == Some(Sort::Grid) => cells,
                        area => self.area_cells(of, area)?,
                    };
                    Some((of, cells))
                }),
                Piece::Column { table, inside } => find(table).and_then(|of| {
                    let section = self.book.section(of).ok()?;
                    let (rows, columns) = section.size();
                    let column = |name: &str| {
                        let index = section
                            .columns()
                            .iter()
                            .position(|column| column.name.eq_ignore_ascii_case(name))?;
                        Some(index as u32 + 1)
                    };
                    let span = |first: u32, last: u32, from: u32, to: u32| Cells {
                        row: from,
                        column: first.min(last),
                        last_row: to.max(from),
                        last_column: first.max(last),
                    };
                    let cells = match part(inside)? {
                        Part::Records => span(1, columns, 2, rows),
                        Part::All => span(1, columns, 1, rows),
                        Part::Headings => span(1, columns, 1, 1),
                        Part::Column(name) => {
                            let column = column(&name)?;
                            span(column, column, 2, rows)
                        }
                        Part::Columns(first, last) => {
                            span(column(&first)?, column(&last)?, 2, rows)
                        }
                        Part::ThisRecord(name) => {
                            let column = column(&name)?;
                            span(column, column, row, row)
                        }
                    };
                    Some((of, cells))
                }),
                Piece::Name(name) => self.name_cells(id, name),
                Piece::NameOf(section, name) => {
                    find(Some(section)).and_then(|of| self.name_cells(of, name))
                }
                Piece::Other(_) | Piece::Function(_) => None,
            };
            if let Some((of, cells)) = found {
                let same = named.iter().find(|n| (n.id, n.cells) == (of, cells));
                let next = named.iter().map(|n| n.color + 1).max().unwrap_or(0);
                named.push(Named {
                    range,
                    id: of,
                    cells,
                    color: same.map_or(next, |same| same.color),
                });
            }
        }
        named
    }

    /// The cells that have a name in a section.
    pub(crate) fn name_cells(&self, id: Id, name: &str) -> Option<(Id, Cells)> {
        let names = self.book.names(id);
        let (_, formula) = names.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))?;
        let formula = formula.trim_start_matches('=');
        let (section, cells) = match formula.rsplit_once('!') {
            Some((section, cells)) => (self.book.doc().named(&unquote(section))?.id, cells),
            None => (id, formula),
        };
        let area = Area::parse(&cells.replace('$', ""))?;
        Some((section, self.area_cells(section, area)?))
    }

    /// What a formula reads, or what was copied, drawn around its cells.
    pub(super) fn outlines(&self, id: Id, cx: &App) -> Vec<Outline> {
        let dark = Palette::interface(cx).dark;
        let mut outlines = Vec::new();
        if let Some(typing) = &self.typing {
            let named = self.named_cells(&typing.text(cx), typing.at.0, typing.at.1);
            for named in named.into_iter().filter(|named| named.id == id) {
                outlines.push(Outline {
                    cells: named.cells,
                    color: color(named.color, dark),
                    filled: true,
                    dashed: false,
                });
            }
            return outlines;
        }
        outlines.extend(self.chart_outlines(id, cx));
        if self.traced
            && let Some(place) = self.active()
        {
            for (of, cells) in self.book.read_by(place) {
                if of == id {
                    outlines.push(Outline {
                        cells,
                        color: color(0, dark),
                        filled: true,
                        dashed: false,
                    });
                }
            }
            for (of, row, column) in self.book.readers(place.0, Cells::cell(place.1, place.2)) {
                if of == id {
                    outlines.push(Outline {
                        cells: Cells::cell(row, column),
                        color: color(3, dark),
                        filled: true,
                        dashed: true,
                    });
                }
            }
        }
        if let Some(copied) = cx
            .try_global::<super::paste::CopiedCells>()
            .and_then(|copied| copied.0.as_ref())
            && copied.focus == self.focus
            && let Some((of, cells)) = copied.clip.from
            && of == id
        {
            outlines.push(Outline {
                cells,
                color: crate::paint::p_accent(Palette::interface(cx)),
                filled: false,
                dashed: true,
            });
        }
        outlines.extend(self.drag_outline(id, cx));
        outlines
    }

    // Taking references from the page ---------------------------------------

    /// How the written formula names cells of a section.
    fn reference_to(&self, id: Id, cells: Cells) -> Option<String> {
        let typing = self.typing.as_ref()?;
        let section = self.book.section(id).ok()?;
        let (rows, _) = section.size();
        let is_same = typing.at.0 == id;
        if !section.columns().is_empty() {
            let column = |column: u32| {
                let column = section.columns().get(column as usize - 1)?;
                Some(bracketed(&column.name))
            };
            let name = section
                .columns()
                .get(cells.column as usize - 1)?
                .name
                .clone();
            let single = cells.column == cells.last_column;
            let table = if is_same {
                String::new()
            } else {
                quote(&section.name)
            };
            // All records, or the one where the formula is.
            if cells.row <= 2 && cells.last_row >= rows {
                return Some(match single {
                    true => format!("{table}[{}]", bracketed(&name)),
                    false => format!(
                        "{table}[[{}]:[{}]]",
                        column(cells.column)?,
                        column(cells.last_column)?
                    ),
                });
            }
            if is_same && single && cells.row == cells.last_row {
                return Some(format!("[@{}]", bracketed(&name)));
            }
        }
        let text = if self.is_one(id, cells) {
            cell_name(cells.row, cells.column)
        } else {
            format!(
                "{}:{}",
                cell_name(cells.row, cells.column),
                cell_name(cells.last_row, cells.last_column)
            )
        };
        Some(match is_same {
            true => text,
            false => format!("{}!{text}", quote(&section.name)),
        })
    }

    /// Whether a click on cells names them in the formula being written.
    pub(super) fn can_pick(&self, cx: &App) -> bool {
        self.typing.as_ref().is_some_and(|typing| {
            let caret = typing.caret(cx);
            match &typing.pick {
                Some(pick) if pick.range.end == caret => true,
                _ => takes_reference(&typing.text(cx), caret),
            }
        })
    }

    /// The cell that the formula being written took last.
    pub(super) fn picked(&self) -> Option<(Id, (u32, u32))> {
        let pick = self.typing.as_ref()?.pick.as_ref()?;
        Some((pick.id, pick.head))
    }

    pub(super) fn pick(
        &mut self,
        id: Id,
        anchor: (u32, u32),
        head: (u32, u32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cells = match self.pane.shapes.get(&id) {
            Some(shape) => shape.whole(between(anchor, head)),
            None => between(anchor, head),
        };
        let Some(text) = self.reference_to(id, cells) else {
            return;
        };
        let Some(typing) = &mut self.typing else {
            return;
        };
        let caret = {
            let selections = typing.editor.read(cx).selections();
            selections.first().map_or(0, |selection| selection.head)
        };
        let range = match &typing.pick {
            Some(pick) if pick.range.end == caret => pick.range.clone(),
            _ => caret..caret,
        };
        let end = range.start + text.len();
        let editor = typing.editor.clone();
        editor.update(cx, |editor, cx| {
            editor.replace_source_range(range.clone(), &text, window, cx);
            editor.set_selections(vec![Selection::caret(end)], window, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        // The edit is told right after this, and would forget the pick.
        let start = range.start;
        cx.defer_in(window, move |view, _, cx| {
            if let Some(typing) = &mut view.typing {
                typing.pick = Some(Pick {
                    range: start..end,
                    id,
                    anchor,
                    head,
                });
                typing.is_list_closed = true;
            }
            cx.notify();
        });
    }

    /// An arrow takes the cell beside the last one.
    fn pick_step(
        &mut self,
        way: Way,
        jump: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_pick(cx) {
            return false;
        }
        let Some(typing) = &self.typing else {
            return false;
        };
        let (id, anchor, head) = match &typing.pick {
            Some(pick) => (pick.id, pick.anchor, pick.head),
            None => {
                let here = (typing.at.1, typing.at.2);
                (typing.at.0, here, here)
            }
        };
        let Some(shape) = self.shape(id, window) else {
            return false;
        };
        let to = match self.from(&shape, head, way, jump) {
            // No formula reads the place for a new record.
            to if shape.sort != Sort::Grid && to.0 > shape.real.0 => head,
            to => to,
        };
        let anchor = if extend { anchor } else { to };
        self.pick(id, anchor, to, window, cx);
        // When it is known what was picked.
        cx.defer_in(window, |view, _, cx| {
            view.pane.reveal = true;
            cx.notify();
        });
        true
    }

    // Finishing ----------------------------------------------------------------

    /// Puts what was written in its cell and goes back to it. Without it being
    /// right, one goes on.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.typing.as_ref().map(|typing| typing.at.0) else {
            return true;
        };
        if !self.settle(window, cx) {
            return false;
        }
        // It may have been written from another tab.
        if let Some((tab, _)) = self.book.doc().place(id)
            && tab != self.tab
        {
            self.show_tab(tab, window, cx);
        }
        self.focus_view(window, cx);
        true
    }

    /// Puts what was written in its cell, and stays where one is.
    pub(super) fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(typing) = self.typing.take() else {
            return true;
        };
        let text = typing.result(cx);
        let (id, row, column) = typing.at;
        if text != typing.original {
            let input = self.read_typed(id, row, column, &text);
            let was = self.record_name(id, row, column);
            let done = self.edit("step-typing", cx, |book| {
                write_cell(book, id, row, column, input)
            });
            if done.is_none() {
                typing.editor.focus_handle(cx).focus(window, cx);
                self.typing = Some(typing);
                cx.notify();
                return false;
            }
            if let Some(was) = was {
                self.offer_rename(typing.at, was, window, cx);
            }
        }
        cx.notify();
        true
    }

    /// Puts what was written in all selected cells.
    fn commit_everywhere(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = &self.typing else {
            return;
        };
        let text = typing.result(cx);
        let (id, row, column) = typing.at;
        let areas = self.selected_cells();
        if self.sort_of(id) != Some(Sort::Grid) {
            self.commit(window, cx);
            return;
        }
        let input = self.read_typed(id, row, column, &text);
        let typing = self.typing.take();
        let done = self.edit("step-typing", cx, |book| {
            write_cell(book, id, row, column, input)?;
            for cells in &areas {
                book.fill(id, Cells::cell(row, column), *cells, Filling::Usual)?;
            }
            Ok(())
        });
        if done.is_none() {
            self.typing = typing;
        } else {
            self.focus_view(window, cx);
        }
        cx.notify();
    }

    /// What was typed, and the marks around it.
    pub(super) fn read_typed(
        &self,
        id: Id,
        row: u32,
        column: u32,
        text: &str,
    ) -> (Input, Emphasis) {
        let look = self.book.look(id, row, column);
        let habits = Habits::of(&self.book);
        let has_marks = matches!(self.book.input(id, row, column), Input::Marked(_));
        let is_text = look.get(Attribute::Format) == Some("@");
        read_typed(text, has_marks, &|text| {
            let input = Self::read_value(&look, text, habits);
            let is_name = |word: &str| {
                let names = self.book.names(id);
                !word.is_empty()
                    && names
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case(word))
            };
            match input {
                Input::Text(_) if !is_text => {
                    let text = typed::in_file(text, habits.numbers);
                    typed::with_name(&text, &is_name).unwrap_or(input)
                }
                input => input,
            }
        })
    }

    fn read_value(look: &sheet_format::Look, text: &str, habits: Habits) -> Input {
        let input = if look.get(Attribute::Format) == Some("@") && !text.starts_with('=') {
            Input::Text(text.into())
        } else {
            typed::read(text, habits)
        };
        match input {
            // 5 in a cell of percentages is 5%.
            Input::Number(number, None)
                if look.get(Attribute::Format).is_some_and(|f| f.contains('%'))
                    || look.kind() == sheet_format::Kind::Percent =>
            {
                let percent = format!("{number}e-2").parse().unwrap_or(number / 100.);
                Input::Number(percent, None)
            }
            input => input,
        }
    }

    pub fn cancel_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = self.typing.take() else {
            return;
        };
        if let Some((tab, _)) = self.book.doc().place(typing.at.0) {
            self.show_tab(tab, window, cx);
        }
        self.focus_view(window, cx);
        // The arrows may have gone far from it.
        self.pane.reveal = true;
        self.notice = None;
        cx.notify();
    }

    // The keys while one writes ----------------------------------------------

    pub(super) fn type_enter(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.as_ref().is_some_and(|typing| typing.has_chosen)
            && self.take_suggestion(window, cx)
        {
            return;
        }
        let is_spoken = self.typing.as_ref().is_some_and(|typing| typing.is_spoken);
        if self.commit(window, cx) {
            match is_spoken {
                // The next words go to the next cell.
                true => self.advance(true, back, window, cx),
                false => self.enter(back, window, cx),
            }
        }
    }

    pub(super) fn type_tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !back && self.take_suggestion(window, cx) {
            return;
        }
        if self.commit(window, cx) {
            self.advance(false, back, window, cx);
        }
    }

    pub(super) fn type_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_list = !self.suggested(cx).is_empty();
        if let Some(typing) = &mut self.typing
            && has_list
            && typing.has_chosen
        {
            typing.is_list_closed = true;
            typing.has_chosen = false;
            cx.notify();
            return;
        }
        self.cancel_typing(window, cx);
    }

    /// Whether an arrow did something else than moving the caret.
    pub(super) fn type_arrow(
        &mut self,
        way: Way,
        jump: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let count = self.suggested(cx).len();
        let Some(typing) = &mut self.typing else {
            return false;
        };
        if count > 0 && !jump && !extend && matches!(way, Way::Up | Way::Down) {
            typing.chosen = match way {
                Way::Down if !typing.has_chosen => 0,
                Way::Down => (typing.chosen + 1) % count,
                _ => (typing.chosen + count - 1) % count,
            };
            typing.has_chosen = true;
            cx.notify();
            return true;
        }
        let is_editing = typing.is_editing;
        if !is_editing && self.pick_step(way, jump, extend, window, cx) {
            return true;
        }
        if is_editing || extend || self.typing.as_ref().is_some_and(|t| t.is_formula(cx)) {
            return false;
        }
        if self.commit(window, cx) {
            self.step(way, jump, false, window, cx);
        }
        true
    }

    /// F2 changes between moving in the text and moving on the page.
    pub(super) fn type_mode(&mut self, cx: &mut Context<Self>) {
        if let Some(typing) = &mut self.typing {
            typing.is_editing = !typing.is_editing;
            cx.notify();
        }
    }

    /// F4 fixes the column, the row or both of the reference at the caret.
    pub(super) fn type_fixed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = &self.typing else {
            return;
        };
        let (text, caret) = (typing.text(cx), typing.caret(cx));
        let Some((range, new)) = fixed_at(&text, caret) else {
            return;
        };
        let end = range.start + new.len();
        typing.editor.clone().update(cx, |editor, cx| {
            editor.replace_source_range(range, &new, window, cx);
            editor.set_selections(vec![Selection::caret(end)], window, cx);
        });
    }

    /// Writes something where one writes: in a text, in the open cell, or after what the selected
    /// one has.
    pub fn insert_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let editor = match &self.plain {
            Some(plain) => Some(plain.editor.clone()),
            None => self.written_text(window, cx),
        };
        if let Some(editor) = editor {
            return editor.update(cx, |editor, cx| editor.insert(text, window, cx));
        }
        if self.typing.is_none() {
            self.type_in(None, window, cx);
        }
        self.type_text(text, window, cx);
    }

    pub(super) fn type_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(typing) = &self.typing else {
            return;
        };
        typing.editor.clone().update(cx, |editor, cx| {
            let range = editor.selections()[0].range();
            let end = range.start + text.len();
            editor.replace_source_range(range, text, window, cx);
            editor.set_selections(vec![Selection::caret(end)], window, cx);
        });
    }

    /// Puts marks around the selected words of the text that one types.
    pub(super) fn style_typing(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let style = match command {
            Command::Bold => InlineStyle::Bold,
            Command::Italic => InlineStyle::Italic,
            Command::Underline => InlineStyle::Underline,
            Command::Strike => InlineStyle::Strike,
            _ => return false,
        };
        let Some(typing) = &self.typing else {
            return false;
        };
        let text = typing.text(cx);
        let selected = typing.editor.read(cx).selections()[0].range();
        if text.starts_with('=') || selected.is_empty() {
            return false;
        }
        let selected = Selected {
            anchor: selected.start,
            head: selected.end,
        };
        let change = toggle_inline(&folio_format::parse(&text), &[selected], style);
        typing.editor.clone().update(cx, |editor, cx| {
            editor.replace_source_range(0..text.len(), &change.apply(&text), window, cx);
            let selected = change.selections[0];
            let selected = Selection {
                anchor: selected.anchor,
                head: selected.head,
            };
            editor.set_selections(vec![selected], window, cx);
        });
        true
    }

    pub(super) fn type_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_everywhere(window, cx);
    }

    // Suggestions --------------------------------------------------------------

    fn suggested(&self, cx: &App) -> Vec<Suggestion> {
        let Some(typing) = &self.typing else {
            return Vec::new();
        };
        if typing.is_list_closed {
            return Vec::new();
        }
        let (text, caret) = (typing.text(cx), typing.caret(cx));
        let (id, row, column) = typing.at;
        if !text.starts_with('=') {
            // Only what a list allows, or nothing.
            let Some(choices) = self.book.choices(id, row, column) else {
                return Vec::new();
            };
            let typed = text.trim().to_lowercase();
            let all = text == typing.original;
            return choices
                .into_iter()
                .filter(|choice| all || choice.to_lowercase().contains(&typed))
                .take(200)
                .map(|choice| Suggestion {
                    label: choice.clone().into(),
                    about: SharedString::default(),
                    glyph: regular::TEXT_BULLET_LIST,
                    range: 0..text.len(),
                    insert: choice,
                })
                .collect();
        }
        let word = word_before(&text, caret);
        let written = text[word.clone()].to_lowercase();
        let before = text[..word.start].chars().next_back();
        // The columns of a table, after its `[`.
        if let Some(open) = text[..caret].rfind('[')
            && !text[open..caret].contains(']')
        {
            return self.suggested_columns(&text, open, caret, id);
        }
        if written.is_empty() || before == Some('!') || in_quotes(&text[..caret]) {
            return Vec::new();
        }
        let mut found = Vec::new();
        for (name, _) in self.book.names(id) {
            if name.to_lowercase().starts_with(&written) {
                found.push(Suggestion {
                    label: name.clone().into(),
                    about: tr("a-name"),
                    glyph: regular::TAG,
                    range: word.clone(),
                    insert: name,
                });
            }
        }
        let fields = &self.book.documents().fields;
        let mut values = Evaluation::new(fields);
        // After a few letters, also by a word inside: `total` finds `price.total`.
        let is_meant = |name: &str| {
            name.starts_with(&written)
                || written.len() > 2 && name.split('.').any(|word| word.starts_with(&written))
        };
        for (name, field) in fields.of_files().filter(|(name, _)| is_meant(name)) {
            // It is all there.
            if name == written && text[caret..].starts_with('(') {
                return Vec::new();
            }
            if found.len() < 40 {
                let outline = field.outline();
                let end = if outline.is_some() { "(" } else { "" };
                let shown = outline.or_else(|| values.field(name).display().map(Into::into));
                found.push(Suggestion {
                    label: name.to_owned().into(),
                    about: shown.map_or(tr("a-field"), Into::into),
                    glyph: regular::FIELD,
                    range: word.clone(),
                    insert: format!("{name}{end}"),
                });
            }
        }
        for section in self.book.doc().sections() {
            if section.id != id
                && section.name.to_lowercase().starts_with(&written)
                && found.len() < 40
            {
                let (glyph, about, end) = match section.grid() {
                    Some(_) => (regular::TABLE_SIMPLE, tr("a-grid"), "!"),
                    None => (regular::TABLE, tr("a-table"), "["),
                };
                found.push(Suggestion {
                    label: section.name.clone().into(),
                    about,
                    glyph,
                    range: word.clone(),
                    insert: format!("{}{end}", quote(&section.name)),
                });
            }
        }
        let upper = written.to_uppercase();
        let mut functions: Vec<_> = HELP
            .iter()
            .filter(|help| help.name.starts_with(&upper))
            .collect();
        functions.sort_by_key(|help| (*help.name != upper, help.is_old(), help.name.len()));
        for Help { name, about, .. } in functions {
            // All of it is written already.
            if **name == *upper && text[caret..].starts_with('(') {
                return Vec::new();
            }
            found.push(Suggestion {
                label: name.clone().into(),
                about: about.clone().into(),
                glyph: regular::MATH_FORMULA,
                range: word.clone(),
                insert: format!("{name}("),
            });
        }
        found
    }

    /// What a calculation of the fields is given.
    fn help_of_field(&self, name: &str) -> Option<Help> {
        let fields = &self.book.documents().fields;
        let field = fields
            .get(name)
            .filter(|field| !field.inputs().is_empty())?;
        Some(Help {
            name: name.to_owned().into(),
            arguments: field.written_inputs().into(),
            about: field.formula()?.to_owned().into(),
            ..Help::default()
        })
    }

    fn suggested_columns(&self, text: &str, open: usize, caret: usize, id: Id) -> Vec<Suggestion> {
        let table = text[..open].trim_end_matches('[');
        let start = table
            .char_indices()
            .rev()
            .take_while(|(_, c)| c.is_alphanumeric() || matches!(c, '_' | '.' | '\''))
            .last()
            .map_or(table.len(), |(at, _)| at);
        let name = &table[start..];
        let section = match name.is_empty() {
            true => self.book.section(id).ok(),
            false => self.book.doc().named(&unquote(name)),
        };
        let Some(section) = section else {
            return Vec::new();
        };
        let from = open + 1 + usize::from(text[open + 1..caret].starts_with('@'));
        let written = text[from..caret].to_lowercase();
        section
            .columns()
            .iter()
            .filter(|column| column.name.to_lowercase().starts_with(&written))
            .map(|column| Suggestion {
                label: column.name.clone().into(),
                about: tr("a-column"),
                glyph: regular::TABLE_COLUMN_TOP_BOTTOM,
                range: from..caret,
                insert: format!("{}]", bracketed(&column.name)),
            })
            .collect()
    }

    fn take_suggestion(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut found = self.suggested(cx);
        let Some(typing) = &mut self.typing else {
            return false;
        };
        // A whole word that is there needs no help, unless one chose.
        let is_list = !typing.text(cx).starts_with('=');
        if found.is_empty() || (is_list && !typing.has_chosen) {
            return false;
        }
        let taken = found.swap_remove(typing.chosen.min(found.len() - 1));
        let end = taken.range.start + taken.insert.len();
        typing.editor.clone().update(cx, |editor, cx| {
            editor.replace_source_range(taken.range, &taken.insert, window, cx);
            editor.set_selections(vec![Selection::caret(end)], window, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        if is_list && self.commit(window, cx) {
            self.enter(false, window, cx);
        }
        true
    }

    // What is seen -------------------------------------------------------------

    /// The cell that one writes in the bar, with what is written so far. It
    /// covers nothing of the cells beside it.
    pub(super) fn cell_box(&self, cx: &App) -> Option<(Bounds<Pixels>, AnyElement)> {
        let p = Palette::interface(cx);
        let typing = self.typing.as_ref()?;
        let (id, row, column) = typing.at;
        let frame = self.pane.frame.grid(id)?;
        let cell = frame.rect(frame.shape.joined(row, column));
        let size = px(13. * self.zoom);
        let line = (size * 1.32).round();
        let pad = px(5. * self.zoom);
        let bounds = Bounds::new(
            cell.origin - point(px(1.), px(1.)),
            cell.size + gpui_kit::size(px(1.), px(1.)),
        );
        // Not over the cells that stay when it scrolls away.
        let seen = bounds.intersect(&frame.room_of(row, column).dilate(px(1.)));
        if seen.size.width <= px(1.) || seen.size.height <= px(1.) {
            return None;
        }
        let written = div()
            .absolute()
            .left(bounds.left() - seen.left())
            .top(bounds.top() - seen.top())
            .w(bounds.size.width)
            .h(bounds.size.height)
            .overflow_hidden()
            .bg(p.paper)
            .border_2()
            .border_color(crate::paint::p_accent(p))
            .px(pad - px(2.))
            .pt(((cell.size.height - line) / 2.).max(px(2.)) - px(1.))
            .font_family(super::FAMILY)
            .text_size(size)
            .line_height(line)
            .text_color(p.document_ink)
            .whitespace_nowrap()
            .child(self.colored(&typing.text(cx), cx));
        let element = div()
            .id("cell-box")
            .size_full()
            .occlude()
            .overflow_hidden()
            .child(written);
        Some((seen, element.into_any_element()))
    }

    /// The editor with its own keys.
    fn writing(&self, cx: &Context<Self>) -> AnyElement {
        let typing = self.typing.as_ref().expect("someone writes");
        super::input::listen(div().size_full().key_context("CellEditor"), cx)
            .child(typing.editor.clone())
            .into_any_element()
    }

    /// A formula with its references in their colours.
    fn colored(&self, text: &str, cx: &App) -> StyledText {
        let dark = Palette::interface(cx).dark;
        let (id, row) = match (&self.typing, self.active()) {
            (Some(typing), _) => (typing.at.0, typing.at.1),
            (None, Some((id, row, _))) => (id, row),
            (None, None) => return StyledText::new(text.to_owned()),
        };
        let named = self.named_cells(text, id, row);
        let highlights = named.into_iter().map(|named| {
            let style = HighlightStyle {
                color: Some(color(named.color, dark)),
                ..HighlightStyle::default()
            };
            (named.range, style)
        });
        StyledText::new(text.to_owned()).with_highlights(highlights)
    }

    /// Name, `fx` and the contents of the selected cell, above the page. One
    /// writes here, in as many lines as one likes to see.
    pub(super) fn formula_bar(
        &self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_text = self.focused_text(window, cx).is_some();
        let place = match is_text && self.focused_words(window, cx).is_none() {
            true => tr("text"),
            false => self.place_label(),
        };
        let writes = self.typing.is_some();
        let lines = self.bar_lines(window, cx);
        let small = |id: &'static str, glyph, ink: Hsla, label: SharedString| {
            shell::widgets::button(id, p, cx)
                .size(metrics::control_small(cx))
                .p(Pixels::ZERO)
                .accessibility_label(label.clone())
                .tooltip(label)
                .child(icon(glyph, metrics::ICON, ink))
        };
        // They have their place also when nobody writes, so that the text stays where it is.
        let sign = |family: CommandFamily| match writes {
            true => family.color(p),
            false => p.muted.opacity(0.5),
        };
        let functions = Command::InsertFunction;
        let contents = if writes {
            self.writing(cx)
        } else if is_text {
            div().into_any_element()
        } else {
            self.written(p, window, cx)
        };
        let expand = Command::ExpandFormulaBar;
        div()
            .id("formula-bar")
            .relative()
            .flex_none()
            .flex()
            .items_start()
            .gap(metrics::S6)
            .mx(metrics::S8)
            .px(metrics::S6)
            .py(px(3.))
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .id("place")
                    .test_support()
                    .flex_none()
                    .w(PLACE)
                    .h(metrics::control_small(cx))
                    .flex()
                    .items_center()
                    .px(metrics::S8)
                    .rounded(metrics::RADIUS)
                    .hover(|place| place.bg(p.hover))
                    .text_color(p.ink)
                    .tooltip(|_, cx| cx.new(|cx| shell::widgets::tooltip(tr("go-to"), cx)).into())
                    .child(div().truncate().child(place))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(super::BookEvent::GoTo))),
            )
            .child(div().w(px(1.)).h(metrics::control_small(cx)).bg(p.border))
            .child(
                small(
                    "cancel-typing",
                    regular::DISMISS,
                    sign(CommandFamily::Red),
                    tr("cancel"),
                )
                .disabled(!writes)
                .on_click(cx.listener(|view, _, window, cx| view.cancel_typing(window, cx))),
            )
            .child(
                small(
                    "commit-typing",
                    regular::CHECKMARK,
                    sign(CommandFamily::Green),
                    tr("done"),
                )
                .disabled(!writes)
                .on_click(cx.listener(|view, _, window, cx| {
                    view.commit(window, cx);
                })),
            )
            .child(
                small(
                    "find-function",
                    regular::MATH_FORMULA,
                    p.muted,
                    functions.label(),
                )
                .tooltip_with_action(functions.label(), &*functions.action(), None)
                .disabled(is_text)
                .on_click(cx.listener(move |view, _, window, cx| view.run(functions, window, cx))),
            )
            .child(
                div()
                    .id("formula")
                    .test_support()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .h(BAR_LINE * f32::from(lines) + px(4.))
                    .min_h(metrics::control_small(cx))
                    .py(px(2.))
                    .text_size(px(13.))
                    .line_height(BAR_LINE)
                    .text_color(p.document_ink)
                    .child(contents),
            )
            .child(
                small(
                    "expand-formula-bar",
                    match lines {
                        1 => regular::CHEVRON_DOWN,
                        _ => regular::CHEVRON_UP,
                    },
                    p.muted,
                    expand.label(),
                )
                .tooltip_with_action(expand.label(), &*expand.action(), None)
                .on_click(cx.listener(move |view, _, window, cx| view.run(expand, window, cx))),
            )
            .child(self.bar_edge(p, cx))
    }

    /// The contents of the selected cell. A click begins to write there.
    fn written(&self, p: Palette, window: &Window, cx: &Context<Self>) -> AnyElement {
        // Each cell is seen from its first line.
        let id = SharedString::from(format!("formula of {:?}", self.active()));
        let field = div().id(id).size_full().overflow_y_scroll();
        if let Some(trial) = self.trial_text() {
            return field.text_color(p.muted).child(trial).into_any_element();
        }
        let text = self.colored(&self.bar_text(window, cx), cx);
        let layout = text.layout().clone();
        field
            .cursor_text()
            .child(text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    let (Ok(at) | Err(at)) = layout.index_for_position(event.position);
                    view.type_in(None, window, cx);
                    if let Some(typing) = &view.typing {
                        typing.editor.clone().update(cx, |editor, cx| {
                            let at = at.min(editor.snapshot().len());
                            editor.set_selections(vec![Selection::caret(at)], window, cx);
                        });
                    }
                }),
            )
            .into_any_element()
    }

    /// How many lines the bar shows, which leaves half of the window to the page.
    fn bar_lines(&self, window: &Window, cx: &App) -> u16 {
        let chosen = match self.bar_drag {
            Some((_, _, lines)) => lines,
            None => cx.global::<Look>().bar_lines,
        };
        let most = window.viewport_size().height * 0.5 / BAR_LINE;
        chosen.clamp(1, (most as u16).max(1))
    }

    /// The lower edge of the bar, which one drags to see more lines.
    fn bar_edge(&self, p: Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        let is_dragged = self.bar_drag.is_some();
        // Also while the pointer is far from the edge.
        let follows = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                if !is_dragged {
                    return;
                }
                window.set_window_cursor_style(CursorStyle::ResizeRow);
                let moved = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moved.update(cx, |view, cx| view.drag_bar(event.position.y, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = view.update(cx, |view, cx| {
                            if let Some((_, _, lines)) = view.bar_drag.take() {
                                cx.emit(super::BookEvent::BarLines(lines));
                                cx.notify();
                            }
                        });
                    }
                });
            },
        );
        div()
            .id("formula-bar-edge")
            .test_support()
            .group("formula-bar-edge")
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::ResizeRow)
            .child(
                div()
                    .w(px(48.))
                    .h(px(3.))
                    .rounded(px(1.5))
                    .when(is_dragged, |grip| grip.bg(p.accent))
                    .group_hover("formula-bar-edge", |grip| grip.bg(p.accent)),
            )
            .child(follows.absolute().size_full())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        view.run(Command::ExpandFormulaBar, window, cx);
                        return;
                    }
                    let lines = view.bar_lines(window, cx);
                    view.bar_drag = Some((event.position.y, lines, lines));
                    cx.notify();
                }),
            )
    }

    fn drag_bar(&mut self, y: Pixels, cx: &mut Context<Self>) {
        if let Some((from, lines, now)) = &mut self.bar_drag {
            let more = ((y - *from) / BAR_LINE).round();
            let most = f32::from(*Look::BAR_LINES.end());
            let to = (f32::from(*lines) + more).clamp(1., most) as u16;
            if *now != to {
                *now = to;
                cx.notify();
            }
        }
    }

    /// `Terms!B2`, a name, or how many cells are selected.
    pub(crate) fn place_label(&self) -> SharedString {
        let Some((id, cells)) = self.range() else {
            return SharedString::default();
        };
        let Ok(section) = self.book.section(id) else {
            return SharedString::default();
        };
        if !section.has_cells() {
            return section.name.clone().into();
        }
        // Joined cells are called by the first one, as in formulas.
        let one = match self.is_one(id, cells) {
            true => Cells::cell(cells.row, cells.column),
            false => cells,
        };
        let name = self.book.names(id).into_iter().find(|(name, _)| {
            self.name_cells(id, name)
                .is_some_and(|(of, named)| of == id && (named == cells || named == one))
        });
        if let Some((name, _)) = name {
            return name.into();
        }
        let area = match self.selected.as_ref().map(super::Selected::area) {
            Some(area @ (Area::Columns { .. } | Area::Rows { .. })) => area.to_string(),
            _ => one.to_string(),
        };
        format!("{} {area}", section.name).into()
    }

    /// Under the sign of the functions in the bar.
    pub(super) fn under_functions(&self, cx: &App) -> Point<Pixels> {
        let left = PLACE + px(1.) + metrics::control_small(cx) * 2. + metrics::S6 * 5.;
        self.pane.frame.card.origin + point(left, px(-4.))
    }

    /// Opens the box with all functions: at the one where the caret is, or at the first one of
    /// the selected cell, or with the word that was begun.
    pub(super) fn find_function(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.bar_text(window, cx);
        let mut words = "";
        let mut name = None;
        if let Some(formula) = text.strip_prefix('=') {
            if let Some(typing) = &self.typing {
                let caret = typing.caret(cx);
                words = begun_name(&text, caret).map_or("", |range| &text[range]);
                name = call_at(&text, caret).map(|(name, _)| name);
            } else {
                name = pieces(formula).into_iter().find_map(|piece| match piece {
                    Piece::Function(name) => Some(name.to_owned()),
                    _ => None,
                });
            }
        }
        let at = name
            .filter(|_| words.is_empty())
            .and_then(|name| help(&name));
        self.show_functions(at, words, window, cx);
    }

    /// Writes the start of a function in the formula, in place of the word that was begun.
    pub(super) fn type_function(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(typing) = &self.typing
            && let Some(begun) = begun_name(&typing.text(cx), typing.caret(cx))
        {
            let begun = Selection {
                anchor: begun.start,
                head: begun.end,
            };
            typing.editor.clone().update(cx, |editor, cx| {
                if editor.selections()[0].range().is_empty() {
                    editor.set_selections(vec![begun], window, cx);
                }
            });
        }
        self.type_text(&format!("{name}("), window, cx);
    }

    /// The list under the bar, and how the function at the caret is written.
    pub(super) fn suggestions(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<(Point<Pixels>, Size<AvailableSpace>, AnyElement)> {
        let p = Palette::interface(cx);
        let typing = self.typing.as_ref()?;
        if self.popup.is_some() {
            return None;
        }
        let found = self.suggested(cx);
        let (text, caret) = (typing.text(cx), typing.caret(cx));
        let call = text
            .starts_with('=')
            .then(|| {
                let text = typed::in_file(&text[..caret], self.book.numbers());
                call_at(&text, text.len())
            })
            .flatten()
            .and_then(|(name, argument)| {
                let help = help(&name).map(Cow::Borrowed);
                let help = help.or_else(|| self.help_of_field(&name).map(Cow::Owned));
                Some((help?, argument))
            });
        if found.is_empty() && call.is_none() {
            return None;
        }
        // Under what one writes.
        let along = metrics::control_small(cx) + metrics::S6 - metrics::S12;
        let at = self.under_functions(cx) + point(along, Pixels::ZERO);
        let first = typing.chosen.saturating_sub(SHOWN_SUGGESTIONS - 1);
        let total = found.len();
        let rows: Vec<_> = found
            .into_iter()
            .enumerate()
            .skip(first)
            .take(SHOWN_SUGGESTIONS)
            .map(|(index, suggestion)| {
                let chosen = index == typing.chosen;
                div()
                    .id(("suggestion", index))
                    .h(px(24.))
                    .px(metrics::S8)
                    .flex()
                    .items_center()
                    .gap(metrics::S8)
                    .rounded(metrics::RADIUS)
                    .when(chosen, |row| row.bg(p.selection))
                    .hover(|row| row.bg(p.hover))
                    .child(icon(suggestion.glyph, metrics::SMALL_ICON, p.muted))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(220.))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(suggestion.label),
                    )
                    .child(
                        div()
                            .min_w(Pixels::ZERO)
                            .truncate()
                            .text_color(p.muted)
                            .child(suggestion.about),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            if let Some(typing) = &mut view.typing {
                                typing.chosen = index;
                                typing.has_chosen = true;
                            }
                            view.take_suggestion(window, cx);
                        }),
                    )
            })
            .collect();
        let more = total.saturating_sub(first + SHOWN_SUGGESTIONS);
        let hint = call.map(|(help, argument)| {
            let (mut arguments, now) = argument_text(&help, argument);
            if self.book.numbers().decimal == ',' {
                arguments = arguments.replace(',', ";").into();
            }
            let bold = HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                color: Some(p.ink),
                ..HighlightStyle::default()
            };
            // A calculation of the fields has no more to say.
            let whole = match help {
                Cow::Borrowed(help) => Some(help),
                Cow::Owned(_) => None,
            };
            div()
                .id("function-hint")
                .test_support()
                .px(metrics::S8)
                .flex()
                .gap(metrics::S12)
                .whitespace_nowrap()
                .when_some(whole, |hint, help| {
                    hint.role(Role::Button)
                        .aria_label(tr("function-how"))
                        .rounded(metrics::RADIUS)
                        .cursor_pointer()
                        .hover(|hint| hint.bg(p.hover))
                        .tooltip(|_, cx| {
                            cx.new(|cx| shell::widgets::tooltip(tr("function-how"), cx))
                                .into()
                        })
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.show_functions(Some(help), "", window, cx);
                        }))
                })
                .child(StyledText::new(arguments).with_highlights(now.map(|now| (now, bold))))
                .child(div().text_color(p.muted).child(help.about.to_string()))
        });
        let has_rows = !rows.is_empty();
        let panel = shell::interaction::floating_surface(p)
            .occlude()
            .when(has_rows, |panel| panel.w(px(440.)))
            .p(metrics::S4)
            .text_size(metrics::text_small(cx))
            .text_color(p.ink)
            .children(rows)
            .when(more > 0, |panel| {
                panel.child(
                    div()
                        .px(metrics::S8)
                        .text_color(p.muted)
                        .child(format!("+{more}")),
                )
            })
            .when(!has_rows, |panel| panel.children(hint));
        let layer =
            deferred(anchored().position(at).snap_to_window().child(panel)).with_priority(1);
        Some((at, window.viewport_size().into(), layer.into_any_element()))
    }
}

/// `rate, periods, …` with the place of one argument.
fn argument_text(help: &Help, argument: usize) -> (SharedString, Option<Range<usize>>) {
    let text = format!("{}({})", help.name, help.arguments);
    let mut ranges = Vec::new();
    let mut at = help.name.len() + 1;
    for part in help.arguments.split(", ") {
        ranges.push(at..at + part.len());
        at += part.len() + 2;
    }
    let repeats = help.arguments.contains('…');
    let now = match ranges.get(argument) {
        Some(range) => Some(range.clone()),
        None if repeats => ranges.last().cloned(),
        None => None,
    };
    (text.into(), now)
}

fn in_quotes(text: &str) -> bool {
    text.matches('"').count() % 2 == 1
}

/// The name of a column between `[ ]`.
fn bracketed(name: &str) -> String {
    let mut text = String::new();
    for c in name.chars() {
        if matches!(c, '[' | ']' | '#' | '@' | '\'') {
            text.push('\'');
        }
        text.push(c);
    }
    text
}

pub(super) fn color(index: usize, dark: bool) -> Hsla {
    let (light, on_dark) = COLORS[index % COLORS.len()];
    rgb(if dark { on_dark } else { light }).into()
}

/// The reference at the caret with the next way to fix it: `B2`, `$B$2`,
/// `B$2`, `$B2`.
fn fixed_at(text: &str, caret: usize) -> Option<(Range<usize>, String)> {
    let formula = text.strip_prefix('=')?;
    let mut at = 1;
    for piece in pieces(formula) {
        let written = piece.to_string();
        let range = at..at + written.len();
        at = range.end;
        let Piece::Reference { cells, .. } = piece else {
            continue;
        };
        if caret < range.start || caret > range.end {
            continue;
        }
        let start = range.end - cells.len();
        let first = cells.split(':').next().unwrap_or(cells);
        let is_fixed = (
            first.starts_with('$'),
            first.trim_start_matches('$').contains('$'),
        );
        let next = match is_fixed {
            (false, false) => (true, true),
            (true, true) => (false, true),
            (false, true) => (true, false),
            (true, false) => (false, false),
        };
        let new: Vec<_> = cells
            .split(':')
            .map(|cell| {
                let plain = cell.replace('$', "");
                let digits = plain
                    .find(|c: char| c.is_ascii_digit())
                    .unwrap_or(plain.len());
                let (letters, number) = plain.split_at(digits);
                let sign = |fixed: bool, text: &str| match fixed && !text.is_empty() {
                    true => format!("${text}"),
                    false => text.to_owned(),
                };
                sign(next.0, letters) + &sign(next.1, number)
            })
            .collect();
        return Some((start..range.end, new.join(":")));
    }
    None
}

/// Writes in a cell as a person expects it: a formula in a table is for the
/// whole column.
pub(super) fn write_cell(
    book: &mut sheet_core::Book,
    id: Id,
    row: u32,
    column: u32,
    typed: (Input, Emphasis),
) -> sheet_core::Result<()> {
    let section = book.section(id)?;
    if let Some(table) = section.table()
        && row > 1
        && let Some(there) = table.columns.get(column as usize - 1)
    {
        let records = table.records;
        let is_calculated = there.is_calculated();
        match &typed.0 {
            Input::Formula(formula) => {
                let has_values = !is_calculated
                    && (2..=records + 1).any(|r| r != row && book.is_filled(id, r, column));
                if has_values {
                    return Err(tr("column-has-values").to_string());
                }
                if row > records + 1 {
                    book.insert_records(id, records + 2, row - records - 1)?;
                }
                return book.set_column_formula(id, column, Some(formula));
            }
            Input::Empty if is_calculated => return book.set_column_formula(id, column, None),
            _ => {}
        }
    }
    book.set_typed(id, row, column, typed)
}

#[cfg(test)]
mod tests {
    use super::{call_at, fixed_at};

    #[test]
    fn the_function_at_the_caret_is_known() {
        let at = |text: &str| call_at(text, text.len());
        assert_eq!(at("=PMT(B1/12,"), Some(("PMT".into(), 1)));
        assert_eq!(at("=IF(SUM(A1,A2)>3,"), Some(("IF".into(), 1)));
        assert_eq!(at("=IF(SUM(A1,"), Some(("SUM".into(), 1)));
        assert_eq!(at("=SUM(A1)"), None);
        assert_eq!(at("=CONCAT(\"a,(\","), Some(("CONCAT".into(), 1)));
        assert_eq!(at("=SUM({1,2},"), Some(("SUM".into(), 1)));
    }

    #[test]
    fn f4_goes_through_the_ways_to_fix_a_reference() {
        let mut text = "=A1+B2".to_owned();
        let mut seen = Vec::new();
        for _ in 0..4 {
            let (range, new) = fixed_at(&text, text.len()).unwrap();
            text.replace_range(range, &new);
            seen.push(text.clone());
        }
        assert_eq!(seen, ["=A1+$B$2", "=A1+B$2", "=A1+$B2", "=A1+B2"]);
        let ranged = "=SUM(Terms!A1:B2)";
        let (range, new) = fixed_at(ranged, ranged.len() - 1).unwrap();
        assert_eq!((&ranged[range], &*new), ("A1:B2", "$A$1:$B$2"));
        assert_eq!(fixed_at("=A1+1", 5), None);
    }
}
