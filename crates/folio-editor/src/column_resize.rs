//! Dragging the edge of a table column, which gives every column its width.

use gpui_kit::*;

use crate::{Editor, layout::Viewport};

pub(crate) struct ColumnResize {
    table: usize,
    column: usize,
    origin: Pixels,
    now: Point<Pixels>,
    /// The room for the table, which the percentages are of.
    room: Pixels,
    /// The least a column takes, in percent of the room.
    narrowest: i32,
    /// The right edge of each column, in percent of the room.
    edges: Vec<i32>,
    pub widths: Option<Vec<Option<u8>>>,
}

impl ColumnResize {
    /// The widths with the edge at `x`, or none where the edge already is.
    fn widths_at(&self, x: Pixels) -> Option<Vec<Option<u8>>> {
        let old = self.edges[self.column];
        let left = self
            .column
            .checked_sub(1)
            .map_or(0, |left| self.edges[left]);
        // The last edge stays on the page, and the others between their columns.
        let right = match self.edges.get(self.column + 1) {
            Some(right) => right - self.narrowest,
            None => 100,
        };
        let moved = (100. * ((x - self.origin) / self.room)).round() as i32;
        let new = (old + moved).clamp(old.min(left + self.narrowest), old.max(right));
        if new == old {
            return None;
        }
        let mut edges = self.edges.clone();
        edges[self.column] = new;
        let starts = std::iter::once(0).chain(edges.iter().copied());
        let widths = starts.zip(&edges);
        Some(
            widths
                .map(|(start, end)| Some((end - start).clamp(1, 100) as u8))
                .collect(),
        )
    }
}

impl Editor {
    pub(crate) fn column_cursor(&self, view: &Viewport, at: Point<Pixels>) -> Option<CursorStyle> {
        (self.column_resize.is_some() || view.column_edge_at(at).is_some())
            .then_some(CursorStyle::ResizeColumn)
    }

    /// Take hold of a column's edge. A double click leaves the columns of the
    /// table to their content again.
    pub(crate) fn column_mouse_down(
        &mut self,
        view: &Viewport,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((grid, column)) = view.column_edge_at(event.position) else {
            return false;
        };
        if event.click_count == 2 {
            self.set_column_widths(grid.table, None, window, cx);
            return true;
        }
        let mut right = px(0.);
        let edges = grid.widths.iter().map(|width| {
            right += *width;
            (100. * (right / grid.view_width)).round() as i32
        });
        self.column_resize = Some(ColumnResize {
            table: grid.table,
            column,
            origin: event.position.x,
            now: event.position,
            room: grid.view_width,
            narrowest: (100. * (grid.narrowest / grid.view_width)).ceil() as i32,
            edges: edges.collect(),
            widths: None,
        });
        cx.notify();
        true
    }

    pub(crate) fn update_column_resize(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(resize) = &mut self.column_resize else {
            return;
        };
        resize.now = at;
        let widths = resize.widths_at(at.x);
        if widths != resize.widths {
            resize.widths = widths;
            self.viewport_dirty = true;
            cx.notify();
        }
    }

    pub(crate) fn finish_column_resize(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(resize) = self.column_resize.take() {
            self.viewport_dirty = true;
            if let Some(widths) = resize.widths_at(at.x) {
                self.set_column_widths(resize.table, Some(&widths), window, cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn cancel_column_resize(&mut self) -> bool {
        let cancelled = self.column_resize.take().is_some();
        self.viewport_dirty |= cancelled;
        cancelled
    }

    /// The width that the column has where the pointer is, and where that is.
    pub(crate) fn column_label(&self) -> Option<(i32, Point<Pixels>)> {
        let resize = self.column_resize.as_ref()?;
        let width = match &resize.widths {
            Some(widths) => i32::from(widths[resize.column]?),
            None => {
                let before = resize.column.checked_sub(1);
                resize.edges[resize.column] - before.map_or(0, |before| resize.edges[before])
            }
        };
        Some((width, resize.now))
    }

    pub(crate) fn column_preview(&self) -> Option<(usize, Vec<Option<u8>>)> {
        let resize = self.column_resize.as_ref()?;
        Some((resize.table, resize.widths.clone()?))
    }
}

/// The width of a new column and what is left of the one it is put beside.
pub(crate) fn halves(width: u8) -> Option<(u8, u8)> {
    (width > 1).then_some((width / 2, width - width / 2))
}
