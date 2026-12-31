//! What a report is made of, in the panel beside the page: a table that one makes by choosing, a
//! text that an assistant writes, or a question in SQL.
use std::rc::Rc;

use gpui_kit::{
    component::{
        Selectable as _,
        button::Button,
        input::{InputEvent, Textarea, TextareaState},
        menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};
use sheet_core::{
    Id, Kind,
    pivot::{Asked, BLANK, Field, Filter, First, Item, Of, Order, Part, Pivot, Show, Sum, Value},
};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    panels::tools,
    widgets::{ButtonLabel as _, MenuTrigger as _, button, icon, primary_button, tall_menu},
};

use super::{
    BookEvent, BookView,
    ask::{Question, check_box},
};
use crate::{
    asking::{Scope, Which},
    commands::Command,
    l10n::{tr, tr_with},
};

const VALUE_ROW: Pixels = px(26.);
/// So many values are seen at once.
const SEEN_VALUES: usize = 10;

#[derive(Default)]
pub(super) struct ReportPanel {
    /// The report whose question is seen in SQL, though it can be chosen.
    in_sql: Option<Id>,
    /// The column whose values are listed, to leave some out.
    leaving: Option<(Id, Of)>,
    /// What there is of it, for one state of the book.
    values: Option<(u64, String, Of, Rc<[Item]>)>,
    lines: Option<Lines>,
}

/// The question as text. It is taken when one goes on with something else.
struct Lines {
    input: Entity<TextareaState>,
    /// The report that it is of, and what it said when it was shown.
    shown: Option<(Id, String)>,
    _watched: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Table,
    Text,
    Sql,
}

impl Way {
    const ALL: [(Self, &str); 3] = [
        (Self::Table, "report-table"),
        (Self::Text, "report-text"),
        (Self::Sql, "report-sql"),
    ];
}

fn totals_of(pivot: &mut Pivot, command: Command) -> &mut bool {
    match command {
        Command::TotalsBelow => &mut pivot.totals.below,
        Command::TotalsGroups => &mut pivot.totals.groups,
        _ => &mut pivot.totals.right,
    }
}

pub(super) fn part_name(part: Part) -> SharedString {
    tr(match part {
        Part::Whole => "part-day",
        Part::MonthOfYear => "part-month-of-year",
        Part::Month => "part-month",
        Part::Quarter => "part-quarter",
        Part::Year => "part-year",
    })
}

fn sum_name(sum: Sum) -> SharedString {
    tr(match sum {
        Sum::Sum => "total-sum",
        Sum::Count => "total-count",
        Sum::Average => "total-average",
        Sum::Most => "total-max",
        Sum::Least => "total-min",
    })
}

/// What a value is called if nobody names it.
fn usual_name(value: &Value) -> String {
    let of = || value.column.clone().unwrap_or_default();
    let name = match (value.show, value.sum) {
        (Show::Share, _) if value.column.is_none() => tr("value-share-count"),
        (Show::Running, _) if value.column.is_none() => tr("value-running-count"),
        (Show::Share, _) => tr_with("value-share", "name", of()),
        (Show::Running, _) => tr_with("value-running", "name", of()),
        (Show::Plain, _) if value.column.is_none() => tr("value-count"),
        (Show::Plain, Sum::Sum) => of().into(),
        (Show::Plain, Sum::Count) => tr_with("value-count-of", "name", of()),
        (Show::Plain, Sum::Average) => tr_with("value-average", "name", of()),
        (Show::Plain, Sum::Most) => tr_with("value-largest", "name", of()),
        (Show::Plain, Sum::Least) => tr_with("value-smallest", "name", of()),
    };
    name.to_string()
}

fn has(names: &[String], name: &str) -> bool {
    let mut names = names.iter();
    names.any(|own| own.to_lowercase() == name.to_lowercase())
}

fn free(name: String, taken: &[String]) -> String {
    let more = (2..).map(|number| format!("{name} {number}"));
    let mut all = std::iter::once(name.clone()).chain(more);
    all.find(|name| !has(taken, name)).expect("there is one")
}

/// The names of the others, beside the field or the value at this place.
fn others(pivot: &Pivot, field: Option<usize>, value: Option<usize>) -> Vec<String> {
    let fields = pivot.question.fields.iter().enumerate();
    let fields = fields.filter(|(at, _)| Some(*at) != field);
    let values = pivot.question.values.iter().enumerate();
    let values = values.filter(|(at, _)| Some(*at) != value);
    fields
        .map(|(_, field)| field.name.clone())
        .chain(values.map(|(_, value)| value.name.clone()))
        .collect()
}

/// A name for a field. SQLite reads that of a column of the source as this column.
fn field_name(name: String, of: &Of, taken: Vec<String>, columns: &[(String, Asked)]) -> String {
    let is_own = of.part == Part::Whole && name.to_lowercase() == of.column.to_lowercase();
    let columns = columns.iter().map(|(name, _)| name.clone());
    let mut all = taken;
    all.extend(columns.filter(|column| !is_own || *column != of.column));
    free(name, &all)
}

fn usual_field(of: &Of) -> String {
    match of.part {
        Part::Whole => of.column.clone(),
        Part::MonthOfYear => part_name(Part::Month).to_string(),
        part => part_name(part).to_string(),
    }
}

type Change = Rc<dyn Fn(&mut Pivot)>;

/// Everything that a menu of the panel needs.
#[derive(Clone)]
struct Here {
    view: WeakEntity<BookView>,
    id: Id,
    pivot: Rc<Pivot>,
    columns: Rc<[(String, Asked)]>,
}

impl Here {
    fn item(
        &self,
        label: impl Into<SharedString>,
        is_on: bool,
        change: impl Fn(&mut Pivot) + 'static,
    ) -> PopupMenuItem {
        let (view, id) = (self.view.clone(), self.id);
        let change: Change = Rc::new(change);
        let item = PopupMenuItem::new(label.into()).checked(is_on);
        item.on_click(move |_, _, cx| {
            let _ = view.update(cx, |view, cx| view.change_pivot(id, &*change, cx));
        })
    }

    /// One that asks for a word first.
    fn asks(
        &self,
        label: &'static str,
        field: &'static str,
        text: String,
        change: impl Fn(&mut Pivot, &str) -> bool + 'static,
    ) -> PopupMenuItem {
        let (view, id) = (self.view.clone(), self.id);
        let change = Rc::new(change);
        PopupMenuItem::new(tr(label)).on_click(move |_, window, cx| {
            let (text, change) = (text.clone(), Rc::clone(&change));
            let _ = view.update(cx, |view, cx| {
                let field = Question::line(field, text, field);
                let about = SharedString::default();
                view.ask(
                    tr(label),
                    about,
                    vec![field],
                    window,
                    cx,
                    move |view, answers, _, cx| {
                        let mut is_right = false;
                        let change = |pivot: &mut Pivot| is_right = change(pivot, &answers[0]);
                        view.change_pivot(id, change, cx);
                        is_right
                    },
                );
            });
        })
    }

    fn holds(&self, column: &str) -> Asked {
        let own = column.to_lowercase();
        let mut columns = self.columns.iter();
        let own = columns.find(|(name, _)| name.to_lowercase() == own);
        own.map_or(Asked::Other, |(_, holds)| *holds)
    }

    /// Takes a column to put there.
    fn add_menu(
        &self,
        menu: PopupMenu,
        window: &Window,
        add: impl Fn(&mut Pivot, &str, Asked, &[(String, Asked)]) + 'static,
    ) -> PopupMenu {
        let add = Rc::new(add);
        self.columns
            .iter()
            .fold(tall_menu(menu, window), |menu, (name, holds)| {
                let (name, holds) = (name.clone(), *holds);
                let (add, columns) = (Rc::clone(&add), Rc::clone(&self.columns));
                menu.item(self.item(name.clone(), false, move |pivot| {
                    add(pivot, &name, holds, &columns);
                }))
            })
    }

    fn field_menu(
        &self,
        mut menu: PopupMenu,
        at: usize,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let question = &self.pivot.question;
        let field = question.fields[at].clone();
        let rows = self.pivot.rows();
        let is_across = at >= rows;
        if self.holds(&field.of.column) == Asked::Date {
            let (here, field) = (self.clone(), field.clone());
            menu = menu.submenu(tr("report-by"), window, cx, move |menu, _, _| {
                Part::ALL.into_iter().fold(menu, |menu, part| {
                    let columns = Rc::clone(&here.columns);
                    let is_on = field.of.part == part;
                    menu.item(here.item(part_name(part), is_on, move |pivot| {
                        let taken = others(pivot, Some(at), None);
                        let field = &mut pivot.question.fields[at];
                        let is_usual = field.name.starts_with(&usual_field(&field.of));
                        field.of.part = part;
                        field.of.has_blanks &= part == Part::Whole;
                        if is_usual {
                            field.name =
                                field_name(usual_field(&field.of), &field.of, taken, &columns);
                        }
                    }))
                })
            });
        }
        let here = self.clone();
        menu = menu.submenu(tr("report-order"), window, cx, move |menu, _, _| {
            let question = &here.pivot.question;
            let now = question.order.get(at).copied();
            let set = move |order: Order| {
                move |pivot: &mut Pivot| {
                    let count = pivot.question.fields.len();
                    pivot.question.order.resize(count, Order::default());
                    pivot.question.order[at] = order;
                }
            };
            let by = |label, is_down, by_value| {
                let is_on = now.unwrap_or_default();
                let is_on = (is_on.is_down, is_on.by_value) == (is_down, by_value);
                let no_case = now.is_some_and(|now| now.no_case);
                let order = Order {
                    is_down,
                    by_value,
                    no_case: no_case && by_value.is_none(),
                };
                here.item(label, is_on, set(order))
            };
            let menu = menu.item(by(tr("report-order-up"), false, None)).item(by(
                tr("report-order-down"),
                true,
                None,
            ));
            let values = question.values.iter().enumerate();
            values.fold(menu, |menu, (index, value)| {
                let name = |key| tr_with(key, "name", value.name.clone());
                menu.item(by(name("report-largest-first"), true, Some(index)))
                    .item(by(name("report-smallest-first"), false, Some(index)))
            })
        });
        let here = self.clone();
        let of = field.of.clone();
        menu = menu.submenu(tr("report-show"), window, cx, move |menu, _, _| {
            let question = &here.pivot.question;
            let own = question.first.as_ref().filter(|first| first.of == of);
            let by = question.values.first();
            let by = by.map_or((Sum::Count, None), |by| (by.sum, by.column.clone()));
            let first = {
                let (of, by) = (of.clone(), by.clone());
                move |count, is_least| First {
                    of: of.clone(),
                    count,
                    by: by.clone(),
                    is_least,
                }
            };
            let menu = menu.item(here.item(tr("report-show-all"), own.is_none(), |pivot| {
                pivot.question.first = None;
            }));
            let some = [(5, false), (10, false), (20, false), (5, true), (10, true)];
            let menu = some.into_iter().fold(menu, |menu, (count, is_least)| {
                let is_on = own.is_some_and(|own| (own.count, own.is_least) == (count, is_least));
                let first = first(count, is_least);
                menu.item(here.item(first_name(&first), is_on, move |pivot| {
                    pivot.question.first = Some(first.clone());
                }))
            });
            let count = own.map_or(10, |own| own.count).to_string();
            menu.item(here.asks(
                "report-show-other",
                "report-how-many",
                count,
                move |pivot, answer| {
                    let count = answer.parse().ok().filter(|count| *count > 0);
                    if let Some(count) = count {
                        pivot.question.first = Some(first(count, false));
                    }
                    count.is_some()
                },
            ))
        });
        menu = menu.separator();
        if !is_across && at > 0 {
            menu = menu.item(self.item(tr("report-up"), false, move |pivot| {
                pivot.swap_fields(at, at - 1);
            }));
        }
        if !is_across && at + 1 < rows {
            menu = menu.item(self.item(tr("report-down"), false, move |pivot| {
                pivot.swap_fields(at, at + 1);
            }));
        }
        if is_across || question.values.len() == 1 {
            let label = if is_across {
                "report-to-rows"
            } else {
                "report-to-columns"
            };
            menu = menu.item(self.item(tr(label), false, move |pivot| pivot.turn_field(at)));
        }
        let columns = Rc::clone(&self.columns);
        menu.item(
            self.asks("report-rename", "name", field.name, move |pivot, name| {
                let taken = others(pivot, Some(at), None);
                let field = &mut pivot.question.fields[at];
                if !name.is_empty() {
                    field.name = field_name(name.into(), &field.of, taken, &columns);
                }
                !name.is_empty()
            }),
        )
        .separator()
        .item(self.item(tr("report-remove"), false, move |pivot| {
            pivot.remove_field(at);
        }))
    }

    fn value_menu(
        &self,
        mut menu: PopupMenu,
        at: usize,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let value = self.pivot.question.values[at].clone();
        // It keeps a name that somebody gave it.
        let set = |new: Value| {
            move |pivot: &mut Pivot| {
                let taken = others(pivot, None, Some(at));
                let value = &mut pivot.question.values[at];
                let is_usual = value.name.starts_with(&usual_name(value));
                let name = match is_usual {
                    true => free(usual_name(&new), &taken),
                    false => value.name.clone(),
                };
                *value = Value {
                    name,
                    ..new.clone()
                };
            }
        };
        if value.column.is_some() {
            for sum in Sum::ALL {
                let is_added = matches!(sum, Sum::Sum | Sum::Count);
                let new = Value {
                    sum,
                    show: if is_added { value.show } else { Show::Plain },
                    ..value.clone()
                };
                menu = menu.item(self.item(sum_name(sum), value.sum == sum, set(new)));
            }
            menu = menu.separator();
        }
        if matches!(value.sum, Sum::Sum | Sum::Count) {
            let ways = [
                (Show::Plain, "show-number"),
                (Show::Share, "show-share"),
                (Show::Running, "show-running"),
            ];
            let (here, value) = (self.clone(), value.clone());
            let ways = ways.map(|(show, label)| {
                let new = Value {
                    show,
                    ..value.clone()
                };
                (label, value.show == show, set(new))
            });
            let ways = Rc::new(ways);
            menu = menu.submenu(tr("report-as"), window, cx, move |menu, _, _| {
                ways.iter().enumerate().fold(menu, |menu, (index, way)| {
                    let ways = Rc::clone(&ways);
                    menu.item(here.item(tr(way.0), way.1, move |pivot| (ways[index].2)(pivot)))
                })
            });
        }
        menu = menu.separator();
        if at > 0 {
            menu = menu.item(self.item(tr("report-up"), false, move |pivot| {
                pivot.swap_values(at, at - 1);
            }));
        }
        if at + 1 < self.pivot.question.values.len() {
            menu = menu.item(self.item(tr("report-down"), false, move |pivot| {
                pivot.swap_values(at, at + 1);
            }));
        }
        menu.item(
            self.asks("report-rename", "name", value.name, move |pivot, name| {
                let taken = others(pivot, None, Some(at));
                if !name.is_empty() {
                    pivot.question.values[at].name = free(name.into(), &taken);
                }
                !name.is_empty()
            }),
        )
        .separator()
        .item(self.item(tr("report-remove"), false, move |pivot| {
            pivot.remove_value(at);
        }))
    }
}

fn first_name(first: &First) -> SharedString {
    let key = if first.is_least {
        "report-last"
    } else {
        "report-first"
    };
    tr_with(key, "count", first.count)
}

/// One of the things that a report is made of, with its menu.
fn entry(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    about: Option<SharedString>,
    p: Palette,
    cx: &App,
) -> Button {
    let muted = |text: SharedString| {
        div()
            .flex_shrink_0()
            .max_w(relative(0.5))
            .truncate()
            .text_size(metrics::text_small(cx))
            .text_color(p.muted)
            .child(text)
    };
    tools::action(id, label.into(), p, cx)
        .bg(p.paper)
        .border(metrics::SEPARATOR)
        .border_color(p.border)
        .children(about.map(muted))
        .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted))
}

fn add_button(id: &'static str, p: Palette, cx: &App) -> Button {
    button(id, p, cx)
        .h(metrics::control_small(cx))
        .child(icon(regular::ADD, metrics::SMALL_ICON, p.accent_ink))
        .child(
            div()
                .text_size(metrics::text_small(cx))
                .text_color(p.accent_ink)
                .child(tr("report-add")),
        )
}

impl BookView {
    /// A table that is worked out, or a text that an AI writes.
    fn is_report(&self, id: Id) -> bool {
        let section = self.book.section(id);
        section.is_ok_and(|section| matches!(section.kind, Kind::Report(_)))
    }

    /// The report where one is.
    fn report_here(&self) -> Option<Id> {
        let id = self.selected.as_ref()?.id;
        self.is_report(id).then_some(id)
    }

    /// Shows what a report is made of, to change it.
    pub(super) fn edit_report(&mut self, id: Id, cx: &mut Context<Self>) {
        if self.is_report(id) {
            cx.emit(BookEvent::ShowReport);
        }
    }

    fn change_pivot(&mut self, id: Id, change: impl FnOnce(&mut Pivot), cx: &mut Context<Self>) {
        let Some(mut pivot) = self.book.pivot(id) else {
            return;
        };
        change(&mut pivot);
        self.edit("step-question", cx, |book| book.set_pivot(id, &pivot));
        cx.notify();
    }

    pub(super) fn turn_totals(&mut self, id: Id, command: Command, cx: &mut Context<Self>) {
        let turn = |pivot: &mut Pivot| {
            let is_on = totals_of(pivot, command);
            *is_on = !*is_on;
        };
        self.change_pivot(id, turn, cx);
    }

    pub(super) fn has_totals(&self, id: Id, command: Command) -> bool {
        let pivot = self.book.pivot(id);
        pivot.is_some_and(|mut pivot| *totals_of(&mut pivot, command))
    }

    pub(crate) fn report_panel(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(id) = self.report_here() else {
            return tools::nothing(tr("report-none"), p, cx).into_any_element();
        };
        let pivot = self.book.pivot(id);
        let way = match &pivot {
            _ if self.is_note(id) => Way::Text,
            Some(_) if self.reporting.in_sql != Some(id) => Way::Table,
            _ => Way::Sql,
        };
        let ways = Way::ALL.map(|(own, label)| {
            let label = tr(label);
            button(("report-way", own as usize), p, cx)
                .accessibility_label(label.clone())
                .justify_center()
                .child(label)
                .selected(own == way)
                .toggled(own == way)
                .on_click(cx.listener(move |view, _, _, cx| {
                    if own != way {
                        view.set_way(id, own, cx);
                    }
                }))
        });
        let problem = self.book.section(id).ok().and_then(|section| {
            let Kind::Report(report) = &section.kind else {
                return None;
            };
            Some(super::sentence(report.problem.as_ref()?))
        });
        let problem = problem.map(|problem| {
            div()
                .text_size(metrics::text_small(cx))
                .text_color(CommandFamily::Red.color(p))
                .child(problem)
        });
        let body = match (way, pivot) {
            (Way::Table, Some(pivot)) => self.pivot_sections(id, pivot, p, cx),
            _ => vec![self.question_lines(id, way, p, window, cx)],
        };
        div()
            .id("report-panel")
            .test_support()
            .flex_1()
            .min_h(Pixels::ZERO)
            .overflow_y_scroll()
            .child(
                tools::panel()
                    .gap(metrics::S16)
                    .child(tools::segments(p, ways))
                    .children(problem)
                    .children(body),
            )
            .into_any_element()
    }

    /// What it is made from, if it is one that has a name.
    fn source_of(&self, id: Id) -> Option<Id> {
        let named = |name: &str| self.book.doc().named(name).map(|section| section.id);
        let own = self
            .book
            .pivot(id)
            .and_then(|own| named(&own.question.from));
        let block = self.book.doc().place(id).map(|(_, block)| block);
        own.or_else(|| self.source_near(block.unwrap_or_default(), Some(id)))
    }

    fn set_way(&mut self, id: Id, way: Way, cx: &mut Context<Self>) {
        self.reporting.in_sql = (way == Way::Sql).then_some(id);
        let is_chosen = self.book.pivot(id).is_some();
        let Some(from) = self.source_of(id) else {
            return cx.notify();
        };
        match way {
            Way::Text => {
                let name = self.book.section(from).map(|from| from.name.clone());
                let question = tr_with("note-first-question", "name", name.unwrap_or_default());
                self.edit("step-question", cx, |book| {
                    book.set_question(id, &format!("? {question}"))
                });
            }
            Way::Table if !is_chosen => self.start_report(id, from, cx),
            Way::Sql if self.is_note(id) => self.start_report(id, from, cx),
            _ => {}
        }
        cx.notify();
    }

    /// The question that a report of a section has at first.
    fn start_report(&mut self, id: Id, from: Id, cx: &mut Context<Self>) {
        self.edit("step-question", cx, |book| {
            let question = book.first_question(from, None, &tr("value-count"))?;
            let pivot = Pivot {
                question,
                is_across: false,
                totals: Default::default(),
            };
            book.set_pivot(id, &pivot)
        });
        cx.notify();
    }

    /// The question of a text, or in SQL.
    fn question_lines(
        &mut self,
        id: Id,
        way: Way,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_text = way == Way::Text;
        let question = self.book.report_question(id).unwrap_or_default();
        let question = match is_text {
            true => question.trim_start_matches("? ").to_owned(),
            false => question,
        };
        let new = |window: &mut Window, cx: &mut Context<Self>| {
            let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 24));
            let on_event = |view: &mut Self,
                            _: &Entity<TextareaState>,
                            event: &InputEvent,
                            _: &mut Window,
                            cx: &mut Context<Self>| {
                let is_done = match event {
                    InputEvent::PressEnter { secondary, .. } => *secondary,
                    InputEvent::Blur => true,
                    _ => false,
                };
                if is_done {
                    view.take_question(cx);
                }
            };
            Lines {
                _watched: cx.subscribe_in(&input, window, on_event),
                input,
                shown: None,
            }
        };
        let lines = match self.reporting.lines.take() {
            Some(lines) => lines,
            None => new(window, cx),
        };
        let lines = self.reporting.lines.insert(lines);
        let now = Some((id, question));
        if lines.shown != now {
            let text = now
                .as_ref()
                .map(|(_, text)| text.clone())
                .unwrap_or_default();
            lines
                .input
                .update(cx, |input, cx| input.set_value(text, window, cx));
            lines.shown = now;
        }
        let input = lines.input.clone();
        let label = match is_text {
            true => tr("note-question"),
            false => tr("question"),
        };
        let about = tr(if is_text {
            "note-about"
        } else {
            "question-about"
        });
        let small = metrics::text_small(cx);
        let field = Textarea::new(&input).aria_label(label.clone());
        let field = div()
            .when(!is_text, |field| field.font_family("JetBrains Mono"))
            .child(field.text_size(if is_text { metrics::text(cx) } else { small }));
        let done = match is_text {
            true => tr("note-write"),
            false => tr("done"),
        };
        let done = primary_button("report-done", p, cx)
            .label_text(done, cx)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.take_question(cx);
                if is_text {
                    view.ask_questions(Scope::Table(id), Which::Answered, window, cx);
                }
            }));
        tools::field(label, field, p, cx)
            .child(div().text_size(small).text_color(p.muted).child(about))
            .child(div().flex().pt(metrics::S4).child(done))
            .into_any_element()
    }

    fn take_question(&mut self, cx: &mut Context<Self>) {
        let Some(lines) = &mut self.reporting.lines else {
            return;
        };
        let text = lines.input.read(cx).value().trim().to_owned();
        let Some((id, was)) = lines.shown.clone().filter(|(_, was)| *was != text) else {
            return;
        };
        lines.shown = Some((id, text.clone()));
        let question = match self.is_note(id) {
            true => format!("? {}", text.trim_start_matches('?').trim()),
            false => text,
        };
        let done = self.edit("step-question", cx, |book| book.set_question(id, &question));
        if done.is_none()
            && let Some(lines) = &mut self.reporting.lines
        {
            // What was written stays there, to put it right.
            lines.shown = Some((id, was));
        }
        cx.notify();
    }

    fn pivot_sections(
        &mut self,
        id: Id,
        pivot: Pivot,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let from = self.book.doc().named(&pivot.question.from);
        let from = from.map(|section| section.id);
        let columns = from.map(|from| self.book.columns_to_ask(from));
        let here = Here {
            view: cx.weak_entity(),
            id,
            columns: columns.unwrap_or_default().into(),
            pivot: Rc::new(pivot),
        };
        let leaves = self.leave_section(&here, p, cx);
        let pivot = &here.pivot;
        let (question, rows) = (&pivot.question, pivot.rows());

        let sources = self.sources_for(id);
        let view = here.view.clone();
        let source = entry("report-source", question.from.clone(), None, p, cx)
            .menu_trigger()
            .dropdown_menu(move |menu, window, _| {
                let menu = tall_menu(menu, window);
                sources.iter().fold(menu, |menu, (source, name)| {
                    let (view, source) = (view.clone(), *source);
                    let item = PopupMenuItem::new(name.clone()).checked(Some(source) == from);
                    menu.item(item.on_click(move |_, _, cx| {
                        let _ = view.update(cx, |view, cx| view.start_report(id, source, cx));
                    }))
                })
            });

        let fields = |is_across: bool, cx: &Context<Self>| {
            let own = question.fields.iter().enumerate();
            let own = own.filter(move |(at, _)| (*at >= rows) == is_across);
            let own = own.map(|(at, field)| {
                let first = question.first.as_ref().filter(|first| first.of == field.of);
                let column = (field.name != field.of.column).then(|| field.of.column.clone());
                let about = first.map(first_name).or(column.map(Into::into));
                let here = here.clone();
                entry(("report-field", at), field.name.clone(), about, p, cx)
                    .menu_trigger()
                    .dropdown_menu(move |menu, window, cx| here.field_menu(menu, at, window, cx))
                    .into_any_element()
            });
            own.collect::<Vec<_>>()
        };
        let adds = |name: &'static str, is_across: bool, cx: &Context<Self>| {
            let here = here.clone();
            add_button(name, p, cx)
                .menu_trigger()
                .dropdown_menu(move |menu, window, _| {
                    here.add_menu(menu, window, move |pivot, name, holds, columns| {
                        let of = Of {
                            column: name.into(),
                            part: match holds {
                                Asked::Date => Part::MonthOfYear,
                                _ => Part::Whole,
                            },
                            has_blanks: false,
                        };
                        let name = usual_field(&of);
                        let name = field_name(name, &of, others(pivot, None, None), columns);
                        pivot.add_field(Field { of, name }, is_across);
                    })
                })
        };
        let row_section = tools::section(tr("report-rows"), p, cx)
            .children(fields(false, cx))
            .child(div().flex().child(adds("report-add-row", false, cx)));
        let can_cross = !pivot.is_across && question.values.len() == 1;
        let column_section = (pivot.is_across || can_cross).then(|| {
            tools::section(tr("report-columns"), p, cx)
                .children(fields(true, cx))
                .when(can_cross, |section| {
                    section.child(div().flex().child(adds("report-add-column", true, cx)))
                })
        });

        let values = question.values.iter().enumerate().map(|(at, value)| {
            let about = match value.show {
                Show::Share => tr("show-share"),
                Show::Running => tr("show-running"),
                Show::Plain => sum_name(value.sum),
            };
            let here = here.clone();
            entry(("report-value", at), value.name.clone(), Some(about), p, cx)
                .menu_trigger()
                .dropdown_menu(move |menu, window, cx| here.value_menu(menu, at, window, cx))
        });
        let more = here.clone();
        let more = add_button("report-add-value", p, cx)
            .menu_trigger()
            .dropdown_menu(move |menu, window, _| {
                let add = |pivot: &mut Pivot, column: Option<&str>, sum| {
                    let mut value = Value {
                        column: column.map(Into::into),
                        sum,
                        show: Show::Plain,
                        name: String::new(),
                    };
                    value.name = free(usual_name(&value), &others(pivot, None, None));
                    pivot.question.values.push(value);
                };
                let count = more.item(tr("report-count-rows"), false, move |pivot| {
                    add(pivot, None, Sum::Count);
                });
                let menu = menu.item(count).separator();
                more.add_menu(menu, window, move |pivot, name, holds, _| {
                    let sum = match holds {
                        Asked::Number => Sum::Sum,
                        _ => Sum::Count,
                    };
                    add(pivot, Some(name), sum);
                })
            });
        let can_add = !pivot.is_across || question.values.is_empty();
        let value_section = tools::section(tr("report-values"), p, cx)
            .children(values)
            .when(can_add, |section| section.child(div().flex().child(more)));

        let totals = [
            (Command::TotalsBelow, pivot.totals.below, rows > 0),
            (Command::TotalsGroups, pivot.totals.groups, rows > 1),
            (Command::TotalsRight, pivot.totals.right, pivot.is_across),
        ];
        let totals = totals.into_iter().enumerate();
        let totals = totals.filter(|(_, (_, _, can_be))| *can_be && !question.values.is_empty());
        let totals = totals.map(|(index, (command, is_on, _))| {
            tick(("report-totals", index), command.label(), is_on, p, cx)
                .on_click(cx.listener(move |view, _, _, cx| view.turn_totals(id, command, cx)))
        });
        let totals: Vec<_> = totals.collect();
        let totals = (!totals.is_empty())
            .then(|| tools::section(tr("report-totals"), p, cx).children(totals));

        let source = tools::field(tr("report-source"), source, p, cx).into_any_element();
        [source, row_section.into_any_element()]
            .into_iter()
            .chain(column_section.map(IntoElement::into_any_element))
            .chain([value_section.into_any_element(), leaves])
            .chain(totals.map(IntoElement::into_any_element))
            .collect()
    }

    /// The records that do not count, by the values of a column.
    fn leave_section(&mut self, here: &Here, p: Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = here.id;
        let question = &here.pivot.question;
        let open = self.reporting.leaving.clone();
        let open = open.filter(|(of, _)| *of == id).map(|(_, of)| of);
        let is_open = |of: &Of| {
            let open = open.as_ref();
            open.is_some_and(|open| (&open.column, open.part) == (&of.column, of.part))
        };
        let mut rows = Vec::new();
        for (index, filter) in question.filters.iter().enumerate() {
            let names: Vec<_> = filter
                .items
                .iter()
                .map(|item| item.shown(filter.of.part))
                .collect();
            let key = if filter.is_not {
                "report-without"
            } else {
                "report-only"
            };
            let about = tr_with(key, "values", names.join(", "));
            let of = filter.of.clone();
            let is_open = is_open(&of);
            rows.push(
                entry(
                    ("report-filter", index),
                    leave_name(&of),
                    Some(about),
                    p,
                    cx,
                )
                .selected(is_open)
                .on_click(cx.listener(move |view, _, _, cx| {
                    let open = (!is_open).then(|| (id, of.clone()));
                    view.reporting.leaving = open;
                    cx.notify();
                }))
                .into_any_element(),
            );
            if is_open {
                rows.push(self.leave_values(here, &filter.of, p, cx));
            }
        }
        // One of which nothing is left out yet.
        if let Some(of) = open
            .clone()
            .filter(|of| !question.filters.iter().any(|own| own.of == *of))
            && !question.filters.iter().any(|filter| is_open(&filter.of))
        {
            let head = entry("report-filter-new", leave_name(&of), None, p, cx).selected(true);
            let head = head.on_click(cx.listener(|view, _, _, cx| {
                view.reporting.leaving = None;
                cx.notify();
            }));
            rows.push(head.into_any_element());
            rows.push(self.leave_values(here, &of, p, cx));
        }
        let more = here.clone();
        let more = add_button("report-add-filter", p, cx)
            .menu_trigger()
            .dropdown_menu(move |menu, window, _| {
                more.columns
                    .iter()
                    .fold(tall_menu(menu, window), |menu, (name, holds)| {
                        let view = more.view.clone();
                        let of = Of {
                            column: name.clone(),
                            part: match holds {
                                Asked::Date => Part::MonthOfYear,
                                _ => Part::Whole,
                            },
                            has_blanks: true,
                        };
                        let item = PopupMenuItem::new(name.clone());
                        menu.item(item.on_click(move |_, _, cx| {
                            let of = of.clone();
                            let _ = view.update(cx, |view, cx| {
                                view.reporting.leaving = Some((id, of));
                                cx.notify();
                            });
                        }))
                    })
            });
        tools::section(tr("report-leave-out"), p, cx)
            .children(rows)
            .child(div().flex().child(more))
            .into_any_element()
    }

    /// The values of a column, with a tick at those that count.
    fn leave_values(
        &mut self,
        here: &Here,
        of: &Of,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = here.id;
        let from = &here.pivot.question.from;
        let state = self.book.state();
        let known = self.reporting.values.take();
        let known = known.filter(|(at, own, has, _)| (*at, own, has) == (state, from, of));
        let known = known.unwrap_or_else(|| {
            let values = self.book.values_to_leave(from, of).unwrap_or_default();
            (state, from.clone(), of.clone(), values.into())
        });
        let values = Rc::clone(&known.3);
        self.reporting.values = Some(known);

        let is_day = here.holds(&of.column) == Asked::Date;
        let parts = is_day.then(|| {
            let parts = Part::ALL.into_iter().enumerate().map(|(index, part)| {
                let is_on = of.part == part;
                let new = Of { part, ..of.clone() };
                let was = of.clone();
                super::conditions::chip(("report-part", index), part_name(part), is_on, p, cx)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        // Those of another part say nothing about this one.
                        view.reporting.leaving = Some((id, new.clone()));
                        let is_there = view.book.pivot(id).is_some_and(|pivot| {
                            pivot.question.filters.iter().any(|filter| filter.of == was)
                        });
                        if is_there && !is_on {
                            let gone = |pivot: &mut Pivot| {
                                pivot.question.filters.retain(|filter| filter.of != was);
                            };
                            view.change_pivot(id, gone, cx);
                        }
                        cx.notify();
                    }))
            });
            div().flex().flex_wrap().gap(metrics::S4).children(parts)
        });
        let mut filters = here.pivot.question.filters.iter();
        let filter = filters.find(|filter| filter.of == *of);
        let is_on: Vec<bool> = values
            .iter()
            .map(|value| match filter {
                Some(filter) => filter.items.contains(value) != filter.is_not,
                None => true,
            })
            .collect();
        let height = VALUE_ROW * values.len().min(SEEN_VALUES) as f32;
        let (view, of) = (here.view.clone(), of.clone());
        let list = uniform_list("report-values-list", values.len(), move |range, _, cx| {
            let rows = range.map(|index| {
                let (value, is_on) = (values[index].clone(), is_on[index]);
                let label: SharedString = match value.shown(of.part) {
                    text if text.is_empty() || text == BLANK => tr("empty-value"),
                    text => text.into(),
                };
                let (view, of) = (view.clone(), of.clone());
                tick(("report-value-tick", index), label, is_on, p, cx)
                    .h(VALUE_ROW)
                    .on_click(move |_, _, cx| {
                        let leave = |pivot: &mut Pivot| leave(pivot, &of, &value, is_on);
                        let _ = view.update(cx, |view, cx| view.change_pivot(id, leave, cx));
                    })
            });
            rows.collect::<Vec<_>>()
        });
        div()
            .flex()
            .flex_col()
            .gap(metrics::S4)
            .pl(metrics::S8)
            .children(parts)
            .child(list.h(height))
            .into_any_element()
    }

    /// The sections that a report can be made from, which are not this one.
    fn sources_for(&self, id: Id) -> Vec<(Id, SharedString)> {
        let sections = self
            .book
            .doc()
            .sections()
            .filter(|section| section.id != id);
        let sections = sections.filter(|section| !self.book.columns_to_ask(section.id).is_empty());
        sections
            .map(|section| (section.id, section.name.clone().into()))
            .collect()
    }

    /// The one where one is or before this block, or any.
    pub(super) fn source_near(&self, block: usize, own: Option<Id>) -> Option<Id> {
        let is_source = |id: &Id| Some(*id) != own && !self.book.columns_to_ask(*id).is_empty();
        let selected = self.selected.as_ref().map(|selected| selected.id);
        let before = self.blocks()[..block.min(self.blocks().len())].iter().rev();
        let before = before.filter_map(|block| match block {
            sheet_core::Block::Section(section) => Some(section.id),
            _ => None,
        });
        let any = self.book.doc().sections().map(|section| section.id);
        let mut all = selected.into_iter().chain(before).chain(any);
        all.find(is_source)
    }

    /// The records behind a number of a report, in a report under it.
    pub(crate) fn show_behind(
        &mut self,
        (id, row, column): (Id, u32, u32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(question) = self.book.behind(id, row, column) else {
            return false;
        };
        let Some((tab, block)) = self.book.doc().place(id) else {
            return false;
        };
        let name = self.book.section(id).map(|section| section.name.clone());
        let name = tr_with("report-behind", "name", name.unwrap_or_default());
        let report = sheet_format::Section::Report(sheet_format::Report {
            name: name.to_string(),
            sql: question.write(),
            ..Default::default()
        });
        let new = self.edit("step-behind", cx, |book| {
            book.add_section(tab, block + 1, report)
        });
        if let Some(new) = new {
            self.go_to(new, sheet_format::Cells::cell(1, 1), window, cx);
        }
        true
    }
}

fn leave_name(of: &Of) -> String {
    match of.part {
        Part::Whole => of.column.clone(),
        part => format!("{} ({})", of.column, part_name(part)),
    }
}

/// Takes a value out of those that count, or back.
fn leave(pivot: &mut Pivot, of: &Of, value: &Item, is_on: bool) {
    let filters = &mut pivot.question.filters;
    let at = filters.iter().position(|filter| filter.of == *of);
    let at = at.unwrap_or_else(|| {
        filters.push(Filter {
            of: of.clone(),
            is_not: true,
            items: Vec::new(),
        });
        filters.len() - 1
    });
    let filter = &mut filters[at];
    match filter.is_not == is_on {
        true => filter.items.push(value.clone()),
        false => filter.items.retain(|item| item != value),
    }
}

fn tick(
    id: (&'static str, usize),
    label: SharedString,
    is_on: bool,
    p: Palette,
    cx: &App,
) -> impl IntoElement + Styled + StatefulInteractiveElement + use<> {
    div()
        .id(id)
        .test_support()
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(is_on.into())
        .w_full()
        .py(metrics::S4)
        .px(metrics::S6)
        .flex()
        .items_center()
        .gap(metrics::S8)
        .rounded(metrics::RADIUS)
        .hover(|row| row.bg(p.hover))
        .child(check_box(is_on, p))
        .child(
            div()
                .flex_1()
                .min_w(Pixels::ZERO)
                .truncate()
                .text_size(metrics::text(cx))
                .child(label),
        )
}
