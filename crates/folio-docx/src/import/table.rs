//! Tables. Word says the look of a cell in the cell, in the table, or in a style that has another
//! one for the first row, for every second row and so on. Folio says what the whole table has
//! once, and then what a row or a cell has beside that.

use folio_format::{
    BoxLook, CellLine, CellSide, LineStyle, Measure, Pattern, TextColor, TextLook, TextSize,
    VerticalAlignment, Weight, is_dark, write_word,
};
use std::fmt::Write as _;

use super::{
    Capture, Changes, Context, Importer, Inline, LossKind, LossLocation, MAX_SOURCE_BYTES,
    SOURCE_LIMIT, XmlNode, accepted, attr, child, children, deleted_mark, enabled,
    form::{Form, heavier, line_of, shade},
    house::{Role, most_of},
    named, page_measure, push_text, table_children, text, value,
};
use crate::DocxError;

/// What the widest table of Word spans.
const MAX_SPAN: usize = 63;
const LEFT: &str = "|< ";

struct Cell {
    is_header: bool,
    /// What marks a place that belongs to another cell.
    joined: Option<&'static str>,
    items: Vec<Inline>,
    look: TextLook,
    is_bold: bool,
    /// None at the left.
    alignment: Option<&'static str>,
    fill: Option<TextColor>,
    vertical: VerticalAlignment,
    /// What it says of each side of [`CellSide::EACH`], and how much that counts.
    lines: [Said; 4],
    /// The room above and below its text.
    room: f32,
    /// What it says after its text.
    words: Vec<String>,
}

/// A line, that there is none, or nothing; and whether the cell itself says it.
#[derive(Clone, Copy, Default)]
struct Said {
    line: Option<Option<CellLine>>,
    is_own: bool,
}

impl Said {
    /// What is drawn where two cells meet.
    fn meet(self, other: Self) -> Option<CellLine> {
        match (self.line, other.line) {
            (None, line) | (line, None) => line.flatten(),
            _ if self.is_own && !other.is_own => self.line.flatten(),
            _ if other.is_own && !self.is_own => other.line.flatten(),
            (Some(one), Some(two)) => heavier(one, two),
        }
    }
}

impl Cell {
    fn empty(is_header: bool) -> Self {
        Self {
            is_header,
            joined: None,
            items: Vec::new(),
            look: TextLook::default(),
            is_bold: false,
            alignment: None,
            fill: None,
            vertical: VerticalAlignment::Top,
            lines: [Said::default(); 4],
            room: 0.,
            words: Vec::new(),
        }
    }

    fn joined(mark: &'static str) -> Self {
        Self {
            joined: Some(mark),
            ..Self::empty(false)
        }
    }

    fn has_text(&self) -> bool {
        self.items
            .iter()
            .any(|item| !matches!(item, Inline::Comment(_)))
    }
}

struct Row {
    cells: Vec<Cell>,
    /// The least it is high, in points.
    height: Option<f32>,
}

/// The table style, and which of its parts are used.
struct Style<'a> {
    chain: Vec<XmlNode<'a>>,
    own: Option<XmlNode<'a>>,
    has: [bool; 6],
    bands: [usize; 2],
}

const FIRST_ROW: usize = 0;
const LAST_ROW: usize = 1;
const FIRST_COLUMN: usize = 2;
const LAST_COLUMN: usize = 3;
const ROW_BANDS: usize = 4;
const COLUMN_BANDS: usize = 5;

/// A cell in the grid, and how large the grid is.
#[derive(Clone, Copy)]
struct Place {
    row: usize,
    rows: usize,
    column: usize,
    span: usize,
    columns: usize,
}

impl<'a> Style<'a> {
    fn new(importer: &Importer<'a, '_>, own: Option<XmlNode<'a>>) -> Result<Self, DocxError> {
        let id = own.and_then(|own| value(own, "tblStyle"));
        let chain = importer.style_chain(id)?;
        let look = own.and_then(|own| child(own, "tblLook"));
        let bits = look
            .and_then(|look| attr(look, "val"))
            .and_then(|bits| u32::from_str_radix(bits, 16).ok());
        let has = [
            ("firstRow", 0x20),
            ("lastRow", 0x40),
            ("firstColumn", 0x80),
            ("lastColumn", 0x100),
            ("noHBand", 0x200),
            ("noVBand", 0x400),
        ]
        .map(|(name, bit)| {
            let is_on = match look.and_then(|look| attr(look, name)) {
                Some(said) => matches!(said, "1" | "true" | "on"),
                None => bits.is_some_and(|bits| bits & bit != 0),
            };
            is_on != name.starts_with("no")
        });
        let band = |name: &str| {
            let mut sources = own
                .into_iter()
                .chain(chain.iter().filter_map(|&style| child(style, "tblPr")));
            let size = sources.find_map(|node| value(node, name)?.parse::<usize>().ok());
            size.unwrap_or(1).clamp(1, 1000)
        };
        let bands = [band("tblStyleRowBandSize"), band("tblStyleColBandSize")];
        Ok(Self {
            chain,
            own,
            has,
            bands,
        })
    }

    /// The parts of the style that a cell is in, what goes first before the others, with the rows
    /// and columns that each covers.
    fn parts(&self, at: Place) -> Vec<(&'static str, [usize; 4])> {
        let has = |part: usize| self.has[part];
        let (last_row, last_column) = (at.rows - 1, at.columns);
        let is_first = has(FIRST_ROW) && at.row == 0;
        let is_last = has(LAST_ROW) && at.row == last_row && at.rows > 1;
        let is_left = has(FIRST_COLUMN) && at.column == 0;
        let is_right = has(LAST_COLUMN) && at.column + at.span == at.columns;
        let own = [at.row, at.row, at.column, at.column + at.span];
        let mut parts = Vec::new();
        for (name, is_there) in [
            ("nwCell", is_first && is_left),
            ("neCell", is_first && is_right),
            ("swCell", is_last && is_left),
            ("seCell", is_last && is_right),
        ] {
            if is_there {
                parts.push((name, own));
            }
        }
        if is_first {
            parts.push(("firstRow", [0, 0, 0, last_column]));
        }
        if is_last {
            parts.push(("lastRow", [last_row, last_row, 0, last_column]));
        }
        if is_left {
            parts.push(("firstCol", [0, last_row, 0, at.span]));
        }
        if is_right {
            parts.push(("lastCol", [0, last_row, at.column, last_column]));
        }
        if has(ROW_BANDS) && !is_first && !is_last {
            let start = usize::from(has(FIRST_ROW));
            let size = self.bands[0];
            let band = (at.row - start.min(at.row)) / size;
            let first = start + band * size;
            let name = ["band1Horz", "band2Horz"][band % 2];
            parts.push((name, [first, first + size - 1, 0, last_column]));
        }
        if has(COLUMN_BANDS) && !is_left && !is_right {
            let start = usize::from(has(FIRST_COLUMN));
            let size = self.bands[1];
            let band = (at.column - start.min(at.column)) / size;
            let first = start + band * size;
            let name = ["band1Vert", "band2Vert"][band % 2];
            parts.push((name, [0, last_row, first, first + size]));
        }
        parts.push(("wholeTable", [0, last_row, 0, last_column]));
        parts
    }

    /// What the style says with this name of a cell, what goes first before the others.
    fn sources(&self, at: Place, name: &str) -> Vec<(XmlNode<'a>, [usize; 4])> {
        let mut found = Vec::new();
        for (part, region) in self.parts(at) {
            for &style in &self.chain {
                let own = children(style, "tblStylePr")
                    .filter(|node| attr(*node, "type") == Some(part))
                    .filter_map(|node| child(node, name));
                found.extend(own.map(|node| (node, region)));
            }
        }
        let whole = [0, at.rows - 1, 0, at.columns];
        let own = self.chain.iter().filter_map(|&style| child(style, name));
        found.extend(own.map(|node| (node, whole)));
        found
    }

    /// The lines around a cell.
    fn lines(&self, at: Place, cell: Option<XmlNode<'a>>) -> [Said; 4] {
        let whole = [0, at.rows - 1, 0, at.columns];
        let direct = cell.and_then(|own| child(own, "tcBorders"));
        let table = self.own.and_then(|own| child(own, "tblBorders"));
        let of_cells = self.sources(at, "tcPr");
        let of_cells = of_cells
            .into_iter()
            .filter_map(|(node, region)| Some((child(node, "tcBorders")?, region)));
        let of_style = self.sources(at, "tblPr");
        let of_style = of_style
            .into_iter()
            .filter_map(|(node, region)| Some((child(node, "tblBorders")?, region)));
        let others: Vec<_> = table
            .map(|node| (node, whole))
            .into_iter()
            .chain(of_cells)
            .chain(of_style)
            .collect();
        CellSide::EACH.map(|side| {
            let names: &[&str] = match side {
                CellSide::Left => &["left", "start"],
                CellSide::Right => &["right", "end"],
                CellSide::Top => &["top"],
                _ => &["bottom"],
            };
            let find = |node: XmlNode<'a>, names: &[&str]| {
                names
                    .iter()
                    .find_map(|name| child(node, name))
                    .and_then(line_of)
            };
            if let Some(line) = direct.and_then(|node| find(node, names)) {
                return Said {
                    line: Some(line),
                    is_own: true,
                };
            }
            let line = others
                .iter()
                .find_map(|&(node, [top, bottom, left, right])| {
                    let is_edge = match side {
                        CellSide::Top => at.row == top,
                        CellSide::Bottom => at.row == bottom,
                        CellSide::Left => at.column == left,
                        _ => at.column + at.span == right,
                    };
                    let inside = match side {
                        CellSide::Top | CellSide::Bottom => "insideH",
                        _ => "insideV",
                    };
                    match is_edge {
                        true => find(node, names),
                        false => find(node, &[inside]),
                    }
                });
            Said {
                line,
                is_own: false,
            }
        })
    }
}

/// How many columns the cell that starts at `column` covers.
fn width_at(row: &[Cell], column: usize) -> Option<usize> {
    let (cell, rest) = row.get(column..)?.split_first()?;
    let joined = rest.iter().take_while(|cell| cell.joined == Some(LEFT));
    (cell.joined != Some(LEFT)).then(|| 1 + joined.count())
}

/// Word divides its grid wherever any cell of any row ends. Leave out the
/// columns that no row starts a cell in.
fn drop_unused_columns(rows: &mut [Row], widths: &mut Vec<f64>) {
    let width = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
    for column in (1..width).rev() {
        let mut places = rows.iter().filter_map(|row| row.cells.get(column));
        if places.all(|cell| cell.joined == Some(LEFT)) {
            for row in rows.iter_mut().filter(|row| row.cells.len() > column) {
                row.cells.remove(column);
            }
            if column < widths.len() {
                widths[column - 1] += widths.remove(column);
            }
        }
    }
}

/// The share of the page of each column, where someone or a program has sized them.
fn column_widths(table: XmlNode<'_>, count: usize, room: f32) -> Vec<f64> {
    let widths: Option<Vec<_>> = child(table, "tblGrid").and_then(|grid| {
        let columns = grid.children().filter(|node| named(*node, "gridCol"));
        columns
            .map(|column| Some(page_measure(column, "w")? as f64 / 20. / f64::from(room)))
            .collect()
    });
    let Some(mut widths) = widths.filter(|widths| widths.len() == count && room > 0.) else {
        return Vec::new();
    };
    let fixed = child(table, "tblPr")
        .and_then(|pr| child(pr, "tblLayout"))
        .is_some_and(|layout| attr(layout, "type") == Some("fixed"));
    let sized = table_children(table, "tr")
        .flat_map(|row| table_children(row, "tc"))
        .filter_map(|cell| child(child(cell, "tcPr")?, "tcW"))
        .any(|width| matches!(attr(width, "type"), Some("dxa" | "pct")));
    let total: f64 = widths.iter().sum();
    if total <= 0. || !(fixed || sized) {
        return Vec::new();
    }
    // A table of Word reaches into the margins by the room in its cells.
    if total > 0.98 {
        widths.iter_mut().for_each(|width| *width /= total);
    }
    widths
}

/// Shares of the page as whole percentages that add up as the shares do.
fn percentages(widths: &[f64]) -> Vec<u8> {
    let mut edge = 0.;
    let mut last = 0;
    widths
        .iter()
        .map(|width| {
            edge += width * 100.;
            let start = std::mem::replace(&mut last, edge.round() as i32);
            (last - start).clamp(1, 100) as u8
        })
        .collect()
}

/// The line that Folio draws in a table where nothing says another one.
const USUAL: CellLine = CellLine {
    style: LineStyle {
        weight: Weight::THIN,
        pattern: Pattern::Solid,
    },
    color: Some(TextColor::Rgb([214, 219, 224])),
};

/// The lines of a table that is drawn, for each place between two rows and two columns.
struct Drawn {
    across: Vec<Vec<Option<CellLine>>>,
    down: Vec<Vec<Option<CellLine>>>,
}

impl Drawn {
    fn of(rows: &[Row], columns: usize) -> Self {
        let mut across = vec![vec![[Said::default(); 2]; columns]; rows.len() + 1];
        let mut down = vec![vec![[Said::default(); 2]; columns + 1]; rows.len()];
        for (at, row) in rows.iter().enumerate() {
            let mut column = 0;
            while let Some(span) = width_at(&row.cells, column) {
                let [top, right, bottom, left] = row.cells[column].lines;
                let is_joined = row.cells[column].joined.is_some();
                for place in column..column + span {
                    if is_joined {
                        across[at][place] = [Said::default(); 2];
                    } else {
                        across[at][place][1] = top;
                    }
                    across[at + 1][place][0] = bottom;
                }
                down[at][column][1] = left;
                down[at][column + span][0] = right;
                column += span;
            }
        }
        let meet = |both: Vec<Vec<[Said; 2]>>| {
            let row = |row: Vec<[Said; 2]>| row.into_iter().map(|[a, b]| a.meet(b)).collect();
            both.into_iter().map(row).collect()
        };
        Self {
            across: meet(across),
            down: meet(down),
        }
    }
}

impl<'a> Importer<'a, '_> {
    /// The cell of a table that is there to put a box around lines, and how the box looks. It is
    /// as wide as the text, and has a colour or lines on all sides.
    pub(super) fn box_of_table(
        &self,
        node: XmlNode<'a>,
    ) -> Result<Option<(XmlNode<'a>, BoxLook)>, DocxError> {
        let own = child(node, "tblPr");
        if self.in_box {
            return Ok(None);
        }
        let mut rows = table_children(node, "tr");
        let (Some(row), None) = (rows.next(), rows.next()) else {
            return Ok(None);
        };
        let trims = child(row, "trPr");
        let is_gone = trims
            .is_some_and(|own| child(own, "del").is_some() || child(own, "moveFrom").is_some());
        if is_gone {
            return Ok(None);
        }
        let mut cells = table_children(row, "tc");
        let (Some(cell), None) = (cells.next(), cells.next()) else {
            return Ok(None);
        };
        let style = Style::new(self, own)?;
        let at = Place {
            row: 0,
            rows: 1,
            column: 0,
            span: 1,
            columns: 1,
        };
        let props = child(cell, "tcPr");
        let of_style = style.sources(at, "tcPr");
        let fill = props
            .into_iter()
            .chain(of_style.iter().map(|(node, _)| *node))
            .find_map(|own| child(own, "shd"))
            .and_then(shade);
        let lines = style.lines(at, props).map(|said| said.line.flatten());
        let border = match lines.iter().all(Option::is_some) {
            true => lines[0],
            false => None,
        };
        let is_box = match self.own {
            true => own.and_then(|own| value(own, "tblStyle")) == Some(crate::export::BOX),
            false => {
                let mut blocks = Vec::new();
                self.block_nodes(cell, &mut blocks);
                let lines = blocks.iter().filter(|block| super::shows(**block)).count();
                let has_height = trims.is_some_and(|own| child(own, "trHeight").is_some());
                let width: f64 = column_widths(node, 1, self.room).iter().sum();
                // One line in a cell of some height is more likely a place to write.
                let holds = lines > 1 || lines == 1 && !has_height;
                (fill.is_some() || border.is_some()) && holds && width > 0.9
            }
        };
        if !is_box {
            return Ok(None);
        }
        let border = border.map(|line| CellLine {
            style: LineStyle {
                pattern: match line.style.pattern {
                    Pattern::Double => Pattern::Solid,
                    pattern => pattern,
                },
                ..line.style
            },
            ..line
        });
        let room = |side| self.margin(props, &style, side);
        let padding = [("top", "bottom"), ("left", "right")]
            .map(|(one, other)| ((room(one) + room(other)) / 2.).min(72.));
        let look = BoxLook {
            fill,
            border,
            corner: 0.,
            padding,
        };
        Ok(Some((cell, look)))
    }

    pub(super) fn boxed(
        &mut self,
        node: XmlNode<'a>,
        (cell, look): (XmlNode<'a>, BoxLook),
        upcoming: &[(usize, usize)],
    ) -> Result<(), DocxError> {
        let own = child(node, "tblPr");
        let level = self.table_level(own, upcoming);
        let style = Style::new(self, own)?;
        let at = Place {
            row: 0,
            rows: 1,
            column: 0,
            span: 1,
            columns: 1,
        };
        let of_style = |name| {
            let sources = style.sources(at, name).into_iter();
            sources.map(|(node, _)| node).collect::<Vec<_>>()
        };
        let width = (self.room - 2. * look.padding[1]).max(1.);
        self.in_box = true;
        let result = if level == 0 {
            self.blocks.push(0, "", &look.head())?;
            let saved = (
                std::mem::replace(&mut self.room, width),
                std::mem::replace(&mut self.behind, look.fill),
                std::mem::replace(&mut self.table_forms, of_style("pPr")),
                std::mem::replace(&mut self.table_looks, of_style("rPr")),
            );
            let result = self.body(cell);
            (self.room, self.behind, self.table_forms, self.table_looks) = saved;
            self.extra = 0.;
            result.and_then(|()| self.blocks.push(0, "", ":::"))
        } else {
            let lines = self.held(cell, width, look.fill);
            lines.and_then(|lines| {
                let lines = format!("{}\n{lines}\n:::", look.head());
                self.push_apart(level, &lines, None)
            })
        };
        self.in_box = false;
        result
    }

    /// In how many of the open items a table is.
    fn table_level(&self, own: Option<XmlNode<'a>>, upcoming: &[(usize, usize)]) -> usize {
        own.and_then(|pr| child(pr, "tblInd"))
            .filter(|ind| attr(*ind, "type") == Some("dxa"))
            .and_then(|ind| attr(ind, "w"))
            .and_then(|n| n.parse::<usize>().ok())
            .map_or(0, |twips| self.blocks.enclosing(twips))
            .max(self.blocks.required(upcoming, None))
            .min(self.blocks.columns.len())
    }

    pub(super) fn table(
        &mut self,
        node: XmlNode<'a>,
        upcoming: &[(usize, usize)],
    ) -> Result<(), DocxError> {
        let location = LossLocation::Table(self.table_count);
        let own = child(node, "tblPr");
        let style = Style::new(self, own)?;
        let nodes: Vec<_> = table_children(node, "tr")
            .filter(|row| {
                child(*row, "trPr")
                    .is_none_or(|pr| child(pr, "del").is_none() && child(pr, "moveFrom").is_none())
            })
            .collect();
        let of_grid = child(node, "tblGrid").map_or(0, |grid| children(grid, "gridCol").count());
        let saved = (
            self.base,
            self.ground,
            std::mem::take(&mut self.table_forms),
            std::mem::take(&mut self.table_looks),
        );
        let mut rows: Vec<Row> = Vec::new();
        for (row_index, &row) in nodes.iter().enumerate() {
            let row = self.table_row(row, (row_index, nodes.len(), of_grid), &style, &rows)?;
            if !row.cells.is_empty() {
                rows.push(row);
            }
        }
        (self.base, self.ground, self.table_forms, self.table_looks) = saved;
        let count = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
        // Folio leaves the widths open where nothing is said of them.
        let is_open = self.own
            && child(node, "tblPr")
                .and_then(|props| child(props, "tblW"))
                .is_some_and(|width| attr(width, "type") == Some("auto"));
        let mut widths = match is_open {
            true => Vec::new(),
            false => column_widths(node, count, self.room),
        };
        drop_unused_columns(&mut rows, &mut widths);
        let widths = percentages(&widths);
        let ends = self.write_words(&mut rows, &widths, own, &style);

        let level = self.table_level(own, upcoming);
        let indent = " ".repeat(self.blocks.column(level));
        let mut source = String::new();
        for (index, (row, end)) in rows.into_iter().zip(ends).enumerate() {
            if index != 0 {
                source.push('\n');
                source.push_str(&indent);
            }
            for cell in row.cells {
                if let Some(mark) = cell.joined {
                    source.push_str(mark);
                    continue;
                }
                source.push_str(if cell.is_header { "|= " } else { "| " });
                let captured = Capture::from_items(&cell.items);
                let items = captured.as_ref().map_or(&cell.items, |(clean, _)| clean);
                let mut changes = Changes::default();
                let words = text::source(items, Context::Cell, "", &mut changes)?;
                changes.record(&mut self.losses, &location);
                if let Some((_, capture)) = captured {
                    let base = self.blocks.lines.len() + indent.len() + source.len();
                    capture.positions(&words, Context::Cell, base, &mut self.comment_positions);
                }
                source.push_str(&words);
                if !cell.words.is_empty() {
                    if !words.is_empty() {
                        source.push(' ');
                    }
                    write!(source, "{{{}}}", cell.words.join(" ")).unwrap();
                }
                source.push(' ');
            }
            source.push('|');
            if !end.is_empty() {
                write!(source, " {{{}}}", end.join(" ")).unwrap();
            }
            if source.len() > MAX_SOURCE_BYTES {
                return Err(SOURCE_LIMIT);
            }
        }
        if !source.is_empty() {
            self.blocks.push(level, "", &source)?;
        }
        Ok(())
    }

    fn table_row(
        &mut self,
        row: XmlNode<'a>,
        (row_index, count, of_grid): (usize, usize, usize),
        style: &Style<'a>,
        above: &[Row],
    ) -> Result<Row, DocxError> {
        let location = LossLocation::Table(self.table_count);
        let own = child(row, "trPr");
        let is_repeated = own
            .and_then(|pr| child(pr, "tblHeader"))
            .is_some_and(enabled);
        let skipped = own
            .and_then(|own| value(own, "gridBefore"))
            .and_then(|count| count.parse::<usize>().ok())
            .map_or(0, |count| count.min(MAX_SPAN));
        let mut cells = Vec::new();
        cells.resize_with(skipped, || Cell::empty(is_repeated));
        let nodes: Vec<_> = table_children(row, "tc").collect();
        let span_of = |cell: XmlNode<'a>| {
            child(cell, "tcPr")
                .and_then(|own| value(own, "gridSpan"))
                .and_then(|count| count.parse::<usize>().ok())
                .map_or(1, |count| count.clamp(1, MAX_SPAN))
        };
        let own_columns = skipped + nodes.iter().map(|&cell| span_of(cell)).sum::<usize>();
        for (cell_index, &cell) in nodes.iter().enumerate() {
            let own = child(cell, "tcPr");
            let span = span_of(cell);
            let mut continues = false;
            if let Some(own) = own {
                if child(own, "cellDel").is_some() {
                    continue;
                }
                if child(own, "hMerge").is_some() || child(own, "cellMerge").is_some() {
                    self.losses.add(&location, LossKind::MergedCellsFlattened);
                }
                continues =
                    child(own, "vMerge").is_some_and(|merge| attr(merge, "val") != Some("restart"));
            }
            let at = Place {
                row: row_index,
                rows: count,
                column: cells.len(),
                span,
                columns: own_columns.max(if skipped == 0 { 0 } else { of_grid }),
            };
            let mut read = self.table_cell(cell, own, cell_index, at, style)?;
            read.is_header = is_repeated
                || read.is_header
                || row_index == 0
                    && style.has[FIRST_ROW]
                    && !style.chain.is_empty()
                    && read.is_bold;
            let over = above
                .last()
                .and_then(|row| width_at(&row.cells, cells.len()));
            let is_joined = continues && !read.has_text() && over == Some(span);
            if continues && !is_joined {
                self.losses.add(&location, LossKind::MergedCellsFlattened);
            }
            cells.push(match is_joined {
                true => Cell {
                    joined: Some("|^ "),
                    ..read
                },
                false => read,
            });
            // The columns after a merged cell keep their places.
            let width = cells.len() + span - 1;
            cells.resize_with(width, || Cell::joined(LEFT));
        }
        // A row is of headers as a whole if its texts are.
        let mut texts = cells
            .iter()
            .filter(|cell| cell.joined.is_none() && cell.has_text())
            .peekable();
        let is_header = texts.peek().is_some() && texts.all(|cell| cell.is_header);
        if is_header {
            for cell in &mut cells {
                cell.is_header |= cell.joined.is_none();
            }
        }
        let height = own
            .and_then(|own| child(own, "trHeight"))
            .and_then(|height| attr(height, "val")?.parse::<f32>().ok())
            .map(|twips| twips / 20.);
        Ok(Row { cells, height })
    }

    fn table_cell(
        &mut self,
        cell: XmlNode<'a>,
        own: Option<XmlNode<'a>>,
        index: usize,
        at: Place,
        style: &Style<'a>,
    ) -> Result<Cell, DocxError> {
        let location = LossLocation::Table(self.table_count);
        let of_style = |name| {
            let sources = style.sources(at, name).into_iter();
            sources.map(|(node, _)| node).collect::<Vec<_>>()
        };
        let cells = of_style("tcPr");
        let find = |name| {
            own.into_iter()
                .chain(cells.iter().copied())
                .find_map(move |own| child(own, name))
        };
        let fill = find("shd").and_then(shade);
        let vertical = match find("vAlign").and_then(|node| attr(node, "val")) {
            Some("center" | "both") => VerticalAlignment::Middle,
            Some("bottom") => VerticalAlignment::Bottom,
            _ => VerticalAlignment::Top,
        };
        self.ground = fill;
        self.table_forms = of_style("pPr");
        self.table_looks = of_style("rPr");
        let was_in_cell = std::mem::replace(&mut self.in_cell, true);
        let mut blocks = Vec::new();
        self.block_nodes(cell, &mut blocks);
        let mut items = Vec::new();
        // Empty paragraphs that end a cell are left out.
        let mut written = 0;
        let mut first: Option<Form> = None;
        let mut last = 0.;
        let mut lines = 0.;
        let mut is_header = false;
        for (number, &block) in blocks.iter().enumerate() {
            let paragraph_location = LossLocation::TableParagraph {
                table: self.table_count,
                row: at.row + 1,
                cell: index + 1,
                paragraph: number + 1,
            };
            if number != 0 && !deleted_mark(blocks[number - 1]) {
                items.push(Inline::Break);
            }
            let start = items.len();
            if named(block, "tbl") {
                self.losses.add(&location, LossKind::NestedTableFlattened);
                let mut previous = None;
                for p in block
                    .descendants()
                    .filter(|&node| named(node, "p") && accepted(node))
                {
                    // Each row of the inner table is a line of the cell.
                    let row = p.ancestors().find(|&node| named(node, "tr"));
                    match previous.replace(row) {
                        None => {}
                        Some(last) if last == row => {
                            push_text(&mut items, " ", Default::default());
                        }
                        Some(_) => items.push(Inline::Break),
                    }
                    self.start_look(p)?;
                    self.inline(p, &location, &mut items, 0)?;
                }
            } else {
                let described = self.describe(block)?;
                self.base = described.look;
                is_header |= described.style_id == Some(crate::export::TABLE_HEADER_CELL);
                if let Some((id, level)) = described.list
                    && let Some(marker) = self.numbering.next(id, level)
                {
                    let label = match marker {
                        super::Marker::Bullet => "•".to_owned(),
                        super::Marker::Number { text, .. } => text,
                    };
                    if !label.is_empty() {
                        self.charge_repeated_text(label.len())?;
                        let mut look = self.base;
                        look.style.look = self.text_look(&look);
                        push_text(&mut items, &format!("{label} "), look.style);
                    }
                }
                self.inline(block, &paragraph_location, &mut items, 0)?;
                let size = self.text_look(&described.look).size;
                let size = size.map_or(self.house.style.size, TextSize::points);
                let font = described.look.font_of().unwrap_or(self.house.style.font);
                let times = described.form.line_spacing(font, size).unwrap_or(1.);
                if first.is_none() {
                    lines = (times - self.house.style.line_spacing) * size * 1.25;
                }
                last = described.form.below;
                first.get_or_insert(described.form);
            }
            if items.len() > start {
                written = items.len();
            }
        }
        self.in_cell = was_in_cell;
        items.truncate(written);
        let items = self.resolve_fields(items, &location)?;
        let mut items = self.flatten_objects(items, &location);
        // A cell has no tab stops, so a line to write on is a row of signs there.
        for item in &mut items {
            if let Inline::Text(text, style) = item
                && style.underline
            {
                *text = text.replace('\t', &" ".repeat(13));
            }
        }
        let mut items = text::lines_to_write_on(items, self.house.style, 0., &mut Form::default());
        self.languages.correct(&mut items, text::marked);
        let (look, is_bold, _) = text::whole_look(&items);
        let form = first.unwrap_or_default();
        let margins = ["top", "bottom"].map(|side| self.margin(own, style, side));
        Ok(Cell {
            is_header,
            look,
            is_bold,
            items,
            alignment: match form.alignment {
                Some(folio_format::BlockAlignment::Center) => Some("center"),
                Some(folio_format::BlockAlignment::Right) => Some("right"),
                _ => None,
            },
            fill,
            vertical,
            lines: style.lines(at, own),
            room: ((margins[0] + margins[1] + form.above + last + lines) / 2.).max(0.),
            ..Cell::empty(false)
        })
    }

    /// The room between an edge of a cell and its text, in points.
    fn margin(&self, own: Option<XmlNode<'a>>, style: &Style<'a>, side: &str) -> f32 {
        let of_cell = own.and_then(|own| child(own, "tcMar"));
        let of_table = style.own.into_iter().chain(
            style
                .chain
                .iter()
                .filter_map(|&style| child(style, "tblPr")),
        );
        let mut sources = of_cell
            .into_iter()
            .chain(of_table.filter_map(|own| child(own, "tblCellMar")));
        let other = match side {
            "left" => "start",
            "right" => "end",
            side => side,
        };
        let found = sources.find_map(|node| {
            let node = child(node, side).or_else(|| child(node, other))?;
            attr(node, "w")?.parse::<f32>().ok()
        });
        let usual = if matches!(side, "left" | "right") {
            108.
        } else {
            0.
        };
        found.unwrap_or(usual).clamp(0., 1440.) / 20.
    }

    /// Finds what the table, its rows and its cells say. Gives the words of the rows.
    fn write_words(
        &mut self,
        rows: &mut [Row],
        widths: &[u8],
        own: Option<XmlNode<'a>>,
        style: &Style<'a>,
    ) -> Vec<Vec<String>> {
        let count = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
        let mut ends = vec![Vec::new(); rows.len()];
        if count == 0 || rows[0].cells.is_empty() {
            return ends;
        }
        let real = |cell: &&Cell| cell.joined.is_none();
        let cells = || rows.iter().flat_map(|row| &row.cells).filter(real);
        let mut words = Vec::new();
        let expected = self.house.text(Role::Text, 0);

        // ---- The whole table ----
        let length = |cell: &Cell| text::whole_look(&cell.items).2;
        let size = most_of(cells().filter_map(|cell| Some((cell.look.size?, length(cell)))));
        let font = most_of(cells().filter_map(|cell| Some((cell.look.font?, length(cell)))));
        let of_table = TextLook {
            size,
            font,
            ..TextLook::default()
        };
        let whole = expected.with(of_table);
        let drawn = Drawn::of(rows, count);
        let (mode, line) = table_lines(&drawn, rows.len());
        if mode != "all" || line != USUAL {
            let value = match mode {
                "none" => "none".to_owned(),
                mode if line == USUAL => mode.to_owned(),
                mode => format!("{mode} {}", CellLine::write(Some(line))),
            };
            words.push(write_word("lines", &value));
        }
        let room = most_of(
            cells()
                .filter(|cell| cell.has_text())
                .map(|cell| (self.house.room(cell.room), 1)),
        );
        let side = (self.margin(None, style, "left") + self.margin(None, style, "right")) / 2.;
        let room = room.unwrap_or_default().value().min(72.);
        let side = side.min(72.);
        if (room - folio_format::table::CELL_PAD_Y).abs() > 0.3
            || (side - folio_format::table::CELL_PAD_X).abs() > 0.3
        {
            let side = self.house.room(side);
            words.push(write_word(
                "padding",
                &format!("{},{side}", Measure::new(room)),
            ));
        }
        let place = own.and_then(|own| value(own, "jc"));
        let total: u32 = widths.iter().map(|width| u32::from(*width)).sum();
        if total > 0 && total < 98 {
            match place {
                Some("center") => words.push("place=center".into()),
                Some("right" | "end") => words.push("place=right".into()),
                _ => {}
            }
        }
        let look = of_table.beyond(expected).to_string();
        if !look.is_empty() {
            words.push(look);
        }

        // ---- What each has beside it ----
        let tints = mode == "all";
        let mut looks: Vec<Vec<Vec<(&'static str, String)>>> = Vec::new();
        for row in rows.iter_mut() {
            let mut of_row = Vec::new();
            for column in 0..row.cells.len() {
                let cell = &mut row.cells[column];
                let mut own = Vec::new();
                if cell.joined.is_none() {
                    let is_usual = cell.is_header && tints;
                    match cell.fill {
                        Some(crate::export::HEADER_TINT) if is_usual => {}
                        Some(fill) => own.push(("fill", fill.to_string())),
                        None if is_usual => own.push(("fill", "none".into())),
                        None => {}
                    }
                    let is_on_dark = cell.fill.is_some_and(|fill| is_dark(fill.rgb()));
                    let usual = match is_on_dark {
                        true => TextColor::from_rgb([255; 3]),
                        false => self.house.style.color,
                    };
                    let color = cell.look.color.filter(|color| *color != usual);
                    if let Some(color) = color {
                        own.push(("color", color.to_string()));
                    }
                    // The words of any other cell are bold by their marks.
                    if cell.has_text() && cell.is_header && !cell.is_bold {
                        own.push(("bold", "no".into()));
                    }
                    if cell.vertical != VerticalAlignment::Top {
                        own.push(("vertical", cell.vertical.name().into()));
                    }
                    let line = TextLook {
                        color: Some(cell.look.color.unwrap_or(usual)),
                        ..whole
                    };
                    text::relative(&mut cell.items, line);
                }
                of_row.push(own);
            }
            looks.push(of_row);
        }
        self.write_lines(rows, &drawn, (mode, line), &mut looks);
        self.write_alignments(rows, widths, &mut looks, count);

        // ---- What all cells of a row have ----
        for (at, row) in rows.iter_mut().enumerate() {
            let own: Vec<_> = (0..row.cells.len())
                .filter(|&column| row.cells[column].joined.is_none())
                .collect();
            let least = row.height.filter(|height| {
                let size = whole.size.map_or(self.house.style.size, TextSize::points);
                *height > size * 1.25 + 2. * room + 1.
            });
            if let Some(height) = least {
                let height = Measure::of_points(height.min(1400.));
                ends[at].push(write_word("height", &height.to_string()));
            }
            for name in [
                "fill", "color", "bold", "vertical", "align", "top", "bottom",
            ] {
                let find = |column: usize| {
                    let words = &looks[at][column];
                    words.iter().find(|(own, _)| *own == name)
                };
                // A cell without text says nothing of how that looks.
                let of_text = matches!(name, "color" | "bold" | "align");
                let mut all = own
                    .iter()
                    .filter(|&&column| !of_text || row.cells[column].has_text());
                let Some((_, first)) = all.next().and_then(|&column| find(column)) else {
                    continue;
                };
                let first = first.clone();
                let is_same = all.all(|&column| find(column).is_some_and(|(_, own)| *own == first));
                if own.len() > 1 && is_same {
                    ends[at].push(write_word(name, &first));
                    for &column in &own {
                        looks[at][column].retain(|(own, _)| *own != name);
                    }
                }
            }
            for column in own {
                let words = std::mem::take(&mut looks[at][column]);
                let words = words.iter().map(|(name, value)| write_word(name, value));
                let cell = &mut row.cells[column];
                cell.words.extend(words);
                if cell.is_header && cell.is_bold {
                    text::clear_bold(&mut cell.items);
                }
            }
        }
        let first = rows[0].cells.iter_mut().find(|cell| cell.joined.is_none());
        if let Some(first) = first {
            words.append(&mut first.words);
            first.words = words;
        }
        ends
    }

    /// The lines that are not those of the whole table.
    fn write_lines(
        &self,
        rows: &[Row],
        drawn: &Drawn,
        (mode, line): (&str, CellLine),
        looks: &mut [Vec<Vec<(&'static str, String)>>],
    ) {
        let last_row = rows.len();
        let usual_across = |place: usize| match mode {
            "all" => Some(line),
            "rows" if place > 0 && place < last_row => Some(line),
            _ => None,
        };
        let usual_down = (mode == "all").then_some(line);
        for (at, row) in rows.iter().enumerate() {
            let columns = row.cells.len();
            for column in 0..columns {
                if row.cells[column].joined.is_some() {
                    continue;
                }
                let span = width_at(&row.cells, column).unwrap_or(1);
                let height = 1 + rows[at + 1..]
                    .iter()
                    .take_while(|row| {
                        row.cells
                            .get(column)
                            .is_some_and(|cell| cell.joined == Some("|^ "))
                    })
                    .count();
                let mut say = |name, line: Option<CellLine>, usual: Option<CellLine>| {
                    if line != usual {
                        looks[at][column].push((name, CellLine::write(line)));
                    }
                };
                if at == 0 {
                    say("top", drawn.across[0][column], usual_across(0));
                }
                let below = at + height;
                say("bottom", drawn.across[below][column], usual_across(below));
                if column == 0 {
                    say("left", drawn.down[at][0], usual_down);
                }
                say("right", drawn.down[at][column + span], usual_down);
            }
        }
    }

    /// One cell speaks for its column: the first header, or else the first cell. It says the
    /// width and how most of the column stands. The others say it where they do not.
    fn write_alignments(
        &self,
        rows: &mut [Row],
        widths: &[u8],
        looks: &mut [Vec<Vec<(&'static str, String)>>],
        count: usize,
    ) {
        for column in 0..count {
            let own: Vec<_> = (0..rows.len())
                .filter(|&row| {
                    let cells = &rows[row].cells;
                    width_at(cells, column) == Some(1) && cells[column].joined.is_none()
                })
                .collect();
            let header = own.iter().find(|&&row| rows[row].cells[column].is_header);
            let home = header.or(own.first()).copied();
            let texts = own.iter().map(|&row| &rows[row].cells[column]);
            let texts = texts.filter(|cell| cell.has_text());
            let all = most_of(texts.map(|cell| (cell.alignment, 1))).flatten();
            for (at, row) in rows.iter_mut().enumerate() {
                let is_alone = own.contains(&at);
                let Some(cell) = row
                    .cells
                    .get_mut(column)
                    .filter(|cell| cell.joined.is_none())
                else {
                    continue;
                };
                if home == Some(at) {
                    if let Some(width) = widths.get(column) {
                        cell.words.push(format!("width={width}%"));
                    }
                    if let Some(all) = all {
                        cell.words.push(format!("align={all}"));
                    }
                    continue;
                }
                let usual = all.filter(|_| is_alone);
                if cell.has_text() && cell.alignment != usual {
                    looks[at][column].push(("align", cell.alignment.unwrap_or("left").into()));
                }
            }
        }
    }
}

/// How the lines of a table are said with the fewest words.
fn table_lines(drawn: &Drawn, rows: usize) -> (&'static str, CellLine) {
    let inner = |place: usize| place > 0 && place < rows;
    let across = || {
        let rows = drawn.across.iter().enumerate();
        rows.flat_map(|(place, row)| row.iter().map(move |line| (place, *line)))
    };
    let down = || drawn.down.iter().flat_map(|row| row.iter().copied());
    let mut best = ("none", USUAL, usize::MAX);
    for mode in ["all", "none", "rows"] {
        let there = |(place, _): &(usize, Option<CellLine>)| mode == "all" || inner(*place);
        let lines = across().filter(there).filter_map(|(_, line)| line);
        let sides = down().filter(|_| mode == "all").flatten();
        let line = most_of(lines.chain(sides).map(|line| (line, 1))).unwrap_or(USUAL);
        let wrong_across = across().filter(|(place, own)| {
            let usual = match mode {
                "all" => true,
                "rows" => inner(*place),
                _ => false,
            };
            *own != usual.then_some(line)
        });
        let wrong = wrong_across.count()
            + down()
                .filter(|own| *own != (mode == "all").then_some(line))
                .count();
        // What it says for the whole table counts as well.
        let wrong = wrong * 4 + usize::from(line != USUAL) + usize::from(mode != "all");
        if wrong < best.2 {
            best = (mode, line, wrong);
        }
    }
    (best.0, best.1)
}
