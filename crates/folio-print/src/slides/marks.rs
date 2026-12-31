//! Notes, circles and frames, and the cells of a table that they point at.

use std::ops::Range;

use folio_format::{BlockAlignment, ColumnAlignment, Kind as Block};
use slide_format::{Kind, Thing};

use super::{CELL_PAD_X, CELL_PAD_Y, Layout, Of, PlacedCell, TableGrid, parts, row_height};
use crate::{Rect, pagination::Flow};

impl TableGrid {
    /// Every cell that is not joined to another one.
    fn placed(&self, source: &str, accent: [u8; 3], ink: [u8; 3]) -> Vec<PlacedCell> {
        let document = folio_format::parse(source);
        let mut placed = Vec::new();
        let mut first = 0;
        for table in folio_format::table::tables(&document) {
            let grid = folio_format::table::grid(table);
            let columns = folio_format::table::columns(&grid);
            for (index, row) in grid.iter().enumerate() {
                for cell in row {
                    let row = first + index;
                    let side = |of: &[f32], at: usize| of.get(at).copied();
                    let (Some(left), Some(right), Some(top), Some(bottom)) = (
                        side(&self.columns, cell.column),
                        side(&self.columns, cell.column + cell.columns),
                        side(&self.rows, row),
                        side(&self.rows, row + cell.rows),
                    ) else {
                        continue;
                    };
                    let rect = Rect {
                        left,
                        top,
                        width: right - left,
                        height: bottom - top,
                    };
                    let look = cell.look;
                    placed.push(PlacedCell {
                        covers: (cell.rows, cell.columns),
                        look,
                        ink: look.ink(accent, parts::INK).unwrap_or(ink),
                        row,
                        column: cell.column,
                        source: folio_format::table::cell_content(cell.node),
                        rect,
                        inner: grown(rect, -CELL_PAD_X, -CELL_PAD_Y),
                        is_header: cell.node.kind() == Block::HeaderCell,
                        alignment: match cell.alignment(&columns) {
                            ColumnAlignment::Left => None,
                            ColumnAlignment::Center => Some(BlockAlignment::Center),
                            ColumnAlignment::Right => Some(BlockAlignment::Right),
                        },
                    });
                }
            }
            first += grid.len();
        }
        placed
    }

    /// The room of `C4` or `C4:E4`. The rows and the columns can have other numbers in the sheet
    /// that they come from, where some of them are hidden.
    pub(super) fn cells(
        &self,
        on: &str,
        there: impl Fn(u32, u32, bool) -> Option<Range<usize>>,
    ) -> Option<Rect> {
        let (first, last) = on.split_once(':').unwrap_or((on, on));
        let (a, b) = (address(first)?, address(last)?);
        self.between(
            there(a.0.min(b.0), a.0.max(b.0), true)?,
            there(a.1.min(b.1), a.1.max(b.1), false)?,
        )
    }

    pub(super) fn between(&self, columns: Range<usize>, rows: Range<usize>) -> Option<Rect> {
        let (left, right) = (
            self.columns.get(columns.start)?,
            self.columns.get(columns.end)?,
        );
        let (top, bottom) = (self.rows.get(rows.start)?, self.rows.get(rows.end)?);
        Some(Rect {
            left: *left,
            top: *top,
            width: right - left,
            height: bottom - top,
        })
    }
}

/// The column and the row of `C4`, from one.
fn address(text: &str) -> Option<(u32, u32)> {
    let letters = text.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let (column, row) = text.split_at(text.len() - letters.len());
    if column.is_empty() || column.len() > 3 {
        return None;
    }
    let column = column.bytes().fold(0, |sum, letter| {
        sum * 26 + u32::from(letter.to_ascii_uppercase() - b'A') + 1
    });
    let row = row.parse().ok().filter(|row| *row > 0)?;
    Some((column, row))
}

fn grown(rect: Rect, x: f32, y: f32) -> Rect {
    Rect {
        left: rect.left - x,
        top: rect.top - y,
        width: rect.width + 2. * x,
        height: rect.height + 2. * y,
    }
}

fn shared(a: Rect, b: Rect) -> f32 {
    let width = (a.left + a.width).min(b.left + b.width) - a.left.max(b.left);
    let height = (a.top + a.height).min(b.top + b.height) - a.top.max(b.top);
    width.max(0.) * height.max(0.)
}

impl<'a> Layout<'a> {
    /// Rows share the height that the table has beyond what it needs.
    pub(super) fn measure_table(&mut self, thing: &Thing, room: Rect) {
        let Some(section) = self.texts.get(&Of::Thing(thing.id)) else {
            return;
        };
        let mut columns = Vec::new();
        let mut heights = Vec::new();
        for block in &section.blocks {
            let Flow::Table { rows, .. } = &block.flow else {
                continue;
            };
            for row in rows {
                heights.push(row_height(row));
                columns.extend(&row.edges);
            }
        }
        columns.sort_by(f32::total_cmp);
        columns.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        let more =
            (room.height - heights.iter().sum::<f32>()).max(0.) / heights.len().max(1) as f32;
        let mut top = room.top;
        let mut rows = vec![top];
        for height in heights {
            top += height + more;
            rows.push(top);
        }
        let columns = columns.iter().map(|x| room.left + x).collect();
        let grid = TableGrid { columns, rows };
        let look = self.looks[&thing.id].at(room);
        let cells = grid.placed(&thing.lines.join("\n"), self.style.accent, look.ink);
        if let Some(placed) = self.things.iter_mut().find(|placed| placed.id == thing.id) {
            placed.cells = cells;
            placed.text = Some(look);
        }
        self.tables.insert(thing.id, grid);
    }

    /// The room of what a mark points at.
    pub(super) fn target(&self, ground: &Thing, mark: &Thing) -> Option<Rect> {
        let on = mark.attributes.get("on")?;
        if let Some(shown) = self.shown(ground.id) {
            return self.target_in(ground.id, shown, on);
        }
        let own = |first: u32, last: u32, _| Some(first as usize - 1..last as usize);
        self.tables.get(&ground.id)?.cells(on, own)
    }

    pub(super) fn put_mark(&mut self, ground: &Thing, mark: &'a Thing, inner: Rect) {
        let target = self.target(ground, mark);
        let is_known = ground.kind == Kind::Table || self.shown(ground.id).is_some();
        if let (Some(on), true, None) = (mark.attributes.get("on"), is_known, target) {
            let ground = self.name(ground);
            let message = format!("there is no `{on}` in {ground}, so the mark is not shown");
            self.problem(mark, message);
            return;
        }
        match (&mark.kind, target) {
            (Kind::Circle, Some(target)) => self.put(mark, grown(target, 3., 1.)),
            (Kind::Frame, Some(target)) => self.put(mark, grown(target, 1., 1.)),
            _ if mark.is_placed() => self.put_there(mark, (inner.left, inner.top)),
            (Kind::Note, target) => self.free_notes.push((mark, target, inner)),
            _ => {}
        }
    }

    /// A free place for a note near what it points at.
    pub(super) fn beside(&self, note: &Thing, target: Option<Rect>, ground: Rect) -> Rect {
        let width = self.widths[&note.id];
        let height = self.needs(note);
        let near = target.unwrap_or(Rect {
            left: ground.left + ground.width / 2.,
            top: ground.top + ground.height / 2.,
            width: 0.,
            height: 0.,
        });
        let texts = self.words();
        let (page_width, page_height) = (self.style.width, self.style.height);
        let mut best: Option<(f32, Rect)> = None;
        for distance in [18., 40., 70., 110.] {
            for (x, y) in [
                (1., 0.),
                (-1., 0.),
                (0., 1.),
                (0., -1.),
                (1., 1.),
                (1., -1.),
                (-1., 1.),
                (-1., -1.),
            ] {
                let rect = Rect {
                    left: near.left + near.width / 2. - width / 2.
                        + x * (near.width / 2. + distance + width / 2.),
                    top: near.top + near.height / 2. - height / 2.
                        + y * (near.height / 2. + distance + height / 2.),
                    width,
                    height,
                };
                let is_out = rect.left < 8.
                    || rect.top < 8.
                    || rect.left + width > page_width - 8.
                    || rect.top + height > page_height - 8.;
                if is_out {
                    continue;
                }
                // Words that the note or its arrow would cover cost more than a long way.
                let center =
                    |rect: Rect| (rect.left + rect.width / 2., rect.top + rect.height / 2.);
                let covers: f32 = texts.iter().map(|text| shared(*text, rect)).sum();
                let crossed = texts.iter().filter(|text| {
                    shared(**text, near) == 0. && crosses(**text, center(rect), center(near))
                });
                let cost = distance
                    + covers * 4.
                    + shared(near, rect) * 40.
                    + if target.is_some() {
                        crossed.count() as f32 * 60.
                    } else {
                        0.
                    };
                if best.is_none_or(|(least, _)| cost < least) {
                    best = Some((cost, rect));
                }
            }
        }
        best.map_or(
            Rect {
                left: near.left,
                top: near.top,
                width,
                height,
            },
            |(_, rect)| rect,
        )
    }

    /// Where there is something to read.
    fn words(&self) -> Vec<Rect> {
        let mut texts = Vec::new();
        for (id, grid) in &self.tables {
            let Some(section) = self.texts.get(&Of::Thing(*id)) else {
                continue;
            };
            let mut row_index = 0;
            for block in &section.blocks {
                let Flow::Table { rows, .. } = &block.flow else {
                    continue;
                };
                for row in rows {
                    for cell in &row.cells {
                        let Some(text) = &cell.text else { continue };
                        let left = grid.columns[0] + cell.left + row.pad_x;
                        for line in &text.lines {
                            texts.push(Rect {
                                left: left + line.bounds.left,
                                top: grid.rows[row_index],
                                width: line.bounds.width,
                                height: grid.rows[row_index + 1] - grid.rows[row_index],
                            });
                        }
                    }
                    row_index += 1;
                }
            }
        }
        for thing in self.slide.root.all() {
            if thing.kind.is_group() || thing.kind == Kind::Table {
                continue;
            }
            let placed = self.things.iter().find(|placed| placed.id == thing.id);
            texts.extend(
                placed
                    .filter(|_| !thing.kind.is_ground())
                    .map(|placed| placed.rect),
            );
        }
        texts
    }
}

/// Whether the straight way between two points goes through a box.
fn crosses(rect: Rect, from: (f32, f32), to: (f32, f32)) -> bool {
    (0..=24).any(|step| {
        let part = step as f32 / 24.;
        let x = from.0 + (to.0 - from.0) * part;
        let y = from.1 + (to.1 - from.1) * part;
        (rect.left..rect.left + rect.width).contains(&x)
            && (rect.top..rect.top + rect.height).contains(&y)
    })
}
