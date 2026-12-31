//! Where everything stands in a timeline: each record in its row, as a bar from its first day to
//! its last, or as a point if it has only one.

use chrono::{Datelike as _, Days, Months, NaiveDate};
use folio_format::{Chart, ChartWord};

use super::{
    Bar, Color, Drawing, Drawn, Filled, Frame, LINE, ROW, Scene, TEXT, Unit, between, color_at,
    color_of,
};
use crate::{
    SheetAlign,
    chart::{Colors, Measure, Spot, geometry::Axis, geometry::Change, label, len, text_on, value},
};

/// More parts than this along it say too much.
const MOST: usize = 14;
/// The last day that sheets have.
const LAST: f64 = 2_958_465.;

/// The first and the last day of a record. One that has only one of them, or twice the same, is a
/// point.
pub fn days(chart: &Chart, at: usize) -> Option<(f64, Option<f64>)> {
    let day = |series: usize| {
        let day = value(chart, series, at)?.floor();
        (series < chart.series.len() && (0. ..=LAST).contains(&day)).then_some(day)
    };
    let last = (chart.series.len() > 1).then(|| day(1)).flatten();
    match (day(0), last) {
        (Some(from), Some(to)) if from != to => Some((from.min(to), Some(from.max(to)))),
        (from, to) => Some((from.or(to)?, None)),
    }
}

fn first() -> NaiveDate {
    NaiveDate::from_ymd_opt(1899, 12, 30).expect("a day")
}

fn date(day: f64) -> NaiveDate {
    let date = first().checked_add_days(Days::new(day.max(0.) as u64));
    date.unwrap_or(NaiveDate::MAX)
}

fn day(date: NaiveDate) -> f64 {
    (date - first()).num_days() as f64
}

/// What the parts along it are.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Days(u32),
    Months(u32),
}

impl Step {
    /// From the finest.
    const ALL: [Self; 11] = [
        Self::Days(1),
        Self::Days(7),
        Self::Months(1),
        Self::Months(3),
        Self::Months(12),
        Self::Months(24),
        Self::Months(60),
        Self::Months(120),
        Self::Months(300),
        Self::Months(600),
        Self::Months(12_000),
    ];

    /// Where the part starts that has this day.
    fn start(self, day: NaiveDate) -> NaiveDate {
        match self {
            Self::Days(7) => {
                let after = u64::from(day.weekday().num_days_from_monday());
                day.checked_sub_days(Days::new(after)).unwrap_or(day)
            }
            Self::Days(_) => day,
            Self::Months(count) => {
                let months = day.year() as u32 * 12 + day.month0();
                let months = months / count * count;
                NaiveDate::from_ymd_opt((months / 12) as i32, months % 12 + 1, 1).unwrap_or(day)
            }
        }
    }

    fn next(self, start: NaiveDate) -> NaiveDate {
        let next = match self {
            Self::Days(count) => start.checked_add_days(Days::new(count.into())),
            Self::Months(count) => start.checked_add_months(Months::new(count)),
        };
        next.unwrap_or(NaiveDate::MAX)
    }

    /// Where its parts start that have all of these days, and where the last one ends. None if
    /// they are too many.
    fn parts(self, (from, to): (NaiveDate, NaiveDate)) -> Option<Vec<NaiveDate>> {
        let mut parts = vec![self.start(from)];
        while parts[parts.len() - 1] <= to {
            if parts.len() > MOST {
                return None;
            }
            parts.push(self.next(parts[parts.len() - 1]));
        }
        Some(parts)
    }
}

/// How a day is written in short: as its column does, without its year if there is only one.
fn short(own: &str, has_years: bool) -> String {
    let own_words = own.to_lowercase();
    let (day, month) = (own_words.find('d'), own_words.find('m'));
    // A day such as 2027-01-11 says nothing of how it is spoken.
    let month = match own_words.starts_with('y') {
        true => day.zip(month).map(|(day, _)| day + 1),
        false => month,
    };
    let short = match (day, month, has_years) {
        // Its column says no day, or no month.
        (None, ..) | (_, None, _) => own,
        (Some(day), Some(month), true) if month < day => "mmm d, yyyy",
        (Some(day), Some(month), false) if month < day => "mmm d",
        (_, _, true) => "d mmm yyyy",
        (_, _, false) => "d mmm",
    };
    short.to_owned()
}

impl Drawing<'_> {
    /// The parts along it with what each is called: the finest ones whose names have room. Weeks
    /// are only for what is shorter than some months.
    fn calendar(
        &self,
        days: (NaiveDate, NaiveDate),
        own: &str,
        room: f32,
        measure: Measure,
    ) -> (Vec<NaiveDate>, Vec<String>) {
        let has_years = days.0.year() != days.1.year();
        let writer = self.chart.writer;
        let write = |date: NaiveDate, format: &str| writer.write(day(date), format);
        let year = |date: NaiveDate| date.year().to_string();
        let mut last = None;
        for step in Step::ALL {
            let Some(parts) = step.parts(days) else {
                continue;
            };
            let has_months = || Step::Months(1).parts(days).is_none_or(|all| all.len() > 3);
            if step == Step::Days(7) && has_months() {
                continue;
            }
            let starts = &parts[..parts.len() - 1];
            let names = |name: &dyn Fn(NaiveDate) -> String| -> Vec<String> {
                starts.iter().map(|start| name(*start)).collect()
            };
            let kinds = match step {
                Step::Days(_) => vec![names(&|start| write(start, &short(own, false)))],
                Step::Months(1) if has_years => vec![names(&|start| write(start, "mmm yyyy"))],
                Step::Months(1) => ["mmmm", "mmm"]
                    .map(|format| names(&|start| write(start, format)))
                    .into(),
                Step::Months(3) => vec![names(&|start| {
                    let quarter = (writer.word)(ChartWord::Quarter(start.month0() / 3 + 1));
                    match has_years {
                        true => format!("{quarter} {}", year(start)),
                        false => quarter,
                    }
                })],
                Step::Months(12) => vec![names(&year)],
                Step::Months(count) => vec![names(&|start| {
                    format!("{}–{}", year(start), start.year() + count as i32 / 12 - 1)
                })],
            };
            let least = room / starts.len() as f32 - 8. * self.zoom;
            for names in kinds {
                let mut widths = names.iter().map(|name| measure(name, TEXT * self.zoom));
                if widths.all(|width| width <= least) {
                    return (parts, names);
                }
                last = Some((parts.clone(), names));
            }
        }
        // Nothing has room, so the longest parts have no names.
        let (parts, _) = last.expect("a thousand years are few");
        (parts, Vec::new())
    }

    pub(super) fn timeline(&self, (width, height): (f32, f32), measure: Measure) -> Scene {
        let (chart, colors) = (self.chart, &self.colors);
        let z = |size: f32| size * self.zoom;
        let len = len(chart);
        let all: Vec<_> = (0..len).map(|at| days(chart, at)).collect();
        let ends = all.iter().flatten();
        let ends = ends.flat_map(|(from, to)| [*from, to.unwrap_or(*from)]);
        let (from, to) = ends.fold((f64::MAX, f64::MIN), |(from, to), day| {
            (from.min(day), to.max(day))
        });
        if from > to {
            return Scene::default();
        }
        let today = chart.today.filter(|today| (from..=to).contains(today));
        let own = chart.series[0].format.as_str();
        let span = (date(from), date(to));

        let names = (0..len).map(|at| measure(label(chart, at), z(TEXT)));
        let label_width = names.fold(0., f32::max).min(width * 0.35);
        let left = if label_width > 0. {
            label_width + z(8.)
        } else {
            0.
        };
        let right = width.max(left + 1.);
        let (parts, names) = self.calendar(span, own, right - left, measure);
        let above = if today.is_some() { z(LINE + 2.) } else { 0. };
        let below = if names.is_empty() { 0. } else { z(LINE + 4.) };
        let title = match chart.look.x.title {
            Some(_) => z(LINE + 4.),
            None => 0.,
        };
        let top = above.max(title);
        let bottom = (height - below).max(top + 1.);
        let mut scene = Scene {
            frame: Frame {
                is_sideways: true,
                left,
                top,
                right,
                bottom,
                axis: Axis {
                    lo: day(parts[0]),
                    hi: day(parts[parts.len() - 1]),
                    ticks: Vec::new(),
                    unit: Unit::One,
                },
                slot: (bottom - top) / len.max(1) as f32,
                label_width,
                ..Frame::default()
            },
            ..Scene::default()
        };
        self.add_labels(&mut scene, (width, height), measure);
        let frame = &scene.frame;
        let place = |day: f64| frame.place(day, false).clamp(left, right);
        let bounds: Vec<_> = parts.iter().map(|part| place(day(*part))).collect();
        scene.zero = bounds.first().copied();
        scene.grid = bounds[1..].to_vec();
        for (name, ends) in names.into_iter().zip(bounds.windows(2)) {
            let at = ((ends[0] + ends[1]) / 2., bottom + z(5.));
            let text = self.text(name, at, colors.muted, SheetAlign::Center);
            scene.texts.push(text);
        }

        let slot = frame.slot;
        let thick = (slot * 0.6).min(z(18.)).max(0.5);
        let format = short(own, span.0.year() != span.1.year());
        let says = chart.series[0].look.numbers != Some(false) && slot >= z(ROW);
        let write = |day: f64| chart.writer.write(day, &format);
        let usual = color_of(chart, 0, 0, colors);
        for (at, record) in all.iter().enumerate() {
            let Some((from, to)) = *record else { continue };
            let Some(color) = color_at(chart, 0, at, colors).or(usual) else {
                continue;
            };
            let middle = frame.middle(at);
            let (rect, words) = match to {
                Some(to) => {
                    // The last day is a part of it.
                    let (start, end) = (place(from), place(to + 1.));
                    let end = end.max(start + z(2.)).min(right.max(start));
                    let rect = between((start, middle - thick / 2.), (end, middle + thick / 2.));
                    scene.blocks.push(Bar {
                        rect,
                        corners: [z(3.).min(thick / 3.).min(rect.width / 2.); 4],
                        color,
                    });
                    (rect, format!("{} – {}", write(from), write(to)))
                }
                None => {
                    let half = (thick * 0.45).max(z(2.));
                    let x = place(from + 0.5).clamp(left, right);
                    scene.areas.push(Filled {
                        color,
                        opacity: 1.,
                        around: vec![
                            (x, middle - half),
                            (x + half, middle),
                            (x, middle + half),
                            (x - half, middle),
                        ],
                    });
                    let rect = between((x - half, middle - half), (x + half, middle + half));
                    (rect, write(from))
                }
            };
            let spots = (0..chart.series.len().min(2)).map(|series| Spot { at, series, rect });
            scene.spots.extend(spots);
            if !says {
                continue;
            }
            // Beside it, at the left where the right has no room, or in it.
            let long = measure(&words, z(TEXT));
            let y = middle - z(TEXT / 2.);
            let gap = z(6.);
            let end = rect.left + rect.width;
            let (x, ink) = if end + gap + long <= width {
                (end + gap, colors.ink)
            } else if rect.left - gap - long >= left {
                (rect.left - gap - long, colors.ink)
            } else if long + gap <= rect.width {
                (rect.left + (rect.width - long) / 2., text_on(color))
            } else {
                continue;
            };
            if ink == colors.ink {
                scene.clear.push(between(
                    (x - z(2.), y - z(1.)),
                    (x + long + z(2.), y + z(TEXT + 1.)),
                ));
            }
            let text = self.text(words, (x, y), ink, SheetAlign::Left);
            scene.texts.push(text);
        }
        if let Some(today) = today {
            self.add_today(&mut scene, today, width, measure);
        }
        scene
    }

    /// A line through all of it, which leaves out the words.
    fn add_today(&self, scene: &mut Scene, today: f64, width: f32, measure: Measure) {
        let z = |size: f32| size * self.zoom;
        let frame = &scene.frame;
        let color: Color = Colors::change(&self.colors, Change::Down);
        let x = frame.place(today + 0.5, false);
        let word = (self.chart.writer.word)(ChartWord::Today);
        let half = measure(&word, z(TEXT)) / 2.;
        let at = (x.min(width - half).max(half), frame.top - z(LINE));
        let mut parts = Vec::new();
        let mut from = frame.top;
        let words = scene.clear.iter();
        let words = words.filter(|words| (words.left..=words.left + words.width).contains(&x));
        for words in words {
            if words.top > from {
                parts.push(vec![(x, from), (x, words.top)]);
            }
            from = words.top + words.height;
        }
        if from < frame.bottom {
            parts.push(vec![(x, from), (x, frame.bottom)]);
        }
        scene.lines.push(Drawn {
            // It is none of them.
            series: usize::MAX,
            color,
            width: z(1.5),
            points: Vec::new(),
            parts,
        });
        if half * 2. <= width {
            let text = self.text(word, at, color, SheetAlign::Center);
            scene.texts.push(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use folio_format::{ChartKind, ChartSeries, ChartWriter};

    use super::*;

    /// The days that a year and its months start with.
    fn on(year: i32, month: u32, date: u32) -> Option<f64> {
        Some(day(NaiveDate::from_ymd_opt(year, month, date).unwrap()))
    }

    fn drawn(dates: &[(Option<f64>, Option<f64>)], today: Option<f64>, width: f32) -> Scene {
        let series = |values: Vec<Option<f64>>| ChartSeries {
            values,
            format: "d mmm yyyy".into(),
            ..Default::default()
        };
        let chart = Chart {
            kind: ChartKind::Timeline,
            title: None,
            labels: dates.iter().map(|_| "A step".to_owned()).collect(),
            series: vec![
                series(dates.iter().map(|dates| dates.0).collect()),
                series(dates.iter().map(|dates| dates.1).collect()),
            ],
            look: Default::default(),
            today,
            writer: ChartWriter {
                number: |value, format, _| {
                    let format = match format {
                        "mmmm" => "%B",
                        "mmm" => "%b",
                        "mmm yyyy" => "%b %Y",
                        "d mmm yyyy" => "%-d %b %Y",
                        _ => "%-d %b",
                    };
                    date(value).format(format).to_string()
                },
                numbers: Default::default(),
                word: |word| match word {
                    ChartWord::Quarter(quarter) => format!("Q{quarter}"),
                    word => format!("{word:?}"),
                },
            },
        };
        let drawing = Drawing {
            chart: &chart,
            kept: vec![0],
            rest: Vec::new(),
            zoom: 1.,
            colors: Colors::PAPER,
        };
        let mut measure = |text: &str, size: f32| text.chars().count() as f32 * size * 0.5;
        let scene = drawing.scene((width, 200.), &mut measure);
        for text in &scene.texts {
            let long = measure(&text.text, text.size);
            let start = match text.align {
                SheetAlign::Center => text.at.0 - long / 2.,
                SheetAlign::Right => text.at.0 - long,
                _ => text.at.0,
            };
            let is_in = start >= -0.5 && start + long <= width + 0.5;
            assert!(is_in, "{} at {start} of {width}", text.text);
        }
        scene
    }

    fn words(scene: &Scene) -> Vec<&str> {
        let texts = scene.texts.iter().map(|text| text.text.as_str());
        texts.filter(|text| *text != "A step").collect()
    }

    #[test]
    fn a_record_is_a_bar_or_a_point() {
        let dates = [
            (on(2027, 1, 11), on(2027, 2, 5)),
            (on(2027, 2, 19), None),
            (None, None),
            // The wrong way around, and only with its end.
            (on(2027, 3, 19), on(2027, 2, 22)),
            (None, on(2027, 3, 31)),
        ];
        let scene = drawn(&dates, on(2027, 2, 2), 700.);
        assert_eq!((scene.blocks.len(), scene.areas.len()), (2, 2));
        let of_words = [
            "January",
            "February",
            "March",
            "11 Jan – 5 Feb",
            "19 Feb",
            "22 Feb – 19 Mar",
            "31 Mar",
            "Today",
        ];
        assert_eq!(words(&scene), of_words);
        // The whole of the last day is in it.
        let frame = &scene.frame;
        let bar = scene.blocks[0].rect;
        let end = frame.place(on(2027, 2, 6).unwrap(), false);
        assert!((bar.left + bar.width - end).abs() < 0.01);
        // Both ends of the calendar are those of the months.
        assert_eq!(Some(frame.axis.lo), on(2027, 1, 1));
        assert_eq!(Some(frame.axis.hi), on(2027, 4, 1));
        // Today is not said when all of it is over.
        let over = drawn(&dates, on(2027, 5, 1), 700.);
        assert!(!words(&over).contains(&"Today") && over.lines.is_empty());
    }

    #[test]
    fn the_calendar_is_as_fine_as_there_is_room() {
        let first = |to: Option<f64>, width: f32| {
            let scene = drawn(&[(on(2027, 1, 13), to)], None, width);
            words(&scene)[..2].join(", ")
        };
        assert_eq!(first(on(2027, 1, 16), 500.), "13 Jan, 14 Jan");
        // Weeks start on Monday.
        assert_eq!(first(on(2027, 2, 9), 500.), "11 Jan, 18 Jan");
        assert_eq!(first(on(2027, 3, 9), 500.), "January, February");
        assert_eq!(first(on(2027, 9, 9), 400.), "Jan, Feb");
        assert_eq!(first(on(2027, 9, 9), 190.), "Q1, Q2");
        assert_eq!(first(on(2028, 1, 9), 900.), "Jan 2027, Feb 2027");
        assert_eq!(first(on(2031, 1, 9), 500.), "2027, 2028");
        assert_eq!(first(on(2060, 1, 9), 900.), "2025–2029, 2030–2034");
        for width in [20., 60., 130.] {
            for year in [2027, 2029, 2300, 9999] {
                drawn(
                    &[(on(2027, 1, 13), on(year, 12, 31))],
                    on(2027, 1, 13),
                    width,
                );
            }
        }
    }
}
