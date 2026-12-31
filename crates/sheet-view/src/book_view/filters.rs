//! The box that says which rows of a table, a report or a grid are seen: those with some values
//! in a column, or for which a question about it has a yes.
use std::{cmp::Ordering, collections::BTreeMap, rc::Rc};

use gpui_kit::{
    base::ScrollBounce,
    component::input::{InputEvent, InputState},
    prelude::*,
    *,
};
use sheet_core::{Ask, Filter, Id, Period};
use sheet_format::{Cells, Input};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{ButtonLabel as _, button, icon, input, primary_button},
};

use super::{
    BookView,
    ask::{Popup, check_box},
    conditions::{chip, periods},
    edits::sentence,
};
use crate::{
    asks::{Content, content_of, is_same_sort, name_of, offered, texts_of, values_for},
    l10n::tr,
    typed::Habits,
};

const VALUE_ROW: Pixels = px(26.);
const SEEN_VALUES: usize = 12;

/// What some rows show in the column, in whatever letters.
#[derive(Clone)]
struct Value {
    shown: SharedString,
    count: usize,
    /// As formulas have it: several numbers can be shown in the same way.
    own: Vec<String>,
}

pub(super) struct FilterBox {
    id: Id,
    column: u32,
    /// The rows that it is about.
    cells: Cells,
    values: Rc<[Value]>,
    search: Entity<InputState>,
    scroll: UniformListScrollHandle,
    content: Content,
    /// The question, while it is not about the values.
    ask: Option<Ask>,
    texts: [Entity<InputState>; 2],
}

impl FilterBox {
    fn found(&self, cx: &App) -> Vec<usize> {
        let search = self.search.read(cx).value().to_lowercase();
        let values = self.values.iter().enumerate();
        let found = values.filter(|(_, value)| value.shown.to_lowercase().contains(&search));
        found.map(|(index, _)| index).collect()
    }

    /// Whether each value is seen.
    fn seen(&self, filter: Option<&Filter>) -> Vec<bool> {
        let is_seen = |value: &Value| match filter {
            Some(Filter::Values { values, is_out }) => {
                value.own.iter().any(|own| values.contains(own)) != *is_out
            }
            _ => true,
        };
        self.values.iter().map(is_seen).collect()
    }

    /// The shortest filter that lets these through.
    fn filter_of(&self, seen: &[bool]) -> Option<Filter> {
        let those = |is_seen: bool| -> Vec<String> {
            let values = self.values.iter().zip(seen);
            let values = values.filter(|(_, seen)| **seen == is_seen);
            values.flat_map(|(value, _)| value.own.clone()).collect()
        };
        let (shown, out) = (those(true), those(false));
        if out.is_empty() {
            return None;
        }
        let is_out = shown.is_empty() || out.len() < shown.len();
        Some(Filter::Values {
            values: if is_out { out } else { shown },
            is_out,
        })
    }
}

impl BookView {
    pub(super) fn open_filter(
        &mut self,
        (id, row, column): (Id, u32, u32),
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cells = match self.book.rows_to_filter(id, row, column) {
            Ok(cells) => cells,
            Err(error) => {
                self.notice = Some(sentence(&error).into());
                return cx.notify();
            }
        };
        let mut values: BTreeMap<String, (Value, Input)> = BTreeMap::new();
        for row in cells.row..=cells.last_row {
            let Some(own) = self.book.in_formula(id, row, column) else {
                continue;
            };
            let shown = self.book.shown_text(id, row, column);
            let (there, _) = values.entry(shown.to_lowercase()).or_insert_with(|| {
                let value = Value {
                    shown: shown.into(),
                    count: 0,
                    own: Vec::new(),
                };
                (value, self.book.value(id, row, column))
            });
            there.count += 1;
            if !there.own.contains(&own) {
                there.own.push(own);
            }
        }
        // Numbers and dates by what they are and not by how they are written.
        let mut values: Vec<_> = values.into_values().collect();
        values.sort_by(|(_, a), (_, b)| match (a, b) {
            (Input::Number(a, _), Input::Number(b, _)) => a.total_cmp(b),
            (Input::Number(..), _) => Ordering::Less,
            (_, Input::Number(..)) => Ordering::Greater,
            _ => Ordering::Equal,
        });
        let filter = self.filter_at(id, column, cells);
        let asked = match &filter {
            Some(Filter::Ask(ask, values)) => {
                Some((*ask, texts_of(*ask, values, Habits::of(&self.book))))
            }
            _ => None,
        };
        let (ask, texts) = asked.map_or((None, Default::default()), |(ask, texts)| {
            (Some(ask), texts)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("find-value")));
        let texts = texts.map(|text| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(text)
                    .placeholder(tr("rule-value-example"))
            })
        });
        let mut subscriptions = vec![cx.observe(&search, |_, _, cx| cx.notify())];
        for text in &texts {
            subscriptions.push(cx.subscribe_in(text, window, |view, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.finish_filter(window, cx);
                }
            }));
        }
        let first = if ask.is_some() { &texts[0] } else { &search };
        first.update(cx, |field, cx| field.focus(window, cx));
        let of_column = Cells {
            column,
            last_column: column,
            ..cells
        };
        self.notice = None;
        self.popup = Some((
            at,
            Popup::Filter(Box::new(FilterBox {
                id,
                column,
                cells,
                values: values.into_iter().map(|(value, _)| value).collect(),
                search,
                scroll: UniformListScrollHandle::new(),
                content: content_of(&self.book, id, &[of_column]),
                ask,
                texts,
            })),
            subscriptions,
        ));
        cx.notify();
    }

    fn filter_at(&self, id: Id, column: u32, cells: Cells) -> Option<Filter> {
        let mut filters = self.book.filters(id).into_iter();
        let own = filters.find(|there| there.column == column && there.cells.intersects(&cells));
        own.map(|there| there.filter)
    }

    fn filter_popup(&mut self) -> Option<&mut FilterBox> {
        match &mut self.popup {
            Some((_, Popup::Filter(filter), _)) => Some(filter),
            _ => None,
        }
    }

    /// Changes which values are seen.
    fn change_seen(&mut self, change: impl FnOnce(&mut [bool]), cx: &mut Context<Self>) {
        let Some((_, Popup::Filter(there), _)) = &self.popup else {
            return;
        };
        let now = self.filter_at(there.id, there.column, there.cells);
        let mut seen = there.seen(now.as_ref());
        change(&mut seen);
        let filter = there.filter_of(&seen);
        self.put_filter(filter, cx);
    }

    fn put_filter(&mut self, filter: Option<Filter>, cx: &mut Context<Self>) {
        let Some((_, Popup::Filter(there), _)) = &self.popup else {
            return;
        };
        let (id, column, cells) = (there.id, there.column, there.cells);
        self.edit_on("step-filter", cx, |book| {
            book.set_filter(id, column, cells, filter.as_ref())
        });
    }

    /// Asks this, at once if it needs no value.
    fn ask_filter(&mut self, ask: Option<Ask>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(there) = self.filter_popup() else {
            return;
        };
        there.ask = ask;
        let field = match ask {
            Some(ask) if ask.values() == 0 => {
                return self.put_filter(Some(Filter::Ask(ask, Default::default())), cx);
            }
            Some(_) => there.texts[0].clone(),
            None => there.search.clone(),
        };
        field.update(cx, |field, cx| {
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        self.notice = None;
        cx.notify();
    }

    fn finish_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, Popup::Filter(there), _)) = &self.popup else {
            return;
        };
        if let Some(ask) = there.ask.filter(|ask| ask.values() > 0) {
            let texts = there
                .texts
                .each_ref()
                .map(|text| text.read(cx).value().trim().to_owned());
            let Some(values) = values_for(ask, &texts, Habits::of(&self.book)) else {
                self.notice = Some(tr("rule-needs-value"));
                return cx.notify();
            };
            self.put_filter(Some(Filter::Ask(ask, values)), cx);
            if self.notice.is_some() {
                return;
            }
        }
        self.close_popup(window, cx);
    }

    pub(super) fn filter_box(
        &self,
        there: &FilterBox,
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let filter = self.filter_at(there.id, there.column, there.cells);
        let has_search = there.ask.is_none() && !there.search.read(cx).value().is_empty();
        let found = there.found(cx);
        let first = offered(there.content, None)[0];
        let way = |id: &'static str, is_on: bool, ask: Option<Ask>| {
            chip(id, tr(id), is_on, p, cx)
                .flex_1()
                .on_click(cx.listener(move |view, _, window, cx| view.ask_filter(ask, window, cx)))
        };
        shell::interaction::floating_surface(p)
            .id("filter-box")
            .test_support()
            .role(Role::Dialog)
            .aria_label(tr("filter"))
            .shadow_lg()
            .w(px(300.))
            .p(metrics::S8)
            .flex()
            .flex_col()
            .gap(metrics::S8)
            .font_family(super::FAMILY)
            .text_size(metrics::text(cx))
            .text_color(p.ink)
            .child(
                div()
                    .flex()
                    .gap(metrics::S4)
                    .child(way("filter-values", there.ask.is_none(), None))
                    .child(way(
                        "filter-condition",
                        there.ask.is_some(),
                        there.ask.or(Some(first)),
                    )),
            )
            .map(|content| match there.ask {
                Some(ask) => content.children(self.filter_question(there, ask, p, cx)),
                None => content
                    .child(input(&there.search, cx).prefix(icon(
                        regular::SEARCH,
                        metrics::ICON,
                        p.muted,
                    )))
                    .child(self.values_list(there, filter.as_ref(), &found, p, cx)),
            })
            .children(match &filter {
                // Somebody wrote it in the file.
                Some(Filter::Formula(formula)) => Some(
                    div()
                        .text_size(metrics::text_small(cx))
                        .text_color(p.muted)
                        .child(format!("{}: ={formula}", tr("rule-formula"))),
                ),
                _ => None,
            })
            .children(self.notice.clone().map(|notice| {
                div()
                    .text_size(metrics::text_small(cx))
                    .text_color(CommandFamily::Red.color(p))
                    .child(notice)
            }))
            .child(
                div()
                    .flex()
                    .gap(metrics::S8)
                    .when(has_search && !found.is_empty(), |row| {
                        row.child(
                            button("only-these", p, cx)
                                .label_text(tr("only-these"), cx)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    let found = found.clone();
                                    let only = move |seen: &mut [bool]| {
                                        seen.fill(false);
                                        found.iter().for_each(|index| seen[*index] = true);
                                    };
                                    view.change_seen(only, cx);
                                })),
                        )
                    })
                    .when(filter.is_some(), |row| {
                        row.child(
                            button("show-all", p, cx)
                                .label_text(tr("show-all"), cx)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.put_filter(None, cx);
                                    view.ask_filter(None, window, cx);
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        primary_button("filter-done", p, cx)
                            .label_text(tr("done"), cx)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.finish_filter(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// What can be asked, and what is written for it.
    fn filter_question(
        &self,
        there: &FilterBox,
        now: Ask,
        p: Palette,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let asks = offered(there.content, Some(now)).into_iter().enumerate();
        let chips = asks.map(|(index, ask)| {
            chip(
                ("filter-ask", index),
                name_of(ask),
                is_same_sort(ask, now),
                p,
                cx,
            )
            .on_click(
                cx.listener(move |view, _, window, cx| view.ask_filter(Some(ask), window, cx)),
            )
        });
        let chips = div().flex().flex_wrap().gap(metrics::S4).children(chips);
        let field = |index: usize, name| input(&there.texts[index], cx).aria_label(tr(name));
        let values = match now {
            Ask::During(period) => {
                let choose = cx.listener(|view: &mut Self, period: &Period, window, cx| {
                    view.ask_filter(Some(Ask::During(*period)), window, cx)
                });
                Some(periods(period, choose, p, cx))
            }
            ask if ask.values() == 0 => None,
            ask if ask.values() == 1 => Some(field(0, "rule-value").into_any_element()),
            _ => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(metrics::S8)
                    .child(field(0, "rule-from"))
                    .child(div().text_color(p.muted).child(tr("rule-and")))
                    .child(field(1, "rule-to"))
                    .into_any_element(),
            ),
        };
        [chips.into_any_element()]
            .into_iter()
            .chain(values)
            .collect()
    }

    fn values_list(
        &self,
        there: &FilterBox,
        filter: Option<&Filter>,
        found: &[usize],
        p: Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        if found.is_empty() {
            let nothing = div().text_color(p.muted).child(tr("no-values"));
            return nothing.into_any_element();
        }
        let (seen, values) = (there.seen(filter), Rc::clone(&there.values));
        let found: Rc<[usize]> = found.into();
        let height = VALUE_ROW * found.len().min(SEEN_VALUES) as f32;
        let view = cx.weak_entity();
        let rows = uniform_list("filter-values-list", found.len(), move |range, _, cx| {
            let rows = range.map(|index| {
                let index = found[index];
                let (value, is_on) = (&values[index], seen[index]);
                let label = match value.shown.is_empty() {
                    true => tr("empty-value"),
                    false => value.shown.clone(),
                };
                let view = view.clone();
                div()
                    .id(("filter-value", index))
                    .role(Role::CheckBox)
                    .aria_label(label.clone())
                    .aria_toggled(is_on.into())
                    .h(VALUE_ROW)
                    .w_full()
                    .px(metrics::S6)
                    .flex()
                    .items_center()
                    .gap(metrics::S8)
                    .rounded(metrics::RADIUS)
                    .hover(|row| row.bg(p.hover))
                    .child(check_box(is_on, p))
                    .child(div().flex_1().min_w(Pixels::ZERO).truncate().child(label))
                    .child(
                        div()
                            .text_size(metrics::text_caption(cx))
                            .text_color(p.muted)
                            .child(value.count.to_string()),
                    )
                    .on_click(move |_, _, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.change_seen(|seen| seen[index] = !seen[index], cx);
                        });
                    })
            });
            rows.collect::<Vec<_>>()
        });
        let rows = rows.track_scroll(&there.scroll).h(height);
        ScrollBounce::new("filter-scroll", &there.scroll, rows).into_any_element()
    }
}
