//! The texts that an AI writes: what stands beside the name of each. One can write in them as in
//! any other text.
use gpui_kit::{prelude::*, *};
use sheet_core::{Id, State};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{button, tooltip},
};

use super::BookView;
use crate::{
    answers_panel::counted,
    asking::{Scope, Which, asked, whole},
    commands::Command,
    l10n::{tr, tr_with},
};

pub(crate) const SIGN: (&str, CommandFamily) = (regular::TEXT_EDIT_STYLE, CommandFamily::Green);

/// What stands beside the name of such a report, for one state of the book.
#[derive(Clone)]
pub(super) struct About {
    of: u64,
    pub question: SharedString,
    pub problem: Option<SharedString>,
    /// Who wrote it, or that nobody did.
    pub state: SharedString,
    /// Somebody has to do something.
    pub is_open: bool,
    /// Those that are not in what it was made from.
    numbers: Option<SharedString>,
    /// It can be written, and nothing of a person is lost with it.
    can_ask: bool,
    /// So many answers that it reads have to be there before.
    before: usize,
}

impl BookView {
    pub(crate) fn is_note(&self, id: Id) -> bool {
        let section = self.book.section(id);
        section.is_ok_and(|section| section.note().is_some())
    }

    /// Asked once for each state of the book, since it goes over all that the
    /// text reads. While one writes in it, it is of a person.
    pub(super) fn know_note(&mut self, id: Id, window: &Window, cx: &App) {
        let of = self.book.state();
        if self
            .about_notes
            .get(&id)
            .is_some_and(|about| about.of == of)
        {
            return;
        }
        if self.focused_words(window, cx) == Some(id)
            && let Some(about) = self.about_notes.get_mut(&id)
            && let Some(note) = self.book.section(id).ok().and_then(|s| s.note())
            && about.question == note.question
            && !note.text.is_empty()
            && about.state == tr("note-by-person")
        {
            about.of = of;
            return;
        }
        let Some(noted) = self.book.noted(id) else {
            return;
        };
        let source = noted.source.filter(|source| !source.by.is_empty());
        let by = |one: &'static str, other| match source {
            Some(source) => tr_with(one, "name", source.by.clone()),
            None => tr(other),
        };
        let numbers = match noted.state {
            State::Answered => self.book.numbers_from_nowhere(id),
            _ => None,
        };
        let state = match noted.state {
            State::ToAsk => tr("note-to-write"),
            State::Answered if numbers.is_some() => tr("answer-other-numbers"),
            State::Answered | State::NotFound => by("note-written-by", "note-written"),
            State::OutOfDate => by("note-old-by", "note-old"),
            State::ByPerson if noted.source.is_some_and(|source| source.confirmed) => {
                tr("note-confirmed")
            }
            State::ByPerson => tr("note-by-person"),
        };
        let before = match noted.state {
            State::ToAsk | State::OutOfDate => {
                let asked = asked(&self.book, &Scope::Table(id), Which::Open);
                asked.count().saturating_sub(1)
            }
            _ => 0,
        };
        let about = About {
            of,
            can_ask: noted.problem.is_none() && noted.state != State::ByPerson,
            before,
            question: noted.question.to_owned().into(),
            problem: noted
                .problem
                .map(|problem| super::sentence(&problem).into()),
            state,
            is_open: numbers.is_some() || matches!(noted.state, State::ToAsk | State::OutOfDate),
            numbers: numbers.map(|numbers| super::sentence(&numbers).into()),
        };
        self.about_notes.insert(id, about);
    }

    /// Beside the name: how things are with the text, and what was asked.
    pub(super) fn note_line(&self, id: Id, cx: &Context<Self>) -> Option<AnyElement> {
        let p = Palette::interface(cx);
        let about = self.about_notes.get(&id)?;
        let hover: SharedString = match about.problem.as_ref().or(about.numbers.as_ref()) {
            Some(problem) => format!("{}\n{problem}", about.question).into(),
            None => about.question.clone(),
        };
        let line = format!("· {}", about.question.replace('\n', " "));
        let turns = self.asking.as_ref().map(|run| &run.turns);
        let turn = turns.and_then(|turns| turns.get(&whole(id)));
        let (state, state_ink) = match turn {
            Some(true) => (tr("note-at-work"), p.accent_ink),
            Some(false) => (tr("answer-waiting"), p.accent_ink),
            None => match about.is_open {
                true => (about.state.clone(), CommandFamily::Orange.color(p)),
                false => (about.state.clone(), p.muted),
            },
        };
        let is_first = self.book.section(id).ok()?.note()?.text.is_empty();
        let ask = (about.can_ask && turn.is_none()).then(|| {
            let label = match is_first {
                true => tr("note-write"),
                false => Command::AskAgain.label(),
            };
            let before = about.before;
            button(("note-ask", id as usize), p, cx)
                .flex_shrink_0()
                .h(metrics::control_mini())
                .accessibility_label(label.clone())
                .child(
                    div()
                        .text_size(metrics::text_small(cx))
                        .text_color(p.accent_ink)
                        .child(label),
                )
                .when(before > 0, |button| {
                    button.tooltip(counted("note-asks-before", &[("count", before)]))
                })
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.ask_questions(Scope::Table(id), Which::Answered, window, cx);
                }))
        });
        let mut line = div()
            .min_w(Pixels::ZERO)
            .flex()
            .items_center()
            .gap(metrics::S6)
            .text_size(metrics::text_small(cx))
            .child(div().flex_shrink_0().text_color(state_ink).child(state))
            .child(
                div()
                    .id(("note-question", id as usize))
                    .min_w(Pixels::ZERO)
                    .truncate()
                    .text_color(match about.problem {
                        Some(_) => CommandFamily::Red.color(p),
                        None => p.muted,
                    })
                    .child(match &about.problem {
                        Some(problem) => problem.clone(),
                        None => line.into(),
                    })
                    .tooltip(move |window, cx| tooltip(hover.clone(), cx).build(window, cx)),
            )
            .children(ask);
        // The name has its room first.
        line.style().flex_shrink = Some(1000.);
        Some(line.into_any_element())
    }
}
