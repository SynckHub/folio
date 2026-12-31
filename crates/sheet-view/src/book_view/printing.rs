//! The sheet as it goes on paper. It has the results as they are seen, without what is only
//! for working on it.
use std::{collections::BTreeMap, ops::Range};

use folio_format::{LineStyle, Script, TextStyle, parse, parse_plain_text};
use folio_print::{
    Over, SheetAlign, SheetBorder, SheetCell, SheetFit, SheetGrid, SheetLook, SheetPart, SheetSign,
    turned_room,
};
use gpui_kit::*;
use sheet_core::{Block, Book, Id, Shown, ShownKind, Sign, over::lies};
use sheet_format::{Cells, Emphasis, Fit, Look, Paper, column_name};
use shell::palette::Palette;

use super::{
    BookView, FAMILY,
    things::{POINTS, over},
};
use crate::{
    cells::{Align, Border, CellLook, INDENT, Line, Painter, rgb_of},
    shape::{ROW, Shape, Sort},
    signs, sparkline,
};

impl BookView {
    /// What lies on the cells of a grid, as if nobody had zoomed.
    fn things_to_print(&mut self, id: Id, shape: &Shape) -> Vec<Over> {
        let things = self.things_of(id);
        let things = things.iter().filter_map(|on| {
            let lies = lies(shape.axes(), on, 1.)?;
            let seen = self.seen_in(id, on);
            Some(over(on.thing.clone(), seen, lies, (0., 0.), 1.))
        });
        things.collect()
    }
}

impl BookView {
    /// What the sheet in front has, from top to bottom.
    pub fn for_print(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<SheetPart> {
        self.commit(window, cx);
        self.leave_texts(window, cx);
        self.parts_in_front(window)
    }

    /// The same, while something may still be written in a cell.
    pub fn parts_in_front(&mut self, window: &mut Window) -> Vec<SheetPart> {
        self.parts_of(self.tab, window)
    }

    /// What every sheet has, by its file, as the book has it now.
    pub fn all_for_print(&mut self, window: &mut Window) -> BTreeMap<String, Vec<SheetPart>> {
        let files = self.book.doc().tabs.iter();
        let files: Vec<_> = files.map(|tab| tab.file.clone()).collect();
        let sheets = files.into_iter().enumerate();
        sheets
            .map(|(tab, file)| (file, self.parts_of(tab, window)))
            .collect()
    }

    fn parts_of(&mut self, tab: usize, window: &mut Window) -> Vec<SheetPart> {
        let painter = Painter::new(1., FAMILY.into(), Palette::new(false, Default::default()));
        let mut parts = Vec::new();
        // With an area to print, nothing else is.
        let sections = self.blocks_of(tab).iter().filter_map(|block| match block {
            Block::Section(section) => section.grid(),
            _ => None,
        });
        let has_area = sections.into_iter().any(|grid| grid.paper.area.is_some());
        for block in 0..self.blocks_of(tab).len() {
            let id = match &self.blocks_of(tab)[block] {
                Block::Space(_) => continue,
                Block::Broken(..) if has_area => continue,
                Block::Broken(text, _) => {
                    parts.push(SheetPart::Text(parse_plain_text(text.trim_end())));
                    continue;
                }
                Block::Section(section) => section.id,
            };
            let Ok(section) = self.book.section(id) else {
                continue;
            };
            let paper = section.grid().map(|grid| grid.paper.clone());
            let paper = paper.unwrap_or_default();
            if has_area && paper.area.is_none() {
                continue;
            }
            if let Some(words) = section.words() {
                if !words.trim().is_empty() {
                    parts.push(SheetPart::Text(parse(words.trim_matches('\n'))));
                }
                continue;
            }
            if !section.buttons().is_empty() {
                let chosen = self.book.chosen(id).into_iter();
                let lines =
                    chosen.map(|(column, values)| format!("{column}: {}", values.join(", ")));
                let lines = lines.collect::<Vec<_>>().join("\n");
                if !lines.is_empty() {
                    parts.push(SheetPart::Text(parse_plain_text(&lines)));
                }
                continue;
            }
            let is_charts = section.is_charts();
            let name = (!has_area).then(|| section.name.clone());
            let Some(shape) = Shape::new(&self.book, id, &painter, window) else {
                continue;
            };
            let things = self.things_to_print(id, &shape);
            if is_charts {
                parts.push(SheetPart::Charts(name, things));
                continue;
            }
            let mut grid = grid(&self.book, &painter, &shape, things, &paper, window);
            grid.name = name;
            parts.push(SheetPart::Grid(grid));
        }
        parts
    }
}

fn grid(
    book: &Book,
    painter: &Painter,
    shape: &Shape,
    mut things: Vec<Over>,
    paper: &Paper,
    window: &Window,
) -> SheetGrid {
    let ends = things.iter().map(|over| {
        let room = turned_room(over.place.rect(), Over::turn_of(&over.thing));
        (
            f64::from((room.left + room.width) / POINTS),
            f64::from((room.top + room.height) / POINTS),
        )
    });
    let end = ends.fold((0., 0.), |end: (f64, f64), at| {
        (end.0.max(at.0), end.1.max(at.1))
    });
    let reached = |axis: &sheet_core::Axis, end: f64| match end > 0. {
        true => axis.reach(end - 0.5),
        false => 0,
    };
    let under = (reached(&shape.rows, end.1), reached(&shape.columns, end.0));
    let (rows, columns) = shape.real;
    let (rows, columns) = (rows.max(under.0), columns.max(under.1));
    let all = Cells {
        last_row: rows,
        last_column: columns,
        ..Cells::cell(1, 1)
    };
    let area = paper.area.map(|area| area.within(rows, columns));
    let area = area.flatten().unwrap_or(all);
    let mut cells = Vec::new();
    for row in (area.row..=area.last_row).filter(|row| !shape.rows.is_hidden(*row)) {
        let columns = area.column..=area.last_column;
        for column in columns.filter(|column| !shape.columns.is_hidden(*column)) {
            let joined = shape.joined(row, column);
            if (joined.row, joined.column) != (row, column) {
                continue;
            }
            cells.extend(
                cell(book, painter, shape, joined, window).map(|cell| SheetCell {
                    row: cell.row + 1 - area.row as usize,
                    column: cell.column + 1 - area.column as usize,
                    ..cell
                }),
            );
        }
    }
    // What starts in the area comes along.
    let corner = (shape.columns.start(area.column), shape.rows.start(area.row));
    things.retain(|over| {
        let room = over.place.rect();
        let at = |axis: &sheet_core::Axis, start: f32| axis.at(f64::from((start / POINTS).max(0.)));
        let at = (at(&shape.rows, room.top), at(&shape.columns, room.left));
        paper.area.is_none() || area.contains(at.0, at.1)
    });
    for over in &mut things {
        let (x, y) = (corner.0 as f32 * POINTS, corner.1 as f32 * POINTS);
        over.place = over.place.moved((-x, -y));
    }
    let starts = |lines: &std::collections::BTreeSet<u32>, first: u32, last: u32| {
        let lines = lines
            .iter()
            .filter(|line| (first + 1..=last).contains(line));
        lines.map(|line| (line - first) as usize).collect()
    };
    let mut grid = SheetGrid {
        name: None,
        columns: (area.column..=area.last_column)
            .map(|column| shape.columns.size(column) as f32)
            .collect(),
        rows: (area.row..=area.last_row)
            .map(|row| shape.rows.size(row) as f32)
            .collect(),
        first_rows: (shape.frozen.0 + 1).saturating_sub(area.row) as usize,
        first_columns: (shape.frozen.1 + 1).saturating_sub(area.column) as usize,
        has_names: shape.sort != Sort::Grid,
        has_lines: shape.lines,
        cells,
        things,
        fit: paper.fit.map(|fit| match fit {
            Fit::Width => SheetFit::Width,
            Fit::Page => SheetFit::Page,
        }),
        is_landscape: paper.is_landscape,
        starts: (
            starts(&paper.rows, area.row, area.last_row),
            starts(&paper.columns, area.column, area.last_column),
        ),
    };
    if shape.sort == Sort::Grid && paper.area.is_none() {
        // The empty ones after the last cell are only there to write in.
        let used = |end: fn(&SheetCell) -> usize| grid.cells.iter().map(end).max().unwrap_or(0);
        let (rows, columns) = (
            used(|cell| cell.row + cell.rows).max(under.0 as usize),
            used(|cell| cell.column + cell.columns).max(under.1 as usize),
        );
        grid.rows.truncate(rows);
        grid.columns.truncate(columns);
    }
    if paper.letters && shape.sort == Sort::Grid {
        put_letters(&mut grid, painter, area);
    }
    if !shape.totals.is_empty() {
        let row = grid.rows.len();
        grid.rows.push(ROW as f32);
        let look = painter.look_of(&Look::default(), true);
        for (column, _, text) in &shape.totals {
            let mut look = printed(&look, ShownKind::Number, None);
            look.borders[0] = Some(SheetBorder {
                style: LineStyle::THIN,
                color: rgb_of(painter.ink),
            });
            grid.cells.push(SheetCell {
                row,
                column: *column as usize - 1,
                rows: 1,
                columns: 1,
                text: text.clone(),
                words: Vec::new(),
                look,
                link: None,
                sign: None,
            });
        }
    }
    grid
}

/// The letters of the columns and the numbers of the rows, in a row and a column of their own that
/// are on every page.
fn put_letters(grid: &mut SheetGrid, painter: &Painter, area: Cells) {
    let last = area.row as usize + grid.rows.len();
    let (high, wide) = (ROW as f32, 16. + 8. * last.to_string().len() as f32);
    for cell in &mut grid.cells {
        cell.row += 1;
        cell.column += 1;
    }
    for over in &mut grid.things {
        over.place = over.place.moved((wide * POINTS, high * POINTS));
    }
    let (rows, columns) = &mut grid.starts;
    rows.iter_mut().chain(columns).for_each(|line| *line += 1);
    let look = painter.look_of(&Look::default(), false);
    let look = SheetLook {
        align: SheetAlign::Center,
        vertical: 0.5,
        fill: Some([243, 245, 247]),
        ..printed(&look, ShownKind::Text, None)
    };
    let cell = |row, column, text| SheetCell {
        row,
        column,
        rows: 1,
        columns: 1,
        text,
        words: Vec::new(),
        look: look.clone(),
        link: None,
        sign: None,
    };
    // One that is hidden has no room.
    let seen = |sizes: &[f32]| -> Vec<u32> {
        let lines = (0..).zip(sizes).filter(|(_, size)| **size > 0.);
        lines.map(|(line, _)| line).collect()
    };
    grid.cells.push(cell(0, 0, String::new()));
    for line in seen(&grid.columns) {
        let name = column_name(area.column + line);
        grid.cells.push(cell(0, line as usize + 1, name));
    }
    for line in seen(&grid.rows) {
        let number = (area.row + line).to_string();
        grid.cells.push(cell(line as usize + 1, 0, number));
    }
    grid.cells.sort_by_key(|cell| (cell.row, cell.column));
    grid.rows.insert(0, high);
    grid.columns.insert(0, wide);
    grid.first_rows += 1;
    grid.first_columns += 1;
}

/// A cell, if one sees something of it.
fn cell(
    book: &Book,
    painter: &Painter,
    shape: &Shape,
    joined: Cells,
    window: &Window,
) -> Option<SheetCell> {
    let at = (shape.id, joined.row, joined.column);
    let width = shape.columns.start(joined.last_column + 1) - shape.columns.start(joined.column);
    let (shown, color, look) = painter.printed(book, at, px(width as f32), window);
    let chart = painter.chart_in(book, at, &look);
    let (mut words, mut text) = (printed_words(&shown, look.marks), shown.text);
    let tick_color = painter.tick_color(&look, shown.is_ticked == Some(true));
    let is_picture = !chart.is_empty() || shown.is_ticked.is_some();
    if is_picture {
        words.clear();
        text.clear();
    }
    let kind = match shown.is_ticked {
        Some(_) => ShownKind::YesNo,
        None => shown.kind,
    };
    let is_joined = joined.row != joined.last_row || joined.column != joined.last_column;
    let mut look = printed(&look, kind, color);
    if is_joined {
        // The borders at the other end are those of the cells there.
        let end = (shape.id, joined.last_row, joined.last_column);
        let end = painter.printed(book, end, px(1.), window).2;
        for side in [1, 2] {
            let border = end.borders[side].map(border_of);
            look.borders[side] = look.borders[side].or(border);
        }
    }
    let sign = book.sign(at.0, at.1, at.2);
    let sign = sign.filter(|_| !is_joined).map(|sign| match sign {
        Sign::Bar { color, from, to } => {
            // Half of its colour, over what is behind it.
            let under = look.fill.unwrap_or([255; 3]);
            let color = rgb_of(signs::hex(color));
            let mixed = |part: usize| {
                let parts = [color, under].map(|color| f32::from(color[part]));
                (parts[0] * signs::BAR + parts[1] * (1. - signs::BAR)).round() as u8
            };
            SheetSign::Bar {
                color: [mixed(0), mixed(1), mixed(2)],
                from: *from,
                to: *to,
            }
        }
        Sign::Icon(icon, color) => {
            let color = rgb_of(signs::hex(color));
            let forms = icon.forms().into_iter();
            SheetSign::Icon {
                align: SheetAlign::Left,
                forms: forms.map(|form| (form, color)).collect(),
            }
        }
    });
    let sign = match (chart.is_empty(), shown.is_ticked) {
        (true, None) => sign,
        (true, Some(is_ticked)) => {
            let forms = signs::tick(is_ticked, tick_color).into_iter();
            Some(SheetSign::Icon {
                align: look.align,
                forms: forms.map(|(form, color)| (form, rgb_of(color))).collect(),
            })
        }
        (false, _) => Some(SheetSign::Chart {
            edge: sparkline::EDGE,
            thickness: sparkline::LINE,
            parts: chart
                .into_iter()
                .map(|part| (part.points, part.is_line, rgb_of(part.color)))
                .collect(),
        }),
    };
    let is_seen = is_joined
        || sign.is_some()
        || !text.is_empty()
        || look.fill.is_some()
        || look.borders.iter().any(Option::is_some)
        || look.align == SheetAlign::Across;
    is_seen.then(|| SheetCell {
        row: joined.row as usize - 1,
        column: joined.column as usize - 1,
        rows: (joined.last_row - joined.row + 1) as usize,
        columns: (joined.last_column - joined.column + 1) as usize,
        text,
        words,
        look,
        link: link(book, at),
        sign,
    })
}

/// Where a cell leads to outside the folio.
fn link(book: &Book, (id, row, column): (Id, u32, u32)) -> Option<String> {
    let link = book.link(id, row, column)?;
    let is_outside = ["https://", "http://", "mailto:"];
    let is_outside = is_outside.iter().any(|start| link.starts_with(start));
    is_outside.then(|| link.to_string())
}

/// Which words of a cell stand out, of one with these marks around it.
pub(crate) fn printed_words(shown: &Shown, around: Emphasis) -> Vec<(Range<usize>, TextStyle)> {
    let mut at = 0;
    let words = shown.words().into_iter();
    let runs = words.map(|(text, emphasis)| {
        let range = at..at + text.len();
        at = range.end;
        (range, around.with(emphasis))
    });
    let runs = runs.filter(|(_, emphasis)| !emphasis.is_none());
    let runs = runs.map(|(range, emphasis)| {
        let style = TextStyle {
            bold: emphasis.has(Emphasis::BOLD),
            italic: emphasis.has(Emphasis::ITALIC),
            underline: emphasis.has(Emphasis::UNDERLINE),
            strike: emphasis.has(Emphasis::STRIKE),
            highlight: emphasis.has(Emphasis::HIGHLIGHT),
            code: emphasis.has(Emphasis::CODE),
            script: match () {
                _ if emphasis.has(Emphasis::SUPERSCRIPT) => Script::Super,
                _ if emphasis.has(Emphasis::SUBSCRIPT) => Script::Sub,
                _ => Script::Normal,
            },
            ..TextStyle::default()
        };
        (range, style)
    });
    runs.collect()
}

pub(crate) fn printed(look: &CellLook, kind: ShownKind, color: Option<Hsla>) -> SheetLook {
    let align = match look.align_of(kind) {
        Align::Right => SheetAlign::Right,
        Align::Justify => SheetAlign::Justify,
        Align::Center => SheetAlign::Center,
        Align::Across => SheetAlign::Across,
        Align::ByKind | Align::Left | Align::Fill => SheetAlign::Left,
    };
    SheetLook {
        family: look.font.family.to_string(),
        size: look.size.into(),
        bold: look.font.weight >= FontWeight::SEMIBOLD,
        italic: look.font.style == FontStyle::Italic,
        underline: look.underline,
        strike: look.strike,
        color: color.or(look.color).map(rgb_of),
        fill: look.fill.map(rgb_of),
        align,
        flows: kind == ShownKind::Text && !look.wrap,
        vertical: look.vertical,
        turn: look.turn,
        indent: look.indent * INDENT,
        wrap: look.wrap && kind == ShownKind::Text,
        borders: look.borders.map(|border| border.map(border_of)),
    }
}

fn border_of(border: Border) -> SheetBorder {
    SheetBorder {
        style: match (border.line, border.width) {
            (Line::Double, _) => LineStyle::DOUBLE,
            (Line::Dotted, _) => LineStyle::DOTTED,
            (Line::Dashed, _) => LineStyle::DASHED,
            (Line::Solid, ..=1.) => LineStyle::THIN,
            (Line::Solid, ..=2.) => LineStyle::MEDIUM,
            (Line::Solid, _) => LineStyle::THICK,
        },
        color: rgb_of(border.color),
    }
}
