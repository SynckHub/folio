//! What a screen needs to draw a section and to move over it.

use std::collections::{BTreeMap, BTreeSet};

use folio_format::NumberFormat;
use ironcalc_base::{COLUMN_WIDTH_FACTOR, ROW_HEIGHT_FACTOR, types::Cell};
use sheet_format::{Area, Attribute, Cells, Input, MAX_COLUMNS, MAX_ROWS, rectangles};

use crate::{
    book::Book,
    doc::{Column, Id, Kind},
    look::{GENERAL, Usual},
    view::formatted,
};

/// Rows or columns next to each other that are not as all others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub first: u32,
    pub last: u32,
    /// In pixels, if a person chose one.
    pub size: Option<f64>,
    pub hidden: bool,
    /// How deep it is in groups.
    pub level: u8,
    pub folded: bool,
}

/// Which way to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// Cells that one looks for by what they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Empty,
    Formulas,
    /// What somebody wrote.
    Typed,
    Errors,
    /// Not hidden, and not left out by a filter.
    Visible,
}

/// What some cells have together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    /// The cells that hold something.
    pub filled: u64,
    pub numbers: u64,
    pub sum: f64,
    pub least: f64,
    pub most: f64,
}

impl Totals {
    fn add(&mut self, value: &Input) {
        match value {
            Input::Empty => {}
            Input::Number(number, _) => self.add_number(*number),
            _ => self.filled += 1,
        }
    }

    fn add_number(&mut self, number: f64) {
        if self.numbers == 0 {
            (self.least, self.most) = (number, number);
        }
        self.filled += 1;
        self.numbers += 1;
        self.sum += number;
        self.least = self.least.min(number);
        self.most = self.most.max(number);
    }
}

impl Book {
    /// The columns that are not as all others, in order.
    pub fn column_lines(&self, id: Id) -> Vec<Line> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        if section.grid().is_none() {
            let columns = (1..).zip(section.columns());
            return columns
                .map(|(index, column)| Line {
                    first: index,
                    last: index,
                    size: column.look.number(Attribute::Width),
                    hidden: column.look.has(Attribute::Hidden),
                    level: 0,
                    folded: false,
                })
                .collect();
        }
        let mut lines: Vec<_> = self
            .worksheet(id)
            .cols
            .iter()
            .map(|col| Line {
                first: col.min.max(1) as u32,
                last: col.max as u32,
                size: col.custom_width.then_some(col.width * COLUMN_WIDTH_FACTOR),
                hidden: col.hidden,
                level: col.outline.level,
                folded: col.outline.folded,
            })
            .filter(|line| line.size.is_some() || line.hidden || line.level > 0)
            .collect();
        lines.sort_by_key(|line| line.first);
        lines
    }

    /// The rows that are not as all others, in order.
    pub fn row_lines(&self, id: Id) -> Vec<Line> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        if section.grid().is_none() {
            let report = section.report();
            return report.map_or_else(Vec::new, |report| self.group_lines(id, report));
        }
        let mut lines: Vec<_> = self
            .worksheet(id)
            .rows
            .iter()
            .map(|row| Line {
                first: row.r as u32,
                last: row.r as u32,
                size: row.custom_height.then_some(row.height * ROW_HEIGHT_FACTOR),
                hidden: row.hidden,
                level: row.outline.level,
                folded: row.outline.folded,
            })
            .filter(|line| line.size.is_some() || line.hidden || line.level > 0)
            .collect();
        lines.sort_by_key(|line| line.first);
        lines
    }

    /// Those of these cells that are so, joined where they are beside each other. Empty ones are
    /// only looked for as far as something is written.
    pub fn cells_that(&self, id: Id, cells: Cells, which: Which) -> Vec<Cells> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        // The names of the columns are no values.
        let first = if section.grid().is_some() { 1 } else { 2 };
        let (rows, columns) = section.size();
        let Some(cells) = Area::Cells(cells.with_lines(true, cells.row.max(first), cells.last_row))
            .within(rows, columns)
            .filter(|cells| cells.row <= cells.last_row)
        else {
            return Vec::new();
        };
        if which == Which::Visible {
            return self.visible(id, cells);
        }
        let filled: BTreeMap<(u32, u32), Cell> = self
            .cells_in(id, cells)
            .into_iter()
            .filter(|(.., cell)| !matches!(cell, Cell::EmptyCell { .. }))
            .map(|(row, column, cell)| ((row, column), cell))
            .collect();
        if which == Which::Empty {
            let used = filled.keys().fold((0, 0), |(row, column), at| {
                (row.max(at.0), column.max(at.1))
            });
            let used = Area::Cells(cells).within(used.0, used.1);
            let empty = used.into_iter().flat_map(Cells::iter);
            let empty = empty.filter(|at| !filled.contains_key(at));
            return joined(empty);
        }
        let is_calculated = |column: u32| {
            let column = section.columns().get(column as usize - 1);
            column.is_some_and(Column::is_calculated)
        };
        joined(filled.iter().filter_map(|(at, cell)| {
            let is_formula =
                cell.has_formula() || matches!(cell, Cell::SpillCell { .. }) || is_calculated(at.1);
            let is_so = match which {
                Which::Formulas => is_formula,
                Which::Typed => !is_formula,
                _ => matches!(self.value_of(cell), Input::Error(_)),
            };
            is_so.then_some(*at)
        }))
    }

    fn visible(&self, id: Id, cells: Cells) -> Vec<Cells> {
        let hidden = |lines: Vec<Line>, last: u32| -> BTreeSet<u32> {
            let hidden = lines.into_iter().filter(|line| line.hidden);
            hidden
                .flat_map(|line| line.first..=line.last.min(last))
                .collect()
        };
        let mut rows = hidden(self.row_lines(id), cells.last_row);
        rows.extend(self.rows_left_out(id));
        let columns = hidden(self.column_lines(id), cells.last_column);
        let runs = |(first, last): (u32, u32), hidden: BTreeSet<u32>| {
            let mut runs: Vec<(u32, u32)> = Vec::new();
            for at in (first..=last).filter(|at| !hidden.contains(at)) {
                match runs.last_mut() {
                    Some(run) if run.1 + 1 == at => run.1 = at,
                    _ => runs.push((at, at)),
                }
            }
            runs
        };
        let rows = runs(cells.lines(true), rows);
        let columns = runs(cells.lines(false), columns);
        let rows = rows
            .iter()
            .map(|(first, last)| cells.with_lines(true, *first, *last));
        rows.flat_map(|rows| {
            let columns = columns.iter();
            columns.map(move |(first, last)| rows.with_lines(false, *first, *last))
        })
        .collect()
    }

    pub fn is_filled(&self, id: Id, row: u32, column: u32) -> bool {
        self.value(id, row, column) != Input::Empty
    }

    /// Where a jump from a cell ends: at the last one of those that are filled,
    /// or else at the next one that is.
    pub fn jump(&self, id: Id, (row, column): (u32, u32), way: Way) -> (u32, u32) {
        let Ok(section) = self.section(id) else {
            return (row, column);
        };
        let (rows, columns) = section.size();
        let step = |(row, column): (u32, u32)| match way {
            Way::Up => (row > 1).then(|| (row - 1, column)),
            Way::Down => (row < rows).then_some((row + 1, column)),
            Way::Left => (column > 1).then(|| (row, column - 1)),
            Way::Right => (column < columns).then_some((row, column + 1)),
        };
        let filled = |(row, column)| self.is_filled(id, row, column);
        let mut at = (row, column);
        let Some(next) = step(at) else { return at };
        if filled(at) && filled(next) {
            while let Some(next) = step(at).filter(|next| filled(*next)) {
                at = next;
            }
            return at;
        }
        while let Some(next) = step(at) {
            at = next;
            if filled(at) {
                break;
            }
        }
        at
    }

    /// The cells around one, up to empty rows and columns.
    pub fn region(&self, id: Id, row: u32, column: u32) -> Cells {
        let mut cells = Cells::cell(row, column);
        let Ok(section) = self.section(id) else {
            return cells;
        };
        let (rows, columns) = section.size();
        if section.grid().is_none() {
            return Cells {
                row: 1,
                column: 1,
                // One that is empty still has the cell where the first thing comes.
                last_row: rows.max(1),
                last_column: columns.max(1),
            };
        }
        let any = |cells: Cells| {
            cells.last_row <= rows
                && cells.last_column <= columns
                && cells
                    .iter()
                    .any(|(row, column)| self.is_filled(id, row, column))
        };
        loop {
            let before = cells;
            let (left, right) = (
                cells.column.max(2) - 1,
                (cells.last_column + 1).min(columns),
            );
            if cells.row > 1
                && any(Cells {
                    row: cells.row - 1,
                    last_row: cells.row - 1,
                    column: left,
                    last_column: right,
                })
            {
                cells.row -= 1;
            }
            if any(Cells {
                row: cells.last_row + 1,
                last_row: cells.last_row + 1,
                column: left,
                last_column: right,
            }) {
                cells.last_row += 1;
            }
            if cells.column > 1
                && any(Cells {
                    column: cells.column - 1,
                    last_column: cells.column - 1,
                    ..cells
                })
            {
                cells.column -= 1;
            }
            if any(Cells {
                column: cells.last_column + 1,
                last_column: cells.last_column + 1,
                ..cells
            }) {
                cells.last_column += 1;
            }
            if cells == before {
                return cells;
            }
        }
    }

    /// The last row and column that hold something.
    pub fn used(&self, id: Id) -> (u32, u32) {
        let mut used = (1, 1);
        for (row, column, cell) in self.worksheet(id).sheet_data.cells() {
            if self.value_of(&cell) != Input::Empty {
                used = (used.0.max(row as u32), used.1.max(column as u32));
            }
        }
        used
    }

    /// The sum of some cells and what else they have together. A cell that is in
    /// two of the areas counts once.
    pub fn totals(&self, id: Id, areas: &[Cells]) -> Totals {
        let mut totals = Totals::default();
        let Ok(section) = self.section(id) else {
            return totals;
        };
        let (rows, columns) = section.size();
        let first = if matches!(section.kind, Kind::Grid(_)) {
            1
        } else {
            2
        };
        let inside = |row: i32, column: i32| {
            let (row, column) = (row as u32, column as u32);
            (first..=rows).contains(&row) && column <= columns
        };
        let count: u64 = areas.iter().map(|area| area.count()).sum();
        let data = &self.worksheet(id).sheet_data;
        if count < 2000 {
            for (index, area) in areas.iter().enumerate() {
                for (row, column) in area.iter() {
                    let counted = areas[..index].iter().any(|a| a.contains(row, column));
                    if !counted && inside(row as i32, column as i32) {
                        totals.add(&self.value(id, row, column));
                    }
                }
            }
            return totals;
        }
        // All of a large sheet can be selected while it is drawn many times.
        let state = self.settled_state();
        if let Some(state) = state
            && let Some(((of, cells), totals)) = &self.seen().at(state).totals
            && *of == id
            && cells == areas
        {
            return *totals;
        }
        for (row, column, cell) in data.cells() {
            let there = areas
                .iter()
                .any(|area| area.contains(row as u32, column as u32));
            if there && inside(row, column) {
                match *cell {
                    Cell::NumberCell { v, .. } => totals.add_number(v),
                    _ => totals.add(&self.value_of(&cell)),
                }
            }
        }
        if let Some(state) = state {
            let known = ((id, areas.to_vec()), totals);
            self.seen().at(state).totals = Some(known);
        }
        totals
    }

    /// What a column of a table shows under its last record: which total, and
    /// its text. Those records do not count that a filter leaves out.
    pub fn column_total(
        &self,
        id: Id,
        column: u32,
        left_out: &BTreeSet<u32>,
        numbers: NumberFormat,
    ) -> Option<(String, String)> {
        let section = self.section(id).ok()?;
        section.table()?;
        let of = section.columns().get(column as usize - 1)?;
        let total = of.look.get(Attribute::Total).filter(|t| *t != "none")?;
        let mut totals = Totals::default();
        for row in (2..=section.size().0).filter(|row| !left_out.contains(row)) {
            match self.value(id, row, column) {
                Input::Error(error) if total != "count" => return Some((total.into(), error)),
                value => totals.add(&value),
            }
        }
        let number = match total {
            "count" => totals.filled as f64,
            _ if totals.numbers == 0 => return Some((total.into(), String::new())),
            "sum" => totals.sum,
            "average" => totals.sum / totals.numbers as f64,
            "min" => totals.least,
            _ => totals.most,
        };
        let typed = of.typed();
        let own = typed.look.get(Attribute::Format).map(str::to_owned);
        let usual = match numbers == self.numbers() {
            true => self.usual(),
            false => Usual::plain(),
        };
        let format = own.or_else(|| usual.format(typed.look.kind()));
        let format = format.filter(|_| total != "count");
        let text = formatted(
            &Input::Number(number, None),
            format.as_deref().unwrap_or(GENERAL),
            numbers,
        )
        .text;
        Some((total.into(), text))
    }

    /// The cells whose results are for other inputs, that intended loops can
    /// have, and that hold a list to choose from.
    pub fn sensitivity(&self, id: Id) -> Vec<Cells> {
        self.section(id)
            .map(|section| self.shown_only(section))
            .unwrap_or_default()
    }

    pub fn loops(&self, id: Id) -> Vec<Cells> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        let loops = section.grid().map(|grid| grid.loops.as_slice());
        let loops = loops.unwrap_or_default().iter();
        loops
            .filter_map(|(item, _)| self.item_cells(*item, section))
            .collect()
    }

    /// The most cells that a section can have in each direction.
    pub const MOST: (u32, u32) = (MAX_ROWS, MAX_COLUMNS);
}

impl Book {
    /// The cells with a look that `is_wanted` picks, row by row.
    pub fn cells_with(&self, id: Id, is_wanted: impl Fn(i32) -> bool) -> Vec<(u32, u32)> {
        let data = &self.worksheet(id).sheet_data;
        data.cells()
            .filter(|(_, _, cell)| is_wanted(cell.get_style()))
            .map(|(row, column, _)| (row as u32, column as u32))
            .collect()
    }

    /// How many different looks there are. Their numbers are below this.
    pub fn style_count(&self) -> usize {
        self.model.workbook.styles.cell_xfs.len()
    }
}

/// The names of all functions that a formula can use.
pub fn function_names() -> Vec<String> {
    let language = ironcalc_base::language::get_default_language();
    let mut names: Vec<_> = ironcalc_base::functions::Function::into_iter()
        .map(|function| function.to_localized_name(language))
        .collect();
    names.sort();
    names.dedup();
    names
}

fn joined(cells: impl Iterator<Item = (u32, u32)>) -> Vec<Cells> {
    let cells = rectangles(cells.map(|at| (at, ())).collect());
    cells.into_iter().map(|(cells, ())| cells).collect()
}
