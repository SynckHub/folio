//! Small boxes over the page: something to write for a command.
use std::rc::Rc;

use gpui_kit::{
    component::{
        input::{InputEvent, InputState, Textarea, TextareaState},
        menu::PopupMenu,
    },
    prelude::*,
    *,
};
use shell::{
    icons::regular,
    metrics,
    palette::{CommandFamily, Palette},
    widgets::{ButtonLabel as _, button, icon, input, primary_button},
};

use super::{BookView, conditions::chip, filters::FilterBox};
use crate::l10n::tr;

/// What to do with what was written. It says what is wrong, or nothing.
type Done = Rc<dyn Fn(&mut BookView, Vec<String>, &mut Window, &mut Context<BookView>) -> bool>;

pub(super) enum Popup {
    Menu(Entity<PopupMenu>),
    Ask(Ask),
    Filter(Box<FilterBox>),
    /// One that looks after itself.
    Own(AnyView),
    Rules(Box<super::conditions::Rules>),
}

pub(super) struct Ask {
    title: SharedString,
    about: SharedString,
    fields: Vec<(SharedString, Field)>,
    done: Done,
    focus: FocusHandle,
}

enum Field {
    Line(Entity<InputState>),
    Lines(Entity<TextareaState>),
    One(Vec<SharedString>, usize),
    Some(Vec<SharedString>, Vec<bool>),
    /// Those that count, in their order, and which ones go down.
    Order(Vec<SharedString>, Vec<(usize, bool)>),
}

impl Field {
    /// What is written, or the numbers of what is chosen: `2`, `0,2` or `0,-2`.
    fn answer(&self, cx: &App) -> String {
        let list = |numbers: Vec<String>| numbers.join(",");
        match self {
            Self::Line(field) => field.read(cx).value().trim().to_owned(),
            Self::Lines(field) => field.read(cx).value().trim().to_owned(),
            Self::One(_, chosen) => chosen.to_string(),
            Self::Some(_, on) => {
                let on = on.iter().enumerate().filter(|(_, on)| **on);
                list(on.map(|(index, _)| index.to_string()).collect())
            }
            Self::Order(_, keys) => {
                let sign = |down: bool| if down { "-" } else { "" };
                let keys = keys.iter();
                list(
                    keys.map(|(index, down)| format!("{}{index}", sign(*down)))
                        .collect(),
                )
            }
        }
    }

    /// Whether one is chosen, and what it says.
    fn shown(&self, index: usize, name: &SharedString) -> (bool, SharedString) {
        match self {
            Self::One(_, chosen) => (*chosen == index, name.clone()),
            Self::Some(_, on) => (on[index], name.clone()),
            Self::Order(_, keys) => match keys.iter().position(|(at, _)| *at == index) {
                Some(place) => {
                    let sign = if keys[place].1 { "↓" } else { "↑" };
                    let place = match keys.len() {
                        1 => String::new(),
                        _ => format!("{}  ", place + 1),
                    };
                    (true, format!("{place}{name} {sign}").into())
                }
                None => (false, name.clone()),
            },
            Self::Line(_) | Self::Lines(_) => (false, name.clone()),
        }
    }

    fn click(&mut self, index: usize) {
        match self {
            Self::One(_, chosen) => *chosen = index,
            Self::Some(_, on) => on[index] = !on[index],
            // Up, then down, and then it does not count.
            Self::Order(_, keys) => match keys.iter_mut().position(|(at, _)| *at == index) {
                None => keys.push((index, false)),
                Some(at) if keys[at].1 => _ = keys.remove(at),
                Some(at) => keys[at].1 = true,
            },
            Self::Line(_) | Self::Lines(_) => {}
        }
    }
}

/// Something to write: its name, what is in it, and what an example is.
pub(crate) struct Question {
    pub label: SharedString,
    pub text: String,
    pub example: SharedString,
    how: How,
}

enum How {
    Line,
    Lines,
    One(Vec<SharedString>, usize),
    Some(Vec<SharedString>),
    Order(Vec<SharedString>, Vec<(usize, bool)>),
}

impl Question {
    pub fn line(label: &str, text: impl Into<String>, example: &str) -> Self {
        Self {
            label: tr(label),
            text: text.into(),
            example: tr(example),
            how: How::Line,
        }
    }

    pub fn lines(label: &str, text: impl Into<String>, example: &str) -> Self {
        Self {
            how: How::Lines,
            ..Self::line(label, text, example)
        }
    }

    fn choice(label: &str, how: How) -> Self {
        Self {
            label: tr(label),
            text: String::new(),
            example: SharedString::default(),
            how,
        }
    }

    /// One of several.
    pub fn one(label: &str, names: Vec<SharedString>, chosen: usize) -> Self {
        Self::choice(label, How::One(names, chosen))
    }

    /// Any of them, and at first all.
    pub fn some(label: &str, names: Vec<SharedString>) -> Self {
        Self::choice(label, How::Some(names))
    }

    /// Any of them, one after another, each up or down.
    pub fn order(label: &str, names: Vec<SharedString>, keys: Vec<(usize, bool)>) -> Self {
        Self::choice(label, How::Order(names, keys))
    }
}

impl BookView {
    pub(crate) fn ask(
        &mut self,
        title: SharedString,
        about: SharedString,
        questions: Vec<Question>,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl Fn(&mut Self, Vec<String>, &mut Window, &mut Context<Self>) -> bool + 'static,
    ) {
        let mut subscriptions = Vec::new();
        let fields: Vec<_> = questions
            .into_iter()
            .map(|question| {
                let is_lines = match question.how {
                    How::Line => false,
                    How::Lines => true,
                    How::One(names, chosen) => {
                        return (question.label, Field::One(names, chosen));
                    }
                    How::Some(names) => {
                        let on = vec![true; names.len()];
                        return (question.label, Field::Some(names, on));
                    }
                    How::Order(names, keys) => {
                        return (question.label, Field::Order(names, keys));
                    }
                };
                if is_lines {
                    let field = cx.new(|cx| {
                        let mut state = TextareaState::new(window, cx)
                            .auto_grow(4, 16)
                            .placeholder(question.example);
                        state.set_value(question.text, window, cx);
                        state
                    });
                    return (question.label, Field::Lines(field));
                }
                let field = cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(question.text)
                        .placeholder(question.example)
                });
                subscriptions.push(cx.subscribe_in(
                    &field,
                    window,
                    |view, _, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            view.answer(window, cx);
                        }
                    },
                ));
                (question.label, Field::Line(field))
            })
            .collect();
        let focus = cx.focus_handle();
        match &fields.first().expect("something is asked").1 {
            Field::Line(field) => field.update(cx, |field, cx| {
                field.focus(window, cx);
                field.select_all(window, cx);
            }),
            Field::Lines(field) => field.update(cx, |field, cx| field.focus(window, cx)),
            _ => window.focus(&focus, cx),
        }
        let at = self.beside_selection();
        self.popup = Some((
            at,
            Popup::Ask(Ask {
                // The sign of a command that asks something.
                title: title.trim_end_matches('…').to_owned().into(),
                about,
                fields,
                done: Rc::new(done),
                focus,
            }),
            subscriptions,
        ));
        self.notice = None;
        cx.notify();
    }

    /// Under the selected cells, where a box does not cover them.
    pub(super) fn beside_selection(&self) -> Point<Pixels> {
        let usual = self.pane.frame.card.origin + point(px(80.), px(48.));
        let Some((id, cells)) = self.range() else {
            return usual;
        };
        let Some(frame) = self.pane.frame.grid(id) else {
            return usual;
        };
        let rect = frame.rect(cells);
        let card = self.pane.frame.card;
        point(
            rect.left().clamp(card.left(), card.right()),
            (rect.bottom() + px(6.)).clamp(card.top() + px(24.), card.bottom()),
        )
    }

    /// For a box that is higher than the room under the cells.
    pub(super) fn right_of_selection(&self) -> Point<Pixels> {
        let under = self.beside_selection();
        let Some((id, cells)) = self.range() else {
            return under;
        };
        let rect = self.pane.frame.grid(id).map(|frame| frame.rect(cells));
        let card = self.pane.frame.card;
        rect.map_or(under, |rect| {
            point(
                (rect.right() + px(8.)).clamp(card.left(), card.right()),
                rect.top().clamp(card.top(), card.bottom()),
            )
        })
    }

    pub(super) fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, Popup::Ask(ask), _)) = &self.popup else {
            return;
        };
        let answers = ask.fields.iter().map(|(_, field)| field.answer(cx));
        let answers = answers.collect();
        let done = Rc::clone(&ask.done);
        let asked = self.popup.take();
        self.notice = None;
        if done(self, answers, window, cx) {
            // What it did may have put the caret somewhere.
            if self.popup.is_none() && self.focused_text(window, cx).is_none() {
                self.focus_view(window, cx);
            }
        } else {
            self.popup = asked;
        }
        cx.notify();
    }

    pub(super) fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.take().is_some() {
            self.notice = None;
            match &self.typing {
                Some(typing) => typing.editor.focus_handle(cx).focus(window, cx),
                None => self.focus_view(window, cx),
            }
            cx.notify();
        }
    }

    pub(super) fn popup_layer(
        &self,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (at, popup, _) = self.popup.as_ref()?;
        let content = match popup {
            Popup::Menu(menu) => div().occlude().child(menu.clone()).into_any_element(),
            Popup::Ask(ask) => self.ask_box(ask, p, cx),
            Popup::Filter(list) => self.filter_box(list, p, cx),
            Popup::Own(content) => content.clone().into_any_element(),
            Popup::Rules(rules) => self.conditions_box(rules, p, cx),
        };
        let content = match popup {
            Popup::Menu(_) => content,
            // Anywhere else closes it.
            _ => div()
                .occlude()
                .on_mouse_down_out(cx.listener(|view, _, window, cx| view.close_popup(window, cx)))
                .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        window.prevent_default();
                        view.close_popup(window, cx);
                    } else if event.keystroke.key == "enter"
                        && matches!(&view.popup, Some((_, Popup::Ask(ask), _))
                            if event.keystroke.modifiers.secondary(cx)
                                || ask.focus.is_focused(window))
                    {
                        cx.stop_propagation();
                        window.prevent_default();
                        view.answer(window, cx);
                        view.save_condition(window, cx);
                    }
                }))
                .child(content)
                .into_any_element(),
        };
        let _ = window;
        let layer = deferred(
            anchored()
                .position(*at)
                .snap_to_window_with_margin(px(8.))
                .child(content),
        );
        Some(
            layer
                .with_priority(gpui_kit::base::POPUP_PRIORITY)
                .into_any_element(),
        )
    }

    fn ask_box(&self, ask: &Ask, p: Palette, cx: &Context<Self>) -> AnyElement {
        let has_lines = ask.fields.iter().any(|(_, f)| matches!(f, Field::Lines(_)));
        shell::interaction::floating_surface(p)
            .id("ask")
            .test_support()
            .track_focus(&ask.focus)
            .role(Role::Dialog)
            .aria_label(ask.title.clone())
            .shadow_lg()
            .w(if has_lines { px(560.) } else { px(340.) })
            .p(metrics::S12)
            .flex()
            .flex_col()
            .gap(metrics::S8)
            .font_family(super::FAMILY)
            .text_size(metrics::text(cx))
            .text_color(p.ink)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(ask.title.clone()),
            )
            .when(!ask.about.is_empty(), |ask_box| {
                ask_box.child(
                    div()
                        .text_size(metrics::text_small(cx))
                        .text_color(p.muted)
                        .child(ask.about.clone()),
                )
            })
            .children(ask.fields.iter().enumerate().map(|(at, (label, field))| {
                let only = ask.fields.len() == 1;
                div()
                    .flex()
                    .flex_col()
                    .gap(metrics::S4)
                    .when(!only, |row| {
                        row.child(
                            div()
                                .text_size(metrics::text_small(cx))
                                .text_color(p.muted)
                                .child(label.clone()),
                        )
                    })
                    .child(match field {
                        Field::Line(field) => input(field, cx)
                            .aria_label(label.clone())
                            .into_any_element(),
                        Field::Lines(field) => div()
                            .font_family("JetBrains Mono")
                            .child(
                                Textarea::new(field)
                                    .aria_label(label.clone())
                                    .text_size(metrics::text_small(cx)),
                            )
                            .into_any_element(),
                        Field::One(names, _) | Field::Some(names, _) | Field::Order(names, _) => {
                            let chips = names.iter().enumerate().map(|(index, name)| {
                                let (is_on, text) = field.shown(index, name);
                                let click = cx.listener(move |view: &mut Self, _, _, cx| {
                                    if let Some((_, Popup::Ask(ask), _)) = &mut view.popup {
                                        ask.fields[at].1.click(index);
                                        cx.notify();
                                    }
                                });
                                chip(("choice", at * 1000 + index), text, is_on, p, cx)
                                    .on_click(click)
                            });
                            div()
                                .id(("choices", at))
                                .max_h(px(180.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_wrap()
                                .gap(metrics::S4)
                                .children(chips)
                                .into_any_element()
                        }
                    })
            }))
            .children(self.notice.clone().map(|notice| {
                div()
                    .text_size(metrics::text_small(cx))
                    .text_color(CommandFamily::Red.color(p))
                    .child(notice)
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(metrics::S8)
                    .child(
                        button("ask-cancel", p, cx)
                            .label_text(tr("cancel"), cx)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.close_popup(window, cx);
                            })),
                    )
                    .child(
                        primary_button("ask-done", p, cx)
                            .label_text(tr("done"), cx)
                            .on_click(cx.listener(|view, _, window, cx| view.answer(window, cx))),
                    ),
            )
            .into_any_element()
    }
}

pub(super) fn check_box(is_on: bool, p: Palette) -> Div {
    div()
        .flex_none()
        .size(px(14.))
        .rounded(px(3.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .border_color(if is_on { p.accent } else { p.muted })
        .when(is_on, |mark| {
            mark.bg(p.accent)
                .child(icon(regular::CHECKMARK, px(10.), white()))
        })
}
