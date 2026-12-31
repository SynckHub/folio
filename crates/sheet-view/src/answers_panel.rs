//! The panel of the answers: how a run goes, the answer that is selected with
//! where it comes from, and what is left to look at.
use chrono::Utc;
use fluent_bundle::FluentArgs;
use gpui_kit::{component::Disableable as _, prelude::*, *};
use sheet_core::{Id, Question, State, Wanted};
use sheet_format::Answer;
use shell::{
    comments::CommentTime,
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    scrollbar::PanelList,
    widgets::{ButtonLabel as _, button, icon, primary_button, tooltip},
};

use crate::{
    answers::{Check, Sign, file_glyph, file_name, reasons},
    asking::{Asked, Over, Place, Progress, Run, Scope, Which, asked},
    book_view::{BookView, SIGN, sentence},
    commands::Command,
    l10n::{tr, tr_args, tr_with},
};

/// As many reasons why questions failed are named.
const REASONS: usize = 6;

/// A text with numbers in it.
pub(crate) fn counted(key: &str, counts: &[(&'static str, usize)]) -> SharedString {
    let mut args = FluentArgs::new();
    for (name, count) in counts {
        args.set(*name, *count);
    }
    tr_args(key, &args)
}

/// "300 answers from 100 documents".
pub(crate) fn amount(asked: &Asked) -> SharedString {
    let counts = [
        ("count", asked.count()),
        ("documents", asked.documents.len()),
    ];
    match asked.documents.len() {
        0 => counted("answers-count", &counts),
        _ => counted("answers-from-documents", &counts),
    }
}

impl Sign {
    /// Its icon, with a colour that says how much it wants to be seen.
    pub fn look(self, p: Palette) -> (&'static str, Hsla) {
        let quiet = p.muted.opacity(if p.dark { 0.75 } else { 0.7 });
        match self {
            Self::Question => (regular::QUESTION, p.muted),
            Self::Key => (regular::TAG, p.muted),
            Self::Related => (regular::LINK, p.muted),
            Self::Document(glyph) => (glyph, p.muted),
            Self::ToAsk => (regular::QUESTION, quiet),
            Self::Waiting => (regular::QUESTION, p.accent_ink),
            Self::AtWork => (regular::MORE_HORIZONTAL, p.accent_ink),
            Self::OutOfDate => (
                regular::ARROW_COUNTERCLOCKWISE,
                CommandFamily::Orange.color(p),
            ),
            Self::NotFound => (regular::SEARCH, p.muted),
            Self::NoSource => (regular::EYE, CommandFamily::Orange.color(p)),
            Self::Confirmed => (regular::CHECKMARK, quiet),
            Self::Typed => (regular::EDIT, quiet),
        }
    }
}

impl Check {
    fn look(self, p: Palette) -> (&'static str, Hsla) {
        match self {
            Self::OutOfDate => Sign::OutOfDate.look(p),
            Self::NoSource => Sign::NoSource.look(p),
            Self::NotFound => Sign::NotFound.look(p),
            Self::Numbers => (regular::WARNING, CommandFamily::Orange.color(p)),
            Self::Unconfirmed => (regular::CHECKMARK_CIRCLE, p.muted),
        }
    }
}

impl BookView {
    pub(crate) fn answers_panel(&mut self, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let tables = self.book.doc().sections().map(|section| section.id);
        let has_questions = tables
            .collect::<Vec<_>>()
            .into_iter()
            .any(|id| self.has_questions(id));
        if !has_questions {
            return self.no_questions(p, cx);
        }
        // What was found is said below, and needs no card of its own.
        let run = self.asking.as_ref().filter(|run| !run.is_said());
        let search = match self.asking.as_ref().is_some_and(Run::is_going) {
            true => None,
            false => self.search_here(),
        };
        let run = run.map(|run| self.run_card(run, p, cx));
        let answer = self.question_here();
        let answer = answer.map(|(question, row)| self.answer_card(&question, row, p, cx));
        let answer = answer.or_else(|| self.note_card(p, cx));
        let answer = answer.or_else(|| self.found_card(p, cx));
        let suggested = search.map(|id| self.found_suggestions(id, p, cx));
        let search = search.and_then(|id| Some((id, self.records_of(id)?)));
        let search = search.map(|(id, there)| self.search_card(id, &there, p, cx));
        let list = div()
            .id("answers-list")
            .flex()
            .flex_col()
            .text_color(p.ink)
            .children(run)
            .children(search)
            .children(answer)
            .children(suggested.into_iter().flatten())
            .child(self.to_check_list(p, cx));
        PanelList::new("answers", list)
            .tracked(&self.answers.scroll)
            .into_any_element()
    }

    fn no_questions(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let does = |id: &'static str, command: Command| {
            button(id, p, cx)
                .label_text(command.label(), cx)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.run(command, window, cx);
                }))
        };
        part(p)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(metrics::S8)
                    .child(does("answers-find", Command::FindRows))
                    .child(does("answers-question", Command::ColumnQuestion)),
            )
            .into_any_element()
    }

    // A run ------------------------------------------------------------------------

    fn run_card(&self, run: &Run, p: Palette, cx: &Context<Self>) -> AnyElement {
        let small = metrics::text_small(cx);
        let line = |text: SharedString| {
            let line = div().flex_1().min_w(Pixels::ZERO);
            line.font_weight(FontWeight::MEDIUM).child(text)
        };
        let head = div().flex().items_center().gap(metrics::S8);
        let part = part(p);
        let Some(over) = &run.over else {
            let label = progress(run);
            let share = share(run);
            return part
                .child(
                    head.child(line(label.clone())).child(
                        button("answers-stop", p, cx)
                            .label_text(tr("answers-stop"), cx)
                            .on_click(cx.listener(|view, _, _, cx| view.stop_asking(cx))),
                    ),
                )
                .child(
                    div()
                        .id("answers-progress")
                        .role(Role::ProgressIndicator)
                        .aria_label(label)
                        .h(px(4.))
                        .rounded_full()
                        .bg(p.selection)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(p.accent)
                                .w(relative(share)),
                        ),
                )
                .into_any_element();
        };
        let mut said = Vec::new();
        let added: u32 = run.searches.iter().filter_map(|search| search.added).sum();
        if !run.searches.is_empty() {
            said.push(counted("found-added", &[("count", added as usize)]));
        }
        if run.answered > 0 || run.searches.is_empty() {
            said.push(counted("answers-answered", &[("count", run.answered)]));
        }
        if !run.not_found.is_empty() {
            said.push(counted(
                "answers-missing",
                &[("count", run.not_found.len())],
            ));
        }
        if !run.failed.is_empty() {
            said.push(counted("answers-failed", &[("count", run.failed.len())]));
        }
        let said = said.iter().map(SharedString::to_string);
        let said = said.collect::<Vec<_>>().join(", ");
        let goes_on = matches!(over, Over::Stopped | Over::Failed(_)) || !run.failed.is_empty();
        let title: SharedString = match over {
            Over::Done => said.clone().into(),
            Over::Stopped => tr("answers-stopped"),
            Over::Failed(_) => tr("answers-broke"),
        };
        let why = match over {
            Over::Done => None,
            Over::Stopped => Some(said),
            Over::Failed(why) => Some(format!("{} {said}", sentence(why))),
        };
        let rows = reasons(&run.failed).into_iter().take(REASONS).enumerate();
        part.child(
            head.child(line(title))
                .when(goes_on, |head| {
                    let mut scopes = run.asked_for.clone();
                    // What is in the table already is not found again.
                    let is_over = |id: Id| run.searches.iter().any(|s| s.id == id && s.is_whole);
                    scopes.retain(
                        |(scope, _)| !matches!(scope, Scope::Records(id, _) if is_over(*id)),
                    );
                    head.child(
                        button("answers-go-on", p, cx)
                            .label_text(tr("answers-go-on"), cx)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                for (scope, which) in scopes.clone() {
                                    view.ask_questions(scope, which, window, cx);
                                }
                            })),
                    )
                })
                .child(
                    button("answers-close", p, cx)
                        .w(metrics::control(cx))
                        .p(Pixels::ZERO)
                        .accessibility_label(tr("close"))
                        .child(icon(regular::DISMISS, metrics::SMALL_ICON, p.muted))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.asking = None;
                            view.forget_signs();
                            cx.notify();
                        })),
                ),
        )
        .children(why.map(|why| div().text_size(small).text_color(p.muted).child(why)))
        .children(rows.map(|(index, (why, places))| self.reason(index, &why, places, p, cx)))
        .when(!run.not_found.is_empty(), |part| {
            let (count, places) = (run.not_found.len(), run.not_found.clone());
            let label = counted("answers-show-missing", &[("count", count)]);
            part.child(
                row("answers-missing", p)
                    .aria_label(label.clone())
                    .child(icon(regular::SEARCH, metrics::SMALL_ICON, p.muted))
                    .child(div().text_size(small).child(label))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.go_to_places(&places, window, cx);
                    })),
            )
        })
        .into_any_element()
    }

    /// Why some questions have no answer, which leads to them.
    fn reason(
        &self,
        index: usize,
        why: &str,
        places: Vec<Place>,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let count = places.len();
        let why: SharedString = sentence(why).into();
        row(("answers-reason", index), p)
            .items_start()
            .aria_label(why.clone())
            .child(div().flex_none().pt(px(4.)).child(icon(
                regular::WARNING,
                metrics::SMALL_ICON,
                CommandFamily::Orange.color(p),
            )))
            .child(
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .text_size(metrics::text_small(cx))
                    .child(why),
            )
            .when(count > 1, |row| row.child(number(count, p, cx)))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.go_to_places(&places, window, cx);
            }))
            .into_any_element()
    }

    // An answer --------------------------------------------------------------------

    fn answer_card(
        &self,
        question: &Question,
        row: u32,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = question.id;
        let small = metrics::text_small(cx);
        let name = self.column_name(id, question.column);
        let title = div()
            .flex()
            .items_center()
            .gap(metrics::S6)
            .child(icon(regular::QUESTION, metrics::ICON, p.muted))
            .child(
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            );
        let asks = div()
            .text_size(small)
            .text_color(p.muted)
            .child(question.text.clone());
        if row == 1 {
            return self.column_card(question, part(p).child(title).child(asks), p, cx);
        }
        let there = self.book.answered(question, row);
        let sign = self.sign_at((id, row, question.column));
        // What a person typed has another source, or none.
        let is_theirs = there.state == State::ByPerson && sign == Some(Sign::Typed);
        let source = there
            .source
            .filter(|_| there.state != State::ToAsk && !is_theirs);
        let quoted = source.and_then(|source| source.file.as_deref());
        let value = self.book.shown_text(id, row, question.column);
        let has_answer = there.state != State::ToAsk;
        let shown = match there.state {
            State::NotFound => Some((tr("answer-not-found"), p.muted)),
            _ if value.is_empty() => {
                let missing = there.source.is_some_and(|source| source.not_found);
                missing.then(|| (tr("answer-not-found"), p.muted))
            }
            _ => Some((value.into(), p.ink)),
        };
        let blocked = match self.book.wanted(question, row, true) {
            Wanted::Blocked(why) => Some(why),
            _ => there.problem.clone().filter(|_| question.files.is_empty()),
        };
        let said = sign.filter(|sign| *sign != Sign::NotFound);
        part(p)
            .child(title)
            .child(asks)
            .children(shown.map(|(value, ink)| {
                div()
                    .text_size(metrics::text(cx) + px(2.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ink)
                    .child(value)
            }))
            .children(said.and_then(|sign| {
                let (glyph, ink) = sign.look(p);
                Some(note_line(glyph, ink, sign.label()?, p, cx))
            }))
            .children(blocked.map(|why| {
                let ink = CommandFamily::Orange.color(p);
                note_line(regular::WARNING, ink, sentence(&why).into(), p, cx)
            }))
            .children(source.map(|source| self.source(source, p, cx)))
            .child(self.what_it_read(question, row, quoted, p, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(metrics::S8)
                    .pt(metrics::S2)
                    .when(
                        has_answer && !matches!(sign, Some(Sign::Confirmed | Sign::Typed)),
                        |buttons| {
                            let label = Command::ConfirmAnswer.short_label();
                            buttons.child(
                                primary_button("answer-confirm", p, cx)
                                    .label_text(label.clone(), cx)
                                    .tooltip_with_action(
                                        Command::ConfirmAnswer.label(),
                                        &*Command::ConfirmAnswer.action(),
                                        None,
                                    )
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.confirm_answers(window, cx);
                                    })),
                            )
                        },
                    )
                    .child({
                        let is_asked = matches!(sign, Some(Sign::Waiting | Sign::AtWork));
                        let label = match has_answer {
                            true => Command::AskAgain.label(),
                            false => tr("answer-get"),
                        };
                        let control = match has_answer {
                            true => button("answer-ask", p, cx),
                            false => primary_button("answer-ask", p, cx),
                        };
                        control
                            .label_text(label, cx)
                            .disabled(is_asked || question.problem.is_some())
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.ask_again(window, cx);
                            }))
                    }),
            )
            .into_any_element()
    }

    /// The text of the report where one is: what was asked, how things are with
    /// it, and what it reads.
    fn note_card(&self, p: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let id = self.note_here()?;
        let noted = self.book.noted(id)?;
        let small = metrics::text_small(cx);
        let (glyph, _) = SIGN;
        let title = div()
            .flex()
            .items_center()
            .gap(metrics::S6)
            .child(icon(glyph, metrics::ICON, p.muted))
            .child(
                div()
                    .flex_1()
                    .min_w(Pixels::ZERO)
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.section_label(id)),
            );
        let sign = self.sign_at((id, 1, 1));
        let numbers = match noted.state {
            State::Answered => self.book.numbers_from_nowhere(id),
            _ => None,
        };
        let source = noted.source.filter(|_| sign != Some(Sign::Typed));
        let can_confirm =
            noted.state != State::ToAsk && !matches!(sign, Some(Sign::Confirmed | Sign::Typed));
        let warn = CommandFamily::Orange.color(p);
        let warnings = [noted.problem.clone(), numbers].into_iter().flatten();
        let warnings =
            warnings.map(|why| note_line(regular::WARNING, warn, sentence(&why).into(), p, cx));
        let reads = noted.reads.iter().enumerate().map(|(index, read)| {
            let (read, name) = (*read, self.section_label(*read));
            row(("note-read", index), p)
                .py(px(1.))
                .text_size(small)
                .aria_label(name.clone())
                .child(icon(regular::TABLE, metrics::SMALL_ICON, p.muted))
                .child(div().flex_1().min_w(Pixels::ZERO).truncate().child(name))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.go_to(read, sheet_format::Cells::cell(1, 1), window, cx);
                }))
        });
        let card = part(p)
            .child(title)
            .child(
                div()
                    .text_size(small)
                    .text_color(p.muted)
                    .child(noted.question.to_owned()),
            )
            .children(sign.and_then(|sign| {
                let (glyph, ink) = sign.look(p);
                Some(note_line(glyph, ink, sign.label()?, p, cx))
            }))
            .children(warnings)
            .children(source.map(|source| self.source(source, p, cx)))
            .child(div().flex().flex_col().children(reads))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(metrics::S8)
                    .pt(metrics::S2)
                    .when(can_confirm, |buttons| {
                        let label = Command::ConfirmAnswer.short_label();
                        buttons.child(
                            primary_button("note-confirm", p, cx)
                                .label_text(label, cx)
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
                        let label = match noted.state {
                            State::ToAsk => tr("note-write"),
                            // What a person wrote is only lost if they say so.
                            State::ByPerson => tr("note-replace"),
                            _ => Command::AskAgain.label(),
                        };
                        let control = match noted.state {
                            State::ToAsk => primary_button("note-ask", p, cx),
                            _ => button("note-ask", p, cx),
                        };
                        let is_asked = matches!(sign, Some(Sign::Waiting | Sign::AtWork));
                        control
                            .label_text(label, cx)
                            .disabled(is_asked || noted.problem.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.ask_questions(Scope::Table(id), Which::All, window, cx);
                            }))
                    }),
            );
        Some(card.into_any_element())
    }

    /// The words that show an answer, where they are, and who found them.
    pub(crate) fn source(&self, source: &Answer, p: Palette, cx: &Context<Self>) -> AnyElement {
        let small = metrics::text_small(cx);
        let quote = source.quote.as_ref().map(|quote| {
            div()
                .pl(metrics::S8)
                .border_l_2()
                .border_color(p.accent.opacity(0.6))
                .child(format!("“{}”", quote.trim()))
        });
        let file = source.file.clone().map(|path| {
            let label = file_label(&path, source.page);
            let opened = path.clone();
            row("answer-document", p)
                .aria_label(label.clone())
                .tooltip(move |window, cx| tooltip(path.clone(), cx).build(window, cx))
                .child(icon(file_glyph(&opened), metrics::ICON, p.muted))
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .truncate()
                        .text_size(small)
                        .child(label),
                )
                .child(icon(regular::OPEN, metrics::SMALL_ICON, p.muted))
                .on_click(cx.listener(move |view, _, _, cx| view.open_document(&opened, cx)))
        });
        let when = CommentTime::rfc3339(&source.at).label(Utc::now());
        let who = match source.by.is_empty() {
            true => when.to_string(),
            false => format!("{} · {when}", source.by),
        };
        div()
            .flex()
            .flex_col()
            .gap(metrics::S6)
            .children(quote)
            .children(file)
            .children(
                source
                    .note
                    .clone()
                    .map(|note| div().text_size(small).child(note)),
            )
            .child(
                div()
                    .text_size(metrics::text_caption(cx))
                    .text_color(p.muted)
                    .child(who),
            )
            .into_any_element()
    }

    /// The values and documents of the record that a question reads.
    fn what_it_read(
        &self,
        question: &Question,
        row_of: u32,
        quoted: Option<&str>,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = question.id;
        let caption = metrics::text_small(cx);
        // The document of the quote is above already.
        let read = question.reads.iter().enumerate().filter(|(_, column)| {
            quoted.is_none() || self.book.path_in(id, row_of, **column).as_deref() != quoted
        });
        let rows = read.map(|(index, column)| {
            let path = match question.files.contains(column) {
                true => self.book.path_in(id, row_of, *column),
                false => None,
            };
            let value: SharedString = match &path {
                Some(path) => file_name(path).to_owned().into(),
                None => self.book.shown_text(id, row_of, *column).into(),
            };
            let line = row(("answer-read", index), p)
                .py(px(1.))
                .aria_label(value.clone())
                .child(
                    div()
                        .w(px(84.))
                        .flex_none()
                        .truncate()
                        .text_color(p.muted)
                        .child(self.column_name(id, *column)),
                )
                .child(div().flex_1().min_w(Pixels::ZERO).truncate().child(value));
            let column = *column;
            line.on_click(cx.listener(move |view, _, window, cx| match &path {
                Some(path) => view.open_document(path, cx),
                None => {
                    let cell = sheet_format::Cells::cell(row_of, column);
                    view.go_to(id, cell, window, cx);
                }
            }))
        });
        div()
            .flex()
            .flex_col()
            .text_size(caption)
            .children(rows)
            .into_any_element()
    }

    /// The question of a whole column.
    fn column_card(
        &self,
        question: &Question,
        part: Div,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let scope = Scope::Column(question.id, question.column);
        let open = asked(&self.book, &scope, Which::Open);
        part.children(question.problem.as_ref().map(|why| {
            let ink = CommandFamily::Orange.color(p);
            note_line(regular::WARNING, ink, sentence(why).into(), p, cx)
        }))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(metrics::S8)
                .when(open.count() > 0, |buttons| {
                    let count = [("count", open.count())];
                    buttons.child(
                        primary_button("column-ask", p, cx)
                            .label_text(counted("get-answers", &count), cx)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.ask_questions(scope.clone(), Which::Open, window, cx);
                            })),
                    )
                })
                .child(
                    button("column-question", p, cx)
                        .label_text(tr("change-question"), cx)
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.run(Command::ColumnQuestion, window, cx);
                        })),
                ),
        )
        .into_any_element()
    }

    pub(crate) fn column_name(&self, id: Id, column: u32) -> SharedString {
        let section = self.book.section(id).ok();
        let column = section.and_then(|section| section.columns().get(column as usize - 1));
        column
            .map(|column| column.name.clone().into())
            .unwrap_or_default()
    }

    // What is left -------------------------------------------------------------------

    fn to_check_list(&self, p: Palette, cx: &Context<Self>) -> AnyElement {
        let list = self.to_check();
        let open = self.wanted_answers();
        let is_busy = self.asking.as_ref().is_some_and(Run::is_going);
        let step = |id: &'static str, glyph, command: Command| {
            button(id, p, cx)
                .w(metrics::control(cx))
                .p(Pixels::ZERO)
                .disabled(list.is_empty())
                .accessibility_label(command.label())
                .tooltip_with_action(command.label(), &*command.action(), None)
                .child(icon(glyph, metrics::SMALL_ICON, p.ink))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.run(command, window, cx);
                }))
        };
        let head = div()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("answers-to-check")),
            )
            .child(step(
                "answers-before",
                regular::CHEVRON_UP,
                Command::PreviousAnswer,
            ))
            .child(step(
                "answers-after",
                regular::CHEVRON_DOWN,
                Command::NextAnswer,
            ));
        let rows = Check::ALL.into_iter().filter_map(|check| {
            let count = list.iter().filter(|(of, _)| *of == check).count();
            let (glyph, ink) = check.look(p);
            let line = row(("answers-check", check as usize), p)
                .aria_label(check.label())
                .child(icon(glyph, metrics::ICON, ink))
                .child(div().flex_1().child(check.label()))
                .child(number(count, p, cx))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.go_to_check(true, Some(check), window, cx);
                }));
            (count > 0).then_some(line)
        });
        let rows: Vec<_> = rows.collect();
        let nothing = rows.is_empty() && open.count() == 0;
        part(p)
            .border_b_0()
            .when(!list.is_empty(), |part| part.child(head))
            .child(div().flex().flex_col().children(rows))
            .when(open.count() > 0 && !is_busy, |part| {
                part.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(metrics::S8)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(120.))
                                .text_size(metrics::text_small(cx))
                                .text_color(p.muted)
                                .child(tr_with("answers-open", "answers", amount(&open))),
                        )
                        .child(
                            button("answers-get", p, cx)
                                .label_text(tr("answers-get-all"), cx)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.ask_questions(Scope::Book, Which::Open, window, cx);
                                })),
                        ),
                )
            })
            .when(nothing && !is_busy, |part| {
                part.child(div().text_color(p.muted).child(tr("answers-all-checked")))
            })
            .into_any_element()
    }
}

/// "42 of 300".
pub(crate) fn progress(run: &Run) -> SharedString {
    match run.finding() {
        Some(Progress::Choosing) => return tr("found-choosing"),
        Some(Progress::Dividing) => return tr("answers-preparing"),
        Some(Progress::Reading(done, total)) => {
            return counted("found-reading", &[("done", done), ("total", total)]);
        }
        None if run.is_preparing() => return tr("answers-preparing"),
        None => {}
    }
    counted(
        "answers-progress",
        &[("done", run.done()), ("total", run.total)],
    )
}

fn share(run: &Run) -> f32 {
    let (done, total) = match run.finding() {
        Some(Progress::Reading(done, total)) => (done, total),
        Some(_) => (0, 1),
        None => (run.done(), run.total),
    };
    done as f32 / total.max(1) as f32
}

fn file_label(path: &str, page: Option<u32>) -> SharedString {
    let name = file_name(path);
    match page {
        Some(page) => {
            let mut args = FluentArgs::new();
            args.set("file", name.to_owned());
            args.set("page", page);
            tr_args("answer-page", &args)
        }
        None => name.to_owned().into(),
    }
}

/// A part of the panel, with a line under it.
pub(crate) fn part(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(metrics::S8)
        .px(metrics::PANEL_PAD)
        .py(metrics::S12)
        .border_b_1()
        .border_color(p.border)
}

/// Something that leads somewhere. It stands as wide as the text of its part,
/// and its shade goes a little over it.
pub(crate) fn row(id: impl Into<ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .mx(-metrics::S6)
        .px(metrics::S6)
        .py(metrics::S4)
        .rounded(metrics::RADIUS)
        .flex()
        .items_center()
        .gap(metrics::S8)
        .role(Role::Button)
        .tab_stop(true)
        .cursor_pointer()
        .hover(|row| row.bg(p.hover))
        .focus_visible(|row| row.bg(p.hover))
}

fn number(count: usize, p: Palette, cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(metrics::text_small(cx))
        .text_color(p.muted)
        .child(count.to_string())
}

pub(crate) fn note_line(
    glyph: &'static str,
    ink: Hsla,
    text: SharedString,
    p: Palette,
    cx: &App,
) -> Div {
    div()
        .flex()
        .items_start()
        .gap(metrics::S6)
        .text_size(metrics::text_small(cx))
        .text_color(p.ink)
        .child(
            div()
                .flex_none()
                .pt(px(4.))
                .child(icon(glyph, metrics::SMALL_ICON, ink)),
        )
        .child(div().flex_1().min_w(Pixels::ZERO).child(text))
}
