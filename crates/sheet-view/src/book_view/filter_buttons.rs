//! Buttons on the page that choose which records the reports of their sheet read.
use gpui_kit::{component::menu::PopupMenuItem, prelude::FluentBuilder as _, *};
use sheet_core::{Id, button_text, pivot::Asked};
use sheet_format::{self as format, ButtonColumn, DayPart, Input};
use shell::{
    metrics,
    palette::Palette,
    widgets::{CommandIcon, button},
};

use super::{BookView, report_panel::part_name};
use crate::{
    l10n::{tr, tr_count},
    shape::Sort,
};

/// More than these are no choice that one sees at once.
const MOST: usize = 200;
const LABEL: Pixels = px(132.);
/// What a button can take of a line.
const WIDEST: Pixels = px(220.);

/// A column of buttons with what can be chosen in it.
pub(super) type Choice = (ButtonColumn, Vec<Input>);

impl BookView {
    pub(super) fn is_buttons(&self, id: Id) -> bool {
        self.sort_of(id) == Some(Sort::Buttons)
    }

    /// What the reports of a sheet are made of, or else everything that has columns.
    fn button_sources(&self, tab: usize) -> Vec<Id> {
        let doc = self.book.doc();
        let mut read = Vec::new();
        for section in doc.tabs[tab].sections() {
            let pivot = self.book.pivot(section.id);
            let from = pivot.and_then(|pivot| Some(doc.named(&pivot.question.from)?.id));
            read.extend(from.filter(|from| !read.contains(from)));
        }
        if read.is_empty() {
            let all = doc.sections().map(|section| section.id);
            read.extend(all.filter(|id| !self.book.columns_to_ask(*id).is_empty()));
        }
        read
    }

    /// The one with the fewest things to choose from.
    fn first_buttons(&mut self, from: Id) -> Option<ButtonColumn> {
        let name = self.book.section(from).ok()?.name.clone();
        let columns = self.book.columns_to_ask(from).into_iter();
        let columns = columns.filter(|(_, holds)| *holds != Asked::Number);
        let columns = columns.map(|(column, holds)| new_column(&name, column, holds));
        let counted = columns.filter_map(|column| {
            let count = self.book.button_values(&column).ok()?.len();
            (count > 1).then_some((count, column))
        });
        let (_, column) = counted.min_by_key(|(count, _)| *count)?;
        Some(column)
    }

    /// The section that is put in before a block, with its first column.
    pub(super) fn new_buttons(&mut self, block: usize) -> Option<format::Section> {
        let near = self.source_near(block, None);
        let sources = self.button_sources(self.tab);
        let near = near.filter(|near| sources.contains(near));
        let from = near.or_else(|| sources.first().copied())?;
        Some(format::Section::Buttons(format::Buttons {
            name: tr("filter").to_string(),
            columns: vec![self.first_buttons(from)?],
            ..Default::default()
        }))
    }

    fn set_buttons(&mut self, id: Id, columns: Vec<ButtonColumn>, cx: &mut Context<Self>) {
        self.edit("step-filter", cx, |book| book.set_buttons(id, columns));
    }

    fn change_buttons(
        &mut self,
        id: Id,
        change: impl FnOnce(&mut Vec<ButtonColumn>),
        cx: &mut Context<Self>,
    ) {
        if let Ok(section) = self.book.section(id) {
            let mut columns = section.buttons().to_vec();
            change(&mut columns);
            self.set_buttons(id, columns, cx);
        }
    }

    /// What can be chosen in a section now.
    fn choices(&mut self, id: Id) -> &[Choice] {
        if !self.choices.contains_key(&id) {
            let columns = self.book.section(id).map(|section| section.buttons());
            let columns = columns.unwrap_or_default().to_vec().into_iter();
            // A column that is not there any more has what was chosen in it.
            let choices = columns.map(|column| {
                let values = self.book.button_values(&column);
                let values = values.unwrap_or_else(|_| column.on.clone());
                (column, values)
            });
            let choices = choices.collect();
            self.choices.insert(id, choices);
        }
        &self.choices[&id]
    }

    pub(super) fn buttons_element(&mut self, id: Id, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::interface(cx);
        let choices = self.choices(id).to_vec();
        let several = choices.windows(2).any(|two| two[0].0.from != two[1].0.from);
        let mut lines = div()
            .w_full()
            .pt(metrics::S4)
            .pb(metrics::S8)
            .flex()
            .flex_col()
            .gap(metrics::S8);
        if choices.is_empty() {
            let none = div().text_size(metrics::text(cx)).text_color(p.muted);
            lines = lines.child(none.child(tr("buttons-none")));
        }
        for (at, (column, values)) in choices.into_iter().enumerate() {
            let name = SharedString::from(match several {
                true => format!("{} · {}", column.from, column.column),
                false => column.column.clone(),
            });
            let label = button(("buttons-of", at), p, cx)
                .h(metrics::control_small(cx))
                .w(LABEL)
                .flex_shrink_0()
                .px(metrics::S4)
                .tooltip(name.clone())
                .child(
                    div()
                        .w(LABEL - 2. * metrics::S4)
                        .truncate()
                        .text_size(metrics::text(cx))
                        .text_color(p.muted)
                        .child(name),
                )
                .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                    view.button_column_menu((id, at), event.position(), window, cx);
                }));
            let all = pill(
                ("buttons-all", at),
                tr("report-show-all"),
                column.on.is_empty(),
                cx,
            );
            let all = all.on_click(cx.listener(move |view, _, window, cx| {
                view.select_section(id, window, cx);
                view.change_buttons(id, |columns| columns[at].on.clear(), cx);
            }));
            let (seen, more) = (values.len().min(MOST), values.len().saturating_sub(MOST));
            let pills = values.into_iter().take(seen).enumerate();
            let pills = pills.map(|(index, value)| {
                let text = button_text(&column, &value).into();
                let is_on = column.on.contains(&value);
                let name = SharedString::from(format!("button-{at}-{index}"));
                pill(name, text, is_on, cx)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select_section(id, window, cx);
                        view.turn_button(id, at, &value, cx);
                    }))
                    .into_any_element()
            });
            let more = (more > 0).then(|| {
                let more = tr_count("buttons-more", more);
                div()
                    .text_size(metrics::text_small(cx))
                    .text_color(p.muted)
                    .child(more)
            });
            let row = div()
                .flex_1()
                .min_w(Pixels::ZERO)
                .flex()
                .flex_wrap()
                .items_center()
                .gap(metrics::S4)
                .child(all)
                .children(pills)
                .children(more);
            lines = lines.child(
                div()
                    .id(("buttons-line", at))
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(metrics::S8)
                    .child(label)
                    .child(row),
            );
        }
        lines.into_any_element()
    }

    /// One that is on goes off. When all of them are on there is nothing to choose.
    fn turn_button(&mut self, id: Id, at: usize, value: &Input, cx: &mut Context<Self>) {
        let Some((_, values)) = self.choices(id).get(at).cloned() else {
            return;
        };
        self.change_buttons(
            id,
            |columns| {
                let on = &mut columns[at].on;
                match on.contains(value) {
                    true => on.retain(|there| there != value),
                    false => on.push(value.clone()),
                }
                // In the order in which they stand.
                on.sort_by_key(|on| values.iter().position(|value| value == on));
                if on.len() == values.len() {
                    on.clear();
                }
            },
            cx,
        );
    }

    fn button_column_menu(
        &mut self,
        (id, at): (Id, usize),
        place: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_section(id, window, cx);
        let Ok(section) = self.book.section(id) else {
            return;
        };
        let Some(column) = section.buttons().get(at).cloned() else {
            return;
        };
        let count = section.buttons().len();
        let from = self.book.doc().named(&column.from).map(|from| from.id);
        let columns = from.map(|from| self.book.columns_to_ask(from));
        let is_date = columns.unwrap_or_default().iter().any(|(name, holds)| {
            *holds == Asked::Date && name.to_lowercase() == column.column.to_lowercase()
        });
        let view = cx.weak_entity();
        self.open_popup(place, window, cx, move |mut menu, _, _| {
            let item = |label, change: Box<dyn Fn(&mut Vec<ButtonColumn>)>| {
                let view = view.clone();
                PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    let _ = view.update(cx, |view, cx| view.change_buttons(id, &change, cx));
                })
            };
            if is_date {
                for part in DayPart::ALL {
                    let set = Box::new(move |columns: &mut Vec<ButtonColumn>| {
                        if columns[at].part != part {
                            columns[at].part = part;
                            columns[at].on.clear();
                        }
                    });
                    menu = menu.item(item(part_name(part), set).checked(column.part == part));
                }
                menu = menu.separator();
            }
            let swap = |with: usize| -> Box<dyn Fn(&mut Vec<ButtonColumn>)> {
                Box::new(move |columns| columns.swap(at, with))
            };
            if at > 0 {
                menu = menu.item(item(tr("report-up"), swap(at - 1)));
            }
            if at + 1 < count {
                menu = menu.item(item(tr("report-down"), swap(at + 1)));
            }
            menu.item(item(
                tr("report-remove"),
                Box::new(move |columns| drop(columns.remove(at))),
            ))
        });
    }

    /// What stands in the title line: one more column, and everything again.
    pub(super) fn buttons_tools(&self, id: Id, cx: &Context<Self>) -> impl IntoElement + use<> {
        let p = Palette::interface(cx);
        let section = self.book.section(id);
        let columns = section.map_or(&[][..], |section| section.buttons());
        let is_narrow = columns.iter().any(|column| !column.on.is_empty());
        let tool = |name: &'static str, label| {
            button((name, id as usize), p, cx)
                .h(metrics::control_mini())
                .flex_shrink_0()
                .child(
                    div()
                        .text_size(metrics::text_small(cx))
                        .text_color(p.accent_ink)
                        .child(tr(label)),
                )
        };
        let add = tool("add-buttons", "buttons-add").on_click(cx.listener(
            move |view, event: &ClickEvent, window, cx| {
                view.select_section(id, window, cx);
                view.add_buttons_menu(id, event.position(), window, cx);
            },
        ));
        let all = is_narrow.then(|| {
            tool("show-all-buttons", "show-all").on_click(cx.listener(
                move |view, _, window, cx| {
                    view.select_section(id, window, cx);
                    let clear = |columns: &mut Vec<ButtonColumn>| {
                        columns.iter_mut().for_each(|column| column.on.clear());
                    };
                    view.change_buttons(id, clear, cx);
                },
            ))
        });
        div().flex().flex_shrink_0().child(add).children(all)
    }

    fn add_buttons_menu(
        &mut self,
        id: Id,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((tab, _)) = self.book.doc().place(id) else {
            return;
        };
        let there = self.book.section(id).map(|section| section.buttons());
        let there = there.unwrap_or_default().to_vec();
        let sources = self.button_sources(tab).into_iter().filter_map(|from| {
            let name = self.book.section(from).ok()?.name.clone();
            let columns = self.book.columns_to_ask(from).into_iter();
            let columns = columns.map(|(column, holds)| new_column(&name, column, holds));
            let columns = columns.filter(|new| {
                let is_same =
                    |own: &ButtonColumn| (&own.from, &own.column) == (&new.from, &new.column);
                !there.iter().any(is_same)
            });
            Some((
                name.clone(),
                self.sort_of(from)?.sign(),
                columns.collect::<Vec<_>>(),
            ))
        });
        let sources: Vec<_> = sources
            .filter(|(.., columns)| !columns.is_empty())
            .collect();
        let p = Palette::interface(cx);
        let view = cx.weak_entity();
        self.open_popup(at, window, cx, move |mut menu, _, _| {
            let several = sources.len() > 1;
            for (name, (glyph, family), columns) in sources {
                if several {
                    let sign = CommandIcon::new(glyph, family, p).menu();
                    menu = menu.item(PopupMenuItem::new(name).icon(sign).disabled(true));
                }
                for column in columns {
                    let view = view.clone();
                    let label = SharedString::from(column.column.clone());
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let column = column.clone();
                        let _ = view.update(cx, |view, cx| {
                            view.change_buttons(id, |columns| columns.push(column), cx);
                        });
                    }));
                }
            }
            menu
        });
    }
}

fn new_column(from: &str, column: String, holds: Asked) -> ButtonColumn {
    ButtonColumn {
        from: from.into(),
        column,
        part: match holds {
            Asked::Date => DayPart::MonthOfYear,
            _ => DayPart::Whole,
        },
        on: Vec::new(),
    }
}

/// A button that stays down while it is on.
fn pill(
    id: impl Into<ElementId>,
    text: SharedString,
    is_on: bool,
    cx: &App,
) -> gpui_kit::component::button::Button {
    let p = Palette::interface(cx);
    button(id, p, cx)
        .h(metrics::control_small(cx))
        .max_w(WIDEST)
        .rounded(metrics::RADIUS_FULL)
        .border_1()
        .border_color(if is_on { p.accent } else { p.border })
        .when(is_on, |pill| pill.bg(p.selection))
        .child(
            div()
                .truncate()
                .text_size(metrics::text(cx))
                .text_color(if is_on { p.accent_ink } else { p.ink })
                .child(text),
        )
}
