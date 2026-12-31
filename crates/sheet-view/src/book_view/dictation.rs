//! Speaking into cells. The next words go where one is by then, as when one types.
use std::{cell::Cell, rc::Rc};

use folio_editor::Editor;
use gpui_kit::{prelude::*, *};
use sheet_core::Id;
use shell::dictation::{Dictation, Edit, Open, Several, Text, Texts, difference};

use super::{BookView, typing::write_cell};
use crate::{shape::Sort, typed::spoken};

type At = (Id, u32, u32);

struct SpokenCells {
    view: Entity<BookView>,
    _listening: Rc<()>,
    /// The text of the cell after the last words, while nobody changed it since.
    written: Cell<Option<(EntityId, u64)>>,
    /// The cell that was written last, and the book since then.
    finished: Cell<Option<(At, u64)>>,
}

/// The cells of a book, to speak into.
pub fn spoken_cells(view: Entity<BookView>, cx: &mut App) -> Rc<dyn Text> {
    let listening = Rc::new(());
    view.update(cx, |view, _| view.listening = Rc::downgrade(&listening));
    Rc::new(Several::new(SpokenCells {
        view,
        _listening: listening,
        written: Cell::default(),
        finished: Cell::default(),
    }))
}

impl SpokenCells {
    fn editor<'a>(&self, cx: &'a App) -> Option<&'a Entity<Editor>> {
        let typing = self.view.read(cx).typing.as_ref();
        typing.map(|typing| &typing.editor)
    }
}

impl Texts for SpokenCells {
    type At = At;

    fn here(&self, cx: &App) -> Option<(At, Option<Open>)> {
        let view = self.view.read(cx);
        let Some(typing) = &view.typing else {
            return Some((view.active()?, None));
        };
        let open = Open {
            editor: typing.editor.entity_id(),
            text: typing.text(cx),
            selection: typing.editor.read(cx).selections()[0].range(),
        };
        Some((typing.at, Some(open)))
    }

    fn kept(&self, (id, row, column): At, cx: &App) -> Option<String> {
        Some(self.view.read(cx).text_to_edit(id, row, column))
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        self.view.focus_handle(cx).focus(window, cx);
    }

    fn follow(&self, window: &mut Window, cx: &mut Context<Dictation>) -> Subscription {
        cx.observe_in(&self.view, window, |dictation, _, window, cx| {
            dictation.follow(false, window, cx);
        })
    }

    fn is_composing(&self, cx: &App) -> bool {
        let editor = self.editor(cx);
        editor.is_some_and(|editor| editor.read(cx).marked().is_some())
    }

    fn end_composing(&self, window: &mut Window, cx: &mut App) {
        if let Some(editor) = self.editor(cx).cloned() {
            editor.update(cx, |editor, cx| editor.finish_composition(window, cx));
        }
    }

    fn is_terse(&self, _: At, _: &App) -> bool {
        true
    }

    fn left(&self, at: At, cx: &App) {
        let state = self.view.read(cx).book.state();
        self.finished.set(Some((at, state)));
    }

    fn write_here(&self, edit: Edit, window: &mut Window, cx: &mut App) -> bool {
        let Edit {
            range,
            text,
            selection,
            ..
        } = edit;
        let editor = self.view.update(cx, |view, cx| {
            let Some(typing) = &mut view.typing else {
                // All of it was selected.
                view.open_cell(Some(&text), true, window, cx);
                return Some(view.typing.as_ref()?.editor.clone());
            };
            typing.is_spoken = true;
            let editor = typing.editor.clone();
            editor.update(cx, |editor, cx| {
                let was: String = editor.snapshot().text_for_range(range.clone()).collect();
                let (old, new) = difference(&was, &text);
                let change = range.start + old.start..range.start + old.end;
                if change.is_empty() && new.is_empty() {
                    return;
                }
                let now = (cx.entity_id(), editor.snapshot().generation());
                let goes_on = self.written.get() == Some(now);
                editor.redictate(change, &text[new], selection, goes_on, window, cx);
            });
            Some(editor)
        });
        let Some(editor) = editor else {
            return false;
        };
        let generation = editor.read(cx).snapshot().generation();
        self.written.set(Some((editor.entity_id(), generation)));
        true
    }

    fn write_there(&self, texts: Vec<(At, String)>, goes_on: bool, _: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, cx| {
            let last = texts.last().map(|(at, _)| *at);
            let inputs: Vec<_> = texts
                .into_iter()
                .map(|(at @ (id, row, column), text)| {
                    let text = spoken(&text).unwrap_or(text);
                    (at, view.read_typed(id, row, column, &text))
                })
                .collect();
            let state = view.book.state();
            view.edit("step-typing", cx, |book| {
                for ((id, row, column), input) in inputs {
                    write_cell(book, id, row, column, input)?;
                }
                Ok(())
            });
            if view.book.state() != state {
                // The last words of a cell are no step of their own.
                if goes_on && self.finished.get() == last.map(|at| (at, state)) {
                    view.book.join_steps();
                }
                self.finished.set(last.map(|at| (at, view.book.state())));
            }
        });
    }

    fn take_back_here(&self, text: String, window: &mut Window, cx: &mut App) {
        self.view.update(cx, |view, cx| {
            let typing = view.typing.as_ref().expect("someone writes");
            if typing.is_original(&text) {
                view.cancel_typing(window, cx);
                return;
            }
            typing.editor.clone().update(cx, |editor, cx| {
                let was = editor.snapshot().text();
                let (old, new) = difference(&was, &text);
                let caret = new.end..new.end;
                editor.redictate(old, &text[new], caret, false, window, cx);
            });
        });
    }
}

impl BookView {
    /// Whether one sees the cells themselves and may change them.
    pub fn is_writable(&self) -> bool {
        self.plain.is_none() && self.fixed.is_none()
    }

    /// Whether one is in a cell that takes what is said.
    pub fn takes_speech(&self) -> bool {
        if !self.is_writable() || self.chosen_things().is_some() {
            return false;
        }
        self.typing.is_some()
            || self.active().is_some_and(|(id, row, column)| {
                !matches!(
                    self.sort_of(id),
                    Some(Sort::Text | Sort::Report | Sort::Charts | Sort::Buttons)
                ) && self.book.trial(id, row, column).is_none()
            })
    }
}
