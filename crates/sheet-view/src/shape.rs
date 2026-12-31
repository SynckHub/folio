//! The size of a section on the screen, and which cell is where.
use std::{collections::BTreeSet, rc::Rc};

use gpui_kit::*;
use sheet_core::{Axis, Book, Id, Kind, Line, OnCells, Run, ShownKind, over::Axes};
use sheet_format::Cells;

use shell::{icons::regular, palette::CommandFamily};

use crate::cells::{Painter, USUAL_POINTS};

pub(crate) use sheet_core::over::{COLUMN, ROW};
use sheet_core::over::{MOST_FITTED, WIDEST};
pub(crate) const LETTERS: f64 = 22.;
/// Over the letters of a grid or the names of a table, for what adds and takes whole columns.
pub(crate) const SPACE: f64 = shell::heads::ADD as f64 * 2.;
/// The most that a column gets while its cells show their formulas.
const WIDEST_FORMULA: f64 = 420.;
const FOOT: f64 = 28.;
/// Around charts, for what one takes them by.
pub(crate) const CHART_ROOM: f64 = 6.;
/// For each depth of the groups, beside the numbers and above the letters.
pub(crate) const LEVEL: f64 = 18.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sort {
    Text,
    Grid,
    Table,
    Report,
    Charts,
    Buttons,
}

impl Sort {
    pub fn sign(self) -> (&'static str, CommandFamily) {
        match self {
            Self::Text => (regular::TEXT_T, CommandFamily::Neutral),
            Self::Grid => (regular::TABLE_SIMPLE, CommandFamily::Blue),
            Self::Table => (regular::TABLE, CommandFamily::Orange),
            Self::Report => (regular::DATA_BAR, CommandFamily::Green),
            Self::Charts => (regular::CHART, CommandFamily::Blue),
            Self::Buttons => (regular::FILTER, CommandFamily::Green),
        }
    }
}

/// Everything of a section that says where its cells are, at one zoom.
#[derive(Clone)]
pub(crate) struct Shape {
    pub id: Id,
    pub sort: Sort,
    /// The rows and columns that there are. More can be shown to write in.
    pub real: (u32, u32),
    pub columns: Axis,
    pub rows: Axis,
    /// The height of all that is above the first row: the groups, the space and the letters.
    pub letters: f64,
    /// The width of the row numbers, and the part of it that shows groups. One more than there
    /// are has room for the number that opens all.
    pub numbers: f64,
    pub levels: f64,
    zoom: f64,
    /// Rows and columns that stay in view.
    pub frozen: (u32, u32),
    pub merges: Vec<Cells>,
    pub lines: bool,
    /// The totals under a table: the column, which one, and its text.
    pub totals: Vec<(u32, String, String)>,
    /// The names of the columns of a grid over the rows that a filter is about.
    pub headings: Vec<Cells>,
    /// Those by which some rows are left out.
    pub filters: Vec<(u32, u32)>,
    pub row_groups: Vec<Line>,
    pub column_groups: Vec<Line>,
}

impl Shape {
    pub fn new(book: &Book, id: Id, painter: &Painter, window: &Window) -> Option<Self> {
        let section = book.section(id).ok()?;
        let filtered = book.rows_left_out(id);
        let zoom = f64::from(painter.zoom);
        if section.is_charts() {
            return Some(Self::of_charts(&book.things(id), id, zoom));
        }
        let real = section.size();
        // A table always has a place for the next record.
        let rows = real.0 + u32::from(section.table().is_some());
        let of_columns = book.column_lines(id);
        let of_rows = book.row_lines(id);
        let size = |line: &Line, usual: f64| match line.hidden {
            true => 0.,
            false => (line.size.unwrap_or(usual) * zoom).round(),
        };
        let runs = |lines: &[Line], usual: f64| -> Vec<Run> {
            lines
                .iter()
                .map(|line| Run {
                    first: line.first,
                    last: line.last,
                    size: size(line, usual),
                })
                .collect()
        };
        let sort = match section.kind {
            Kind::Text(_) => Sort::Text,
            Kind::Grid(_) => Sort::Grid,
            Kind::Table(_) => Sort::Table,
            Kind::Report(_) => Sort::Report,
            Kind::Charts(_) => Sort::Charts,
            // They have no cells.
            Kind::Buttons(_) => return None,
        };
        let mut column_runs: Vec<Run> = runs(&of_columns, COLUMN);
        for column in 1..=real.1.min(MOST_FITTED) {
            let line = of_columns
                .iter()
                .find(|line| (line.first..=line.last).contains(&column));
            if line.is_some_and(|line| line.size.is_some() || line.hidden) {
                continue;
            }
            if let Some(size) = fitting(book, id, column, sort, painter, window) {
                put(&mut column_runs, column, size);
            }
        }
        if painter.shows_formulas && sort == Sort::Grid {
            let there = Axis::new(real.1, (COLUMN * zoom).round(), column_runs.clone());
            for (column, needed) in painter.widths_of_formulas(book, id) {
                let needed = f64::from(needed).min(WIDEST_FORMULA * zoom).ceil();
                if !there.is_hidden(column) && needed > there.size(column) {
                    put(&mut column_runs, column, needed);
                }
            }
        }
        let column_axis = Axis::new(real.1, (COLUMN * zoom).round(), column_runs);
        let usual = (ROW * zoom).round();
        let mut row_runs = runs(&of_rows, ROW);
        let fixed: BTreeSet<u32> = of_rows
            .iter()
            .filter(|line| line.size.is_some() || line.hidden)
            .flat_map(|line| line.first..=line.last)
            .collect();
        let merges = book.merges(id);
        let tall = tall_rows(book, id, painter, &column_axis, &merges, window);
        for (row, height) in tall {
            if fixed.contains(&row) || filtered.contains(&row) || height <= usual {
                continue;
            }
            put(&mut row_runs, row, height.round());
        }
        if !filtered.is_empty() {
            row_runs.retain(|run| !filtered.contains(&run.first));
            let mut hidden: Vec<Run> = Vec::new();
            for row in filtered {
                match hidden.last_mut() {
                    Some(run) if run.last + 1 == *row => run.last = *row,
                    _ => hidden.push(Run {
                        first: *row,
                        last: *row,
                        size: 0.,
                    }),
                }
            }
            row_runs.extend(hidden);
            row_runs.sort_by_key(|run| run.first);
        }
        let levels = |lines: &[Line]| {
            let deepest = lines.iter().map(|line| line.level).max().unwrap_or(0);
            let lanes = if deepest > 0 { deepest + 1 } else { 0 };
            (f64::from(lanes) * LEVEL * zoom).round()
        };
        let (frozen, lines) = match &section.kind {
            Kind::Grid(grid) => (
                grid.freeze
                    .map_or((0, 0), |(row, column)| (row - 1, column - 1)),
                !grid.plain,
            ),
            _ => ((1, 0), true),
        };
        let totals = (1..=real.1)
            .filter(|_| sort == Sort::Table)
            .filter_map(|column| {
                let (which, text) = book.column_total(id, column, filtered, book.numbers())?;
                Some((column, which, text))
            })
            .collect();
        let letters = match sort {
            Sort::Grid => levels(&of_columns) + SPACE + (LETTERS * zoom).round(),
            Sort::Table => SPACE,
            Sort::Report | Sort::Text | Sort::Charts | Sort::Buttons => 0.,
        };
        let row_levels = levels(&of_rows);
        let mut filters = book.filters(id);
        filters.retain(|there| there.cells.row > 1);
        let heading = |cells: Cells| Cells {
            row: cells.row - 1,
            last_row: cells.row - 1,
            ..cells
        };
        let grouped = |lines: Vec<Line>| lines.into_iter().filter(|l| l.level > 0).collect();
        Some(Self {
            id,
            sort,
            real,
            columns: column_axis,
            rows: Axis::new(rows, usual, row_runs),
            letters,
            numbers: number_width(rows, zoom) + row_levels,
            levels: row_levels,
            zoom,
            frozen,
            merges,
            lines,
            totals,
            headings: match sort {
                Sort::Grid => filters.iter().map(|there| heading(there.cells)).collect(),
                _ => Vec::new(),
            },
            filters: filters
                .iter()
                .map(|there| (there.cells.row - 1, there.column))
                .collect(),
            row_groups: grouped(of_rows),
            column_groups: grouped(of_columns),
        })
    }

    /// One place as large as all the charts, with room for what one takes them by.
    pub fn of_charts(things: &[OnCells], id: Id, zoom: f64) -> Self {
        let ends = things.iter().map(|on| {
            let words = &on.thing.attributes;
            let [left, top, ..] = words.inset().unwrap_or_default();
            let size = |name| words.pixels(name).unwrap_or_default();
            (left + size("width"), top + size("height"))
        });
        let (width, height) = ends.fold((0_f64, 0_f64), |all, end| {
            (all.0.max(end.0), all.1.max(end.1))
        });
        let axis = |size: f64| Axis::new(1, (size * zoom).round() + CHART_ROOM, Vec::new());
        Self {
            id,
            sort: Sort::Charts,
            real: (1, 1),
            columns: axis(width),
            rows: axis(height),
            letters: 0.,
            numbers: 0.,
            levels: 0.,
            zoom,
            frozen: (0, 0),
            merges: Vec::new(),
            lines: false,
            totals: Vec::new(),
            headings: Vec::new(),
            filters: Vec::new(),
            row_groups: Vec::new(),
            column_groups: Vec::new(),
        }
    }

    /// At least as large as another one of the same charts.
    pub fn no_smaller(mut self, than: &Self) -> Self {
        let larger = |a: &Axis, b: &Axis| Axis::new(1, a.total().max(b.total()), Vec::new());
        self.columns = larger(&self.columns, &than.columns);
        self.rows = larger(&self.rows, &than.rows);
        self
    }

    pub fn axes(&self) -> Axes<'_> {
        Axes {
            columns: &self.columns,
            rows: &self.rows,
        }
    }

    /// Shows this many rows and columns, with empty ones after those that there
    /// are.
    pub fn show(&mut self, rows: u32, columns: u32) {
        (self.rows.count, self.columns.count) = (rows, columns);
        self.numbers = number_width(rows, self.zoom) + self.levels;
    }

    pub fn is_past(&self, row: u32, column: u32) -> bool {
        row > self.real.0 || column > self.real.1
    }

    /// The width without the empty columns that are only shown to write in.
    pub fn real_width(&self) -> f64 {
        self.numbers + self.columns.start(self.real.1 + 1)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.rows.count, self.columns.count)
    }

    pub fn height(&self) -> f64 {
        self.letters + self.rows.total()
    }

    /// The height of the line with the totals, which stays in view.
    pub fn foot(&self, zoom: f32) -> f64 {
        match self.totals.is_empty() {
            true => 0.,
            false => (FOOT * f64::from(zoom)).round(),
        }
    }

    pub fn width(&self) -> f64 {
        self.numbers + self.columns.total()
    }

    /// The joined cells that this one is part of, or only itself.
    pub fn joined(&self, row: u32, column: u32) -> Cells {
        let merge = self.merges.iter().find(|merge| merge.contains(row, column));
        merge.copied().unwrap_or(Cells::cell(row, column))
    }

    /// The smallest range that cuts no joined cells.
    pub fn whole(&self, mut cells: Cells) -> Cells {
        loop {
            let before = cells;
            for merge in &self.merges {
                if merge.intersects(&cells) {
                    cells = union(cells, *merge);
                }
            }
            if cells == before {
                return cells;
            }
        }
    }
}

/// The numbers of the rows, after a space for the circles and the dots, as over the letters.
fn number_width(rows: u32, zoom: f64) -> f64 {
    let digits = rows.max(10).ilog10() + 1;
    SPACE + ((f64::from(digits) * 7.5 + 10.).max(24.) * zoom).round()
}

pub(crate) fn union(a: Cells, b: Cells) -> Cells {
    Cells {
        row: a.row.min(b.row),
        column: a.column.min(b.column),
        last_row: a.last_row.max(b.last_row),
        last_column: a.last_column.max(b.last_column),
    }
}

/// Gives one row or column its size among runs that are in order.
fn put(runs: &mut Vec<Run>, index: u32, size: f64) {
    let one = Run {
        first: index,
        last: index,
        size,
    };
    let at = runs.partition_point(|run| run.last < index);
    match runs.get(at).copied() {
        Some(run) if run.first <= index => {
            let before = Run {
                last: index - 1,
                ..run
            };
            let after = Run {
                first: index + 1,
                ..run
            };
            let parts = [before, one, after];
            runs.splice(
                at..=at,
                parts.into_iter().filter(|run| run.first <= run.last),
            );
        }
        _ => runs.insert(at, one),
    }
}

/// How wide a column is that nobody gave a width: enough for its numbers and
/// dates, and in a table for its texts too. Only wider than usual.
fn fitting(
    book: &Book,
    id: Id,
    column: u32,
    sort: Sort,
    painter: &Painter,
    window: &Window,
) -> Option<f64> {
    /// Rows that are looked at from the start, and from the end.
    const FIRST: u32 = 200;
    const LAST: u32 = 50;
    let rows = book.section(id).ok()?.size().0;
    let rows = (1..=rows.min(FIRST)).chain(rows.saturating_sub(LAST).max(FIRST) + 1..=rows);
    let mut longest: Vec<(usize, u32)> = rows
        .filter_map(|row| {
            let shown = book.shown(id, row, column);
            let counts = match shown.kind {
                ShownKind::Number => painter.style(book, shown.style).has_format,
                _ => sort != Sort::Grid,
            };
            (counts && !shown.text.is_empty()).then(|| (shown.text.chars().count(), row))
        })
        .collect();
    // The widest is among the longest, so not all need measuring.
    longest.sort_unstable_by(|a, b| b.cmp(a));
    let widest = longest
        .iter()
        .take(4)
        .map(|(_, row)| f64::from(painter.needed_width(book, (id, *row, column), window)))
        .fold(0., f64::max);
    let zoom = f64::from(painter.zoom);
    (widest > COLUMN * zoom).then(|| widest.min(WIDEST * zoom).ceil())
}

/// The rows that need more height than usual, for larger texts and for those
/// that go on in more lines.
fn tall_rows(
    book: &Book,
    id: Id,
    painter: &Painter,
    columns: &Axis,
    merges: &[Cells],
    window: &Window,
) -> Vec<(u32, f64)> {
    let count = book.style_count();
    let looks: Vec<Option<Rc<_>>> = (0..count as i32)
        .map(|style| {
            let look = painter.style(book, style);
            let usual = crate::cells::text_size(USUAL_POINTS + 2., painter.zoom);
            (look.wrap || look.turn != 0. || look.size > usual).then_some(look)
        })
        .collect();
    if looks.iter().all(Option::is_none) {
        return Vec::new();
    }
    let cells = book.cells_with(id, |style| {
        looks.get(style as usize).is_some_and(Option::is_some)
    });
    let mut rows: Vec<(u32, f64)> = Vec::new();
    for (row, column) in cells {
        if !book.is_filled(id, row, column) || columns.is_hidden(column) {
            continue;
        }
        let width = px(columns.size(column) as f32);
        let height = match merges.iter().find(|merge| merge.contains(row, column)) {
            // As in Excel, joined cells make a row taller for the size of their text, but not
            // for more lines.
            Some(merge) if merge.row == merge.last_row => {
                painter.needed_for_line(book, (id, row, column))
            }
            Some(_) => continue,
            None => painter.needed_height(book, (id, row, column), width, window),
        };
        match rows.last_mut() {
            Some((last, tallest)) if *last == row => *tallest = tallest.max(height),
            _ => rows.push((row, height)),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::{Run, put};

    #[test]
    fn a_size_takes_its_place_among_others() {
        let run = |first, last, size| Run { first, last, size };
        let of = |mut runs: Vec<Run>, index| {
            put(&mut runs, index, 7.);
            runs.iter()
                .map(|run| (run.first, run.last, run.size))
                .collect::<Vec<_>>()
        };
        assert_eq!(of(vec![], 3), [(3, 3, 7.)]);
        assert_eq!(
            of(vec![run(2, 5, 1.)], 3),
            [(2, 2, 1.), (3, 3, 7.), (4, 5, 1.)]
        );
        assert_eq!(of(vec![run(2, 3, 1.)], 3), [(2, 2, 1.), (3, 3, 7.)]);
        assert_eq!(
            of(vec![run(1, 1, 1.), run(5, 5, 1.)], 3),
            [(1, 1, 1.), (3, 3, 7.), (5, 5, 1.)]
        );
    }
}
