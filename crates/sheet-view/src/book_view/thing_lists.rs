//! What one can choose for the charts, shapes, pictures and lines that are selected: the same
//! lists in the ribbon and under the right button.
use std::rc::Rc;

use folio_format::{CellLine, ChartKind, SeriesMark, Show, Window as Part, Words};
use gpui_kit::{
    component::menu::{PopupMenu, PopupMenuItem},
    prelude::*,
    *,
};
use sheet_format::Input;
use shell::{
    palette::{CommandFamily, Palette},
    widgets::CommandIcon,
};
use slide_format::{Kind, Shape, Thing};

use super::{BookView, Question};
use crate::{
    chart,
    commands::Command,
    l10n::tr,
    ribbon::{RibbonTab, hsla},
    shape::Sort,
    shapes::{shape_icon, shape_name},
    swatches::{COLORS, swatches},
    typed::{self, Habits},
};

const WEIGHTS: [&str; 5] = ["0.25", "thin", "medium", "thick", "6"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThingList {
    ChartKind,
    Legend,
    Axes,
    Series,
    Shape,
    Weight,
    Pattern,
    LineColor,
    Heads,
}

impl ThingList {
    pub(super) const ALL: [Self; 9] = [
        Self::ChartKind,
        Self::Legend,
        Self::Axes,
        Self::Series,
        Self::Shape,
        Self::Weight,
        Self::Pattern,
        Self::LineColor,
        Self::Heads,
    ];

    /// Its id in the ribbon, and what it is called.
    pub(crate) fn name(self) -> (&'static str, &'static str) {
        match self {
            Self::ChartKind => ("chart-kind-menu", "chart-kind"),
            Self::Legend => ("chart-legend-menu", "chart-legend"),
            Self::Axes => ("chart-axes-menu", "chart-axes"),
            Self::Series => ("chart-series-menu", "chart-series"),
            Self::Shape => ("change-shape-menu", "change-shape"),
            Self::Weight => ("border-weight-menu", "thing-border"),
            Self::Pattern => ("border-pattern-menu", "thing-border-style"),
            Self::LineColor => ("border-color-menu", "thing-border-color"),
            Self::Heads => ("line-heads-menu", "line-heads"),
        }
    }
}

/// What is selected, as it was when a list opened.
#[derive(Clone, Default)]
pub(crate) struct ThingsNow {
    things: Vec<Thing>,
    pub(crate) chart: Option<ChartNow>,
}

#[derive(Clone)]
pub(crate) struct ChartNow {
    part: Part,
    pub(crate) series: Vec<SeriesNow>,
    habits: Habits,
}

#[derive(Clone)]
pub(crate) struct SeriesNow {
    name: SharedString,
    /// Its line among what the chart says, or how a new one names it.
    line: Option<usize>,
    from: String,
    /// The window shows it even if no line names it.
    is_in_window: bool,
    words: Words,
}

#[derive(Clone, Copy)]
enum LineChange {
    Weight(&'static str),
    Pattern(&'static str),
    Color(Option<folio_format::TextColor>),
}

impl ThingsNow {
    fn all(&self, is: impl Fn(&Thing) -> bool) -> bool {
        !self.things.is_empty() && self.things.iter().all(is)
    }

    fn is_line(&self) -> bool {
        self.all(|thing| thing.kind == Kind::Line)
    }

    /// The lists that mean something for it.
    pub(crate) fn has(&self, list: ThingList) -> bool {
        match list {
            ThingList::ChartKind | ThingList::Series => self.chart.is_some(),
            ThingList::Legend => {
                let kind = self.chart_kind();
                kind.is_some_and(|kind| kind.is_round() || kind.has_axes())
            }
            ThingList::Axes => self.chart_kind().is_some_and(ChartKind::has_axes),
            ThingList::Shape => self.all(|thing| thing.kind == Kind::Text),
            ThingList::Weight | ThingList::Pattern | ThingList::LineColor => {
                !self.things.is_empty()
            }
            ThingList::Heads => self.is_line(),
        }
    }

    pub(crate) fn are_several(&self) -> bool {
        self.things.len() > 1
    }

    pub(crate) fn label(&self, list: ThingList) -> SharedString {
        tr(match list {
            ThingList::Weight if self.is_line() => "line-weight",
            ThingList::Pattern if self.is_line() => "line-pattern",
            ThingList::LineColor if self.is_line() => "line-color",
            _ => list.name().1,
        })
    }

    pub(crate) fn chart_kind(&self) -> Option<ChartKind> {
        self.chart.as_ref().map(|chart| kind_of(&chart.part))
    }

    fn line(&self) -> Option<CellLine> {
        self.things.first()?.attributes.border().flatten()
    }
}

fn kind_of(part: &Part) -> ChartKind {
    match part.show {
        Some(Show::Chart(kind)) => kind,
        _ => ChartKind::Column,
    }
}

/// Whether its numbers are written.
fn has_numbers(part: &Part) -> bool {
    let is_usual = kind_of(part).writes_numbers();
    said(&part.words, "numbers").map_or(is_usual, |said| said != "no")
}

fn said(words: &Words, name: &str) -> Option<String> {
    let (_, value) = words.iter().rev().find(|(own, _)| own == name)?;
    Some(value.clone().unwrap_or_default())
}

/// An item that is done to the view.
fn item(
    view: &WeakEntity<BookView>,
    label: SharedString,
    is_on: bool,
    done: impl Fn(&mut BookView, &mut Window, &mut Context<BookView>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label)
        .checked(is_on)
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| done(view, window, cx));
        })
}

/// One that says a word of what is selected, or takes it back.
fn word(
    view: &WeakEntity<BookView>,
    label: SharedString,
    is_on: bool,
    name: &'static str,
    value: Option<&str>,
) -> PopupMenuItem {
    let value = value.map(str::to_owned);
    item(view, label, is_on, move |view, _, cx| {
        view.set_thing_word(name, value.as_deref(), cx);
    })
}

/// What a list holds.
pub(crate) fn thing_items(
    list: ThingList,
    menu: PopupMenu,
    now: &Rc<ThingsNow>,
    view: &WeakEntity<BookView>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let p = Palette::interface(cx);
    let line = now.line();
    match (list, &now.chart) {
        (ThingList::ChartKind, Some(chart)) => {
            let show = kind_of(&chart.part);
            ChartKind::ALL.into_iter().fold(menu, |menu, kind| {
                let label = chart::kind_name(kind);
                menu.item(item(view, label, kind == show, move |view, _, cx| {
                    view.show_chart_as(kind, cx);
                }))
            })
        }
        (ThingList::Legend, Some(chart)) => {
            let places = [
                (None, "chart-legend-usual"),
                (Some("top"), "chart-legend-top"),
                (Some("right"), "chart-legend-right"),
                (Some("bottom"), "chart-legend-bottom"),
                (Some("left"), "chart-legend-left"),
                (Some("none"), "chart-legend-none"),
            ];
            let own = said(&chart.part.words, "legend");
            places.into_iter().fold(menu, |menu, (value, label)| {
                let is_on = own.as_deref() == value;
                menu.item(word(view, tr(label), is_on, "legend", value))
            })
        }
        (ThingList::Axes, Some(chart)) => {
            let is_right = |series: &SeriesNow| said(&series.words, "axis").is_some();
            let is_scatter = kind_of(&chart.part) == ChartKind::Scatter;
            let mut axes = vec![("y", "axis-values", true), ("x", "axis-labels", is_scatter)];
            if chart.series.iter().any(is_right) {
                axes.push(("right", "axis-right", true));
            }
            axes.into_iter()
                .fold(menu, |menu, (axis, label, has_numbers)| {
                    let (now, view) = (Rc::clone(now), view.clone());
                    menu.submenu(tr(label), window, cx, move |menu, window, cx| {
                        let chart = now.chart.as_ref().expect("it is of a chart");
                        axis_items(menu, axis, label, has_numbers, chart, &view, window, cx)
                    })
                })
        }
        (ThingList::Series, Some(chart)) => {
            let kind = kind_of(&chart.part);
            let has_numbers = has_numbers(&chart.part);
            let is_one = kind.has_one_series();
            let series = chart
                .series
                .iter()
                .take(if is_one { 1 } else { usize::MAX });
            series.fold(menu, |menu, series| {
                let (series, view) = (series.clone(), view.clone());
                menu.submenu(series.name.clone(), window, cx, move |menu, window, cx| {
                    series_items(menu, (kind, has_numbers), &series, &view, window, cx)
                })
            })
        }
        (ThingList::Shape, _) => {
            let own = now.things.first().and_then(Thing::shape);
            let none = word(view, tr("shape-none"), own.is_none(), "shape", None);
            let menu = menu.scrollable(true).max_h(px(360.)).item(none);
            Shape::ALL.into_iter().fold(menu, |menu, shape| {
                let sign = CommandIcon::new(shape_icon(shape), CommandFamily::Neutral, p);
                let is_on = own == Some(shape);
                let item = word(view, shape_name(shape), is_on, "shape", Some(shape.name()));
                menu.item(item.icon(sign.menu()))
            })
        }
        (ThingList::Weight, _) => {
            let of_line = |label, is_on, change| {
                item(view, tr(label), is_on, move |view, _, cx| {
                    view.change_line(change, cx)
                })
            };
            let menu = match now.is_line() {
                true => menu,
                false => menu.item(of_line("line-none", line.is_none(), None)),
            };
            WEIGHTS.into_iter().fold(menu, |menu, weight| {
                let style = CellLine::read(weight).flatten().expect("a line").style;
                let is_on = line.is_some_and(|line| line.style.width() == style.width());
                let label = match weight {
                    "0.25" => "line-hairline",
                    "thin" => "line-thin",
                    "medium" => "line-medium",
                    "thick" => "line-thick",
                    _ => "line-very-thick",
                };
                menu.item(of_line(label, is_on, Some(LineChange::Weight(weight))))
            })
        }
        (ThingList::Pattern, _) => {
            let patterns = [
                ("solid", "line-solid"),
                ("dashed", "line-dashed"),
                ("dotted", "line-dotted"),
            ];
            patterns.into_iter().fold(menu, |menu, (pattern, label)| {
                let own = line.map(|line| line.style.pattern.name().unwrap_or("solid"));
                let change = Some(LineChange::Pattern(pattern));
                menu.item(item(
                    view,
                    tr(label),
                    own == Some(pattern),
                    move |view, _, cx| view.change_line(change, cx),
                ))
            })
        }
        (ThingList::LineColor, _) => {
            let own = line.and_then(|line| line.color);
            let own = own.map(|color| {
                rgb({
                    let [r, g, b] = color.rgb();
                    u32::from_be_bytes([0, r, g, b])
                })
                .into()
            });
            color_items(menu, own, p, view, |view, color, cx| {
                let color = folio_format::TextColor::read(color);
                view.change_line(Some(LineChange::Color(color)), cx);
            })
        }
        (ThingList::Heads, _) => {
            let own = now.things.first().map(Thing::heads);
            let all = [
                ("line-heads-none", (false, false), None),
                ("line-heads-end", (false, true), Some("end")),
                ("line-heads-start", (true, false), Some("start")),
                ("line-heads-both", (true, true), Some("both")),
            ];
            all.into_iter().fold(menu, |menu, (label, at, value)| {
                menu.item(word(view, tr(label), own == Some(at), "arrow", value))
            })
        }
        (_, None) => menu,
    }
}

fn color_items(
    menu: PopupMenu,
    now: Option<Hsla>,
    p: Palette,
    view: &WeakEntity<BookView>,
    done: impl Fn(&mut BookView, &str, &mut Context<BookView>) + 'static,
) -> PopupMenu {
    let view = view.clone();
    menu.item(swatches(COLORS, now, p, move |color, cx| {
        let _ = view.update(cx, |view, cx| done(view, color, cx));
    }))
}

#[expect(clippy::too_many_arguments, reason = "each says one thing of the axis")]
fn axis_items(
    menu: PopupMenu,
    axis: &'static str,
    label: &'static str,
    has_numbers: bool,
    chart: &ChartNow,
    view: &WeakEntity<BookView>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let words = &chart.part.words;
    let title = said(words, axis).unwrap_or_default();
    let menu = menu.item(item(
        view,
        tr("chart-title"),
        false,
        move |view, window, cx| {
            let field = Question::line("chart-title-field", title.clone(), "axis-title-example");
            let about = SharedString::default();
            view.ask(
                tr(label),
                about,
                vec![field],
                window,
                cx,
                move |view, answers, _, cx| {
                    let title = Some(answers[0].trim()).filter(|title| !title.is_empty());
                    view.set_thing_word(axis, title, cx)
                },
            );
        },
    ));
    if !has_numbers {
        return menu;
    }
    let (range, format) = match axis {
        "x" => ("x-range", "x-format"),
        "y" => ("y-range", "y-format"),
        _ => ("right-range", "right-format"),
    };
    let own = said(words, range).unwrap_or_default();
    let menu = menu.item(item(
        view,
        tr("axis-range"),
        false,
        move |view, window, cx| {
            let (from, to) = own.split_once(',').unwrap_or_default();
            let fields = vec![
                Question::line("axis-from", from, "axis-automatic"),
                Question::line("axis-to", to, "axis-automatic"),
            ];
            let about = SharedString::default();
            view.ask(
                tr(label),
                about,
                fields,
                window,
                cx,
                move |view, answers, _, cx| {
                    let habits = Habits::of(&view.book);
                    let read = |text: &str| match typed::read(text.trim(), habits) {
                        Input::Empty => Some(String::new()),
                        Input::Number(number, _) => Some(number.to_string()),
                        _ => None,
                    };
                    let Some((from, to)) = read(&answers[0]).zip(read(&answers[1])) else {
                        view.notice = Some(tr("axis-needs-numbers"));
                        cx.notify();
                        return false;
                    };
                    let range_now = format!("{from},{to}");
                    view.set_thing_word(range, Some(&range_now[..]).filter(|own| *own != ","), cx)
                },
            );
        },
    ));
    let own = said(words, format);
    let (habits, view) = (chart.habits, view.clone());
    menu.submenu(tr("number-format"), window, cx, move |menu, _, _| {
        let usual = word(&view, tr("axis-automatic"), own.is_none(), format, None);
        let formats = [
            Command::AsWhole,
            Command::AsNumber,
            Command::AsMoney,
            Command::AsPercent,
            Command::AsMultiple,
        ];
        formats.into_iter().fold(menu.item(usual), |menu, command| {
            let code = command.number_format(habits).expect("a format of numbers");
            let is_on = own.as_deref() == Some(&*code);
            menu.item(word(&view, command.label(), is_on, format, Some(&code)))
        })
    })
}

/// One that says a word of a series, or takes it back.
fn series_word(
    view: &WeakEntity<BookView>,
    series: &SeriesNow,
    label: SharedString,
    is_on: bool,
    name: &'static str,
    value: Option<Option<&str>>,
) -> PopupMenuItem {
    let series = series.clone();
    let value = value.map(|value| value.map(str::to_owned));
    item(view, label, is_on, move |view, _, cx| {
        view.set_series_word(&series, name, value.as_ref().map(Option::as_deref), cx);
    })
}

fn series_items(
    mut menu: PopupMenu,
    (kind, of_chart): (ChartKind, bool),
    series: &SeriesNow,
    view: &WeakEntity<BookView>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let word = |label: SharedString, is_on: bool, name, value: Option<Option<&str>>| {
        series_word(view, series, label, is_on, name, value)
    };
    let own = |name| said(&series.words, name);
    if kind.mixes() {
        let mark = own("show").and_then(|name| SeriesMark::from_name(&name));
        let mark = mark.unwrap_or_else(|| kind.mark());
        for (of, label) in [
            (SeriesMark::Column, "series-columns"),
            (SeriesMark::Line, "series-line"),
            (SeriesMark::Area, "series-area"),
        ] {
            let value = (of != kind.mark()).then(|| Some(of.name()));
            menu = menu.item(word(tr(label), mark == of, "show", value));
        }
        let is_right = own("axis").is_some();
        let value = (!is_right).then_some(Some("right"));
        menu = menu
            .separator()
            .item(word(tr("series-right"), is_right, "axis", value));
    }
    if kind.mixes() || kind == ChartKind::Scatter {
        let has_trend = own("trend").is_some();
        let value = (!has_trend).then_some(None);
        menu = menu.item(word(tr("series-trend"), has_trend, "trend", value));
    }
    if kind != ChartKind::Number {
        let has_numbers = own("numbers").map_or(of_chart, |said| said != "no");
        let value = match has_numbers {
            true => of_chart.then_some(Some("no")),
            false => (!of_chart).then_some(None),
        };
        menu = menu.item(word(tr("series-numbers"), has_numbers, "numbers", value));
    }
    // Their colours are those of the parts.
    if kind.is_round() || kind == ChartKind::Waterfall {
        return menu;
    }
    let color = own("color");
    let (series, view) = (series.clone(), view.clone());
    menu.submenu(tr("series-color"), window, cx, move |menu, _, cx| {
        let p = Palette::interface(cx);
        let usual = series_word(
            &view,
            &series,
            tr("automatic-color"),
            color.is_none(),
            "color",
            None,
        );
        let series = series.clone();
        let own = color.as_deref().and_then(hsla);
        color_items(menu.item(usual), own, p, &view, move |view, color, cx| {
            view.set_series_word(&series, "color", Some(Some(color)), cx);
        })
    })
}

impl BookView {
    pub(crate) fn things_now(&self) -> ThingsNow {
        let on = self.chosen_on();
        let things = on.iter().map(|on| on.thing.clone()).collect();
        let chart = match on[..] {
            [on] => self.chart_now(&on.thing),
            _ => None,
        };
        ThingsNow { things, chart }
    }

    fn chart_now(&self, thing: &Thing) -> Option<ChartNow> {
        let part = thing.window()?;
        // The chart of a section says how it looks itself.
        let from = self.book.place_of(&part.from).ok();
        if from.is_some_and(|(id, _)| self.is_charts(id)) {
            return None;
        }
        let made = sheet_links::windows::made(&self.book, thing, chart::WRITER);
        // What is not drawn can be changed too.
        let made = match made {
            Ok(None) => return None,
            Ok(Some(made)) => Some(made),
            Err(_) => None,
        };
        let made = made.into_iter();
        let series = made.flat_map(|made| made.series.into_iter().zip(made.chart.series));
        let series = series.filter_map(|(of, series)| {
            let line = of.said;
            let is_in_window = of.is_in_window;
            let own = line.and_then(|line| part.series.get(line));
            Some(SeriesNow {
                name: series.name.into(),
                line,
                is_in_window,
                from: match own {
                    Some(own) => own.from.clone(),
                    None => of.from(&self.book, &part)?,
                },
                words: own.map(|own| own.words.clone()).unwrap_or_default(),
            })
        });
        Some(ChartNow {
            series: series.collect(),
            part,
            habits: Habits::of(&self.book),
        })
    }

    /// Says something of one series of a chart. A line that says nothing any more goes, unless it
    /// brings numbers of its own.
    pub(crate) fn set_series_word(
        &mut self,
        series: &SeriesNow,
        name: &str,
        value: Option<Option<&str>>,
        cx: &mut Context<Self>,
    ) {
        self.change_things("step-chart", cx, |thing| {
            let mut lines = thing.things.iter().enumerate();
            let mut lines = lines
                .by_ref()
                .filter(|(_, line)| matches!(line.kind, Kind::Series(_)));
            let at = series.line.and_then(|line| Some(lines.nth(line)?.0));
            let at = at.unwrap_or_else(|| {
                let line = Thing::new(Kind::Series(series.from.clone()));
                thing.things.push(line);
                thing.things.len() - 1
            });
            let line = &mut thing.things[at].attributes;
            match value {
                Some(value) => line.set(name, value),
                None => line.remove(name),
            }
            if series.is_in_window && line.iter().next().is_none() {
                thing.things.remove(at);
            }
        });
    }

    fn change_line(&mut self, change: Option<LineChange>, cx: &mut Context<Self>) {
        self.draw_line(cx, |was, _| {
            let change = change?;
            let mut line = was.unwrap_or(CellLine::read("thin").flatten()?);
            match change {
                LineChange::Weight(weight) => {
                    let pattern = line.style.pattern;
                    line.style = CellLine::read(weight).flatten()?.style;
                    line.style.pattern = pattern;
                }
                LineChange::Pattern(pattern) => {
                    let pattern = CellLine::read(pattern).flatten();
                    line.style.pattern =
                        pattern.map_or_else(Default::default, |new| new.style.pattern);
                }
                LineChange::Color(color) => line.color = color,
            }
            Some(line)
        });
    }

    /// The tab of the ribbon for what one is in.
    pub fn context_tab(&self) -> Option<RibbonTab> {
        match &self.chosen_on()[..] {
            [] => {}
            [on] if self.chart_now(&on.thing).is_some() => return Some(RibbonTab::Chart),
            _ => return Some(RibbonTab::Shape),
        }
        let (id, _) = self.range()?;
        match self.sort_of(id)? {
            Sort::Table => Some(RibbonTab::Table),
            Sort::Report => Some(RibbonTab::Report),
            _ => None,
        }
    }

    /// What each series is: a column of the cells, or a row.
    pub(super) fn turn_chart(&mut self, cx: &mut Context<Self>) {
        let [on] = self.chosen_on()[..] else {
            return;
        };
        let made = sheet_links::windows::made(&self.book, &on.thing, chart::WRITER);
        let Ok(Some(made)) = made else {
            return;
        };
        let is_column = made.series.first().is_none_or(|series| series.is_column());
        let turned = if is_column { "rows" } else { "columns" };
        // What was said of the old ones means nothing to the new ones.
        let old = made.series.iter().filter(|of| of.is_in_window);
        let old: Vec<_> = old.filter_map(|of| of.said).collect();
        self.change_things("step-chart", cx, |thing| {
            thing.attributes.set("series", Some(turned));
            let mut line = 0;
            thing.things.retain(|own| {
                let is_series = matches!(own.kind, Kind::Series(_));
                line += usize::from(is_series);
                !is_series || !old.contains(&(line - 1))
            });
        });
    }

    /// Whether the numbers stand on the chart.
    pub(super) fn has_chart_numbers(&self) -> bool {
        let [on] = self.chosen_on()[..] else {
            return false;
        };
        on.thing.window().is_some_and(|part| has_numbers(&part))
    }
}
