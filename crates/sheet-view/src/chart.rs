//! A chart of the numbers of a section, as an element of the size asked for.
use std::rc::Rc;

use fluent_bundle::FluentArgs;
use folio_format::{
    Chart, ChartKind as Kind, ChartWord, ChartWriter, Legend, NumberFormat, SeriesMark,
};
use folio_print::chart::{self as places, Colors, problem};
use gpui_kit::{
    IntoElement,
    component::plot::{PlotElement, label::measure_text_width},
    prelude::*,
    *,
};
use shell::{palette::Palette, widgets::tooltip};

use crate::{
    cells::rgb_of,
    l10n::{tr, tr_args, tr_with},
};

mod pie;
mod plot;

/// What a kind is called.
pub fn kind_name(kind: Kind) -> SharedString {
    match kind {
        Kind::Column => tr("chart-column"),
        Kind::Stacked => tr("chart-stacked"),
        Kind::Shares => tr("chart-shares"),
        Kind::Bar => tr("chart-bar"),
        Kind::StackedBar => tr("chart-stacked-bar"),
        Kind::SharesBar => tr("chart-shares-bar"),
        Kind::Line => tr("chart-line"),
        Kind::Area => tr("chart-area"),
        Kind::StackedArea => tr("chart-stacked-area"),
        Kind::Pie => tr("chart-pie"),
        Kind::Doughnut => tr("chart-doughnut"),
        Kind::Scatter => tr("chart-scatter"),
        Kind::Waterfall => tr("chart-waterfall"),
        Kind::Timeline => tr("chart-timeline"),
        Kind::Number => tr("chart-number"),
    }
}

/// How charts write their numbers, and what they say.
pub const WRITER: ChartWriter = ChartWriter {
    number: sheet_core::number_text,
    word,
    numbers: NumberFormat::ENGLISH,
};

fn word(word: ChartWord<'_>) -> String {
    let count = |number: usize| {
        let mut args = FluentArgs::new();
        args.set("count", number);
        args
    };
    let word = match word {
        ChartWord::Up => tr("chart-up"),
        ChartWord::Down => tr("chart-down"),
        ChartWord::Total => tr("chart-total"),
        ChartWord::Others(number) => tr_args("chart-others", &count(number)),
        ChartWord::NotDrawn(number) => tr_args("chart-not-drawn", &count(number)),
        ChartWord::Only(name) => tr_with("chart-only", "name", name),
        ChartWord::Thousands => tr("chart-in-thousands"),
        ChartWord::Millions => tr("chart-in-millions"),
        ChartWord::Billions => tr("chart-in-billions"),
        ChartWord::Trillions => tr("chart-in-trillions"),
        ChartWord::Empty => tr("chart-empty"),
        ChartWord::PieBelowZero => tr("chart-pie-below-zero"),
        ChartWord::PieZero => tr("chart-pie-zero"),
        ChartWord::TooMany => tr("chart-too-many"),
        ChartWord::TooManyRecords => tr("chart-too-many-records"),
        ChartWord::NoDates => tr("chart-no-dates"),
        ChartWord::Today => tr("chart-today"),
        ChartWord::Quarter(quarter) => tr_args("chart-quarter", &count(quarter as usize)),
    };
    word.into()
}

/// What someone hears who does not see it.
fn spoken(chart: &Chart) -> SharedString {
    match &chart.title {
        Some(title) => format!("{title}. {}", kind_name(chart.kind)).into(),
        None => kind_name(chart.kind),
    }
}

fn colors(p: Palette) -> Colors {
    Colors {
        ink: rgb_of(p.ink),
        muted: rgb_of(p.muted),
        border: rgb_of(p.border),
        paper: rgb_of(p.paper),
        is_dark: p.dark,
        accent: None,
    }
}

fn hsla([red, green, blue]: [u8; 3]) -> Hsla {
    rgb(u32::from_be_bytes([0, red, green, blue])).into()
}

fn on_screen(rect: folio_print::Rect) -> Bounds<Pixels> {
    let corner = point(px(rect.left), px(rect.top));
    Bounds::new(corner, size(px(rect.width), px(rect.height)))
}

fn as_wide(window: &mut Window) -> impl FnMut(&str, f32) -> f32 {
    |text, size| measure_text_width(&text.to_owned().into(), px(size), window)
}

/// One number, large, with what it is compared with.
fn number(chart: &Chart, room: Size<Pixels>, zoom: f32, p: Palette, window: &mut Window) -> Div {
    let whole = (room.width.into(), room.height.into());
    let big = places::big(chart, whole, zoom, &colors(p), &mut as_wide(window));
    let texts = big.texts().map(|text| {
        div()
            .absolute()
            .left(px(text.at.0))
            .top(px(text.at.1))
            .text_size(px(text.size))
            .line_height(px(text.size * 1.2))
            .whitespace_nowrap()
            .when(text.bold, |own| own.font_weight(FontWeight::SEMIBOLD))
            .text_color(hsla(text.color))
            .child(text.text)
    });
    div().relative().size_full().children(texts)
}

/// The chart as an element of this size. Its texts have the font around it.
pub(crate) fn chart(
    id: impl Into<ElementId>,
    chart: Rc<Chart>,
    size: Size<Pixels>,
    zoom: f32,
    palette: Palette,
) -> impl IntoElement {
    View {
        id: id.into(),
        chart,
        size,
        zoom,
        p: palette,
    }
}

#[derive(IntoElement)]
struct View {
    id: ElementId,
    chart: Rc<Chart>,
    size: Size<Pixels>,
    zoom: f32,
    p: Palette,
}

/// A name that is cut where it has no room, and is whole under the pointer.
fn name(
    id: impl Into<ElementId>,
    text: SharedString,
    size: Pixels,
    room: Pixels,
    window: &mut Window,
) -> Stateful<Div> {
    let is_cut = px(measure_text_width(&text, size, window)) > room;
    div()
        .id(id)
        .min_w(Pixels::ZERO)
        .max_w(room.ceil())
        .text_size(size)
        .truncate()
        .when(is_cut, |name| {
            let text = text.clone();
            name.tooltip(move |window, cx| tooltip(text.clone(), cx).build(window, cx))
        })
        .child(text)
}

impl RenderOnce for View {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let (p, zoom) = (self.p, self.zoom);
        let z = |size: f32| px(size * zoom);
        let (kept, rest) = places::series(&self.chart);
        let colors = colors(p);
        let room = (self.size.width.into(), self.size.height.into());
        let problem = problem(&self.chart, &kept, room, zoom);
        let title = self.chart.title.clone().map(|title| {
            name("title", title.into(), z(13.), self.size.width, window)
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(z(18.))
        });
        let keys = match problem {
            Some(_) => Vec::new(),
            None => places::legend(&self.chart, &kept, &rest, &colors),
        };
        let mut marks = kept.iter().map(|of| places::mark_of(&self.chart, *of));
        let is_line = marks.all(|mark| mark == SeriesMark::Line);
        let side = self.chart.look.legend.unwrap_or(Legend::Top);
        let is_beside = matches!(side, Legend::Right | Legend::Left) && !keys.is_empty();
        let keys: Vec<_> = keys
            .into_iter()
            .enumerate()
            .map(|(at, key)| {
                div()
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .children(key.color.map(|color| {
                        div()
                            .flex_shrink_0()
                            .w(z(if is_line { 14. } else { 9. }))
                            .h(z(if is_line { 2.5 } else { 9. }))
                            .rounded(z(2.))
                            .bg(hsla(color))
                    }))
                    .child(name(("key", at), key.text.into(), z(11.5), z(180.), window))
            })
            .collect();
        let lines = (self.size.height * 0.4 / z(18.)).floor().max(1.);
        let title_height = if title.is_some() { 26. } else { 0. };
        let keys = (!keys.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .overflow_hidden()
                .flex()
                .gap_x(z(14.))
                .gap_y(z(2.))
                .line_height(z(16.))
                .text_color(p.muted)
                .map(|list| match is_beside {
                    true => list.flex_col().max_w(self.size.width * 0.4),
                    // Whole lines, and most of a small chart is left to it.
                    false => list.flex_wrap().max_h(z(18. * lines - 2.)),
                })
                .children(keys)
        });
        let (above, beside, below) = match side {
            Legend::Bottom => (None, None, keys),
            _ if is_beside => (None, keys, None),
            _ => (keys, None, None),
        };
        let has_head = title.is_some() || above.is_some();
        let head = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(z(4.))
            .pb(z(8.))
            .children(title)
            .children(above);
        let body = match problem {
            Some(problem) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_center()
                .text_size(z(12.))
                .text_color(p.muted)
                .child(word(problem))
                .into_any_element(),
            None if self.chart.kind == Kind::Number => number(
                &self.chart,
                self.size - size(px(0.), z(title_height)),
                zoom,
                p,
                window,
            )
            .into_any_element(),
            None if self.chart.kind.is_round() => pie::pie(
                self.chart,
                self.size - size(px(0.), z(title_height)),
                zoom,
                p,
                window,
            )
            .into_any_element(),
            None => PlotElement::new(plot::Plotted::new(self.chart, zoom, p)).into_any_element(),
        };
        div()
            .id(self.id)
            .w(self.size.width)
            .h(self.size.height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_color(p.ink)
            .when(has_head, |view| view.child(head))
            .child(
                div()
                    .flex_1()
                    .min_h(Pixels::ZERO)
                    .flex()
                    .items_center()
                    .gap(z(16.))
                    .when(side == Legend::Left, |row| row.flex_row_reverse())
                    .child(div().flex_1().min_w(Pixels::ZERO).h_full().child(body))
                    .children(beside),
            )
            .children(below.map(|keys| keys.pt(z(8.))))
    }
}
