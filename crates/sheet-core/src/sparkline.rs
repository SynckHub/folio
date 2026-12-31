//! The small charts that SPARKLINE makes in cells, as lines and forms.

use ironcalc_base::{Sparkline, SparklineKind};

/// The color of values under zero, as the bars of cells have them.
pub const UNDER: &str = "#f8696b";

/// A part of a chart, in a room of 1 by 1.
#[derive(Clone, Debug)]
pub struct Stroke {
    pub points: Vec<(f32, f32)>,
    /// A line, not a form that is full of its color.
    pub is_line: bool,
    /// A value under zero, in [`UNDER`].
    pub is_under: bool,
}

pub fn strokes(chart: &Sparkline) -> Vec<Stroke> {
    let count = chart.values.len() as f32;
    let (lowest, highest) = chart.ends();
    let high = |value: f64| match highest > lowest {
        true => ((highest - value) / (highest - lowest)) as f32,
        false => 0.5,
    };
    let bar = |index: usize, from: f32, to: f32, is_under: bool| {
        let gap = 0.12 / count;
        let (left, right) = (index as f32 / count + gap, (index + 1) as f32 / count - gap);
        Stroke {
            points: vec![(left, from), (right, from), (right, to), (left, to)],
            is_line: false,
            is_under,
        }
    };
    let values = chart.values.iter().enumerate();
    match chart.kind {
        SparklineKind::Line => {
            let last = (count - 1.).max(1.);
            // An empty cell leaves a gap.
            let runs = chart.values.split(Option::is_none);
            let mut index = 0;
            let mut strokes = Vec::new();
            for run in runs {
                let points = run.iter().flatten().zip(index..);
                let points: Vec<_> = points
                    .map(|(value, index)| (index as f32 / last, high(*value)))
                    .collect();
                index += run.len() + 1;
                match points[..] {
                    [] => {}
                    // One alone is a short dash.
                    [(x, y)] => {
                        let half = 0.25 / last;
                        let ends = [(x - half).max(0.), (x + half).min(1.)];
                        strokes.push(ends.map(|x| (x, y)).to_vec());
                    }
                    _ => strokes.push(points),
                }
            }
            let strokes = strokes.into_iter();
            strokes
                .map(|points| Stroke {
                    points,
                    is_line: true,
                    is_under: false,
                })
                .collect()
        }
        SparklineKind::Column => values
            .filter_map(|(index, value)| {
                let value = (*value)?;
                // The lowest ones are seen too.
                let (from, mut to) = (high(0.), high(value));
                if value != 0. && (from - to).abs() < 0.04 {
                    to = from - 0.04 * value.signum() as f32;
                }
                (value != 0.).then(|| bar(index, from, to, value < 0.))
            })
            .collect(),
        SparklineKind::WinLoss => values
            .filter_map(|(index, value)| match (*value)? {
                value if value > 0. => Some(bar(index, 0.45, 0., false)),
                value if value < 0. => Some(bar(index, 0.55, 1., true)),
                _ => None,
            })
            .collect(),
    }
}
