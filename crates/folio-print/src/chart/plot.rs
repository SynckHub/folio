//! Where everything stands in what has an axis: lines, areas, columns, bars, points and
//! waterfalls. A timeline has its own.
use folio_format::{
    ACCENT, AxisLook, Chart, ChartKind as Kind, ChartWord, Pattern, SeriesMark, TextColor,
};

use super::{
    Colors, Measure, Spot, Text, cut, format,
    geometry::{self, Axis, Labels, Unit},
    label, len, text_on, value,
};
use crate::{Rect, SheetAlign};

mod timeline;

pub use timeline::days;

type Color = [u8; 3];

/// The size of the texts along an axis, and the height of their lines.
const TEXT: f32 = 11.;
const LINE: f32 = 14.;
/// A label with less room than this says too little.
const READABLE: f32 = 42.;
/// The least height of a bar with a label.
const ROW: f32 = 13.;
const SHARE: &str = "0%";

/// Something between two values over one label.
struct Block {
    at: usize,
    /// Its place among those that stand beside each other.
    lane: usize,
    /// None for those that have no colour, together.
    series: Option<usize>,
    is_right: bool,
    from: f64,
    to: f64,
    /// None is there and not seen.
    color: Option<Color>,
    /// Whether nothing follows it, so that its end is round.
    is_last: bool,
}

type Dot = (f32, f32);
type Dots = Vec<Dot>;
type Measured<'a> = &'a mut dyn FnMut(&str) -> f32;

fn between(first: Dot, last: Dot) -> Rect {
    Rect {
        left: first.0,
        top: first.1,
        width: last.0 - first.0,
        height: last.1 - first.1,
    }
}

fn is_over(a: &Rect, b: &Rect) -> bool {
    a.left < b.left + b.width
        && b.left < a.left + a.width
        && a.top < b.top + b.height
        && b.top < a.top + a.height
}

/// A number at the end of a block, over a point, or in the middle of a block.
struct Number {
    at: usize,
    lane: usize,
    is_right: bool,
    value: f64,
    text: String,
    /// Whether it stands on the side of the lesser values.
    is_below: bool,
    /// The values that it stands between, and the colour under it.
    inside: Option<(f64, f64, Color)>,
}

/// The place of the plot, from the corner of the element, and its axes.
#[derive(Default)]
pub struct Frame {
    pub is_sideways: bool,
    pub left: f32,
    pub top: f32,
    right: f32,
    bottom: f32,
    axis: Axis,
    /// The one of the series that stand on the right.
    right_axis: Option<Axis>,
    /// The one from left to right of a chart of points.
    across: Option<Axis>,
    /// How much of the plot each label has.
    pub slot: f32,
    labels: Labels,
    /// The room of the labels beside the bars.
    label_width: f32,
    numbers: Vec<Number>,
}

fn part_of(axis: &Axis, value: f64) -> f32 {
    let part = (value - axis.lo) / (axis.hi - axis.lo);
    match part.is_finite() {
        // Far away is as good as any place outside.
        true => part.clamp(-1e4, 1e4) as f32,
        false => 0.,
    }
}

impl Frame {
    /// Where a value is along its axis.
    fn place(&self, value: f64, is_right: bool) -> f32 {
        let range = match self.is_sideways {
            true => [self.left, self.right],
            false => [self.bottom, self.top],
        };
        let right = self.right_axis.as_ref().filter(|_| is_right);
        range[0] + (range[1] - range[0]) * part_of(right.unwrap_or(&self.axis), value)
    }

    /// The same, but never past the end of the axis that somebody chose.
    fn inside(&self, value: f64, is_right: bool) -> f32 {
        let at = self.place(value, is_right);
        match self.is_sideways {
            true => at.clamp(self.left, self.right),
            false => at.clamp(self.top, self.bottom),
        }
    }

    pub fn middle(&self, at: usize) -> f32 {
        let first = if self.is_sideways {
            self.top
        } else {
            self.left
        };
        first + (at as f32 + 0.5) * self.slot
    }

    pub fn plot(&self) -> Rect {
        between((self.left, self.top), (self.right, self.bottom))
    }
}

/// Everything that is painted, from the corner of the element.
#[derive(Default)]
pub struct Scene {
    pub frame: Frame,
    /// Lines across the direction of the values, and the one at zero.
    pub grid: Vec<f32>,
    pub zero: Option<f32>,
    pub areas: Vec<Filled>,
    /// Where the grid is not seen.
    pub clear: Vec<Rect>,
    pub blocks: Vec<Bar>,
    pub links: Vec<Rect>,
    pub lines: Vec<Drawn>,
    pub points: Vec<Point>,
    pub texts: Vec<Text>,
    /// Where each number is.
    pub spots: Vec<Spot>,
}

/// A block with the radius of its corners: at the top left, the top right, the bottom right and
/// the bottom left.
pub struct Bar {
    pub rect: Rect,
    pub corners: [f32; 4],
    pub color: Color,
}

/// What is between a line and its ground.
pub struct Filled {
    pub color: Color,
    pub opacity: f32,
    pub around: Dots,
}

pub struct Drawn {
    pub series: usize,
    pub color: Color,
    pub width: f32,
    /// The points of each label, and those that a line joins.
    pub points: Vec<Option<Dot>>,
    pub parts: Vec<Dots>,
}

pub struct Point {
    pub at: Dot,
    pub size: f32,
    pub color: Color,
}

pub struct Drawing<'a> {
    pub chart: &'a Chart,
    /// Which series have a colour of their own, and which have none.
    pub kept: Vec<usize>,
    pub rest: Vec<usize>,
    pub zoom: f32,
    pub colors: Colors,
}

/// The colour of what is at this place among those that have one. None is not seen.
pub fn color_of(chart: &Chart, series: usize, place: usize, colors: &Colors) -> Option<Color> {
    match chart.series[series].look.color {
        Some(own) => own.map(|own| own.with(colors.accent.unwrap_or(ACCENT))),
        None => Some(colors.series(place % geometry::COLORS)),
    }
}

/// The colour that somebody gave to one value.
pub fn color_at(chart: &Chart, series: usize, at: usize, colors: &Colors) -> Option<Color> {
    let own: TextColor = chart.series[series].look.colors.get(at).copied()??;
    Some(own.with(colors.accent.unwrap_or(ACCENT)))
}

/// What a series is drawn as.
pub fn mark_of(chart: &Chart, series: usize) -> SeriesMark {
    let own = chart.series[series].look.mark;
    own.filter(|_| chart.kind.mixes())
        .unwrap_or(chart.kind.mark())
}

fn is_right(chart: &Chart, series: usize) -> bool {
    chart.series[series].look.is_right && chart.kind.mixes()
}

/// The parts of a line that are in the plot.
fn clipped(points: &[Dot], plot: Rect) -> Vec<Dots> {
    let (left, top) = (plot.left - 0.5, plot.top - 0.5);
    let (right, bottom) = (left + plot.width + 1., top + plot.height + 1.);
    let is_in = |(x, y): Dot| (left..=right).contains(&x) && (top..=bottom).contains(&y);
    if points.iter().all(|point| is_in(*point)) {
        return vec![points.to_vec()];
    }
    let mut parts: Vec<Dots> = Vec::new();
    let mut is_open = false;
    if let [point] = points {
        return if is_in(*point) {
            vec![vec![*point]]
        } else {
            Vec::new()
        };
    }
    for ends in points.windows(2) {
        let ((x, y), (to_x, to_y)) = (ends[0], ends[1]);
        let (dx, dy) = (to_x - x, to_y - y);
        let (mut from, mut to) = (0f32, 1f32);
        let mut is_there = true;
        for (step, room) in [
            (-dx, x - left),
            (dx, right - x),
            (-dy, y - top),
            (dy, bottom - y),
        ] {
            if step == 0. {
                is_there &= room >= 0.;
            } else if step < 0. {
                from = from.max(room / step);
            } else {
                to = to.min(room / step);
            }
        }
        if !is_there || from > to {
            is_open = false;
            continue;
        }
        let at = |part: f32| (x + dx * part, y + dy * part);
        match parts.last_mut().filter(|_| is_open && from == 0.) {
            Some(part) => part.push(at(to)),
            None => parts.push(vec![at(from), at(to)]),
        }
        is_open = to == 1.;
    }
    parts
}

/// Through all of the points, without corners.
fn smooth(points: &[Dot]) -> Dots {
    const STEPS: usize = 10;
    let Some((first, _)) = points.split_first().filter(|_| points.len() > 2) else {
        return points.to_vec();
    };
    let mut all = vec![*first];
    for at in 0..points.len() - 1 {
        let (from, to) = (points[at], points[at + 1]);
        let before = points[at.saturating_sub(1)];
        let after = points[(at + 2).min(points.len() - 1)];
        for step in 1..=STEPS {
            let t = step as f32 / STEPS as f32;
            let along = |a: f32, b: f32, c: f32, d: f32| {
                let (start, end) = ((c - a) / 2., (d - b) / 2.);
                let (t2, t3) = (t * t, t * t * t);
                b * (2. * t3 - 3. * t2 + 1.)
                    + start * (t3 - 2. * t2 + t)
                    + c * (3. * t2 - 2. * t3)
                    + end * (t3 - t2)
            };
            all.push((
                along(before.0, from.0, to.0, after.0),
                along(before.1, from.1, to.1, after.1),
            ));
        }
    }
    all
}

/// The parts of a line that is not whole.
fn dashed(points: &[Dot], on: f32, off: f32) -> Vec<Dots> {
    let mut parts = Vec::new();
    let mut part = vec![points[0]];
    let (mut is_on, mut left) = (true, on);
    for ends in points.windows(2) {
        let (mut from, to) = (ends[0], ends[1]);
        loop {
            let length = (to.0 - from.0).hypot(to.1 - from.1);
            if length <= left {
                left -= length;
                if is_on {
                    part.push(to);
                }
                break;
            }
            let share = left / length;
            let at = (
                from.0 + (to.0 - from.0) * share,
                from.1 + (to.1 - from.1) * share,
            );
            if is_on {
                part.push(at);
                parts.push(std::mem::take(&mut part));
            } else {
                part = vec![at];
            }
            (from, is_on) = (at, !is_on);
            left = if is_on { on } else { off };
        }
    }
    if is_on && part.len() > 1 {
        parts.push(part);
    }
    parts
}

impl<'a> Drawing<'a> {
    /// The sum of the series that have no colour.
    pub fn other(&self, at: usize) -> Option<f64> {
        let values = self
            .rest
            .iter()
            .filter_map(|at_series| value(self.chart, *at_series, at));
        values.reduce(|sum, value| sum + value)
    }

    pub fn total(&self, at: usize) -> Option<f64> {
        let values = self
            .kept
            .iter()
            .map(|series| value(self.chart, *series, at));
        let values = values.chain([self.other(at)]).flatten();
        values.reduce(|sum, value| sum + value)
    }

    /// Those of one mark, with their places among the ones that have a colour.
    fn of_mark(&self, mark: SeriesMark) -> impl Iterator<Item = (usize, usize)> + '_ {
        let kept = self.kept.iter().copied().enumerate();
        kept.filter(move |(_, series)| mark_of(self.chart, *series) == mark)
    }

    /// The size that is the whole of what stands at a label, in shares.
    fn whole(&self, at: usize) -> f64 {
        if !self.chart.kind.is_shares() {
            return 1.;
        }
        let columns = self.of_mark(SeriesMark::Column);
        let values = columns.map(|(_, series)| value(self.chart, series, at));
        let values = values.chain([self.other(at)]).flatten();
        let whole: f64 = values.map(f64::abs).sum();
        if whole > 0. { whole } else { 1. }
    }

    fn lanes(&self) -> usize {
        match self.chart.kind.is_stacked() || self.chart.kind == Kind::Waterfall {
            true => 1,
            false => self.of_mark(SeriesMark::Column).count().max(1),
        }
    }

    fn blocks(&self) -> Vec<Block> {
        let (chart, colors) = (self.chart, &self.colors);
        if chart.kind == Kind::Waterfall {
            let falls = geometry::waterfall(&chart.series[0].values);
            let blocks = falls.into_iter().enumerate().filter_map(|(at, fall)| {
                let fall = fall?;
                Some(Block {
                    at,
                    lane: 0,
                    series: Some(0),
                    is_right: false,
                    from: fall.from,
                    to: fall.to,
                    color: Some(colors.change(fall.change)),
                    is_last: true,
                })
            });
            return blocks.collect();
        }
        let color = |place: usize, series: usize, at: usize| {
            color_at(chart, series, at, colors).or_else(|| color_of(chart, series, place, colors))
        };
        let columns: Vec<_> = self.of_mark(SeriesMark::Column).collect();
        if chart.kind == Kind::Scatter || columns.is_empty() {
            return Vec::new();
        }
        if !chart.kind.is_stacked() {
            let lanes = columns.iter().enumerate();
            let blocks = lanes.flat_map(|(lane, (place, series))| {
                (0..len(chart)).filter_map(move |at| {
                    Some(Block {
                        at,
                        lane,
                        series: Some(*series),
                        is_right: is_right(chart, *series),
                        from: 0.,
                        to: value(chart, *series, at)?,
                        color: color(*place, *series, at),
                        is_last: true,
                    })
                })
            });
            return blocks.collect();
        }
        let mut blocks: Vec<Block> = Vec::new();
        for at in 0..len(chart) {
            let whole = self.whole(at);
            for side in [false, true] {
                let own = columns
                    .iter()
                    .filter(|(_, of)| is_right(chart, *of) == side);
                let own: Vec<_> = own.copied().collect();
                let other = self.other(at).filter(|_| !side);
                let values = own.iter().map(|(_, series)| value(chart, *series, at));
                let values = values.chain([other]);
                let stack = geometry::stack(values.map(|value| Some(value? / whole)));
                let first = blocks.len();
                for (index, ends) in stack.enumerate() {
                    let Some((from, to)) = ends.filter(|(from, to)| from != to) else {
                        continue;
                    };
                    let below = |to: f64, from: f64| to < from;
                    for block in &mut blocks[first..] {
                        block.is_last &= below(block.to, block.from) != below(to, from);
                    }
                    let own = own.get(index);
                    blocks.push(Block {
                        at,
                        lane: 0,
                        series: own.map(|(_, series)| *series),
                        is_right: side,
                        from,
                        to,
                        color: match own {
                            Some((place, series)) => color(*place, *series, at),
                            None => Some(colors.other()),
                        },
                        is_last: true,
                    });
                }
            }
        }
        blocks
    }

    /// What is written on the blocks and over the points.
    fn numbers(&self, blocks: &[Block]) -> Vec<Number> {
        let chart = self.chart;
        let says = |series: usize| chart.series[series].look.numbers;
        let write = |series: usize, value: f64| match chart.kind.is_shares() {
            true => chart.writer.write(value, SHARE),
            false => format(chart, series, value),
        };
        let number = |block: &Block, value: f64| Number {
            at: block.at,
            lane: block.lane,
            is_right: block.is_right,
            value: block.to,
            text: write(block.series.unwrap_or(self.kept[0]), value),
            is_below: block.to < block.from,
            inside: None,
        };
        let mut all = Vec::new();
        let is_alone = self.kept.len() == 1;
        for block in blocks.iter().filter(|block| block.color.is_some()) {
            let Some(series) = block.series else { continue };
            let is_said = says(series);
            if chart.kind == Kind::Waterfall {
                let value = value(chart, 0, block.at).unwrap_or_default();
                all.extend((is_said != Some(false)).then(|| number(block, value)));
            } else if !chart.kind.is_stacked() {
                all.extend(is_said.unwrap_or(is_alone).then(|| number(block, block.to)));
            } else if is_said == Some(true) {
                let color = block.color.expect("those that are not seen are left out");
                all.push(Number {
                    inside: Some((block.from, block.to, color)),
                    ..number(block, block.to - block.from)
                });
            }
        }
        // A sum of what goes up and down would stand nowhere.
        let has_sums = chart.kind.is_stacked()
            && !chart.kind.is_shares()
            && self.of_mark(SeriesMark::Column).count() + self.rest.len() > 1
            && self.kept.iter().all(|series| says(*series) != Some(false))
            && blocks.iter().all(|b| b.to > b.from && b.color.is_some());
        if has_sums {
            let last = blocks.iter().filter(|block| block.is_last);
            all.extend(last.map(|block| number(block, block.to)));
        }
        all
    }

    /// The values of a line or an area, with what each stands on.
    fn curve(&self, series: usize) -> Vec<Option<(f64, f64)>> {
        let chart = self.chart;
        let places = 0..len(chart);
        let is_area = mark_of(chart, series) == SeriesMark::Area;
        if !is_area || !chart.kind.is_stacked() {
            return places
                .map(|at| Some((0., value(chart, series, at)?)))
                .collect();
        }
        let below = self.of_mark(SeriesMark::Area).map(|(_, of)| of);
        let side = is_right(chart, series);
        let below = below.filter(|of| is_right(chart, *of) == side);
        let below: Vec<_> = below.take_while(|of| *of != series).collect();
        let ends = |at: usize| {
            let own = value(chart, series, at).unwrap_or(0.);
            let ground: f64 = below
                .iter()
                .filter_map(|series| value(chart, *series, at))
                .sum();
            Some((ground, ground + own))
        };
        places.map(ends).collect()
    }

    fn across(&self, series: usize, at: usize) -> Option<f64> {
        let across = &self.chart.series[series].across;
        match across.is_empty() {
            true => Some(at as f64 + 1.),
            false => geometry::number(across.get(at).copied().flatten()),
        }
    }

    /// An axis that starts and ends where somebody said, or at round values.
    fn axis(
        &self,
        span: (f64, f64),
        look: &AxisLook,
        format: &str,
        most: f32,
        room: f32,
        width: Measured,
    ) -> Axis {
        let format = look.format.as_deref().unwrap_or(format);
        let (mut lo, mut hi) = (look.least.unwrap_or(span.0), look.most.unwrap_or(span.1));
        if lo >= hi {
            (lo, hi) = match (look.least, look.most) {
                (Some(lo), None) => (lo, lo + lo.abs().max(1.)),
                (None, Some(hi)) => (hi - hi.abs().max(1.), hi),
                _ => (lo, hi),
            };
        }
        let mut axis = geometry::axis(
            (lo, hi),
            most.clamp(2., 8.) as usize,
            &|value| self.chart.writer.write(value, format),
            &mut |text| width(text) <= room,
        );
        axis.lo = look.least.unwrap_or(axis.lo);
        axis.hi = look.most.unwrap_or(axis.hi);
        let slack = (axis.hi - axis.lo) * 1e-9;
        let (lo, hi) = (axis.lo - slack, axis.hi + slack);
        axis.ticks.retain(|(value, _)| (lo..=hi).contains(value));
        axis
    }

    /// The least and the greatest value on one side.
    fn span(&self, blocks: &[Block], side: bool) -> Option<(f64, f64)> {
        let chart = self.chart;
        let own = blocks.iter().filter(|block| block.is_right == side);
        let mut values: Vec<f64> = own.flat_map(|block| [block.from, block.to]).collect();
        let mut from_zero = !values.is_empty();
        let rest = self.rest.iter().filter(|_| !side);
        for series in self.kept.iter().chain(rest).copied() {
            let mark = mark_of(chart, series);
            if mark == SeriesMark::Column || is_right(chart, series) != side {
                continue;
            }
            from_zero |= mark == SeriesMark::Area;
            values.extend(self.curve(series).into_iter().flatten().map(|ends| ends.1));
        }
        geometry::span(values, from_zero)
    }

    /// The number format of the first series on a side.
    fn format_of(&self, side: bool) -> &str {
        if self.chart.kind.is_shares() && !side {
            return SHARE;
        }
        let mut own = self.kept.iter();
        let first = own.find(|series| is_right(self.chart, **series) == side);
        &self.chart.series[*first.unwrap_or(&self.kept[0])].format
    }

    /// Finds the room for the plot. What one side takes decides what the other
    /// one has, so it looks again with what it found.
    fn frame(&self, size: (f32, f32), blocks: &[Block], measure: Measure) -> Frame {
        let (chart, zoom) = (self.chart, self.zoom);
        let look = &chart.look;
        let z = |size: f32| size * zoom;
        let (w, h) = size;
        let len = len(chart).max(1);
        let is_scatter = chart.kind == Kind::Scatter;
        let has_left = self.kept.iter().any(|series| !is_right(chart, *series));
        // Without any on the left, the right one is as the left one would be.
        let left_span = self.span(blocks, false).unwrap_or((0., 0.));
        let right_span = self.span(blocks, true);
        let mut width = |label: &str| measure(label, z(TEXT));
        // More labels than this say nothing new about how wide they are.
        let some = (0..len).step_by(len.div_ceil(200));
        let widest = some.map(|at| width(label(chart, at))).fold(0., f32::max);
        // More numbers than this never fit.
        let mut numbers = Some(self.numbers(blocks)).filter(|numbers| numbers.len() < 200);
        let is_said = |series: &usize| chart.series[*series].look.numbers == Some(true);
        let is_said = self.kept.iter().any(is_said);
        if numbers.is_none() && is_said {
            numbers = Some(self.numbers(blocks));
        }
        let sizes = numbers.iter().flatten().map(|number| width(&number.text));
        let sizes: Vec<_> = sizes.collect();
        let widest_number = numbers.iter().flatten().zip(&sizes);
        let widest_number = widest_number.filter(|(number, _)| number.inside.is_none());
        let widest_number = widest_number.map(|(_, size)| *size).fold(0., f32::max);

        let is_sideways = chart.kind.is_sideways();
        let mut frame = Frame {
            is_sideways,
            ..Frame::default()
        };
        let across_span = is_scatter.then(|| {
            let all = self.kept.iter();
            let all = all.flat_map(|series| (0..len).filter_map(|at| self.across(*series, at)));
            geometry::span(all, false).unwrap_or((0., 0.))
        });
        let across_format = &chart.series[self.kept[0]].across_format;
        // What the numbers need past the ends of the axis.
        let (mut low, mut high) = (0f32, 0f32);
        let mut has_numbers = false;
        let title = if look.x.title.is_some() {
            z(LINE + 2.)
        } else {
            0.
        };
        for _ in 0..3 {
            let has_unit = |axis: &Axis| axis.unit != Unit::One;
            let has_words = has_unit(&frame.axis)
                || frame.right_axis.as_ref().is_some_and(has_unit)
                || look.y.title.is_some()
                || look.right.title.is_some() && right_span.is_some()
                || is_sideways && look.x.title.is_some();
            let above = if has_words { z(LINE + 4.) } else { 0. };
            let (left, top, right, bottom);
            if is_sideways {
                frame.label_width = widest.min(w * 0.3);
                // Half of the last number of the axis stands past its end.
                let ticks = frame.axis.ticks.iter();
                let ticks = ticks.map(|(_, text)| width(text) / 2.);
                let half = ticks.fold(z(20.), f32::max).ceil();
                left = (frame.label_width + z(8.) + low).max(half);
                right = (w - high.max(half)).max(left + 1.);
                (top, bottom) = (above, h - z(LINE + 4.));
                let most = (right - left) / z(80.);
                let format = self.format_of(false);
                frame.axis = self.axis(left_span, &look.y, format, most, z(64.), &mut width);
            } else {
                let lines = match is_scatter {
                    true => 1,
                    false if widest > 0. => frame.labels.lines,
                    false => 0,
                };
                bottom = h - z(LINE * lines as f32 + 4.) - low - title;
                top = above + high.max(z(6.));
                let (most, room) = ((bottom - top) / z(36.), z(64.).min(w * 0.25));
                let format = self.format_of(false);
                frame.axis = self.axis(left_span, &look.y, format, most, room, &mut width);
                frame.right_axis = right_span.map(|span| {
                    let format = self.format_of(true);
                    self.axis(span, &look.right, format, most, room, &mut width)
                });
                let mut widest = |axis: &Axis| {
                    let ticks = axis.ticks.iter().map(|(_, text)| width(text));
                    ticks.fold(0., f32::max) + z(8.)
                };
                left = if has_left { widest(&frame.axis) } else { 0. };
                let beside = frame.right_axis.as_ref().map_or(0., &mut widest);
                // Half of the last number from left to right stands past the end.
                let half = match &frame.across {
                    Some(axis) => axis.ticks.last().map_or(0., |(_, text)| width(text) / 2.),
                    None => 0.,
                };
                right = (w - beside.max(half)).max(left + 1.);
                frame.across = across_span.map(|span| {
                    let most = (right - left) / z(80.);
                    self.axis(span, &look.x, across_format, most, z(64.), &mut width)
                });
            }
            let bottom = bottom.max(top + 1.);
            (frame.left, frame.top, frame.right, frame.bottom) = (left, top, right, bottom);
            let along = if is_sideways {
                bottom - top
            } else {
                right - left
            };
            frame.slot = along / len as f32;
            has_numbers = if is_sideways {
                frame.slot >= z(ROW) && widest_number < w * 0.25
            } else {
                frame.labels = geometry::labels(widest, frame.slot, z(8.), z(READABLE));
                widest_number <= frame.slot - z(4.)
            };
            has_numbers |= is_said;
            if !has_numbers {
                (low, high) = (0., 0.);
                continue;
            }
            let all = numbers.iter().flatten().zip(&sizes);
            for (number, size) in all.filter(|(number, _)| number.inside.is_none()) {
                let at = frame.inside(number.value, number.is_right);
                let (first, last) = if is_sideways {
                    (left, right)
                } else {
                    (top, bottom)
                };
                let needs = if is_sideways {
                    size + z(13.)
                } else {
                    z(LINE + 2.)
                };
                // Down the screen is up the axis.
                let to_start = needs - (at - first);
                let to_end = needs - (last - at);
                if number.is_below {
                    low = low.max(if is_sideways { to_start } else { to_end });
                } else {
                    high = high.max(if is_sideways { to_end } else { to_start });
                }
            }
        }
        frame.numbers = numbers.filter(|_| has_numbers).unwrap_or_default();
        frame
    }

    pub fn scene(&self, size: (f32, f32), measure: Measure) -> Scene {
        if self.chart.kind == Kind::Timeline {
            return self.timeline(size, measure);
        }
        let blocks = self.blocks();
        let mut scene = Scene {
            frame: self.frame(size, &blocks, measure),
            ..Scene::default()
        };
        self.add_axis(&mut scene, size, measure);
        self.add_labels(&mut scene, size, measure);
        self.add_blocks(&mut scene, &blocks);
        self.add_lines(&mut scene);
        self.add_numbers(&mut scene, measure);
        scene
    }

    fn text(&self, text: impl Into<String>, at: Dot, color: Color, align: SheetAlign) -> Text {
        Text {
            text: text.into(),
            at,
            size: TEXT * self.zoom,
            bold: false,
            color,
            align,
        }
    }

    fn unit(&self, unit: Unit) -> Option<String> {
        let word = match unit {
            Unit::One => return None,
            Unit::Thousand => ChartWord::Thousands,
            Unit::Million => ChartWord::Millions,
            Unit::Billion => ChartWord::Billions,
            Unit::Trillion => ChartWord::Trillions,
        };
        Some((self.chart.writer.word)(word))
    }

    fn add_axis(&self, scene: &mut Scene, size: (f32, f32), measure: Measure) {
        let (frame, colors, look) = (&scene.frame, self.colors, &self.chart.look);
        let z = |size: f32| size * self.zoom;
        let has_left = self
            .kept
            .iter()
            .any(|series| !is_right(self.chart, *series));
        let length = if frame.is_sideways {
            frame.right - frame.left
        } else {
            frame.bottom - frame.top
        };
        let sides = [
            (Some(&frame.axis), false),
            (frame.right_axis.as_ref(), true),
        ];
        for (axis, side) in sides {
            let Some(axis) = axis.filter(|_| side || has_left) else {
                continue;
            };
            let ticks = &axis.ticks;
            let needs = if frame.is_sideways {
                let widths = ticks.iter().map(|(_, text)| measure(text, z(TEXT)) + z(8.));
                widths.fold(0., f32::max)
            } else {
                z(TEXT + 1.)
            };
            let apart = length / ticks.len().saturating_sub(1).max(1) as f32;
            let every = (needs / apart).ceil().max(1.) as usize;
            // The lines are those of one axis, or they would say nothing.
            let has_lines = !side || !has_left;
            for (index, (value, tick)) in ticks.iter().enumerate() {
                let at = frame.place(*value, side);
                if !has_lines {
                } else if *value == 0. {
                    scene.zero = Some(at);
                } else {
                    scene.grid.push(at);
                }
                if index % every != 0 {
                    continue;
                }
                let (at, align) = match (frame.is_sideways, side) {
                    (true, _) => ((at, frame.bottom + z(5.)), SheetAlign::Center),
                    (_, false) => {
                        let at = (frame.left - z(8.), at - z(TEXT / 2.));
                        (at, SheetAlign::Right)
                    }
                    (_, true) => {
                        let at = (frame.right + z(8.), at - z(TEXT / 2.));
                        (at, SheetAlign::Left)
                    }
                };
                scene.texts.push(self.text(tick, at, colors.muted, align));
            }
            let title = if side {
                &look.right.title
            } else {
                &look.y.title
            };
            let words = match (title.clone(), self.unit(axis.unit)) {
                (Some(title), Some(unit)) => format!("{title} ({})", first_small(&unit)),
                (title, unit) => match title.or(unit) {
                    Some(words) => words,
                    None => continue,
                },
            };
            let room = size.0
                * if scene.frame.right_axis.is_some() {
                    0.48
                } else {
                    1.
                };
            let words = cut(&words, z(TEXT), room, measure);
            let (at, align) = match (frame.is_sideways, side) {
                (_, true) => (size.0, SheetAlign::Right),
                (true, _) => (frame.left, SheetAlign::Left),
                _ => (0., SheetAlign::Left),
            };
            scene
                .texts
                .push(self.text(words, (at, 0.), colors.muted, align));
        }
    }

    fn add_labels(&self, scene: &mut Scene, size: (f32, f32), measure: Measure) {
        let (frame, chart) = (&scene.frame, self.chart);
        let (width, height) = size;
        let z = |size: f32| size * self.zoom;
        let size = z(TEXT);
        let title = chart.look.x.title.as_ref();
        if frame.is_sideways {
            if let Some(title) = title {
                let title = cut(title, size, frame.left, measure);
                let text = self.text(title, (0., 0.), self.colors.muted, SheetAlign::Left);
                scene.texts.push(text);
            }
            let every = (z(ROW) / frame.slot).ceil().max(1.) as usize;
            for at in (0..len(chart)).step_by(every) {
                let label = label(chart, at);
                let label = cut(label, size, frame.label_width, measure);
                let place = (frame.label_width, frame.middle(at) - z(TEXT / 2.));
                let text = self.text(label, place, self.colors.ink, SheetAlign::Right);
                scene.texts.push(text);
            }
            return;
        }
        let mut below = height;
        if let Some(title) = title {
            let title = cut(title, size, width, measure);
            let place = ((frame.left + frame.right) / 2., height - z(LINE));
            let text = self.text(title, place, self.colors.muted, SheetAlign::Center);
            scene.texts.push(text);
            below -= z(LINE + 2.);
        }
        if let Some(axis) = &frame.across {
            for (value, tick) in &axis.ticks {
                let x = frame.left + (frame.right - frame.left) * part_of(axis, *value);
                let place = (x, below - z(LINE - 1.));
                let text = self.text(tick, place, self.colors.muted, SheetAlign::Center);
                scene.texts.push(text);
            }
            return;
        }
        let labels = frame.labels;
        // Under the numbers of what goes below the axis.
        let first = below - z(LINE * labels.lines as f32 - 1.);
        for at in (0..len(chart)).step_by(labels.every) {
            let label = label(chart, at);
            let halves = geometry::halves(label, |part| measure(part, size) <= labels.width);
            let parts = match halves.filter(|_| labels.lines > 1) {
                Some((one, two)) => vec![one, two],
                None => vec![label],
            };
            for (line, part) in parts.iter().enumerate() {
                let part = cut(part, size, labels.width, measure);
                let half = measure(&part, size) / 2.;
                let x = frame.middle(at).max(half);
                if x + half <= width + 0.5 {
                    let place = (x, first + z(LINE) * line as f32);
                    let text = self.text(part, place, self.colors.ink, SheetAlign::Center);
                    scene.texts.push(text);
                }
            }
        }
    }

    /// How thick each of those beside one another is, and from one to the next.
    fn thickness(&self, frame: &Frame) -> (f32, f32) {
        let z = |size: f32| size * self.zoom;
        let lanes = self.lanes();
        let (share, thickest) = match (frame.is_sideways, lanes) {
            (true, 1) => (0.68, z(22.)),
            (true, _) => (0.78, z(16.)),
            (false, 1) => (0.64, z(44.)),
            (false, _) => (0.76, z(26.)),
        };
        let lanes = lanes as f32;
        let gap = if frame.slot * share / lanes > z(5.) {
            z(1.5)
        } else {
            0.
        };
        let thick = (frame.slot * share - gap * (lanes - 1.)) / lanes;
        let thick = thick.min(thickest).max(0.5);
        (thick, thick + gap)
    }

    /// The near side of one of those beside one another.
    fn lane(&self, frame: &Frame, at: usize, lane: usize) -> f32 {
        let (thick, step) = self.thickness(frame);
        let group = thick + step * (self.lanes() - 1) as f32;
        frame.middle(at) - group / 2. + lane as f32 * step
    }

    fn add_blocks(&self, scene: &mut Scene, blocks: &[Block]) {
        let frame = &scene.frame;
        let z = |size: f32| size * self.zoom;
        let (thick, _) = self.thickness(frame);
        // On whole points of a sharp screen.
        let sharp = |at: f32| (at * 2.).round() / 2.;
        for block in blocks {
            let near = sharp(self.lane(frame, block.at, block.lane));
            let far = near + sharp(thick).max(0.5);
            let place = |value: f64| sharp(frame.inside(value, block.is_right));
            let (mut from, mut to) = (place(block.from), place(block.to));
            let way = match (block.to < block.from) == frame.is_sideways {
                true => -1.,
                false => 1.,
            };
            if block.from != block.to && (to - from).abs() < 1. {
                // Little is still something.
                to = from + way;
            }
            if self.chart.kind.is_stacked() && block.from != 0. && (to - from).abs() > z(3.) {
                // Some paper between the parts.
                from += z(1.) * way;
            }
            let mut radius = z(3.).min(thick / 3.).min((to - from).abs());
            if !block.is_last {
                radius = 0.;
            }
            let ends = |is_here: bool| if is_here { radius } else { 0. };
            let (start, end) = (from.min(to), from.max(to));
            let (starts, stops) = (ends(way < 0.), ends(way > 0.));
            let (rect, corners) = if frame.is_sideways {
                (
                    between((start, near), (end, far)),
                    [starts, stops, stops, starts],
                )
            } else {
                (
                    between((near, start), (far, end)),
                    [starts, starts, stops, stops],
                )
            };
            let Some(color) = block.color else { continue };
            scene.spots.extend(block.series.map(|series| Spot {
                at: block.at,
                series,
                rect,
            }));
            scene.blocks.push(Bar {
                rect,
                corners,
                color,
            });
            let own = block
                .series
                .and_then(|of| Some((of, self.chart.series[of].look.line??)));
            if let Some((series, line)) = own {
                let accent = self.colors.accent.unwrap_or(ACCENT);
                let width = line.style.width() * 4. / 3. * self.zoom;
                let (left, top) = (rect.left, rect.top);
                let (right, bottom) = (left + rect.width, top + rect.height);
                let around = vec![
                    (left, top),
                    (right, top),
                    (right, bottom),
                    (left, bottom),
                    (left, top),
                ];
                scene.lines.push(Drawn {
                    series,
                    color: line.color.map_or(self.colors.ink, |own| own.with(accent)),
                    width,
                    points: Vec::new(),
                    parts: match line.style.pattern.lengths(width) {
                        Some([on, off]) => dashed(&around, on, off),
                        None => vec![around],
                    },
                });
            }
        }
        if self.chart.kind == Kind::Waterfall {
            // From the end of one to where the next one goes on.
            for (drawn, blocks) in scene.blocks.windows(2).zip(blocks.windows(2)) {
                let y = sharp(frame.inside(blocks[0].to, false));
                let from = drawn[0].rect.left + drawn[0].rect.width;
                let link = between((from, y - 0.5), (drawn[1].rect.left, y + 0.5));
                scene.links.push(link);
            }
        }
    }

    fn add_numbers(&self, scene: &mut Scene, measure: Measure) {
        let z = |size: f32| size * self.zoom;
        let mut numbers = std::mem::take(&mut scene.frame.numbers);
        let is_free = |scene: &Scene, room: &Rect| !scene.clear.iter().any(|of| is_over(of, room));
        let (thick, _) = self.thickness(&scene.frame);
        // The sums first: they say the most.
        numbers.sort_by_key(|number| number.inside.is_some());
        for number in numbers {
            let frame = &scene.frame;
            let end = frame.inside(number.value, number.is_right);
            let middle = self.lane(frame, number.at, number.lane) + thick / 2.;
            let width = measure(&number.text, z(TEXT));
            if let Some((from, to, color)) = number.inside {
                let from = frame.inside(from, number.is_right);
                let to = frame.inside(to, number.is_right);
                let (along, at) = ((to - from).abs(), (from + to) / 2.);
                let ((across, down), needs) = match frame.is_sideways {
                    true => ((at, middle), (width + z(4.), z(TEXT))),
                    false => ((middle, at), (z(TEXT + 2.), width)),
                };
                if along >= needs.0 && thick >= needs.1 - z(6.) {
                    let place = (across, down - z(TEXT / 2.));
                    let text = self.text(number.text, place, text_on(color), SheetAlign::Center);
                    scene.texts.push(text);
                }
                continue;
            }
            let beside = if number.is_below {
                -width - z(5.)
            } else {
                z(5.)
            };
            let over = if number.is_below {
                z(4.)
            } else {
                -z(TEXT + 5.)
            };
            let corner = if frame.is_sideways {
                (end + beside, middle - z(TEXT / 2.))
            } else {
                (middle - width / 2., end + over)
            };
            // No line of the grid goes through it.
            let (x, y) = corner;
            let room = between(
                (x - z(4.), y - z(1.)),
                (x + width + z(4.), y + z(TEXT + 1.)),
            );
            if self.lanes() > 1 && !is_free(scene, &room) {
                continue;
            }
            scene.clear.push(room);
            let text = self.text(number.text, corner, self.colors.ink, SheetAlign::Left);
            scene.texts.push(text);
        }
        // Over the points of a line there is only place for some.
        for index in 0..scene.lines.len() {
            let line = &scene.lines[index];
            let (series, points) = (line.series, line.points.clone());
            if self.chart.series[series].look.numbers != Some(true) {
                continue;
            }
            for (at, point) in points.into_iter().enumerate() {
                let (Some((x, y)), Some(value)) = (point, value(self.chart, series, at)) else {
                    continue;
                };
                let text = format(self.chart, series, value);
                let width = measure(&text, z(TEXT));
                let corner = (x - width / 2., (y - z(TEXT + 7.)).max(0.));
                let end = (x + width / 2., corner.1 + z(TEXT + 1.));
                let room = between(corner, end);
                if is_free(scene, &room) {
                    scene.clear.push(room);
                    let text = self.text(text, corner, self.colors.ink, SheetAlign::Left);
                    scene.texts.push(text);
                }
            }
        }
    }

    /// Those without a colour go under the others, and areas under lines.
    fn add_lines(&self, scene: &mut Scene) {
        let (frame, chart, colors) = (&scene.frame, self.chart, self.colors);
        let plot = frame.plot();
        let is_scatter = chart.kind == Kind::Scatter;
        let rest = self.rest.iter().map(|series| (*series, None));
        let areas = self.of_mark(SeriesMark::Area);
        let lines = self.of_mark(SeriesMark::Line);
        let kept = areas.chain(lines).map(|(place, of)| (of, Some(place)));
        let half = 4. * self.zoom;
        for (series, place) in rest.chain(kept) {
            let mark = mark_of(chart, series);
            if mark == SeriesMark::Column {
                continue;
            }
            let look = &chart.series[series].look;
            let side = is_right(chart, series);
            let color = match place {
                Some(place) => color_of(chart, series, place, &colors),
                None => Some(colors.other()),
            };
            let curve = self.curve(series);
            let x = |at: usize| match &frame.across {
                Some(axis) => {
                    let part = part_of(axis, self.across(series, at)?);
                    Some(frame.left + (frame.right - frame.left) * part)
                }
                None => Some(frame.middle(at)),
            };
            let points = curve.iter().enumerate().map(|(at, ends)| {
                let (_, value) = (*ends)?;
                Some((x(at)?, frame.place(value, side)))
            });
            let points: Vec<_> = points.collect();
            let is_in = |(x, y): Dot| {
                (plot.left - 1. ..=plot.left + plot.width + 1.).contains(&x)
                    && (plot.top - 1. ..=plot.top + plot.height + 1.).contains(&y)
            };
            // As large as a point is seen.
            let spots = points.iter().enumerate().filter_map(|(at, point)| {
                let (x, y) = (*point).filter(|point| is_in(*point))?;
                let rect = between((x - half, y - half), (x + half, y + half));
                Some(Spot { at, series, rect })
            });
            if color.is_some() {
                scene.spots.extend(spots);
            }
            let parts = points.split(Option::is_none);
            let parts = parts.map(|part| part.iter().flatten().copied().collect());
            let parts: Vec<Dots> = parts.filter(|part: &Dots| !part.is_empty()).collect();
            let Some(color) = color else { continue };
            let is_area = mark == SeriesMark::Area;
            let is_tinted = chart.kind == Kind::Line
                && chart.series.len() == 1
                && frame.axis.lo <= 0.
                && frame.axis.hi >= 0.;
            if is_area || is_tinted {
                let mut at = 0;
                for part in points.split(Option::is_none) {
                    let ground = part.iter().enumerate().rev().filter_map(|(index, point)| {
                        let (ground, _) = curve[at + index]?;
                        Some(((*point)?.0, frame.inside(ground, side)))
                    });
                    let top = part.iter().flatten();
                    let top = top.map(|(x, y)| (*x, y.clamp(plot.top, frame.bottom)));
                    let around: Dots = top.chain(ground).collect();
                    if around.len() > 2 {
                        scene.areas.push(Filled {
                            color,
                            opacity: match (is_area, chart.kind.is_stacked()) {
                                (false, _) => 0.1,
                                (_, true) => 0.85,
                                _ => 0.35,
                            },
                            around,
                        });
                    }
                    at += part.len() + 1;
                }
            }
            let own = look.line.flatten();
            let is_line = match look.line {
                Some(line) => line.is_some(),
                None => !is_scatter || look.is_joined,
            };
            let width = match own {
                Some(line) => line.style.width() * 4. / 3.,
                None if place.is_none() => 1.25,
                None if is_area => 1.5,
                None => 2.,
            };
            let width = width * self.zoom;
            let mut drawn = Drawn {
                series,
                color,
                width,
                parts: Vec::new(),
                points: points.clone(),
            };
            if is_line {
                for part in &parts {
                    if part.len() < 2 {
                        continue;
                    }
                    let part = match look.is_smooth {
                        true => smooth(part),
                        false => part.clone(),
                    };
                    for part in clipped(&part, plot) {
                        let pattern = own.map_or(Pattern::Solid, |line| line.style.pattern);
                        match pattern.lengths(width) {
                            Some([on, off]) if part.len() > 1 => {
                                drawn.parts.extend(dashed(&part, on, off));
                            }
                            _ => drawn.parts.push(part),
                        }
                    }
                }
            }
            let shows_points = look.points.unwrap_or(is_scatter);
            let alone = parts.iter().filter(|part| part.len() == 1).flatten();
            let seen: Vec<_> = match shows_points {
                true => points.iter().flatten().collect(),
                false => alone.collect(),
            };
            let size = if shows_points {
                (width * 3.).max(6. * self.zoom)
            } else {
                width * 3.
            };
            let seen = seen.into_iter().filter(|point| is_in(**point));
            scene.points.extend(seen.map(|at| Point {
                at: *at,
                size,
                color,
            }));
            scene.lines.push(drawn);
            if look.has_trend {
                let places = curve.iter().enumerate().filter_map(|(at, ends)| {
                    let across = match is_scatter {
                        true => self.across(series, at)?,
                        false => at as f64,
                    };
                    Some((across, (*ends)?.1))
                });
                let places: Vec<_> = places.collect();
                if let Some(ends) = geometry::trend(&places) {
                    let ends = ends.map(|(across, value)| {
                        let x = match &frame.across {
                            Some(axis) => {
                                frame.left + (frame.right - frame.left) * part_of(axis, across)
                            }
                            None => frame.middle(across as usize),
                        };
                        (x, frame.place(value, side))
                    });
                    let width = 1.25 * self.zoom;
                    let parts = clipped(&ends, plot);
                    let parts = parts
                        .iter()
                        .flat_map(|part| dashed(part, width * 4., width * 3.));
                    scene.lines.push(Drawn {
                        series,
                        color,
                        width,
                        points: Vec::new(),
                        parts: parts.collect(),
                    });
                }
            }
        }
    }
}

/// As it goes on after other words.
fn first_small(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|first| first.to_lowercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

#[cfg(test)]
mod tests {
    use folio_format::{ChartLook, ChartSeries, ChartWriter, SeriesLook};

    use super::{super::series, *};

    /// Whatever the numbers and the room, everything has a place in the plot.
    #[test]
    fn every_mark_has_a_place() {
        let all = |values: &[f64]| values.iter().copied().map(Some).collect::<Vec<_>>();
        let data: Vec<Vec<Vec<Option<f64>>>> = vec![
            vec![all(&[5.])],
            vec![all(&[0., 0., 0.])],
            vec![all(&[3., -7., 0., 12.])],
            vec![vec![Some(f64::NAN), Some(2.), None, Some(f64::INFINITY)]],
            vec![all(&[1e250, -3e299, 1e299]), all(&[1e299, 2.])],
            vec![all(&[1e-280, 3e-290]), vec![], all(&[-1e-300])],
            vec![all(&[1e15, 1e15 + 1.])],
            (0..12).map(|at| all(&[f64::from(at), -2., 7.])).collect(),
        ];
        let colors = Colors {
            ink: [0; 3],
            muted: [90; 3],
            border: [200; 3],
            paper: [255; 3],
            is_dark: false,
            accent: None,
        };
        for values in data {
            for kind in Kind::ALL
                .into_iter()
                .filter(|kind| kind.has_axes() || *kind == Kind::Timeline)
            {
                let all = values.iter().enumerate().map(|(at, values)| ChartSeries {
                    name: "Sales".into(),
                    values: values.clone(),
                    // One on the right in each second chart, with everything that can be said.
                    look: match at == 1 && kind.mixes() {
                        true => SeriesLook {
                            is_right: true,
                            is_smooth: true,
                            has_trend: true,
                            numbers: Some(true),
                            mark: Some(SeriesMark::Area),
                            ..Default::default()
                        },
                        false => SeriesLook::default(),
                    },
                    ..Default::default()
                });
                let chart = Chart {
                    kind,
                    title: None,
                    labels: vec!["A rather long name".into(), "".into()],
                    series: all.collect(),
                    look: ChartLook {
                        x: AxisLook {
                            title: Some("Month".into()),
                            ..Default::default()
                        },
                        y: AxisLook {
                            most: Some(5.),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    today: Some(2.),
                    writer: ChartWriter {
                        number: |value, _, _| format!("{value:.0}"),
                        numbers: Default::default(),
                        word: |word| format!("{word:?}"),
                    },
                };
                let (kept, rest) = series(&chart);
                for (w, h) in [(700., 260.), (90., 60.), (3., 3.), (0., 0.)] {
                    let drawing = Drawing {
                        chart: &chart,
                        kept: kept.clone(),
                        rest: rest.clone(),
                        zoom: 1.,
                        colors,
                    };
                    let mut measure = |text: &str, size: f32| text.len() as f32 * size * 0.5;
                    let scene = drawing.scene((w, h), &mut measure);
                    let near = |at: f32, first: f32, last: f32| {
                        let is_near = (first - 2. ..=last + 2.).contains(&at);
                        assert!(is_near, "{at} of {first} to {last}: {kind:?} {values:?}");
                    };
                    let frame = &scene.frame;
                    for Rect {
                        left,
                        top,
                        width,
                        height,
                    } in scene.blocks.iter().map(|block| block.rect)
                    {
                        near(left, frame.left, frame.right);
                        near(left + width, frame.left, frame.right);
                        near(top, frame.top, frame.bottom);
                        near(top + height, frame.top, frame.bottom);
                    }
                    let areas = scene.areas.iter().flat_map(|area| area.around.clone());
                    let lines = scene.lines.iter().flat_map(|line| line.parts.concat());
                    for (x, y) in lines.chain(areas) {
                        near(x, frame.left, frame.right);
                        near(y, frame.top, frame.bottom);
                    }
                    let finite = |text: &Text| (text.at.0 + text.at.1).is_finite();
                    assert!(scene.texts.iter().all(finite));
                }
            }
        }
    }
}
