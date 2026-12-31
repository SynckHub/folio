//! What each series of a chart is there. Theirs have no steps, and no rest of the small ones.

use folio_format::{Chart, ChartKind, ChartWord, SeriesLook, SeriesMark};
use folio_print::chart::{self, Colors, geometry};

/// Some of what the chart shows, and the cells that it comes from, if there are some.
#[derive(Default)]
pub struct Series {
    pub name: String,
    pub name_from: Option<String>,
    pub values: Vec<Option<f64>>,
    pub values_from: Option<String>,
    pub format: String,
    /// Where each stands from left to right, in a scatter.
    pub across: Vec<Option<f64>>,
    pub across_from: Option<String>,
    pub across_format: String,
    /// None is not seen, as what a step of a waterfall stands on.
    pub color: Option<[u8; 3]>,
    /// Those of some of its values.
    pub colors: Vec<Option<[u8; 3]>>,
    pub look: SeriesLook,
    /// The words for its colour are in the legend.
    pub is_named: bool,
    /// What is written instead of some of its numbers: nothing, or the whole of a step of which
    /// this is a part.
    pub words: Vec<(usize, Option<String>)>,
}

/// `is_whole` has all of them, and otherwise those that we draw, with the rest as one.
pub fn series(own: &Chart, colors: &Colors, is_whole: bool) -> Vec<Series> {
    if own.kind == ChartKind::Waterfall {
        return steps(own, colors);
    }
    let len = chart::len(own);
    let (kept, rest) = match is_whole {
        true => ((0..own.series.len()).collect(), Vec::new()),
        false => chart::series(own),
    };
    let kept: Vec<usize> = kept;
    let mut all: Vec<_> = kept
        .iter()
        .enumerate()
        .map(|(place, at)| {
            let one = &own.series[*at];
            let of_values = 0..one.look.colors.len().min(len);
            Series {
                name: one.name.clone(),
                values: (0..len)
                    .map(|label| chart::value(own, *at, label))
                    .collect(),
                format: one.format.clone(),
                across: one.across.clone(),
                across_format: one.across_format.clone(),
                color: chart::color_of(own, *at, place, colors),
                colors: of_values
                    .map(|label| chart::color_at(own, *at, label, colors))
                    .collect(),
                look: SeriesLook {
                    mark: Some(chart::mark_of(own, *at)),
                    is_right: one.look.is_right && own.kind.mixes(),
                    ..one.look.clone()
                },
                is_named: !one.name.is_empty(),
                ..Default::default()
            }
        })
        .collect();
    let has_rest = own.kind.is_stacked() || own.kind.mark() != SeriesMark::Column;
    if !rest.is_empty() && has_rest {
        let sum = |label: usize| {
            let values = rest.iter().filter_map(|at| chart::value(own, *at, label));
            values.reduce(|sum, value| sum + value)
        };
        all.push(Series {
            name: (own.writer.word)(ChartWord::Others(rest.len())),
            values: (0..len).map(sum).collect(),
            format: own.series[rest[0]].format.clone(),
            color: Some(colors.other()),
            look: SeriesLook {
                mark: Some(own.kind.mark()),
                ..Default::default()
            },
            is_named: true,
            ..Default::default()
        });
    }
    all
}

/// A waterfall as columns on others that are not seen, which every version of Office can show.
fn steps(own: &Chart, colors: &Colors) -> Vec<Series> {
    use geometry::Change::{Down, Total, Up};
    let word = own.writer.word;
    let format = &own.series[0].format;
    let falls = geometry::waterfall(&own.series[0].values);
    let ends = |fall: &geometry::Fall| (fall.from.min(fall.to), fall.from.max(fall.to));
    let ground = falls.iter().map(|fall| {
        let (low, high) = ends(fall.as_ref()?);
        // On zero, or on both sides of it, nothing is below.
        Some(if low > 0. { low } else { high.min(0.) }).filter(|value| *value != 0.)
    });
    let mut all = vec![Series {
        values: ground.collect(),
        format: format.clone(),
        ..Default::default()
    }];
    for (change, name) in [
        (Up, ChartWord::Up),
        (Down, ChartWord::Down),
        (Total, ChartWord::Total),
    ] {
        // What of it is above zero, and what is below.
        for is_above in [true, false] {
            let values = falls.iter().map(|fall| {
                let (low, high) = ends(fall.as_ref().filter(|fall| fall.change == change)?);
                let value = match is_above {
                    true => high.max(0.) - low.max(0.),
                    false => low.min(0.) - high.min(0.),
                };
                Some(value).filter(|value| *value != 0.)
            });
            let values: Vec<_> = values.collect();
            if values.iter().all(Option::is_none) {
                continue;
            }
            // A step on both sides of zero has its number on its larger part.
            let words = falls.iter().enumerate().filter_map(|(at, fall)| {
                let (low, high) = ends(fall.as_ref().filter(|fall| fall.change == change)?);
                let is_here = (high >= -low) == is_above;
                let value = chart::value(own, 0, at)?;
                (low < 0. && high > 0.).then(|| (at, is_here.then(|| chart::format(own, 0, value))))
            });
            let words = words.collect();
            // The height of a step down is above zero, and its number is not.
            let first = format.split(';').next().unwrap_or_default();
            all.push(Series {
                name: word(name),
                values,
                words,
                format: match change == Down && is_above {
                    true => format!("-{first}"),
                    false => format.clone(),
                },
                color: Some(colors.change(change)),
                is_named: is_above || !falls.iter().flatten().any(|fall| fall.to > 0.),
                ..Default::default()
            });
        }
    }
    all
}
