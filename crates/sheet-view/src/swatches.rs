//! The colours to choose from in a menu: the usual ones, and each hue from dark to light.
use std::{cell::Cell, rc::Rc};

use fluent_bundle::FluentArgs;
use folio_format::Tone;
use gpui_kit::{component::menu::PopupMenuItem, prelude::*, *};
use shell::{
    metrics,
    palette::Palette,
    ribbon_keys,
    widgets::{menu_grid, tooltip},
};

use crate::{
    l10n::{tr, tr_args},
    ribbon::hsla,
};

/// Those of a model first: what one types is blue, links to others are green.
pub(crate) const COLORS: &[(&str, &str)] = &[
    ("#000000", "color-black"),
    ("#0000ff", "color-blue"),
    ("#008000", "color-green"),
    ("#c00000", "color-red"),
    ("#ed7d31", "color-orange"),
    ("#7030a0", "color-purple"),
    ("#808080", "color-grey"),
    ("#ffffff", "color-white"),
];
pub(crate) const FILLS: &[(&str, &str)] = &[
    ("#fff2cc", "color-yellow"),
    ("#ddebf7", "color-blue"),
    ("#e2efda", "color-green"),
    ("#fce4d6", "color-orange"),
    ("#f8cbcb", "color-red"),
    ("#e4dfec", "color-purple"),
    ("#ededed", "color-grey"),
    ("#1f4e79", "color-dark-blue"),
];
/// The hues whose tones are below them, as many as there are usual colours.
pub(crate) const HUES: [(&str, &str); 8] = [
    ("#1f4e79", "color-dark-blue"),
    ("#2e75b6", "color-blue"),
    ("#548235", "color-green"),
    ("#ffc000", "color-yellow"),
    ("#ed7d31", "color-orange"),
    ("#c00000", "color-red"),
    ("#7030a0", "color-purple"),
    ("#7f7f7f", "color-grey"),
];

/// One tone of a hue, as a file has it.
pub(crate) fn toned(hue: &str, tone: Tone) -> String {
    let rgb = u32::from_str_radix(&hue[1..], 16)
        .expect("a color")
        .to_be_bytes();
    let [r, g, b] = tone.of([rgb[1], rgb[2], rgb[3]]);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The colours beside one another, of which a click takes one.
///
/// The keys take the whole grid as one item, and then its first colour. After the letters of the
/// ribbon the arrows go through the colours.
pub(crate) fn swatches(
    usual: &[(&str, &str)],
    now: Option<Hsla>,
    p: Palette,
    choose: impl Fn(&str, &mut App) + 'static,
) -> PopupMenuItem {
    let usual = usual
        .iter()
        .map(|(value, name)| ((*value).to_owned(), tr(name)));
    let tones = Tone::ALL.into_iter().flat_map(|tone| {
        HUES.iter().map(move |(hue, name)| {
            let mut args = FluentArgs::new();
            args.set("color", tr(name).to_string());
            args.set("tone", tone.name());
            (toned(hue, tone), tr_args("color-tone", &args))
        })
    });
    let colors: Rc<[(String, SharedString)]> = usual.chain(tones).collect();
    let pressed = Rc::new(Cell::new(0));
    let (shown, taken) = (Rc::clone(&colors), Rc::clone(&pressed));
    let take: Rc<dyn Fn(usize, &mut Window, &mut App)> =
        Rc::new(move |index, _, cx| choose(&colors[index].0, cx));
    let chosen = Rc::clone(&take);
    PopupMenuItem::element(move |_, cx| {
        let marked = ribbon_keys::grid(HUES.len(), shown.len(), Rc::clone(&chosen), cx);
        let side = px(20.);
        let rows = shown.chunks(HUES.len()).enumerate().map(|(row, colors)| {
            let marks = colors.iter().enumerate().map(|(at, (value, label))| {
                let index = row * HUES.len() + at;
                let color = hsla(value).expect("a color");
                let (pressed, label) = (Rc::clone(&pressed), label.clone());
                div()
                    .id(("color", index))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .size(side)
                    .rounded(metrics::RADIUS)
                    .border_1()
                    .border_color(p.border)
                    .bg(color)
                    .when(
                        marked.map_or(now == Some(color), |at| at == index),
                        |mark| mark.border_2().border_color(p.accent),
                    )
                    .hover(|mark| mark.border_color(p.accent))
                    .tooltip(move |window, cx| tooltip(label.clone(), cx).build(window, cx))
                    .on_mouse_down(MouseButton::Left, move |_, _, _| pressed.set(index))
            });
            div()
                .flex()
                .gap(metrics::S4)
                // The usual ones stand apart from the tones.
                .when(row == 0, |row| row.pb(metrics::S4))
                .children(marks.collect::<Vec<_>>())
        });
        menu_grid(cx).child(
            div()
                .flex()
                .flex_col()
                .gap(metrics::S4)
                .children(rows.collect::<Vec<_>>()),
        )
    })
    .on_click(move |_, window, cx| take(taken.take(), window, cx))
}
