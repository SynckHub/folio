//! Table source and geometry shared by the editor and print.

use crate::{
    BlockAlignment, CellLine, CellLook, ColumnAlignment, Document, Kind, Measure, Node, RunKind,
    TableLines, TableLook, TextRole,
};
use std::ops::Range;

pub const CELL_PAD_X: f32 = 9.;
pub const CELL_PAD_Y: f32 = 6.;
const COLUMN_MIN: f32 = 60.;
/// Room for a letter or two, however small the width in the document.
pub const COLUMN_NARROWEST: f32 = 2. * CELL_PAD_X + 14.;
const COLUMN_READABLE_MAX: f32 = 144.;

#[derive(Clone, Copy)]
pub struct ColumnMeasure {
    width: Option<u8>,
    minimum: f32,
    preferred: f32,
    /// Whether a cell is in this column alone.
    has_cells: bool,
}

impl ColumnMeasure {
    /// A column with its width in percent, when the document gives one.
    pub fn new(width: Option<u8>) -> Self {
        Self {
            width,
            minimum: COLUMN_MIN,
            preferred: COLUMN_MIN,
            has_cells: false,
        }
    }

    /// Take in a cell of one column: its text, the width of its longest line
    /// and the room around it. A header stays on one line if it can, and other
    /// text needs room for its longest word.
    pub fn measure(&mut self, text: &str, width: f32, padding: f32, header: bool) {
        self.has_cells = true;
        self.preferred = self.preferred.max(width + padding);
        let length = |text: &str| text.chars().count();
        let line = text.split('\n').map(length).max().unwrap_or(0);
        let word = text.split_whitespace().map(length).max().unwrap_or(0);
        let needed = if header || word >= line {
            width
        } else {
            // One character more, since letters are not equally wide.
            width * (word + 1) as f32 / line as f32
        };
        self.minimum = self
            .minimum
            .max((needed + padding).min(COLUMN_READABLE_MAX));
    }
}

/// Give the columns that have a width theirs. The others start with their
/// readable widths and share the room that is left, towards measured content.
/// Those that are only in cells across several columns need no more than that room.
/// A table that is too wide is made narrower. One that can scroll does so
/// before its columns get too narrow to read.
pub fn column_widths(columns: &[ColumnMeasure], measure: f32, can_scroll: bool) -> Vec<f32> {
    let own = |column: &ColumnMeasure| {
        let width = f32::from(column.width?) / 100.;
        // On paper one is as narrow as it says, such as between two signatures.
        let least = if can_scroll { COLUMN_NARROWEST } else { 1. };
        Some((measure * width).max(least))
    };
    let is_joined = |column: &ColumnMeasure| column.width.is_none() && !column.has_cells;
    let (joined, others): (Vec<_>, Vec<_>) = columns.iter().partition(|one| is_joined(one));
    let others = others.iter().map(|one| own(one).unwrap_or(one.minimum));
    let part = (measure - others.sum::<f32>()) / joined.len().max(1) as f32;
    let least = if can_scroll { COLUMN_NARROWEST } else { 1. };
    let part = part.clamp(least, COLUMN_MIN);
    let columns: Vec<_> = columns
        .iter()
        .map(|column| match is_joined(column) {
            true => ColumnMeasure {
                minimum: part,
                preferred: part,
                ..*column
            },
            false => *column,
        })
        .collect();
    let taken: f32 = columns.iter().filter_map(own).sum();
    let free = || columns.iter().filter(|column| column.width.is_none());
    let minimum: f32 = free().map(|column| column.minimum).sum();
    let room = (measure - taken - minimum).max(0.);
    let extra: f32 = free().map(|column| column.preferred - column.minimum).sum();
    let scale = if extra > room { room / extra } else { 1. };
    let spare = (room - extra).max(0.) / free().count().max(1) as f32;
    let mut widths: Vec<_> = columns
        .iter()
        .map(|column| {
            own(column)
                .unwrap_or(column.minimum + (column.preferred - column.minimum) * scale + spare)
        })
        .collect();
    let total: f32 = widths.iter().sum();
    if total > measure {
        let scale = measure / total;
        for width in &mut widths {
            let least = if can_scroll {
                width.min(COLUMN_MIN)
            } else {
                0.
            };
            *width = (*width * scale).max(least);
        }
    }
    widths
}

/// Byte offsets of pipes that would separate cells in a physical table row.
pub fn separator_offsets(source: &str) -> Vec<usize> {
    let mut offsets = Vec::new();
    crate::blocks::scan_table_pipes(source, 0..source.len(), |at| offsets.push(at));
    offsets
}

/// Every place of a row's grid, those joined to another cell included.
pub fn cells(row: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    row.children()
        .filter(|cell| matches!(cell.kind(), Kind::Cell | Kind::HeaderCell) || is_joined(*cell))
}

/// A cell of a table and how much of the grid it covers.
#[derive(Clone, Copy)]
pub struct GridCell<'a> {
    pub node: Node<'a>,
    pub column: usize,
    pub columns: usize,
    pub rows: usize,
    /// With what its row says.
    pub look: CellLook,
    of_row: Option<ColumnAlignment>,
}

impl GridCell<'_> {
    /// Its own alignment, that of its row, or else that of its column. The cell that speaks for
    /// a column has none of its own, and one across several columns is in none.
    pub fn alignment(&self, columns: &[Column]) -> ColumnAlignment {
        let column = columns.get(self.column).filter(|_| self.columns == 1);
        let speaks = column.is_some_and(|column| column.by == Some(self.node.span().start));
        let own = own_alignment(self.node).filter(|_| !speaks);
        let of_column = || column.map(|column| column.alignment());
        own.or(self.of_row).or_else(of_column).unwrap_or_default()
    }

    /// Whether it, its row or its column says one, which can be the left.
    pub fn has_alignment(&self, columns: &[Column]) -> bool {
        let column = columns.get(self.column).filter(|_| self.columns == 1);
        own_alignment(self.node).is_some()
            || self.of_row.is_some()
            || column.is_some_and(|column| column.by.is_some())
    }
}

/// The cells of each row, without the places that are joined to another cell.
pub fn grid(table: Node<'_>) -> Vec<Vec<GridCell<'_>>> {
    let mut grid: Vec<Vec<GridCell<'_>>> = Vec::new();
    // The row and index of the cell that reaches each column of the last row.
    let mut above: Vec<(usize, usize)> = Vec::new();
    for (row, node) in table.children().enumerate() {
        let of_row = row_look(node);
        let placed = own_alignment(node);
        let mut own: Vec<GridCell<'_>> = Vec::new();
        let mut reached = Vec::new();
        for (column, node) in cells(node).enumerate() {
            reached.push(match node.kind() {
                Kind::JoinedLeft => {
                    let last = *reached.last().unwrap();
                    if last == (row, own.len().wrapping_sub(1)) {
                        own.last_mut().unwrap().columns += 1;
                    }
                    last
                }
                Kind::JoinedAbove => {
                    let (row, index) = above[column];
                    grid[row][index].rows += 1;
                    (row, index)
                }
                _ => {
                    own.push(GridCell {
                        node,
                        column,
                        columns: 1,
                        rows: 1,
                        look: of_row.with(node.child(Kind::Attributes)),
                        of_row: placed,
                    });
                    (row, own.len() - 1)
                }
            });
        }
        grid.push(own);
        above = reached;
    }
    grid
}

/// What the group of a cell or of a row says itself.
fn own_alignment(node: Node<'_>) -> Option<ColumnAlignment> {
    let mut tokens = node.child(Kind::Attributes)?.children();
    tokens.find_map(|token| match token.kind() {
        Kind::Alignment(alignment) => Some(column_alignment(alignment)),
        _ => None,
    })
}

/// What a row says about the look of all its cells.
pub fn row_look(row: Node<'_>) -> CellLook {
    CellLook::default().with(row.child(Kind::Attributes))
}

/// How high a row is at least, in points.
pub fn row_height(row: Node<'_>) -> Option<f32> {
    let group = row.child(Kind::Attributes)?;
    group.children().find_map(|token| match token.kind() {
        Kind::Height(height) => Some(height.points()),
        _ => None,
    })
}

/// What a table says of all its cells.
pub fn look(table: Node<'_>) -> TableLook {
    let mut look = TableLook::default();
    let group = first_cell(table).child(Kind::Attributes);
    for token in group.into_iter().flat_map(Node::children) {
        match token.kind() {
            Kind::TableLines(lines, line) => (look.lines, look.line) = (lines, line),
            Kind::Font(font) => look.font = Some(font),
            Kind::Size(size) => look.size = Some(size),
            Kind::Padding(up, side) => look.padding = Some([up, side]),
            Kind::TablePlace(place) => look.place = Some(place),
            _ => {}
        }
    }
    look
}

impl TableLook {
    /// Puts the line of the table where it has one and nothing is said.
    pub fn draw(self, rows: &mut [RowLines]) {
        let line = self.line.filter(|_| self.lines != TableLines::None);
        let Some(line) = line else { return };
        let has_sides = self.lines == TableLines::All;
        let last = rows.len().saturating_sub(1);
        for (at, row) in rows.iter_mut().enumerate() {
            let above = row.top.iter_mut().filter(|_| at > 0 || has_sides);
            let below = row.bottom.iter_mut().filter(|_| at < last || has_sides);
            let sides = row.sides.iter_mut().filter(|_| has_sides);
            for side in above.chain(below).chain(sides) {
                *side = side.or(Some(Some(line)));
            }
        }
    }

    /// Above and below the text of a cell, and at its sides, in points.
    pub fn padding(self) -> [f32; 2] {
        self.padding.map_or([CELL_PAD_Y, CELL_PAD_X], |padding| {
            padding.map(Measure::value)
        })
    }

    /// Whether a header cell has a colour of its own behind it.
    pub fn tints_header(self) -> bool {
        self.lines == TableLines::All
    }
}

pub fn is_joined(cell: Node<'_>) -> bool {
    matches!(cell.kind(), Kind::JoinedLeft | Kind::JoinedAbove)
}

/// What the cells of a column say about all of it. The first cell to give a
/// value counts, and a cell across several columns speaks for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Column {
    pub placed: Option<BlockAlignment>,
    /// Where the cell starts that says it.
    pub(crate) by: Option<usize>,
    /// In percent of the room for the table.
    pub width: Option<u8>,
}

impl Column {
    pub fn new(placed: Option<BlockAlignment>, width: Option<u8>) -> Self {
        Self {
            placed,
            by: None,
            width,
        }
    }

    pub fn alignment(self) -> ColumnAlignment {
        column_alignment(self.placed)
    }
}

pub fn columns(grid: &[Vec<GridCell<'_>>]) -> Vec<Column> {
    let cells = || grid.iter().flatten();
    let count = cells().map(|cell| cell.column + cell.columns).max();
    let mut columns = vec![Column::default(); count.unwrap_or(0)];
    for cell in cells().filter(|cell| cell.columns == 1) {
        let column = &mut columns[cell.column];
        if column.by.is_none() && own_alignment(cell.node).is_some() {
            column.placed = cell.node.alignment();
            column.by = Some(cell.node.span().start);
        }
        column.width = column.width.or(cell.node.width());
    }
    columns
}

/// The lines beside the cells of one row: for each column, and for each place between two
/// columns, what the cells there say. `None` where they say nothing, and `Some(None)` where
/// there is no line, as inside of joined cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowLines {
    pub top: Vec<Option<Option<CellLine>>>,
    pub bottom: Vec<Option<Option<CellLine>>>,
    /// One more than there are columns.
    pub sides: Vec<Option<Option<CellLine>>>,
}

/// What stands between two cells is what the one on the right or below says of it, or else the
/// other one.
pub fn row_lines(grid: &[Vec<GridCell<'_>>]) -> Vec<RowLines> {
    let count = columns(grid).len();
    let mut across = vec![vec![None; count]; grid.len() + 1];
    let mut down = vec![vec![None; count + 1]; grid.len()];
    for is_last in [false, true] {
        for (row, cells) in grid.iter().enumerate() {
            for cell in cells {
                let [top, right, bottom, left] = cell.look.lines;
                let rows = row..row + cell.rows;
                let own = cell.column..cell.column + cell.columns;
                let sides = if is_last {
                    [(rows.start, top), (rows.end, None)]
                } else {
                    [(rows.start, None), (rows.end, bottom)]
                };
                for (place, line) in sides.into_iter().filter(|(_, line)| line.is_some()) {
                    across[place][own.clone()].fill(line);
                }
                for down in &mut down[rows.clone()] {
                    let (place, line) = if is_last {
                        (own.start, left)
                    } else {
                        (own.end, right)
                    };
                    down[place] = line.or(down[place]);
                    down[own.start + 1..own.end].fill(Some(None));
                }
                for across in &mut across[rows.start + 1..rows.end] {
                    across[own.clone()].fill(Some(None));
                }
            }
        }
    }
    let rows = down.into_iter().enumerate();
    rows.map(|(row, sides)| RowLines {
        top: across[row].clone(),
        bottom: across[row + 1].clone(),
        sides,
    })
    .collect()
}

/// Neighbours that say the same: what they say, and which they are.
pub fn alike<T: Copy + PartialEq>(all: &[T]) -> Vec<(T, Range<usize>)> {
    let mut found: Vec<(T, Range<usize>)> = Vec::new();
    for (at, one) in all.iter().enumerate() {
        match found.last_mut() {
            Some((last, range)) if last == one => range.end = at + 1,
            _ => found.push((*one, at..at + 1)),
        }
    }
    found
}

/// Every table of a document, in order.
pub fn tables(document: &Document) -> impl Iterator<Item = Node<'_>> {
    document.nodes().filter(|node| node.kind() == Kind::Table)
}

/// The first cell of a table, which says where the table comes from.
pub fn first_cell(table: Node<'_>) -> Node<'_> {
    let row = table.children().next();
    row.and_then(|row| cells(row).next())
        .expect("a table has a cell")
}

/// The place in a sheet that a table comes from, as `Payments`.
pub fn source(table: Node<'_>) -> Option<&str> {
    if table.kind() != Kind::Table {
        return None;
    }
    let group = first_cell(table).child(Kind::Attributes)?;
    read_source(group.child(Kind::Source)?.text())
}

/// The name in a `from` token, with its quotes or without.
pub(crate) fn read_source(value: &str) -> Option<&str> {
    let quoted = value
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'));
    Some(quoted.unwrap_or(value)).filter(|name| is_source(name))
}

/// Whether a source can have this name.
pub(crate) fn is_source(name: &str) -> bool {
    let plain = |c: char| !c.is_control() && !matches!(c, '"' | '{' | '}' | '|' | '\\');
    !name.is_empty() && name.trim_matches(' ') == name && name.chars().all(plain)
}

/// The token that names a source. `None` for a name that it cannot have.
pub fn source_token(name: &str) -> Option<String> {
    is_source(name).then(|| crate::write_word("from", name))
}

/// What a cell shows, with `\n` between its lines and without its footnotes.
pub fn cell_text(cell: Node<'_>) -> String {
    let content = cell_content(cell);
    let mut text = String::new();
    for run in cell.visible_runs() {
        let span = run.source.start.max(content.start)..run.source.end.min(content.end);
        match run.kind {
            _ if span.start >= span.end => {}
            RunKind::Visible(style) if style.role == TextRole::Footnote => {}
            RunKind::Visible(_) => {
                text.push_str(&cell.text()[span.start - cell.span().start..][..span.len()]);
            }
            RunKind::Break => text.push('\n'),
            RunKind::Hidden => {}
        }
    }
    text
}

/// The text of a cell to write in, with `\n` between its lines.
pub fn cell_lines(cell: Node<'_>) -> String {
    let content = cell_content(cell);
    let source = |range: Range<usize>| {
        let start = cell.span().start;
        &cell.text()[range.start - start..range.end - start]
    };
    let mut lines = String::new();
    let mut at = content.start;
    for node in cell
        .children()
        .filter(|node| node.kind() == Kind::LineBreak)
    {
        let span = node.span();
        if span.start < at || span.end > content.end {
            continue;
        }
        lines.push_str(source(at..span.start));
        lines.push('\n');
        at = span.end;
    }
    lines.push_str(source(at..content.end));
    lines
}

/// What to write in a cell for the lines that [`cell_lines`] gives.
pub fn from_cell_lines(lines: &str) -> String {
    let lines: Vec<_> = lines.split('\n').map(str::trim).collect();
    let text = lines.join(" \\ ");
    let mut source = String::new();
    // What would join it to another cell, or make it a header, is only a sign here.
    if text == "<" || text == "^" || text.starts_with('=') {
        source.push('\\');
    }
    let mut is_escaped = false;
    for sign in text.chars() {
        if sign == '|' && !is_escaped {
            source.push('\\');
        }
        is_escaped = sign == '\\' && !is_escaped;
        source.push(sign);
    }
    // A backslash at the end would escape the bar after it.
    if is_escaped {
        source.push('\\');
    }
    source
}

fn column_alignment(alignment: Option<BlockAlignment>) -> ColumnAlignment {
    match alignment {
        Some(BlockAlignment::Center) => ColumnAlignment::Center,
        Some(BlockAlignment::Right) => ColumnAlignment::Right,
        None | Some(BlockAlignment::Justify) => ColumnAlignment::Left,
    }
}

/// Editable cell text, after the header marker and before the attributes.
pub fn cell_content(cell: Node<'_>) -> Range<usize> {
    let span = cell.span();
    if is_joined(cell) {
        return span.end..span.end;
    }
    let body = usize::from(cell.kind() == Kind::HeaderCell);
    let end = cell
        .child(Kind::Attributes)
        .map_or(span.end, |attr| attr.span().start);
    let text = &cell.text()[body..end - span.start];
    let content = text.trim_start_matches([' ', '\t']);
    let start = end - content.len();
    start..start + content.trim_end_matches([' ', '\t']).len()
}
