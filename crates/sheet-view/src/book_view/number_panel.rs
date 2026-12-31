//! What the number of a cell looks like, in the panel beside the page: its kind, the choices of
//! that kind, and the code for who wants another one.
use gpui_kit::{
    component::{
        Selectable as _,
        button::Button,
        menu::{DropdownMenu as _, PopupMenuItem},
    },
    prelude::*,
    *,
};
use sheet_core::{Shown, formatted};
use sheet_format::Input;
use shell::{
    icons::regular,
    metrics,
    palette::Palette,
    panels::tools::{self, TextField},
    widgets::{MenuTrigger as _, button, icon, input, tall_menu},
};

use super::BookView;
use crate::{
    formats::{Below, CURRENCIES, EXAMPLES, FRACTIONS, Kind, Style, TIMES, dates},
    l10n::{tr, tr_with},
    ribbon::{hsla, today},
    typed::Habits,
};

/// A number that shows what a format does with one below zero.
const BELOW: f64 = -1234.5;

fn here() -> String {
    sys_locale::get_locale().unwrap_or_default()
}

impl BookView {
    fn code_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &mut TextField {
        let new = || TextField::new(window, cx, |view, _, cx| view.write_code(cx));
        self.format_code.get_or_insert_with(new)
    }

    /// Gives the cells the code that somebody wrote in the panel.
    fn write_code(&mut self, cx: &mut Context<Self>) {
        let code = self.format_code.as_mut().and_then(|field| field.take(cx));
        if let Some(code) = code {
            self.set_format(if code.is_empty() { "general" } else { &code }, cx);
            cx.notify();
        }
    }

    /// The format panel, while cells are chosen.
    pub(super) fn number_panel(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = self.active_look();
        let code = self.active_format();
        self.code_field(window, cx).show(code.clone(), window, cx);
        let mut style = Style::read(&code);
        if look.kind() == sheet_format::Kind::YesNo {
            let kind = match look.is_box() {
                true => Kind::TickBox,
                false => Kind::YesNo,
            };
            style = Some(Style::usual(kind, Habits::default(), ""));
        }
        let Habits { order, numbers } = Habits::of(&self.book);
        let value = self.active().map(|(id, row, column)| {
            let value = self.book.value(id, row, column);
            (value, self.book.shown(id, row, column))
        });
        let number = match &value {
            Some((Input::Number(number, _), _)) => Some(*number),
            _ => None,
        };
        let sample = |code: &str, number: f64| -> Shown {
            formatted(&Input::Number(number, None), code, numbers)
        };
        let is_empty = |shown: &Shown| shown.text.trim().is_empty();
        let shown = match value {
            Some((_, shown)) if !is_empty(&shown) => shown,
            _ => {
                let number = match style.as_ref().map(|style| style.kind) {
                    Some(Kind::Date | Kind::Time) => today(),
                    Some(Kind::Fraction) => 2.75,
                    _ => BELOW,
                };
                sample(if code.is_empty() { "general" } else { &code }, number)
            }
        };
        let see = div()
            .w_full()
            .px(metrics::S8)
            .py(metrics::S8)
            .rounded(metrics::RADIUS)
            .border(metrics::SEPARATOR)
            .border_color(p.border)
            .bg(p.paper)
            .text_center()
            .truncate()
            .text_color(ink(&shown, p.ink))
            .child(shown.text.trim().to_owned());

        let kinds = Kind::ALL.chunks(2).map(|pair| {
            let row = pair.iter().map(|kind| {
                let is_on = style.as_ref().is_some_and(|style| style.kind == *kind);
                let (kind, id) = (*kind, ("number-kind", *kind as usize));
                let choice = tools::action(id, tr(kind.label()), p, cx);
                let choice = choice.selected(is_on).toggled(is_on).flex_1().w_auto();
                choice.on_click(cx.listener(move |view, _, _, cx| {
                    if let Kind::YesNo | Kind::TickBox = kind {
                        view.set_yes_no(kind == Kind::TickBox, cx);
                    } else if !is_on {
                        let style = Style::usual(kind, Habits::of(&view.book), &here());
                        view.set_format(&style.code(), cx);
                    }
                }))
            });
            div().flex().gap(metrics::S4).children(row)
        });
        let mut number_section = tools::section(tr("number-format"), p, cx)
            .child(tools::field(tr("format-sample"), see, p, cx))
            .children(kinds);

        // A row for each code, as the code writes a number.
        let list = |name: &'static str, codes: Vec<String>, number: f64, cx: &Context<Self>| {
            let rows = codes.into_iter().enumerate().map(|(index, choice)| {
                let text = sample(&choice, number).text.trim().to_owned();
                let is_on = choice == code;
                tools::action((name, index), text.into(), p, cx)
                    .selected(is_on)
                    .toggled(is_on)
                    .on_click(cx.listener(move |view, _, _, cx| view.set_format(&choice, cx)))
            });
            div().flex().flex_col().children(rows)
        };
        if let Some(style) = &style {
            match style.kind {
                Kind::Date => {
                    let day = number.filter(|number| *number >= 1.).unwrap_or_else(today);
                    let codes = dates(order, numbers.words);
                    let codes = list("date-style", codes, day, cx);
                    let field = tools::field(tr("date-style"), codes, p, cx);
                    number_section = number_section.child(field);
                }
                Kind::Time => {
                    // More than a day, so that the one that counts on is another one.
                    let codes = TIMES.map(str::to_owned).to_vec();
                    let codes = list("time-style", codes, 1.5625, cx);
                    let field = tools::field(tr("time-style"), codes, p, cx);
                    number_section = number_section.child(field);
                }
                Kind::Fraction => {
                    let codes = FRACTIONS.map(str::to_owned).to_vec();
                    let codes = list("fraction-style", codes, 2.3125, cx);
                    let field = tools::field(tr("fraction-style"), codes, p, cx);
                    number_section = number_section.child(field);
                }
                _ => {}
            }
            if style.kind == Kind::Money {
                let field = tools::field(tr("currency"), currencies(style, p, cx), p, cx);
                number_section = number_section.child(field);
            }
            if style.kind.has_decimals() {
                let places = (0..=6_usize).map(|places| {
                    let mut new = style.clone();
                    new.decimals = places;
                    let label = tr_with("decimals-count", "count", places);
                    let text: SharedString = places.to_string().into();
                    let control = button(("decimals", places), p, cx).accessibility_label(label);
                    let control = control.justify_center().child(text);
                    choice(control, style.decimals == places, new, cx)
                });
                let field = tools::field(tr("decimals"), tools::segments(p, places), p, cx);
                number_section = number_section.child(field);
            }
            if matches!(style.kind, Kind::Number | Kind::Percent) {
                let mut new = style.clone();
                new.groups = !new.groups;
                let groups = tools::action("number-groups", tr("number-groups"), p, cx);
                number_section = number_section.child(choice(groups, style.groups, new, cx));
            }
            if style.kind.has_negatives() {
                let number = match style.kind {
                    Kind::Percent => -0.125,
                    _ => BELOW,
                };
                let ways = Below::ALL.chunks(2).map(|pair| {
                    let row = pair.iter().map(|below| {
                        let mut new = style.clone();
                        new.below = *below;
                        let shown = sample(&new.code(), number);
                        let text: SharedString = shown.text.trim().to_owned().into();
                        let is_red = matches!(below, Below::Red | Below::RedBrackets);
                        let label = match is_red {
                            true => tr_with("negative-red", "sample", text.clone()),
                            false => text.clone(),
                        };
                        let control = button(("number-below", *below as usize), p, cx)
                            .accessibility_label(label)
                            .flex_1()
                            .min_w(Pixels::ZERO)
                            .child(div().truncate().text_color(ink(&shown, p.ink)).child(text));
                        choice(control, style.below == *below, new, cx)
                    });
                    div().flex().gap(metrics::S4).children(row)
                });
                let ways = div().flex().flex_col().gap(metrics::S2).children(ways);
                let field = tools::field(tr("negative-numbers"), ways, p, cx);
                number_section = number_section.child(field);
            }
        }

        let field = self.format_code.as_ref().expect("it is there now");
        let label = tr("format-code");
        let words = input(&field.input, cx).aria_label(label.clone());
        // A press beside it can choose other cells, and the code is for these.
        let words = div()
            .child(words)
            .on_mouse_down_out(cx.listener(|view, _: &MouseDownEvent, _, cx| view.write_code(cx)));
        let examples = EXAMPLES.iter().enumerate().map(|(index, example)| {
            let (choice, about, number) = *example;
            let text = sample(choice, number).text.trim().to_owned();
            let is_on = choice == code;
            let muted = div()
                .flex_shrink_0()
                .text_size(metrics::text_small(cx))
                .text_color(p.muted)
                .child(text);
            tools::action(("format-example", index), tr(about), p, cx)
                .selected(is_on)
                .toggled(is_on)
                .child(muted)
                .on_click(cx.listener(move |view, _, _, cx| view.set_format(choice, cx)))
        });
        let custom = tools::section(tr("format-custom"), p, cx)
            .child(tools::field(label, words, p, cx))
            .child(
                div()
                    .text_size(metrics::text_small(cx))
                    .text_color(p.muted)
                    .child(tr("format-about")),
            )
            .children(examples);
        div()
            .id("number-panel")
            .test_support()
            .flex_1()
            .min_h(Pixels::ZERO)
            .overflow_y_scroll()
            .child(
                tools::panel()
                    .gap(metrics::S16)
                    .child(number_section)
                    .child(custom),
            )
            .into_any_element()
    }
}

/// The color that a format asks for.
fn ink(shown: &Shown, usual: Hsla) -> Hsla {
    shown.color.as_deref().and_then(hsla).unwrap_or(usual)
}

/// A control that gives the cells this style.
fn choice(control: Button, is_on: bool, new: Style, cx: &Context<BookView>) -> Button {
    control
        .selected(is_on)
        .toggled(is_on)
        .on_click(cx.listener(move |view, _, _, cx| view.set_format(&new.code(), cx)))
}

/// The list of the money that a number can be.
fn currencies(style: &Style, p: Palette, cx: &Context<BookView>) -> impl IntoElement + use<> {
    let name = |code: &str| -> SharedString {
        let known = CURRENCIES.iter().find(|(known, _)| *known == code);
        match known {
            Some((_, name)) => format!("{} ({code})", tr(name)).into(),
            None => code.to_owned().into(),
        }
    };
    let shown = name(&style.currency);
    let view = cx.weak_entity();
    let style = style.clone();
    button("currency", p, cx)
        .w_full()
        .border(metrics::SEPARATOR)
        .border_color(p.border)
        .accessibility_label(tr("currency"))
        .child(
            div()
                .flex()
                .w_full()
                .items_center()
                .gap(metrics::ICON_GAP)
                .text_size(metrics::text(cx))
                .child(div().flex_1().min_w(Pixels::ZERO).truncate().child(shown))
                .child(icon(regular::CHEVRON_DOWN, metrics::SMALL_ICON, p.muted)),
        )
        .menu_trigger()
        .dropdown_menu(move |menu, window, _| {
            // That of this place first, and then by name.
            let own = crate::formats::currency_of(&here());
            let mut codes: Vec<_> = CURRENCIES.iter().map(|(code, _)| *code).collect();
            codes.sort_by_key(|code| (*code != own, name(code)));
            let menu = tall_menu(menu, window);
            codes.into_iter().fold(menu, |menu, code| {
                let (view, style) = (view.clone(), style.clone());
                let item = PopupMenuItem::new(name(code)).checked(style.currency == code);
                menu.item(item.on_click(move |_, _, cx| {
                    let style = style.clone();
                    let set = |view: &mut BookView, cx: &mut Context<BookView>| {
                        let style = style.with_currency(code, view.book.numbers());
                        view.set_format(&style.code(), cx);
                    };
                    let _ = view.update(cx, set);
                }))
            })
        })
}
