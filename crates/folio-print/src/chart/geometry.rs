//! Where the marks of a chart go, in the numbers of its data. It knows nothing
//! of the screen but how much fits on it.

/// As many series as have a colour that one can tell from the others.
pub const COLORS: usize = 8;
/// How far the sum so far can be from a total, for the size of the numbers.
const SAME: f64 = 1e-9;

/// A value that can be drawn. What is not a number is as good as empty, and
/// what no sum could hold too.
pub fn number(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.abs() < 1e300).map(|value| {
        // Nearly nothing, which would have no round steps.
        if value.abs() < 1e-300 { 0. } else { value }
    })
}

/// The least and the greatest of the values, with zero where the marks grow from
/// it. A line leaves zero out only when it is far from what it shows.
pub fn span(values: impl IntoIterator<Item = f64>, from_zero: bool) -> Option<(f64, f64)> {
    let mut values = values.into_iter();
    let first = values.next()?;
    let (lo, hi) = values.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let is_far = |near: f64, far: f64| near != far && near / far > 2. / 3.;
    Some(match (lo, hi) {
        _ if from_zero => (lo.min(0.), hi.max(0.)),
        _ if lo > 0. && !is_far(lo, hi) => (0., hi),
        _ if hi < 0. && !is_far(hi, lo) => (lo, 0.),
        _ => (lo, hi),
    })
}

/// 1, 2 or 5, times a power of ten.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Step {
    digit: u8,
    power: i32,
}

impl Step {
    fn at_least(size: f64) -> Self {
        let power = size.log10().floor() as i32;
        let steps = [1, 2, 5].map(|digit| Self { digit, power });
        let step = steps
            .into_iter()
            .find(|step| step.times(1.) >= size * (1. - 1e-9));
        step.unwrap_or(Self {
            digit: 1,
            power: power + 1,
        })
    }

    fn next(self) -> Self {
        let (digit, power) = match self.digit {
            1 => (2, self.power),
            2 => (5, self.power),
            _ => (1, self.power + 1),
        };
        Self { digit, power }
    }

    /// So many steps. It divides by the power of ten if it is below one, so that
    /// three steps of 0.1 are 0.3.
    fn times(self, count: f64) -> f64 {
        let digits = count * f64::from(self.digit);
        match self.power {
            power @ 0.. => digits * 10f64.powi(power),
            power @ -300.. => digits / 10f64.powi(-power),
            power => digits * 10f64.powi(power),
        }
    }
}

/// What the numbers of an axis are written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    #[default]
    One,
    Thousand,
    Million,
    Billion,
    Trillion,
}

impl Unit {
    const ALL: [Self; 5] = [
        Self::One,
        Self::Thousand,
        Self::Million,
        Self::Billion,
        Self::Trillion,
    ];

    fn power(self) -> i32 {
        self as i32 * 3
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axis {
    pub lo: f64,
    pub hi: f64,
    /// Where the lines go, from the lowest, and what is written at each.
    pub ticks: Vec<(f64, String)>,
    pub unit: Unit,
}

/// An axis with round steps, about as many as given at most. Its numbers are
/// written as those of the column. If they do not fit, they are written in
/// thousands or millions, but only if no step loses anything by it.
pub fn axis(
    (lo, hi): (f64, f64),
    most: usize,
    format: &dyn Fn(f64) -> String,
    fits: &mut dyn FnMut(&str) -> bool,
) -> Axis {
    if lo == hi {
        // Every value is zero.
        return Axis {
            lo: 0.,
            hi: 1.,
            ticks: vec![(0., format(0.))],
            unit: Unit::One,
        };
    }
    // Below this the steps are lost in the size of the numbers.
    let least = lo.abs().max(hi.abs()) * 1e-12;
    let exact = Step::at_least(((hi - lo) / most.max(1) as f64).max(least));
    // A format such as 0 writes 0.5 and 1 alike, so its steps are longer.
    let says = |step: &Step| {
        let texts: Vec<_> = (0..=10)
            .map(|count| format(step.times(f64::from(count))))
            .collect();
        (1..texts.len()).all(|at| !texts[..at].contains(&texts[at]))
    };
    let longer = [exact, exact.next(), exact.next().next()];
    let Some(step) = longer.into_iter().find(says) else {
        return ticks((lo, hi), exact, Unit::One, &plain);
    };
    let mut best = None;
    for unit in Unit::ALL {
        if unit != Unit::One && step.power < unit.power() {
            break;
        }
        let axis = ticks((lo, hi), step, unit, format);
        let has_room = axis.ticks.iter().all(|(_, text)| fits(text));
        best = Some(axis);
        if has_room {
            break;
        }
    }
    best.expect("the numbers as they are")
}

/// A number that its own format does not show.
fn plain(value: f64) -> String {
    match value.abs() {
        0. => "0".to_owned(),
        size if (1e-6..1e15).contains(&size) => value.to_string(),
        _ => format!("{value:e}"),
    }
}

fn ticks((lo, hi): (f64, f64), step: Step, unit: Unit, format: &dyn Fn(f64) -> String) -> Axis {
    let size = step.times(1.);
    let first = (lo / size + 1e-6).floor();
    let last = (hi / size - 1e-6).ceil();
    let in_unit = Step {
        power: step.power - unit.power(),
        ..step
    };
    let ticks = (0..=(last - first) as usize).map(|at| {
        let count = first + at as f64;
        (step.times(count), format(in_unit.times(count)))
    });
    Axis {
        lo: step.times(first),
        hi: step.times(last),
        ticks: ticks.collect(),
        unit,
    }
}

/// Puts the values of one label on each other: up from zero, and those below
/// zero down from it.
pub fn stack(
    values: impl IntoIterator<Item = Option<f64>>,
) -> impl Iterator<Item = Option<(f64, f64)>> {
    let (mut up, mut down) = (0., 0.);
    values.into_iter().map(move |value| {
        let value = number(value)?;
        let end = if value < 0. { &mut down } else { &mut up };
        let from = *end;
        *end += value;
        Some((from, *end))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Up,
    Down,
    /// Where it begins, or a sum so far. It stands on zero.
    Total,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fall {
    pub change: Change,
    pub from: f64,
    pub to: f64,
}

/// Each value goes on from where the one before it ended. The first one, and one
/// that is the sum so far, are totals.
pub fn waterfall(values: &[Option<f64>]) -> Vec<Option<Fall>> {
    let values: Vec<_> = values.iter().copied().map(number).collect();
    let largest = values
        .iter()
        .flatten()
        .fold(0f64, |size, v| size.max(v.abs()));
    let mut sum = None;
    values
        .into_iter()
        .map(|value| {
            let value = value?;
            let Some(from) = sum else {
                sum = Some(value);
                return Some(Fall {
                    change: Change::Total,
                    from: 0.,
                    to: value,
                });
            };
            if (value - from).abs() <= largest * SAME {
                return Some(Fall {
                    change: Change::Total,
                    from: 0.,
                    to: from,
                });
            }
            let to = from + value;
            sum = Some(to);
            let change = if value < 0. { Change::Down } else { Change::Up };
            Some(Fall { change, from, to })
        })
        .collect()
}

/// The series with a colour of their own, in their order, and the smaller ones
/// for which none is left.
pub fn by_size<'a>(
    series: impl IntoIterator<Item = &'a [Option<f64>]>,
) -> (Vec<usize>, Vec<usize>) {
    let sizes = series.into_iter().map(|values| {
        let values = values.iter().filter_map(|value| number(*value));
        values.map(f64::abs).sum::<f64>()
    });
    let mut order: Vec<_> = sizes.enumerate().collect();
    order.sort_by(|one, other| other.1.total_cmp(&one.1));
    let mut order: Vec<_> = order.into_iter().map(|(at, _)| at).collect();
    let mut rest = order.split_off(order.len().min(COLORS));
    order.sort_unstable();
    rest.sort_unstable();
    (order, rest)
}

/// A part of a pie: one value, or the smallest ones together.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub values: Vec<usize>,
    pub value: f64,
    pub share: f64,
}

/// The parts of a pie in their order, and after them the smallest ones together
/// if there are more than colours. None if a value is below zero, as there is no
/// such part of a whole.
pub fn pie(values: &[Option<f64>]) -> Option<Vec<Part>> {
    let numbers: Vec<_> = values.iter().map(|value| number(*value)).collect();
    if numbers.iter().flatten().any(|value| *value < 0.) {
        return None;
    }
    let whole: f64 = numbers.iter().flatten().sum();
    let is_part = |at: &usize| numbers[*at].is_some_and(|value| value > 0.);
    let mut order: Vec<_> = (0..numbers.len()).filter(is_part).collect();
    order.sort_by(|one, other| {
        numbers[*other]
            .partial_cmp(&numbers[*one])
            .expect("numbers")
    });
    let rest = if order.len() > COLORS {
        order.split_off(COLORS - 1)
    } else {
        Vec::new()
    };
    order.sort_unstable();
    let mut parts: Vec<_> = order.into_iter().map(|at| vec![at]).collect();
    parts.extend((!rest.is_empty()).then_some(rest));
    let parts = parts.into_iter().map(|values| {
        let value = values.iter().filter_map(|at| numbers[*at]).sum();
        Part {
            values,
            value,
            share: value / whole,
        }
    });
    Some(parts.collect())
}

/// The ends of the straight line that is nearest to these points.
pub fn trend(points: &[(f64, f64)]) -> Option<[(f64, f64); 2]> {
    let count = points.len() as f64;
    let (x, y) = points
        .iter()
        .fold((0., 0.), |(x, y), at| (x + at.0, y + at.1));
    let (x, y) = (x / count, y / count);
    let around = points.iter().map(|at| (at.0 - x, at.1 - y));
    let (both, own) = around.fold((0., 0.), |(both, own), (x, y)| (both + x * y, own + x * x));
    let slope = both / own;
    let first = points.iter().map(|at| at.0).reduce(f64::min)?;
    let last = points.iter().map(|at| at.0).reduce(f64::max)?;
    let ends = [first, last].map(|at| (at, y + slope * (at - x)));
    ends.iter().all(|at| at.1.is_finite()).then_some(ends)
}

/// How the labels under a chart are written.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Labels {
    /// Only one in so many is written.
    pub every: usize,
    pub lines: usize,
    pub width: f32,
}

/// Every label is written if each has some room, on two lines if it must. Else
/// one in so many is, as far as they stay apart.
pub fn labels(widest: f32, slot: f32, gap: f32, readable: f32) -> Labels {
    let width = slot - gap;
    if widest <= width || width >= readable {
        let lines = if widest <= width { 1 } else { 2 };
        return Labels {
            every: 1,
            lines,
            width,
        };
    }
    let every = ((widest.min(readable * 2.) + gap) / slot).ceil().max(1.);
    Labels {
        every: every as usize,
        lines: 1,
        width: every * slot - gap,
    }
}

/// Cuts a label in two at the last space where the first part fits.
pub fn halves(text: &str, mut fits: impl FnMut(&str) -> bool) -> Option<(&str, &str)> {
    let cuts = text.match_indices(' ').map(|(at, _)| text.split_at(at));
    let cuts = cuts.map(|(first, second)| (first.trim_end(), second.trim_start()));
    cuts.take_while(|(first, _)| fits(first))
        .filter(|(first, second)| !first.is_empty() && !second.is_empty())
        .last()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(value: f64) -> String {
        format!("{value:.0}")
    }

    fn texts(axis: &Axis) -> Vec<&str> {
        axis.ticks.iter().map(|(_, text)| &**text).collect()
    }

    fn round(span: (f64, f64)) -> Vec<f64> {
        let axis = axis(span, 5, &plain, &mut |_| true);
        assert!(axis.lo <= span.0 && axis.hi >= span.1, "{axis:?}");
        axis.ticks.iter().map(|(value, _)| *value).collect()
    }

    #[test]
    fn an_axis_has_round_steps() {
        assert_eq!(round((0., 97.)), [0., 20., 40., 60., 80., 100.]);
        assert_eq!(round((0., 100.)), [0., 20., 40., 60., 80., 100.]);
        assert_eq!(round((-30., 45.)), [-40., -20., 0., 20., 40., 60.]);
        assert_eq!(round((0., 0.5)), [0., 0.1, 0.2, 0.3, 0.4, 0.5]);
        assert_eq!(round((-3e-7, 0.)), [-3e-7, -2e-7, -1e-7, 0.]);
        assert_eq!(round((0., 4e200)).len(), 5);
        // Hardly any difference between large numbers.
        let ticks = round((1e15, 1e15 + 1.));
        assert!(ticks.len() < 8 && ticks.windows(2).all(|pair| pair[0] < pair[1]));
        let zeros = axis((0., 0.), 5, &whole, &mut |_| true);
        assert_eq!(texts(&zeros), ["0"]);
        assert!(zeros.lo < zeros.hi);
    }

    #[test]
    fn an_axis_says_what_its_steps_are() {
        let of = |hi| axis((0., hi), 5, &whole, &mut |_| true);
        // Without decimals, no half is written as a whole.
        assert_eq!(texts(&of(3.)), ["0", "1", "2", "3"]);
        assert_eq!(texts(&of(1.)), ["0", "1"]);
        assert_eq!(texts(&of(0.3)), ["0", "0.1", "0.2", "0.3"]);
        // Long numbers are written in a unit in which every step is whole.
        let short = |hi| axis((0., hi), 5, &whole, &mut |text| text.len() < 4);
        assert_eq!(short(900.).unit, Unit::One);
        let millions = short(12e6);
        assert_eq!(millions.unit, Unit::Million);
        assert_eq!(texts(&millions), ["0", "5", "10", "15"]);
        assert_eq!(millions.hi, 15e6);
        let thousands = short(2e6);
        assert_eq!(thousands.unit, Unit::Thousand);
        assert_eq!(texts(&thousands)[1], "500");
    }

    #[test]
    fn marks_grow_from_zero_and_a_line_sees_it_unless_it_is_far() {
        assert_eq!(span([90., 100.], true), Some((0., 100.)));
        assert_eq!(span([-5., -2.], true), Some((-5., 0.)));
        assert_eq!(span([90., 100.], false), Some((90., 100.)));
        assert_eq!(span([20., 100.], false), Some((0., 100.)));
        assert_eq!(span([-100., -20.], false), Some((-100., 0.)));
        assert_eq!(span([7.], false), Some((0., 7.)));
        assert_eq!(span([-3., 4.], false), Some((-3., 4.)));
        assert_eq!(span([], true), None);
    }

    #[test]
    fn only_numbers_are_drawn() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX] {
            assert_eq!(number(Some(value)), None);
        }
        assert_eq!(number(Some(-1e-310)), Some(0.));
        assert_eq!(number(Some(-2.)), Some(-2.));
    }

    #[test]
    fn what_is_below_zero_is_stacked_downwards() {
        let values = [Some(3.), Some(-1.), None, Some(2.), Some(-4.)];
        let stacked: Vec<_> = stack(values).collect();
        assert_eq!(
            stacked,
            [
                Some((0., 3.)),
                Some((0., -1.)),
                None,
                Some((3., 5.)),
                Some((-1., -5.))
            ]
        );
    }

    #[test]
    fn a_waterfall_finds_its_totals() {
        let falls = |values: &[f64]| -> Vec<_> {
            let values: Vec<_> = values.iter().copied().map(Some).collect();
            let falls = waterfall(&values).into_iter().flatten();
            falls
                .map(|fall| (fall.change, fall.from, fall.to))
                .collect()
        };
        use Change::*;
        assert_eq!(
            falls(&[100., 20., -50., 70., -90., -20.]),
            [
                (Total, 0., 100.),
                (Up, 100., 120.),
                (Down, 120., 70.),
                (Total, 0., 70.),
                (Down, 70., -20.),
                (Total, 0., -20.),
            ]
        );
        // The last digits of a sum are not exact.
        assert_eq!(falls(&[0.1, 0.2, 0.3])[2].0, Total);
        assert_eq!(falls(&[4e6, 1.5, 4e6 + 1.])[2].0, Up);
        // What is small beside the others is still a change.
        assert_eq!(falls(&[1e6, -1e6, 3.])[2], (Up, 0., 3.));
        let gap = waterfall(&[Some(5.), None, Some(f64::NAN), Some(1.)]);
        assert_eq!((gap[1], gap[2]), (None, None));
        assert_eq!(gap[3].map(|fall| (fall.from, fall.to)), Some((5., 6.)));
    }

    #[test]
    fn the_largest_series_have_a_colour() {
        let series: Vec<_> = (0..10).map(|at| [Some(f64::from(at % 9))]).collect();
        let (kept, rest) = by_size(series.iter().map(|values| &values[..]));
        assert_eq!(kept, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(rest, [0, 9]);
    }

    #[test]
    fn a_pie_joins_its_smallest_parts() {
        let parts = pie(&[Some(1.), None, Some(0.), Some(3.)]).expect("a pie");
        let shares: Vec<_> = parts
            .iter()
            .map(|part| (part.values[0], part.share))
            .collect();
        assert_eq!(shares, [(0, 0.25), (3, 0.75)]);
        let many: Vec<_> = (1..=12).map(|value| Some(f64::from(value))).collect();
        let parts = pie(&many).expect("a pie");
        assert_eq!(parts.len(), COLORS);
        let other = parts.last().expect("the rest");
        assert_eq!(other.values.len(), 5);
        assert_eq!(other.value, 15.);
        assert!((parts.iter().map(|part| part.share).sum::<f64>() - 1.).abs() < 1e-12);
        assert_eq!(pie(&[Some(4.), Some(-1.)]), None);
        assert_eq!(pie(&[Some(0.), None, Some(f64::NAN)]), Some(vec![]));
    }

    #[test]
    fn labels_stay_apart() {
        assert_eq!(labels(30., 60., 8., 40.).every, 1);
        assert_eq!(labels(130., 60., 8., 40.).lines, 2);
        for (widest, slot) in [(30., 10.), (400., 10.), (60., 3.), (30., 0.1)] {
            let labels = labels(widest, slot, 8., 40.);
            assert_eq!(labels.lines, 1);
            assert!(labels.width + 8. <= labels.every as f32 * slot + 0.01);
            assert!(labels.width >= widest.min(80.) - 0.01);
        }
        let fits = |text: &str| text.chars().count() <= 8;
        assert_eq!(
            halves("Alder & Finch Ltd", fits),
            Some(("Alder &", "Finch Ltd"))
        );
        assert_eq!(halves("Incomprehensible", fits), None);
        assert_eq!(halves("Incomprehensible name", fits), None);
    }
}
