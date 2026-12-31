//! Where something is that lies on the cells of a grid, in pixels, and which cells it is on when
//! it is taken to another place.

use std::cmp::Reverse;

use sheet_format::{Attribute, Cells, ChartKind, Look, MAX_COLUMNS, MAX_ROWS, set_place};
use slide_format::{Kind, Thing};

use crate::{Axis, Book, Id, OnCells, Run, ShownKind, screen::Line};

/// How near the edge of a cell something goes to it, in pixels.
pub const SNAP: f64 = 6.;

pub type Point = (f64, f64);

/// How wide a column of a grid is that says nothing, and how high a row.
pub const COLUMN: f64 = 90.;
pub const ROW: f64 = 25.;
/// The most that a column takes by itself.
pub const WIDEST: f64 = 260.;
/// How many columns are measured.
pub const MOST_FITTED: u32 = 200;

/// How large a chart is that says nothing, how far the charts of a section are from each other, and
/// how wide all of them are.
const CHART: [f64; 2] = [480., 288.];
/// A big number says no more in a large one. Four of them stand side by side.
const NUMBER: [f64; 2] = [232., 120.];
pub const BETWEEN: f64 = 16.;
pub const CHARTS: f64 = 2. * CHART[0] + BETWEEN;

/// How large a chart is that says nothing.
pub fn usual_size(chart: &Thing) -> [f64; 2] {
    let show = chart.attributes.get("show").and_then(ChartKind::from_name);
    match show {
        Some(ChartKind::Number) => NUMBER,
        _ => CHART,
    }
}

/// Gives the charts of a section their places: side by side, and the next ones below.
pub(crate) fn beside(charts: &mut [Thing]) {
    let (mut left, mut top, mut height) = (0., 0., 0_f64);
    for chart in charts {
        let usual = usual_size(chart);
        let size = |name, usual| chart.attributes.pixels(name).unwrap_or(usual);
        let (width, own) = (size("width", usual[0]), size("height", usual[1]));
        if left > 0. && left + width > CHARTS {
            (left, top, height) = (0., top + height + BETWEEN, 0.);
        }
        let said = chart.attributes.get("show").is_some();
        for (name, value) in [
            ("at", "A1".to_owned()),
            ("inset", format!("{left},{top},0,0")),
            ("width", width.to_string()),
            ("height", own.to_string()),
        ] {
            chart.attributes.set(name, Some(&value));
        }
        chart.attributes.remove("turn");
        if !said {
            chart.attributes.set("show", Some("column"));
        }
        (left, height) = (left + width + BETWEEN, height.max(own));
    }
}

/// The charts of a section where they stand when some of them have another width and height.
pub fn resized(charts: &[OnCells], sizes: &[(i32, [f64; 2])]) -> Vec<OnCells> {
    let mut things: Vec<_> = charts.iter().map(|on| on.thing.clone()).collect();
    for (on, thing) in charts.iter().zip(&mut things) {
        if let Some((_, [width, height])) = sizes.iter().find(|(key, _)| *key == on.key) {
            thing.attributes.set("width", Some(&width.to_string()));
            thing.attributes.set("height", Some(&height.to_string()));
        }
    }
    beside(&mut things);
    let with = |(on, thing): (&OnCells, Thing)| OnCells {
        thing,
        ..on.clone()
    };
    charts.iter().zip(things).map(with).collect()
}

/// Both directions of a grid.
#[derive(Clone, Copy, Debug)]
pub struct Axes<'a> {
    pub columns: &'a Axis,
    pub rows: &'a Axis,
}

impl Book {
    /// What a column needs that nobody gave a width, where there is no window to measure it in:
    /// room for its numbers and dates, and in a table for its texts too. It can be less than what
    /// is usual. `measure` says how wide a text of a size is, bold or not.
    pub fn fitting_width(
        &self,
        id: Id,
        column: u32,
        measure: &mut dyn FnMut(&str, f32, bool) -> f32,
    ) -> f64 {
        const FIRST: u32 = 200;
        /// White space at the sides of a cell, with its line.
        const AROUND: f64 = 14.;
        let Ok(section) = self.section(id) else {
            return 0.;
        };
        let is_grid = section.grid().is_some();
        let has_format = |look: &Look| {
            let own = look.get(Attribute::Format);
            look.kind().format(true, None).is_some() || own.is_some_and(|own| own != "none")
        };
        let texts = (1..=section.size().0.min(FIRST)).filter_map(|row| {
            let shown = self.shown(id, row, column);
            let look = self.look_of_style(shown.style);
            let counts = match shown.kind {
                ShownKind::Number => has_format(&look),
                _ => !is_grid,
            };
            let is_bold = look.has(Attribute::Bold) || !is_grid && row == 1;
            let size = look.number(Attribute::Size).unwrap_or(11.) / 11. * 13.;
            (counts && !shown.text.is_empty()).then_some((shown.text, size as f32, is_bold))
        });
        let mut texts: Vec<_> = texts.collect();
        // The widest is among the longest, so not all need measuring.
        texts.sort_by_key(|(text, ..)| Reverse(text.chars().count()));
        let widths = texts
            .iter()
            .take(4)
            .map(|(text, size, is_bold)| f64::from(measure(text, *size, *is_bold)) + AROUND);
        widths.fold(0., f64::max).min(WIDEST).ceil()
    }

    /// The columns and the rows of a grid, as far as the text says how large they are: on the
    /// screen those that say nothing are as large as what is in them.
    pub fn axes(&self, id: Id) -> [Axis; 2] {
        let of = |lines: Vec<Line>, usual: f64, most: u32| {
            let runs = lines.into_iter().map(|line| Run {
                first: line.first,
                last: line.last,
                size: match line.hidden {
                    true => 0.,
                    false => line.size.unwrap_or(usual),
                },
            });
            Axis::new(most, usual, runs)
        };
        [
            of(self.column_lines(id), COLUMN, MAX_COLUMNS),
            of(self.row_lines(id), ROW, MAX_ROWS),
        ]
    }
}

/// A place in pixels on the screen, from the corner of the first cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lies {
    /// From its corner to the other one.
    Room(Point, Point),
    /// Where a line starts, and where it ends.
    Line(Point, Point),
}

impl Lies {
    pub fn is_line(self) -> bool {
        matches!(self, Self::Line(..))
    }

    pub fn ends(self) -> [Point; 2] {
        let (Self::Room(from, to) | Self::Line(from, to)) = self;
        [from, to]
    }

    /// The room that it takes, from its left and its top to its right and its bottom.
    pub fn room(self) -> [f64; 4] {
        let [from, to] = self.ends();
        [
            from.0.min(to.0),
            from.1.min(to.1),
            from.0.max(to.0),
            from.1.max(to.1),
        ]
    }

    pub fn moved(self, (x, y): Point) -> Self {
        let by = |at: Point| (at.0 + x, at.1 + y);
        match self {
            Self::Room(from, to) => Self::Room(by(from), by(to)),
            Self::Line(from, to) => Self::Line(by(from), by(to)),
        }
    }
}

/// Nothing if its cells are all hidden.
pub fn lies(axes: Axes, on: &OnCells, zoom: f64) -> Option<Lies> {
    let inset = on.thing.attributes.inset();
    let corner = |row, column| (axes.columns.start(column), axes.rows.start(row));
    let middle = |cells: Cells| {
        let (from, to) = (
            corner(cells.row, cells.column),
            corner(cells.last_row + 1, cells.last_column + 1),
        );
        ((from.0 + to.0) / 2., (from.1 + to.1) / 2.)
    };
    let (from, to) = (
        corner(on.at.row, on.at.column),
        corner(on.at.last_row + 1, on.at.last_column + 1),
    );
    if let Some(end) = on.to {
        return Some(match inset {
            Some([left, top, right, bottom]) => {
                let to = corner(end.row, end.column);
                Lies::Line(
                    (from.0 + left * zoom, from.1 + top * zoom),
                    (to.0 + right * zoom, to.1 + bottom * zoom),
                )
            }
            None => Lies::Line(middle(on.at), middle(end)),
        });
    }
    let [left, top, right, bottom] = inset.unwrap_or_default().map(|side| side * zoom);
    let from = (from.0 + left, from.1 + top);
    let end = |name, from: f64, to: f64| match on.thing.attributes.pixels(name) {
        Some(size) => from + size * zoom,
        None => to,
    };
    let to = (
        end("width", from.0, to.0 - right),
        end("height", from.1, to.1 - bottom),
    );
    (to.0 > from.0 && to.1 > from.1).then_some(Lies::Room(from, to))
}

/// The line at a distance and how far in it that is, in pixels without zoom. The end of one is
/// the start of the next, unless `is_end`.
fn place(axis: &Axis, distance: f64, is_end: bool, zoom: f64, most: u32) -> (u32, f64) {
    let distance = distance.max(0.);
    let reach = if is_end {
        distance - 0.5 * zoom
    } else {
        distance + 0.5 * zoom
    };
    let line = axis.reach(reach.max(0.)).clamp(1, most);
    let inside = match is_end {
        true => axis.start(line + 1) - distance,
        false => distance - axis.start(line),
    };
    (line, (inside / zoom).round().max(0.))
}

/// Puts a thing where it lies now. One that keeps its size goes on to do so.
pub fn put(axes: Axes, thing: &mut Thing, lies: Lies, zoom: f64) {
    let [from, to] = lies.ends();
    let column = |at: f64, is_end| place(axes.columns, at, is_end, zoom, MAX_COLUMNS);
    let row = |at: f64, is_end| place(axes.rows, at, is_end, zoom, MAX_ROWS);
    let ((first, left), (top_row, top)) = (column(from.0, false), row(from.1, false));
    let start = Cells::cell(top_row, first);
    let keeps_size = ["width", "height"].map(|name| thing.attributes.pixels(name).is_some());
    let inset = if thing.kind == Kind::Line {
        let ((last, right), (end, bottom)) = (column(to.0, false), row(to.1, false));
        set_place(thing, start, Some(Cells::cell(end, last)));
        Some([left, top, right, bottom])
    } else {
        let ((mut last, mut right), (mut end, mut bottom)) = (column(to.0, true), row(to.1, true));
        for (name, size) in [("width", to.0 - from.0), ("height", to.1 - from.1)] {
            if thing.attributes.has(name) {
                let size = (size / zoom).round().max(1.);
                thing.attributes.set(name, Some(&size.to_string()));
            }
        }
        if keeps_size[0] {
            (last, right) = (first, 0.);
        }
        if keeps_size[1] {
            (end, bottom) = (top_row, 0.);
        }
        let cells = Cells {
            last_row: end.max(top_row),
            last_column: last.max(first),
            ..start
        };
        set_place(thing, cells, None);
        Some([left, top, right, bottom]).filter(|inset| inset.iter().any(|side| *side > 0.))
    };
    let inset = inset.map(|inset| inset.map(|side| side.to_string()).join(","));
    match inset {
        Some(inset) => thing.attributes.set("inset", Some(&inset)),
        None => thing.attributes.remove("inset"),
    }
}

/// By how much one of these edges has to go so that it is on the edge of a cell.
fn to_edge(axis: &Axis, edges: impl IntoIterator<Item = f64>) -> f64 {
    let ways = edges.into_iter().flat_map(|edge| {
        let line = axis.reach(edge.max(0.));
        [axis.start(line) - edge, axis.start(line + 1) - edge]
    });
    let nearest = ways.min_by(|a, b| a.abs().total_cmp(&b.abs()));
    nearest.filter(|by| by.abs() <= SNAP).unwrap_or_default()
}

/// How far these edges are from those of the nearest cells, if that is near.
pub fn snap(axes: Axes, across: &[f64], down: &[f64]) -> Point {
    (
        to_edge(axes.columns, across.iter().copied()),
        to_edge(axes.rows, down.iter().copied()),
    )
}
