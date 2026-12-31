//! What is selected, and how it moves.
use gpui_kit::*;
use sheet_core::{Id, Kind, Way, Which};
use sheet_format::{Area, Cells, MAX_COLUMNS, MAX_ROWS};

use super::{BookEvent, BookView};
use crate::Look;
use crate::l10n::tr;
use crate::shape::{Shape, Sort, union};

/// Cells of one section. The last area goes from the anchor to the head.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Selected {
    pub id: Id,
    pub areas: Vec<Area>,
    /// The cell where one types.
    pub active: (u32, u32),
    pub anchor: (u32, u32),
    pub head: (u32, u32),
    /// The column where Enter goes back to after some cells with Tab.
    pub first_column: u32,
}

impl Selected {
    pub fn cell(id: Id, row: u32, column: u32) -> Self {
        Self {
            id,
            areas: vec![Area::Cells(Cells::cell(row, column))],
            active: (row, column),
            anchor: (row, column),
            head: (row, column),
            first_column: column,
        }
    }

    pub fn area(&self) -> Area {
        *self.areas.last().expect("something is selected")
    }
}

/// The cells between two.
pub(crate) fn between(a: (u32, u32), b: (u32, u32)) -> Cells {
    union(Cells::cell(a.0, a.1), Cells::cell(b.0, b.1))
}

impl BookView {
    pub(crate) fn select_first(&mut self) {
        let sections = self.blocks().iter().filter_map(|block| match block {
            sheet_core::Block::Section(section) => Some(section),
            _ => None,
        });
        // One comes to work with cells, if there are some.
        let mut cells = sections.clone().filter(|section| section.has_cells());
        let first = cells.next().or(sections.clone().next());
        let first = first.map(|section| section.id);
        self.selected = first.map(|id| self.with_joined(Selected::cell(id, 1, 1)));
    }

    /// Whether these are one cell, or some that are joined into one.
    pub(crate) fn is_one(&self, id: Id, cells: Cells) -> bool {
        cells.is_single() || self.book.merges(id).contains(&cells)
    }

    /// Whether more than one cell is selected.
    pub(crate) fn has_many(&self) -> bool {
        let cells = self.selected_cells();
        cells.len() > 1
            || self
                .range()
                .is_some_and(|(id, cells)| !self.is_one(id, cells))
    }

    /// One cell of some that are joined stands for all of them.
    fn with_joined(&self, mut selected: Selected) -> Selected {
        for area in &mut selected.areas {
            if let Area::Cells(cells) = area
                && cells.is_single()
                && let Some(merge) = self
                    .book
                    .merges(selected.id)
                    .into_iter()
                    .find(|merge| merge.contains(cells.row, cells.column))
            {
                *cells = merge;
            }
        }
        selected
    }

    /// After a change some cells may be gone.
    pub(crate) fn keep_selection(&mut self) {
        let Some(selected) = &mut self.selected else {
            return;
        };
        let Some(section) = self.book.doc().section(selected.id) else {
            self.selected = None;
            self.select_first();
            return;
        };
        let (rows, columns) = section.size();
        let (rows, columns) = match section.kind {
            Kind::Report(_) | Kind::Text(_) | Kind::Charts(_) | Kind::Buttons(_) => {
                (rows.max(1), columns.max(1))
            }
            Kind::Table(_) => (rows + 1, columns),
            Kind::Grid(_) => (MAX_ROWS, MAX_COLUMNS),
        };
        let inside = |(row, column): (u32, u32)| (row.min(rows), column.min(columns));
        if inside(selected.active) != selected.active || inside(selected.head) != selected.head {
            let (row, column) = inside(selected.active);
            *selected = Selected::cell(selected.id, row, column);
        }
    }

    /// The selected cells, area by area.
    pub(crate) fn selected_cells(&self) -> Vec<Cells> {
        let Some(selected) = &self.selected else {
            return Vec::new();
        };
        let Ok(section) = self.book.section(selected.id) else {
            return Vec::new();
        };
        let (rows, columns) = section.size();
        selected
            .areas
            .iter()
            .filter_map(|area| match *area {
                // Also those to come.
                Area::Cells(cells) => Some(cells),
                Area::Columns { last, .. } if section.grid().is_some() => {
                    area.within(rows, columns.max(last))
                }
                Area::Rows { last, .. } if section.grid().is_some() => {
                    area.within(rows.max(last), columns)
                }
                area => area.within(rows, columns),
            })
            .collect()
    }

    /// The one range that a command works on.
    pub fn range(&self) -> Option<(Id, Cells)> {
        let selected = self.selected.as_ref()?;
        Some((selected.id, *self.selected_cells().last()?))
    }

    pub fn active(&self) -> Option<(Id, u32, u32)> {
        let selected = self.selected.as_ref()?;
        Some((selected.id, selected.active.0, selected.active.1))
    }

    /// Selects the cells that are so: among those that are selected, or in all of the section if
    /// that is only one.
    pub(super) fn select_those(&mut self, which: Which, cx: &mut Context<Self>) {
        let Some((id, one)) = self.range() else {
            return;
        };
        let Ok((rows, columns)) = self.book.section(id).map(|section| section.size()) else {
            return;
        };
        let areas = match (&self.areas()[..], one.is_single()) {
            ([_], true) => vec![Cells {
                row: 1,
                column: 1,
                last_row: rows,
                last_column: columns,
            }],
            _ => self.selected_cells(),
        };
        let found = areas
            .into_iter()
            .flat_map(|cells| self.book.cells_that(id, cells, which));
        let areas: Vec<Area> = found.map(Area::Cells).collect();
        let Some(Area::Cells(first)) = areas.first().copied() else {
            self.notice = Some(tr("select-none"));
            cx.notify();
            return;
        };
        let selected = Selected::cell(id, first.row, first.column);
        self.select(Selected { areas, ..selected }, cx);
    }

    pub(crate) fn select(&mut self, selected: Selected, cx: &mut Context<Self>) {
        self.selected = Some(self.with_joined(selected));
        self.pane.reveal = true;
        self.notice = None;
        cx.emit(BookEvent::Selected);
        cx.notify();
    }

    pub(crate) fn select_cells(&mut self, id: Id, cells: Cells, cx: &mut Context<Self>) {
        let mut selected = Selected::cell(id, cells.row, cells.column);
        selected.areas = vec![Area::Cells(cells)];
        selected.head = (cells.last_row, cells.last_column);
        self.select(selected, cx);
    }

    /// Makes the last area reach another cell.
    pub(crate) fn extend_to(&mut self, head: (u32, u32), cx: &mut Context<Self>) {
        let Some(mut selected) = self.selected.clone() else {
            return;
        };
        let cells = between(selected.anchor, head);
        let area = match selected.area() {
            Area::Columns { .. } => Area::Columns {
                first: cells.column,
                last: cells.last_column,
            },
            Area::Rows { .. } => Area::Rows {
                first: cells.row,
                last: cells.last_row,
            },
            Area::Cells(_) => Area::Cells(match self.pane.shapes.get(&selected.id) {
                Some(shape) => shape.whole(cells),
                None => cells,
            }),
        };
        *selected.areas.last_mut().expect("something is selected") = area;
        selected.head = head;
        self.select(selected, cx);
    }

    pub(crate) fn select_area(
        &mut self,
        id: Id,
        area: Area,
        extend: bool,
        add: bool,
        cx: &mut Context<Self>,
    ) {
        let start = match area {
            Area::Columns { first, .. } => (1, first),
            Area::Rows { first, .. } => (first, 1),
            Area::Cells(cells) => (cells.row, cells.column),
        };
        let kind = std::mem::discriminant(&area);
        if let Some(selected) = &mut self.selected
            && selected.id == id
        {
            if extend && std::mem::discriminant(&selected.area()) == kind {
                self.extend_to(start, cx);
                return;
            }
            if add {
                let mut selected = selected.clone();
                selected.areas.push(area);
                (selected.anchor, selected.head) = (start, start);
                selected.active = start;
                self.select(selected, cx);
                return;
            }
        }
        let mut selected = Selected::cell(id, start.0, start.1);
        selected.areas = vec![area];
        self.select(selected, cx);
    }

    /// First the cells that go together, then the whole section.
    /// The whole columns of what is selected, or its whole rows.
    pub(super) fn select_whole(&mut self, columns: bool, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let active = self.active();
        let area = match columns {
            true => Area::Columns {
                first: cells.column,
                last: cells.last_column,
            },
            false => Area::Rows {
                first: cells.row,
                last: cells.last_row,
            },
        };
        self.select_area(id, area, false, false, cx);
        if let (Some(selected), Some((_, row, column))) = (&mut self.selected, active) {
            selected.active = (row, column);
        }
        self.pane.reveal = false;
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some((id, row, column)) = self.active() else {
            return;
        };
        let Ok(section) = self.book.section(id) else {
            return;
        };
        // One without rows still has the cell where the first one comes.
        let (rows, columns) = section.size();
        let (rows, columns) = (rows.max(1), columns.max(1));
        let all = Cells {
            row: 1,
            column: 1,
            last_row: rows,
            last_column: columns,
        };
        let region = self.book.region(id, row, column);
        let now = self.selected_cells();
        let cells = if now.contains(&region) || region.is_single() {
            all
        } else {
            region
        };
        let mut selected = Selected::cell(id, row.min(rows), column.min(columns));
        selected.areas = vec![Area::Cells(cells)];
        selected.anchor = (cells.row, cells.column);
        selected.head = (cells.last_row, cells.last_column);
        self.select(selected, cx);
        self.pane.reveal = false;
    }

    /// The last cell where one can go. A grid goes on after its own cells, and
    /// reaches as far as something is written.
    fn most(&self, shape: &Shape) -> (u32, u32) {
        let (rows, columns) = shape.real;
        match shape.sort {
            Sort::Grid => (MAX_ROWS, MAX_COLUMNS),
            Sort::Table => (rows + 1, columns),
            Sort::Report | Sort::Text | Sort::Charts | Sort::Buttons => (rows, columns),
        }
    }

    fn next(&self, shape: &Shape, (row, column): (u32, u32), way: Way) -> (u32, u32) {
        let here = shape.joined(row, column);
        let (rows, columns) = self.most(shape);
        let step = |axis: &sheet_core::Axis, from: u32, to: u32, most: u32, forward: bool| {
            if to == 0 || to > most {
                return from;
            }
            if to > axis.count {
                return to;
            }
            let there = axis.visible(to, forward);
            // Everything further is hidden.
            if axis.is_hidden(there) { from } else { there }
        };
        let to = match way {
            Way::Up => (step(&shape.rows, row, here.row - 1, rows, false), column),
            Way::Down => (
                step(&shape.rows, row, here.last_row + 1, rows, true),
                column,
            ),
            Way::Left => (
                row,
                step(&shape.columns, column, here.column - 1, columns, false),
            ),
            Way::Right => (
                row,
                step(&shape.columns, column, here.last_column + 1, columns, true),
            ),
        };
        if to.0 > shape.rows.count || to.1 > shape.columns.count {
            return to;
        }
        let joined = shape.joined(to.0, to.1);
        (joined.row, joined.column)
    }

    /// Where an arrow goes from a cell: one step, or as far as cells go.
    pub(super) fn from(&self, shape: &Shape, cell: (u32, u32), way: Way, jump: bool) -> (u32, u32) {
        if !jump {
            return self.next(shape, cell, way);
        }
        let inside = (cell.0.min(shape.real.0), cell.1.min(shape.real.1));
        self.book.jump(shape.id, inside, way)
    }

    /// One step with an arrow, or as far as cells go.
    pub(crate) fn step(
        &mut self,
        way: Way,
        jump: bool,
        extend: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        let Some(shape) = self.shape(selected.id, window) else {
            return;
        };
        let from = if extend {
            selected.head
        } else {
            selected.active
        };
        let to = self.from(&shape, from, way, jump);
        if extend {
            // The place for a new record is no part of a range.
            let most = match shape.sort {
                Sort::Grid => to.0,
                _ => shape.real.0,
            };
            self.extend_to((to.0.min(most), to.1), cx);
        } else {
            self.select(Selected::cell(selected.id, to.0, to.1), cx);
        }
    }

    /// Goes to the next cell, if somebody wants that. It always does among those selected.
    pub(crate) fn enter(&mut self, back: bool, window: &Window, cx: &mut Context<Self>) {
        let is_spoken = self.listening.strong_count() > 0;
        if self.has_many() || is_spoken || cx.global::<Look>().enter_moves {
            self.advance(true, back, window, cx);
        }
    }

    /// After Enter or Tab: the next cell, or the next one of the selected ones.
    pub(crate) fn advance(
        &mut self,
        down: bool,
        back: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut selected) = self.selected.clone() else {
            return;
        };
        let areas = self.selected_cells();
        let Some(shape) = self.shape(selected.id, window) else {
            return;
        };
        if self.has_many() {
            selected.active = next_within(&areas, selected.active, down, back, |row, column| {
                let joined = shape.joined(row, column);
                (joined.row, joined.column) == (row, column)
                    && !shape.rows.is_hidden(row)
                    && !shape.columns.is_hidden(column)
            });
            self.select(selected, cx);
            return;
        }
        let way = match (down, back) {
            (true, false) => Way::Down,
            (true, true) => Way::Up,
            (false, false) => Way::Right,
            (false, true) => Way::Left,
        };
        let (row, column) = selected.active;
        let mut to = self.next(&shape, (row, column), way);
        let mut first = selected.first_column;
        if down {
            to.1 = first;
        } else if to == (row, column) && way == Way::Right && shape.sort == Sort::Table {
            // The next record.
            to = self.next(&shape, (row, 1), Way::Down);
            first = 1;
        }
        let mut selected = Selected::cell(selected.id, to.0, to.1);
        if !down {
            selected.first_column = first;
        }
        self.select(selected, cx);
    }

    pub(crate) fn go_to_edge(
        &mut self,
        end: bool,
        whole: bool,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((id, _, _)) = self.active() else {
            return;
        };
        let selected = self.selected.as_ref().expect("a cell is active");
        let (row, _) = if extend {
            selected.head
        } else {
            selected.active
        };
        let used = self.book.used(id);
        let freeze = self
            .book
            .section(id)
            .ok()
            .and_then(|section| section.grid()?.freeze);
        let to = match (end, whole) {
            (false, false) => (row, 1),
            (false, true) => freeze.unwrap_or((1, 1)),
            (true, false) => {
                let last = (1..=used.1)
                    .rev()
                    .find(|column| self.book.is_filled(id, row, *column));
                (row, last.unwrap_or(1))
            }
            (true, true) => used,
        };
        if extend {
            self.extend_to(to, cx);
        } else {
            self.select(Selected::cell(id, to.0, to.1), cx);
        }
    }

    /// As many rows as the page shows.
    pub(crate) fn page_step(
        &mut self,
        down: bool,
        extend: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selected) = self.selected.clone() else {
            return;
        };
        let Some(shape) = self.shape(selected.id, window) else {
            return;
        };
        let height = self.pane.scroll.height_seen() * 0.85;
        let (row, column) = if extend {
            selected.head
        } else {
            selected.active
        };
        let at = shape.rows.start(row) + if down { height } else { -height };
        let to = match shape.sort {
            Sort::Grid => shape.rows.filling(at.max(0.)).clamp(1, MAX_ROWS),
            _ => shape.rows.at(at.max(0.)).clamp(1, shape.rows.count.max(1)),
        };
        let to = match to > shape.rows.count {
            true => to,
            false => shape.rows.visible(to, down),
        };
        self.pane
            .scroll
            .set_top(self.pane.scroll.top() + if down { height } else { -height });
        if extend {
            self.extend_to((to, column), cx);
        } else {
            self.select(Selected::cell(selected.id, to, column), cx);
        }
    }

    /// Whether whole columns or whole rows are selected.
    pub(crate) fn whole(&self) -> (bool, bool) {
        match self.selected.as_ref().map(Selected::area) {
            Some(Area::Columns { .. }) => (true, false),
            Some(Area::Rows { .. }) => (false, true),
            _ => (false, false),
        }
    }
}

/// Goes round the cells of some areas, by rows or by columns.
fn next_within(
    areas: &[Cells],
    from: (u32, u32),
    down: bool,
    back: bool,
    is_stop: impl Fn(u32, u32) -> bool,
) -> (u32, u32) {
    let mut index = areas
        .iter()
        .position(|cells| cells.contains(from.0, from.1))
        .unwrap_or(0);
    let mut at = from;
    let count: u64 = areas.iter().map(|cells| cells.count()).sum();
    for _ in 0..count.min(100_000) {
        let cells = areas[index];
        // The direction that moves first, and the one that moves after it.
        let (mut a, mut b) = if down { at } else { (at.1, at.0) };
        let (first, last, start, end) = if down {
            (cells.row, cells.last_row, cells.column, cells.last_column)
        } else {
            (cells.column, cells.last_column, cells.row, cells.last_row)
        };
        let mut left = false;
        if back {
            if a > first {
                a -= 1;
            } else if b > start {
                (a, b) = (last, b - 1);
            } else {
                left = true;
            }
        } else if a < last {
            a += 1;
        } else if b < end {
            (a, b) = (first, b + 1);
        } else {
            left = true;
        }
        if left {
            index = if back {
                (index + areas.len() - 1) % areas.len()
            } else {
                (index + 1) % areas.len()
            };
            let cells = areas[index];
            at = match back {
                false => (cells.row, cells.column),
                true => (cells.last_row, cells.last_column),
            };
        } else {
            at = if down { (a, b) } else { (b, a) };
        }
        if is_stop(at.0, at.1) {
            return at;
        }
    }
    from
}

#[cfg(test)]
mod tests {
    use sheet_format::Cells;

    use super::next_within;

    #[test]
    fn enter_and_tab_go_round_the_selected_cells() {
        let areas = ["A1:B2", "D4"].map(|cells| Cells::parse(cells).unwrap());
        let walk = |down, back| {
            let mut at = (1, 1);
            let mut seen = Vec::new();
            for _ in 0..5 {
                at = next_within(&areas, at, down, back, |_, _| true);
                seen.push(at);
            }
            seen
        };
        assert_eq!(walk(true, false), [(2, 1), (1, 2), (2, 2), (4, 4), (1, 1)]);
        assert_eq!(walk(false, false), [(1, 2), (2, 1), (2, 2), (4, 4), (1, 1)]);
        assert_eq!(walk(true, true), [(4, 4), (2, 2), (1, 2), (2, 1), (1, 1)]);
    }
}
