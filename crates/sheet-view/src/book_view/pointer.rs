//! The pointer on the page: selecting, dragging, and changing sizes.
use std::{ops::RangeInclusive, rc::Rc};

use gpui_kit::{prelude::*, *};
use sheet_core::{Filling, Id, Way};
use sheet_format::{Area, Cells, MAX_ROWS};
use shell::palette::Palette;

use super::{BookView, Brush, Selected, page::Swipe, select::between};
use crate::{
    frame::{GridFrame, Hit},
    l10n::{tr, tr_args, tr_with},
    paint::{Outline, groups, p_accent},
    shape::Sort,
};

/// How far one step of a mouse wheel goes.
const LINE: Pixels = px(40.);

/// So many rows and columns, in words.
pub(crate) fn cells_label(rows: u32, columns: u32) -> SharedString {
    let mut args = fluent_bundle::FluentArgs::new();
    args.set("rows", rows);
    args.set("columns", columns);
    tr_args("sums-cells", &args)
}

pub(super) enum Drag {
    /// Selecting cells, whole columns or whole rows.
    Select,
    /// Taking cells for a formula.
    Pick {
        id: Id,
        anchor: (u32, u32),
    },
    Size {
        id: Id,
        column: bool,
        index: u32,
        /// Where the pointer took it.
        from: Pixels,
        to: Pixels,
    },
    Fill {
        id: Id,
        from: Cells,
        to: Cells,
    },
    Move {
        id: Id,
        cells: Cells,
        /// Where in the cells the pointer took them.
        grip: (u32, u32),
        to: (Id, u32, u32),
        copy: bool,
    },
    /// Whole columns or rows.
    Lines {
        id: Id,
        column: bool,
        lines: RangeInclusive<u32>,
        from: Pixels,
        now: Pixels,
        /// Before which one they go, if it is another place.
        before: Option<u32>,
    },
    End {
        id: Id,
        to: (u32, u32),
    },
    /// Things that lie on the cells.
    Things(super::things::Held),
    /// An edge of a picture that is cropped, or its frame.
    Crop,
    /// Taking a whole section or text to another place.
    Block {
        block: usize,
        from: Point<Pixels>,
        /// The pointer went far enough for it to be no click.
        is_lifted: bool,
        /// Before which block it goes, and how far down the page that is.
        to: Option<(usize, f64)>,
    },
}

impl Drag {
    /// Whether a section that it is about is not there any more.
    fn is_lost(&self, is_there: impl Fn(Id) -> bool) -> bool {
        match self {
            Self::Pick { id, .. }
            | Self::Size { id, .. }
            | Self::Fill { id, .. }
            | Self::Lines { id, .. }
            | Self::End { id, .. } => !is_there(*id),
            Self::Move { id, to, .. } => !is_there(*id) || !is_there(to.0),
            Self::Things(held) => !is_there(held.id),
            Self::Select | Self::Crop | Self::Block { .. } => false,
        }
    }
}

/// How far the pointer goes before a press is no click.
const LIFT: f64 = 4.;

/// Whether what was pressed was not dragged away.
pub(super) fn is_click(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(event) => (event.up.position - event.down.position).magnitude() < LIFT,
        _ => true,
    }
}

impl BookView {
    /// Somebody can delete the section that the pointer is on.
    pub(crate) fn keep_pointer(&mut self) {
        let is_there = |id| self.book.section(id).is_ok();
        if self.pane.frame.hovered.is_some_and(|(id, _)| !is_there(id)) {
            self.pane.frame.hovered = None;
        }
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.is_lost(is_there))
        {
            self.drag = None;
        }
    }

    /// Whether the page goes on when the pointer is past its edge.
    pub(super) fn pulls(&self) -> bool {
        matches!(
            self.drag,
            Some(
                Drag::Select
                    | Drag::Pick { .. }
                    | Drag::Fill { .. }
                    | Drag::Move { .. }
                    | Drag::Lines { .. }
                    | Drag::Things(_)
                    | Drag::Block {
                        is_lifted: true,
                        ..
                    }
            )
        )
    }

    /// Whether a whole section or text is at the pointer.
    pub(super) fn is_lifted(&self) -> bool {
        matches!(
            self.drag,
            Some(Drag::Block {
                is_lifted: true,
                ..
            })
        )
    }

    /// One pressed beside a block or on its name, to click or to take it.
    pub(super) fn take_block(
        &mut self,
        block: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What adds a column stands a little over the title.
        if matches!(self.hit(event.position), Some((_, Hit::AddColumn(_)))) {
            return;
        }
        cx.stop_propagation();
        self.pointer = Some(event.position);
        if self.typing.is_some() && !self.commit(window, cx) {
            return;
        }
        self.drag = Some(Drag::Block {
            block,
            from: event.position,
            is_lifted: false,
            to: None,
        });
    }

    /// Where a block goes that is let go here: before which block, and how far
    /// down the page that is. Nowhere if it stands there already.
    fn landing(&self, block: usize, y: Pixels) -> Option<(usize, f64)> {
        let card = self.pane.frame.card;
        let first = self.pane.scroll.top();
        let last = first + f64::from(card.size.height);
        let at = first + f64::from(y - card.top());
        let shown = &self.pane.frame.places;
        // The middle of what one sees of a block, however long it is.
        let is_after = |place: &super::page::Place| {
            let (top, bottom) = (place.top.max(first), (place.top + place.height).min(last));
            bottom > first && at < (top + bottom) / 2.
        };
        let index = shown.iter().position(is_after);
        let index = index.unwrap_or(shown.len());
        let own = shown.iter().position(|place| place.block == block)?;
        if index == own || index == own + 1 {
            return None;
        }
        let end = |index: usize| shown[index].top + shown[index].height;
        let line = match (index.checked_sub(1), shown.get(index)) {
            (Some(before), Some(after)) => (end(before) + after.top) / 2.,
            (Some(before), None) => end(before) + 12.,
            (None, _) => shown[0].top - 7.,
        };
        let to = shown.get(index).map_or(self.blocks().len(), |at| at.block);
        Some((to, line.clamp(first + 3., last - 3.)))
    }

    fn selected_in(&self, id: Id) -> Option<Cells> {
        if self.typing.is_some()
            || matches!(
                self.sort_of(id),
                Some(Sort::Report | Sort::Text | Sort::Charts | Sort::Buttons)
            )
        {
            return None;
        }
        let selected = self
            .selected
            .as_ref()
            .filter(|selected| selected.id == id)?;
        let cells = self.selected_cells();
        (cells.len() == 1 && matches!(selected.area(), Area::Cells(_))).then_some(cells[0])
    }

    fn hit(&self, at: Point<Pixels>) -> Option<(std::rc::Rc<GridFrame>, Hit)> {
        self.pane.frame.grids.iter().find_map(|frame| {
            let hit = frame.hit(at, self.selected_in(frame.id()), self.zoom)?;
            Some((std::rc::Rc::clone(frame), hit))
        })
    }

    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = event.position;
        self.pointer = Some(at);
        let in_box = |view: &Self| {
            view.pane
                .frame
                .typing
                .is_some_and(|cell| cell.contains(&at))
        };
        if in_box(self) || self.popup.is_some() {
            return;
        }
        if self.press_thing(event, window, cx) {
            return;
        }
        if self.press_arrow(event, window, cx) {
            return;
        }
        let Some((frame, hit)) = self.hit(at) else {
            self.press_beside(at, window, cx);
            return;
        };
        let id = frame.id();
        window.prevent_default();
        if event.button == MouseButton::Right {
            self.press_right(id, hit, at, window, cx);
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        if let Brush::InHand { stays } = self.brush
            && matches!(
                hit,
                Hit::Cell(..) | Hit::Column(_) | Hit::Row(_) | Hit::Corner
            )
        {
            self.brush = Brush::Painting { stays };
        }
        // A click names cells in the formula that is being written.
        if self.can_pick(cx) {
            let (rows, columns) = frame.shape.real;
            let (anchor, head) = match hit {
                Hit::Cell(row, column) | Hit::Filter(row, column) => ((row, column), (row, column)),
                Hit::Column(column)
                | Hit::ColumnEdge(column)
                | Hit::ColumnGrip(column)
                | Hit::Menu(column) => ((1, column), (rows, column)),
                Hit::Row(row) | Hit::RowEdge(row) | Hit::RowGrip(row) => ((row, 1), (row, columns)),
                Hit::Corner => ((1, 1), (rows, columns)),
                _ => return,
            };
            // A formula can count on cells that are still to come.
            if frame.shape.sort == Sort::Grid || !frame.shape.is_past(anchor.0, anchor.1) {
                // The name of a column stands for its records.
                let is_name = frame.shape.sort != Sort::Grid && hit == Hit::Cell(1, anchor.1);
                let head = if is_name { (rows, anchor.1) } else { head };
                self.pick(id, anchor, head, window, cx);
                self.drag = Some(Drag::Pick { id, anchor });
            }
            return;
        }
        if self.typing.is_some() && !self.commit(window, cx) {
            return;
        }
        self.leave_texts(window, cx);
        self.focus_view(window, cx);
        if let Hit::Cell(row, column) = hit
            && event.modifiers.secondary(cx)
            && self.book.link(id, row, column).is_some()
        {
            self.press_cell(id, (row, column), false, false, cx);
            self.open_link((id, row, column), window, cx);
            return;
        }
        if let Hit::Cell(row, column) = hit
            && event.modifiers.secondary(cx)
            && self.book.record_of(id, row, column).is_some()
        {
            self.press_cell(id, (row, column), false, false, cx);
            self.open_record((id, row, column), window, cx);
            return;
        }
        let (extend, add) = (event.modifiers.shift, event.modifiers.secondary(cx));
        match hit {
            Hit::Cell(row, column) => {
                let is_name = frame.shape.sort != Sort::Grid && row == 1;
                // The brush changes nothing but looks.
                let paints = self.brush != Brush::Down;
                if !is_name && !paints && self.holds_files(id, column) {
                    match self.book.path_in(id, row, column) {
                        Some(path) if add => {
                            self.press_cell(id, (row, column), false, false, cx);
                            self.open_document(&path, cx);
                            return;
                        }
                        None if event.click_count == 2 && row <= frame.shape.real.0 => {
                            self.choose_file(window, cx);
                            return;
                        }
                        _ => {}
                    }
                }
                if event.click_count == 2 && !paints {
                    if self.show_behind((id, row, column), window, cx) {
                        return;
                    }
                    let jumps = cx.global::<crate::Look>().formula_jumps;
                    if !jumps || !self.go_to_precedents(window, cx) {
                        self.type_in(None, window, cx);
                    }
                    return;
                }
                if is_name {
                    let area = Area::Columns {
                        first: column,
                        last: column,
                    };
                    self.select_area(id, area, extend, add, cx);
                } else {
                    self.press_cell(id, (row, column), extend, add, cx);
                    if !extend
                        && !add
                        && !paints
                        && self.is_on_box(&frame, (row, column), at, window)
                    {
                        self.toggle_yes_no(cx);
                        return;
                    }
                    if let Some(thread) = self.comment_sign(&frame, (row, column), at) {
                        self.show_comment(thread);
                        cx.emit(super::BookEvent::ShowComments);
                    }
                }
                self.drag = Some(Drag::Select);
            }
            Hit::Column(column) => {
                let area = Area::Columns {
                    first: column,
                    last: column,
                };
                self.select_area(id, area, extend, add, cx);
                self.drag = Some(Drag::Select);
            }
            Hit::Row(row) => {
                if frame.shape.sort != Sort::Grid && row > frame.shape.real.0 {
                    self.press_cell(id, (row, 1), false, false, cx);
                    return;
                }
                let area = Area::Rows {
                    first: row,
                    last: row,
                };
                self.select_area(id, area, extend, add, cx);
                self.drag = Some(Drag::Select);
            }
            Hit::Corner => {
                let (rows, columns) = frame.shape.real;
                let all = Cells {
                    row: 1,
                    column: 1,
                    last_row: rows,
                    last_column: columns,
                };
                self.select_cells(id, all, cx);
                self.pane.reveal = false;
            }
            Hit::ColumnEdge(index) if event.click_count == 2 => {
                self.fit_columns(id, index, window, cx);
            }
            Hit::RowEdge(index) if event.click_count == 2 => self.fit_rows(id, index, cx),
            Hit::ColumnEdge(index) | Hit::RowEdge(index) => {
                let column = matches!(hit, Hit::ColumnEdge(_));
                let along = if column { at.x } else { at.y };
                self.drag = Some(Drag::Size {
                    id,
                    column,
                    index,
                    from: along,
                    to: along,
                });
            }
            Hit::Handle if event.click_count == 2 => self.fill_beside(cx),
            Hit::Handle => {
                if let Some(from) = self.selected_in(id) {
                    self.drag = Some(Drag::Fill { id, from, to: from });
                }
            }
            Hit::Border if frame.shape.sort == Sort::Grid => {
                if let Some(cells) = self.selected_in(id) {
                    let (row, column) = frame.nearest(at);
                    let grip = (
                        row.clamp(cells.row, cells.last_row) - cells.row,
                        column.clamp(cells.column, cells.last_column) - cells.column,
                    );
                    self.drag = Some(Drag::Move {
                        id,
                        cells,
                        grip,
                        to: (id, cells.row, cells.column),
                        copy: event.modifiers.alt,
                    });
                }
            }
            Hit::Border => {
                let (row, column) = frame.nearest(at);
                self.press_cell(id, (row, column), extend, add, cx);
                self.drag = Some(Drag::Select);
            }
            Hit::End => {
                self.drag = Some(Drag::End {
                    id,
                    to: frame.shape.real,
                });
            }
            Hit::Menu(column) => self.column_menu(id, column, at, window, cx),
            Hit::Filter(row, column) => {
                self.press_cell(id, (row, column), false, false, cx);
                self.open_filter((id, row, column), at, window, cx);
            }
            Hit::RowGroup(index) => {
                if let Some(group) = groups(&frame.shape.row_groups).get(index) {
                    let area = Area::Rows {
                        first: group.first,
                        last: group.last,
                    };
                    let folded = !group.folded;
                    self.edit("step-fold", cx, |book| book.fold(id, area, folded));
                }
            }
            Hit::ColumnGroup(index) => {
                if let Some(group) = groups(&frame.shape.column_groups).get(index) {
                    let area = Area::Columns {
                        first: group.first,
                        last: group.last,
                    };
                    let folded = !group.folded;
                    self.edit("step-fold", cx, |book| book.fold(id, area, folded));
                }
            }
            Hit::Level(is_column, level) => {
                let lines = match is_column {
                    true => &frame.shape.column_groups,
                    false => &frame.shape.row_groups,
                };
                self.edit("step-fold", cx, |book| {
                    for line in lines {
                        let (first, last) = (line.first, line.last);
                        let area = match is_column {
                            true => Area::Columns { first, last },
                            false => Area::Rows { first, last },
                        };
                        book.fold(id, area, line.level >= level)?;
                    }
                    Ok(())
                });
            }
            Hit::AddColumn(before) => self.add_lines(id, true, before, 1, cx),
            Hit::AddRow(before) => self.add_lines(id, false, before, 1, cx),
            Hit::ColumnGrip(line) | Hit::RowGrip(line) => {
                let column = matches!(hit, Hit::ColumnGrip(_));
                let from = if column { at.x } else { at.y };
                self.drag = Some(Drag::Lines {
                    id,
                    column,
                    lines: self.take_lines(id, column, line, cx),
                    from,
                    now: from,
                    before: None,
                });
            }
        }
        cx.notify();
    }

    /// The chosen columns or rows that this one is among, or else it alone.
    fn take_lines(
        &mut self,
        id: Id,
        column: bool,
        line: u32,
        cx: &mut Context<Self>,
    ) -> RangeInclusive<u32> {
        let (columns, rows) = self.whole();
        let is_here = self.selected.as_ref().is_some_and(|now| now.id == id);
        if is_here && ((column && columns) || (!column && rows)) {
            let spans = self.selected_cells().into_iter().map(|cells| match column {
                true => cells.column..=cells.last_column,
                false => cells.row..=cells.last_row,
            });
            if let Some(span) = spans.into_iter().find(|span| span.contains(&line)) {
                return span;
            }
        }
        let area = match column {
            true => Area::Columns {
                first: line,
                last: line,
            },
            false => Area::Rows {
                first: line,
                last: line,
            },
        };
        self.select_area(id, area, false, false, cx);
        self.pane.reveal = false;
        line..=line
    }

    /// Whether the pointer is on the box of a cell, and not beside it.
    pub(super) fn is_on_box(
        &self,
        frame: &GridFrame,
        (row, column): (u32, u32),
        at: Point<Pixels>,
        window: &Window,
    ) -> bool {
        let rect = frame.rect(Cells::cell(row, column));
        let cell = (frame.id(), row, column);
        let painted = self.painter.cell(&self.book, cell, rect.size.width, window);
        let square = painted.tick_square(rect, self.painter.zoom);
        square.is_some_and(|square| square.dilate(px(3.)).contains(&at))
    }

    fn press_cell(
        &mut self,
        id: Id,
        cell: (u32, u32),
        extend: bool,
        add: bool,
        cx: &mut Context<Self>,
    ) {
        let same = self.selected.as_ref().filter(|selected| selected.id == id);
        if extend && let Some(selected) = same {
            // From whole rows or columns one goes on with cells.
            let mut selected = selected.clone();
            selected.anchor = selected.active;
            if !matches!(selected.area(), Area::Cells(_)) {
                *selected.areas.last_mut().expect("something is selected") =
                    Area::Cells(Cells::cell(cell.0, cell.1));
            }
            self.selected = Some(selected);
            self.extend_to(cell, cx);
        } else if add && let Some(selected) = same {
            let mut selected = selected.clone();
            selected
                .areas
                .push(Area::Cells(Cells::cell(cell.0, cell.1)));
            (selected.active, selected.anchor, selected.head) = (cell, cell, cell);
            self.select(selected, cx);
        } else {
            let mut selected = Selected::cell(id, cell.0, cell.1);
            if let Some(shape) = self.pane.shapes.get(&id) {
                selected.areas = vec![Area::Cells(shape.joined(cell.0, cell.1))];
            }
            self.select(selected, cx);
        }
        self.pane.reveal = false;
    }

    /// On the paper, beside the sections.
    fn press_beside(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.is_some() {
            self.commit(window, cx);
            return;
        }
        // Under a text that ends the page, its caret goes to the end.
        let below = |view: &Self| {
            let last = view.pane.frame.places.last()?;
            let top = f64::from(at.y - view.pane.frame.card.top()) + view.pane.scroll.top();
            let is_text = last
                .id
                .is_none_or(|id| view.sort_of(id) == Some(Sort::Text));
            (is_text && top > last.top).then_some(view.key(last.block))
        };
        let in_text = self.focused_text(window, cx).is_some();
        if let Some(key) = below(self)
            && !in_text
        {
            self.write_in(key, window, cx);
        }
        cx.notify();
    }

    fn press_right(
        &mut self,
        id: Id,
        hit: Hit,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.typing.is_some() && !self.commit(window, cx) {
            return;
        }
        self.leave_texts(window, cx);
        self.focus_view(window, cx);
        let is_in = |view: &Self, row: Option<u32>, column: Option<u32>| {
            view.selected
                .as_ref()
                .is_some_and(|selected| selected.id == id)
                && view.selected_cells().iter().any(|cells| {
                    row.is_none_or(|row| (cells.row..=cells.last_row).contains(&row))
                        && column.is_none_or(|column| {
                            (cells.column..=cells.last_column).contains(&column)
                        })
                })
        };
        match hit {
            Hit::Cell(row, column) if !is_in(self, Some(row), Some(column)) => {
                self.press_cell(id, (row, column), false, false, cx);
            }
            Hit::Column(index)
            | Hit::ColumnEdge(index)
            | Hit::ColumnGrip(index)
            | Hit::Menu(index)
                if !(self.whole().0 && is_in(self, None, Some(index))) =>
            {
                let area = Area::Columns {
                    first: index,
                    last: index,
                };
                self.select_area(id, area, false, false, cx);
            }
            Hit::Row(index) | Hit::RowEdge(index) | Hit::RowGrip(index)
                if !(self.whole().1 && is_in(self, Some(index), None)) =>
            {
                let area = Area::Rows {
                    first: index,
                    last: index,
                };
                self.select_area(id, area, false, false, cx);
            }
            _ => {}
        }
        self.pane.reveal = false;
        self.cell_menu(at, window, cx);
    }

    pub(super) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer = Some(event.position);
        if self.drag.is_some() {
            if event.pressed_button == Some(MouseButton::Left) {
                self.drag_to(event.position, window, cx);
            } else {
                self.drag = None;
                cx.notify();
            }
            return;
        }
        let in_box = self
            .pane
            .frame
            .typing
            .is_some_and(|cell| cell.contains(&event.position));
        let hovered = (inside && !in_box && self.popup.is_none())
            .then(|| self.hit(event.position))
            .flatten()
            .filter(|_| self.thing_at(event.position).is_none())
            .map(|(frame, hit)| (frame.id(), hit));
        if self.pane.frame.hovered != hovered {
            self.pane.frame.hovered = hovered;
            cx.notify();
        }
        let on_arrow = inside && self.is_on_arrow();
        if self.pane.frame.on_arrow != on_arrow {
            self.pane.frame.on_arrow = on_arrow;
            cx.notify();
        }
    }

    pub(super) fn drag_to(
        &mut self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        match &mut drag {
            Drag::Crop => self.drag_crop(at, cx),
            Drag::Select => {
                let Some(id) = self.selected.as_ref().map(|selected| selected.id) else {
                    return;
                };
                if let Some(frame) = self.pane.frame.grid(id) {
                    let mut to = frame.nearest(at);
                    // The place for a new record is no part of a range.
                    let rows = match frame.shape.sort {
                        Sort::Grid => MAX_ROWS,
                        _ => frame.shape.real.0,
                    };
                    let joined = frame.shape.joined(to.0, to.1);
                    to = (joined.row, joined.column);
                    let head = self.selected.as_ref().expect("there is one").head;
                    if to != head && to.0 <= rows {
                        self.extend_to(to, cx);
                        self.pane.reveal = false;
                    }
                }
            }
            Drag::Pick { id, anchor } => {
                if let Some(frame) = self.pane.frame.grid(*id) {
                    let rows = match frame.shape.sort {
                        Sort::Grid => MAX_ROWS,
                        _ => frame.shape.real.0,
                    };
                    let to = frame.nearest(at);
                    let (id, anchor) = (*id, *anchor);
                    self.drag = Some(drag);
                    if to.0 <= rows && to != anchor {
                        self.pick(id, anchor, to, window, cx);
                    }
                    return;
                }
            }
            Drag::Size { column, to, .. } => *to = if *column { at.x } else { at.y },
            Drag::Fill { id, from, to } => {
                if let Some(frame) = self.pane.frame.grid(*id) {
                    let (row, column) = frame.nearest(at);
                    // Along the side that is further away.
                    let rows = if row > from.last_row {
                        row - from.last_row
                    } else {
                        from.row.saturating_sub(row)
                    };
                    let columns = if column > from.last_column {
                        column - from.last_column
                    } else {
                        from.column.saturating_sub(column)
                    };
                    let mut cells = *from;
                    if rows > 0 && f64::from(rows) * 25. >= f64::from(columns) * 90. {
                        cells.row = cells.row.min(row);
                        cells.last_row = cells.last_row.max(row);
                    } else if columns > 0 {
                        cells.column = cells.column.min(column);
                        cells.last_column = cells.last_column.max(column);
                    }
                    *to = cells;
                }
            }
            Drag::Move { grip, to, .. } => {
                let over = self
                    .pane
                    .frame
                    .grids
                    .iter()
                    .find(|frame| frame.clip.contains(&at) && frame.shape.sort == Sort::Grid);
                if let Some(frame) = over {
                    let (row, column) = frame.nearest(at);
                    *to = (
                        frame.id(),
                        row.saturating_sub(grip.0).max(1),
                        column.saturating_sub(grip.1).max(1),
                    );
                }
            }
            Drag::Lines {
                id,
                column,
                lines,
                now,
                before,
                ..
            } => {
                *now = if *column { at.x } else { at.y };
                if let Some(frame) = self.pane.frame.grid(*id) {
                    let to = frame.line_before(*column, at);
                    *before = to.filter(|to| !(*lines.start()..=*lines.end() + 1).contains(to));
                }
            }
            Drag::End { id, to } => {
                if let Some(frame) = self.pane.frame.grid(*id) {
                    let y = f64::from(at.y) - frame.top - frame.shape.letters;
                    let x = f64::from(at.x - frame.numbers_right()) + frame.scroll;
                    let past = |axis: &sheet_core::Axis, at: f64, usual: f64| {
                        let end = axis.total();
                        if at <= end {
                            axis.at(at.max(0.)).max(1)
                        } else {
                            axis.count + ((at - end) / usual).round() as u32
                        }
                    };
                    let zoom = f64::from(self.zoom);
                    *to = (
                        past(&frame.shape.rows, y, crate::shape::ROW * zoom),
                        past(&frame.shape.columns, x, crate::shape::COLUMN * zoom),
                    );
                }
            }
            Drag::Block {
                block,
                from,
                is_lifted,
                to,
            } => {
                if !*is_lifted && (at - *from).magnitude() >= LIFT {
                    *is_lifted = true;
                    self.focus_view(window, cx);
                }
                if *is_lifted {
                    *to = self.landing(*block, at.y);
                }
            }
            Drag::Things(held) => self.drag_things(held, at, window, cx),
        }
        self.drag = Some(drag);
        cx.notify();
    }

    pub(super) fn mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        let Some(drag) = self.drag.take() else {
            return;
        };
        match drag {
            Drag::Things(held) => self.drop_things(held, window, cx),
            Drag::Crop => {
                self.drag_crop(event.position, cx);
                self.finish_crop(cx);
            }
            Drag::Size {
                id,
                column,
                index,
                from,
                to,
            } if from != to => {
                let Some(size) = self.dragged_size(id, column, index, to - from) else {
                    return;
                };
                // All that are selected together get the same.
                let (columns, rows) = self.whole();
                let selected = self.selected_cells();
                let same = self
                    .selected
                    .as_ref()
                    .is_some_and(|selected| selected.id == id);
                let mut spans = vec![(index, index)];
                if same && ((column && columns) || (!column && rows)) {
                    let all: Vec<_> = selected
                        .iter()
                        .map(|cells| match column {
                            true => (cells.column, cells.last_column),
                            false => (cells.row, cells.last_row),
                        })
                        .collect();
                    if all
                        .iter()
                        .any(|(first, last)| (*first..=*last).contains(&index))
                    {
                        spans = all;
                    }
                }
                self.set_sizes(id, column, &spans, size, cx);
            }
            Drag::Fill { id, from, to } if from != to => {
                self.fill(id, from, to, Filling::Usual, cx);
            }
            Drag::Block {
                block,
                to: Some((to, _)),
                ..
            } => self.move_block(block, to, cx),
            Drag::Move {
                id,
                cells,
                to: (to, row, column),
                copy,
                ..
            } if (to, row, column) != (id, cells.row, cells.column) => {
                let copy = copy || event.modifiers.alt;
                let moved = self.edit("step-move", cx, |book| {
                    if copy {
                        let clip = book.copy(id, cells)?;
                        book.paste(
                            to,
                            Cells::cell(row, column),
                            &clip,
                            sheet_core::Paste::default(),
                        )
                        .map(|pasted| pasted.cells)
                    } else {
                        book.move_cells(id, cells, to, (row, column))
                    }
                });
                if let Some(cells) = moved {
                    self.select_cells(to, cells, cx);
                }
            }
            Drag::Lines {
                id,
                column,
                lines,
                before: Some(before),
                ..
            } => {
                let (first, count) = (*lines.start(), lines.end() - lines.start() + 1);
                let step = if column {
                    "step-move-columns"
                } else {
                    "step-move-rows"
                };
                let first = self.edit(step, cx, |book| match column {
                    true => book.move_columns(id, first, count, before),
                    false => book.move_rows(id, first, count, before),
                });
                if let Some(first) = first {
                    let last = first + count - 1;
                    let area = match column {
                        true => Area::Columns { first, last },
                        false => Area::Rows { first, last },
                    };
                    self.select_area(id, area, false, false, cx);
                    self.pane.reveal = false;
                }
            }
            Drag::End { id, to } => {
                let now = self.book.section(id).map(|section| section.size());
                if now.is_ok_and(|now| now != to) {
                    self.edit("step-resize", cx, |book| book.resize(id, to.0, to.1));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn middle_of_first_grid(&self) -> Point<Pixels> {
        self.pane.frame.grids[0].clip.center()
    }

    /// The circle before a column or a row of a grid, and the dots of that one.
    #[cfg(test)]
    pub(crate) fn heads_of(&self, id: Id, column: bool, at: u32) -> (Point<Pixels>, Point<Pixels>) {
        let frame = self.pane.frame.grid(id).expect("the grid");
        let add = frame.add_at(column, at, self.zoom).expect("a circle");
        let grip = frame.grip(column, at, self.zoom).expect("dots");
        (add, grip.center())
    }

    /// The edge that changes the size of a column or a row.
    #[cfg(test)]
    pub(crate) fn edge_of(&self, id: Id, column: bool, at: u32) -> Point<Pixels> {
        let frame = self.pane.frame.grid(id).expect("the grid");
        let cell = frame.rect(Cells::cell(at, at)).bottom_right();
        match column {
            true => point(cell.x, frame.letters_bottom() - px(6.)),
            false => point(frame.numbers_right() - px(6.), cell.y),
        }
    }

    /// How far down the page is, and how far to the right its first grid.
    #[cfg(test)]
    pub(crate) fn scrolled(&self) -> (f64, f64) {
        let sideways = self.pane.sideways.get(&self.pane.frame.grids[0].id());
        (
            self.pane.scroll.top(),
            sideways.map_or(0., |bar| bar.handle().at()),
        )
    }

    /// The wheel moved. The page has not seen it yet.
    pub(super) fn wheel_turns(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let begins = self
            .pane
            .scroll
            .begins_swipe(event, cx.background_executor().now());
        if begins || self.pane.scroll.swipe() == Swipe::Shift {
            self.pane.scroll.set_swipe(Swipe::Page);
        }
        if event.modifiers.shift
            && event.delta.pixel_delta(LINE).x == Pixels::ZERO
            && self.wide_grid(event.position).is_some()
        {
            self.pane.scroll.set_swipe(Swipe::Shift);
        }
    }

    fn wide_grid(&self, at: Point<Pixels>) -> Option<&Rc<GridFrame>> {
        let mut frames = self.pane.frame.grids.iter().chain(&self.pane.frame.charts);
        frames.find(|frame| frame.clip.contains(&at) && frame.is_wide())
    }

    /// What the page did not take goes sideways in the grid under the pointer.
    pub(super) fn wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(LINE);
        let by = match self.pane.scroll.swipe() {
            Swipe::Shift => delta.y,
            Swipe::Page if delta.x.abs() <= delta.y.abs() => return,
            Swipe::Page | Swipe::Grid => delta.x,
        };
        let Some(frame) = self.wide_grid(event.position).cloned() else {
            return;
        };
        if self.pane.scroll.swipe() == Swipe::Page {
            self.pane.scroll.set_swipe(Swipe::Grid);
        }
        let most = GridFrame::most_scroll(&frame.shape, frame.right - frame.left);
        let sideways = self.along(frame.id());
        sideways.set((sideways.at() - f64::from(by)).clamp(0., most));
        cx.stop_propagation();
        cx.notify();
    }

    /// How wide a column or how high a row will be once its edge went so far, or
    /// zero if it will be hidden.
    fn dragged_size(&self, id: Id, column: bool, index: u32, by: Pixels) -> Option<f64> {
        let frame = self.pane.frame.grid(id)?;
        // The columns have another width while they show formulas.
        if column && self.shows_formulas && frame.shape.sort == Sort::Grid {
            return None;
        }
        let (axis, least, limits) = match column {
            true => (&frame.shape.columns, 6., (8., 2000.)),
            false => (&frame.shape.rows, 4., (8., 1000.)),
        };
        let size = (axis.size(index) + f64::from(by)) / f64::from(self.zoom);
        Some(match size < least {
            true => 0.,
            false => size.round().clamp(limits.0, limits.1),
        })
    }

    /// What the pointer says of what it does: the size that a column will have,
    /// how many cells a grid will, or where the cells go.
    pub(crate) fn drag_tip(&self, of: Id) -> Option<SharedString> {
        match self.drag.as_ref()? {
            Drag::Size {
                id,
                column,
                index,
                from,
                to,
            } if *id == of => {
                let size = self.dragged_size(of, *column, *index, *to - *from)?;
                let key = match (size == 0., column) {
                    (true, _) => return Some(tr("tip-hidden")),
                    (_, true) => "tip-width",
                    (_, false) => "tip-height",
                };
                Some(tr_with(key, "size", size.to_string()))
            }
            Drag::End { id, to } if *id == of => Some(cells_label(to.0, to.1)),
            Drag::Move { cells, to, .. } if to.0 == of => {
                let more = (cells.last_row - cells.row, cells.last_column - cells.column);
                let to = between((to.1, to.2), (to.1 + more.0, to.2 + more.1));
                Some(to.to_string().into())
            }
            _ => None,
        }
    }

    /// Whole columns or rows in the hand, and how far they are from their place.
    pub(super) fn carried(&self, of: Id) -> Option<(bool, RangeInclusive<u32>, Pixels)> {
        match &self.drag {
            Some(Drag::Lines {
                id,
                column,
                lines,
                from,
                now,
                ..
            }) if *id == of && from != now => Some((*column, lines.clone(), *now - *from)),
            _ => None,
        }
    }

    /// The line where a column or a row will end, or where one goes.
    pub(super) fn guide(&self, of: Id) -> Option<(bool, Pixels)> {
        let line = |column: bool, before: u32| {
            let frame = self.pane.frame.grid(of)?;
            let at = match column {
                true => frame.x(before),
                false => frame.y(before),
            };
            Some((column, at))
        };
        match &self.drag {
            Some(Drag::Size { id, column, to, .. }) if *id == of => Some((*column, *to)),
            Some(Drag::Lines {
                id,
                column,
                before: Some(before),
                ..
            }) if *id == of => line(*column, *before),
            None => match self.pane.frame.hovered.filter(|(id, _)| *id == of)?.1 {
                Hit::AddColumn(before) => line(true, before),
                Hit::AddRow(before) => line(false, before),
                _ => None,
            },
            _ => None,
        }
    }

    pub(super) fn drag_outline(&self, of: Id, cx: &App) -> Option<Outline> {
        let color = p_accent(Palette::interface(cx));
        let outline = |cells, dashed| Outline {
            cells,
            color,
            filled: false,
            dashed,
        };
        match &self.drag {
            Some(Drag::Fill { id, to, .. }) if *id == of => Some(outline(*to, true)),
            Some(Drag::Move { cells, to, .. }) if to.0 == of => {
                let size = (cells.last_row - cells.row, cells.last_column - cells.column);
                let to = between((to.1, to.2), (to.1 + size.0, to.2 + size.1));
                Some(outline(to, false))
            }
            Some(Drag::End { id, to }) if *id == of => Some(outline(between((1, 1), *to), true)),
            _ => None,
        }
    }

    /// As far down as the cells beside go.
    fn fill_beside(&mut self, cx: &mut Context<Self>) {
        let Some((id, cells)) = self.range() else {
            return;
        };
        let Ok(section) = self.book.section(id) else {
            return;
        };
        let (rows, columns) = section.size();
        let start = cells.last_row;
        let end = [cells.column.checked_sub(1), Some(cells.last_column + 1)]
            .into_iter()
            .flatten()
            .filter(|column| (1..=columns).contains(column))
            .map(|column| {
                if start < rows && self.book.is_filled(id, start + 1, column) {
                    self.book.jump(id, (start, column), Way::Down).0
                } else {
                    start
                }
            })
            .max()
            .unwrap_or(start);
        if end > start {
            let to = Cells {
                last_row: end,
                ..cells
            };
            self.fill(id, cells, to, Filling::Usual, cx);
            self.pane.reveal = false;
        }
    }
}
