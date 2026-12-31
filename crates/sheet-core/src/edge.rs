//! Where a grid ends. It is as large as what is in it, or as the size that
//! someone gave it: once its last rows or columns are emptied, they go.

use ironcalc_base::{snapshot::Snapshot, types::Cell};
use sheet_format::{Area, Attribute};

use crate::{
    book::Book,
    doc::{Anchor, Id, Item},
    effect::sheet_of,
    formula::{Piece, pieces, unquote},
    words::area_of,
};

impl Book {
    /// The size that a grid was given, now that it is read. Empty lines at its
    /// end are there because someone wants them.
    pub(crate) fn keep_empty_end(&mut self, id: Id) {
        let Ok(grid) = self.grid(id) else {
            return;
        };
        let (rows, columns) = (grid.rows, grid.columns);
        let used = self.used_size(id, None);
        let least = (
            if used.0 < rows { rows } else { 0 },
            if used.1 < columns { columns } else { 0 },
        );
        if let Ok(grid) = self.grid_mut(id) {
            grid.least = least;
        }
    }

    /// Whether its last row or column holds nothing, and nobody said that it stays.
    pub(crate) fn has_empty_end(&self, id: Id) -> bool {
        self.grid(id).is_ok_and(|grid| {
            let used = self.used_size(id, None);
            used.0.max(grid.least.0) < grid.rows || used.1.max(grid.least.1) < grid.columns
        })
    }

    /// Takes away the last rows and columns of the grids that hold nothing any
    /// more. Formulas that read them go on doing so.
    pub(crate) fn drop_empty_ends(&mut self, before: &Snapshot) {
        let ends: Vec<_> = self
            .doc
            .sections()
            .filter_map(|section| Some((section.id, section.grid()?)))
            .filter(|(id, grid)| {
                let rows = grid.rows > grid.least.0 && !self.is_row_used(*id, grid.rows, before);
                rows || grid.columns > grid.least.1
                    && !self.is_column_used(*id, grid.columns, before)
            })
            .map(|(id, grid)| (id, (grid.rows, grid.columns), grid.least))
            .collect();
        for (id, size, least) in ends {
            let used = self.used_size(id, Some(before));
            let new = (
                used.0.max(least.0).min(size.0),
                used.1.max(least.1).min(size.1),
            );
            if new == size {
                continue;
            }
            let data = &mut self.worksheet_mut(id).sheet_data;
            let gone: Vec<_> = data
                .cells()
                .filter(|(row, column, cell)| {
                    (*row as u32 > new.0 || *column as u32 > new.1)
                        && matches!(**cell, Cell::EmptyCell { .. })
                })
                .map(|(row, column, _)| (row, column))
                .collect();
            for (row, column) in gone {
                data.remove_cell(row, column);
            }
            if let Ok(grid) = self.grid_mut(id) {
                (grid.rows, grid.columns) = new;
                grid.added.0.shrink(new.0);
                grid.added.1.shrink(new.1);
            }
        }
    }

    /// A quick look, before all of the grid is looked at.
    fn is_row_used(&self, id: Id, row: u32, before: &Snapshot) -> bool {
        let data = &self.worksheet(id).sheet_data;
        data.cells_in_row(row as i32)
            .iter()
            .any(|(column, cell)| self.is_used(id, (row as i32, *column), cell, Some(before)))
    }

    fn is_column_used(&self, id: Id, column: u32, before: &Snapshot) -> bool {
        let data = &self.worksheet(id).sheet_data;
        let column = column as i32;
        data.rows().into_iter().any(|row| {
            data.cell(row, column)
                .is_some_and(|cell| self.is_used(id, (row, column), &cell, Some(before)))
        })
    }

    /// The last row and column that have something: a value, a look, a name, a
    /// comment or whatever else is said of them. At least one of each.
    fn used_size(&self, id: Id, before: Option<&Snapshot>) -> (u32, u32) {
        let held = self.held_size(id, before);
        let Some(section) = self.doc.section(id) else {
            return held;
        };
        let Some(grid) = section.grid() else {
            return held;
        };
        let threads = self.doc.tabs.iter().flat_map(|tab| &tab.threads);
        let about = threads.filter_map(|thread| match thread.anchor {
            Anchor::Cells(of, item) if of == id => Some(item),
            _ => None,
        });
        let used = self.last_of(id, section.items().into_iter().chain(about));
        let stays = grid.freeze.unwrap_or((1, 1));
        (
            held.0.max(used.0).max(stays.0).min(grid.rows),
            held.1.max(used.1).max(stays.1).min(grid.columns),
        )
    }

    /// The last row and column that some items are about.
    fn last_of(&self, id: Id, items: impl Iterator<Item = Item>) -> (u32, u32) {
        let mut used = (1, 1);
        let mut add = |row: u32, column: u32| {
            used = (used.0.max(row), used.1.max(column));
        };
        for item in items {
            let formula = self.item(item);
            let is_here = matches!(
                pieces(&formula)[..],
                [Piece::Reference { sheet: Some(sheet), .. }]
                    if self.doc.named(&unquote(sheet)).is_some_and(|named| named.id == id)
            );
            match area_of(&formula).filter(|_| is_here) {
                Some(Area::Cells(cells)) => add(cells.last_row, cells.last_column),
                Some(Area::Rows { last, .. }) => add(last, 1),
                Some(Area::Columns { last, .. }) => add(1, last),
                None => {}
            }
        }
        used
    }

    /// The last row and column that have a value, a look or a size, are merged, or have a
    /// what-if table or a thing over them.
    pub(crate) fn held_size(&self, id: Id, before: Option<&Snapshot>) -> (u32, u32) {
        let mut held = (1, 1);
        let Some(grid) = self.doc.section(id).and_then(|section| section.grid()) else {
            return held;
        };
        let mut add = |row: u32, column: u32| {
            held = (held.0.max(row), held.1.max(column));
        };
        let worksheet = self.worksheet(id);
        for (row, column, cell) in worksheet.sheet_data.cells() {
            let (at, along) = (row as u32, column as u32);
            if at > grid.rows || along > grid.columns {
                continue;
            }
            if self.is_used(id, (row, column), &cell, before) {
                add(at, along);
            }
        }
        for row in &worksheet.rows {
            if row.custom_format || row.custom_height || row.hidden || row.outline.level > 0 {
                add((row.r.max(0) as u32).min(grid.rows), 1);
            }
        }
        for col in &worksheet.cols {
            if col.style.is_some() || col.custom_width || col.hidden || col.outline.level > 0 {
                add(1, (col.max.max(0) as u32).min(grid.columns));
            }
        }
        let placed = self.placed_size(id);
        add(placed.0, placed.1);
        (held.0.min(grid.rows), held.1.min(grid.columns))
    }

    /// The last row and column that are merged, or have a what-if table or a thing over them. A
    /// grid is at least as large.
    pub(crate) fn placed_size(&self, id: Id) -> (u32, u32) {
        let Some(grid) = self.doc.section(id).and_then(|section| section.grid()) else {
            return (1, 1);
        };
        let varies = grid.varies.iter().map(|(cells, ..)| *cells);
        let things = grid
            .things
            .iter()
            .flat_map(|thing| [Some(thing.at), thing.to]);
        let last = self.last_of(id, varies.chain(things.flatten()));
        let merges = self.merges(id).into_iter();
        merges.fold(last, |last, merge| {
            (last.0.max(merge.last_row), last.1.max(merge.last_column))
        })
    }

    /// Whether a cell holds something, or has a look that someone gave it. The
    /// number format that came with a value goes with it.
    fn is_used(
        &self,
        id: Id,
        (row, column): (i32, i32),
        cell: &Cell,
        before: Option<&Snapshot>,
    ) -> bool {
        let Cell::EmptyCell { s: style } = *cell else {
            // Who does not calculate has no results.
            return !(self.receives && matches!(cell, Cell::SpillCell { .. }));
        };
        let around = self.worksheet(id).get_row_column_style(row, column);
        if style == around {
            return false;
        }
        let mut look = self.look_at(style);
        let was_filled = || {
            let sheet = sheet_of(before?, id)?;
            let cell = before?.cells(sheet)?.cell(row, column)?;
            Some(!matches!(*cell, Cell::EmptyCell { .. }))
        };
        if look.has_spelled_format() || was_filled() == Some(true) {
            look.remove(Attribute::Format);
            let mut around = self.look_at(around);
            around.remove(Attribute::Format);
            return look != around;
        }
        true
    }
}
