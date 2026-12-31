//! Writes a chart. The order of everything is that of the schema.

use std::fmt::Write as _;

use folio_docx::Escaped;
use folio_format::{AxisLook, CellLine, Chart, ChartKind, Legend, Pattern, SeriesMark};
use folio_print::chart::{self, Colors, HOLE, text_on};

use crate::{CHART, DRAWING, OFFICE, Series};

const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
/// More numbers than this stand in each other's way.
const NUMBERS: usize = 12;
/// How thick a line is that says nothing, and how large a point.
const LINE: f32 = 2.25;
const POINT: f32 = 5.;

/// What stands below the values, and the cells that it comes from.
#[derive(Default)]
pub struct Labels {
    pub from: Option<String>,
    /// Each has more than one cell.
    pub is_wide: bool,
}

/// A chart to be written.
pub struct Written<'a> {
    pub chart: &'a Chart,
    pub title_from: Option<String>,
    pub labels: Labels,
    pub series: Vec<Series>,
    /// It also draws the values of rows that are hidden.
    pub has_hidden: bool,
    pub colors: Colors,
    /// How the file writes a colour: `<a:solidFill>…`.
    pub fill: &'a dyn Fn([u8; 3], f32) -> String,
    pub font: &'a str,
    /// The size of its words in points.
    pub text: f32,
    /// What it stands on. None is what is behind it.
    pub ground: Option<[u8; 3]>,
    /// The line around it, with its colour, its points and its pattern.
    pub border: Option<([u8; 3], f32, Pattern)>,
    /// What comes at its end, such as the file with its numbers.
    pub tail: String,
}

const NO_SHAPE: &str = "<c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr>";

fn code(format: &str) -> &str {
    if format.is_empty() { "General" } else { format }
}

fn hundredths(points: f32) -> i64 {
    (points * 100.).round() as i64
}

/// What a label shows. `share` is that of the whole.
fn shows(value: bool, share: bool) -> String {
    let (value, share) = (u8::from(value), u8::from(share));
    format!(
        r#"<c:showLegendKey val="0"/><c:showVal val="{value}"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="{share}"/><c:showBubbleSize val="0"/>"#
    )
}

/// Numbers, with the cells that they come from.
fn numbers(values: &[Option<f64>], from: Option<&str>, format: &str) -> String {
    let mut inside = format!(
        r#"<c:formatCode>{}</c:formatCode><c:ptCount val="{}"/>"#,
        Escaped(code(format)),
        values.len()
    );
    for (at, value) in values.iter().enumerate() {
        if let Some(value) = value {
            write!(inside, r#"<c:pt idx="{at}"><c:v>{value}</c:v></c:pt>"#).unwrap();
        }
    }
    match from {
        Some(from) => format!(
            "<c:numRef><c:f>{}</c:f><c:numCache>{inside}</c:numCache></c:numRef>",
            Escaped(from)
        ),
        None => format!("<c:numLit>{inside}</c:numLit>"),
    }
}

fn texts<'t>(texts: impl ExactSizeIterator<Item = &'t str>, from: Option<&str>) -> String {
    let mut inside = format!(r#"<c:ptCount val="{}"/>"#, texts.len());
    for (at, text) in texts.enumerate() {
        write!(
            inside,
            r#"<c:pt idx="{at}"><c:v>{}</c:v></c:pt>"#,
            Escaped(text)
        )
        .unwrap();
    }
    match from {
        Some(from) => format!(
            "<c:strRef><c:f>{}</c:f><c:strCache>{inside}</c:strCache></c:strRef>",
            Escaped(from)
        ),
        None => format!("<c:strLit>{inside}</c:strLit>"),
    }
}

impl Written<'_> {
    fn paint(&self, color: Option<[u8; 3]>) -> String {
        color.map_or_else(|| "<a:noFill/>".into(), |color| (self.fill)(color, 1.))
    }

    fn line(&self, color: Option<[u8; 3]>, points: f32, pattern: Pattern) -> String {
        let width = (points * 12_700.).round();
        let dash = match pattern {
            Pattern::Dashed => r#"<a:prstDash val="dash"/>"#,
            Pattern::Dotted => r#"<a:prstDash val="sysDot"/>"#,
            _ => "",
        };
        let round = color.map_or("", |_| "<a:round/>");
        format!(
            r#"<a:ln w="{width}" cap="rnd">{}{dash}{round}</a:ln>"#,
            self.paint(color)
        )
    }

    /// How words look: their size as a part of the usual one.
    fn words(&self, color: [u8; 3], size: f32, is_bold: bool) -> String {
        format!(
            r#"<a:defRPr sz="{}" b="{}">{}<a:latin typeface="{}"/></a:defRPr>"#,
            hundredths(self.text * size),
            u8::from(is_bold),
            self.paint(Some(color)),
            Escaped(self.font),
        )
    }

    fn text(&self, color: [u8; 3], size: f32) -> String {
        self.all_text(color, size, false)
    }

    fn all_text(&self, color: [u8; 3], size: f32, is_bold: bool) -> String {
        format!(
            r#"<c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr>{}</a:pPr><a:endParaRPr lang="en-US"/></a:p></c:txPr>"#,
            self.words(color, size, is_bold)
        )
    }

    /// A line of words that stands on its own.
    fn rich(&self, text: &str, color: [u8; 3], size: f32, is_bold: bool) -> String {
        let words = self.words(color, size, is_bold);
        format!(
            r#"<c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr>{words}</a:pPr><a:r>{}<a:t>{}</a:t></a:r></a:p></c:rich></c:tx>"#,
            words.replace("a:defRPr", "a:rPr"),
            Escaped(text),
        )
    }

    pub fn xml(&self) -> String {
        let own = self.chart;
        let kind = own.kind;
        let ink = self.colors.ink;
        const TITLE: f32 = 13. / 11.;
        let title = own.title.as_ref().map(|title| {
            let (words, look) = match &self.title_from {
                Some(from) => (
                    format!("<c:tx>{}</c:tx>", texts([&**title].into_iter(), Some(from))),
                    self.all_text(ink, TITLE, true),
                ),
                None => (self.rich(title, ink, TITLE, true), String::new()),
            };
            format!(
                r#"<c:title>{words}<c:layout><c:manualLayout><c:xMode val="edge"/><c:yMode val="edge"/><c:x val="0.01"/><c:y val="0.01"/></c:manualLayout></c:layout><c:overlay val="0"/>{look}</c:title>"#
            )
        });
        let border = match self.border {
            Some((color, points, pattern)) => self.line(Some(color), points, pattern),
            None => "<a:ln><a:noFill/></a:ln>".into(),
        };
        let ground = format!("<c:spPr>{}{border}</c:spPr>", self.paint(self.ground));
        let blanks = match kind.mark() {
            SeriesMark::Area => "zero",
            _ => "gap",
        };
        format!(
            r#"{XML}<c:chartSpace xmlns:c="{CHART}" xmlns:a="{DRAWING}" xmlns:r="{OFFICE}"><c:roundedCorners val="0"/><c:chart>{}<c:autoTitleDeleted val="{}"/><c:plotArea><c:layout/>{}<c:spPr><a:noFill/></c:spPr></c:plotArea>{}<c:plotVisOnly val="{}"/><c:dispBlanksAs val="{blanks}"/></c:chart>{ground}{}{}</c:chartSpace>"#,
            title.as_deref().unwrap_or_default(),
            u8::from(title.is_none()),
            self.plot(),
            self.legend(),
            u8::from(!self.has_hidden),
            self.text(ink, 1.),
            self.tail,
        )
    }

    fn legend(&self) -> String {
        let kind = self.chart.kind;
        let count = self.series.iter().filter(|one| one.is_named).count();
        let side = match self.chart.look.legend {
            Some(Legend::None) => return String::new(),
            Some(Legend::Top) => "t",
            Some(Legend::Right) => "r",
            Some(Legend::Bottom) => "b",
            Some(Legend::Left) => "l",
            None if kind.is_round() => "r",
            None if kind == ChartKind::Waterfall => "t",
            None if self.chart.series.len() > 1 && count > 0 => "t",
            None => return String::new(),
        };
        let unnamed = self.series.iter().enumerate();
        let unnamed = unnamed.filter(|(_, one)| !one.is_named && !kind.is_round());
        let unnamed = unnamed.map(|(index, _)| {
            format!(r#"<c:legendEntry><c:idx val="{index}"/><c:delete val="1"/></c:legendEntry>"#)
        });
        let ink = match kind.is_round() {
            true => self.colors.ink,
            false => self.colors.muted,
        };
        format!(
            r#"<c:legend><c:legendPos val="{side}"/>{}<c:overlay val="0"/>{}</c:legend>"#,
            unnamed.collect::<String>(),
            self.text(ink, 11.5 / 11.)
        )
    }

    /// The series in the groups that Office draws in the same way, and the axes.
    fn plot(&self) -> String {
        let kind = self.chart.kind;
        let series = |of: &dyn Fn(&Series) -> bool| -> String {
            let all = self.series.iter().enumerate();
            let these = all.filter(|(_, one)| of(one));
            these.map(|(index, one)| self.series(index, one)).collect()
        };
        if kind.is_round() {
            // Only the first one is drawn.
            let first = self.series.iter().take(1);
            let body: String = first.map(|one| self.series(0, one)).collect();
            let body = format!(r#"<c:varyColors val="1"/>{body}<c:firstSliceAng val="0"/>"#);
            return match kind {
                ChartKind::Doughnut => format!(
                    r#"<c:doughnutChart>{body}<c:holeSize val="{:.0}"/></c:doughnutChart>"#,
                    HOLE * 100.
                ),
                _ => format!("<c:pieChart>{body}</c:pieChart>"),
            };
        }
        if kind == ChartKind::Scatter {
            return format!(
                r#"<c:scatterChart><c:scatterStyle val="lineMarker"/><c:varyColors val="0"/>{}<c:axId val="1001"/><c:axId val="1002"/></c:scatterChart>{}"#,
                series(&|_| true),
                self.axes(false),
            );
        }
        // What stands on the right needs something on the left.
        let has_left = self.series.iter().any(|one| !one.look.is_right);
        let mut plot = String::new();
        for is_right in [false, true] {
            let axes = match is_right {
                true => r#"<c:axId val="1003"/><c:axId val="1004"/>"#,
                false => r#"<c:axId val="1001"/><c:axId val="1002"/>"#,
            };
            for mark in [SeriesMark::Area, SeriesMark::Column, SeriesMark::Line] {
                let of = |one: &Series| {
                    one.look.mark.unwrap_or(kind.mark()) == mark
                        && (one.look.is_right && has_left) == is_right
                };
                if !self.series.iter().any(of) {
                    continue;
                }
                let is_stacked =
                    (kind.is_stacked() || kind == ChartKind::Waterfall) && kind.mark() == mark;
                let grouping = match mark {
                    _ if is_stacked && kind.is_shares() => "percentStacked",
                    _ if is_stacked => "stacked",
                    SeriesMark::Column => "clustered",
                    _ => "standard",
                };
                let start = format!(
                    r#"<c:grouping val="{grouping}"/><c:varyColors val="0"/>{}"#,
                    series(&of)
                );
                plot += &match mark {
                    SeriesMark::Area => format!("<c:areaChart>{start}{axes}</c:areaChart>"),
                    SeriesMark::Line => {
                        format!(r#"<c:lineChart>{start}<c:marker val="1"/>{axes}</c:lineChart>"#)
                    }
                    SeriesMark::Column => {
                        let direction = if kind.is_sideways() { "bar" } else { "col" };
                        let overlap = match is_stacked {
                            true => r#"<c:overlap val="100"/>"#,
                            false => "",
                        };
                        format!(
                            r#"<c:barChart><c:barDir val="{direction}"/>{start}<c:gapWidth val="60"/>{overlap}{axes}</c:barChart>"#
                        )
                    }
                };
            }
        }
        plot += &self.axes(false);
        if has_left && self.series.iter().any(|one| one.look.is_right) {
            plot += &self.axes(true);
        }
        plot
    }

    fn series(&self, index: usize, one: &Series) -> String {
        let kind = self.chart.kind;
        let mark = one.look.mark.unwrap_or(kind.mark());
        let is_scatter = kind == ChartKind::Scatter;
        let own: Option<CellLine> = one.look.line.flatten();
        let pattern = own.map_or(Pattern::Solid, |line| line.style.pattern);
        let line_color = own.and_then(|line| line.color);
        let line_color = line_color.map(|color| {
            let accent = self.colors.accent.unwrap_or(folio_format::ACCENT);
            color.with(accent)
        });
        let mut body = format!(r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/>"#);
        if !one.name.is_empty() || one.name_from.is_some() {
            let name = match &one.name_from {
                Some(from) => texts([&*one.name].into_iter(), Some(from)),
                None => format!("<c:v>{}</c:v>", Escaped(&one.name)),
            };
            write!(body, "<c:tx>{name}</c:tx>").unwrap();
        }
        if kind.is_round() {
            body += &self.slices(one);
        } else if mark == SeriesMark::Line {
            let is_line = match one.look.line {
                Some(line) => line.is_some(),
                None => !is_scatter || one.look.is_joined,
            };
            let color = line_color.or(one.color).filter(|_| is_line);
            let width = own.map_or(LINE, |line| line.style.width());
            write!(
                body,
                "<c:spPr>{}</c:spPr>",
                self.line(color, width, pattern)
            )
            .unwrap();
            body += &match one.look.points.unwrap_or(is_scatter) {
                true => {
                    let size = (width * 2.5).clamp(POINT, 24.).round();
                    format!(
                        r#"<c:marker><c:symbol val="circle"/><c:size val="{size}"/><c:spPr>{}<a:ln><a:noFill/></a:ln></c:spPr></c:marker>"#,
                        self.paint(one.color)
                    )
                }
                false => r#"<c:marker><c:symbol val="none"/></c:marker>"#.into(),
            };
        } else {
            let fill = match (mark, one.color) {
                (SeriesMark::Area, Some(color)) if !kind.is_stacked() => (self.fill)(color, 0.35),
                (_, color) => self.paint(color),
            };
            let edge = match (own, mark) {
                (Some(line), _) => {
                    let color = line_color.or(Some(self.colors.ink));
                    self.line(color, line.style.width(), pattern)
                }
                (None, SeriesMark::Area) if one.color.is_some() && !kind.is_stacked() => {
                    self.line(one.color, 1.5, Pattern::Solid)
                }
                _ => "<a:ln><a:noFill/></a:ln>".into(),
            };
            write!(body, "<c:spPr>{fill}{edge}</c:spPr>").unwrap();
            if mark == SeriesMark::Column {
                body += r#"<c:invertIfNegative val="0"/>"#;
                for (at, color) in one.colors.iter().enumerate() {
                    if let Some(color) = color {
                        write!(
                            body,
                            r#"<c:dPt><c:idx val="{at}"/><c:invertIfNegative val="0"/><c:bubble3D val="0"/><c:spPr>{}</c:spPr></c:dPt>"#,
                            self.paint(Some(*color))
                        )
                        .unwrap();
                    }
                }
            }
        }
        body += &self.numbers_of(one, mark);
        if one.look.has_trend && !kind.is_stacked() && !kind.is_round() {
            write!(
                body,
                r#"<c:trendline><c:spPr>{}</c:spPr><c:trendlineType val="linear"/><c:dispRSqr val="0"/><c:dispEq val="0"/></c:trendline>"#,
                self.line(one.color.or(Some(self.colors.muted)), 1.25, Pattern::Dotted)
            )
            .unwrap();
        }
        let values = numbers(&one.values, one.values_from.as_deref(), &one.format);
        if is_scatter {
            if !one.across.is_empty() {
                let across = numbers(&one.across, one.across_from.as_deref(), &one.across_format);
                write!(body, "<c:xVal>{across}</c:xVal>").unwrap();
            }
            write!(body, "<c:yVal>{values}</c:yVal>").unwrap();
        } else {
            body += &self.labels();
            write!(body, "<c:val>{values}</c:val>").unwrap();
        }
        if mark == SeriesMark::Line && !kind.is_round() {
            let is_smooth = u8::from(one.look.is_smooth);
            write!(body, r#"<c:smooth val="{is_smooth}"/>"#).unwrap();
        }
        body + "</c:ser>"
    }

    fn labels(&self) -> String {
        let own = self.chart;
        if own.labels.is_empty() {
            return String::new();
        }
        if let (true, Some(from)) = (self.labels.is_wide, &self.labels.from) {
            return format!(
                "<c:cat><c:multiLvlStrRef><c:f>{}</c:f></c:multiLvlStrRef></c:cat>",
                Escaped(from)
            );
        }
        let labels = (0..chart::len(own)).map(|at| chart::label(own, at));
        let labels = texts(labels, self.labels.from.as_deref());
        format!("<c:cat>{labels}</c:cat>")
    }

    /// The numbers on the blocks or over the points.
    fn numbers_of(&self, one: &Series, mark: SeriesMark) -> String {
        let kind = self.chart.kind;
        if kind.is_round() {
            return String::new();
        }
        let is_alone = self.series.len() == 1 && one.values.len() <= NUMBERS;
        let has_numbers = one.look.numbers.unwrap_or(match kind {
            ChartKind::Waterfall => true,
            ChartKind::Column | ChartKind::Bar => is_alone && mark == SeriesMark::Column,
            _ => false,
        });
        let Some(color) = one.color.filter(|_| has_numbers) else {
            return String::new();
        };
        // On a step there is no place outside of it.
        let is_inside = kind == ChartKind::Waterfall || kind.is_stacked();
        let (ink, at) = match mark {
            SeriesMark::Line => (self.colors.ink, Some("t")),
            SeriesMark::Area => (self.colors.ink, None),
            _ if is_inside => (text_on(color), Some("ctr")),
            _ => (self.colors.ink, Some("outEnd")),
        };
        let at = at.map(|at| format!(r#"<c:dLblPos val="{at}"/>"#));
        let shows = format!("{}{}", at.unwrap_or_default(), shows(true, false));
        let own = one.words.iter().map(|(at, words)| match words {
            None => format!(r#"<c:dLbl><c:idx val="{at}"/><c:delete val="1"/></c:dLbl>"#),
            Some(words) => format!(
                r#"<c:dLbl><c:idx val="{at}"/>{}{shows}</c:dLbl>"#,
                self.rich(words, ink, 1., false)
            ),
        });
        format!(
            r#"<c:dLbls>{}<c:numFmt formatCode="{}" sourceLinked="0"/>{NO_SHAPE}{}{shows}</c:dLbls>"#,
            own.collect::<String>(),
            Escaped(code(&one.format)),
            self.text(ink, 1.),
        )
    }

    /// The colours of the parts of a pie, in the order of the values, and the shares on them.
    fn slices(&self, one: &Series) -> String {
        let own = self.chart;
        let slices = chart::slices(own, &self.colors);
        let of = |at: usize| slices.iter().find(|slice| slice.values.contains(&at));
        let (mut points, mut labels) = (String::new(), String::new());
        let has_shares = one.look.numbers != Some(false);
        let share = shows(false, true);
        for at in 0..chart::len(own) {
            let Some(slice) = of(at) else { continue };
            write!(
                points,
                r#"<c:dPt><c:idx val="{at}"/><c:bubble3D val="0"/><c:spPr>{}{}</c:spPr></c:dPt>"#,
                self.paint(Some(slice.color)),
                self.line(Some(self.colors.paper), 1.5, Pattern::Solid),
            )
            .unwrap();
            let is_large = slice.values.len() == 1 && slice.share >= chart::LARGE;
            labels += &match is_large {
                false => format!(r#"<c:dLbl><c:idx val="{at}"/><c:delete val="1"/></c:dLbl>"#),
                true => format!(
                    r#"<c:dLbl><c:idx val="{at}"/><c:numFmt formatCode="0%" sourceLinked="0"/>{NO_SHAPE}{}{share}</c:dLbl>"#,
                    self.text(text_on(slice.color), 1.),
                ),
            };
        }
        if !has_shares {
            return points;
        }
        format!(
            r#"{points}<c:dLbls>{labels}<c:numFmt formatCode="0%" sourceLinked="0"/>{NO_SHAPE}{share}<c:showLeaderLines val="0"/></c:dLbls>"#
        )
    }

    /// The one with the labels and the one with the values.
    fn axes(&self, is_right: bool) -> String {
        let own = self.chart;
        let colors = &self.colors;
        let kind = own.kind;
        let is_bar = kind.is_sideways();
        let is_scatter = kind == ChartKind::Scatter;
        let (first, second) = if is_right { (1003, 1004) } else { (1001, 1002) };
        // The first label of bars stands at the top.
        let (order, side, across, crosses) = match (is_bar, is_right) {
            (true, _) => ("maxMin", "l", "b", "max"),
            (false, true) => ("minMax", "b", "r", "max"),
            (false, false) => ("minMax", "b", "l", "autoZero"),
        };
        let look = if is_right {
            &own.look.right
        } else {
            &own.look.y
        };
        let of = |one: &&Series| one.look.is_right == is_right;
        let one = self.series.iter().find(of).or(self.series.first());
        let format = match one {
            _ if kind.is_shares() => "0%",
            Some(one) => &one.format,
            None => "",
        };
        let scaling = |order: &str, look: &AxisLook| {
            let end = |name: &str, value: Option<f64>| {
                value.map_or_else(String::new, |value| format!(r#"<c:{name} val="{value}"/>"#))
            };
            format!(
                r#"<c:scaling><c:orientation val="{order}"/>{}{}</c:scaling>"#,
                end("max", look.most),
                end("min", look.least)
            )
        };
        let title = |look: &AxisLook, is_turned: bool| {
            let title = look.title.as_ref().map(|title| {
                let title = self.rich(title, colors.muted, 1., false);
                let title = match is_turned {
                    true => title.replacen(
                        "<a:bodyPr/>",
                        r#"<a:bodyPr rot="-5400000" vert="horz"/>"#,
                        1,
                    ),
                    false => title,
                };
                format!(r#"<c:title>{title}<c:overlay val="0"/></c:title>"#)
            });
            title.unwrap_or_default()
        };
        let text = self.text(colors.muted, 1.);
        // Without a format of their own the numbers have that of their cells.
        let linked = |look: &AxisLook, from: Option<&Option<String>>| {
            let is_linked = look.format.is_none() && from.is_some_and(Option::is_some);
            u8::from(is_linked && !kind.is_shares())
        };
        let ticks = r#"<c:majorTickMark val="none"/><c:minorTickMark val="none"/>"#;
        let edge = self.line(Some(colors.muted), 0.75, Pattern::Solid);
        let x = &own.look.x;
        let labels = match is_scatter {
            true => {
                let format = one.map_or("", |one| &one.across_format);
                format!(
                    r#"<c:valAx><c:axId val="{first}"/>{}<c:delete val="0"/><c:axPos val="b"/>{}<c:numFmt formatCode="{}" sourceLinked="{}"/>{ticks}<c:tickLblPos val="low"/><c:spPr>{edge}</c:spPr>{text}<c:crossAx val="{second}"/><c:crosses val="autoZero"/><c:crossBetween val="midCat"/></c:valAx>"#,
                    scaling("minMax", x),
                    title(x, false),
                    Escaped(code(x.format.as_deref().unwrap_or(format))),
                    linked(x, one.map(|one| &one.across_from)),
                )
            }
            false => format!(
                r#"<c:catAx><c:axId val="{first}"/><c:scaling><c:orientation val="{order}"/></c:scaling><c:delete val="{}"/><c:axPos val="{side}"/>{}<c:numFmt formatCode="{}" sourceLinked="{}"/>{ticks}<c:tickLblPos val="low"/><c:spPr>{edge}</c:spPr>{text}<c:crossAx val="{second}"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/><c:noMultiLvlLbl val="0"/></c:catAx>"#,
                u8::from(is_right),
                if is_right {
                    String::new()
                } else {
                    title(x, is_bar)
                },
                Escaped(code(x.format.as_deref().unwrap_or(""))),
                u8::from(x.format.is_none()),
            ),
        };
        let grid = match is_right {
            true => String::new(),
            false => format!(
                "<c:majorGridlines><c:spPr>{}</c:spPr></c:majorGridlines>",
                self.line(Some(colors.border), 0.75, Pattern::Solid)
            ),
        };
        let is_area = kind.mark() == SeriesMark::Area;
        let between = if is_area || is_scatter {
            "midCat"
        } else {
            "between"
        };
        format!(
            r#"{labels}<c:valAx><c:axId val="{second}"/>{}<c:delete val="0"/><c:axPos val="{across}"/>{grid}{}<c:numFmt formatCode="{}" sourceLinked="{}"/>{ticks}<c:tickLblPos val="nextTo"/><c:spPr><a:ln><a:noFill/></a:ln></c:spPr>{text}<c:crossAx val="{first}"/><c:crosses val="{crosses}"/><c:crossBetween val="{between}"/></c:valAx>"#,
            scaling("minMax", look),
            title(look, !is_bar),
            Escaped(code(look.format.as_deref().unwrap_or(format))),
            linked(look, one.map(|one| &one.values_from)),
        )
    }
}
