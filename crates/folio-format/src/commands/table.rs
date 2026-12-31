//! A table whose cells come from somewhere else.

use std::{collections::BTreeMap, ops::Range};

use super::{
    Edit,
    block::{NewLook, group_end, indentation, set_cell_look},
    insert::escape,
    line_ending, set_cell_attributes,
};
use crate::{
    CellLine, CellLook, CellSide, Kind, Node, TextColor, parse,
    table::{self, GridCell, cell_text, cells, columns, first_cell, grid, is_joined},
};

/// Which lines of a block of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edges {
    All,
    Outside,
    Inside,
    Top,
    Bottom,
    Left,
    Right,
}

impl Edges {
    /// Whether this side of a cell is one of them, when it is at the edge of the block or not.
    pub fn has(self, side: CellSide, is_outer: bool) -> bool {
        match self {
            Self::All => true,
            Self::Outside => is_outer,
            Self::Inside => !is_outer,
            Self::Top => is_outer && side == CellSide::Top,
            Self::Bottom => is_outer && side == CellSide::Bottom,
            Self::Left => is_outer && side == CellSide::Left,
            Self::Right => is_outer && side == CellSide::Right,
        }
    }
}

/// `None` takes away what the cells say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CellChange {
    Fill(Option<TextColor>),
    Color(Option<TextColor>),
    /// Lines, or that there are none.
    Lines(Edges, Option<Option<CellLine>>),
    /// All of it.
    Look(CellLook),
}

/// Whether each side of a cell is at the edge of a block of cells.
pub fn outer(cell: &GridCell<'_>, row: usize, rows: &Range<usize>, of: &Range<usize>) -> [bool; 4] {
    [
        row <= rows.start,
        cell.column + cell.columns >= of.end,
        row + cell.rows >= rows.end,
        cell.column <= of.start,
    ]
}

/// Changes how a block of cells looks: these rows and columns, and joined cells as a whole.
pub fn change_cells(
    source: &str,
    table: Node<'_>,
    rows: Range<usize>,
    columns: Range<usize>,
    change: CellChange,
) -> Vec<Edit> {
    let grid = grid(table);
    let cells: Vec<_> = grid
        .iter()
        .enumerate()
        .flat_map(|(row, cells)| cells.iter().map(move |cell| (row, cell)))
        .collect();
    let meets = |a: Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
    let is_in = |row: usize, cell: &GridCell<'_>| {
        meets(row..row + cell.rows, &rows)
            && meets(cell.column..cell.column + cell.columns, &columns)
    };
    let tints = table::look(table).tints_header();
    let mut looks: BTreeMap<usize, CellLook> = BTreeMap::new();
    for (at, (row, cell)) in cells.iter().enumerate() {
        if !is_in(*row, cell) {
            continue;
        }
        let own = cell.look;
        let look = looks.entry(at).or_insert(own);
        let (edges, line) = match change {
            CellChange::Fill(fill) => {
                // A header has a colour of its own where nothing is said.
                let is_tinted = cell.node.kind() == Kind::HeaderCell && tints;
                look.fill = (fill.is_some() || is_tinted).then_some(fill);
                continue;
            }
            CellChange::Color(color) => {
                look.color = color;
                continue;
            }
            CellChange::Look(new) => {
                *look = new;
                continue;
            }
            CellChange::Lines(edges, line) => (edges, line),
        };
        let outer = outer(cell, *row, &rows, &columns);
        let changed = CellSide::EACH
            .iter()
            .zip(outer)
            .map(|(side, is_outer)| edges.has(*side, is_outer));
        let changed: Vec<_> = changed.collect();
        for (side, is_changed) in changed.iter().enumerate() {
            if *is_changed {
                look.lines[side] = line;
            }
        }
        // The cell on the other side of a line must not say something else about it.
        for (next, (place, other)) in cells.iter().enumerate() {
            let (across, down) = (
                meets(
                    other.column..other.column + other.columns,
                    &(cell.column..cell.column + cell.columns),
                ),
                meets(*place..place + other.rows, &(*row..row + cell.rows)),
            );
            let shares = [
                across && place + other.rows == *row,
                down && other.column == cell.column + cell.columns,
                across && *place == row + cell.rows,
                down && other.column + other.columns == cell.column,
            ];
            for side in 0..4 {
                if changed[side] && shares[side] && !is_in(*place, other) {
                    let own = other.look;
                    looks.entry(next).or_insert(own).lines[(side + 2) % 4] = None;
                }
            }
        }
    }
    write_looks(source, table, &grid, &looks)
}

/// Gives cells of a grid, counted from the first one, other looks. What all the cells of a row
/// say in the same way, the row says once.
fn write_looks(
    source: &str,
    table: Node<'_>,
    grid: &[Vec<GridCell<'_>>],
    looks: &BTreeMap<usize, CellLook>,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut at = 0;
    for (row, cells) in table.children().zip(grid) {
        let new = |index: usize, cell: &GridCell<'_>| {
            let look = looks.get(&(at + index));
            look.copied().unwrap_or(cell.look)
        };
        let cells: Vec<_> = cells
            .iter()
            .enumerate()
            .map(|(index, cell)| (cell.node, [cell.look, new(index, cell)]))
            .collect();
        at += cells.len();
        let old = table::row_look(row);
        let mut of_row = old;
        shared(&cells, |look| &mut look.fill, &mut of_row);
        shared(&cells, |look| &mut look.color, &mut of_row);
        for side in 0..CellSide::EACH.len() {
            shared(&cells, |look| &mut look.lines[side], &mut of_row);
        }
        for (cell, look) in cells {
            let around = [old, of_row];
            let group = cell.child(Kind::Attributes);
            edits.extend(set_cell_look(
                source,
                group,
                group_end(cell),
                NewLook { around, look },
            ));
        }
        let content = row.text().trim_end();
        let end = row.span().start + content.len();
        let change = NewLook {
            around: Default::default(),
            look: [old, of_row],
        };
        let group = row.child(Kind::Attributes);
        if let Some((range, mut text)) = set_cell_look(source, group, end, change) {
            // Without a bar the group would be of the last cell.
            if group.is_none() && !row_is_closed(source, row) {
                text.insert_str(0, " |");
            }
            edits.push((range, text));
        }
    }
    edits.sort_by_key(|(range, _)| range.start);
    edits
}

/// Has the row say what changes in its cells, if they all have the same then.
fn shared<T: Copy + PartialEq>(
    cells: &[(Node<'_>, [CellLook; 2])],
    of: impl Fn(&mut CellLook) -> &mut Option<T>,
    row: &mut CellLook,
) {
    let has = |mut look: CellLook| *of(&mut look);
    let Some((_, [_, first])) = cells.first() else {
        return;
    };
    let first = has(*first);
    let changes = cells.iter().any(|(_, [old, new])| has(*old) != has(*new));
    let is_shared = cells.iter().all(|(_, [_, new])| has(*new) == first);
    if changes && is_shared && (cells.len() > 1 || of(row).is_some()) {
        *of(row) = first;
    }
}

/// Give every column of a table its width in percent, or leave them all to their content.
pub fn set_column_widths(
    source: &str,
    table: Node<'_>,
    widths: Option<&[Option<u8>]>,
) -> Vec<Edit> {
    let grid = grid(table);
    let first = table::source(table).map(|from| (first_cell(table), from));
    let mut edits = Vec::new();
    for (index, column) in columns(&grid).iter().enumerate() {
        let cells: Vec<_> = grid
            .iter()
            .flatten()
            .filter(|cell| cell.columns == 1 && cell.column == index)
            .map(|cell| cell.node)
            .collect();
        let width = widths.and_then(|widths| *widths.get(index)?);
        let column = table::Column { width, ..*column };
        edits.extend(set_column(source, &cells, column, first));
    }
    edits.sort_by_key(|(range, _)| range.start);
    edits
}

/// Write what a column says in one of `cells`: where it says something already, or else in
/// its header or first cell. The `first` cell of the table also says where the table comes from.
pub fn set_column(
    source: &str,
    cells: &[Node<'_>],
    column: table::Column,
    first: Option<(Node<'_>, &str)>,
) -> Vec<Edit> {
    let has = |test: &dyn Fn(&Node<'_>) -> bool| cells.iter().position(test);
    let home = has(&|cell| cell.width().is_some() || cell.alignment().is_some())
        .or_else(|| has(&|cell| cell.kind() == Kind::HeaderCell))
        .unwrap_or(0);
    let write = |(index, cell): (usize, &Node<'_>)| {
        let column = if index == home {
            column
        } else {
            table::Column::default()
        };
        let first = first.filter(|(first, _)| first.span() == cell.span());
        let from = first.map(|(_, from)| from);
        set_cell_attributes(source, *cell, column.width, column.placed, from)
    };
    cells.iter().enumerate().filter_map(write).collect()
}

/// Say where a table comes from, or that it is written by hand.
pub fn set_table_source(source: &str, table: Node<'_>, from: Option<&str>) -> Option<Edit> {
    let cell = first_cell(table);
    set_cell_attributes(source, cell, cell.width(), cell.alignment(), from)
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    let blank = |c: char| matches!(c, ' ' | '\t' | '\r' | '\n');
    let lines = text.trim_matches(blank).split('\n');
    lines.map(move |line| line.trim_matches(blank))
}

/// The source of a cell that shows this text. A space goes before it.
pub fn cell_source(text: &str) -> String {
    let write = |line: &dyn Fn(&str) -> String| lines(text).map(line).collect::<Vec<_>>();
    let plain = write(&|line| line.replace('|', "\\|")).join(" \\ ");
    if shows(&plain, &write(&str::to_owned).join("\n")) {
        return plain;
    }
    let chars = [
        '\\', '*', '_', '`', '[', ']', '{', '}', '~', '=', '<', '^', '|',
    ];
    write(&|line| escape(line, chars)).join(" \\ ")
}

/// The same with bold words.
pub fn bold_source(text: &str) -> String {
    match cell_source(text) {
        source if source.trim().is_empty() || lines(text).count() > 1 => source,
        source => format!("**{}**", source.trim()),
    }
}

/// Whether a cell with this source is only this text.
fn shows(source: &str, text: &str) -> bool {
    let document = parse(&format!("| {source} |"));
    let Some(cell) = document
        .block(0)
        .filter(|node| node.kind() == Kind::Table)
        .map(first_cell)
    else {
        return false;
    };
    let is_plain = |node: Node<'_>| {
        matches!(
            node.kind(),
            Kind::Text
                | Kind::Escape
                | Kind::LineBreak
                | Kind::Autolink
                | Kind::Target
                | Kind::Markup
        )
    };
    cell.kind() == Kind::Cell && cell.descendants().all(is_plain) && cell_text(cell) == text
}

/// Give a table other cells, each with the text that it shows. What a cell says
/// about its table or its column stays in its place, and so do the marks of
/// headers and the bytes of what shows the same. A row after the last has the
/// headers of the last one. Joined places stay if nothing comes to stand there.
/// A cell that gets another text is bold if `is_bold` says so of its row and column.
pub fn set_table_cells(
    source: &str,
    table: Node<'_>,
    rows: &[Vec<String>],
    is_bold: impl Fn(usize, usize) -> bool,
) -> Vec<Edit> {
    let old: Vec<_> = table.children().collect();
    if rows.is_empty() || rows.iter().any(Vec::is_empty) {
        return Vec::new();
    }
    let keeps_joins = old.iter().zip(rows).all(|(row, texts)| {
        let mut places = cells(*row).zip(texts);
        places.all(|(cell, text)| !is_joined(cell) || lines(text).all(str::is_empty))
    });
    let shown = |text: &str| lines(text).collect::<Vec<_>>().join("\n");
    let stays = |cell: Node<'_>, text: &str| match is_joined(cell) {
        true => keeps_joins,
        false => shown(&cell_text(cell)) == shown(text),
    };
    let last = *old.last().expect("a table has a row");
    let write = |index: usize, row: Option<Node<'_>>, texts: &[String]| {
        let own: Vec<_> = row.into_iter().flat_map(cells).collect();
        // A table with one row says nothing about those after it.
        let like = row.or((old.len() > 1).then_some(last));
        let like_cells: Vec<_> = like.into_iter().flat_map(cells).collect();
        let all_headers = like.is_some_and(|row| row.kind() == Kind::HeaderRow);
        let mut line = indentation(like.unwrap_or(last).text()).to_owned();
        for (column, text) in texts.iter().enumerate() {
            line.push('|');
            if let Some(cell) = own.get(column).filter(|cell| stays(**cell, text)) {
                line.push_str(cell.text());
                continue;
            }
            let header = like_cells
                .get(column)
                .filter(|cell| !is_joined(**cell))
                .map_or(all_headers, |cell| cell.kind() == Kind::HeaderCell);
            let text = match !header && is_bold(index, column) {
                true => bold_source(text),
                false => cell_source(text),
            };
            let gap = if text.is_empty() { "" } else { " " };
            let group = own
                .get(column)
                .and_then(|cell| cell.child(Kind::Attributes));
            line.push_str(if header { "=" } else { "" });
            line.push_str(&format!("{gap}{text}{} ", group.map_or("", Node::text)));
        }
        if !line.ends_with([' ', '\t']) && !row.is_some_and(|row| row_is_closed(source, row)) {
            line.push(' ');
        }
        line.push('|');
        let look = row.and_then(|row| row.child(Kind::Attributes));
        line.push_str(look.map_or("", Node::text));
        line
    };
    let content_end = |row: Node<'_>| row.span().end - line_ending(row.text()).len();
    let mut edits = Vec::new();
    for (index, (row, texts)) in old.iter().zip(rows).enumerate() {
        let own: Vec<_> = cells(*row).collect();
        let is_same = own.len() == texts.len()
            && own.iter().zip(texts).all(|(cell, text)| stays(*cell, text));
        if !is_same {
            edits.push((
                row.span().start..content_end(*row),
                write(index, Some(*row), texts),
            ));
        }
    }
    let end = content_end(last);
    if let Some(kept) = rows
        .len()
        .checked_sub(1)
        .filter(|kept| kept + 1 < old.len())
    {
        edits.push((content_end(old[kept])..end, String::new()));
    }
    let ending = [table.text(), source]
        .into_iter()
        .filter_map(|text| text.split_inclusive('\n').next())
        .map(line_ending)
        .find(|ending| !ending.is_empty())
        .unwrap_or("\n");
    let more: String = rows
        .iter()
        .enumerate()
        .skip(old.len())
        .map(|(index, texts)| format!("{ending}{}", write(index, None, texts)))
        .collect();
    if !more.is_empty() {
        edits.push((end..end, more));
    }
    edits
}

fn row_is_closed(source: &str, row: Node<'_>) -> bool {
    let end = cells(row).last().expect("a row has a cell").span().end;
    source[end..].starts_with('|')
}
