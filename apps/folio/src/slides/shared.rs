//! Slides that others change at the same time.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use folio_format::{parse, parse_note, table};
use folio_room::edits_between;
use gpui_kit::{prelude::*, *};
use slide_format::{Deck, Id, Slide};

use super::{
    Slides, hand,
    stage::{RIM, outlined},
    surface::Reveal,
    write::words_of_cell,
};
use crate::{document_view::DocumentView, metrics};

/// Letters typed in the text of the slides, one after another, are one step to undo.
const TOGETHER: Duration = Duration::from_secs(1);
/// So many steps are kept.
const STEPS: usize = 500;

/// What somebody did in a room, to undo it without what others did since. Undo in the text alone
/// would leave half of a thing where others wrote.
#[derive(Default)]
pub(super) struct Steps {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Others changed something after the last part of the last step.
    is_apart: bool,
    typed: Option<Instant>,
}

/// The presentation before and after, more than once if others came between.
type Step = Vec<(Deck, Deck)>;

impl Steps {
    pub fn add(&mut self, before: Deck, after: Deck, continues: bool) {
        self.redo.clear();
        self.typed = None;
        let is_apart = std::mem::take(&mut self.is_apart);
        match self.undo.last_mut().filter(|_| continues) {
            Some(step) if is_apart => step.push((before, after)),
            Some(step) => step.last_mut().expect("a step has a part").1 = after,
            None => self.undo.push(vec![(before, after)]),
        }
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
    }

    /// Somebody typed in the text of the slides.
    fn add_typed(&mut self, before: Deck, after: Deck) {
        let continues = self.typed.is_some_and(|last| last.elapsed() < TOGETHER);
        self.add(before, after, continues);
        self.typed = Some(Instant::now());
    }
}

/// Somebody else on the slides.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Other {
    pub name: SharedString,
    pub color: Hsla,
    pub slide: Id,
    /// What they have chosen.
    pub things: Vec<Id>,
}

impl Slides {
    /// Around what others have chosen, with their names.
    pub(super) fn render_others(&self, cx: &App) -> Vec<AnyElement> {
        let mut marks = Vec::new();
        for index in self.in_view() {
            let Some(scene) = self.scene_of(index) else {
                continue;
            };
            let sheet = self.sheet(index);
            let here = |other: &&Other| other.slide == scene.slide.root.id;
            for other in self.others.iter().filter(here) {
                let things = other.things.iter().filter_map(|id| {
                    let thing = scene.slide.thing(*id)?;
                    Some((scene.placed(*id)?.rect, thing.turn()))
                });
                for (at, (rect, turn)) in things.enumerate() {
                    let rect = hand::grown(rect, RIM / sheet.zoom);
                    marks.push(outlined(sheet, rect, turn, other.color));
                    if at == 0 {
                        let name = div()
                            .absolute()
                            .left(-metrics::LINE)
                            .bottom_full()
                            .px(metrics::S4)
                            .rounded_t(metrics::S3)
                            .bg(other.color)
                            .text_color(white())
                            .text_size(metrics::text_small(cx))
                            .whitespace_nowrap()
                            .child(other.name.clone());
                        marks.push(sheet.place(rect).child(name).into_any_element());
                    }
                }
            }
        }
        marks
    }

    /// The colours of the others who are on a slide.
    pub(super) fn others_on(&self, index: usize) -> Vec<Hsla> {
        let id = self.deck.slide(index).map(|slide| slide.root.id);
        let here = self.others.iter().filter(|other| Some(other.slide) == id);
        here.map(|other| other.color).collect()
    }
}

/// A slide and what is on it, by their identities.
pub(crate) type OnSlide = (Id, Vec<Id>);

impl DocumentView {
    pub(crate) fn shared_deck(&self) -> Option<&Deck> {
        Some(&self.slides.as_ref()?.deck)
    }

    /// Where somebody is, for the others.
    pub(crate) fn place_on_slides(&self) -> Option<OnSlide> {
        let slides = self.slides.as_ref()?;
        let writing = slides.writing.as_ref().map(|writing| writing.id);
        let mut chosen = slides.chosen.clone();
        chosen.extend(writing.filter(|id| !slides.chosen.contains(id)));
        Some((slides.current()?.root.id, chosen))
    }

    /// Shows the slide where somebody else is.
    pub(crate) fn go_to_other(&mut self, slide: Id, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.slides.as_ref().and_then(|slides| {
            let mut all = slides.deck.slides();
            all.position(|there| there.root.id == slide)
        });
        if let Some(index) = index {
            self.go_to_slide(index, window, cx);
        }
    }

    /// Where the others are now.
    pub(crate) fn set_others(&mut self, others: Vec<Other>, cx: &mut Context<Self>) {
        if let Some(slides) = &mut self.slides
            && slides.others != others
        {
            slides.others = others;
            cx.notify();
        }
    }

    pub(super) fn is_shared(&self) -> bool {
        self.role.is_some()
    }

    /// Somebody wrote in the text of the slides.
    pub(super) fn note_typed(&mut self, before: Deck) {
        if self.is_shared()
            && let Some(slides) = &mut self.slides
        {
            let after = slides.deck.clone();
            slides.steps.add_typed(before, after);
        }
    }

    /// The presentation has what others did too. Who works on it stays where they are.
    pub(crate) fn follow_deck(&mut self, new: &Deck, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let (was, text) = (slides.deck.text(), new.text());
        if was == text && slides.deck.identities() == new.identities() {
            // Its identities are given on from here.
            slides.deck = new.clone();
            return;
        }
        slides.steps.is_apart = true;
        let old = std::mem::replace(&mut slides.deck, new.clone());
        self.show_deck(&old, &was, &text, None, window, cx);
    }

    /// The deck of the slides took the place of an old one.
    fn show_deck(
        &mut self,
        old: &Deck,
        was: &str,
        text: &str,
        at: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edits = edits_between(was, text, Vec::new());
        let generation = self.editor.update(cx, |editor, cx| {
            if !edits.is_empty() {
                editor.receive(edits, window, cx);
            }
            editor.snapshot().generation()
        });
        let Some(slides) = &mut self.slides else {
            return;
        };
        let is_playing = slides.playing.is_some();
        let here = old.slide(slides.slide).map(|slide| slide.root.id);
        let place = |deck: &Deck, id| deck.slides().position(|slide| Some(slide.root.id) == id);
        let last = slides.count().saturating_sub(1);
        let there = place(&slides.deck, here);
        let index = at.or(there).unwrap_or(slides.slide).min(last);
        let is_same = there == Some(index);
        let is_slide_changed = {
            let words = |deck: &Deck, index| deck.slide(index).map(Slide::text);
            words(old, slides.slide) != words(&slides.deck, index)
        };
        if let Some(notes) = &mut slides.notes {
            notes.move_to(slides.slide, index);
        }
        if slides.slide != index {
            slides.slide = index;
            slides.surface.reveal = Some(Reveal::Middle);
        }
        if !is_same {
            slides.choose(None);
        }
        if is_playing && is_slide_changed {
            self.stop_playing(cx);
        }
        self.follow_hold(old);
        self.follow_box(old, window, cx);
        self.follow_said(window, cx);
        let Some(slides) = &self.slides else {
            return;
        };
        let deck = slides.deck.clone();
        self.have_deck(deck, generation, was, text, cx);
    }

    /// What the mouse has stays in the hand, if it is still there.
    fn follow_hold(&mut self, old: &Deck) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let slide = slides.current().cloned();
        let Some(hold) = &mut slides.hold else {
            return;
        };
        let was = hold.slide_id();
        let is_there = slide.is_some_and(|slide| {
            slide.root.id == was && hold.held().all(|id| slide.thing(id).is_some())
        });
        if !is_there {
            slides.hold = None;
            return;
        }
        // What is shown of it is made again when the mouse moves.
        let over = hold
            .over_slide()
            .and_then(|index| old.slide(index))
            .cloned();
        hold.forget_preview();
        if let Some(over) = over
            && !slides
                .deck
                .slides()
                .any(|slide| slide.root.id == over.root.id && slide.text() == over.text())
        {
            hold.forget_over();
        }
    }

    /// The box that somebody writes in has what others wrote there.
    pub(super) fn follow_box(&mut self, old: &Deck, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slides) = &mut self.slides else {
            return;
        };
        let Some(writing) = &mut slides.writing else {
            return;
        };
        let find = |deck: &Deck| {
            let things = deck
                .slides()
                .find_map(|slide| slide.thing(writing.id).cloned());
            things.map(|thing| thing.lines.join("\n"))
        };
        let Some(now) = find(&slides.deck) else {
            // It is gone.
            let editor = slides.writing.take().map(|writing| writing.editor);
            if editor.is_some_and(|editor| editor.focus_handle(cx).is_focused(window)) {
                slides.focus.clone().focus(window, cx);
            }
            return;
        };
        let was = find(old).unwrap_or_default();
        if was == now {
            return;
        }
        let words = match &mut writing.cell {
            None => now,
            Some(cell) => {
                let edits = edits_between(&was, &now, Vec::new());
                let start = crate::formatting::relocate(&edits, cell.place.start, false);
                let before = cell_around(&was, cell.place.start);
                let after = cell_around(&now, start);
                let Some((before, after)) = before.zip(after) else {
                    slides.writing = None;
                    slides.focus.clone().focus(window, cx);
                    return;
                };
                let moved = |at: usize, from: usize, to: usize| (at + to).saturating_sub(from);
                cell.row = moved(cell.row, before.0, after.0);
                cell.column = moved(cell.column, before.1, after.1);
                cell.place = after.2;
                words_of_cell(&now, &cell.place)
            }
        };
        writing.syntax = match writing.cell {
            Some(_) => parse_note(&words),
            None => parse(&words),
        };
        writing.editor.update(cx, |editor, cx| {
            let edits = edits_between(&editor.snapshot().text(), &words, Vec::new());
            if !edits.is_empty() {
                editor.receive(edits, window, cx);
            }
        });
    }

    /// Undoes the last thing that was done here, or does it again.
    pub(super) fn undo_step(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_write() {
            return;
        }
        loop {
            let Some(slides) = &mut self.slides else {
                return;
            };
            let from = match redo {
                true => &mut slides.steps.redo,
                false => &mut slides.steps.undo,
            };
            let Some(step) = from.pop() else {
                return;
            };
            let old = slides.deck.clone();
            for (before, after) in step.iter().rev() {
                let back = slides.deck.undo(before, after);
                slides.deck.apply(&back);
            }
            let (was, text) = (old.text(), slides.deck.text());
            // Others took it back already.
            if was == text {
                slides.deck = old;
                continue;
            }
            let other = vec![(old.clone(), slides.deck.clone())];
            match redo {
                true => slides.steps.undo.push(other),
                false => slides.steps.redo.push(other),
            }
            slides.steps.is_apart = true;
            // It shows where something changed.
            let at = super::difference(&was, &text).0.start;
            let spans = slides.deck.slide_spans();
            let at = spans.iter().rposition(|span| span.start <= at);
            return self.show_deck(&old, &was, &text, at, window, cx);
        }
    }
}

/// The row, the column and the words of the cell at a place in the text of a table.
fn cell_around(rows: &str, at: usize) -> Option<(usize, usize, Range<usize>)> {
    let document = parse(rows);
    let rows = table::tables(&document).flat_map(table::grid).enumerate();
    let mut cells = rows.flat_map(|(row, cells)| {
        let place =
            move |cell: table::GridCell<'_>| (row, cell.column, table::cell_content(cell.node));
        cells.into_iter().map(place).collect::<Vec<_>>()
    });
    cells.find(|(_, _, words)| words.start <= at && at <= words.end)
}
