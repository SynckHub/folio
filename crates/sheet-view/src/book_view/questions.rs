//! The boxes in which one writes the question of a column, and says which
//! questions are to be answered.
use folio_format::Currency;
use gpui_kit::{
    component::{
        Disableable as _,
        input::{
            IndentInline, InputEvent, InputState, MoveDown, MoveUp, RopeExt as _, Textarea,
            TextareaState,
        },
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};
use sheet_core::Id;
use sheet_format::{Area, Attribute, Cells, Kind, Look};
use shell::{
    agent::Assistants,
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{ButtonLabel as _, button, icon, input, primary_button},
};

use super::{BookEvent, BookView, ask::Popup, sentence};
use crate::{
    agent::answerer,
    answers::Sign,
    answers_panel::counted,
    asking::{Scope, Which, asked},
    commands::Command,
    l10n::{tr, tr_with},
};

/// What the answers of a question are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    Of(Kind),
    Choice,
}

impl Holds {
    fn all(currency: Currency) -> [(Self, &'static str); 8] {
        [
            (Self::Of(Kind::Text), "kind-text"),
            (Self::Of(Kind::Number), "as-number"),
            (Self::Of(Kind::Money(currency)), "as-money"),
            (Self::Of(Kind::Percent), "as-percent"),
            (Self::Of(Kind::Date), "as-date"),
            (Self::Of(Kind::Time), "as-time"),
            (Self::Of(Kind::YesNo), "as-yes-no"),
            (Self::Choice, "answer-kind-choice"),
        ]
    }
}

/// The money of this place.
fn own_currency() -> Currency {
    let locale = sys_locale::get_locale().unwrap_or_default();
    Currency::new(crate::formats::currency_of(&locale)).expect("it is a known one")
}

/// What a column can hold, by its name, and what it says of itself then. Money stays what it is
/// `now`.
pub(super) fn kinds(now: Kind) -> Vec<(&'static str, Look)> {
    let money = match now {
        Kind::Money(_) => now,
        _ => Kind::Money(own_currency()),
    };
    let mut tick = of_kind(Kind::YesNo);
    tick.set_box();
    let kinds = [
        ("kind-text", Kind::Text),
        ("as-number", Kind::Number),
        ("as-money", money),
        ("as-percent", Kind::Percent),
        ("as-date", Kind::Date),
        ("as-time", Kind::Time),
        ("as-yes-no", Kind::YesNo),
    ];
    let kinds = kinds.into_iter().map(|(name, kind)| (name, of_kind(kind)));
    kinds.chain([("as-tick-box", tick)]).collect()
}

/// Writes the question of a column.
pub(super) struct QuestionBox {
    view: WeakEntity<BookView>,
    id: Id,
    /// The column, or the one before which a new one comes.
    column: u32,
    is_new: bool,
    has_question: bool,
    name: Entity<InputState>,
    text: Entity<TextareaState>,
    choices: Entity<InputState>,
    holds: Holds,
    /// Those that it can read, with their icons.
    columns: Vec<(SharedString, &'static str)>,
    /// The one of those offered that Enter takes.
    chosen: usize,
    problem: Option<SharedString>,
    _events: Vec<Subscription>,
}

impl BookView {
    pub(super) fn show_box(&mut self, content: AnyView, cx: &mut Context<Self>) {
        self.popup = Some((self.beside_selection(), Popup::Own(content), Vec::new()));
        self.notice = None;
        cx.notify();
    }

    /// Writes the question of the active column, or one for a new column beside
    /// it.
    pub(crate) fn write_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.active().filter(|(id, ..)| {
            let section = self.book.section(*id);
            section.is_ok_and(|section| section.table().is_some())
        });
        let Some((id, _, column)) = table else {
            self.notice = Some(tr("question-needs-table"));
            cx.notify();
            return;
        };
        let question = self.question_of(id, column);
        // An empty column without anything takes it, and any other stays.
        let is_free = question.is_none() && self.is_unused(id, column);
        let is_new = question.is_none() && !is_free;
        let columns = self.book.section(id).map_or(&[][..], |s| s.columns());
        let there = columns.get(column as usize - 1).filter(|_| !is_new);
        let look = there.map(|column| column.look.clone()).unwrap_or_default();
        let (name, text) = match (&question, there) {
            (Some(question), Some(column)) => (column.name.clone(), question.text.clone()),
            _ => (String::new(), String::new()),
        };
        let kind = there.map_or(Kind::Text, |column| column.typed().kind());
        let choices = look.get(Attribute::Choice).unwrap_or_default().to_owned();
        let holds = match choices.is_empty() {
            true => Holds::Of(kind),
            false => Holds::Choice,
        };
        let offered: Vec<_> = (1u32..)
            .zip(columns)
            .filter(|(number, _)| is_new || *number != column)
            .map(|(number, there)| {
                let glyph = match there.typed().is_file() {
                    true => regular::DOCUMENT,
                    false if self.question_of(id, number).is_some() => regular::QUESTION,
                    false => regular::TEXT_T,
                };
                (there.name.clone().into(), glyph)
            })
            .collect();
        // A new question is mostly about the document.
        let first = offered
            .iter()
            .find(|(_, glyph)| *glyph == regular::DOCUMENT);
        let example = match first {
            Some((name, _)) => tr_with("question-example-of", "column", name),
            None => tr("question-text-example"),
        };
        let view = cx.weak_entity();
        let content = cx.new(|cx| {
            let name = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(name)
                    .placeholder(tr("question-name-example"))
            });
            let words = cx.new(|cx| {
                let mut state = TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .submit_on_enter(true)
                    .placeholder(example);
                state.set_value(text, window, cx);
                state
            });
            let choices = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(choices)
                    .placeholder(tr("choices-example"))
            });
            let enter = |this: &mut QuestionBox,
                         _: &Entity<InputState>,
                         event: &InputEvent,
                         window: &mut Window,
                         cx: &mut Context<QuestionBox>| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save(window, cx);
                }
            };
            let events = vec![
                cx.subscribe_in(&name, window, enter),
                cx.subscribe_in(&choices, window, enter),
                cx.subscribe_in(&words, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.enter(window, cx);
                    }
                }),
                cx.observe(&words, |this: &mut QuestionBox, _, cx| {
                    this.chosen = 0;
                    cx.notify();
                }),
            ];
            name.update(cx, |name, cx| {
                name.focus(window, cx);
                name.select_all(window, cx);
            });
            QuestionBox {
                view,
                id,
                column: if is_new { column + 1 } else { column },
                is_new,
                has_question: question.is_some(),
                name,
                text: words,
                choices,
                holds,
                columns: offered,
                chosen: 0,
                problem: None,
                _events: events,
            }
        });
        self.show_box(content.into(), cx);
    }

    /// Whether nothing is in a column, nor said of it.
    fn is_unused(&self, id: Id, column: u32) -> bool {
        let Ok(section) = self.book.section(id) else {
            return false;
        };
        let there = &section.columns()[column as usize - 1];
        let is_named = !there.name.starts_with("Column");
        !is_named
            && there.look == Look::default()
            && self.book.column_formula(id, column).is_none()
            && (2..=section.size().0).all(|row| !self.book.is_filled(id, row, column))
    }

    /// Lets one say which questions are to be answered, with how many they are.
    pub(crate) fn choose_answers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut scopes = Vec::new();
        if let Some((id, _)) = self.range()
            && self.is_note(id)
        {
            let label = tr_with("ask-text", "name", self.section_label(id));
            scopes.push((label, Scope::Table(id)));
        } else if let Some((id, _)) = self.range()
            && !self.questions(id).is_empty()
        {
            let cells = self.selected_cells();
            let rows = self.book.section(id).map_or(0, |section| section.size().0);
            let is_part = cells
                .iter()
                .any(|cells| cells.row > 1 && cells.last_row - cells.row + 2 < rows);
            let here = Scope::Cells(id, cells);
            if is_part && asked(&self.book, &here, Which::All).count() > 0 {
                scopes.push((tr("ask-cells"), here));
            }
            if let Some((_, _, column)) = self.active()
                && self.question_of(id, column).is_some()
            {
                let name = self.column_name(id, column);
                let label = tr_with("ask-column", "name", name);
                scopes.push((label, Scope::Column(id, column)));
            }
            let label = tr_with("ask-table", "name", self.section_label(id));
            scopes.push((label, Scope::Table(id)));
        }
        let tables: Vec<Id> = self.book.doc().sections().map(|s| s.id).collect();
        let tables = tables.iter().filter(|id| self.asks(**id));
        let tables = tables.count();
        if tables == 0 {
            self.write_question(window, cx);
            return;
        }
        if tables > 1 || scopes.is_empty() {
            scopes.push((tr("ask-book"), Scope::Book));
        }
        // The least that has something to answer. One cell is mostly only where
        // somebody is.
        let count = |scope: &Scope| match scope {
            Scope::Cells(_, cells) if cells.iter().all(|cells| cells.is_single()) => 0,
            _ => asked(&self.book, scope, Which::Open).count(),
        };
        let chosen = scopes.iter().position(|(_, scope)| count(scope) > 0);
        let open = asked(&self.book, &scopes[scopes.len() - 1].1, Which::Open).count();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let view = cx.weak_entity();
        let content = cx.new(|_| AnswersBox {
            view,
            scopes,
            chosen: chosen.unwrap_or(0),
            also_answered: open == 0,
            focus,
        });
        self.show_box(content.into(), cx);
    }
}

impl QuestionBox {
    /// What follows the last open bracket before the caret, and where it starts
    /// in the text as the system counts.
    fn begun(&self, cx: &App) -> Option<(std::ops::Range<usize>, String)> {
        let state = self.text.read(cx);
        let text = state.text();
        let caret = text.position_to_offset(&state.cursor_position());
        let before = text.to_string();
        let before = before.get(..caret)?;
        let open = before
            .rfind('[')
            .filter(|at| !before[*at..].contains(']'))?;
        let units = |text: &str| text.encode_utf16().count();
        let range = units(&before[..open])..units(before);
        Some((range, before[open + 1..].to_lowercase()))
    }

    /// The columns that go on with what is written, or all of them.
    fn offered(&self, cx: &App) -> Vec<(SharedString, &'static str)> {
        let begun = self.begun(cx).map(|(_, begun)| begun);
        let begun = begun.unwrap_or_default();
        let columns = self.columns.iter();
        let fits = |(name, _): &&(SharedString, _)| name.to_lowercase().contains(begun.trim());
        columns.filter(fits).cloned().collect()
    }

    /// Writes the name of a column in brackets where the caret is.
    fn take(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.begun(cx).map(|(range, _)| range);
        self.text.update(cx, |state, cx| {
            state.focus(window, cx);
            let whole = format!("[{name}]");
            state.replace_text_in_range(range, &whole, window, cx);
        });
        cx.notify();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.view.clone();
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| view.close_popup(window, cx));
        });
    }

    /// Enter in the question, which is one line of the file.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.take_chosen(window, cx) {
            self.save(window, cx);
        }
    }

    /// Writes the column that is offered, if any is.
    fn take_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.begun(cx).is_none() {
            return false;
        }
        let chosen = self.offered(cx).get(self.chosen).cloned();
        if let Some((name, _)) = &chosen {
            self.take(name, window, cx);
        }
        chosen.is_some()
    }

    fn step(&mut self, down: bool, window: &Window, cx: &mut Context<Self>) {
        let is_in_text = self.text.focus_handle(cx).is_focused(window);
        let count = self.offered(cx).len();
        if is_in_text && count > 0 && self.begun(cx).is_some() {
            let step = if down { 1 } else { count - 1 };
            self.chosen = (self.chosen + step) % count;
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// The answers stay as what somebody typed.
    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, column) = (self.id, self.column);
        let _ = self.view.update(cx, |view, cx| {
            view.edit("step-column-question", cx, |book| {
                book.set_column_question(id, column, None)
            });
        });
        self.close(window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let written = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let (name, choices) = (written(&self.name), written(&self.choices));
        let text = self.text.read(cx).value();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let problem = match self.holds {
            _ if text.is_empty() => Some(tr("question-is-empty")),
            Holds::Choice if choices.is_empty() => Some(tr("question-needs-choices")),
            _ => None,
        };
        if problem.is_some() {
            self.problem = problem;
            cx.notify();
            return;
        }
        let (id, column, is_new, holds) = (self.id, self.column, self.is_new, self.holds);
        let done = self.view.update(cx, |view, cx| {
            let done = view.edit("step-column-question", cx, |book| {
                let has_name = !name.is_empty();
                if is_new {
                    book.add_column(id, column, has_name.then_some(&*name))?;
                } else if has_name && book.section(id)?.columns()[column as usize - 1].name != name
                {
                    book.rename_column(id, column, &name)?;
                }
                let kind = match holds {
                    Holds::Of(kind) => kind,
                    Holds::Choice => Kind::Text,
                };
                if book.section(id)?.columns()[column as usize - 1]
                    .typed()
                    .kind()
                    != kind
                {
                    book.set_column_look(id, column, &of_kind(kind))?;
                }
                let area = Area::Columns {
                    first: column,
                    last: column,
                };
                // What is the same stays as it is written.
                let there = book.section(id)?.columns()[column as usize - 1].clone();
                let choice = (holds == Holds::Choice).then_some(&*choices);
                if there.look.get(Attribute::Choice) != choice {
                    book.set_choice(id, area, choice)?;
                }
                match there.question.as_deref() == Some(&*text) {
                    true => Ok(()),
                    false => book.set_column_question(id, column, Some(&text)),
                }
            });
            match done {
                Some(()) => {
                    view.select_cells(id, Cells::cell(1, column), cx);
                    cx.emit(BookEvent::ShowAnswers);
                    None
                }
                None => view.notice.take(),
            }
        });
        match done {
            Ok(None) => self.close(window, cx),
            Ok(problem) => self.problem = problem,
            Err(_) => {}
        }
        cx.notify();
    }
}

/// What a column of this kind says of itself.
pub(crate) fn of_kind(kind: Kind) -> Look {
    let mut look = Look::default();
    look.set_kind(kind);
    // A format for numbers says nothing about a text.
    look.set(Attribute::Format, "none");
    look
}

/// What a column of documents says of itself.
pub(super) fn of_files() -> Look {
    let mut look = Look::default();
    look.set_file();
    look.set(Attribute::Format, "none");
    look
}

/// Adds lines to a menu.
type Lines = Box<dyn FnOnce(PopupMenu) -> PopupMenu>;

impl BookView {
    /// What a menu has for the selected answers and documents.
    pub(super) fn answer_items(&self, p: Palette, cx: &Context<Self>) -> Lines {
        let Some((id, row, column)) = self.active() else {
            return Box::new(|menu| menu);
        };
        if row == 1 {
            let is_table = self.sort_of(id) == Some(crate::shape::Sort::Table);
            let items = self.question_items(id, column, p, cx);
            return Box::new(move |menu| match is_table {
                true => items(menu).separator(),
                false => menu,
            });
        }
        if self.holds_files(id, column) {
            let has_one = self.document_here().is_some();
            return Box::new(move |mut menu| {
                if has_one {
                    menu = menu.item(Command::OpenDocument.menu_item(p));
                }
                menu.item(Command::ChooseFile.menu_item(p))
                    .item(Command::AddDocuments.menu_item(p))
                    .separator()
            });
        }
        if self.question_of(id, column).is_none() {
            return Box::new(|menu| menu);
        }
        let get = self.get_item(Scope::Cells(id, self.selected_cells()), p, cx);
        let there = self.book.is_filled(id, row, column)
            || self.sign_at((id, row, column)) == Some(Sign::NotFound);
        let mut commands = Vec::new();
        if self.can_confirm() {
            commands.push(Command::ConfirmAnswer);
        }
        if there {
            commands.push(Command::AskAgain);
        }
        if self.document_here().is_some() {
            commands.push(Command::OpenDocument);
        }
        Box::new(move |menu| {
            let menu = menu.when_some(get, PopupMenu::item);
            let add = |menu: PopupMenu, command: Command| menu.item(command.menu_item(p));
            commands.into_iter().fold(menu, add).separator()
        })
    }

    /// "Get 12 Answers", if so many are wanted.
    fn get_item(&self, scope: Scope, p: Palette, cx: &Context<Self>) -> Option<PopupMenuItem> {
        let count = asked(&self.book, &scope, Which::Open).count();
        let view = cx.weak_entity();
        let item = PopupMenuItem::new(counted("get-answers", &[("count", count)]))
            .icon(Command::GetAnswers.icon(p).expect("it has one").menu())
            .on_click(move |_, window, cx| {
                let _ = view.update(cx, |view, cx| {
                    view.ask_questions(scope.clone(), Which::Open, window, cx);
                });
            });
        (count > 0).then_some(item)
    }

    /// What the menu of a column has for its question.
    pub(super) fn question_items(
        &self,
        id: Id,
        column: u32,
        p: Palette,
        cx: &Context<Self>,
    ) -> Lines {
        if self.sort_of(id) != Some(crate::shape::Sort::Table) {
            return Box::new(|menu| menu);
        }
        if self.holds_files(id, column) {
            return Box::new(move |menu| {
                menu.item(Command::AddDocuments.menu_item(p))
                    .item(Command::ColumnQuestion.menu_item(p))
            });
        }
        let has_one = self.question_of(id, column).is_some();
        let get = self.get_item(Scope::Column(id, column), p, cx);
        Box::new(move |menu| {
            let change = match has_one {
                true => PopupMenuItem::new(tr("change-question"))
                    .action(Command::ColumnQuestion.action())
                    .icon(Command::ColumnQuestion.icon(p).expect("it has one").menu()),
                false => Command::ColumnQuestion.menu_item(p),
            };
            menu.when_some(get.filter(|_| has_one), PopupMenu::item)
                .item(change)
        })
    }
}

pub(super) fn label(text: SharedString, p: Palette, cx: &App) -> Div {
    div()
        .text_size(metrics::text_small(cx))
        .text_color(p.muted)
        .child(text)
}

pub(super) fn surface(
    id: &'static str,
    title: SharedString,
    width: f32,
    p: Palette,
    cx: &App,
) -> Stateful<Div> {
    shell::interaction::floating_surface(p)
        .id(id)
        .role(Role::Dialog)
        .aria_label(title.clone())
        .shadow_lg()
        .w(px(width))
        .p(metrics::S16)
        .flex()
        .flex_col()
        .gap(metrics::S12)
        .font_family(super::FAMILY)
        .text_size(metrics::text(cx))
        .text_color(p.ink)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
}

impl Render for QuestionBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let title = match self.has_question {
            false => tr("ask-question-title"),
            true => tr("change-question-title"),
        };
        let begun = self.begun(cx).is_some();
        let offered = self.offered(cx);
        let text = self.text.read(cx).value().to_lowercase();
        let chips = offered
            .into_iter()
            .enumerate()
            .map(|(index, (name, glyph))| {
                let is_chosen = begun && index == self.chosen;
                let is_read = text.contains(&format!("[{}]", name.to_lowercase()));
                let taken = name.clone();
                div()
                    .id(("question-column", index))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .flex()
                    .items_center()
                    .gap(metrics::S4)
                    .px(metrics::S6)
                    .h(px(22.))
                    .rounded(metrics::RADIUS)
                    .border_1()
                    .border_color(if is_chosen { p.accent } else { p.border })
                    .bg(if is_chosen || is_read {
                        p.selection
                    } else {
                        transparent_black()
                    })
                    .cursor_pointer()
                    .hover(|chip| chip.bg(p.hover))
                    .text_size(metrics::text_small(cx))
                    .child(icon(glyph, metrics::SMALL_ICON, p.muted))
                    .child(name)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.take(&taken, window, cx);
                    }))
            });
        let row = |text: &str, field: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(metrics::S4)
                .child(label(tr(text), p, cx))
                .child(field)
        };
        let currency = match self.holds {
            Holds::Of(Kind::Money(currency)) => currency,
            _ => own_currency(),
        };
        let kinds = Holds::all(currency).into_iter().enumerate();
        let kinds = kinds.map(|(index, (holds, name))| {
            let is_on = self.holds == holds;
            div()
                .id(("question-kind", index))
                .role(Role::RadioButton)
                .aria_label(tr(name))
                .aria_toggled(is_on.into())
                .flex_1()
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(metrics::RADIUS)
                .text_size(metrics::text_small(cx))
                .cursor_pointer()
                .map(|kind| match is_on {
                    true => kind
                        .bg(if p.dark { p.border } else { p.paper })
                        .shadow_sm()
                        .font_weight(FontWeight::MEDIUM),
                    false => kind
                        .text_color(p.muted)
                        .hover(|kind| kind.text_color(p.ink)),
                })
                .child(tr(name))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.holds = holds;
                    if holds == Holds::Choice {
                        this.choices.update(cx, |field, cx| field.focus(window, cx));
                    }
                    cx.notify();
                }))
        });
        surface("question-box", title, 500., p, cx)
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                this.step(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                this.step(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                let is_in_text = this.text.focus_handle(cx).is_focused(window);
                if is_in_text && this.take_chosen(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(row(
                "question-name",
                input(&self.name, cx)
                    .aria_label(tr("question-name"))
                    .into_any_element(),
            ))
            .child(
                row(
                    "question-text",
                    Textarea::new(&self.text)
                        .aria_label(tr("question-text"))
                        .text_size(metrics::text(cx))
                        .into_any_element(),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(metrics::S4)
                        .pt(metrics::S2)
                        .child(label(tr("question-reads"), p, cx).mr(metrics::S4))
                        .children(chips),
                ),
            )
            .child(row(
                "question-kind",
                div()
                    .flex()
                    .p(metrics::S2)
                    .rounded(metrics::RADIUS_POPOVER)
                    .bg(p.hover)
                    .children(kinds)
                    .into_any_element(),
            ))
            .when(self.holds == Holds::Choice, |content| {
                content.child(row(
                    "question-choices",
                    input(&self.choices, cx)
                        .aria_label(tr("question-choices"))
                        .into_any_element(),
                ))
            })
            .children(self.problem.clone().map(|problem| {
                div()
                    .text_size(metrics::text_small(cx))
                    .text_color(CommandFamily::Red.color(p))
                    .child(problem)
            }))
            .child(
                div()
                    .flex()
                    .gap(metrics::S8)
                    .when(self.has_question, |row| {
                        row.child(
                            button("question-remove", p, cx)
                                .label_text(tr("question-remove"), cx)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.remove(window, cx);
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        button("question-cancel", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child(
                        primary_button("question-done", p, cx)
                            .label_text(tr("done"), cx)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

/// Says which questions are to be answered.
pub(super) struct AnswersBox {
    view: WeakEntity<BookView>,
    scopes: Vec<(SharedString, Scope)>,
    chosen: usize,
    also_answered: bool,
    focus: FocusHandle,
}

impl AnswersBox {
    fn which(&self) -> Which {
        match self.also_answered {
            true => Which::Answered,
            false => Which::Open,
        }
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>, ask: bool) {
        let (view, which) = (self.view.clone(), self.which());
        let scope = self.scopes[self.chosen].1.clone();
        window.defer(cx, move |window, cx| {
            let _ = view.update(cx, |view, cx| {
                view.close_popup(window, cx);
                if ask {
                    view.ask_questions(scope, which, window, cx);
                }
            });
        });
    }
}

impl Render for AnswersBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::interface(cx);
        let Some(view) = self.view.upgrade() else {
            return div().into_any_element();
        };
        let small = metrics::text_small(cx);
        let found: Vec<_> = {
            let book = &view.read(cx).book;
            let scopes = self.scopes.iter();
            scopes
                .map(|(_, scope)| asked(book, scope, self.which()))
                .collect()
        };
        let is_choice = self.scopes.len() > 1;
        let rows = self.scopes.iter().zip(&found).enumerate();
        let rows = rows.map(|(index, ((name, _), asked))| {
            let is_on = index == self.chosen;
            div()
                .id(("ask-scope", index))
                .role(Role::RadioButton)
                .aria_label(name.clone())
                .aria_toggled(is_on.into())
                .h(px(28.))
                .px(metrics::S8)
                .flex()
                .items_center()
                .gap(metrics::S8)
                .rounded(metrics::RADIUS)
                .cursor_pointer()
                .hover(|row| row.bg(p.hover))
                .when(is_on && is_choice, |row| row.bg(p.selection))
                .when(is_choice, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .size(px(14.))
                            .rounded_full()
                            .border_1()
                            .border_color(if is_on { p.accent } else { p.muted })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_on, |mark| {
                                mark.child(div().size(px(8.)).rounded_full().bg(p.accent))
                            }),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(Pixels::ZERO)
                        .truncate()
                        .child(name.clone()),
                )
                .child(
                    div()
                        .text_size(small)
                        .text_color(p.muted)
                        .child(asked.count().to_string()),
                )
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.chosen = index;
                    if event.click_count() == 2 {
                        this.close(window, cx, true);
                    }
                    cx.notify();
                }))
        });
        let now = &found[self.chosen];
        let count = now.count();
        // How much is read, and who does it.
        let who = match now.documents.len() {
            0 => answerer(cx),
            documents => format!(
                "{} · {}",
                counted("documents-count", &[("count", documents)]),
                answerer(cx)
            ),
        };
        let preferences = &cx.global::<crate::Look>().assistants;
        let is_ready = cx.global::<Assistants>().used(preferences).is_some();
        let blocked = now.blocked.first().map(|(_, why)| {
            let many = counted("ask-blocked", &[("count", now.blocked.len())]);
            div()
                .text_size(small)
                .text_color(CommandFamily::Orange.color(p))
                .child(format!("{many} {}", sentence(why)))
        });
        let answered = self.also_answered;
        surface("answers-box", tr("ask-title"), 380., p, cx)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let last = this.scopes.len() - 1;
                match &*event.keystroke.key {
                    "enter" => this.close(window, cx, true),
                    "down" => this.chosen = (this.chosen + 1).min(last),
                    "up" => this.chosen = this.chosen.saturating_sub(1),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(div().flex().flex_col().gap(px(1.)).children(rows))
            .child(
                div()
                    .id("ask-also")
                    .role(Role::CheckBox)
                    .aria_label(tr("ask-also-answered"))
                    .aria_toggled(answered.into())
                    .px(metrics::S8)
                    .flex()
                    .items_center()
                    .gap(metrics::S8)
                    .cursor_pointer()
                    .child(super::ask::check_box(answered, p))
                    .child(div().text_size(small).child(tr("ask-also-answered")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.also_answered = !this.also_answered;
                        cx.notify();
                    })),
            )
            .children(blocked)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S8)
                    .child(
                        div()
                            .flex_1()
                            .min_w(Pixels::ZERO)
                            .truncate()
                            .text_size(small)
                            .text_color(p.muted)
                            .child(who),
                    )
                    .child(
                        button("answers-cancel", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close(window, cx, false);
                            })),
                    )
                    .child(match is_ready {
                        true => primary_button("answers-ask", p, cx)
                            .disabled(count == 0)
                            .label_text(counted("get-answers", &[("count", count)]), cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close(window, cx, true);
                            })),
                        false => primary_button("answers-set-up", p, cx)
                            .label_text(tr("ask-set-up"), cx)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close(window, cx, true);
                            })),
                    }),
            )
            .into_any_element()
    }
}
