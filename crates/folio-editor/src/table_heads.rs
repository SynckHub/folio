//! What adds, takes and moves the columns and rows of a table, at its edges.

use gpui_kit::*;
use shell::heads::{ADD, Heads, dots};
use shell::palette::Palette;

use crate::{
    Editor, TableCommand,
    layout::Viewport,
    table::{ColumnSelection, Table},
};

/// How far the circles of the rows are from the table.
const ASIDE: Pixels = px(9.);

/// What the pointer is at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TableHead {
    /// The head of a column, where only the quiet marks show.
    Column(usize),
    /// The start of the row that starts there.
    Row(usize),
    ColumnGrip(usize),
    RowGrip(usize),
    /// Before a column.
    AddColumn(usize),
    /// Before the row that starts there, or after it.
    AddRow(usize, bool),
}

/// A row of a table on the screen, with where its columns are.
pub(crate) struct TableRow {
    pub table: usize,
    pub start: usize,
    pub is_first: bool,
    pub is_header: bool,
    pub top: Pixels,
    pub bottom: Pixels,
    /// What is seen of the table.
    pub left: Pixels,
    pub right: Pixels,
    /// The left edge of each column, and the right edge of the last one.
    pub edges: Vec<Pixels>,
}

impl TableRow {
    fn add_column(&self, before: usize) -> Option<Point<Pixels>> {
        let x = *self.edges.get(before)?;
        let is_seen = x >= self.left - px(1.) && x <= self.right + px(1.);
        is_seen.then(|| point(x, self.top - px(1.)))
    }

    fn add_row(&self, after: bool) -> Option<Point<Pixels>> {
        // A row over the headers would not be one of the table's.
        (after || !self.is_header).then(|| {
            point(
                self.left - ASIDE,
                if after { self.bottom } else { self.top },
            )
        })
    }

    fn column_grip(&self, column: usize) -> Option<Bounds<Pixels>> {
        let left = (*self.edges.get(column)?).max(self.left);
        let right = (*self.edges.get(column + 1)?).min(self.right);
        dots(true, point((left + right) / 2., self.top), right - left)
    }

    fn row_grip(&self) -> Option<Bounds<Pixels>> {
        let middle = point(self.left - ASIDE, (self.top + self.bottom) / 2.);
        dots(false, middle, self.bottom - self.top)
    }

    fn head_at(&self, at: Point<Pixels>) -> Option<TableHead> {
        let on = |center: Option<Point<Pixels>>| {
            center.is_some_and(|center| (at - center).magnitude() <= f64::from(ADD))
        };
        let taken = |grip: Option<Bounds<Pixels>>| {
            grip.is_some_and(|grip| grip.dilate(px(3.)).contains(&at))
        };
        for after in [false, true] {
            if on(self.add_row(after)) {
                return Some(TableHead::AddRow(self.start, after));
            }
        }
        if taken(self.row_grip()) {
            return Some(TableHead::RowGrip(self.start));
        }
        let column = self.edges.partition_point(|edge| *edge <= at.x);
        let column = column.saturating_sub(1).min(self.edges.len() - 2);
        if self.is_first {
            for before in [column, column + 1] {
                if on(self.add_column(before)) {
                    return Some(TableHead::AddColumn(before));
                }
            }
            if taken(self.column_grip(column)) {
                return Some(TableHead::ColumnGrip(column));
            }
        }
        if at.x < self.left + px(ADD) {
            Some(TableHead::Row(self.start))
        } else {
            let is_inside = at.x < self.right;
            (self.is_first && is_inside).then_some(TableHead::Column(column))
        }
    }
}

/// A column in the hand.
pub(crate) struct ColumnDrag {
    table: usize,
    column: usize,
    from: Pixels,
    now: Pixels,
    /// Before which column it goes, if it is another place.
    before: Option<usize>,
}

impl ColumnDrag {
    fn is_moved(&self) -> bool {
        (self.now - self.from).abs() >= px(4.)
    }
}

impl Editor {
    /// The row of a table at a place, or just beside it.
    fn table_row_at(&self, view: &Viewport, at: Point<Pixels>) -> Option<TableRow> {
        if !self.visible_bounds.contains(&at) {
            return None;
        }
        let mut rows = view.table_rows().filter(|row| {
            let above = if row.is_first { px(ADD) } else { px(0.) };
            (row.top - above..row.bottom + px(ADD)).contains(&at.y)
                && (row.left - ASIDE - px(ADD)..=row.right + px(ADD)).contains(&at.x)
        });
        let first = rows.next()?;
        // Below a row begins the next one.
        Some(
            rows.next()
                .filter(|_| at.y >= first.bottom)
                .unwrap_or(first),
        )
    }

    pub(crate) fn table_head_at(
        &self,
        view: &Viewport,
        at: Point<Pixels>,
    ) -> Option<(usize, TableHead)> {
        if self.whole || self.column_drag.is_some() {
            return None;
        }
        let row = self.table_row_at(view, at)?;
        Some((row.table, row.head_at(at)?))
    }

    pub(crate) fn table_head_cursor(
        &self,
        view: &Viewport,
        at: Point<Pixels>,
    ) -> Option<CursorStyle> {
        if self.column_drag.is_some() {
            return Some(CursorStyle::ClosedHand);
        }
        Some(match self.table_head_at(view, at)?.1 {
            TableHead::AddColumn(_) | TableHead::AddRow(..) => CursorStyle::PointingHand,
            TableHead::ColumnGrip(_) | TableHead::RowGrip(_) => CursorStyle::OpenHand,
            _ => return None,
        })
    }

    pub(crate) fn table_head_mouse_down(
        &mut self,
        view: &Viewport,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((table, head)) = self.table_head_at(view, at) else {
            return false;
        };
        match head {
            TableHead::Column(_) | TableHead::Row(_) => return false,
            TableHead::AddColumn(before) => {
                let (command, column) = match before.checked_sub(1) {
                    Some(column) => (TableCommand::InsertColumnRight, column),
                    None => (TableCommand::InsertColumnLeft, 0),
                };
                self.run_on_column(ColumnSelection { table, column }, command, window, cx);
            }
            TableHead::AddRow(start, after) => {
                let command = match after {
                    true => TableCommand::InsertRowBelow,
                    false => TableCommand::InsertRowAbove,
                };
                self.run_on_row(start, command, window, cx);
            }
            TableHead::RowGrip(_) => return self.take_row(view, at, window, cx),
            TableHead::ColumnGrip(column) => {
                self.column_drag = Some(ColumnDrag {
                    table,
                    column,
                    from: at.x,
                    now: at.x,
                    before: None,
                });
                cx.notify();
            }
        }
        true
    }

    pub(crate) fn update_column_drag(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(mut drag) = self.column_drag.take() else {
            return;
        };
        drag.now = at.x;
        let edges = self.viewport.as_ref().and_then(|view| {
            let row = view.table_rows().find(|row| row.table == drag.table);
            row.map(|row| row.edges)
        });
        let middles = edges.iter().flat_map(|edges| edges.windows(2));
        let before = middles.filter(|edges| (edges[0] + edges[1]) / 2. <= at.x);
        let before = before.count();
        drag.before = (drag.is_moved() && self.can_move_column(drag.table, drag.column, before))
            .then_some(before);
        self.column_drag = Some(drag);
        cx.notify();
    }

    fn can_move_column(&self, table: usize, column: usize, before: usize) -> bool {
        let projection = self.projection.as_ref().unwrap().borrow();
        Table::at(&projection.syntax, table)
            .is_some_and(|table| table.moved_column(column, before).is_some())
    }

    pub(crate) fn finish_column_drag(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_column_drag(at, cx);
        let Some(drag) = self.column_drag.take() else {
            return;
        };
        let column = ColumnSelection {
            table: drag.table,
            column: drag.column,
        };
        let command = match drag.before {
            Some(before) => TableCommand::MoveColumn(before),
            None if drag.is_moved() => return cx.notify(),
            None => TableCommand::SelectColumn,
        };
        self.run_on_column(column, command, window, cx);
        cx.notify();
    }

    pub(crate) fn cancel_column_drag(&mut self) -> bool {
        self.column_drag.take().is_some()
    }

    pub(crate) fn paint_table_heads(
        &self,
        view: &Viewport,
        at: Option<Point<Pixels>>,
        palette: Palette,
        window: &mut Window,
    ) {
        let color = |light, night| Hsla::from(if palette.dark { rgb(night) } else { rgb(light) });
        let heads = Heads {
            accent: palette.accent_ink,
            paper: color(0xffffff, 0x24272b),
            muted: color(0x7d8894, 0x98a1ac),
        };
        if let Some(drag) = self.column_drag.as_ref().filter(|drag| drag.is_moved()) {
            let by = drag.now - drag.from;
            for row in view.table_rows().filter(|row| row.table == drag.table) {
                let seen =
                    Bounds::from_corners(point(row.left, row.top), point(row.right, row.bottom));
                if let Some([left, right]) = row.edges.get(drag.column..drag.column + 2) {
                    let own = Bounds::from_corners(
                        point(*left + by, row.top),
                        point(*right + by, row.bottom),
                    );
                    window.paint_quad(fill(own.intersect(&seen), heads.accent.opacity(0.14)));
                }
                if let Some(x) = drag.before.and_then(|before| row.edges.get(before)) {
                    let line = Bounds::new(
                        point(*x - px(1.), row.top),
                        size(px(2.), row.bottom - row.top),
                    );
                    window.paint_quad(fill(line, heads.accent));
                }
            }
        }
        let Some((row, head)) = at.and_then(|at| {
            let (_, head) = self.table_head_at(view, at)?;
            Some((self.table_row_at(view, at)?, head))
        }) else {
            return;
        };
        let circle = |center: Option<Point<Pixels>>, is_open, window: &mut Window| {
            if let Some(center) = center {
                heads.paint_add(center, is_open, window);
            }
        };
        match head {
            TableHead::AddColumn(before) => circle(row.add_column(before), true, window),
            TableHead::AddRow(_, after) => circle(row.add_row(after), true, window),
            TableHead::Column(column) | TableHead::ColumnGrip(column) => {
                circle(row.add_column(column), false, window);
                circle(row.add_column(column + 1), false, window);
                if let Some(grip) = row.column_grip(column) {
                    heads.paint_dots(grip, matches!(head, TableHead::ColumnGrip(_)), window);
                }
            }
            TableHead::Row(_) | TableHead::RowGrip(_) => {
                circle(row.add_row(false), false, window);
                circle(row.add_row(true), false, window);
                if let Some(grip) = row.row_grip() {
                    heads.paint_dots(grip, matches!(head, TableHead::RowGrip(_)), window);
                }
            }
        }
    }
}
