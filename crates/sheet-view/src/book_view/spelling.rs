//! The words in all cells of the book that are spelled wrong, which the panel of the checks
//! shows. In the cells themselves nothing says so: names and codes would be full of red lines.
use std::{
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use folio_editor::{accept_word, misspelled, spelling_revision, spelling_suggestions};
use folio_format::Language;
use gpui_kit::{prelude::*, *};
use sheet_core::Id;
use sheet_format::{Attribute, Input};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    scrollbar::FocusRow,
    widgets::{ButtonLabel as _, button, icon},
};

use super::BookView;
use crate::{
    Look,
    l10n::{tr, tr_args, tr_count},
};

/// It checks for so long at a time, and then lets others work.
const MOMENT: Duration = Duration::from_millis(6);
const BREATH: Duration = Duration::from_millis(1);
/// After something changed, it waits until nothing does.
const PAUSE: Duration = Duration::from_millis(300);
/// So many are shown. The next ones come when these are settled.
const SHOWN: usize = 100;
const SUGGESTIONS: usize = 3;

type Place = (Id, u32, u32);
type Checked = (Rc<[String]>, Option<Rc<str>>);

#[derive(Clone)]
pub(super) struct Misspelled {
    pub word: String,
    /// The one that it was read in.
    language: Option<Rc<str>>,
    /// The cells that have it, in the order of the book.
    pub places: Vec<Place>,
    suggestions: Vec<String>,
}

/// The state of the book, that of the dictionary, and the language of the folio.
type Of = (u64, usize, Option<String>);

#[derive(Default)]
pub(super) struct Spelling {
    /// What was found last, and of what.
    pub words: Rc<[Misspelled]>,
    done: Option<Of>,
    /// What is checked now.
    task: Option<(Of, Task<()>)>,
    /// Each text is checked once.
    known: HashMap<(Option<Language>, String), Checked>,
}

/// Where the check is: a section and a row.
#[derive(Default)]
struct Walk {
    sections: Vec<Id>,
    row: u32,
    found: Vec<Misspelled>,
    by_word: HashMap<String, usize>,
    suggested: usize,
}

impl BookView {
    /// Looks at all cells again if something is not as it was. Nothing if nobody wants it.
    fn follow_spelling(&mut self, cx: &mut Context<Self>) -> bool {
        let options = cx.global::<Look>().spelling.as_ref();
        if !options.is_some_and(|options| options.check) {
            self.spelling = Spelling::default();
            return false;
        }
        let language = self.book.documents().fields.language();
        let of = (
            self.book.state(),
            spelling_revision(cx),
            language.map(str::to_owned),
        );
        let now = &self.spelling;
        let runs = now.task.as_ref().is_some_and(|(what, _)| *what == of);
        if runs || now.done.as_ref() == Some(&of) {
            return true;
        }
        let last = now
            .task
            .as_ref()
            .map(|(what, _)| what)
            .or(now.done.as_ref());
        let waits = last.is_some_and(|last| last.0 != of.0);
        if last.is_some_and(|last| (last.1, &last.2) != (of.1, &of.2)) {
            self.spelling.known.clear();
        }
        let mut walk = Walk {
            // From the last, which is taken first.
            sections: self.book.doc().sections().map(|there| there.id).collect(),
            ..Walk::default()
        };
        walk.sections.reverse();
        let done = of.clone();
        let task = cx.spawn(async move |view, cx| {
            if waits {
                cx.background_executor().timer(PAUSE).await;
            }
            loop {
                cx.background_executor().timer(BREATH).await;
                let is_done = view.update(cx, |view, cx| {
                    let is_done = view.check_words(&mut walk, cx);
                    if is_done {
                        view.spelling.words = std::mem::take(&mut walk.found).into();
                        view.spelling.done = Some(done.clone());
                        view.spelling.task = None;
                        cx.notify();
                    }
                    is_done
                });
                if is_done.unwrap_or(true) {
                    break;
                }
            }
        });
        self.spelling.task = Some((of, task));
        true
    }

    /// Goes on for a moment, and says whether that was all.
    fn check_words(&mut self, walk: &mut Walk, cx: &mut Context<Self>) -> bool {
        let begun = Instant::now();
        while let Some(id) = walk.sections.last().copied() {
            walk.row += 1;
            let row = walk.row;
            let there = self.book.section(id).ok();
            let there = there.filter(|there| there.has_cells() && there.report().is_none());
            let Some(columns) = there
                .map(|there| there.size())
                .filter(|(rows, _)| row <= *rows)
                .map(|(_, columns)| columns)
            else {
                walk.sections.pop();
                walk.row = 0;
                continue;
            };
            for column in 1..=columns {
                self.check_cell((id, row, column), walk, cx);
            }
            if begun.elapsed() > MOMENT {
                return false;
            }
        }
        while walk.suggested < walk.found.len().min(SHOWN) {
            let found = &mut walk.found[walk.suggested];
            let mut suggestions = spelling_suggestions(&found.word, found.language.as_deref(), cx);
            suggestions.truncate(SUGGESTIONS);
            found.suggestions = suggestions;
            walk.suggested += 1;
            if begun.elapsed() > MOMENT {
                return false;
            }
        }
        true
    }

    fn check_cell(&mut self, at: Place, walk: &mut Walk, cx: &mut Context<Self>) {
        let (id, row, column) = at;
        let text = match self.book.value(id, row, column) {
            Input::Text(text) => text,
            Input::Marked(marked) => marked.text().to_owned(),
            _ => return,
        };
        // What a formula says, a name to choose from and the name of a file are not written here.
        if !text.contains(char::is_alphabetic)
            || !matches!(
                self.book.input(id, row, column),
                Input::Text(_) | Input::Marked(_)
            )
        {
            return;
        }
        let section = self.book.section(id).expect("it is walked");
        let is_name = row == 1 && section.grid().is_none();
        let look = self.book.look(id, row, column);
        if !is_name && (look.is_file() || look.get(Attribute::Choice).is_some()) {
            return;
        }
        let says = look.get(Attribute::Language).and_then(Language::read);
        let folio = self.book.documents().fields.language();
        let known = self.spelling.known.entry((says, text));
        let (words, language) = known
            .or_insert_with_key(|(says, text)| {
                let (words, language) = misspelled(text, *says, folio, cx);
                (words.into(), language)
            })
            .clone();
        for word in words.iter() {
            let index = *walk.by_word.entry(word.clone()).or_insert_with(|| {
                walk.found.push(Misspelled {
                    word: word.clone(),
                    language: language.clone(),
                    places: Vec::new(),
                    suggestions: Vec::new(),
                });
                walk.found.len() - 1
            });
            let places = &mut walk.found[index].places;
            if places.last() != Some(&at) {
                places.push(at);
            }
        }
    }

    /// The cell with a word after the one where one is, and around.
    fn next_place(&self, places: &[Place]) -> Place {
        let now = self.active();
        let now = places.iter().position(|place| Some(*place) == now);
        places[now.map_or(0, |now| (now + 1) % places.len())]
    }

    /// The part of the panel of the checks about the spelling: a title, and a row for each word.
    /// Nothing if all is right or nobody wants to know.
    pub(crate) fn spelling_rows(
        &mut self,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<(SharedString, Vec<AnyElement>)> {
        if !self.follow_spelling(cx) {
            return None;
        }
        let words = Rc::clone(&self.spelling.words);
        if words.is_empty() {
            let is_first = self.spelling.done.is_none();
            return is_first.then(|| (tr("spelling-runs"), Vec::new()));
        }
        let title = tr_count("spelling-words", words.len());
        let rows = words.iter().take(SHOWN).enumerate();
        let rows = rows.map(|(index, found)| self.spelling_row(index, found, p, cx));
        Some((title, rows.collect()))
    }

    fn spelling_row(
        &self,
        index: usize,
        found: &Misspelled,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let place = match &*found.places {
            [place] => self.book.place_name(*place).replacen('!', " ", 1).into(),
            places => tr_count("spelling-places", places.len()),
        };
        let mut args = fluent_bundle::FluentArgs::new();
        args.set("word", found.word.clone());
        args.set("place", place.to_string());
        let label = tr_args("spelling-label", &args);
        let small = |id: &'static str, at: usize| button((id, index * SUGGESTIONS + at), p, cx);
        let mut choices = div().flex().flex_wrap().gap(metrics::S4).pt(metrics::S4);
        if self.fixed.is_none() {
            for (at, suggestion) in found.suggestions.iter().enumerate() {
                let (found, with) = (found.clone(), suggestion.clone());
                choices = choices.child(
                    small("spelling-suggestion", at)
                        .bg(p.hover)
                        .label_text(suggestion.clone(), cx)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            view.replace_word(&found.places, &found.word, &with, cx);
                        })),
                );
            }
        }
        for (id, name, learn) in [
            ("spelling-ignore", "spelling-ignore", false),
            ("spelling-learn", "spelling-learn", true),
        ] {
            let found = found.clone();
            choices = choices.child(
                small(id, 0)
                    .text_color(p.muted)
                    .label_text(tr(name), cx)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        accept_word(&found.word, found.language.as_deref(), learn, cx);
                    }),
            );
        }
        let places = found.places.clone();
        let color = CommandFamily::Red.color(p);
        let row = div()
            .id(("misspelled", index))
            .mx(metrics::S4)
            .px(metrics::S8)
            .py(metrics::S6)
            .rounded(metrics::RADIUS)
            .flex()
            .gap(metrics::S8)
            .cursor_pointer()
            .hover(|row| row.bg(p.hover))
            .focus_visible(|row| row.bg(p.hover))
            .role(Role::Button)
            .aria_label(label)
            .child(
                div()
                    .flex_none()
                    .pt(px(1.))
                    .child(icon(regular::TEXT_T, metrics::ICON, color)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(found.word.clone()),
                    )
                    .child(
                        div()
                            .text_size(metrics::text_small(cx))
                            .text_color(p.muted)
                            .child(place),
                    )
                    .child(choices),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                let (id, row, column) = view.next_place(&places);
                view.go_to(id, sheet_format::Cells::cell(row, column), window, cx);
            }));
        FocusRow::new(("misspelled-focus", index), row, &self.checks_scroll)
            .tab_stop()
            .into_any_element()
    }
}

#[cfg(test)]
impl BookView {
    pub(crate) fn know_spelling(&mut self, text: &str, words: &[&str]) {
        let words = words.iter().map(|word| (*word).to_owned()).collect();
        let known = &mut self.spelling.known;
        known.insert((None, text.to_owned()), (words, None));
    }

    pub(crate) fn replace_misspelled(&mut self, index: usize, with: &str, cx: &mut Context<Self>) {
        let found = self.spelling.words[index].clone();
        self.replace_word(&found.places, &found.word, with, cx);
    }

    /// Each word with its places.
    pub(crate) fn misspelled(&self) -> Vec<(String, String)> {
        let words = self.spelling.words.iter().map(|found| {
            let places = found
                .places
                .iter()
                .map(|place| self.book.place_name(*place));
            (found.word.clone(), places.collect::<Vec<_>>().join(" "))
        });
        words.collect()
    }
}
