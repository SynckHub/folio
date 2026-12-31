//! Our cells are larger than those of Excel, so what lies on them is carried over with its cells:
//! what is in the middle of one stays in its middle.

use sheet_core::{
    Axis, Run,
    over::{COLUMN, Lies, Point, ROW},
};
use sheet_format::{MAX_COLUMNS, MAX_ROWS};

/// The pixels of a drawing: 96 for an inch.
pub const PIXEL: f64 = 9525.;

/// How wide a letter is there, and how many points a pixel has.
pub const LETTER: f64 = 7.;
pub const POINT: f64 = 0.75;
/// What says nothing there.
pub const THEIR_COLUMN: f64 = 64.;
pub const THEIR_ROW: f64 = 20.;

/// The cells of a sheet here and there, both in pixels.
pub struct Sizes {
    pub ours: [Axis; 2],
    pub theirs: [Axis; 2],
}

/// An axis from lines that can be in any order.
pub fn axis(is_rows: bool, usual: f64, lines: impl IntoIterator<Item = Run>) -> Axis {
    let most = if is_rows { MAX_ROWS } else { MAX_COLUMNS };
    let mut lines: Vec<_> = lines.into_iter().collect();
    lines.sort_by_key(|run| run.first);
    let mut next = 1;
    lines.retain(|run| {
        let is_free = run.first >= next && run.last >= run.first;
        next = if is_free { run.last + 1 } else { next };
        is_free
    });
    Axis::new(most, usual, lines)
}

pub fn ours(is_rows: bool, lines: impl IntoIterator<Item = Run>) -> Axis {
    axis(is_rows, if is_rows { ROW } else { COLUMN }, lines)
}

/// A place in the same part of the same cell.
fn carry(from: &Axis, to: &Axis, at: f64) -> f64 {
    let line = from.reach(at.max(0.));
    let size = from.size(line);
    let part = match size > 0. {
        true => (at.max(0.) - from.start(line)) / size,
        false => 0.,
    };
    to.start(line) + part.clamp(0., 1.) * to.size(line)
}

/// The line at a distance, from 0, and how far in it that is.
pub fn corner(axis: &Axis, at: f64) -> (u32, i64) {
    // What is rounded can be a hair before the line where it starts.
    let line = axis.reach(at + 0.01);
    let off = (at - axis.start(line)).max(0.) * PIXEL;
    (line - 1, off.round() as i64)
}

impl Sizes {
    pub fn to_ours(&self, (x, y): Point) -> Point {
        let [(columns, their_columns), (rows, their_rows)] = self.both();
        (carry(their_columns, columns, x), carry(their_rows, rows, y))
    }

    /// A place of ours there.
    pub fn carry(&self, place: Lies) -> Lies {
        let [(columns, their_columns), (rows, their_rows)] = self.both();
        let carry = |(x, y)| (carry(columns, their_columns, x), carry(rows, their_rows, y));
        match place {
            Lies::Room(from, to) => Lies::Room(carry(from), carry(to)),
            Lies::Line(from, to) => Lies::Line(carry(from), carry(to)),
        }
    }

    fn both(&self) -> [(&Axis, &Axis); 2] {
        [0, 1].map(|at| (&self.ours[at], &self.theirs[at]))
    }
}
