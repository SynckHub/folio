//! Speaking into what stands on a slide and into the notes. The next words go to the text where
//! one is by then.
use std::{cell::Cell, rc::Rc};

use folio_editor::Editor;
use gpui_kit::{prelude::*, *};
use shell::dictation::{Dictation, Edit, Open, Several, Text, Texts, difference};
use slide_format::{Deck, Id, Kind, Slide};

use super::{
    cells::{At, place_of},
    write::{Caret, words_of_cell, write_words},
};
use crate::{dictation::Written, document_view::DocumentView};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Place {
    /// A text, or a cell of a table.
    Thing(Id, Option<At>),
    /// What to say to a slide.
    Notes(Id),
}

impl Place {
    fn is_on(self, slide: &Slide) -> bool {
        match self {
            Self::Thing(id, _) => slide.thing(id).is_some(),
            Self::Notes(id) => slide.root.id == id,
        }
    }

    fn slide(self, deck: &Deck) -> Option<&Slide> {
        deck.slides().find(|slide| self.is_on(slide))
    }

    fn text(self, deck: &Deck) -> Option<String> {
        let slide = self.slide(deck)?;
        let (id, cell) = match self {
            Self::Notes(_) => return Some(slide.notes()),
            Self::Thing(id, cell) => (id, cell),
        };
        let thing = slide.thing(id)?;
        let text = thing.lines.join("\n");
        match (thing.kind == Kind::Table, cell) {
            (true, Some(at)) => Some(words_of_cell(&text, &place_of(&text, at)?.0)),
            (false, None) => thing.kind.is_text().then_some(text),
            _ => None,
        }
    }

    fn write(self, deck: &mut Deck, words: String) -> bool {
        let index = deck.slides().position(|slide| self.is_on(slide));
        let Some(slide) = index.and_then(|index| deck.slide_mut(index)) else {
            return false;
        };
        let (id, at) = match self {
            Self::Notes(_) => return slide.write_notes(&words),
            Self::Thing(id, at) => (id, at),
        };
        let Some(at) = at else {
            return write_words(slide, id, None, words);
        };
        let rows = slide.thing(id).map(|thing| thing.lines.join("\n"));
        let place = rows.and_then(|rows| place_of(&rows, at));
        place.is_some_and(|(mut place, _)| write_words(slide, id, Some(&mut place), words))
    }
}

struct SpokenSlides {
    view: Entity<DocumentView>,
    written: Written,
    /// The text that was written last, and the presentation since then.
    finished: Cell<Option<(Place, u64)>>,
}

/// The texts of a presentation, to speak into.
pub(crate) fn spoken_slides(view: Entity<DocumentView>) -> Rc<dyn Text> {
    Rc::new(Several::new(SpokenSlides {
        view,
        written: Written::default(),
        finished: Cell::default(),
    }))
}

impl SpokenSlides {
    fn editor(&self, cx: &App) -> Option<Entity<Editor>> {
        let (_, editor) = self.view.read(cx).slides_writing()?;
        Some(editor.clone())
    }

    fn state(&self, cx: &App) -> u64 {
        self.view.read(cx).editor.read(cx).snapshot().generation()
    }
}

impl Texts for SpokenSlides {
    type At = Place;

    fn here(&self, cx: &App) -> Option<(Place, Option<Open>)> {
        let at = self.view.read(cx).spoken_place()?;
        let open = self.editor(cx).map(|editor| Open {
            editor: editor.entity_id(),
            text: editor.read(cx).snapshot().text(),
            selection: editor.read(cx).selections()[0].range(),
        });
        Some((at, open))
    }

    fn kept(&self, at: Place, cx: &App) -> Option<String> {
        at.text(self.view.read(cx).deck()?)
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.view.read(cx).slides_focus(cx) {
            focus.focus(window, cx);
        }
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
        if let Some(editor) = self.editor(cx) {
            editor.update(cx, |editor, cx| editor.finish_composition(window, cx));
        }
    }

    fn is_terse(&self, at: Place, cx: &App) -> bool {
        let Place::Thing(id, cell) = at else {
            return false;
        };
        let deck = self.view.read(cx).deck();
        let slide = deck.and_then(|deck| at.slide(deck));
        let thing = slide.and_then(|slide| slide.thing(id));
        cell.is_some()
            || thing.is_some_and(|thing| {
                matches!(thing.kind, Kind::Title | Kind::Subtitle | Kind::Number)
            })
    }

    fn left(&self, at: Place, cx: &App) {
        self.finished.set(Some((at, self.state(cx))));
    }

    fn write_here(&self, edit: Edit, window: &mut Window, cx: &mut App) -> bool {
        let editor = match self.editor(cx) {
            Some(editor) => Some(editor),
            None => {
                self.view.update(cx, |view, cx| {
                    if let Some(Place::Thing(id, cell)) = view.spoken_place() {
                        view.write_in(id, cell, Caret::All, window, cx);
                    }
                });
                self.editor(cx)
            }
        };
        editor.is_some_and(|editor| self.written.write(&editor, edit, window, cx))
    }

    fn write_there(
        &self,
        texts: Vec<(Place, String)>,
        goes_on: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let last = texts.last().map(|(at, _)| *at);
        let state = self.state(cx);
        // The last words of a text are no step of their own.
        let continues = goes_on && self.finished.get() == last.map(|at| (at, state));
        let is_changed = self.view.update(cx, |view, cx| {
            view.write_beside(texts, continues, window, cx)
        });
        if is_changed {
            self.finished.set(last.map(|at| (at, self.state(cx))));
        }
    }

    fn take_back_here(&self, text: String, window: &mut Window, cx: &mut App) {
        let Some(editor) = self.editor(cx) else {
            return;
        };
        let was = editor.read(cx).snapshot().text();
        let (range, new) = difference(&was, &text);
        let edit = Edit {
            selection: new.end..new.end,
            range,
            text: text[new].to_owned(),
            is_first: false,
        };
        self.written.put(&editor, edit, false, window, cx);
    }
}

impl DocumentView {
    /// The text on a slide or in the notes where one writes, or would if one typed.
    fn spoken_place(&self) -> Option<Place> {
        let slides = self.slides.as_ref()?;
        if let Some(writing) = &slides.writing {
            let cell = writing.cell.as_ref();
            return Some(Place::Thing(
                writing.id,
                cell.map(|cell| (cell.row, cell.column)),
            ));
        }
        if self.slides_writing().is_some() {
            return Some(Place::Notes(slides.current()?.root.id));
        }
        if slides.is_all() {
            return None;
        }
        let place = Place::Thing(slides.one()?, slides.cell());
        place.text(&slides.deck).map(|_| place)
    }

    pub(crate) fn takes_speech(&self) -> bool {
        let show = self.slides.as_ref().and_then(|slides| slides.show.as_ref());
        self.shows_slides()
            && self.may_write()
            && show.is_none_or(|show| show.upgrade().is_none())
            && self.spoken_place().is_some()
    }

    /// Writes texts where nobody writes now, while somebody may write in another one.
    fn write_beside(
        &mut self,
        texts: Vec<(Place, String)>,
        continues: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(old) = self.deck().cloned() else {
            return false;
        };
        let change = |deck: &mut Deck| {
            let mut is_changed = false;
            for (at, words) in texts {
                is_changed |= at.write(deck, words);
            }
            is_changed
        };
        if !self.change_deck(continues, change, window, cx) {
            return false;
        }
        if !continues && let Some(slides) = &mut self.slides {
            // What is written now is another step.
            if let Some(writing) = &mut slides.writing {
                writing.is_written = false;
            }
            if let Some(notes) = &mut slides.notes {
                notes.part();
            }
        }
        self.follow_box(&old, window, cx);
        true
    }
}
