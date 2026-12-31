//! Where a section stands on the screen in one frame, and what is under the
//! pointer.
use std::rc::Rc;

use gpui_kit::*;
use sheet_core::Id;
use sheet_format::{Cells, MAX_COLUMNS, MAX_ROWS};
use shell::heads::{ADD, dots};

use crate::{
    paint::{Group, column_group, groups, lane, row_group},
    shape::{LETTERS, LEVEL, SPACE, Shape, Sort},
};

/// How far from an edge the pointer takes it.
const GRIP: f32 = 4.;
/// The square at the corner of the selection.
pub(crate) const HANDLE: f32 = 5.;
/// Around it, where the pointer takes it.
const HANDLE_ROOM: f32 = 8.;
pub(crate) const BAR: f32 = 14.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hit {
    Cell(u32, u32),
    /// The letters above the cells, and the names of a table.
    Column(u32),
    Row(u32),
    /// Everything.
    Corner,
    ColumnEdge(u32),
    RowEdge(u32),
    /// To fill what is beside the selection.
    Handle,
    /// The line around the selection, to move it.
    Border,
    /// To make the grid larger or smaller.
    End,
    /// What the names of a table open.
    Menu(u32),
    /// What filters the rows under this name of a column of a grid.
    Filter(u32, u32),
    RowGroup(usize),
    ColumnGroup(usize),
    /// The number that shows the groups of columns or of rows down to this one, and folds what
    /// is deeper.
    Level(bool, u8),
    /// To add a column or a row before this one.
    AddColumn(u32),
    AddRow(u32),
    /// To take a whole column or row to another place.
    ColumnGrip(u32),
    RowGrip(u32),
}

impl Hit {
    /// The column that the pointer is at the head of, or the row.
    pub fn line(self, sort: Sort) -> Option<(bool, u32)> {
        match self {
            Self::Column(at) | Self::ColumnEdge(at) | Self::ColumnGrip(at) | Self::Menu(at) => {
                Some((true, at))
            }
            Self::Cell(1, at) if sort != Sort::Grid => Some((true, at)),
            Self::Row(at) | Self::RowEdge(at) | Self::RowGrip(at) => Some((false, at)),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct GridFrame {
    pub shape: Rc<Shape>,
    pub left: Pixels,
    /// Where the page ends at the right.
    pub right: Pixels,
    /// The top of the letters, also when it is far above the screen.
    pub top: f64,
    /// Where the letters are seen.
    pub head: Pixels,
    /// The part of the screen that shows it.
    pub clip: Bounds<Pixels>,
    pub scroll: f64,
    pub frozen: (u32, u32),
}

impl GridFrame {
    pub fn new(
        shape: Rc<Shape>,
        (left, right): (Pixels, Pixels),
        top: f64,
        page: Bounds<Pixels>,
        scroll: f64,
    ) -> Self {
        let frozen = Self::frozen(&shape, f64::from(right - left), page.size.height.into());
        let end = top + shape.height();
        let fixed = shape.letters + shape.rows.start(frozen.0 + 1);
        let last = shape.rows.size(shape.rows.count);
        let head = f64::from(page.top()).min(end - fixed - last).max(top);
        // Under the last row there is room for the bar of a wide one.
        let tail = Self::tail(&shape, right - left);
        let bottom = (end + 1. + tail).min(f64::from(page.bottom()));
        let clip_top = top.max(f64::from(page.top()));
        let width = (shape.width() as f32 + 1.).min(f32::from(right - left));
        let clip = Bounds::new(
            point(left, px(clip_top as f32)),
            size(px(width), px((bottom - clip_top).max(0.) as f32)),
        );
        Self {
            shape,
            left,
            right,
            top,
            head: px(head as f32),
            clip,
            scroll,
            frozen,
        }
    }

    /// The rows and columns that stay, unless they would leave no room for the rest.
    pub fn frozen(shape: &Shape, width: f64, height: f64) -> (u32, u32) {
        let (rows, columns) = shape.frozen;
        let is_wide = shape.columns.start(columns + 1) + shape.numbers > width * 0.75;
        let is_tall = shape.rows.start(rows + 1) + shape.letters > height * 0.6;
        (
            if is_tall { 0 } else { rows },
            if is_wide { 0 } else { columns },
        )
    }

    /// The same as one of its parts has it, of which all rows and columns stay or scroll. What
    /// scrolled away is then outside of the part, and not over the cells that stay.
    pub fn part(&self, rows_stay: bool, columns_stay: bool) -> Self {
        Self {
            frozen: (
                if rows_stay { MAX_ROWS } else { 0 },
                if columns_stay { MAX_COLUMNS } else { 0 },
            ),
            ..self.clone()
        }
    }

    /// Where the part of the screen is that shows a cell.
    pub fn room_of(&self, row: u32, column: u32) -> Bounds<Pixels> {
        let (body, end) = (self.body(), self.clip.bottom_right());
        let (left, right) = match column <= self.frozen.1 {
            true => (self.numbers_right(), body.x),
            false => (body.x, end.x),
        };
        let (top, bottom) = match row <= self.frozen.0 {
            true => (self.letters_bottom(), body.y),
            false => (body.y, end.y),
        };
        Bounds::from_corners(point(left, top), point(right, bottom))
    }

    pub fn id(&self) -> Id {
        self.shape.id
    }

    /// How far it can scroll sideways.
    pub fn most_scroll(shape: &Shape, room: Pixels) -> f64 {
        (shape.width() + 1. - f64::from(room)).max(0.)
    }

    /// The height of the bar under a grid that is wider than the page.
    pub fn tail(shape: &Shape, room: Pixels) -> f64 {
        match shape.real_width() + 1. > f64::from(room) {
            true => f64::from(BAR),
            false => 0.,
        }
    }

    pub fn is_wide(&self) -> bool {
        self.shape.width() + 1. > f64::from(self.right - self.left)
    }

    pub fn numbers_right(&self) -> Pixels {
        self.left + px(self.shape.numbers as f32)
    }

    pub fn letters_bottom(&self) -> Pixels {
        self.head + px(self.shape.letters as f32)
    }

    /// Where the cells that scroll begin.
    pub fn body(&self) -> Point<Pixels> {
        point(
            self.numbers_right() + px(self.shape.columns.start(self.frozen.1 + 1) as f32),
            self.letters_bottom() + px(self.shape.rows.start(self.frozen.0 + 1) as f32),
        )
    }

    pub fn x(&self, column: u32) -> Pixels {
        let at = f64::from(self.numbers_right()) + self.shape.columns.start(column);
        let moved = if column > self.frozen.1 {
            self.scroll
        } else {
            0.
        };
        px((at - moved) as f32)
    }

    pub fn y(&self, row: u32) -> Pixels {
        let start = self.shape.rows.start(row);
        if row <= self.frozen.0 {
            self.letters_bottom() + px(start as f32)
        } else {
            px((self.top + self.shape.letters + start) as f32)
        }
    }

    pub fn width_of(&self, column: u32) -> Pixels {
        px(self.shape.columns.size(column) as f32)
    }

    pub fn height_of(&self, row: u32) -> Pixels {
        px(self.shape.rows.size(row) as f32)
    }

    pub fn rect(&self, cells: Cells) -> Bounds<Pixels> {
        let from = point(self.x(cells.column), self.y(cells.row));
        let to = point(
            self.x(cells.last_column) + self.width_of(cells.last_column),
            self.y(cells.last_row) + self.height_of(cells.last_row),
        );
        Bounds::from_corners(from, to.max(&from))
    }

    /// The columns that scroll and are seen.
    pub fn columns(&self) -> std::ops::RangeInclusive<u32> {
        let from = self.scroll + self.shape.columns.start(self.frozen.1 + 1);
        let to = self.scroll + f64::from(self.clip.right() - self.numbers_right());
        let last = self.shape.columns.at(to).min(self.shape.columns.count);
        self.shape.columns.at(from).max(self.frozen.1 + 1)..=last
    }

    pub fn rows(&self) -> std::ops::RangeInclusive<u32> {
        let start = self.top + self.shape.letters;
        let from = f64::from(self.body().y) - start;
        let to = f64::from(self.clip.bottom()) - start;
        let last = self.shape.rows.at(to).min(self.shape.rows.count);
        self.shape.rows.at(from).max(self.frozen.0 + 1)..=last
    }

    /// The column under this place, one after the last for what is past it.
    pub fn column_at(&self, x: Pixels) -> u32 {
        let from = f64::from(x - self.numbers_right());
        let frozen = self.shape.columns.start(self.frozen.1 + 1);
        let moved = if from < frozen { 0. } else { self.scroll };
        self.shape.columns.at((from + moved).max(0.))
    }

    pub fn row_at(&self, y: Pixels) -> u32 {
        if y < self.body().y {
            let from = f64::from(y - self.letters_bottom());
            return self.shape.rows.at(from.max(0.));
        }
        self.shape
            .rows
            .at(f64::from(y) - self.top - self.shape.letters)
    }

    /// Where the bar of a grid that is wider than the page is.
    pub fn bar(&self) -> Option<Bounds<Pixels>> {
        // Empty columns alone need no bar until one goes there.
        if self.scroll == 0. && Self::tail(&self.shape, self.right - self.left) == 0. {
            return None;
        }
        Some(Bounds::from_corners(
            point(self.body().x, self.clip.bottom() - px(BAR)),
            self.clip.bottom_right(),
        ))
    }

    /// Where whole columns, or rows, can be added or moved: the first and the last.
    pub fn movable(&self, is_column: bool) -> Option<(u32, u32)> {
        let (rows, columns) = self.shape.real;
        let lines = match (self.shape.sort, is_column) {
            (Sort::Report | Sort::Text | Sort::Charts | Sort::Buttons, _) => return None,
            (_, true) => (1, columns),
            (Sort::Grid, false) => (1, rows),
            (Sort::Table, false) => (2, rows),
        };
        Some(lines)
    }

    /// The top of the letters themselves, or of the names of a table.
    pub fn heads_top(&self, zoom: f32) -> Pixels {
        match self.shape.sort {
            Sort::Grid => self.letters_bottom() - px(LETTERS as f32 * zoom).round(),
            _ => self.letters_bottom(),
        }
    }

    /// The middle of the space over them, unless it went off the page.
    fn space(&self, zoom: f32) -> Option<Pixels> {
        let middle = self.heads_top(zoom) - px(SPACE as f32 / 2.);
        (middle >= self.clip.top()).then_some(middle)
    }

    /// The middle of the circle that adds a column or a row before this one.
    pub fn add_at(&self, is_column: bool, before: u32, zoom: f32) -> Option<Point<Pixels>> {
        let (first, last) = self.movable(is_column)?;
        if !(first..=last + 1).contains(&before) {
            return None;
        }
        let end = |at: Pixels, from: Pixels, to: Pixels| {
            (at >= from - px(1.) && at <= to + px(1.)).then_some(at)
        };
        Some(if is_column {
            let from = match before <= self.frozen.1 + 1 {
                true => self.numbers_right(),
                false => self.body().x,
            };
            let x = end(self.x(before), from, self.clip.right())?;
            point(x, self.space(zoom)?)
        } else {
            let from = match before <= self.frozen.0 + 1 {
                true => self.letters_bottom(),
                false => self.body().y,
            };
            let y = end(self.y(before), from, self.clip.bottom())?;
            point(self.rows_space(), y)
        })
    }

    /// Where the numbers begin, after the lines of groups.
    pub fn rows_left(&self) -> Pixels {
        self.left + px(self.shape.levels as f32)
    }

    /// The middle of the space before the numbers.
    fn rows_space(&self) -> Pixels {
        self.rows_left() + px(SPACE as f32 / 2. + 1.)
    }

    /// The numbers of the groups of columns or of rows, in the corner where both begin.
    pub fn levels(&self, is_column: bool, zoom: f32) -> Vec<(u8, Bounds<Pixels>)> {
        let shape = &self.shape;
        let lines = match is_column {
            true => &shape.column_groups,
            false => &shape.row_groups,
        };
        let Some(deepest) = lines.iter().map(|line| line.level).max() else {
            return Vec::new();
        };
        let (lane, side) = (LEVEL as f32 * zoom, px(14. * zoom));
        let heads = px(LETTERS as f32 * zoom);
        let place = |level: u8| {
            let along = px((f32::from(level) - 0.5) * lane);
            let center = match is_column {
                true => point(
                    (self.rows_left() + self.numbers_right()) / 2.,
                    self.head + along,
                ),
                false => point(self.left + along, self.heads_top(zoom) + heads / 2.),
            };
            (level, Bounds::centered_at(center, size(side, side)))
        };
        (1..=deepest + 1).map(place).collect()
    }

    /// The dots that take a whole column or row.
    pub fn grip(&self, is_column: bool, at: u32, zoom: f32) -> Option<Bounds<Pixels>> {
        let (first, last) = self.movable(is_column)?;
        if !(first..=last).contains(&at) {
            return None;
        }
        let (center, room) = if is_column {
            let width = self.width_of(at);
            let middle = self.x(at) + width / 2.;
            (point(middle, self.space(zoom)?), width)
        } else {
            let height = self.height_of(at);
            let middle = self.y(at) + height / 2.;
            (point(self.rows_space(), middle), height)
        };
        dots(is_column, center, room)
    }

    /// What adds or takes a whole column or row, under the pointer.
    fn line_hit(&self, at: Point<Pixels>, zoom: f32) -> Option<Hit> {
        for is_column in [true, false] {
            let nearest = match is_column {
                true if at.y < self.body().y => self.column_at(at.x),
                false if at.x < self.numbers_right() => self.row_at(at.y),
                _ => continue,
            };
            for before in [nearest, nearest + 1] {
                let center = self.add_at(is_column, before, zoom);
                let is_in = |center: Point<Pixels>| (at - center).magnitude() <= f64::from(ADD);
                if center.is_some_and(is_in) {
                    return Some(match is_column {
                        true => Hit::AddColumn(before),
                        false => Hit::AddRow(before),
                    });
                }
            }
            let grip = self.grip(is_column, nearest, zoom);
            if grip.is_some_and(|grip| grip.dilate(px(3.)).contains(&at)) {
                return Some(match is_column {
                    true => Hit::ColumnGrip(nearest),
                    false => Hit::RowGrip(nearest),
                });
            }
        }
        None
    }

    /// Before which column or row something goes that is let go at this place.
    pub fn line_before(&self, is_column: bool, at: Point<Pixels>) -> Option<u32> {
        let (first, last) = self.movable(is_column)?;
        let (row, column) = self.nearest(at);
        let (line, is_after) = match is_column {
            true => (column, at.x > self.x(column) + self.width_of(column) / 2.),
            false => (row, at.y > self.y(row) + self.height_of(row) / 2.),
        };
        Some((line + u32::from(is_after)).clamp(first, last + 1))
    }

    /// The sign or the line of a group.
    fn group_hit(&self, at: Point<Pixels>, zoom: f32) -> Option<Hit> {
        let shape = &self.shape;
        let is_at = |is_column: bool, group: &Group| {
            let (line, sign) = match is_column {
                true => column_group(self, *group, zoom),
                false => row_group(self, *group, zoom),
            };
            sign.contains(&at) || !group.folded && lane(is_column, line, zoom).contains(&at)
        };
        if at.x < self.rows_left() && at.y >= self.letters_bottom() {
            let mut groups = groups(&shape.row_groups).into_iter();
            return groups
                .position(|group| is_at(false, &group))
                .map(Hit::RowGroup);
        }
        if at.x >= self.numbers_right() && at.y < self.heads_top(zoom) {
            let mut groups = groups(&shape.column_groups).into_iter();
            return groups
                .position(|group| is_at(true, &group))
                .map(Hit::ColumnGroup);
        }
        None
    }

    /// What is under the pointer. `selection` has the handle at its corner.
    pub fn hit(&self, at: Point<Pixels>, selection: Option<Cells>, zoom: f32) -> Option<Hit> {
        let shape = &self.shape;
        let (rows, columns) = shape.size();
        let end = self.rect(Cells::cell(shape.real.0, shape.real.1));
        let square = |corner: Point<Pixels>, half: f32| {
            Bounds::from_corners(
                corner - point(px(half), px(half)),
                corner + point(px(half), px(half)),
            )
        };
        if let Some(cells) = selection {
            let corner = self.corner(cells);
            if corner.is_some_and(|corner| square(corner, HANDLE_ROOM).contains(&at)) {
                return Some(Hit::Handle);
            }
            let body = self.body();
            let rect = self.part(at.y < body.y, at.x < body.x).rect(cells);
            let near = rect.dilate(px(2.)).contains(&at);
            let body = at.x > self.numbers_right() && at.y > self.letters_bottom();
            let inside = Bounds::from_corners(
                rect.origin + point(px(3.), px(3.)),
                rect.bottom_right() - point(px(3.), px(3.)),
            );
            if near && body && !inside.contains(&at) && self.clip.contains(&at) {
                return Some(Hit::Border);
            }
        }
        if let Some(hit) = self.line_hit(at, zoom) {
            return Some(hit);
        }
        if shape.sort == Sort::Grid
            && square(end.bottom_right() + point(px(4.), px(4.)), 6.).contains(&at)
        {
            return Some(Hit::End);
        }
        let reach = self.clip.dilate(px(GRIP));
        if !reach.contains(&at) {
            return None;
        }
        let in_letters = at.y < self.letters_bottom();
        let in_numbers = at.x < self.numbers_right();
        for is_column in [true, false] {
            let levels = self.levels(is_column, zoom);
            let level = levels.iter().find(|(_, room)| room.contains(&at));
            if let Some((level, _)) = level {
                return Some(Hit::Level(is_column, *level));
            }
        }
        if let Some(hit) = self.group_hit(at, zoom) {
            return Some(hit);
        }
        // The edge of a column can be taken where the letters are, or the names.
        let heads = match shape.sort {
            Sort::Grid => in_letters,
            _ => self.row_at(at.y) == 1 && self.frozen.0 >= 1 && at.y < self.body().y,
        };
        if heads && !in_numbers {
            let column = self.column_at(at.x);
            if column <= columns && self.x(column) + self.width_of(column) - at.x < px(GRIP) {
                return Some(Hit::ColumnEdge(column));
            }
            if column > 1 && at.x - self.x(column) < px(GRIP) {
                return Some(Hit::ColumnEdge(column - 1));
            }
        }
        // The rest of what is outside of the letters and the numbers is no part of them.
        // The space over a column is, so that its circles stay on the way to them.
        let heads_top = self.heads_top(zoom);
        let top = match in_numbers {
            true => heads_top,
            false => heads_top - px(SPACE as f32),
        };
        if at.x < self.rows_left() || in_letters && at.y < top {
            return None;
        }
        if in_letters && in_numbers {
            return Some(Hit::Corner);
        }
        if in_letters {
            let column = self.column_at(at.x);
            return (column <= columns).then_some(Hit::Column(column));
        }
        let mut row = self.row_at(at.y);
        if shape.sort == Sort::Table && row <= rows {
            // The empty lines of a table are all the place for its next record.
            row = row.min(shape.real.0 + 1);
        }
        if in_numbers {
            if row <= rows && shape.sort == Sort::Grid {
                if self.y(row) + self.height_of(row) - at.y < px(GRIP) {
                    return Some(Hit::RowEdge(row));
                }
                if row > 1 && at.y - self.y(row) < px(GRIP - 1.) {
                    return Some(Hit::RowEdge(row - 1));
                }
            }
            if row == 1 && shape.sort != Sort::Grid {
                return Some(Hit::Corner);
            }
            return (row <= rows).then_some(Hit::Row(row));
        }
        let column = self.column_at(at.x);
        if row > rows || column > columns {
            return None;
        }
        if shape.sort != Sort::Grid
            && row == 1
            && self.x(column) + self.width_of(column) - at.x < px(20.)
        {
            return Some(Hit::Menu(column));
        }
        if shape
            .headings
            .iter()
            .any(|names| names.contains(row, column))
            && self.x(column) + self.width_of(column) - at.x < px(20.)
        {
            return Some(Hit::Filter(row, column));
        }
        let joined = shape.joined(row, column);
        Some(Hit::Cell(joined.row, joined.column))
    }

    /// The end of these cells, if it is seen.
    pub fn corner(&self, cells: Cells) -> Option<Point<Pixels>> {
        let corner = self.rect(cells).bottom_right();
        let room = self.room_of(cells.last_row, cells.last_column);
        room.dilate(px(1.)).contains(&corner).then_some(corner)
    }

    /// The nearest cell, also for a pointer that is outside.
    pub fn nearest(&self, at: Point<Pixels>) -> (u32, u32) {
        let (rows, columns) = self.shape.size();
        let inside = point(
            at.x.clamp(
                self.numbers_right(),
                self.clip.right().max(self.numbers_right()),
            ),
            at.y.clamp(
                self.letters_bottom(),
                self.clip.bottom().max(self.letters_bottom()),
            ),
        );
        (
            self.row_at(inside.y).clamp(1, rows.max(1)),
            self.column_at(inside.x).clamp(1, columns.max(1)),
        )
    }
}
