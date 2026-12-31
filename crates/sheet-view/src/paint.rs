//! Paints a section: its cells, its lines, and what is selected in it.
use std::{collections::HashMap, ops::RangeInclusive, rc::Rc};

use folio_editor::is_pointed_at;
use gpui_kit::*;
use sheet_core::Book;
use sheet_format::{Cells, Paper, column_name};
use shell::{heads::Heads, metrics, palette::Palette};

use crate::{
    answers::Sign,
    book_view::Guest,
    cells::{Align, Border, Line, PAD, Painted, Painter},
    frame::{GridFrame, HANDLE, Hit},
    l10n::tr,
    shape::{LEVEL, SPACE, Sort},
    signs, sparkline,
};

/// Something about a cell that a small corner says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Comment,
    Wrong,
    Warning,
}

/// A group of rows or columns, with what opens and folds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    pub first: u32,
    pub last: u32,
    pub level: u8,
    pub folded: bool,
}

/// The groups of lines with a level, the outer ones first.
pub(crate) fn groups(lines: &[sheet_core::Line]) -> Vec<Group> {
    let deepest = lines.iter().map(|line| line.level).max().unwrap_or(0);
    let mut groups: Vec<Group> = Vec::new();
    for level in 1..=deepest {
        for line in lines.iter().filter(|line| line.level >= level) {
            let folded = line.folded;
            match groups.last_mut() {
                Some(group) if group.level == level && group.last + 1 == line.first => {
                    group.last = line.last;
                    group.folded &= folded;
                }
                _ => groups.push(Group {
                    first: line.first,
                    last: line.last,
                    level,
                    folded,
                }),
            }
        }
    }
    // What is in a folded one has no sign.
    let folded: Vec<Group> = groups
        .iter()
        .copied()
        .filter(|group| group.folded)
        .collect();
    groups.retain(|group| {
        let is_in = |outer: &Group| {
            outer.level < group.level && outer.first <= group.first && group.last <= outer.last
        };
        !folded.iter().any(is_in)
    });
    groups
}

/// A range that a formula being written uses, or that was copied.
pub(crate) struct Outline {
    pub cells: Cells,
    pub color: Hsla,
    pub filled: bool,
    pub dashed: bool,
}

/// What is on top of the cells of one section.
#[derive(Default)]
pub(crate) struct Overlay {
    pub selected: Vec<Cells>,
    /// The cell where one types.
    pub active: Option<(u32, u32)>,
    /// The cell that is being written, which shows that and not what it had.
    pub written: Option<(u32, u32)>,
    pub has_focus: bool,
    pub has_handle: bool,
    pub outlines: Vec<Outline>,
    /// What of them is printed, and which rows and columns start a page.
    pub paper: Paper,
    /// Others in the same room.
    pub guests: Vec<Guest>,
    pub marks: HashMap<(u32, u32), Mark>,
    /// How things are with questions, and which cells hold documents.
    pub signs: Vec<((u32, u32), Sign)>,
    /// How things are with records that were found in documents.
    pub row_signs: Vec<(u32, Sign)>,
    /// Cells that someone else just changed.
    pub changed: Vec<Cells>,
    pub found: Vec<(u32, u32)>,
    pub found_now: Option<(u32, u32)>,
    /// Columns of a table that are sorted or filtered.
    /// A column or a row while it gets another size, or where one goes.
    pub guide: Option<(bool, Pixels)>,
    /// What the pointer says while it drags.
    pub tip: Option<SharedString>,
    /// What the pointer is at the head of, with what can be done there.
    pub heads: Option<Hit>,
    /// Whole columns or rows in the hand, and how far they are from their place.
    pub carried: Option<(bool, RangeInclusive<u32>, Pixels)>,
}

pub(crate) struct Paint<'a> {
    pub book: &'a Book,
    pub painter: &'a Painter,
    pub p: Palette,
    pub frame: &'a GridFrame,
    pub overlay: &'a Overlay,
}

/// A cell of one pane, with where it is.
struct Placed {
    column: u32,
    rect: Bounds<Pixels>,
    cell: Rc<Painted>,
    /// Part of joined cells.
    joined: bool,
}

/// How much one sees of what is after the cells of a grid.
const PAST: f32 = 0.5;

fn line_color(p: Palette) -> Hsla {
    rgb(if p.dark { 0x383838 } else { 0xe2e2e2 }).into()
}

fn names_fill(p: Palette, sort: Sort) -> Hsla {
    match sort {
        // Grey, since nobody writes in what a report has worked out.
        Sort::Report | Sort::Text | Sort::Charts | Sort::Buttons => p.panel,
        _ => p.paper.blend(p.selection.opacity(0.35)),
    }
}

impl Paint<'_> {
    pub fn paint(&self, window: &mut Window, cx: &mut App) {
        let frame = self.frame;
        if frame.clip.size.height <= Pixels::ZERO {
            return;
        }
        let clip = frame.clip;
        // Not in the space over the letters.
        let lines_top = frame.heads_top(self.painter.zoom).max(clip.top());
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            let body = frame.body();
            let frozen_rows = (frame.frozen.0 > 0).then_some(1..=frame.frozen.0);
            let frozen_columns = (frame.frozen.1 > 0).then_some(1..=frame.frozen.1);
            let (rows, columns) = (frame.rows(), frame.columns());
            let top_left = point(frame.numbers_right(), frame.letters_bottom());
            let end = clip.bottom_right();
            let pane = |from, to| Bounds::from_corners(from, to);
            let mut panes = vec![(
                rows.clone(),
                columns.clone(),
                pane(body, end),
                (false, false),
            )];
            if let Some(frozen) = &frozen_rows {
                let area = pane(point(body.x, top_left.y), point(end.x, body.y));
                panes.push((frozen.clone(), columns.clone(), area, (true, false)));
            }
            if let Some(frozen) = &frozen_columns {
                let area = pane(point(top_left.x, body.y), point(body.x, end.y));
                panes.push((rows.clone(), frozen.clone(), area, (false, true)));
            }
            if let (Some(rows), Some(columns)) = (&frozen_rows, &frozen_columns) {
                let area = pane(top_left, body);
                panes.push((rows.clone(), columns.clone(), area, (true, true)));
            }
            for (rows, columns, area, (rows_stay, columns_stay)) in panes {
                let part = Paint {
                    frame: &frame.part(rows_stay, columns_stay),
                    ..*self
                };
                part.pane(rows, columns, area, window, cx);
            }
            let p = self.p;
            let mut rule = |from: Point<Pixels>, to: Point<Pixels>| {
                window.paint_quad(fill(Bounds::from_corners(from, to), p.border));
            };
            if frozen_columns.is_some() {
                rule(
                    point(body.x - px(1.), clip.top()),
                    point(body.x + px(0.5), end.y),
                );
            }
            if frozen_rows.is_some() && frame.shape.sort == Sort::Grid {
                rule(
                    point(clip.left(), body.y - px(1.)),
                    point(end.x, body.y + px(0.5)),
                );
            }
            self.numbers(window, cx);
            self.letters(window, cx);
            self.border(window);
        });
        if let Some((is_column, at)) = self.overlay.guide {
            let line = if is_column {
                Bounds::from_corners(
                    point(at - px(1.), lines_top),
                    point(at + px(1.), clip.bottom()),
                )
            } else {
                Bounds::from_corners(
                    point(clip.left(), at - px(1.)),
                    point(clip.right(), at + px(1.)),
                )
            };
            window.paint_quad(fill(line, p_accent(self.p)));
        }
        if let Some(tip) = &self.overlay.tip {
            self.tip(tip.clone(), window, cx);
        }
        self.heads(window);
        if self.overlay.has_handle
            && let Some(cells) = self.overlay.selected.last()
            && let Some(corner) = frame.corner(*cells)
        {
            let square = Bounds::centered_at(corner, size(px(HANDLE), px(HANDLE)));
            window.paint_quad(fill(square.dilate(px(1.)), self.p.paper));
            window.paint_quad(fill(square, p_accent(self.p)));
        }
    }

    /// A few words beside the pointer.
    fn tip(&self, text: SharedString, window: &mut Window, cx: &mut App) {
        let size = metrics::text_small(cx);
        let run = TextRun {
            len: text.len(),
            font: font(self.painter.family.clone()),
            color: self.p.paper,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text, size, &[run], None);
        let height = (size * 1.4).round();
        let room = gpui_kit::size(line.width() + metrics::S16, height + metrics::S6);
        let at = window.mouse_position();
        let clip = self.frame.clip;
        let mut from = at + point(metrics::S12, metrics::S16);
        if from.x + room.width > clip.right() {
            from.x = at.x - metrics::S12 - room.width;
        }
        let bounds = Bounds::new(from, room);
        window.paint_quad(fill(bounds, p_accent(self.p)).corner_radii(metrics::RADIUS));
        let words = from + point(metrics::S8, metrics::S3);
        let _ = line.paint(words, height, TextAlign::Left, None, window, cx);
    }

    /// What adds and takes whole columns and rows, at the one under the pointer.
    fn heads(&self, window: &mut Window) {
        let (frame, p, zoom) = (self.frame, self.p, self.painter.zoom);
        let accent = p_accent(p);
        if let Some((is_column, lines, by)) = &self.overlay.carried {
            let (first, last) = (*lines.start(), *lines.end());
            let clip = frame.clip;
            let own = match is_column {
                true => Bounds::from_corners(
                    point(frame.x(first) + *by, frame.heads_top(zoom)),
                    point(frame.x(last) + frame.width_of(last) + *by, clip.bottom()),
                ),
                false => Bounds::from_corners(
                    point(clip.left(), frame.y(first) + *by),
                    point(clip.right(), frame.y(last) + frame.height_of(last) + *by),
                ),
            };
            window.paint_quad(fill(own.intersect(&clip), accent.opacity(0.14)));
        }
        let Some(hit) = self.overlay.heads else {
            return;
        };
        let heads = Heads {
            accent,
            paper: p.paper,
            muted: p.muted,
        };
        let circle = |is_column, before, is_open: bool, window: &mut Window| {
            if let Some(center) = frame.add_at(is_column, before, zoom) {
                heads.paint_add(center, is_open, window);
            }
        };
        match hit {
            Hit::AddColumn(before) => circle(true, before, true, window),
            Hit::AddRow(before) => circle(false, before, true, window),
            hit => {
                let Some((is_column, at)) = hit.line(frame.shape.sort) else {
                    return;
                };
                circle(is_column, at, false, window);
                circle(is_column, at + 1, false, window);
                if let Some(grip) = frame.grip(is_column, at, zoom) {
                    let is_taken = matches!(hit, Hit::ColumnGrip(_) | Hit::RowGrip(_));
                    heads.paint_dots(grip, is_taken, window);
                }
            }
        }
    }

    fn pane(
        &self,
        rows: RangeInclusive<u32>,
        columns: RangeInclusive<u32>,
        area: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let area = area.intersect(&self.frame.clip);
        if area.size.width <= Pixels::ZERO || area.size.height <= Pixels::ZERO {
            return;
        }
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            let shape = &self.frame.shape;
            let rows: Vec<_> = rows
                .filter(|row| !shape.rows.is_hidden(*row))
                .map(|row| (row, self.row(row, columns.clone(), window)))
                .collect();
            for (row, cells) in &rows {
                self.backs(*row, cells, window);
            }
            let last = shape.real.0.max(1);
            for (_, cells) in rows.iter().filter(|(row, _)| *row <= last) {
                self.borders(cells, window);
            }
            self.tint(area, window);
            for (row, cells) in &rows {
                self.texts(*row, cells, area, window, cx);
            }
            self.joined(&rows, columns, window, cx);
            self.signs(area, window, cx);
            self.over(area, window);
            self.guests(area, window, cx);
        });
    }

    fn cell(&self, row: u32, column: u32, width: Pixels, window: &Window) -> Rc<Painted> {
        let at = (self.frame.id(), row, column);
        self.painter.cell(self.book, at, width, window)
    }

    fn row(&self, row: u32, columns: RangeInclusive<u32>, window: &Window) -> Vec<Placed> {
        let (frame, shape) = (self.frame, &self.frame.shape);
        let (y, height) = (frame.y(row), frame.height_of(row));
        let mut cells = Vec::new();
        for column in columns.filter(|column| !shape.columns.is_hidden(*column)) {
            let width = frame.width_of(column);
            let rect = Bounds::new(point(frame.x(column), y), size(width, height));
            let merge = shape
                .merges
                .iter()
                .find(|merge| merge.contains(row, column));
            // Its text has the lines that it needs in all of the joined cells.
            let room = match merge {
                Some(merge) if (merge.row, merge.column) == (row, column) => {
                    frame.rect(*merge).size.width
                }
                _ => width,
            };
            cells.push(Placed {
                column,
                rect,
                cell: self.cell(row, column, room, window),
                joined: merge.is_some(),
            });
        }
        cells
    }

    /// The colours behind the cells and the thin lines between them.
    fn backs(&self, row: u32, cells: &[Placed], window: &mut Window) {
        let shape = &self.frame.shape;
        let is_names = shape.sort != Sort::Grid && row == 1;
        let line = line_color(self.p);
        for placed in cells {
            let rect = placed.rect;
            let color = match placed.cell.look.fill {
                // It is there once something is written in it.
                _ if shape.sort != Sort::Grid && row > shape.real.0 => {
                    (row == shape.real.0 + 1).then(|| self.p.panel.opacity(0.6))
                }
                Some(_) if shape.is_past(row, placed.column) => None,
                Some(color) => Some(color),
                None if is_names => Some(names_fill(self.p, shape.sort)),
                None => None,
            };
            if let Some(color) = color {
                window.paint_quad(fill(rect, color));
            }
            if !shape.lines || placed.joined {
                continue;
            }
            // A table is read by rows.
            let across = if shape.sort == Sort::Grid { 1. } else { 0.45 };
            // The cells after those of the grid are quieter.
            let line = match shape.is_past(row, placed.column) {
                true => line.opacity(PAST),
                false => line,
            };
            if color.is_none() || is_names {
                let right = Bounds::from_corners(
                    point(rect.right() - px(1.), rect.top()),
                    rect.bottom_right(),
                );
                window.paint_quad(fill(right, line.alpha(line.a * across)));
                let bottom = Bounds::from_corners(
                    point(rect.left(), rect.bottom() - px(1.)),
                    rect.bottom_right(),
                );
                window.paint_quad(fill(bottom, line));
            }
        }
        for placed in cells.iter().filter(|placed| !placed.joined) {
            let at = (shape.id, row, placed.column);
            let zoom = self.painter.zoom;
            signs::paint(self.book, at, &placed.cell.look, placed.rect, zoom, window);
            sparkline::paint(&placed.cell.chart, placed.rect, zoom, window);
        }
    }

    fn borders(&self, cells: &[Placed], window: &mut Window) {
        let shape = &self.frame.shape;
        let real = cells.iter().filter(|placed| placed.column <= shape.real.1);
        for placed in real.filter(|placed| !placed.joined) {
            paint_borders(
                placed.rect,
                &placed.cell.look.borders,
                self.painter.zoom,
                window,
            );
        }
    }

    fn is_free(&self, row: u32, column: u32, window: &Window) -> bool {
        let shape = &self.frame.shape;
        let joined = || shape.merges.iter().any(|merge| merge.contains(row, column));
        let width = self.frame.width_of(column);
        !joined() && self.cell(row, column, width, window).is_empty()
    }

    /// How far a text can go over the empty cells beside it.
    fn room(&self, row: u32, placed: &Placed, window: &Window) -> Bounds<Pixels> {
        let shape = &self.frame.shape;
        let mut rect = placed.rect;
        let pad = px(2. * PAD * self.painter.zoom);
        let needed = placed.cell.width + pad;
        let align = placed.cell.align();
        if align == Align::Across {
            let mut column = placed.column;
            while column < shape.columns.count
                && self.is_free(row, column + 1, window)
                && self.cell(row, column + 1, Pixels::ZERO, window).look.align == Align::Across
            {
                column += 1;
            }
            let end = self.frame.x(column) + self.frame.width_of(column);
            return Bounds::from_corners(rect.origin, point(end, rect.bottom()));
        }
        let extra = needed - rect.size.width;
        if placed.cell.is_slanted() && extra > Pixels::ZERO {
            // Those beside it are slanted too.
            return rect.extend(match align {
                Align::Right => Edges {
                    left: extra,
                    ..Edges::default()
                },
                Align::Center => Edges {
                    left: extra / 2.,
                    right: extra / 2.,
                    ..Edges::default()
                },
                _ => Edges {
                    right: extra,
                    ..Edges::default()
                },
            });
        }
        if !placed.cell.overflows() || extra <= Pixels::ZERO {
            return rect;
        }
        let (left, right) = match align {
            Align::Right => (extra, Pixels::ZERO),
            Align::Center => (extra / 2., extra / 2.),
            Align::Fill => return rect,
            _ => (Pixels::ZERO, extra),
        };
        let mut free = Pixels::ZERO;
        let mut column = placed.column;
        while free < right && column < shape.columns.count && self.is_free(row, column + 1, window)
        {
            column += 1;
            free += self.frame.width_of(column);
        }
        // Past the last column nothing is in the way.
        rect.size.width += free;
        let (mut free, mut column) = (Pixels::ZERO, placed.column);
        while free < left && column > 1 && self.is_free(row, column - 1, window) {
            column -= 1;
            free += self.frame.width_of(column);
        }
        rect.origin.x -= free;
        rect.size.width += free;
        rect
    }

    fn texts(
        &self,
        row: u32,
        cells: &[Placed],
        area: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // A text that starts in a column before the ones that are seen.
        if let Some(first) = cells.first()
            && first.column > 1
            && first.cell.is_empty()
            && !first.joined
        {
            let from = first.column.saturating_sub(40).max(1);
            for column in (from..first.column).rev() {
                if self.is_free(row, column, window) {
                    continue;
                }
                let width = self.frame.width_of(column);
                let rect = Bounds::new(
                    point(self.frame.x(column), first.rect.top()),
                    size(width, first.rect.size.height),
                );
                let cell = self.cell(row, column, width, window);
                if cell.overflows() && !self.frame.shape.columns.is_hidden(column) {
                    let placed = Placed {
                        column,
                        rect,
                        cell,
                        joined: false,
                    };
                    self.text(row, &placed, area, window, cx);
                }
                break;
            }
        }
        for placed in cells {
            if !placed.joined && !placed.cell.is_empty() {
                self.text(row, placed, area, window, cx);
            }
        }
    }

    fn text(
        &self,
        row: u32,
        placed: &Placed,
        area: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.overlay.written == Some((row, placed.column)) {
            return;
        }
        let room = self.room(row, placed, window);
        let cell = &placed.cell;
        let zoom = self.painter.zoom;
        let is_long =
            cell.width + px(PAD * zoom) > room.size.width || cell.height() > room.size.height;
        // The thin lines do not go through a text.
        let is_over = room.size.width > placed.rect.size.width && !cell.is_slanted();
        if is_over && self.frame.shape.lines {
            let (mut x, back) = (placed.rect.right(), cell.look.fill.unwrap_or(self.p.paper));
            let mut column = placed.column;
            let end = placed.rect.left() + cell.width + px(PAD * zoom);
            while x < end.min(room.right()) && column < self.frame.shape.columns.count {
                let line = Bounds::from_corners(
                    point(x - px(1.), room.top()),
                    point(x, room.bottom() - px(1.)),
                );
                window.paint_quad(fill(line, back));
                column += 1;
                x += self.frame.width_of(column);
            }
        }
        let base = match cell.align() {
            // It stands in its own cell, and only goes over the others.
            Align::Across => room,
            _ => placed.rect,
        };
        if is_long {
            let mask = ContentMask {
                bounds: room.intersect(&area),
            };
            window.with_content_mask(Some(mask), |window| cell.paint(base, zoom, window, cx));
        } else {
            cell.paint(base, zoom, window, cx);
        }
    }

    /// Joined cells are painted whole, from wherever they start.
    fn joined(
        &self,
        rows: &[(u32, Vec<Placed>)],
        columns: RangeInclusive<u32>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (Some((first, _)), Some((last, _))) = (rows.first(), rows.last()) else {
            return;
        };
        let seen = Cells {
            row: *first,
            last_row: *last,
            column: *columns.start(),
            last_column: *columns.end(),
        };
        let shape = &self.frame.shape;
        for merge in shape.merges.iter().filter(|merge| merge.intersects(&seen)) {
            let rect = self.frame.rect(*merge);
            let cell = self.cell(merge.row, merge.column, rect.size.width, window);
            let back = cell.look.fill.unwrap_or(self.p.paper);
            window.paint_quad(fill(rect, back));
            self.tint(rect, window);
            if shape.lines && cell.look.fill.is_none() {
                let color = line_color(self.p);
                window.paint_quad(quad(
                    rect,
                    Pixels::ZERO,
                    transparent_black(),
                    Edges {
                        right: px(1.),
                        bottom: px(1.),
                        ..Edges::default()
                    },
                    color,
                    BorderStyle::Solid,
                ));
            }
            // The borders at the other end are those of the cells there.
            let corner = self.cell(merge.last_row, merge.last_column, rect.size.width, window);
            let own = &cell.look.borders;
            let borders = [
                own[0],
                own[1].or(corner.look.borders[1]),
                own[2].or(corner.look.borders[2]),
                own[3],
            ];
            sparkline::paint(&cell.chart, rect, self.painter.zoom, window);
            paint_borders(rect, &borders, self.painter.zoom, window);
            let mask = ContentMask { bounds: rect };
            window.with_content_mask(Some(mask), |window| {
                cell.paint(rect, self.painter.zoom, window, cx);
            });
        }
    }

    /// What was found or changed, behind the texts of a part of the cells.
    fn tint(&self, area: Bounds<Pixels>, window: &mut Window) {
        let (p, overlay, frame) = (self.p, self.overlay, self.frame);
        let mut paint = |rect: Bounds<Pixels>, color: Hsla| {
            let rect = rect.intersect(&area);
            if rect.size.width > Pixels::ZERO && rect.size.height > Pixels::ZERO {
                window.paint_quad(fill(rect, color));
            }
        };
        let changed: Hsla = rgb(if p.dark { 0x7a5cff } else { 0x8b6cff }).into();
        for cells in &overlay.changed {
            paint(frame.rect(*cells), changed.opacity(0.16));
        }
        // Where a page starts, and what is printed of a grid.
        let (paper, size) = (&overlay.paper, frame.shape.size());
        let mut dashes = |rect: Bounds<Pixels>, is_row: bool| {
            let (at, end) = match is_row {
                true => (rect.left(), rect.right()),
                false => (rect.top(), rect.bottom()),
            };
            let step = px(8.);
            let from = match is_row {
                true => area.left().max(at),
                false => area.top().max(at),
            };
            let to = match is_row {
                true => area.right().min(end),
                false => area.bottom().min(end),
            };
            let mut at = at + step * ((from - at) / step).floor();
            while at < to {
                let dash = match is_row {
                    true => Bounds::new(
                        point(at, rect.top() - px(1.)),
                        gpui_kit::size(px(5.), px(1.5)),
                    ),
                    false => Bounds::new(
                        point(rect.left() - px(1.), at),
                        gpui_kit::size(px(1.5), px(5.)),
                    ),
                };
                paint(dash, p.muted);
                at += step;
            }
        };
        let printed = paper.area.and_then(|area| area.within(size.0, size.1));
        let whole = printed.unwrap_or(Cells {
            last_row: size.0,
            last_column: size.1,
            ..Cells::cell(1, 1)
        });
        for row in paper
            .rows
            .range(whole.row + 1..=whole.last_row.max(whole.row + 1))
        {
            dashes(
                frame.rect(Cells {
                    row: *row,
                    last_row: *row,
                    ..whole
                }),
                true,
            );
        }
        for column in paper
            .columns
            .range(whole.column + 1..=whole.last_column.max(whole.column + 1))
        {
            dashes(
                frame.rect(Cells {
                    column: *column,
                    last_column: *column,
                    ..whole
                }),
                false,
            );
        }
        if printed.is_some() {
            let rect = frame.rect(whole);
            dashes(rect, true);
            dashes(rect, false);
            dashes(Bounds::new(rect.bottom_left(), rect.size), true);
            dashes(Bounds::new(rect.top_right(), rect.size), false);
        }
        for (row, column) in &overlay.found {
            let now = overlay.found_now == Some((*row, *column));
            let strength = if now { 0.9 } else { 0.4 };
            let rect = frame.rect(frame.shape.joined(*row, *column));
            paint(rect, p.highlight.opacity(strength));
        }
    }

    /// What the cells of questions and documents say beside their texts.
    fn signs(&self, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let (p, zoom) = (self.p, self.painter.zoom);
        let (side, pad) = (px(12. * zoom).round(), px(PAD * zoom));
        for ((row, column), sign) in &self.overlay.signs {
            let cell = (*row, *column);
            let rect = self.frame.rect(Cells::cell(cell.0, cell.1));
            if !rect.intersects(&area) || self.overlay.written == Some(cell) {
                continue;
            }
            let (glyph, ink) = sign.look(p);
            let there = self.cell(cell.0, cell.1, rect.size.width, window);
            if *sign == Sign::NotFound {
                let color = p.muted.opacity(0.85);
                let text = self.painter.quiet(tr("answer-not-found"), color, window);
                let mask = ContentMask {
                    bounds: rect.intersect(&area),
                };
                window.with_content_mask(Some(mask), |window| {
                    text.paint(rect, zoom, window, cx);
                });
                continue;
            }
            // One that stands for the answer is where it will be, and the others
            // are away from it.
            let is_right = there.align() == Align::Right;
            let is_first = matches!(
                sign,
                Sign::Question
                    | Sign::Key
                    | Sign::Related
                    | Sign::Document(_)
                    | Sign::ToAsk
                    | Sign::Waiting
                    | Sign::AtWork
            ) && !(is_right && row > &1);
            let line = there.line_height().max(side);
            let free = (rect.size.height - line).max(Pixels::ZERO);
            let y = match (sign, there.look.vertical) {
                (Sign::Question | Sign::Key | Sign::Related, _) => rect.center().y,
                (_, up) => {
                    let edge = (free / 2.).min(px(4. * zoom));
                    rect.top() + edge + (free - edge * 2.) * up + line / 2.
                }
            };
            let x = match is_first || is_right {
                true => rect.left() + pad,
                false => rect.right() - pad - side,
            };
            let at = Bounds::new(point(x, (y - side / 2.).round()), size(side, side));
            if at.right() > rect.right() {
                continue;
            }
            if !is_first && !there.is_empty() {
                let back = match there.look.fill {
                    Some(color) => color,
                    None => p.paper,
                };
                let over = at.dilate(px(2.)).intersect(&rect.dilate(px(-1.)));
                window.paint_quad(fill(over, back));
            }
            let mask = ContentMask {
                bounds: rect.intersect(&area),
            };
            window.with_content_mask(Some(mask), |window| {
                let same = TransformationMatrix::unit();
                let _ = window.paint_svg(at, glyph.into(), None, same, ink, cx);
            });
        }
    }

    /// What is selected, wrong or used by a formula.
    fn over(&self, area: Bounds<Pixels>, window: &mut Window) {
        let (p, overlay, frame) = (self.p, self.overlay, self.frame);
        let accent = p_accent(p);
        let active = overlay
            .active
            .map(|(row, column)| frame.shape.joined(row, column));
        let many = overlay.selected.len() > 1
            || overlay
                .selected
                .first()
                .is_some_and(|cells| Some(*cells) != active);
        if many {
            let shade = accent.opacity(if p.dark { 0.28 } else { 0.12 });
            for cells in &overlay.selected {
                let rect = frame.rect(*cells);
                // The cell where one types stays clear.
                match active.map(|active| frame.rect(active)) {
                    Some(hole) if rect.intersects(&hole) => {
                        for part in around(rect, hole) {
                            window.paint_quad(fill(part, shade));
                        }
                    }
                    _ => window.paint_quad(fill(rect, shade)),
                }
            }
        }
        for outline in &overlay.outlines {
            let rect = frame.rect(outline.cells);
            if outline.filled {
                window.paint_quad(fill(rect, outline.color.opacity(0.10)));
            }
            let style = match outline.dashed {
                true => BorderStyle::Dashed,
                false => BorderStyle::Solid,
            };
            window.paint_quad(quad(
                grown(rect),
                Pixels::ZERO,
                transparent_black(),
                px(2.),
                outline.color,
                style,
            ));
        }
        let line = if overlay.has_focus {
            accent
        } else {
            p.muted.opacity(0.6)
        };
        if many && let Some(cells) = overlay.selected.last() {
            window.paint_quad(quad(
                grown(frame.rect(*cells)),
                Pixels::ZERO,
                transparent_black(),
                px(1.),
                line,
                BorderStyle::Solid,
            ));
        }
        if let Some(active) = active {
            window.paint_quad(quad(
                grown(frame.rect(active)),
                Pixels::ZERO,
                transparent_black(),
                px(2.),
                line,
                BorderStyle::Solid,
            ));
        }
        for ((row, column), mark) in &overlay.marks {
            let rect = frame.rect(frame.shape.joined(*row, *column));
            if !rect.intersects(&area) {
                continue;
            }
            let color: Hsla = match mark {
                Mark::Comment => rgb(0xca5010).into(),
                Mark::Wrong => rgb(0xd13438).into(),
                Mark::Warning => rgb(0xe3a008).into(),
            };
            let side = px(6. * self.painter.zoom.max(0.8));
            let (corner, inwards) = match mark {
                Mark::Comment => (point(rect.right() - px(1.), rect.top()), -side),
                _ => (rect.origin, side),
            };
            triangle(
                [
                    corner,
                    corner + point(inwards, Pixels::ZERO),
                    corner + point(Pixels::ZERO, side),
                ],
                color,
                window,
            );
        }
    }

    /// Where others are, and who they are.
    fn guests(&self, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        for guest in &self.overlay.guests {
            let cells = guest.cells;
            let cells = match (cells.row, cells.column) == (cells.last_row, cells.last_column) {
                true => self.frame.shape.joined(cells.row, cells.column),
                false => cells,
            };
            let rect = self.frame.rect(cells);
            if !rect.intersects(&area) {
                continue;
            }
            window.paint_quad(quad(
                grown(rect),
                Pixels::ZERO,
                guest.color.opacity(0.08),
                px(2.),
                guest.color,
                BorderStyle::Solid,
            ));
            if !is_pointed_at(rect.intersect(&area), window) && !guest.has_moved {
                continue;
            }
            let name = guest.name.clone();
            let run = TextRun {
                len: name.len(),
                font: font(self.painter.family.clone()),
                color: white(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(name, px(11.), &[run], None);
            let tag = size(line.width() + px(8.), px(16.));
            // Above the cells, or below them at the edge of the page.
            let above = rect.top() - tag.height;
            let top = match above < area.top() {
                true => rect.bottom(),
                false => above,
            };
            let left = rect.left().min(area.right() - tag.width).max(area.left());
            let tag = Bounds::new(point(left, top), tag);
            window.paint_quad(fill(tag, guest.color).corner_radii(px(3.)));
            let at = tag.origin + point(px(4.), Pixels::ZERO);
            _ = line.paint(at, tag.size.height, TextAlign::Left, None, window, cx);
        }
    }

    /// The letters of a grid.
    fn letters(&self, window: &mut Window, cx: &mut App) {
        let (frame, shape, p) = (self.frame, &self.frame.shape, self.p);
        let heads = frame.heads_top(self.painter.zoom);
        if shape.column_groups.is_empty() {
            let space = Bounds::from_corners(
                point(frame.left, frame.head),
                point(frame.clip.right(), heads),
            );
            window.paint_quad(fill(space, p.paper));
        }
        if shape.sort != Sort::Grid {
            return;
        }
        let (top, bottom) = (frame.head, frame.letters_bottom());
        let (left, body) = (frame.numbers_right(), frame.body().x);
        // Groups have the space in their ground.
        let top = if shape.column_groups.is_empty() {
            heads
        } else {
            top
        };
        let row = Bounds::from_corners(point(frame.left, top), point(frame.clip.right(), bottom));
        window.paint_quad(fill(row, p.panel));
        let outside = Bounds::from_corners(row.origin, point(row.right(), heads));
        self.outside(outside, window);
        let paint =
            |columns: RangeInclusive<u32>, from: Pixels, window: &mut Window, cx: &mut App| {
                let area =
                    Bounds::from_corners(point(from, top), point(frame.clip.right(), bottom));
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                    for column in columns.filter(|column| !shape.columns.is_hidden(*column)) {
                        let rect = Bounds::from_corners(
                            point(frame.x(column), heads),
                            point(frame.x(column) + frame.width_of(column), bottom),
                        );
                        let selected = self
                            .overlay
                            .selected
                            .iter()
                            .any(|cells| (cells.column..=cells.last_column).contains(&column));
                        let past = column > shape.real.1;
                        self.head(
                            rect,
                            Pixels::ZERO,
                            column_name(column).into(),
                            selected,
                            past,
                            window,
                            cx,
                        );
                        // Hidden ones after this leave a mark.
                        if column < shape.columns.count && shape.columns.is_hidden(column + 1) {
                            self.gap(
                                Bounds::from_corners(
                                    point(rect.right() - px(3.), rect.top() + px(3.)),
                                    rect.bottom_right() - point(Pixels::ZERO, px(3.)),
                                ),
                                window,
                            );
                        }
                    }
                    self.column_groups(window);
                });
            };
        paint(frame.columns(), body, window, cx);
        if frame.frozen.1 > 0 {
            paint(1..=frame.frozen.1, left, window, cx);
        }
        let rows_left = frame.rows_left();
        for outside in [
            Bounds::from_corners(point(frame.left, top), point(left, heads)),
            Bounds::from_corners(point(frame.left, heads), point(rows_left, bottom)),
        ] {
            self.outside(outside, window);
        }
        let corner = Bounds::from_corners(point(rows_left, heads), point(left, bottom));
        window.paint_quad(fill(corner, p.panel));
        self.rules(corner, window);
        for is_column in [true, false] {
            for (level, room) in frame.levels(is_column, self.painter.zoom) {
                self.level(level, room, window, cx);
            }
        }
    }

    /// The ground of the groups, which are no part of the cells.
    fn outside(&self, room: Bounds<Pixels>, window: &mut Window) {
        if room.size.width > Pixels::ZERO && room.size.height > Pixels::ZERO {
            let p = self.p;
            window.paint_quad(fill(room, p.panel));
            self.rules(room, window);
        }
    }

    /// A small button in the ground of the groups.
    fn key(&self, room: Bounds<Pixels>, window: &mut Window) {
        let p = self.p;
        let is_hovered = room.contains(&window.mouse_position());
        window.paint_quad(quad(
            room,
            px(3.),
            if is_hovered { p.hover } else { p.paper },
            px(1.),
            p.muted.opacity(0.6),
            BorderStyle::Solid,
        ));
    }

    /// The number of a depth of the groups.
    fn level(&self, level: u8, room: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        self.key(room, window);
        let text = SharedString::from(level.to_string());
        let run = TextRun {
            len: text.len(),
            font: font(self.painter.family.clone()),
            color: self.p.ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let points = px(10. * self.painter.zoom);
        let line = window.text_system().shape_line(text, points, &[run], None);
        let at = point(room.center().x - line.width() / 2., room.top());
        let _ = line.paint(at, room.size.height, TextAlign::Left, None, window, cx);
    }

    fn rules(&self, rect: Bounds<Pixels>, window: &mut Window) {
        window.paint_quad(quad(
            rect,
            Pixels::ZERO,
            transparent_black(),
            Edges {
                right: px(1.),
                bottom: px(1.),
                ..Edges::default()
            },
            self.p.border,
            BorderStyle::Solid,
        ));
    }

    fn gap(&self, rect: Bounds<Pixels>, window: &mut Window) {
        window.paint_quad(fill(rect, self.p.muted.opacity(0.7)));
    }

    /// A letter or a number at the side, in the middle of what is after the `space`.
    fn head(
        &self,
        rect: Bounds<Pixels>,
        space: Pixels,
        text: SharedString,
        selected: bool,
        past: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let p = self.p;
        if selected {
            window.paint_quad(fill(rect, p.selection));
        }
        self.rules(rect, window);
        let size = px(11.5 * self.painter.zoom);
        let mut font = font(self.painter.family.clone());
        if selected {
            font.weight = FontWeight::SEMIBOLD;
        }
        let run = TextRun {
            len: text.len(),
            font,
            color: match (selected, past) {
                (true, _) => p.accent_ink,
                (false, true) => p.muted.opacity(PAST),
                (false, false) => p.muted,
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(text, size, &[run], None);
        let height = (size * 1.4).round();
        let at = point(
            rect.center().x + (space - line.width()) / 2.,
            rect.top() + (rect.size.height - height) / 2.,
        );
        let _ = line.paint(at, height, TextAlign::Left, None, window, cx);
    }

    fn numbers(&self, window: &mut Window, cx: &mut App) {
        let (frame, shape, p) = (self.frame, &self.frame.shape, self.p);
        let (left, right) = (frame.left, frame.numbers_right());
        let (top, body) = (frame.letters_bottom(), frame.body().y);
        let whole = Bounds::from_corners(point(left, top), point(right, frame.clip.bottom()));
        window.paint_quad(fill(whole, p.panel));
        let outside =
            Bounds::from_corners(point(left, top), point(frame.rows_left(), whole.bottom()));
        self.outside(outside, window);
        let paint = |rows: RangeInclusive<u32>, from: Pixels, window: &mut Window, cx: &mut App| {
            let area = Bounds::from_corners(point(left, from), point(right, frame.clip.bottom()));
            window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                for row in rows.filter(|row| !shape.rows.is_hidden(*row)) {
                    let rect = Bounds::new(
                        point(frame.rows_left(), frame.y(row)),
                        size(right - frame.rows_left(), frame.height_of(row)),
                    );
                    let selected = self.overlay.selected.iter();
                    let selected = selected
                        .clone()
                        .any(|cells| (cells.row..=cells.last_row).contains(&row));
                    // The names of a table are no record.
                    let text = match shape.sort != Sort::Grid && row == 1 {
                        true => SharedString::default(),
                        false if row > shape.real.0 && shape.sort != Sort::Grid => {
                            if row == shape.real.0 + 1 { "+" } else { "" }.into()
                        }
                        false => row.to_string().into(),
                    };
                    self.head(
                        rect,
                        px(SPACE as f32),
                        text,
                        selected,
                        row > shape.real.0,
                        window,
                        cx,
                    );
                    // The dots to move a row have the same place.
                    let hit = self.overlay.heads.and_then(|hit| hit.line(shape.sort));
                    let has_dots = hit == Some((false, row));
                    let mut signs = self.overlay.row_signs.iter();
                    if let Some((_, sign)) = signs.find(|(of, _)| *of == row && !has_dots) {
                        let (glyph, ink) = sign.look(p);
                        let side = px(11. * self.painter.zoom).round();
                        let at = point(rect.left() + px(3.), (rect.center().y - side / 2.).round());
                        let at = Bounds::new(at, size(side, side));
                        let same = TransformationMatrix::unit();
                        let _ = window.paint_svg(at, glyph.into(), None, same, ink, cx);
                    }
                    if row < shape.rows.count && shape.rows.is_hidden(row + 1) {
                        self.gap(
                            Bounds::from_corners(
                                point(rect.left() + px(4.), rect.bottom() - px(3.)),
                                rect.bottom_right() - point(px(4.), Pixels::ZERO),
                            ),
                            window,
                        );
                    }
                }
                self.row_groups(window);
            });
        };
        paint(frame.rows(), body, window, cx);
        if frame.frozen.0 > 0 {
            paint(1..=frame.frozen.0, top, window, cx);
        }
        // Beside the names, as a report has no letters.
        if shape.sort != Sort::Grid {
            for (level, room) in frame.levels(false, self.painter.zoom) {
                self.level(level, room, window, cx);
            }
        }
    }

    fn row_groups(&self, window: &mut Window) {
        for group in groups(&self.frame.shape.row_groups) {
            let (line, sign) = row_group(self.frame, group, self.painter.zoom);
            let tick = Bounds::new(line.origin, size(px(5.), px(1.)));
            self.group([line, tick], sign, group.folded, window);
        }
    }

    fn column_groups(&self, window: &mut Window) {
        for group in groups(&self.frame.shape.column_groups) {
            let (line, sign) = column_group(self.frame, group, self.painter.zoom);
            let tick = Bounds::new(line.origin, size(px(1.), px(5.)));
            self.group([line, tick], sign, group.folded, window);
        }
    }

    fn group(
        &self,
        lines: [Bounds<Pixels>; 2],
        sign: Bounds<Pixels>,
        folded: bool,
        window: &mut Window,
    ) {
        let p = self.p;
        if !folded {
            for line in lines {
                window.paint_quad(fill(line, p.muted));
            }
        }
        self.key(sign, window);
        let center = sign.center();
        let half = sign.size.width / 2. - px(3.5);
        let bar =
            |a: Pixels, b: Pixels| Bounds::from_corners(center - point(a, b), center + point(a, b));
        window.paint_quad(fill(bar(half, px(0.5)), p.ink));
        if folded {
            window.paint_quad(fill(bar(px(0.5), half), p.ink));
        }
    }

    /// The line around the whole section.
    fn border(&self, window: &mut Window) {
        let frame = self.frame;
        let (mut rows, columns) = frame.shape.real;
        if frame.shape.sort != Sort::Grid {
            rows = frame.shape.rows.count;
        }
        let end = frame.rect(Cells::cell(rows, columns)).bottom_right();
        let top = match frame.shape.column_groups.is_empty() {
            true => frame.heads_top(self.painter.zoom),
            false => frame.head,
        };
        let rect = Bounds::from_corners(point(frame.left, top), point(end.x, end.y));
        window.paint_quad(quad(
            rect,
            Pixels::ZERO,
            transparent_black(),
            px(1.),
            self.p.border,
            BorderStyle::Solid,
        ));
        let is_busy = |cell: &(u32, u32)| frame.shape.filters.contains(cell);
        for cell in frame.shape.headings.iter().flat_map(|names| names.iter()) {
            self.menu_sign(cell, is_busy(&cell), window);
        }
        if frame.shape.sort != Sort::Grid {
            for column in 1..=columns {
                let cell = (1, column);
                let rect = frame.rect(Cells::cell(1, column));
                if is_busy(&cell) || rect.contains(&window.mouse_position()) {
                    self.menu_sign(cell, is_busy(&cell), window);
                }
            }
        }
    }

    /// What says that the name of a column opens something.
    fn menu_sign(&self, (row, column): (u32, u32), busy: bool, window: &mut Window) {
        let rect = self.frame.rect(Cells::cell(row, column));
        if !self.frame.room_of(row, column).intersects(&rect) {
            return;
        }
        let center = point(rect.right() - px(11.), rect.center().y);
        let back = Bounds::centered_at(center, size(px(16.), px(16.)));
        let p = self.p;
        let (color, ink) = match busy {
            true => (p.accent, white()),
            false => (p.hover, p.ink),
        };
        window.paint_quad(fill(back, color).corner_radii(px(3.)));
        triangle(
            [
                center + point(px(-3.5), px(-1.5)),
                center + point(px(3.5), px(-1.5)),
                center + point(Pixels::ZERO, px(2.5)),
            ],
            ink,
            window,
        );
    }
}

/// The line beside a group of rows, and the square that folds it.
pub(crate) fn row_group(
    frame: &GridFrame,
    group: Group,
    zoom: f32,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let x = frame.left + px((f32::from(group.level) - 0.5) * LEVEL as f32 * zoom);
    let rows = &frame.shape.rows;
    let (from, to) = (
        frame.y(group.first),
        frame.y(group.last) + frame.height_of(group.last),
    );
    let after = rows.visible((group.last + 1).min(rows.count), true);
    let middle = frame.y(after) + frame.height_of(after) / 2.;
    let line = Bounds::from_corners(
        point(x - px(0.5), from + px(3.)),
        point(x + px(0.5), middle.max(to)),
    );
    let side = px(14. * zoom);
    (
        line,
        Bounds::centered_at(point(x, middle), size(side, side)),
    )
}

pub(crate) fn column_group(
    frame: &GridFrame,
    group: Group,
    zoom: f32,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let y = frame.head + px((f32::from(group.level) - 0.5) * LEVEL as f32 * zoom);
    let columns = &frame.shape.columns;
    let (from, to) = (
        frame.x(group.first),
        frame.x(group.last) + frame.width_of(group.last),
    );
    let after = columns.visible((group.last + 1).min(columns.count), true);
    let middle = frame.x(after) + frame.width_of(after) / 2.;
    let line = Bounds::from_corners(
        point(from + px(3.), y - px(0.5)),
        point(middle.max(to), y + px(0.5)),
    );
    let side = px(14. * zoom);
    (
        line,
        Bounds::centered_at(point(middle, y), size(side, side)),
    )
}

/// The lane of a group that is open, along its line, which folds it too.
pub(crate) fn lane(is_column: bool, line: Bounds<Pixels>, zoom: f32) -> Bounds<Pixels> {
    let half = px(LEVEL as f32 * zoom / 2.);
    match is_column {
        true => Bounds::from_corners(
            point(line.left(), line.center().y - half),
            point(line.right(), line.center().y + half),
        ),
        false => Bounds::from_corners(
            point(line.center().x - half, line.top()),
            point(line.center().x + half, line.bottom()),
        ),
    }
}

pub(crate) fn p_accent(p: Palette) -> Hsla {
    if p.dark { p.accent_ink } else { p.accent }
}

fn triangle(corners: [Point<Pixels>; 3], color: Hsla, window: &mut Window) {
    let mut path = PathBuilder::fill();
    path.add_polygon(&corners, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// Over the thin line that is above and at the left of a cell.
fn grown(rect: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::from_corners(rect.origin - point(px(1.), px(1.)), rect.bottom_right())
}

/// What is left of a rectangle around another one.
fn around(rect: Bounds<Pixels>, hole: Bounds<Pixels>) -> [Bounds<Pixels>; 4] {
    let hole = rect.intersect(&hole);
    [
        Bounds::from_corners(rect.origin, point(rect.right(), hole.top())),
        Bounds::from_corners(point(rect.left(), hole.bottom()), rect.bottom_right()),
        Bounds::from_corners(point(rect.left(), hole.top()), hole.bottom_left()),
        Bounds::from_corners(hole.top_right(), point(rect.right(), hole.bottom())),
    ]
}

/// Each border stands on the line between two cells.
fn paint_borders(
    rect: Bounds<Pixels>,
    borders: &[Option<Border>; 4],
    zoom: f32,
    window: &mut Window,
) {
    for (side, border) in borders.iter().enumerate() {
        let Some(border) = border else { continue };
        let width = (border.width * zoom.clamp(0.8, 1.5)).round().max(1.);
        let (before, after) = ((width / 2.).ceil(), (width / 2.).floor());
        let across = |y: Pixels| {
            Bounds::from_corners(
                point(rect.left() - px(before), y - px(before)),
                point(rect.right() + px(after), y + px(after)),
            )
        };
        let down = |x: Pixels| {
            Bounds::from_corners(
                point(x - px(before), rect.top() - px(before)),
                point(x + px(after), rect.bottom() + px(after)),
            )
        };
        let line = match side {
            0 => across(rect.top()),
            1 => down(rect.right()),
            2 => across(rect.bottom()),
            _ => down(rect.left()),
        };
        let is_across = side % 2 == 0;
        match border.line {
            Line::Solid => window.paint_quad(fill(line, border.color)),
            Line::Double => {
                let third = px((width / 3.).max(1.));
                let (mut one, mut other) = (line, line);
                if is_across {
                    one.size.height = third;
                    other.origin.y = line.bottom() - third;
                    other.size.height = third;
                } else {
                    one.size.width = third;
                    other.origin.x = line.right() - third;
                    other.size.width = third;
                }
                window.paint_quad(fill(one, border.color));
                window.paint_quad(fill(other, border.color));
            }
            Line::Dotted | Line::Dashed => {
                let (dash, gap) = if border.line == Line::Dotted {
                    (1., 2.)
                } else {
                    (4., 3.)
                };
                let length = if is_across {
                    line.size.width
                } else {
                    line.size.height
                };
                let mut at = 0.;
                while px(at) < length {
                    let mut part = line;
                    let long = px(dash).min(length - px(at));
                    if is_across {
                        part.origin.x += px(at);
                        part.size.width = long;
                    } else {
                        part.origin.y += px(at);
                        part.size.height = long;
                    }
                    window.paint_quad(fill(part, border.color));
                    at += dash + gap;
                }
            }
        }
    }
}
