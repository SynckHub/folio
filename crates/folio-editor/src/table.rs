//! Byte-local edits to the source of a Rich Text table.

use std::{borrow::Cow, ops::Range};

use folio_format::{
    BlockAlignment, CellLook, ColumnAlignment, Document, Kind, Node,
    commands::{
        CellChange, can_sort, change_cells, look_tokens, move_column, set_cell_attributes,
        set_column, set_column_widths, sort_rows,
    },
    parse,
    table::{self, Column, cell_content as content, cells, columns, grid, is_joined},
};
use gpui_kit::{Context, Window};

use crate::{EditKind, Editor, EditorEvent, Selection, column_resize::halves};

#[derive(Clone, Copy)]
pub(crate) enum CellInput {
    Typed,
    FolioSource,
    LiteralPaste,
}

pub(crate) type Edit = (Range<usize>, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableCommand {
    InsertRowAbove,
    InsertRowBelow,
    InsertColumnLeft,
    InsertColumnRight,
    DeleteRow,
    DeleteColumn,
    DeleteTable,
    /// Join the cell with its neighbour on the right or below.
    MergeRight,
    MergeDown,
    Split,
    Align(ColumnAlignment),
    /// Leave the widths of all columns to their content.
    FitColumns,
    /// Give all columns the same width, over the whole line.
    EqualColumns,
    SelectColumn,
    SelectRow,
    SelectTable,
    /// Put the column before another one.
    MoveColumn(usize),
    /// Sort the rows by the column, from A to Z or from Z to A.
    Sort {
        descending: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableRefusal {
    Boundaries,
    /// A cell holds text, not blocks.
    Blocks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableContext {
    pub row: Option<usize>,
    pub column: Option<usize>,
    pub columns: usize,
    rows: usize,
    pub alignment: Option<ColumnAlignment>,
    merge_right: bool,
    merge_down: bool,
    split: bool,
    fit: bool,
    sort: bool,
}

impl TableContext {
    pub fn allows(self, command: TableCommand) -> bool {
        use TableCommand::*;
        match command {
            InsertRowAbove | InsertRowBelow | SelectRow => self.row.is_some(),
            DeleteRow => self.row.is_some() && self.rows > 1,
            InsertColumnLeft => self.column.is_some_and(|column| column <= self.columns),
            InsertColumnRight => self.column.is_some_and(|column| column < self.columns),
            DeleteColumn => self.column.is_some() && self.columns > 1,
            Align(_) => self.alignment.is_some(),
            SelectColumn | MoveColumn(_) => self.column.is_some(),
            Sort { .. } => self.sort && self.column.is_some(),
            MergeRight => self.merge_right,
            MergeDown => self.merge_down,
            Split => self.split,
            FitColumns => self.fit,
            EqualColumns => self.columns > 1,
            DeleteTable | SelectTable => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColumnSelection {
    pub table: usize,
    pub column: usize,
}

/// Cells of the table that starts at a place.
struct Chosen {
    table: usize,
    rows: Range<usize>,
    columns: Range<usize>,
}

pub(crate) struct Table<'a> {
    source: &'a str,
    node: Node<'a>,
    pub rows: Vec<Node<'a>>,
    columns: Vec<Column>,
}

impl<'a> Table<'a> {
    fn new(source: &'a str, node: Node<'a>) -> Self {
        Self {
            source,
            node,
            rows: node.children().collect(),
            columns: columns(&grid(node)),
        }
    }

    pub fn at(syntax: &'a Document, at: usize) -> Option<Self> {
        let lookup = if at == syntax.source().len() && !syntax.source().ends_with('\n') {
            at.checked_sub(1)?
        } else {
            at
        };
        let root = syntax.block_at(lookup)?;
        std::iter::once(root)
            .chain(root.descendants())
            .take_while(|node| node.span().start <= at)
            .find(|node| {
                node.kind() == Kind::Table
                    && (node.span().contains(&at)
                        || node.span().end == at
                            && at == syntax.source().len()
                            && !syntax.source().ends_with('\n'))
            })
            .map(|node| Self::new(syntax.source(), node))
    }

    pub fn span(&self) -> Range<usize> {
        self.node.span()
    }

    /// The cell that shows the text at `head`.
    fn target(&self, head: usize) -> Option<(usize, usize)> {
        let (mut row, mut column) = self.place(head)?;
        loop {
            match self.cell(row, column)?.kind() {
                Kind::JoinedLeft => column -= 1,
                Kind::JoinedAbove => row -= 1,
                _ => return Some((row, column)),
            }
        }
    }

    /// Where the caret goes from a place that is joined to another cell.
    pub fn home(&self, head: usize) -> Option<usize> {
        let (row, column) = self.place(head)?;
        is_joined(self.cell(row, column)?).then_some(())?;
        let (row, column) = self.target(head)?;
        Some(content(self.cell(row, column)?).end)
    }

    fn cell(&self, row: usize, column: usize) -> Option<Node<'a>> {
        cells(*self.rows.get(row)?).nth(column)
    }

    fn is(&self, row: usize, column: usize, kind: Kind) -> bool {
        self.cell(row, column)
            .is_some_and(|cell| cell.kind() == kind)
    }

    /// The rows and columns that the cell written at a place covers.
    fn size(&self, row: usize, column: usize) -> (usize, usize) {
        let more = |matches: &dyn Fn(usize) -> bool| (1..).take_while(|&n| matches(n)).count();
        (
            1 + more(&|n| self.is(row + n, column, Kind::JoinedAbove)),
            1 + more(&|n| self.is(row, column + n, Kind::JoinedLeft)),
        )
    }

    /// The rows that share a cell with the row at `head`, if any do.
    pub fn joined_rows(&self, head: usize) -> Option<Range<usize>> {
        let row = self.row(head)?;
        let continues = |row: usize| {
            self.rows
                .get(row)
                .is_some_and(|row| cells(*row).any(|cell| cell.kind() == Kind::JoinedAbove))
        };
        let mut rows = row..row + 1;
        while continues(rows.start) {
            rows.start -= 1;
        }
        while continues(rows.end) {
            rows.end += 1;
        }
        (rows.len() > 1)
            .then(|| self.rows[rows.start].span().start..self.rows[rows.end - 1].span().end)
    }

    /// The cell that can join the one at a place, on its right or below.
    fn mergeable(&self, row: usize, column: usize, right: bool) -> Option<(usize, usize)> {
        let (rows, columns) = self.size(row, column);
        let next = if right {
            (row, column + columns)
        } else {
            (row + rows, column)
        };
        let size = self.size(next.0, next.1);
        (!is_joined(self.cell(next.0, next.1)?)
            && if right {
                size.0 == rows
            } else {
                size.1 == columns
            })
        .then_some(next)
    }

    fn row(&self, head: usize) -> Option<usize> {
        self.rows.iter().position(|row| {
            row.span().contains(&head) || row.span().end == head && !row.text().ends_with('\n')
        })
    }

    fn place(&self, head: usize) -> Option<(usize, usize)> {
        let row = self.row(head)?;
        let column = cells(self.rows[row]).position(|cell| in_span(&cell.span(), head))?;
        Some((row, column))
    }

    fn context(
        &self,
        selection: Selection,
        structural: Option<ColumnSelection>,
    ) -> Option<TableContext> {
        let (row, column) =
            if let Some(structural) = structural.filter(|s| s.table == self.span().start) {
                (None, Some(structural.column))
            } else if let Some(row) = self
                .rows
                .iter()
                .position(|row| row.span() == selection.range())
            {
                (Some(row), None)
            } else {
                let (row, column) = self.target(selection.head)?;
                if !in_span(&self.cell(row, column)?.span(), selection.anchor) {
                    return None;
                }
                (Some(row), Some(column))
            };
        let cell = row.zip(column);
        Some(TableContext {
            row,
            column,
            columns: self.columns.len(),
            rows: self.rows.len(),
            alignment: self.placed(row, column).map(Column::alignment),
            merge_right: cell
                .is_some_and(|(row, column)| self.mergeable(row, column, true).is_some()),
            merge_down: cell
                .is_some_and(|(row, column)| self.mergeable(row, column, false).is_some()),
            split: cell.is_some_and(|(row, column)| self.size(row, column) != (1, 1)),
            fit: self.columns.iter().any(|column| column.width.is_some()),
            sort: can_sort(self.node),
        })
    }

    /// Whether the cell at a place covers several columns, and so has its own
    /// alignment instead of a column's.
    fn is_wide(&self, row: Option<usize>, column: usize) -> bool {
        row.is_some_and(|row| self.size(row, column).1 > 1)
    }

    fn placed(&self, row: Option<usize>, column: Option<usize>) -> Option<Column> {
        let column = column?;
        if self.is_wide(row, column) {
            return Some(Column::new(self.cell(row?, column)?.alignment(), None));
        }
        self.columns.get(column).copied()
    }

    /// The cells that speak for a column: those in it alone.
    fn column_cells(&self, column: usize) -> impl Iterator<Item = (usize, Node<'a>)> + '_ {
        (0..self.rows.len()).filter_map(move |row| {
            let cell = self.cell(row, column).filter(|cell| !is_joined(*cell))?;
            (self.size(row, column).1 == 1).then_some((row, cell))
        })
    }

    /// What a cell says about its column, and about the table if it is the
    /// `first` cell.
    fn attributes(
        &self,
        source: &str,
        cell: Node<'a>,
        column: Column,
        first: Option<Node<'a>>,
    ) -> Option<Edit> {
        let is_first = first.is_some_and(|first| first.span() == cell.span());
        let from = table::source(self.node).filter(|_| is_first);
        set_cell_attributes(source, cell, column.width, column.placed, from)
    }

    fn own(cell: Node<'_>) -> Column {
        Column::new(cell.alignment(), cell.width())
    }

    /// Write what a column says in one of `cells`: where it says something
    /// already, or else in its header or first cell. The `first` cell of the
    /// table also says where the table comes from.
    fn write_column(
        &self,
        source: &str,
        cells: &[Node<'a>],
        column: Column,
        first: Option<Node<'a>>,
        edits: &mut Vec<Edit>,
    ) {
        let first = first.zip(table::source(self.node));
        edits.extend(set_column(source, cells, column, first));
    }

    /// Has the other cells of a column say what those in some rows say about it now.
    fn keep_column(&self, source: &str, rows: Range<usize>, column: usize, edits: &mut Vec<Edit>) {
        let (going, rest): (Vec<_>, Vec<_>) = self
            .column_cells(column)
            .partition(|(row, _)| rows.contains(row));
        let speaks = |(_, cell): &(usize, Node<'_>)| Self::own(*cell) != Column::default();
        if !rest.is_empty() && going.iter().any(speaks) {
            let rest: Vec<_> = rest.into_iter().map(|(_, cell)| cell).collect();
            self.write_column(source, &rest, self.columns[column], self.cell(0, 0), edits);
        }
    }

    fn source_token(&self) -> Option<String> {
        table::source_token(table::source(self.node)?)
    }

    fn insert_row(&self, index: usize, like: usize) -> Edit {
        let line = self.rows[index.saturating_sub(1)].text();
        let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let mut row = format!("{indent}|");
        let mut inside = false;
        let mut from = self.source_token().filter(|_| index == 0);
        for column in 0..self.columns.len() {
            // A row inside a joined cell is part of it.
            if !self.is(index, column, Kind::JoinedLeft) {
                inside = self.is(index, column, Kind::JoinedAbove);
            }
            match (inside, self.is(index, column, Kind::JoinedLeft)) {
                (true, false) => row.push_str("^ |"),
                (true, true) => row.push_str("< |"),
                (false, _) => {
                    let like = self.cell(like, column);
                    let like = like.filter(|cell| cell.kind() == Kind::Cell);
                    let look = like.and_then(look_tokens);
                    let tokens: Vec<_> = from.take().into_iter().chain(look).collect();
                    row.push_str(&format!(" {}|", group_of(&tokens.join(" "))));
                }
            }
        }
        let own = self.rows.get(like).filter(|own| own.kind() == Kind::Row);
        if let Some(look) = own.and_then(|own| look_tokens(*own)) {
            row.push_str(&format!(" {{{look}}}"));
        }
        if index == 0 {
            let at = self.span().start;
            (at..at, format!("{row}\n"))
        } else {
            let at = self.rows[index - 1].span().end - usize::from(line.ends_with('\n'));
            (at..at, format!("\n{row}"))
        }
    }

    fn edits(
        &self,
        command: TableCommand,
        target: TableContext,
        source: &str,
    ) -> (Vec<Edit>, (usize, usize)) {
        use TableCommand::*;
        let row = target.row.unwrap_or(0);
        let column = target.column.unwrap_or(0);
        match command {
            InsertRowAbove | InsertRowBelow => {
                let index = if command == InsertRowBelow {
                    row + target.column.map_or(1, |column| self.size(row, column).0)
                } else {
                    row
                };
                let mut edits = vec![self.insert_row(index, row)];
                if let Some(old) = self.cell(0, 0).filter(|_| index == 0) {
                    edits.extend(self.attributes(source, old, Self::own(old), None));
                }
                (edits, (index, 0))
            }
            DeleteRow => {
                let mut edits = vec![(self.rows[row].span(), String::new())];
                let first = self.cell(usize::from(row == 0), 0);
                // A cell that goes on below keeps its text there.
                for (column, cell) in cells(self.rows[row]).enumerate() {
                    if let Some(next) = self
                        .cell(row + 1, column)
                        .filter(|next| next.kind() == Kind::JoinedAbove && !is_joined(cell))
                    {
                        edits.push((next.span(), cell.text().to_owned()));
                    } else if cell.child(Kind::Attributes).is_some()
                        && !self.is_wide(Some(row), column)
                    {
                        // What it says about the column stays in the column.
                        let rest: Vec<_> = self
                            .column_cells(column)
                            .filter(|(place, _)| *place != row)
                            .map(|(_, cell)| cell)
                            .collect();
                        self.write_column(source, &rest, self.columns[column], first, &mut edits);
                    }
                }
                // A wide cell says nothing about a column.
                if let Some(first) = first.filter(|first| first.kind() != Kind::JoinedAbove)
                    && row == 0
                    && (self.is_wide(Some(0), 0) || self.is_wide(Some(1), 0))
                {
                    edits.extend(self.attributes(source, first, Self::own(first), Some(first)));
                }
                (edits, (row, column))
            }
            DeleteTable => (vec![(self.span(), String::new())], (0, 0)),
            InsertColumnLeft | InsertColumnRight => {
                let index = if command == InsertColumnRight {
                    column + target.row.map_or(1, |row| self.size(row, column).1)
                } else {
                    column
                };
                let mut edits = Vec::new();
                // The new column takes the first cell of the table.
                let old = self.cell(0, 0).unwrap();
                let first = (index > 0).then_some(old);
                // A column that has a width shares it with the new one.
                let beside = index - usize::from(command == InsertColumnRight);
                let shared = self.column_cells(beside).find_map(|(place, cell)| {
                    let (new, half) = halves(cell.width()?)?;
                    let column = Column::new(Self::own(cell).placed, Some(half));
                    edits.extend(self.attributes(source, cell, column, first));
                    Some((place, format!("width={new}%")))
                });
                if first.is_none() && shared.as_ref().is_none_or(|(place, _)| *place > 0) {
                    edits.extend(self.attributes(source, old, Self::own(old), first));
                }
                for (place, &line) in self.rows.iter().enumerate() {
                    let width = shared.as_ref().filter(|(home, _)| *home == place);
                    let from = self
                        .source_token()
                        .filter(|_| first.is_none() && place == 0);
                    let tokens: Vec<_> = width
                        .map(|(_, width)| width.clone())
                        .into_iter()
                        .chain(from)
                        .chain(self.cell(place, beside).and_then(look_tokens))
                        .collect();
                    insert_column(source, line, index, &tokens.join(" "), &mut edits);
                }
                (edits, (row, index))
            }
            DeleteColumn => {
                let mut edits = Vec::new();
                for (row, line) in self.rows.iter().enumerate() {
                    // The text of a wider cell stays in what is left of it.
                    let column = column + usize::from(self.row_joins(*line, column));
                    let line: Vec<_> = cells(*line).collect();
                    let mut group = String::new();
                    if (row, column) == (0, 0) {
                        match line.get(1) {
                            Some(&next) => {
                                edits.extend(self.attributes(
                                    source,
                                    next,
                                    Self::own(next),
                                    Some(next),
                                ));
                            }
                            None => group = self.source_token().unwrap_or_default(),
                        }
                    }
                    delete_column(source, &line, column, &group, &mut edits);
                }
                (edits, (row, column))
            }
            MergeRight | MergeDown => {
                let next = self
                    .mergeable(row, column, command == MergeRight)
                    .expect("the command is allowed");
                let cell = content(self.cell(row, column).unwrap());
                let joined = self.cell(next.0, next.1).unwrap();
                let text = &source[content(joined)];
                let mut edits = Vec::new();
                if !text.is_empty() {
                    let gap = if cell.is_empty() { "" } else { " \\ " };
                    edits.push((cell.end..cell.end, format!("{gap}{text}")));
                }
                let first = self.cell(0, 0);
                if command == MergeDown {
                    edits.push((joined.span(), "^ ".into()));
                    self.keep_column(source, next.0..next.0 + 1, column, &mut edits);
                } else {
                    let rows = row..row + self.size(row, column).0;
                    if !self.is_wide(Some(row), column) {
                        self.keep_column(source, rows.clone(), column, &mut edits);
                        // The cell has several columns now, and stands as it did.
                        let own = Column::new(self.columns[column].placed, None);
                        let cell = self.cell(row, column).unwrap();
                        edits.extend(self.attributes(source, cell, own, first));
                    }
                    self.keep_column(source, rows.clone(), next.1, &mut edits);
                    edits.extend(rows.map(|row| {
                        let place = self.cell(row, next.1).unwrap();
                        (place.span(), "< ".into())
                    }));
                }
                (edits, (row, column))
            }
            Split => {
                let (rows, columns) = self.size(row, column);
                let header = self.is(row, column, Kind::HeaderCell);
                let mut edits = Vec::new();
                for (place, line) in self.rows.iter().enumerate().skip(row).take(rows) {
                    for (index, cell) in cells(*line).enumerate().skip(column).take(columns) {
                        if (place, index) != (row, column) {
                            let empty = if header && place == row { "= " } else { " " };
                            edits.push((cell.span(), empty.into()));
                        }
                    }
                }
                (edits, (row, column))
            }
            Align(alignment) => {
                let placed = match alignment {
                    ColumnAlignment::Left => None,
                    ColumnAlignment::Center => Some(BlockAlignment::Center),
                    ColumnAlignment::Right => Some(BlockAlignment::Right),
                };
                let cells: Vec<_> = if self.is_wide(target.row, column) {
                    self.cell(row, column).into_iter().collect()
                } else {
                    self.column_cells(column).map(|(_, cell)| cell).collect()
                };
                let width = if self.is_wide(target.row, column) {
                    cells[0].width()
                } else {
                    self.columns[column].width
                };
                let mut edits = Vec::new();
                self.write_column(
                    source,
                    &cells,
                    Column::new(placed, width),
                    self.cell(0, 0),
                    &mut edits,
                );
                (edits, (row, column))
            }
            FitColumns => (set_column_widths(source, self.node, None), (row, column)),
            EqualColumns => {
                let count = self.columns.len();
                let width = |at: usize| (100 * (at + 1) / count - 100 * at / count).max(1) as u8;
                let widths: Vec<_> = (0..count).map(|at| Some(width(at))).collect();
                let edits = set_column_widths(source, self.node, Some(&widths));
                (edits, (row, column))
            }
            MoveColumn(before) => {
                let edits = self.moved_column(column, before).unwrap_or_default();
                let column = before - usize::from(before > column);
                (edits, (row, column))
            }
            Sort { descending } => {
                let sorted = sort_rows(source, self.node, column, descending);
                let (edits, order) = sorted.expect("the command is allowed");
                let row = order.iter().position(|from| *from == row);
                (edits, (row.unwrap_or(0), column))
            }
            SelectColumn | SelectRow | SelectTable => unreachable!(),
        }
    }

    pub(crate) fn moved_column(&self, column: usize, before: usize) -> Option<Vec<Edit>> {
        move_column(self.source, self.node, column, before)
    }

    /// Whether the cell at `column` of a row covers the next column too.
    fn row_joins(&self, row: Node<'a>, column: usize) -> bool {
        let mut cells = cells(row).skip(column).map(Node::kind);
        cells.next().is_some_and(|kind| kind != Kind::JoinedLeft)
            && cells.next() == Some(Kind::JoinedLeft)
    }

    fn caret(&self, row: usize, column: usize) -> Selection {
        Selection::caret(self.contents(row, column).start)
    }

    fn contents(&self, row: usize, column: usize) -> Range<usize> {
        let row = self.rows[row.min(self.rows.len() - 1)];
        let cells: Vec<_> = cells(row).collect();
        content(cells[column.min(cells.len() - 1)])
    }
}

/// The start of the text in the table row that starts at `at`, if one does.
pub(crate) fn row_text(source: &str, at: usize) -> Option<usize> {
    if !source[at..]
        .trim_start_matches([' ', '\t'])
        .starts_with('|')
    {
        return None;
    }
    let syntax = parse(source);
    let table = Table::at(&syntax, at)?;
    let start = table.caret(table.row(at)?, 0).head;
    Some(table.home(start).unwrap_or(start))
}

fn in_span(span: &Range<usize>, at: usize) -> bool {
    span.start <= at && at <= span.end
}

fn right_pipe(source: &str, at: usize) -> bool {
    source.as_bytes().get(at) == Some(&b'|')
}

/// An attribute group with a space after it, or nothing.
fn group_of(tokens: &str) -> String {
    if tokens.is_empty() {
        String::new()
    } else {
        format!("{{{tokens}}} ")
    }
}

/// Add a cell at `at` that holds only the attributes in `tokens`.
fn insert_column(source: &str, row: Node<'_>, at: usize, tokens: &str, edits: &mut Vec<Edit>) {
    let group = group_of(tokens);
    let spans: Vec<_> = cells(row).map(Node::span).collect();
    let header = row.kind() == Kind::HeaderRow;
    if let Some(cell) = spans.get(at) {
        // Every cell follows a pipe, because a table row starts with one.
        let joined = cells(row).nth(at).unwrap().kind() == Kind::JoinedLeft;
        let value = match (joined, header) {
            (true, _) => "< |".into(),
            (false, true) => format!("= {group}|"),
            (false, false) => format!(" {group}|"),
        };
        edits.push((cell.start..cell.start, value));
    } else if at == spans.len() {
        let end = spans.last().unwrap().end;
        let value = match (
            header,
            right_pipe(source, end),
            trailing_backslashes(source, end).is_multiple_of(2),
        ) {
            (true, true, _) => format!("|= {group}"),
            (true, false, false) => format!(" |= {group}|"),
            (true, false, true) => format!("|= {group}|"),
            (false, true, _) => format!("| {group}"),
            (false, false, false) => format!(" | {group}|"),
            (false, false, true) => format!("| {group}|"),
        };
        edits.push((end..end, value));
    }
}

/// Take the cell at `at` away. The only one of a row stays, with `tokens`.
fn delete_column(source: &str, cells: &[Node<'_>], at: usize, tokens: &str, edits: &mut Vec<Edit>) {
    let Some(node) = cells.get(at) else { return };
    let cell = node.span();
    let last = cells.last().unwrap().span();
    let right = right_pipe(source, last.end);
    let (range, value) = if let Some(next) = cells.get(at + 1) {
        (cell.start..next.span().start, String::new())
    } else if let Some(previous) = at.checked_sub(1).and_then(|i| cells.get(i)) {
        let edge = !right && previous.text().trim_matches([' ', '\t']).is_empty();
        let end = previous.span().end;
        // A separator immediately after a previously final literal backslash must stay unescaped.
        let value = if edge && source[..end].ends_with('\\') {
            " |"
        } else if edge {
            "|"
        } else {
            ""
        };
        (end..cell.end, value.to_owned())
    } else {
        let mark = if node.kind() == Kind::HeaderCell {
            "="
        } else {
            ""
        };
        let pipe = if right { "" } else { "|" };
        (cell, format!("{mark} {}{pipe}", group_of(tokens)))
    };
    edits.push((range, value));
}

fn apply(source: &str, edits: &[Edit]) -> String {
    let mut result = String::new();
    let mut end = 0;
    for (range, value) in edits {
        result.push_str(&source[end..range.start]);
        result.push_str(value);
        end = range.end;
    }
    result.push_str(&source[end..]);
    result
}

/// Where a selection is after edits that only change attributes.
fn moved(selection: Selection, edits: &[Edit]) -> Selection {
    let map = |at: usize| {
        let mut shift = 0;
        for (range, value) in edits.iter().take_while(|(range, _)| range.start < at) {
            if at < range.end {
                return range.start.saturating_add_signed(shift);
            }
            shift += value.len() as isize - range.len() as isize;
        }
        at.saturating_add_signed(shift)
    };
    Selection {
        anchor: map(selection.anchor),
        head: map(selection.head),
    }
}

fn table_spans(document: &Document) -> impl Iterator<Item = Range<usize>> {
    document
        .blocks()
        .flat_map(|node| std::iter::once(node).chain(node.descendants()))
        .filter(|node| node.kind() == Kind::Table)
        .map(Node::span)
}

/// The edited table must occupy precisely its mapped span. All neighbouring tables
/// must survive at their mapped spans too, including when a table is deleted.
fn validate(
    document: &Document,
    edits: &[Edit],
    table: Range<usize>,
    deleted: bool,
) -> Option<Document> {
    let candidate = parse(&apply(document.source(), edits));
    let delta = edits
        .iter()
        .map(|(range, value)| value.len() as isize - range.len() as isize)
        .sum::<isize>();
    let expected = table_spans(document).filter_map(|span| {
        if span == table {
            (!deleted).then(|| span.start..span.end.saturating_add_signed(delta))
        } else if span.start >= table.end {
            Some(span.start.saturating_add_signed(delta)..span.end.saturating_add_signed(delta))
        } else {
            Some(span)
        }
    });
    table_spans(&candidate).eq(expected).then_some(candidate)
}

impl Editor {
    pub(crate) fn verify_cell_edits(&self, edits: &[Edit]) -> Option<TableRefusal> {
        self.formatted.as_ref()?;
        let first = &edits.first()?.0;
        let projection = self.projection.as_ref()?.borrow();
        let syntax = &projection.syntax;
        let table = Table::at(syntax, first.start)?;
        let span = table.span();
        if *first == span
            || edits
                .iter()
                .any(|(range, _)| range.start < span.start || range.end > span.end)
        {
            return None;
        }
        if edits.iter().any(|(_, text)| text.contains(['\n', '\r'])) {
            return Some(TableRefusal::Blocks);
        }
        (!valid_cell_edit(syntax, &table, edits)).then_some(TableRefusal::Boundaries)
    }

    pub(super) fn format_table_drop(
        &self,
        at: usize,
        input: &mut String,
    ) -> Result<(), TableRefusal> {
        if self.formatted.is_none() {
            return Ok(());
        }
        let projection = self.projection.as_ref().unwrap().borrow();
        let syntax = &projection.syntax;
        if let Some(table) = Table::at(syntax, at)
            && let Some((row, column)) = table.target(at)
        {
            let cell = cells(table.rows[row]).nth(column).unwrap();
            let lines = without_last_ending(input);
            let (range, value) = cell_lines(syntax.source(), cell, at..at, lines, |line| {
                escape_source_pipes(syntax.source(), cell.span(), at..at, line)
            });
            // A drop only inserts, so the spaces after it stay.
            *input = if range.is_empty() {
                value
            } else {
                value.trim_end().to_owned()
            };
        }
        Ok(())
    }

    pub(super) fn verify_text_drag_cells(&self, mut edits: &[Edit]) -> Option<TableRefusal> {
        self.formatted.as_ref()?;
        let projection = self.projection.as_ref()?.borrow();
        let syntax = &projection.syntax;
        while let Some((range, _)) = edits.first() {
            if let Some(table) = Table::at(syntax, range.start) {
                let span = table.span();
                if *range != span && range.end <= span.end {
                    // A drag may edit cells and ordinary text in one transaction.
                    // Check each affected grid even when the first edit is elsewhere.
                    let count = edits.partition_point(|(range, _)| range.end <= span.end);
                    if !valid_cell_edit(syntax, &table, &edits[..count]) {
                        return Some(TableRefusal::Boundaries);
                    }
                    edits = &edits[count..];
                    continue;
                }
            }
            edits = &edits[1..];
        }
        None
    }

    pub(crate) fn table_start(&self) -> Option<usize> {
        self.table_context()?;
        let projection = self.projection.as_ref()?.borrow();
        let at = self
            .document
            .column_selection()
            .map_or(self.document.primary().range().start, |target| target.table);
        Some(Table::at(&projection.syntax, at)?.span().start)
    }

    pub fn table_context(&self) -> Option<TableContext> {
        self.formatted.as_ref()?;
        let projection = self.projection.as_ref()?.borrow();
        let selection = self.document.primary();
        let at = self
            .document
            .column_selection()
            .map_or(selection.range().start, |target| target.table);
        Table::at(&projection.syntax, at)?.context(selection, self.document.column_selection())
    }

    pub fn run_table_command(
        &mut self,
        command: TableCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self
            .document
            .column_selection()
            .map_or(self.document.primary().range().start, |target| target.table);
        if let Some(target) = self.table_context() {
            self.run_in_table(at, target, command, window, cx);
        }
    }

    /// Run a command on a column that need not be selected.
    pub(crate) fn run_on_column(
        &mut self,
        column: ColumnSelection,
        command: TableCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_at(column.table, Some(column), command, window, cx);
    }

    /// Run a command on the row that starts at a place.
    pub(crate) fn run_on_row(
        &mut self,
        start: usize,
        command: TableCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_at(start, None, command, window, cx);
    }

    fn run_at(
        &mut self,
        at: usize,
        column: Option<ColumnSelection>,
        command: TableCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_projection();
        let projection = self.projection.as_ref().unwrap().borrow();
        let target = Table::at(&projection.syntax, at).and_then(|table| {
            let row = table.rows[table.row(at)?].span();
            let selection = Selection {
                anchor: row.start,
                head: row.end,
            };
            table.context(selection, column)
        });
        drop(projection);
        if let Some(target) = target {
            self.run_in_table(at, target, command, window, cx);
        }
    }

    fn run_in_table(
        &mut self,
        at: usize,
        target: TableContext,
        command: TableCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !target.allows(command) {
            return;
        }
        let selection = self.document.primary();
        let projection = self.projection.as_ref().unwrap().borrow();
        let source = projection.syntax.source();
        let table = Table::at(&projection.syntax, at).unwrap();
        if command == TableCommand::SelectColumn {
            let column = target.column.unwrap();
            let selection = table.caret(target.row.unwrap_or(0), column);
            let address = ColumnSelection {
                table: table.span().start,
                column,
            };
            drop(projection);
            self.set_selections(vec![selection], window, cx);
            self.document.select_column(address);
            cx.emit(EditorEvent::SelectionChanged);
            cx.notify();
            return;
        }
        let selected = match command {
            TableCommand::SelectRow => table.rows.get(target.row.unwrap()).map(|row| row.span()),
            TableCommand::SelectTable => {
                let last = table.rows.len() - 1;
                let end = table.contents(last, usize::MAX).end;
                Some(table.contents(0, 0).start..end)
            }
            _ => None,
        };
        if let Some(selected) = selected {
            let selection = Selection {
                anchor: selected.start,
                head: selected.end,
            };
            drop(projection);
            self.set_selections(vec![selection], window, cx);
            cx.emit(EditorEvent::SelectionChanged);
            return;
        }
        let (mut edits, (row, column)) = table.edits(command, target, source);
        edits.retain(|(range, value)| &source[range.clone()] != value);
        if edits.is_empty() {
            return;
        }
        // What comes before an empty cell goes before a change of its attributes.
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let span = table.span();
        let deleted = command == TableCommand::DeleteTable;
        let aligning = matches!(
            command,
            TableCommand::Align(_) | TableCommand::FitColumns | TableCommand::EqualColumns
        );
        let retained_column = match command {
            // What was taken stays in the hand.
            TableCommand::MoveColumn(_) => Some(ColumnSelection {
                table: span.start,
                column,
            }),
            _ if aligning => self.document.column_selection(),
            _ => None,
        };
        let mut shape: Vec<_> = table.shape().collect();
        match command {
            TableCommand::InsertRowAbove | TableCommand::InsertRowBelow => {
                shape.insert(row, target.columns)
            }
            TableCommand::DeleteRow => {
                shape.remove(row);
            }
            TableCommand::InsertColumnLeft | TableCommand::InsertColumnRight => {
                for count in shape.iter_mut().filter(|count| **count >= column) {
                    *count += 1;
                }
            }
            TableCommand::DeleteColumn => {
                for count in shape.iter_mut().filter(|count| **count > column) {
                    *count = (*count - 1).max(1);
                }
            }
            TableCommand::MoveColumn(before) => {
                let from = target.column.unwrap();
                // A row that ends before the place has more cells then.
                for count in shape.iter_mut() {
                    if from < *count {
                        *count = before.max(*count);
                    } else if before < *count {
                        *count += 1;
                    }
                }
            }
            TableCommand::Sort { .. } => shape.sort(),
            _ => {}
        }
        let is_sorted = matches!(command, TableCommand::Sort { .. });
        let candidate = validate(&projection.syntax, &edits, span.clone(), deleted);
        let after = candidate
            .as_ref()
            .filter(|candidate| {
                deleted
                    || Table::at(candidate, span.start).is_some_and(|table| {
                        let mut now: Vec<_> = table.shape().collect();
                        if is_sorted {
                            now.sort();
                        }
                        now == shape
                    })
            })
            .map(|candidate| {
                if deleted {
                    Selection::caret(span.start.min(candidate.source().len()))
                } else if aligning {
                    moved(selection, &edits)
                } else {
                    Table::at(candidate, span.start).unwrap().caret(row, column)
                }
            });
        drop(projection);
        if let Some(after) = after {
            self.apply_table_structure(edits, after, retained_column, window, cx);
        } else {
            cx.emit(EditorEvent::TableRefused(TableRefusal::Boundaries));
        }
    }

    /// The cells that are selected: the one with the caret, some of a row, or whole rows.
    fn chosen_cells(&self) -> Option<Chosen> {
        self.formatted.as_ref()?;
        let projection = self.projection.as_ref()?.borrow();
        let selection = self.document.primary();
        let of_column = self.document.column_selection();
        let at = of_column.map_or(selection.range().start, |target| target.table);
        let table = Table::at(&projection.syntax, at)?;
        let all = 0..table.columns.len();
        let (rows, columns) = if let Some(target) = of_column {
            (0..table.rows.len(), target.column..target.column + 1)
        } else if let Some(row) = table
            .rows
            .iter()
            .position(|row| row.span() == selection.range())
        {
            (row..row + 1, all)
        } else {
            let mut ends = [
                table.target(selection.anchor)?,
                table.target(selection.head)?,
            ];
            ends.sort();
            let [first, last] = ends;
            let size = table.size(last.0, last.1);
            let rows = first.0..last.0 + size.0;
            match first.0 == last.0 {
                true => (rows, first.1..last.1 + size.1),
                false => (rows, all),
            }
        };
        Some(Chosen {
            table: table.span().start,
            rows,
            columns,
        })
    }

    /// How the first of the selected cells looks, in a table.
    pub fn cell_look(&self) -> Option<CellLook> {
        let chosen = self.chosen_cells()?;
        let projection = self.projection.as_ref()?.borrow();
        let table = Table::at(&projection.syntax, chosen.table)?;
        let row = grid(table.node).into_iter().nth(chosen.rows.start)?;
        let has = |column: usize, columns: usize| {
            (column..column + columns).contains(&chosen.columns.start)
        };
        let cell = row.into_iter().find(|cell| has(cell.column, cell.columns));
        Some(cell.map_or_else(CellLook::default, |cell| cell.look))
    }

    /// The width of the first of the selected columns, or that its text gives it.
    pub fn column_width(&self) -> Option<Option<u8>> {
        let chosen = self.chosen_cells()?;
        let projection = self.projection.as_ref()?.borrow();
        let table = Table::at(&projection.syntax, chosen.table)?;
        Some(table.columns.get(chosen.columns.start)?.width)
    }

    /// Gives the selected columns a width in percent, or leaves them to their text.
    pub fn set_column_width(
        &mut self,
        width: Option<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_projection();
        let Some(chosen) = self.chosen_cells() else {
            return;
        };
        let projection = self.projection.as_ref().unwrap().borrow();
        let table = Table::at(&projection.syntax, chosen.table).unwrap();
        let columns = table.columns.iter().enumerate();
        let widths: Vec<_> = columns
            .map(|(index, column)| match chosen.columns.contains(&index) {
                true => width,
                false => column.width,
            })
            .collect();
        drop(projection);
        self.set_column_widths(chosen.table, Some(&widths), window, cx);
    }

    /// Gives the selected cells of a table another fill, another colour or other lines.
    pub fn change_cells(
        &mut self,
        change: CellChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_projection();
        let Some(chosen) = self.chosen_cells() else {
            return;
        };
        let projection = self.projection.as_ref().unwrap().borrow();
        let syntax = &projection.syntax;
        let table = Table::at(syntax, chosen.table).unwrap();
        let (rows, columns) = (chosen.rows, chosen.columns);
        let edits = change_cells(syntax.source(), table.node, rows, columns, change);
        if edits.is_empty() {
            return;
        }
        if validate(syntax, &edits, table.span(), false).is_none() {
            cx.emit(EditorEvent::TableRefused(TableRefusal::Boundaries));
            return;
        }
        drop(projection);
        let column = self.document.column_selection();
        let after = moved(self.document.primary(), &edits);
        self.apply_table_structure(edits, after, column, window, cx);
    }

    /// Set the width of every column of a table in percent, or leave them all to
    /// their content. The selection stays where it is, in the table or not.
    pub(crate) fn set_column_widths(
        &mut self,
        table: usize,
        widths: Option<&[Option<u8>]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_projection();
        let projection = self.projection.as_ref().unwrap().borrow();
        let syntax = &projection.syntax;
        let Some(table) = Table::at(syntax, table) else {
            return;
        };
        let edits = set_column_widths(syntax.source(), table.node, widths);
        if edits.is_empty() || validate(syntax, &edits, table.span(), false).is_none() {
            return;
        }
        drop(projection);
        let column = self.document.column_selection();
        let after = moved(self.document.primary(), &edits);
        self.apply_table_structure(edits, after, column, window, cx);
    }

    fn apply_table_structure(
        &mut self,
        edits: Vec<Edit>,
        after: Selection,
        column: Option<ColumnSelection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.document.mixed_edit(
            edits.iter().map(|(range, text)| (range, text.as_str())),
            true,
        );
        if raw.as_ref().is_some_and(|(_, fusions)| !fusions.is_empty()) {
            cx.emit(EditorEvent::TableRefused(TableRefusal::Boundaries));
            return;
        }
        let old = self.selections();
        let edits = self
            .document
            .reorder(edits, vec![after], raw.map(|(source, _)| source));
        if let Some(column) = column {
            self.document.retain_column_after_edit(column);
        }
        self.vertical_goal.clear();
        self.changed(old, edits, true, window, cx);
    }
}

impl Table<'_> {
    fn shape(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().map(|row| cells(*row).count())
    }

    /// The next cell in reading order that has text of its own.
    fn neighbour(&self, row: usize, column: usize, forward: bool) -> Option<(usize, usize)> {
        let mut next = self.adjacent(row, column, forward);
        while let Some((row, column)) = next
            && is_joined(self.cell(row, column)?)
        {
            next = self.adjacent(row, column, forward);
        }
        next
    }

    fn adjacent(&self, row: usize, column: usize, forward: bool) -> Option<(usize, usize)> {
        if forward {
            if cells(self.rows[row]).nth(column + 1).is_some() {
                Some((row, column + 1))
            } else {
                (row + 1 < self.rows.len()).then_some((row + 1, 0))
            }
        } else if column > 0 {
            Some((row, column - 1))
        } else {
            row.checked_sub(1)
                .map(|row| (row, cells(self.rows[row]).count() - 1))
        }
    }
}

impl Editor {
    pub(crate) fn clear_table_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.table_context() else {
            return false;
        };
        if target.row.is_some() && target.column.is_some() {
            return false;
        }
        let selection = self.document.primary();
        self.set_selections(
            vec![Selection::caret(
                self.canonical_offset(selection.range().start),
            )],
            window,
            cx,
        );
        cx.emit(EditorEvent::SelectionChanged);
        true
    }

    pub(crate) fn table_tab(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target) = self.table_context() else {
            return false;
        };
        let (Some(row), Some(column)) = (target.row, target.column) else {
            return self.clear_table_selection(window, cx);
        };
        let projection = self.projection.as_ref().unwrap().borrow();
        let table = Table::at(&projection.syntax, self.document.primary().head).unwrap();
        let neighbour = table.neighbour(row, column, forward);
        let span = table.span();
        if forward && neighbour.is_none() {
            drop(projection);
            self.run_table_command(TableCommand::InsertRowBelow, window, cx);
        } else if let Some((row, column)) = neighbour {
            // What the next cell holds is selected, so that typing replaces it.
            let contents = table.contents(row, column);
            drop(projection);
            let selection = Selection {
                anchor: self.canonical_offset(contents.start),
                head: self.canonical_offset(contents.end),
            };
            self.set_selections(vec![selection], window, cx);
        } else {
            let Some(at) = span.start.checked_sub(1) else {
                return true;
            };
            drop(projection);
            let at = self.canonical_offset(at);
            self.set_selections(vec![Selection::caret(at)], window, cx);
        }
        true
    }

    /// Down in the last row, or Right in the last cell, of a table that ends
    /// a document without a final line ending adds the line to go to.
    pub(crate) fn leave_last_table(
        &mut self,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let caret = self.document.primary();
        if self.selections().len() != 1 || !caret.range().is_empty() {
            return false;
        }
        let Some(target) = self.table_context() else {
            return false;
        };
        let (Some(row), Some(column)) = (target.row, target.column) else {
            return false;
        };
        let projection = self.projection.as_ref().unwrap().borrow();
        let source = projection.syntax.source();
        let table = Table::at(&projection.syntax, caret.head).unwrap();
        let end = table.span().end;
        if end != source.len() || source.ends_with('\n') {
            return false;
        }
        let at_edge = if down {
            row + table.size(row, column).0 == table.rows.len()
                && self.viewport.as_ref().is_none_or(|view| {
                    let from = self.primary_caret();
                    let (to, _) =
                        view.layout
                            .vertical(&self.document.buffer, from, None, true, window);
                    to.offset == from.offset
                })
        } else {
            table.neighbour(row, column, true).is_none()
                && content(table.cell(row, column).unwrap()).end <= caret.head
        };
        if !at_edge {
            return false;
        }
        let edits = vec![(end..end, "\n".to_owned())];
        if validate(&projection.syntax, &edits, table.span(), false).is_none() {
            return false;
        }
        drop(projection);
        self.apply_table_structure(edits, Selection::caret(end + 1), None, window, cx);
        true
    }

    /// Enter starts a new line in the cell.
    pub(crate) fn table_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.table_context() else {
            return false;
        };
        if target.row.is_none() || target.column.is_none() {
            return self.clear_table_selection(window, cx);
        }
        self.replace_in_table(
            self.selections(),
            "\n",
            CellInput::Typed,
            EditKind::Command,
            window,
            cx,
        )
    }

    pub(crate) fn table_selection_spans(&self) -> Option<Vec<Range<usize>>> {
        let target = self.table_context()?;
        let projection = self.projection.as_ref()?.borrow();
        let address = self.document.column_selection();
        let at = address.map_or(self.document.primary().range().start, |target| target.table);
        let table = Table::at(&projection.syntax, at)?;
        let spans = if let Some(address) = address {
            table
                .rows
                .iter()
                .filter_map(|row| cells(*row).nth(address.column))
                .filter(|cell| !is_joined(*cell))
                .map(Node::span)
                .collect()
        } else {
            let row = target.row.filter(|_| target.column.is_none())?;
            cells(table.rows[row])
                .filter(|cell| !is_joined(*cell))
                .map(Node::span)
                .collect()
        };
        Some(spans)
    }

    pub(crate) fn delete_in_table(
        &mut self,
        forward: bool,
        word: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(spans) = self.table_selection_spans() {
            let selections = spans
                .into_iter()
                .map(|span| Selection {
                    anchor: span.start,
                    head: span.end,
                })
                .collect();
            return self.replace_in_table(
                selections,
                "",
                CellInput::Typed,
                EditKind::Command,
                window,
                cx,
            );
        }
        if self.table_context().is_none() {
            return false;
        }
        let projection = self.projection.as_ref().unwrap().borrow();
        let mut selections = self.selections();
        let count = selections.len();
        for selection in &mut selections {
            if selection.range().is_empty() {
                if let Some(cell) =
                    projection.cell_at(selection.head, self.formatted.as_ref().unwrap().show_markup)
                {
                    let at = selection.head;
                    // A space typed at the end of the text.
                    if count == 1
                        && !forward
                        && !word
                        && at > cell.source.end
                        && projection.syntax.source()[..at].ends_with([' ', '\t'])
                    {
                        drop(projection);
                        self.apply_validated_edits(
                            vec![(at - 1..at, String::new())],
                            vec![Selection::caret(at - 1)],
                            EditKind::Command,
                            window,
                            cx,
                        );
                        return true;
                    }
                    if let Some(at) = cell.step(selection.head, forward, word) {
                        selection.anchor = cell.source_at(cell.display_at(selection.head));
                        selection.head = at;
                    }
                } else {
                    drop(projection);
                    return false;
                }
            }
        }
        drop(projection);
        self.replace_in_table(
            selections,
            "",
            CellInput::Typed,
            EditKind::Command,
            window,
            cx,
        )
    }

    pub(crate) fn encode_table_composition<'a>(
        &self,
        range: Range<usize>,
        input: &'a str,
        marked: Option<Range<usize>>,
    ) -> Result<(Cow<'a, str>, Option<Range<usize>>), TableRefusal> {
        let Some(projection) = self
            .projection
            .as_ref()
            .filter(|_| self.formatted.is_some())
        else {
            return Ok((Cow::Borrowed(input), marked));
        };
        let projection = projection.borrow();
        let source = projection.syntax.source();
        let Some(table) = Table::at(&projection.syntax, range.start) else {
            return Ok((Cow::Borrowed(input), marked));
        };
        let Some((row, column)) = table.target(range.start) else {
            return Ok((Cow::Borrowed(input), marked));
        };
        let node = cells(table.rows[row]).nth(column).unwrap();
        if !in_span(&node.span(), range.end) {
            return Ok((Cow::Borrowed(input), marked));
        }
        if input.contains(['\n', '\r']) {
            return Err(TableRefusal::Blocks);
        }
        let code = inside_code(node, range.start);
        let encoded = encode_cell_input(source, node, range.start, range.end, input, code);
        let valid = valid_cell_edit(
            &projection.syntax,
            &table,
            &[(range.clone(), encoded.clone())],
        );
        if !valid {
            return Err(TableRefusal::Boundaries);
        }
        let marked = marked.map(|selection| {
            let offset = |units| {
                let mut count = 0;
                let prefix = input
                    .char_indices()
                    .find(|&(_, ch)| {
                        count += ch.len_utf16();
                        count > units
                    })
                    .map_or(input.len(), |(at, _)| at);
                if prefix == input.len() {
                    encoded.encode_utf16().count()
                } else {
                    encode_cell_input(
                        source,
                        node,
                        range.start,
                        source.len(),
                        &input[..prefix],
                        code,
                    )
                    .encode_utf16()
                    .count()
                }
            };
            offset(selection.start)..offset(selection.end)
        });
        Ok((Cow::Owned(encoded), marked))
    }

    pub(crate) fn replace_in_table(
        &mut self,
        selections: Vec<Selection>,
        input: &str,
        input_kind: CellInput,
        kind: EditKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(options) = &self.formatted else {
            return false;
        };
        let projection = self.projection.as_ref().unwrap().borrow();
        let source = projection.syntax.source();
        let Some(first) = selections.first() else {
            return true;
        };
        let Some(table) = Table::at(&projection.syntax, first.range().start) else {
            return false;
        };
        // A whole-document selection replaces the document through the normal editor path.
        if first.range().start <= table.span().start && first.range().end >= table.span().end {
            return false;
        }
        let input = match input_kind {
            CellInput::Typed => input,
            _ => without_last_ending(input),
        };
        let mut removed = Vec::new();
        let mut inserted = Vec::new();
        for selection in selections {
            let range = selection.range();
            let Some((row, column)) = table.target(range.start) else {
                return false;
            };
            let node = cells(table.rows[row]).nth(column).unwrap();
            if !in_span(&node.span(), range.end) {
                return false;
            }
            let cell = projection
                .cell_at(range.start, options.show_markup)
                .unwrap();
            // The caret stays after a space typed at the end of the text.
            let typed_space = range.is_empty()
                && range.start > cell.source.end
                && source[cell.source.end..range.start]
                    .trim_start_matches([' ', '\t'])
                    .is_empty();
            let start = if typed_space {
                range.start
            } else {
                range.start.clamp(cell.source.start, cell.source.end)
            };
            let stop = range
                .end
                .clamp(cell.source.start, cell.source.end)
                .max(start);
            let selection_range = start..stop;
            let whole_cell = !selection_range.is_empty()
                && start <= cell.source_at(0)
                && stop >= cell.source_at(cell.text.len());
            if input.is_empty() && whole_cell && !right_pipe(source, node.span().end) {
                removed.push(cell.source.clone());
                inserted.push((cell.source.start, "|".to_owned()));
                continue;
            }
            let at = if typed_space {
                start
            } else if selection_range.is_empty() {
                cell.source_at(cell.display_at(start))
            } else {
                let first_removed = removed.len();
                for segment in cell.segments_at(cell.prefix_end..cell.text.len()) {
                    let lo = segment.source.start.max(start);
                    let hi = segment.source.end.min(stop);
                    if lo < hi {
                        removed.push(if segment.atomic {
                            segment.source.clone()
                        } else {
                            lo..hi
                        });
                    }
                }
                if removed[first_removed..]
                    .iter()
                    .any(|span| span.start == start)
                {
                    start
                } else {
                    cell.source_at(cell.display_at(start))
                }
            };
            for escape in node
                .descendants()
                .filter(|inline| inline.kind() == Kind::Code)
                .flat_map(|code| code.children())
                .filter(|child| child.kind() == Kind::Markup && child.text() == "\\")
            {
                let span = escape.span();
                if source.as_bytes()[span.end] == b'|'
                    && removed.iter().any(|range| range.contains(&span.end))
                {
                    removed.push(span);
                }
            }
            let end = stop.max(at);
            let code = inside_code(node, at);
            let encode = |line: &str| match input_kind {
                CellInput::FolioSource => escape_source_pipes(source, node.span(), at..end, line),
                CellInput::Typed | CellInput::LiteralPaste => {
                    let value = encode_cell_input(source, node, at, end, line, code);
                    if matches!(input_kind, CellInput::LiteralPaste) && !code {
                        crate::clipboard::escape_cell_paste(source, at..end, value)
                    } else {
                        value
                    }
                }
            };
            let (range, value) = cell_lines(source, node, at..end, input, encode);
            if range.end > end {
                removed.push(end..range.end);
            }
            inserted.push((at, value));
        }
        let (edits, mut carets) = crate::formatted_edit::complete_edit(
            &projection,
            removed,
            inserted,
            Vec::new(),
            |projection, root| projection.blocks(root, false),
            crate::formatted_edit::goes_on(kind),
        );
        if edits.is_empty() {
            return true;
        }
        let valid = valid_cell_edit(&projection.syntax, &table, &edits);
        drop(projection);
        if valid {
            if self.table_selection_spans().is_some() {
                carets.truncate(1);
            }
            self.apply_validated_edits(edits, carets, kind, window, cx);
        } else {
            cx.emit(EditorEvent::TableRefused(TableRefusal::Boundaries));
        }
        true
    }
}

fn valid_cell_edit(syntax: &Document, table: &Table<'_>, edits: &[Edit]) -> bool {
    let span = table.span();
    validate(syntax, edits, span.clone(), false).is_some_and(|candidate| {
        Table::at(&candidate, span.start).is_some_and(|next| {
            table::source(next.node) == table::source(table.node)
                && next.rows.iter().zip(&table.rows).all(|(&next, &prev)| {
                    cells(next).map(Node::kind).eq(cells(prev).map(Node::kind))
                        && cells(next)
                            .map(Node::alignment)
                            .eq(cells(prev).map(Node::alignment))
                })
                && next.rows.len() == table.rows.len()
        })
    })
}

/// A whole line that is put in a cell does not start another one there.
fn without_last_ending(input: &str) -> &str {
    let line = input.strip_suffix('\n').unwrap_or(input);
    line.strip_suffix('\r').unwrap_or(line)
}

/// `input` as the source of a cell where it replaces `range`, one `\` for
/// each line it starts. The spaces after the range that become part of the
/// last break are replaced too.
fn cell_lines(
    source: &str,
    cell: Node<'_>,
    range: Range<usize>,
    input: &str,
    encode: impl Fn(&str) -> String,
) -> (Range<usize>, String) {
    let input = crate::buffer::normalize_newlines(Cow::Borrowed(input));
    let mut lines = input.split('\n');
    let mut value = encode(lines.next().unwrap());
    let blank = |text: &str| text.ends_with([' ', '\t']);
    let mut breaks = false;
    for line in lines {
        breaks = true;
        let before = if value.is_empty() {
            &source[..range.start]
        } else {
            &value
        };
        if !blank(before) {
            let typed = !value.is_empty() || !after_bare_break(source, range.start);
            if typed && lone_backslash(before) {
                value.push('\\');
            }
            value.push(' ');
        }
        value.push_str("\\ ");
        // Spaces around a break are not text.
        value.push_str(encode(line).trim_start_matches([' ', '\t']));
    }
    let after = &source[range.end..];
    let spaces = after.len() - after.trim_start_matches([' ', '\t']).len();
    if breaks && value.ends_with("\\ ") && spaces > 0 {
        if range.end + spaces > content(cell).end {
            // The caret stays before the space that ends the cell.
            value.pop();
        } else {
            return (range.start..range.end + spaces, value);
        }
    }
    (range, value)
}

/// Whether the text before `at` ends in a break without the space it needs.
fn after_bare_break(source: &str, at: usize) -> bool {
    source[at..].starts_with([' ', '\t', '|']) && lone_backslash(&source[..at])
}

/// Whether `text` ends in a backslash that a space would make a break.
fn lone_backslash(text: &str) -> bool {
    text.strip_suffix('\\')
        .is_some_and(|before| before.is_empty() || before.ends_with([' ', '\t', '|']))
}

fn inside_code(cell: Node<'_>, at: usize) -> bool {
    cell.descendants()
        .any(|node| node.kind() == Kind::Code && node.span().start < at && at < node.span().end)
}

fn escape_source_pipes(
    source: &str,
    cell: Range<usize>,
    replaced: Range<usize>,
    input: &str,
) -> String {
    let prefix = &source[cell.start..replaced.start];
    let suffix = &source[replaced.end..cell.end];
    let candidate = format!("{prefix}{input}{suffix}");
    let inserted = prefix.len()..prefix.len() + input.len();
    let mut result = String::new();
    if !input.is_empty() && after_bare_break(source, replaced.start) {
        result.push(' ');
    }
    if prefix.is_empty() && input.starts_with(['=', '<', '^']) {
        result.push('\\');
    }
    let mut start = 0;
    for pipe in folio_format::table::separator_offsets(&candidate)
        .into_iter()
        .filter(|at| inserted.contains(at))
    {
        let at = pipe - inserted.start;
        result.push_str(&input[start..at]);
        result.push('\\');
        start = at;
    }
    result.push_str(&input[start..]);
    result
}

fn trailing_backslashes(source: &str, at: usize) -> usize {
    source[..at]
        .bytes()
        .rev()
        .take_while(|&ch| ch == b'\\')
        .count()
}

fn encode_cell_input(
    source: &str,
    cell: Node<'_>,
    at: usize,
    end: usize,
    input: &str,
    code: bool,
) -> String {
    let mut result = String::new();
    let mut backslashes = trailing_backslashes(source, at);
    if !code && !input.is_empty() && after_bare_break(source, at) {
        result.push(' ');
        backslashes = 0;
    }
    // A space after a backslash that stands alone would make it a break.
    if !code
        && input.starts_with([' ', '\t'])
        && lone_backslash(&source[..at])
        && !after_bare_break(source, at)
    {
        result.push('\\');
    }
    if at == cell.span().start && input.starts_with(['=', '<', '^']) {
        result.push('\\');
    }
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        // A lone backslash would start a new line.
        if ch == '\\'
            && !code
            && result
                .chars()
                .next_back()
                .or_else(|| source[..at].chars().next_back())
                .is_some_and(|before| matches!(before, ' ' | '\t' | '|'))
            && chars
                .peek()
                .copied()
                .or_else(|| source[end..].chars().next())
                .is_none_or(|after| matches!(after, ' ' | '\t' | '|' | '\n'))
        {
            result.push_str("\\\\");
            continue;
        }
        if ch == '|' {
            if !backslashes.is_multiple_of(2) {
                // Literal code keeps both backslashes of an escaped pair. An
                // adjacent code span retains the existing backslash's spelling.
                result.push_str(if code { "``" } else { "\\" });
            }
            result.push('\\');
        }
        result.push(ch);
        backslashes = if ch == '\\' { backslashes + 1 } else { 0 };
    }
    if input.ends_with('\\') && !backslashes.is_multiple_of(2) && right_pipe(source, end) && !code {
        result.push('\\');
    }
    result
}
