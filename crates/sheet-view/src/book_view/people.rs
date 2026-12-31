//! Where others in a room are in the cells: a frame in their colour, with their name for a
//! moment after they moved.

use std::time::{Duration, Instant};

use gpui_kit::*;
use sheet_core::{Book, BookState, Id};
use sheet_format::{Area, Cells};

use super::{BookView, Selected};
use crate::l10n::tr;

/// How long a name stays, as in documents.
const NAMED: Duration = Duration::from_secs(3);

/// Somebody else in the cells of a section.
#[derive(Clone, Debug, PartialEq)]
pub struct Other {
    /// The same for as long as they are here.
    pub id: u64,
    pub name: SharedString,
    pub color: Hsla,
    pub section: String,
    pub cells: Cells,
}

/// Why somebody cannot change a book, and whether they can comment in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fixed {
    pub why: SharedString,
    pub comments: bool,
}

#[derive(Default)]
pub(super) struct Others {
    shown: Vec<(Other, Instant)>,
    names_go: Option<Task<()>>,
}

/// The same, ready to paint.
pub(crate) struct Guest {
    pub cells: Cells,
    pub color: Hsla,
    pub name: SharedString,
    /// They were somewhere else a moment ago.
    pub has_moved: bool,
}

impl BookView {
    /// The section and the cells that are selected, for the others.
    pub fn chosen_cells(&self) -> Option<(String, Cells)> {
        let section = self.book.section(self.selected.as_ref()?.id).ok()?;
        let cells = *self.selected_cells().last()?;
        Some((section.name.to_string(), cells))
    }

    /// Shows these people and nobody else.
    pub fn set_others(&mut self, others: Vec<Other>, cx: &mut Context<Self>) {
        if others
            .iter()
            .eq(self.others.shown.iter().map(|(other, _)| other))
        {
            return;
        }
        let old = std::mem::take(&mut self.others.shown);
        let now = Instant::now();
        let since = |other: &Other| {
            let stands = old.iter().find(|(known, _)| known == other);
            stands.map_or(now, |(_, since)| *since)
        };
        let shown = others.into_iter().map(|other| {
            let since = since(&other);
            (other, since)
        });
        self.others.shown = shown.collect();
        self.others.names_go = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(NAMED).await;
            _ = view.update(cx, |_, cx| cx.notify());
        }));
        cx.notify();
    }

    /// Goes to where somebody else is.
    pub fn go_to_other(
        &mut self,
        section: &str,
        cells: Cells,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.book.doc().named(section).map(|section| section.id) {
            self.go_to(id, cells, window, cx);
        }
    }

    /// Who may only look does nothing here but that.
    pub fn set_fixed(&mut self, fixed: Option<Fixed>, cx: &mut Context<Self>) {
        if self.fixed != fixed {
            self.fixed = fixed;
            self.in_each_pane(|view| view.fix_texts(cx));
            cx.notify();
        }
    }

    pub(super) fn fix_texts(&self, cx: &mut Context<Self>) {
        let is_fixed = self.fixed.is_some();
        let texts = self.pane.texts.values().map(|text| &text.editor);
        let plain = self.plain.iter().map(|plain| &plain.editor);
        for editor in texts.chain(plain) {
            editor.update(cx, |editor, _| editor.set_fixed(is_fixed));
        }
    }

    /// The book gets something that others did. Who works in it stays where they are, also if
    /// that is in another row now. What `take` says is given back.
    pub fn receive<T>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        take: impl FnOnce(&mut Book) -> T,
    ) -> T {
        // The texts show the book as it is before they follow it.
        self.sync_texts(window, cx);
        let was = self.book.now();
        let taken = take(&mut self.book);
        if self.book.is_at(&was) {
            return taken;
        }
        let now = self.book.now();
        self.selected = moved(&self.book, &was, &now, self.selected.take());
        for left in self.places.values_mut() {
            left.selected = moved(&self.book, &was, &now, left.selected.take());
        }
        if let Some(typing) = &mut self.typing {
            let (id, row, column) = typing.at;
            match moved_cell(&self.book, &was, &now, id, (row, column)) {
                Some((row, column)) => typing.at = (id, row, column),
                None => {
                    // Its cell is gone, and the words can still be copied from the notice.
                    let text = typing.text(cx);
                    self.typing = None;
                    self.focus_view(window, cx);
                    self.notice = Some(format!("{} {text}", tr("cell-is-gone")).into());
                }
            }
        }
        let notice = self.notice.take();
        self.changed.clear();
        self.refresh(cx);
        self.remember_place();
        self.notice = notice;
        self.takes = true;
        self.sync_texts(window, cx);
        self.sync_words_of_thing(window, cx);
        self.sync_plain(window, cx);
        self.takes = false;
        taken
    }

    pub(super) fn guests(&self, id: Id) -> Vec<Guest> {
        let Ok(section) = self.book.section(id) else {
            return Vec::new();
        };
        let here = self.others.shown.iter();
        here.filter(|(other, _)| other.section == *section.name)
            .map(|(other, since)| Guest {
                cells: other.cells,
                color: other.color,
                name: other.name.clone(),
                has_moved: since.elapsed() < NAMED,
            })
            .collect()
    }
}

fn moved_cell(
    book: &Book,
    was: &BookState,
    now: &BookState,
    id: Id,
    (row, column): (u32, u32),
) -> Option<(u32, u32)> {
    let area = Area::Cells(Cells::cell(row, column));
    match book.moved_area(was, id, area, now)? {
        Area::Cells(cells) => Some((cells.row, cells.column)),
        _ => None,
    }
}

/// The same cells in a later state. If they are gone, the place stays.
fn moved(
    book: &Book,
    was: &BookState,
    now: &BookState,
    selected: Option<Selected>,
) -> Option<Selected> {
    let mut selected = selected?;
    let id = selected.id;
    let cell = |cell| moved_cell(book, was, now, id, cell).unwrap_or(cell);
    selected.active = cell(selected.active);
    selected.anchor = cell(selected.anchor);
    selected.head = cell(selected.head);
    for area in &mut selected.areas {
        *area = book.moved_area(was, id, *area, now).unwrap_or(*area);
    }
    selected.first_column = cell((selected.active.0, selected.first_column)).1;
    Some(selected)
}
