//! A timeline as bars that stand on others which are not seen: Office has none of its own.

use folio_format::{AxisLook, Chart, ChartKind, ChartLook, ChartSeries, Legend, SeriesLook};
use folio_print::chart::{self, Colors};

/// A point is as long as one of so many parts of the whole.
const POINT: f64 = 100.;

pub fn bars(own: &Chart, colors: &Colors) -> Chart {
    let days: Vec<_> = (0..chart::len(own))
        .map(|at| chart::days(own, at))
        .collect();
    let ends = days.iter().flatten();
    let ends = ends.flat_map(|(from, to)| [*from, to.unwrap_or(*from) + 1.]);
    let (first, last) = ends.fold((f64::MAX, f64::MIN), |(first, last), day| {
        (first.min(day), last.max(day))
    });
    let least = ((last - first) / POINT).ceil().max(1.);
    let format = own.series.first().map(|one| one.format.clone());
    let format = format.unwrap_or_default();
    let look = own.series.first().map(|one| one.look.clone());
    let look = look.unwrap_or_default();
    let color = look.color.unwrap_or_else(|| {
        let first = folio_format::TextColor::Rgb(colors.series(0));
        Some(first)
    });
    let values = |value: &dyn Fn(f64, Option<f64>) -> f64| {
        let days = days.iter();
        days.map(|days| days.map(|(from, to)| value(from, to)))
            .collect()
    };
    Chart {
        kind: ChartKind::StackedBar,
        series: vec![
            ChartSeries {
                values: values(&|from, _| from),
                format: format.clone(),
                look: SeriesLook {
                    color: Some(None),
                    numbers: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            },
            ChartSeries {
                // The last day is a part of it.
                values: values(&|from, to| to.map_or(least, |to| to - from + 1.)),
                format: "0".into(),
                look: SeriesLook {
                    color: Some(color),
                    colors: look.colors,
                    numbers: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            },
        ],
        look: ChartLook {
            x: AxisLook {
                title: own.look.x.title.clone(),
                ..Default::default()
            },
            y: AxisLook {
                least: (first < last).then_some(first),
                most: (first < last).then_some(last),
                format: Some(format),
                ..Default::default()
            },
            legend: Some(Legend::None),
            ..Default::default()
        },
        title: own.title.clone(),
        labels: own.labels.clone(),
        writer: own.writer,
        today: None,
    }
}
