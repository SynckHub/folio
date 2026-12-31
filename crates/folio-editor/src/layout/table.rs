use shell::palette::Palette;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::buffer::Buffer;
use folio_format::{
    BlockAlignment, CellLine, ColumnAlignment, Kind, TableLines, TableLook, TextColor,
    VerticalAlignment, table::*,
};
use gpui_kit::*;

use crate::{
    projection::{Block, BlockId, Treatment},
    table::ColumnSelection,
};

use super::{
    BODY_SIZE, Caret, DisplayLine, FormattedLine, INDENT, Layout, Row, VisualRow, behind,
    line_parts,
};

pub(super) const GRID_RULE: Pixels = px(1.);

#[derive(Default)]
pub(crate) struct GridState {
    locked: Option<Widths>,
    scroll: HashMap<usize, Pixels>,
}

struct Widths {
    table: usize,
    width: Pixels,
    font_size: Pixels,
    font: Font,
    set: Vec<Option<u8>>,
    values: Rc<[Pixels]>,
}

impl GridState {
    pub fn reset(&mut self, active: Option<usize>) {
        if self
            .locked
            .as_ref()
            .is_some_and(|widths| Some(widths.table) != active)
        {
            self.locked = None;
        }
    }

    pub fn scroll(&mut self, table: usize, delta: Pixels, limit: Pixels) -> bool {
        let position = self.scroll.entry(table).or_default();
        let next = (*position + delta).clamp(px(0.), limit);
        let moved = next != *position;
        *position = next;
        moved
    }
}

pub(crate) struct Grid {
    pub table: usize,
    pub view_left: Pixels,
    pub view_width: Pixels,
    pub full_width: Pixels,
    pub height: Pixels,
    pub first: bool,
    pub widths: Rc<[Pixels]>,
    /// The least room a column with a width takes.
    pub narrowest: Pixels,
    last: bool,
    columns: Vec<GridColumn>,
    /// What the cells say about the lines beside them, and how much a point is.
    lines: RowLines,
    look: TableLook,
    scale: f32,
    space: Pixels,
}

struct GridColumn {
    columns: std::ops::Range<usize>,
    left: Pixels,
    width: Pixels,
    span: std::ops::Range<usize>,
    above: Option<std::ops::Range<usize>>,
    continues: bool,
    is_tinted: bool,
    fill: Option<TextColor>,
    lines: Vec<VisualRow>,
}

impl Grid {
    pub(super) fn height(&self) -> Pixels {
        self.height
    }

    /// The column whose right edge is within `reach` of a place.
    pub(super) fn edge_at(&self, x: Pixels, reach: Pixels) -> Option<usize> {
        let view = self.view_left..self.view_left + self.view_width + reach;
        let edge = |column: &GridColumn| column.left + column.width;
        self.columns
            .iter()
            .filter(|column| view.contains(&x) && (edge(column) - x).abs() <= reach)
            .min_by_key(|column| (edge(column) - x).abs())
            .map(|column| column.columns.end - 1)
    }

    pub(super) fn text_at(&self, x: Pixels, y: Pixels) -> &VisualRow {
        let column = self
            .columns
            .partition_point(|column| column.left + column.width <= x);
        let lines = &self.columns[column.min(self.columns.len() - 1)].lines;
        let line = lines.partition_point(|line| line.top + line.height <= y);
        &lines[line.min(lines.len() - 1)]
    }

    pub(super) fn text_for_caret(&self, caret: Caret) -> Option<(usize, usize, &VisualRow)> {
        let (column, cell) = self.columns.iter().enumerate().find(|(_, column)| {
            column.span.start <= caret.offset && caret.offset <= column.span.end
        })?;
        let (wrap, row) = cell
            .lines
            .iter()
            .enumerate()
            .find(|(_, row)| row.contains(caret))?;
        Some((column, wrap, row))
    }

    /// Where the caret stands. The space it has just typed at the end of a
    /// cell is not text of the cell yet, but moves it.
    pub(super) fn caret_x(&self, line: &VisualRow, caret: Caret) -> Pixels {
        let end = line
            .source
            .line
            .projection()
            .map_or(caret.offset, |block| block.source.end);
        line.x(caret) + self.space * caret.offset.saturating_sub(end)
    }

    pub(super) fn move_wrap(
        &self,
        column: usize,
        wrap: usize,
        forward: bool,
        x: Pixels,
        from: Caret,
    ) -> Option<Caret> {
        let lines = &self.columns[column].lines;
        let different =
            |target: &Caret| target.offset != from.offset || target.affinity != from.affinity;
        if forward {
            lines[wrap + 1..]
                .iter()
                .map(|line| line.hit(x))
                .find(different)
        } else {
            lines[..wrap]
                .iter()
                .rev()
                .map(|line| line.hit(x))
                .find(different)
        }
    }

    /// The line that a caret leaving cell `index` of `from` upwards or
    /// downwards reaches, unless this row only continues a cell from above.
    pub(super) fn column_edge(
        &self,
        from: &Self,
        index: usize,
        forward: bool,
        x: Pixels,
    ) -> Option<Caret> {
        let columns = &from.columns[index].columns;
        let cell = self
            .columns
            .iter()
            .find(|cell| {
                if columns.len() == 1 {
                    cell.columns.contains(&columns.start)
                } else {
                    x < cell.left + cell.width
                }
            })
            .unwrap_or_else(|| self.columns.last().unwrap());
        if cell.above.is_some() {
            return None;
        }
        let lines = &cell.lines;
        let line = if forward {
            &lines[0]
        } else {
            lines.last().unwrap()
        };
        Some(line.hit(x))
    }

    pub(super) fn lines(&self) -> impl Iterator<Item = &VisualRow> {
        self.columns.iter().flat_map(|column| &column.lines)
    }

    /// Where the first column starts, seen or not.
    pub(super) fn origin(&self) -> Pixels {
        self.columns
            .first()
            .map_or(self.view_left, |column| column.left)
    }

    /// Where the table starts, to paint a row of it somewhere else.
    pub(super) fn left(&self) -> Pixels {
        self.view_left
    }

    pub(super) fn width(&self) -> Pixels {
        self.view_width.min(self.full_width)
    }

    pub(super) fn clip(&self, top: Pixels) -> Bounds<Pixels> {
        Bounds::new(
            point(self.view_left, top),
            size(self.view_width, self.height),
        )
    }

    pub(super) fn paint(
        &self,
        top: Pixels,
        row_selected: bool,
        column: Option<ColumnSelection>,
        active: Option<(usize, Option<usize>)>,
        palette: Palette,
        window: &mut Window,
    ) {
        let dark = palette.dark;
        let color = |light, night| if dark { rgb(night) } else { rgb(light) };
        let rule: Hsla = color(0xd6dbe0, 0x535960).into();
        let accent = palette.accent_ink;
        let top_rule = if self.first { GRID_RULE } else { px(0.) };
        let engaged = active.filter(|(table, _)| *table == self.table);
        let outline = if engaged.is_some() {
            accent.opacity(0.55)
        } else {
            rule
        };
        let caret = engaged.and_then(|(_, caret)| caret);
        // A table without lines shows where its cells are while the caret is in it.
        let guide = match engaged {
            Some(_) => rule.opacity(0.6),
            None => transparent_black(),
        };
        let across = |line: Hsla| match self.look.lines {
            TableLines::None => guide,
            _ => line,
        };
        let down = |line: Hsla| match self.look.lines {
            TableLines::All => line,
            _ => guide,
        };
        let edge = |line: Hsla| match self.look.lines {
            TableLines::All => line,
            _ => guide,
        };
        window.with_content_mask(
            Some(ContentMask {
                bounds: self.clip(top),
            }),
            |window| {
                for (index, cell) in self.columns.iter().enumerate() {
                    let column_selected = column.is_some_and(|column| {
                        column.table == self.table && cell.columns.contains(&column.column)
                    });
                    let selected = row_selected || column_selected;
                    let written = cell.above.as_ref().unwrap_or(&cell.span);
                    let focused = caret.is_some_and(|at| written.start <= at && at <= written.end);
                    let bounds = Bounds::new(point(cell.left, top), size(cell.width, self.height));
                    let background = if selected {
                        palette.selection.opacity(0.6)
                    } else if let Some(fill) = cell.fill {
                        behind(fill, dark)
                    } else if focused {
                        palette.selection.opacity(0.2)
                    } else if cell.is_tinted {
                        color(0xf3f5f7, 0x33373b).into()
                    } else {
                        transparent_black()
                    };
                    window.paint_quad(fill(bounds, background));
                    let says = |line: Option<&Option<Option<CellLine>>>| {
                        !column_selected && line.is_some_and(Option::is_some)
                    };
                    if index == 0 && !says(self.lines.sides.first()) {
                        window.paint_quad(fill(
                            Bounds::new(bounds.origin, size(GRID_RULE, self.height)),
                            down(outline),
                        ));
                    }
                    if top_rule > px(0.) && !says(self.lines.top.get(cell.columns.start)) {
                        window.paint_quad(fill(
                            Bounds::new(bounds.origin, size(cell.width, top_rule)),
                            if column_selected {
                                accent
                            } else {
                                edge(outline)
                            },
                        ));
                    }
                    let is_said = says(self.lines.bottom.get(cell.columns.start));
                    let bottom = if cell.continues || is_said {
                        px(0.)
                    } else {
                        GRID_RULE
                    };
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.left(), bounds.bottom() - bottom),
                            size(cell.width, bottom),
                        ),
                        if self.last && column_selected {
                            accent
                        } else if self.last {
                            edge(outline)
                        } else {
                            across(rule)
                        },
                    ));
                    let rule_width = if says(self.lines.sides.get(cell.columns.end)) {
                        px(0.)
                    } else {
                        GRID_RULE
                    };
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.right() - rule_width, bounds.top()),
                            size(rule_width, self.height),
                        ),
                        if column_selected {
                            accent
                        } else if index + 1 == self.columns.len() {
                            down(outline)
                        } else {
                            down(rule)
                        },
                    ));
                    if column_selected {
                        window.paint_quad(fill(
                            Bounds::new(bounds.origin, size(GRID_RULE, self.height)),
                            accent,
                        ));
                    }
                    if focused {
                        let edges = Edges {
                            top: if cell.above.is_some() {
                                px(0.)
                            } else {
                                GRID_RULE
                            },
                            bottom,
                            left: GRID_RULE,
                            right: GRID_RULE,
                        };
                        window.paint_quad(quad(
                            bounds,
                            px(0.),
                            transparent_black(),
                            edges,
                            accent,
                            BorderStyle::Solid,
                        ));
                    }
                }
                self.paint_lines(top, dark, window);
            },
        );
    }
}

impl Grid {
    /// The lines that the cells ask for, over the usual ones.
    fn paint_lines(&self, top: Pixels, dark: bool, window: &mut Window) {
        let left = self.columns.first().map_or(px(0.), |column| column.left);
        let half = GRID_RULE / 2.;
        let edge = |at: usize| {
            let before = self.widths[..at].iter();
            let right = before.fold(left, |sum, width| sum + *width);
            (right - half).max(left + half)
        };
        let mut draw = |line: CellLine, at: Point<Pixels>, length: Pixels, down: bool| {
            for (bounds, ink) in line_parts(Some(line), at, length, down, self.scale, dark) {
                window.paint_quad(fill(bounds, ink));
            }
        };
        // What lies outside of the table is not seen, so its own edges are drawn inside.
        let inside = |line: CellLine| half.max(px(line.style.width() * self.scale / 2.));
        let last = self.lines.sides.len().saturating_sub(1);
        for (at, line) in self.lines.sides.iter().enumerate() {
            if let Some(Some(line)) = line {
                let across = match at {
                    0 => left + inside(*line),
                    _ if at == last => edge(at) + half - inside(*line),
                    _ => edge(at),
                };
                draw(*line, point(across, top), self.height, true);
            }
        }
        for (lines, is_top) in [(&self.lines.top, true), (&self.lines.bottom, false)] {
            for (line, columns) in alike(lines) {
                if let Some(Some(line)) = line {
                    let down = match is_top {
                        true if self.first => inside(line),
                        true => -half,
                        false if self.last => self.height - inside(line),
                        false => self.height - half,
                    };
                    let from = edge(columns.start);
                    let length = edge(columns.end) - from;
                    draw(line, point(from, top + down), length, false);
                }
            }
        }
    }
}

impl Layout {
    pub(super) fn grid_widths(
        &self,
        start: usize,
        rows: &[Block],
        beside: &[Block],
        window: &Window,
    ) -> Rc<[Pixels]> {
        let view = self.formatted.as_ref().unwrap();
        let (_, width) = self.table_room(start, &rows[0], window);
        let set = match &view.column_preview {
            Some((table, widths)) if *table == start => widths.clone(),
            _ => {
                let columns = &rows[0].table.as_ref().unwrap().columns;
                columns.iter().map(|column| column.width).collect()
            }
        };
        let editing = view.active_table == Some(start);
        if editing
            && let Some(widths) = &view.grid_state.borrow().locked
            && widths.table == start
            && widths.width == width
            && widths.font_size == self.font_size
            && widths.font == self.font
            && widths.set == set
        {
            return widths.values.clone();
        }
        let scale = f32::from(self.font_size) / BODY_SIZE;
        let [_, pad_x] = rows[0].table.as_ref().unwrap().look.padding();
        let mut preferred: Vec<_> = set.iter().map(|&width| ColumnMeasure::new(width)).collect();
        let of_all = |row: &&Block| {
            let table = row.table.as_ref();
            table.is_some_and(|table| table.columns.len() == preferred.len())
        };
        let beside: Vec<_> = beside.iter().filter(of_all).collect();
        for row in rows.iter().chain(beside) {
            let cells = &row.table.as_ref().unwrap().cells;
            for cell in cells
                .iter()
                .filter(|cell| cell.columns.len() == 1 && cell.above.is_none())
            {
                let block = &cell.block;
                let mut start = 0;
                let mut width = px(0.);
                for line in block.text.split('\n') {
                    let range = start..start + line.len();
                    start = range.end + 1;
                    let line = self.shape_formatted(block, range, self.cell_size(block), window);
                    width = width.max(line.width());
                }
                preferred[cell.columns.start].measure(
                    &block.text,
                    f32::from(width) / scale,
                    f32::from(GRID_RULE) / scale + 2. * pad_x,
                    block.kind == Kind::HeaderCell,
                );
            }
        }
        let values = column_widths(&preferred, f32::from(width) / scale, true)
            .into_iter()
            .map(|width| px(width * scale))
            .collect::<Rc<[_]>>();
        if editing {
            view.grid_state.borrow_mut().locked = Some(Widths {
                table: start,
                width,
                font_size: self.font_size,
                font: self.font.clone(),
                set,
                values: values.clone(),
            });
        }
        values
    }

    /// Where a table can start, from the left of the text, and its room.
    fn table_room(&self, start: usize, row: &Block, window: &Window) -> (Pixels, Pixels) {
        let (inset, column) = self.room(row);
        let indent = self.font_size * (row.indent as f32 * INDENT);
        let width = self.width_for_line(start, inset + indent, window);
        (inset + indent, width.min((column - indent).max(px(1.))))
    }

    /// The size of the text of a cell.
    fn cell_size(&self, cell: &Block) -> Pixels {
        let own = cell.look.size;
        own.map_or(self.font_size, |size| self.document_size(size))
    }

    pub(super) fn grid_line(
        &self,
        id: BlockId,
        mut block: Block,
        widths: &Rc<[Pixels]>,
        buffer: &Buffer,
        window: &Window,
    ) -> Rc<DisplayLine> {
        let table = block.table.take().unwrap();
        let view = self.formatted.as_ref().unwrap();
        let (indent, view_width) = self.table_room(table.start, &block, window);
        let full_width = widths
            .iter()
            .copied()
            .fold(px(0.), |total, width| total + width);
        let slack = (view_width - full_width).max(px(0.));
        let indent = indent
            + match table.look.place {
                Some(BlockAlignment::Center) => slack / 2.,
                Some(BlockAlignment::Right) => slack,
                _ => px(0.),
            };
        let view_left = self.text_left + indent;
        let scroll = view
            .grid_state
            .borrow()
            .scroll
            .get(&table.start)
            .copied()
            .unwrap_or_default()
            .min((full_width - view_width).max(px(0.)));
        let left = view_left - scroll;
        let scale = f32::from(self.font_size) / BODY_SIZE;
        let [pad_y, pad_x] = table.look.padding().map(|pad| px(pad * scale));
        let least = table
            .height
            .map_or(px(0.), |height| self.page_length(|_| height));
        let mut height = (least - pad_y * 2.).max(px(0.));
        let source = block.source.clone();
        let number = buffer.offset_to_point(source.start).row;
        let mut columns: Vec<_> = table
            .cells
            .into_iter()
            .map(|cell| {
                let sum = |widths: &[Pixels]| widths.iter().fold(px(0.), |sum, &width| sum + width);
                let x = left + sum(&widths[..cell.columns.start]);
                let width = sum(&widths[cell.columns.clone()]);
                let mut cell_block = cell.block;
                cell_block.alignment = match cell.alignment {
                    ColumnAlignment::Center => Some(BlockAlignment::Center),
                    ColumnAlignment::Right => Some(BlockAlignment::Right),
                    _ => None,
                };
                cell_block.is_left = cell.is_left;
                self.review_formatted_block(&mut cell_block, false);
                let content_width = (width - pad_x * 2. - GRID_RULE).max(px(1.));
                let font_size = self.cell_size(&cell_block);
                let row_height = self.row_height * (font_size / self.font_size);
                let measure = [content_width; 2];
                let rows = self.projected_rows(&cell_block, measure, font_size, false, window);
                let heights = self.row_heights(&cell_block, &rows, font_size, row_height);
                height = height.max(sum(&heights));
                let tops: Vec<_> = (0..rows.len()).map(|row| sum(&heights[..row])).collect();
                let line = Rc::new(DisplayLine {
                    number,
                    start: cell_block.source.start,
                    source: String::new(),
                    rows,
                    source_projection: None,
                    formatted: Some(FormattedLine {
                        id,
                        block: cell_block,
                        indent: x - self.text_left + pad_x,
                        first: px(0.),
                        hanging: px(0.),
                        width: content_width,
                        font_size,
                        heights,
                        before: px(0.),
                        after: px(0.),
                        is_edge: false,
                        label: None,
                        contents: Rc::default(),
                        image: None,
                        results: None,
                        shows_results: None,
                    }),
                    grid: None,
                });
                let lines = (0..line.rows.len())
                    .map(|index| {
                        let mut row = Row {
                            line: line.clone(),
                            index,
                        }
                        .shape(self, buffer, window);
                        row.top = pad_y + tops[index];
                        row
                    })
                    .collect();
                let column = GridColumn {
                    columns: cell.columns,
                    above: cell.above,
                    continues: cell.continues,
                    left: x,
                    width,
                    span: cell.span,
                    is_tinted: cell.is_tinted,
                    fill: cell.fill,
                    lines,
                };
                (
                    column,
                    cell.vertical,
                    sum(&line.formatted.as_ref().unwrap().heights),
                )
            })
            .collect();
        for (column, vertical, used) in &mut columns {
            let free = (height - *used).max(px(0.));
            let down = match vertical {
                Some(VerticalAlignment::Middle) => free / 2.,
                Some(VerticalAlignment::Bottom) => free,
                _ => continue,
            };
            for row in &mut column.lines {
                row.top += down;
            }
        }
        let columns = columns.into_iter().map(|(column, ..)| column).collect();
        let height = height + pad_y * 2. + GRID_RULE;
        let mut space = Block::new(0..0, Kind::Cell);
        space.push(" ", 0..0, Default::default(), Treatment::Text, false);
        let space = self
            .shape_formatted(&space, 0..1, self.font_size, window)
            .width();
        let grid = Grid {
            table: table.start,
            view_left,
            view_width,
            full_width,
            height,
            first: block.source.start == table.start,
            widths: widths.clone(),
            narrowest: px(COLUMN_NARROWEST * scale),
            last: table.last,
            columns,
            lines: table.lines,
            look: table.look,
            scale,
            space,
        };
        let rows = std::iter::once(0..block.text.len()).collect();
        Rc::new(DisplayLine {
            number,
            start: source.start,
            source: String::new(),
            rows,
            source_projection: None,
            formatted: Some(FormattedLine {
                id,
                block,
                indent,
                first: px(0.),
                hanging: px(0.),
                width: view_width,
                font_size: self.font_size,
                heights: vec![height],
                before: px(0.),
                after: px(0.),
                is_edge: false,
                label: None,
                contents: Rc::default(),
                image: None,
                results: None,
                shows_results: None,
            }),
            grid: Some(grid),
        })
    }
}

pub(crate) type SharedGridState = Rc<RefCell<GridState>>;
