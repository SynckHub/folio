//! Tables, with the look that their style gives to each cell, and charts as their numbers.

use std::collections::HashMap;

use folio_docx::Languages;
use folio_format::{CellLook, PageFont, TextColor};
use folio_print::parts;
use ooxml_drawingml::{ShapeOutline, TableCellPosition, TableStyleFlags, chart::ChartSpace};
use pptx_parse::Table;

use super::{
    Here, Reader, color_of, half, is_like, page_size, rgb,
    words::{self, Align, Line, Whole, most},
};

pub struct Cells {
    rows: Vec<Row>,
    /// What most of its letters have, and 0 if nothing says it.
    pub size: f32,
}

struct Row {
    cells: Vec<Cell>,
    look: String,
}

#[derive(Default)]
struct Cell {
    lines: Vec<Line>,
    is_header: bool,
    /// The sign of a cell that belongs to another one.
    joined: Option<&'static str>,
    column: Vec<String>,
    look: Vec<String>,
    fill: Option<[u8; 3]>,
    color: Option<[u8; 3]>,
}

impl Cells {
    /// Leaves the marks of a language that say something.
    pub fn correct(&mut self, languages: &Languages) {
        for cell in self.rows.iter_mut().flat_map(|row| &mut row.cells) {
            words::correct(&mut cell.lines, languages);
        }
    }

    pub fn write(
        &self,
        font: PageFont,
        size: f32,
        scale: f32,
        on_dark: bool,
        color: &dyn Fn([u8; 3]) -> TextColor,
    ) -> Vec<String> {
        let rows = self.rows.iter().map(|row| {
            let mut out = String::new();
            for cell in &row.cells {
                if let Some(joined) = cell.joined {
                    out += &format!("|{joined} ");
                    continue;
                }
                let whole = Whole {
                    size,
                    color: cell.color,
                    font,
                    align: Align::Left,
                    is_bold: cell.is_header,
                    ink: ink(cell.fill, on_dark),
                };
                let words = words::write_cell(&cell.lines, &whole, scale, color);
                out += if cell.is_header { "|= " } else { "| " };
                if !words.is_empty() {
                    out += &words;
                    out.push(' ');
                }
                let look: Vec<_> = cell.column.iter().chain(&cell.look).cloned().collect();
                if !look.is_empty() {
                    out += &format!("{{{}}} ", look.join(" "));
                }
            }
            out.push('|');
            if !row.look.is_empty() {
                out += &format!(" {{{}}}", row.look);
            }
            out
        });
        rows.collect()
    }
}

/// The colour that the words of a cell have when nothing is said.
fn ink(fill: Option<[u8; 3]>, on_dark: bool) -> [u8; 3] {
    let own = CellLook {
        fill: fill.map(|fill| Some(TextColor::Rgb(fill))),
        ..CellLook::default()
    };
    match own.ink([0; 3], parts::INK) {
        Some(ink) => ink,
        None if on_dark => [255; 3],
        None => parts::INK,
    }
}

/// The lines of a cell of which nothing is said: above, on the right, below and on the left.
fn usual_lines(row: usize, headers: usize) -> [Option<String>; 4] {
    let below = |row: usize| match row < headers {
        true => "1.25 accent",
        false => "0.5 #d6dbe0",
    };
    let above = row.checked_sub(1).map(|above| below(above).to_owned());
    [above, None, Some(below(row).to_owned()), None]
}

impl Reader<'_> {
    pub(super) fn table(&mut self, table: &Table, here: &Here) -> Option<Cells> {
        let columns = table.rows.iter().map(|row| row.cells.len()).max()?;
        let own = &table.properties;
        let style = own.style_id.as_deref().and_then(|id| {
            let known = self.package.table_styles.style(Some(id));
            known.or_else(|| pptx_parse::builtin_table_style(id))
        });
        let flags = TableStyleFlags {
            first_row: own.first_row,
            last_row: own.last_row,
            first_column: own.first_col,
            last_column: own.last_col,
            band_row: own.band_row,
        };
        let mut joined: HashMap<(usize, usize), &'static str> = HashMap::new();
        let mut rows = Vec::new();
        // The lines below the cells of the row before, and whether the cells say them themselves.
        let mut below: Vec<(Option<String>, bool)> = Vec::new();
        for (row, cells) in table.rows.iter().enumerate() {
            let mut out: Vec<(Cell, [Option<String>; 4])> = Vec::new();
            let above = std::mem::take(&mut below);
            for (column, cell) in cells.cells.iter().enumerate() {
                if let Some(sign) = joined.get(&(row, column)) {
                    out.push((
                        Cell {
                            joined: Some(sign),
                            ..Cell::default()
                        },
                        Default::default(),
                    ));
                    below.push((None, false));
                    continue;
                }
                let (across, down) = (cell.grid_span.max(1), cell.row_span.max(1));
                for (y, x) in
                    (0..down as usize).flat_map(|y| (0..across as usize).map(move |x| (y, x)))
                {
                    if (y, x) != (0, 0) && row + y < table.rows.len() && column + x < columns {
                        joined.insert((row + y, column + x), if x == 0 { "^" } else { "<" });
                    }
                }
                let position = TableCellPosition {
                    row,
                    column,
                    row_count: table.rows.len(),
                    column_count: columns,
                };
                let look = style.map(|style| style.resolve_cell(flags, position));
                let look = look.unwrap_or_default();
                let fill = cell.fill.as_ref().or(look.fill.as_ref());
                let fill = fill.and_then(|fill| color_of(fill, here.theme));
                let fill = fill.map(|(color, opacity)| {
                    let behind = here.background;
                    let mix = |index: usize| {
                        let (own, back) = (f32::from(color[index]), f32::from(behind[index]));
                        (own * opacity + back * (1. - opacity)).round() as u8
                    };
                    [mix(0), mix(1), mix(2)]
                });
                let color = look.color.as_ref().and_then(|color| rgb(color, here.theme));
                let levels = vec![cell.text.list_style.as_slice()];
                let (mut lines, _) = self.read(&cell.text, levels, color, look.bold, here);
                let ink = ink(fill, here.is_dark);
                for words in lines.iter_mut().flat_map(|line| &mut line.words) {
                    words.color = words.color.filter(|own| !is_like(*own, ink));
                }
                let line = |own: &Option<ShapeOutline>, style: &Option<ShapeOutline>| {
                    let own = own.as_ref().or(style.as_ref())?;
                    self.pen_of(Some(own), None, here)
                        .map(|pen| self.line(&pen))
                };
                let borders = &cell.borders;
                // The line below the headers is theirs, unless the cell below it says another.
                let is_theirs = |own: &bool| *own || row == 1 && flags.first_row;
                let above = above.get(column).filter(|(_, own)| is_theirs(own));
                let above = above.filter(|(line, _)| line.is_some() && borders.top.is_none());
                let top = match above {
                    Some((line, _)) => line.clone(),
                    None => line(&borders.top, &look.top),
                };
                let lines_around = [
                    top,
                    line(&borders.right, &look.right),
                    line(&borders.bottom, &look.bottom),
                    line(&borders.left, &look.left),
                ];
                below.push((lines_around[2].clone(), borders.bottom.is_some()));
                let is_bold = most(&lines, |_, words| words.style.bold);
                out.push((
                    Cell {
                        is_header: row == 0 && is_bold == Some(true),
                        fill,
                        color: most(&lines, |_, words| words.color).flatten(),
                        lines,
                        ..Cell::default()
                    },
                    lines_around,
                ));
            }
            // A row of headers has only headers, also where nothing is written.
            let mut said = out.iter().filter(|(cell, _)| !cell.lines.is_empty());
            if row == 0 && said.clone().count() > 0 && said.all(|(cell, _)| cell.is_header) {
                for (cell, _) in out.iter_mut().filter(|(cell, _)| cell.joined.is_none()) {
                    cell.is_header = true;
                }
            }
            let is_header = |cell: &Cell| cell.is_header || cell.joined.is_some();
            let headers = match rows.first() {
                Some(first) => {
                    let first: &Row = first;
                    first.cells.iter().all(is_header)
                }
                None => out.iter().all(|(cell, _)| is_header(cell)),
            };
            rows.push(self.row(usual_lines(row, headers.into()), out));
        }
        let mut lines = Vec::new();
        for cell in rows.iter().flat_map(|row: &Row| &row.cells) {
            lines.extend(cell.lines.iter().cloned());
        }
        let size = most(&lines, |_, words| (words.size * 2.).round() as i32);
        let mut cells = Cells {
            rows,
            size: size.map_or(0., |size| page_size(half(size as f32 / 2.))),
        };
        cells.columns(table, columns);
        Some(cells)
    }

    /// What all the cells of a row have is said once.
    fn row(&self, usual: [Option<String>; 4], cells: Vec<(Cell, [Option<String>; 4])>) -> Row {
        let word = |name: &str, value: &str| match value.contains(' ') {
            true => format!("{name}=\"{value}\""),
            false => format!("{name}={value}"),
        };
        let looks: Vec<_> = cells
            .iter()
            .map(|(cell, lines)| {
                let mut look = Vec::new();
                if cell.joined.is_some() {
                    return look;
                }
                if let Some(fill) = cell.fill {
                    look.push(word("fill", &self.color(fill)));
                }
                if let Some(color) = cell.color {
                    look.push(word("color", &self.color(color)));
                }
                let name = |line: &Option<String>| line.clone().unwrap_or("none".into());
                // Either the sides that are not as they are anyway, or the line that most have
                // and the sides that are not like it.
                let sides = |main: &[Option<String>; 4]| -> Vec<_> {
                    let sides = ["top", "right", "bottom", "left"].iter().zip(lines);
                    let sides = sides.zip(main).filter(|((_, own), main)| own != main);
                    sides
                        .map(|((side, own), _)| word(side, &name(own)))
                        .collect()
                };
                let count = |line: &Option<String>| lines.iter().filter(|own| *own == line).count();
                let main = lines.iter().max_by_key(|line| count(line)).expect("four");
                let mut with_main = vec![word("border", &name(main))];
                with_main.extend(sides(&[(); 4].map(|_| main.clone())));
                let usual = sides(&usual);
                look.extend(match usual.len() < with_main.len() {
                    true => usual,
                    false => with_main,
                });
                look
            })
            .collect();
        let mut real = cells.iter().zip(&looks);
        let first = real.find(|((cell, _), _)| cell.joined.is_none());
        let first = first.map(|(_, look)| look.clone()).unwrap_or_default();
        let is_of_all = |own: &String| {
            let mut all = cells.iter().zip(&looks);
            all.all(|((cell, _), look)| cell.joined.is_some() || look.contains(own))
        };
        let common: Vec<_> = first.into_iter().filter(is_of_all).collect();
        let cells = cells.into_iter().zip(looks).map(|((mut cell, _), look)| {
            cell.look = look
                .into_iter()
                .filter(|own| !common.contains(own))
                .collect();
            cell
        });
        Row {
            cells: cells.collect(),
            look: common.join(" "),
        }
    }
}

impl Cells {
    /// The first row says how wide the columns are, and where their words stand.
    fn columns(&mut self, table: &Table, columns: usize) {
        let whole: i64 = table.grid.iter().sum();
        // Each one ends where it ends there, so that together they are the whole width.
        let ends = table.grid.iter().scan(0, |sum, width| {
            *sum += width;
            Some((*sum as f32 / whole.max(1) as f32 * 100.).round())
        });
        let ends: Vec<_> = ends.collect();
        for column in 0..columns {
            let mut own = Vec::new();
            if let Some(end) = ends.get(column).filter(|_| whole > 0) {
                let start = column.checked_sub(1).map_or(0., |before| ends[before]);
                let part = (end - start).max(1.);
                own.push(format!("width={part}%"));
            }
            let cells = self.rows.iter().filter_map(|row| row.cells.get(column));
            let lines: Vec<_> = cells
                .skip(usize::from(self.rows.len() > 1))
                .flat_map(|cell| cell.lines.iter().cloned())
                .collect();
            if let Some(align @ (Align::Center | Align::Right)) = most(&lines, |line, _| line.align)
            {
                own.push(format!("align={}", align.name()));
            }
            let mut rows = self.rows.iter_mut();
            let first = rows.find_map(|row| {
                let cell = row.cells.get_mut(column)?;
                cell.joined.is_none().then_some(cell)
            });
            if let Some(cell) = first {
                cell.column = own;
            }
        }
    }
}

/// The numbers of a chart, one record in each row.
pub fn of_chart(chart: &ChartSpace) -> Option<Cells> {
    let count = chart.series.iter().map(|series| series.values.len()).max();
    let count = count.filter(|count| *count > 0)?;
    let say = |text: &str| Line {
        words: vec![words::Words {
            text: text.to_owned(),
            size: 0.,
            color: None,
            font: None,
            style: Default::default(),
            link: None,
            language: None,
        }],
        align: Align::Left,
        sign: None,
        size: 0.,
        gap: 0.,
        spacing: 1.,
        left: 0.,
        inside: None,
        paragraph: 0,
    };
    let cell = |text: &str, is_header| Cell {
        lines: if text.is_empty() {
            Vec::new()
        } else {
            vec![say(text)]
        },
        is_header,
        ..Cell::default()
    };
    let mut head = vec![cell(
        chart.title.as_deref().unwrap_or_default().trim(),
        true,
    )];
    for series in &chart.series {
        let mut own = cell(series.name.as_deref().unwrap_or_default().trim(), true);
        own.column = vec!["align=right".into()];
        head.push(own);
    }
    let names = chart
        .series
        .iter()
        .find(|series| !series.categories.is_empty());
    let mut rows = vec![head];
    for index in 0..count {
        let name = names.and_then(|series| series.categories.get(index));
        let across = chart.series[0]
            .x_values
            .as_ref()
            .and_then(|own| own.get(index));
        let name = match (name, across) {
            (Some(name), _) => name.clone(),
            (None, Some(across)) => number(*across, None),
            (None, None) => (index + 1).to_string(),
        };
        let mut row = vec![cell(name.trim(), false)];
        for series in &chart.series {
            let value = series.values.get(index).filter(|value| value.is_finite());
            let value = value.map(|value| number(*value, series.value_format.as_deref()));
            row.push(cell(&value.unwrap_or_default(), false));
        }
        rows.push(row);
    }
    let rows = rows.into_iter().map(|cells| Row {
        cells,
        look: String::new(),
    });
    Some(Cells {
        rows: rows.collect(),
        size: 0.,
    })
}

/// A number as one reads it: `1,240`, `0.35` or `12.5%`.
fn number(value: f64, format: Option<&str>) -> String {
    let is_share = format.is_some_and(|format| format.contains('%'));
    let value = if is_share { value * 100. } else { value };
    let digits = if value.abs() >= 1000. { 0 } else { 2 };
    let text = format!("{:.digits$}", value.abs());
    let text = match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.'),
        false => &text,
    };
    let (whole, rest) = text
        .split_once('.')
        .map_or((text, None), |(a, b)| (a, Some(b)));
    let mut out = String::new();
    for (index, digit) in whole.chars().enumerate() {
        // The year on an axis is no thousand.
        if index > 0 && (whole.len() - index) % 3 == 0 && !(1900. ..2101.).contains(&value) {
            out.push(',');
        }
        out.push(digit);
    }
    if let Some(rest) = rest {
        out += ".";
        out += rest;
    }
    let minus = if value < 0. && out != "0" { "-" } else { "" };
    format!("{minus}{out}{}", if is_share { "%" } else { "" })
}
