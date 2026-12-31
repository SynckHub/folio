//! A chart: its numbers, and what somebody said of how it looks. The words are the same on a
//! slide, on a grid and in a report.

use crate::{CellLine, NumberFormat, TextColor, Words};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ChartKind {
    Column,
    Stacked,
    /// Columns that are all as high as the whole.
    Shares,
    Bar,
    StackedBar,
    SharesBar,
    Line,
    Area,
    StackedArea,
    Pie,
    Doughnut,
    /// Points that have a number on each axis.
    Scatter,
    Waterfall,
    /// Each record from its first date to its second one.
    Timeline,
    /// One number, large, and what it is compared with.
    Number,
}

impl ChartKind {
    pub const ALL: [Self; 15] = [
        Self::Column,
        Self::Stacked,
        Self::Shares,
        Self::Bar,
        Self::StackedBar,
        Self::SharesBar,
        Self::Line,
        Self::Area,
        Self::StackedArea,
        Self::Pie,
        Self::Doughnut,
        Self::Scatter,
        Self::Waterfall,
        Self::Timeline,
        Self::Number,
    ];

    /// As it is written.
    pub fn name(self) -> &'static str {
        match self {
            Self::Column => "column",
            Self::Stacked => "stacked",
            Self::Shares => "shares",
            Self::Bar => "bar",
            Self::StackedBar => "stacked-bar",
            Self::SharesBar => "shares-bar",
            Self::Line => "line",
            Self::Area => "area",
            Self::StackedArea => "stacked-area",
            Self::Pie => "pie",
            Self::Doughnut => "doughnut",
            Self::Scatter => "scatter",
            Self::Waterfall => "waterfall",
            Self::Timeline => "timeline",
            Self::Number => "number",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// Its values go to the right.
    pub fn is_sideways(self) -> bool {
        matches!(
            self,
            Self::Bar | Self::StackedBar | Self::SharesBar | Self::Timeline
        )
    }

    /// Its values stand on one another.
    pub fn is_stacked(self) -> bool {
        matches!(self, Self::Stacked | Self::StackedBar | Self::StackedArea) || self.is_shares()
    }

    /// The values of a label together are the whole.
    pub fn is_shares(self) -> bool {
        matches!(self, Self::Shares | Self::SharesBar)
    }

    pub fn is_round(self) -> bool {
        matches!(self, Self::Pie | Self::Doughnut)
    }

    /// It can show no more than one series.
    pub fn has_one_series(self) -> bool {
        self.is_round() || self == Self::Waterfall || !self.has_axes()
    }

    /// It has axes, or names for its colours, that somebody can change.
    pub fn has_axes(self) -> bool {
        !self.is_round() && !matches!(self, Self::Timeline | Self::Number)
    }

    /// Its numbers, or its dates, are written where nothing else is said.
    pub fn writes_numbers(self) -> bool {
        self.is_round() || matches!(self, Self::Waterfall | Self::Timeline)
    }

    /// Its series can be drawn in different ways, and on two axes.
    pub fn mixes(self) -> bool {
        !self.is_sideways() && !self.has_one_series() && self != Self::Scatter
    }

    /// What its values are drawn as where nothing else is said.
    pub fn mark(self) -> SeriesMark {
        match self {
            Self::Line | Self::Scatter => SeriesMark::Line,
            Self::Area | Self::StackedArea => SeriesMark::Area,
            _ => SeriesMark::Column,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SeriesMark {
    Column,
    Line,
    Area,
}

impl SeriesMark {
    const ALL: [Self; 3] = [Self::Column, Self::Line, Self::Area];

    pub fn name(self) -> &'static str {
        ["column", "line", "area"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mark| mark.name() == name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub kind: ChartKind,
    pub title: Option<String>,
    pub labels: Vec<String>,
    pub series: Vec<ChartSeries>,
    pub look: ChartLook,
    pub writer: ChartWriter,
    /// The day that it is, as sheets count days. Only a timeline shows it.
    pub today: Option<f64>,
}

impl Chart {
    /// The numbers of a big number by their series and their place in it: the large one, and what
    /// it is compared with. They stand below each other, or side by side.
    pub fn figures(&self) -> [Option<(usize, usize)>; 2] {
        let count = self.series.first().map_or(0, |first| first.values.len());
        [0, 1].map(|index| {
            let (series, at) = if count > 1 { (0, index) } else { (index, 0) };
            let is_there = |one: &ChartSeries| at < one.values.len();
            self.series
                .get(series)
                .is_some_and(is_there)
                .then_some((series, at))
        })
    }

    /// What one of them is called.
    pub fn figure_name(&self, (series, at): (usize, usize)) -> &str {
        let own = &self.series[series];
        let label = self.labels.get(at).filter(|_| own.values.len() > 1);
        match label.filter(|label| !label.is_empty()) {
            Some(label) => label,
            None if at == 0 => &own.name,
            None => "",
        }
    }
}

/// Whether a number format writes a day, and not a number or a time alone.
pub fn shows_a_date(format: &str) -> bool {
    let mut quoted = false;
    let mut escaped = false;
    let mut bracket = false;
    format.chars().any(|c| {
        if escaped {
            escaped = false;
            return false;
        }
        match c {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            'd' | 'D' | 'y' | 'Y' if !quoted && !bracket => return true,
            _ => {}
        }
        false
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartSeries {
    pub name: String,
    /// One for each label. What is empty or not a number is not drawn.
    pub values: Vec<Option<f64>>,
    /// Where each stands from left to right, in a chart of points.
    pub across: Vec<Option<f64>>,
    /// The number formats of both.
    pub format: String,
    pub across_format: String,
    pub look: SeriesLook,
}

/// What is said of a whole chart. What is not said is as it looks best.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartLook {
    pub x: AxisLook,
    pub y: AxisLook,
    /// The one of the series that stand on the right.
    pub right: AxisLook,
    pub legend: Option<Legend>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AxisLook {
    pub title: Option<String>,
    pub least: Option<f64>,
    pub most: Option<f64>,
    pub format: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Legend {
    Top,
    Right,
    Bottom,
    Left,
    None,
}

impl Legend {
    pub const ALL: [Self; 5] = [Self::Top, Self::Right, Self::Bottom, Self::Left, Self::None];

    pub fn name(self) -> &'static str {
        ["top", "right", "bottom", "left", "none"][self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|legend| legend.name() == name)
    }
}

/// What is said of one series.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeriesLook {
    pub mark: Option<SeriesMark>,
    pub is_right: bool,
    /// `Some(None)` is there but not seen.
    pub color: Option<Option<TextColor>>,
    /// Those of its values, in their order.
    pub colors: Vec<Option<TextColor>>,
    /// Its line. `Some(None)` leaves only its points.
    pub line: Option<Option<CellLine>>,
    /// Whether a line shows each of its points.
    pub points: Option<bool>,
    /// The points of a scatter are joined.
    pub is_joined: bool,
    pub is_smooth: bool,
    /// With the straight line that is nearest to its points.
    pub has_trend: bool,
    /// Whether its numbers are written.
    pub numbers: Option<bool>,
}

/// What a word says, or what should be there. `None` for a word that is not known.
type Verdict = Option<Result<(), &'static str>>;

const YES: &str = "alone, or `no`";

/// Whether a word of a chart can be read. `title` and `show` are not among them, and of the
/// places that some say only who has the sheet can know whether they are there.
pub fn check_chart_word(name: &str, value: Option<&str>) -> Verdict {
    let is = |is_right: bool, expected| Some(is_right.then_some(()).ok_or(expected));
    let has = |test: &dyn Fn(&str) -> bool| value.is_some_and(test);
    let is_text = has(&|value| !value.trim().is_empty());
    match name {
        "labels" => is(is_text, "cells such as `A4:A15`, or `none`"),
        "names" => is(is_text, "cells such as `B3:E3`, or `none`"),
        "series" => is(
            has(&|value| ["rows", "columns"].contains(&value)),
            "`rows` or `columns`",
        ),
        "x" | "y" | "right" => is(is_text, "followed by `=` and what the axis shows"),
        "x-format" | "y-format" | "right-format" => {
            is(is_text, "a format of numbers, such as `0.0%`")
        }
        "x-range" | "y-range" | "right-range" => is(
            has(&|value| range(value).is_some()),
            "the least and the greatest value, such as `0,100`, `0,` or `,100`",
        ),
        "legend" => is(
            has(&|value| Legend::from_name(value).is_some()),
            "`top`, `right`, `bottom`, `left` or `none`",
        ),
        // For all the series that say nothing else.
        "points" | "numbers" | "joined" | "smooth" => check_series_word(name, value),
        _ => None,
    }
}

/// The same for a word of a series.
pub fn check_series_word(name: &str, value: Option<&str>) -> Verdict {
    let is = |is_right: bool, expected| Some(is_right.then_some(()).ok_or(expected));
    let has = |test: &dyn Fn(&str) -> bool| value.is_some_and(test);
    let is_text = has(&|value| !value.trim().is_empty());
    match name {
        "name" => is(is_text, "the cell of its name, such as `=B3`, or a text"),
        "labels" => is(is_text, "cells such as `A4:A15`"),
        "show" => is(
            has(&|value| SeriesMark::from_name(value).is_some()),
            "`column`, `line` or `area`",
        ),
        "axis" => is(has(&|value| value == "right"), "`right`"),
        "color" => is(
            has(&|value| color(value).is_some()),
            "a colour such as `#1f4e79`, `accent` or `red`, or `none`",
        ),
        "colors" => is(
            has(&|value| colors(value).is_some()),
            "colours with commas between them, one for each value, such as `red,,accent`",
        ),
        "border" => is(
            has(&|value| CellLine::read(value).is_some()),
            "how thick its line is, `dashed` or `dotted`, such as `\"2 dashed\"`, or `none`",
        ),
        "points" | "numbers" => is(yes(value).is_some(), YES),
        "joined" | "smooth" | "trend" => is(value.is_none(), "alone, without a value"),
        _ => None,
    }
}

/// `points` or `points=no`.
fn yes(value: Option<&str>) -> Option<bool> {
    match value {
        None => Some(true),
        Some("no") => Some(false),
        Some(_) => None,
    }
}

/// `0,100`, where one of them can be left out.
fn range(value: &str) -> Option<(Option<f64>, Option<f64>)> {
    let (least, most) = value.split_once(',')?;
    let end = |text: &str| match text.trim() {
        "" => Some(None),
        text => {
            let number: f64 = text.parse().ok()?;
            number.is_finite().then_some(Some(number))
        }
    };
    match (end(least)?, end(most)?) {
        (None, None) => None,
        (Some(least), Some(most)) if least >= most => None,
        ends => Some(ends),
    }
}

fn color(value: &str) -> Option<Option<TextColor>> {
    match value {
        "none" => Some(None),
        _ => TextColor::read(value).map(Some),
    }
}

fn colors(value: &str) -> Option<Vec<Option<TextColor>>> {
    let one = |text: &str| match text.trim() {
        "" => Some(None),
        text => TextColor::read(text).map(Some),
    };
    value.split(',').map(one).collect()
}

/// What the last word with a name says.
fn word<'a>(words: &'a Words, name: &str) -> Option<Option<&'a str>> {
    let mut words = words.iter().rev();
    let (_, value) = words.find(|(own, _)| own == name)?;
    Some(value.as_deref())
}

impl ChartLook {
    pub fn read(words: &Words) -> Self {
        let axis = |name: &str| {
            let of = |part: &str| word(words, &format!("{name}{part}")).flatten();
            let (least, most) = of("-range").and_then(range).unwrap_or_default();
            AxisLook {
                title: of("").map(Into::into),
                least,
                most,
                format: of("-format").map(Into::into),
            }
        };
        Self {
            x: axis("x"),
            y: axis("y"),
            right: axis("right"),
            legend: word(words, "legend").flatten().and_then(Legend::from_name),
        }
    }
}

/// Adds a word with what it says, if there is something to say.
fn say(words: &mut Words, name: &str, value: Option<String>) {
    words.extend(value.map(|value| (name.to_owned(), Some(value))));
}

/// `points`, or `points=no`.
fn say_whether(words: &mut Words, name: &str, value: Option<bool>) {
    words.extend(value.map(|value| (name.to_owned(), (!value).then(|| "no".to_owned()))));
}

impl ChartLook {
    /// The words that say it.
    pub fn write(&self) -> Words {
        let mut words = Words::new();
        for (name, axis) in [("x", &self.x), ("y", &self.y), ("right", &self.right)] {
            say(&mut words, name, axis.title.clone());
            let end = |end: Option<f64>| end.map_or_else(String::new, |end| end.to_string());
            let range = (axis.least, axis.most) != (None, None);
            let range = range.then(|| format!("{},{}", end(axis.least), end(axis.most)));
            say(&mut words, &format!("{name}-range"), range);
            say(&mut words, &format!("{name}-format"), axis.format.clone());
        }
        let legend = self.legend.map(|legend| legend.name().to_owned());
        say(&mut words, "legend", legend);
        words
    }
}

impl SeriesLook {
    /// The words that say it.
    pub fn write(&self) -> Words {
        let mut words = Words::new();
        let color = |color: Option<TextColor>| color.map_or("none".into(), |own| own.to_string());
        say(&mut words, "show", self.mark.map(|mark| mark.name().into()));
        say(&mut words, "axis", self.is_right.then(|| "right".into()));
        say(&mut words, "color", self.color.map(color));
        let colors = self.colors.iter().map(|color| match color {
            Some(color) => color.to_string(),
            None => String::new(),
        });
        let colors = colors.collect::<Vec<_>>().join(",");
        say(
            &mut words,
            "colors",
            Some(colors).filter(|own| !own.is_empty()),
        );
        say(&mut words, "border", self.line.map(CellLine::write));
        say_whether(&mut words, "points", self.points);
        say_whether(&mut words, "joined", self.is_joined.then_some(true));
        say_whether(&mut words, "smooth", self.is_smooth.then_some(true));
        say_whether(&mut words, "trend", self.has_trend.then_some(true));
        say_whether(&mut words, "numbers", self.numbers);
        words
    }

    /// What its line says, and for the rest what its chart says of all of them.
    pub fn read(words: &Words, of_chart: &Words) -> Self {
        let of = |name| word(words, name).flatten();
        let either = |name| word(words, name).or_else(|| word(of_chart, name));
        let is = |name| either(name) == Some(None);
        Self {
            mark: of("show").and_then(SeriesMark::from_name),
            is_right: of("axis") == Some("right"),
            color: of("color").and_then(color),
            colors: of("colors").and_then(colors).unwrap_or_default(),
            line: of("border").and_then(CellLine::read),
            points: either("points").and_then(yes),
            is_joined: is("joined"),
            is_smooth: is("smooth"),
            has_trend: is("trend"),
            numbers: either("numbers").and_then(yes),
        }
    }
}

/// How a chart writes a number in its format, and what it says of itself.
#[derive(Clone, Copy)]
pub struct ChartWriter {
    pub number: fn(f64, &str, NumberFormat) -> String,
    pub word: fn(ChartWord<'_>) -> String,
    pub numbers: NumberFormat,
}

impl ChartWriter {
    pub fn write(&self, value: f64, format: &str) -> String {
        (self.number)(value, format, self.numbers)
    }
}

/// The words are always those of the app.
impl PartialEq for ChartWriter {
    fn eq(&self, other: &Self) -> bool {
        self.numbers == other.numbers
    }
}

impl std::fmt::Debug for ChartWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChartWriter")
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ChartWord<'a> {
    Up,
    Down,
    Total,
    /// The smaller ones together.
    Others(usize),
    NotDrawn(usize),
    /// Of several series, the one that is drawn.
    Only(&'a str),
    Thousands,
    Millions,
    Billions,
    Trillions,
    Empty,
    PieBelowZero,
    PieZero,
    TooMany,
    /// More records than a timeline has room for.
    TooManyRecords,
    NoDates,
    Today,
    Quarter(u32),
}
