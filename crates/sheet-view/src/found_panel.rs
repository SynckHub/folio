//! The records that an AI found in documents, in the panel of the answers: what
//! was read, where a record comes from, and what is suggested.
use std::{collections::BTreeSet, ops::Range};

use gpui_kit::{prelude::*, *};
use sheet_core::{Id, Searched};
use sheet_format::{Answer, Find, Found, FoundRow, Input, Search};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{ButtonLabel as _, button, icon, primary_button},
};

use crate::{
    answers::file_name,
    answers_panel::{counted, note_line, part, row},
    book_view::{BookView, sentence},
    commands::Command,
    found::{Decision, Records, without_sources},
    l10n::{tr, tr_with},
};

/// As many suggestions are shown at once. The next ones follow.
const SHOWN: usize = 12;

impl BookView {
    /// The question of a table, and how far its documents were read.
    pub(crate) fn search_card(
        &self,
        id: Id,
        there: &Records,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let small = metrics::text_small(cx);
        let found = self.found_of(id);
        let warn = CommandFamily::Orange.color(p);
        let count = found.map_or(0, |found| {
            found.rows.iter().filter(|row| row.row.is_some()).count()
        });
        let title = match there.state {
            Searched::ToAsk => tr("found-to-ask"),
            Searched::OutOfDate => tr("found-old"),
            Searched::Done if count == 0 => tr("found-none"),
            Searched::Done => counted("found-count", &[("count", count)]),
        };
        let search = found.map(|found| &found.search);
        let read = search.filter(|_| there.state != Searched::ToAsk);
        let lines = read.map(read_lines);
        let (whole, rest) = lines.unwrap_or_default();
        let has_rest = !rest.is_empty();
        let left_out: Vec<Find> = found.map(left_out).unwrap_or_default();
        let find = match there.state {
            Searched::ToAsk => Some(tr("find-rows-now")),
            Searched::OutOfDate => Some(Command::FindAgain.label()),
            Searched::Done if has_rest => Some(tr("found-read-rest")),
            Searched::Done => None,
        };
        let is_open = self.answers.shows_left_out;
        part(p)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{} · {title}", self.section_label(id))),
            )
            .child(
                div()
                    .text_size(small)
                    .text_color(p.muted)
                    .child(match whole.is_empty() {
                        true => there.sought.text.clone(),
                        // They are named below.
                        false => without_sources(&there.sought.text).0,
                    }),
            )
            .children(
                there
                    .sought
                    .problem
                    .as_ref()
                    .map(|why| note_line(regular::WARNING, warn, sentence(why).into(), p, cx)),
            )
            .when(!whole.is_empty(), |part| {
                let line = tr_with("found-read-whole", "files", whole);
                part.child(div().text_size(small).text_color(p.muted).child(line))
            })
            .when(has_rest, |part| {
                let line = tr_with("found-not-read", "files", rest);
                part.child(note_line(regular::WARNING, warn, line, p, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(metrics::S8)
                    .when_some(
                        find.filter(|_| there.sought.problem.is_none()),
                        |line, find| {
                            line.child(
                                primary_button("found-find", p, cx)
                                    .label_text(find, cx)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.find_records(id, window, cx);
                                    })),
                            )
                        },
                    )
                    .child(
                        button("found-question", p, cx)
                            .label_text(tr("change-question"), cx)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.write_search(Some(id), window, cx);
                            })),
                    ),
            )
            .when(!left_out.is_empty(), |part| {
                let label = counted("found-left-out", &[("count", left_out.len())]);
                let glyph = match is_open {
                    true => regular::CHEVRON_DOWN,
                    false => regular::CHEVRON_RIGHT,
                };
                part.child(
                    row("found-left-out", p)
                        .aria_label(label.clone())
                        .aria_expanded(is_open)
                        .child(icon(glyph, metrics::SMALL_ICON, p.muted))
                        .child(div().text_size(small).child(label))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.answers.shows_left_out ^= true;
                            cx.notify();
                        })),
                )
            })
            .when(is_open, |part| {
                part.children(left_out.into_iter().enumerate().map(|(index, find)| {
                    let says = self.says(id, &find);
                    div()
                        .flex()
                        .items_center()
                        .gap(metrics::S8)
                        .child(
                            div()
                                .flex_1()
                                .min_w(Pixels::ZERO)
                                .text_size(small)
                                .child(says),
                        )
                        .child(
                            button(("found-back", index), p, cx)
                                .flex_shrink_0()
                                .label_text(tr("found-bring-back"), cx)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.decide(
                                        id,
                                        (None, find.clone()),
                                        Decision::Add,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                }))
            })
            .into_any_element()
    }

    /// The record where one is: the words that say it, and where they are.
    pub(crate) fn found_card(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let (id, at, there) = self.found_here()?;
        let (glyph, ink) = crate::answers::Sign::Confirmed.look(p);
        let card = part(p)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(tr_with(
                "found-row",
                "row",
                at.to_string(),
            )))
            .when(there.confirmed, |part| {
                part.child(note_line(glyph, ink, tr("answer-confirmed"), p, cx))
            })
            .child(self.found_source(id, &there.find, p, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(metrics::S8)
                    .pt(metrics::S2)
                    .when(!there.confirmed, |buttons| {
                        buttons.child(
                            primary_button("found-confirm", p, cx)
                                .label_text(Command::ConfirmAnswer.short_label(), cx)
                                .tooltip_with_action(
                                    Command::ConfirmAnswer.label(),
                                    &*Command::ConfirmAnswer.action(),
                                    None,
                                )
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.confirm_answers(window, cx);
                                })),
                        )
                    })
                    .child({
                        let find = there.find.clone();
                        button("found-delete", p, cx)
                            .label_text(tr("found-delete-row"), cx)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let of = (Some(at), find.clone());
                                view.decide(id, of, Decision::Delete, window, cx);
                            }))
                    }),
            );
        Some(card.into_any_element())
    }

    fn found_source(&self, id: Id, find: &Find, p: Palette, cx: &Context<Self>) -> AnyElement {
        let search = self.found_of(id).map(|found| &found.search);
        let (by, at) = search.map_or_else(Default::default, |s| (s.by.clone(), s.at.clone()));
        let source = Answer {
            quote: Some(find.quote.clone()),
            page: find.page,
            file: Some(find.file.clone()),
            by,
            at,
            ..Default::default()
        };
        self.source(&source, p, cx)
    }

    /// What is suggested for a table, each with what one can do.
    pub(crate) fn found_suggestions(
        &self,
        id: Id,
        p: Palette,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(found) = self.found_of(id) else {
            return Vec::new();
        };
        let mut open: Vec<&FoundRow> = found.rows.iter().filter(|row| row.is_open()).collect();
        // First the one of the row where one is, then those that are new, and then
        // the other rows of the table.
        let here = self.active().filter(|(of, ..)| *of == id);
        let here = here.map(|(_, row, _)| row);
        open.sort_by_key(|row| match row.row {
            Some(_) if row.row == here => 0,
            None => 1,
            Some(_) => 2,
        });
        let count = open.len();
        let shown = open.into_iter().take(SHOWN).enumerate();
        let mut cards: Vec<_> = shown
            .map(|(index, there)| self.suggestion(id, index, there, p, cx))
            .collect();
        if count > SHOWN {
            let more = counted("found-more", &[("count", count - SHOWN)]);
            cards.push(part(p).text_color(p.muted).child(more).into_any_element());
        }
        cards
    }

    fn suggestion(
        &self,
        id: Id,
        index: usize,
        there: &FoundRow,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let orange = CommandFamily::Orange.color(p);
        let (glyph, title, ink, find) = match (&there.now, there.gone) {
            (Some(now), _) => (
                regular::ARROW_COUNTERCLOCKWISE,
                tr("found-changed"),
                orange,
                now,
            ),
            (None, true) => (regular::SEARCH, tr("found-gone"), orange, &there.find),
            (None, false) => (regular::ADD, tr("found-new"), p.accent_ink, &there.find),
        };
        let (yes, no) = match (&there.now, there.gone) {
            (Some(_), _) => (
                (Decision::Change, "found-change"),
                (Decision::Keep, "found-keep"),
            ),
            (None, true) => (
                (Decision::Delete, "found-delete-row"),
                (Decision::Keep, "found-keep"),
            ),
            (None, false) => (
                (Decision::Add, "found-add"),
                (Decision::LeaveOut, "found-leave-out"),
            ),
        };
        let does = |decision: Decision| {
            let of = (there.row, find.clone());
            cx.listener(move |view, _: &ClickEvent, window, cx| {
                view.decide(id, of.clone(), decision, window, cx);
            })
        };
        let at = there.row.map(|at| {
            let column = self.first_found(id).unwrap_or(1);
            div()
                .id(("found-row", index))
                .role(Role::Button)
                .flex_none()
                .cursor_pointer()
                .text_size(metrics::text_small(cx))
                .text_color(p.muted)
                .hover(|row| row.text_color(p.ink))
                .child(tr_with("found-row", "row", at.to_string()))
                .on_click(cx.listener(move |view, _, window, cx| {
                    let cell = sheet_format::Cells::cell(at, column);
                    view.go_to(id, cell, window, cx);
                }))
        });
        let says = match (&there.now, there.row) {
            (Some(now), Some(at)) => self.changes(id, at, now, p),
            _ => vec![div().child(self.says(id, find)).into_any_element()],
        };
        part(p)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S6)
                    .child(icon(glyph, metrics::ICON, ink))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ink)
                            .child(title),
                    )
                    .children(at),
            )
            .children(says)
            .child(match there.gone {
                true => self.gone_words(find, p, cx),
                false => self.found_source(id, find, p, cx),
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(metrics::S8)
                    .pt(metrics::S2)
                    .child(
                        primary_button(("found-yes", index), p, cx)
                            .label_text(tr(yes.1), cx)
                            .on_click(does(yes.0)),
                    )
                    .child(
                        button(("found-no", index), p, cx)
                            .label_text(tr(no.1), cx)
                            .on_click(does(no.0)),
                    ),
            )
            .into_any_element()
    }

    /// The words that are not in the document any more.
    fn gone_words(&self, find: &Find, p: Palette, cx: &Context<Self>) -> AnyElement {
        div()
            .pl(metrics::S8)
            .border_l_2()
            .border_color(p.border)
            .text_size(metrics::text_small(cx))
            .text_color(p.muted)
            .line_through()
            .child(format!("“{}”", find.quote.trim()))
            .into_any_element()
    }

    /// What a record says, in the order of the columns.
    fn says(&self, id: Id, find: &Find) -> SharedString {
        let columns = self.book.section(id).map_or(&[][..], |s| s.columns());
        let values = columns.iter().filter_map(|column| {
            let text = find.values.get(&column.name)?;
            (!text.is_empty()).then(|| shown(&column.typed().read(text), text))
        });
        values.collect::<Vec<_>>().join(" · ").into()
    }

    /// Each value that would be another one, with what goes and what comes.
    fn changes(&self, id: Id, at: u32, now: &Find, p: Palette) -> Vec<AnyElement> {
        let columns = self.book.section(id).map_or(&[][..], |s| s.columns());
        let changed = self.book.unlike(id, at, now).into_iter();
        let lines = changed.map(|number| {
            let column = &columns[number as usize - 1];
            let old = self.book.shown_text(id, at, number);
            let new = &now.values[&column.name];
            let new = shown(&column.typed().read(new), new);
            let (text, gone, come) = told(&column.name, &old, &new);
            let gone = (
                gone,
                HighlightStyle {
                    color: Some(p.muted),
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                    ..Default::default()
                },
            );
            let come = (
                come,
                HighlightStyle {
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            );
            let looks = [gone, come]
                .into_iter()
                .filter(|(range, _)| !range.is_empty());
            div()
                .child(StyledText::new(text).with_highlights(looks.collect::<Vec<_>>()))
                .into_any_element()
        });
        lines.collect()
    }
}

fn left_out(found: &Found) -> Vec<Find> {
    let rows = found.rows.iter().filter(|row| row.left_out);
    rows.map(|row| row.find.clone()).collect()
}

/// A value as one reads it, which for some kinds is not how the file has it.
fn shown(value: &Input, written: &str) -> String {
    match value {
        Input::Text(text) => text.clone(),
        _ => written.to_owned(),
    }
}

/// The documents that were read whole, and those that were not, with what of
/// them is missing.
fn read_lines(search: &Search) -> (String, String) {
    let missing: BTreeSet<&str> = search
        .unread
        .iter()
        .map(|part| part.file.as_str())
        .collect();
    let whole = search.read.iter().map(String::as_str);
    let whole: Vec<&str> = whole
        .filter(|file| !missing.contains(file))
        .map(file_name)
        .collect();
    let rest = search.unread.iter().map(|part| {
        let name = file_name(&part.file);
        match (part.pages, &part.from) {
            (Some((first, last)), _) if first == last => format!("{name}, {first}"),
            (Some((first, last)), _) => format!("{name}, {first}–{last}"),
            (None, Some(from)) => format!("{name}, “{from}…”"),
            (None, None) => name.to_owned(),
        }
    });
    (whole.join(", "), rest.collect::<Vec<_>>().join("; "))
}

/// "By when: 30 45 days", with where the words are that go and that come.
fn told(name: &str, old: &str, new: &str) -> (String, Range<usize>, Range<usize>) {
    let words = |text: &str| -> Vec<String> { text.split_whitespace().map(Into::into).collect() };
    let (old, new) = (words(old), words(new));
    let same =
        |a: &mut dyn Iterator<Item = (&String, &String)>| a.take_while(|(a, b)| a == b).count();
    let start = same(&mut old.iter().zip(&new));
    let end = same(&mut old[start..].iter().rev().zip(new[start..].iter().rev()));
    let mut text = format!("{name}:");
    let mut add = |words: &[String]| {
        if !words.is_empty() {
            text.push(' ');
        }
        let from = text.len();
        text.push_str(&words.join(" "));
        from..text.len()
    };
    add(&old[..start]);
    let gone = add(&old[start..old.len() - end]);
    let come = add(&new[start..new.len() - end]);
    add(&new[new.len() - end..]);
    (text, gone, come)
}

#[cfg(test)]
mod tests {
    use super::told;

    #[test]
    fn only_the_words_that_change_are_marked() {
        for (old, new, whole, gone, come) in [
            (
                "30 days after it",
                "45 days after it",
                "Due: 30 45 days after it",
                "30",
                "45",
            ),
            ("", "Promptly", "Due: Promptly", "", "Promptly"),
            ("a b", "a b c", "Due: a b c", "", "c"),
            ("a a", "a", "Due: a a", "a", ""),
        ] {
            let (text, out, into) = told("Due", old, new);
            assert_eq!(
                (text.as_str(), &text[out], &text[into]),
                (whole, gone, come)
            );
        }
    }
}
