//! The cells of a table that somebody chose, how they look, and how wide the columns are.

use std::ops::Range;

use folio_editor::{Editor, TableCommand};
use folio_format::{
    CellLine, CellLook, Document, Language, LineStyle, Node, TextColor,
    commands::{
        CellChange, Edges, Edit, InlineStyle, LookChange, Selection, change_cells, look_state,
        set_column_widths, set_look, toggle_inline,
    },
    table::{self, cell_content, cell_text, from_cell_lines, grid, row_lines, tables},
};
use folio_print::{PlacedCell, PlacedThing};
use gpui_kit::*;
use slide_format::{Deck, Id, Kind, Slide, Thing};

use super::{
    Slides,
    hand::{self, bottom, holds, right},
};
use crate::{
    commands::Command,
    document_view::{DocumentView, options_on_slide},
};

/// The row and the column of a cell.
pub(super) type At = (usize, usize);

/// A column takes at least this many points.
const NARROWEST: f32 = 24.;

/// The cells that somebody chose: where that began, and where it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cells {
    pub from: At,
    pub to: At,
}

impl Cells {
    pub fn one(at: At) -> Self {
        Self { from: at, to: at }
    }
}

/// Rows and columns of a table.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Block {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
}

fn room(cell: &PlacedCell) -> Block {
    Block {
        rows: cell.row..cell.row + cell.covers.0,
        columns: cell.column..cell.column + cell.covers.1,
    }
}

impl Block {
    /// What was chosen, with joined cells as a whole.
    fn of(cells: &[PlacedCell], chosen: Cells) -> Option<Self> {
        let Cells { from, to } = chosen;
        let mut block = Self {
            rows: from.0.min(to.0)..from.0.max(to.0) + 1,
            columns: from.1.min(to.1)..from.1.max(to.1) + 1,
        };
        loop {
            let inside = cells.iter().filter(|cell| block.has(cell)).map(room);
            let whole = inside.reduce(Self::with)?;
            let whole = whole.with(block.clone());
            if whole == block {
                return Some(block);
            }
            block = whole;
        }
    }

    fn with(self, other: Self) -> Self {
        let both = |a: Range<usize>, b: Range<usize>| a.start.min(b.start)..a.end.max(b.end);
        Self {
            rows: both(self.rows, other.rows),
            columns: both(self.columns, other.columns),
        }
    }

    pub fn has(&self, cell: &PlacedCell) -> bool {
        let own = room(cell);
        let meets = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
        meets(&self.rows, &own.rows) && meets(&self.columns, &own.columns)
    }
}

/// How the columns of a table stand, each edge in percent of the table.
struct Edges100(Vec<i32>);

impl Edges100 {
    fn of(placed: &PlacedThing) -> Option<Self> {
        let count = columns_of(&placed.cells);
        let edge = |column: usize| {
            let mut cells = placed.cells.iter();
            let cell = cells.find(|cell| room(cell).columns.end == column + 1)?;
            let share = (right(cell.rect) - placed.rect.left) / placed.rect.width.max(1.);
            Some((share * 100.).round() as i32)
        };
        (0..count).map(edge).collect::<Option<_>>().map(Self)
    }

    fn widths(&self) -> Vec<i32> {
        let starts = std::iter::once(0).chain(self.0.iter().copied());
        starts
            .zip(&self.0)
            .map(|(start, end)| end - start)
            .collect()
    }
}

fn columns_of(cells: &[PlacedCell]) -> usize {
    let ends = cells.iter().map(|cell| room(cell).columns.end);
    ends.max().unwrap_or(0)
}

fn narrowest(placed: &PlacedThing) -> i32 {
    (NARROWEST / placed.rect.width.max(1.) * 100.).ceil() as i32
}

/// The width of each column when the edge after one of them is pulled this far, in percent.
pub(super) fn pulled(placed: &PlacedThing, column: usize, by: f32) -> Option<Vec<u8>> {
    let mut edges = Edges100::of(placed)?;
    let old = *edges.0.get(column)?;
    let least = narrowest(placed);
    let before = column.checked_sub(1).map_or(0, |before| edges.0[before]);
    let after = *edges.0.get(column + 1)?;
    let moved = (by / placed.rect.width.max(1.) * 100.).round() as i32;
    edges.0[column] = (old + moved)
        .min(old.max(after - least))
        .max(old.min(before + least));
    Some(written(edges.widths()))
}

/// The width of each column when some of them get this one. The others share what is left, as
/// they did before.
fn widened(placed: &PlacedThing, columns: &Range<usize>, to: i32) -> Option<Vec<u8>> {
    let old = Edges100::of(placed)?.widths();
    let least = narrowest(placed);
    let others = old.len() - columns.len();
    let rest: i32 = old.iter().enumerate().fold(0, |sum, (at, width)| {
        sum + if columns.contains(&at) { 0 } else { *width }
    });
    let chosen = columns.len() as i32;
    let to = to.clamp(1, ((100 - least * others as i32) / chosen).max(1));
    let left = 100 - to * chosen;
    let mut new = old;
    let mut free = left;
    for (at, width) in new.iter_mut().enumerate() {
        if columns.contains(&at) {
            *width = to;
        } else {
            *width = (*width * left / rest.max(1)).max(1);
            free -= *width;
        }
    }
    // What does not come out even goes to the widest one.
    let others = new.iter_mut().enumerate();
    let others = others.filter(|(at, _)| !columns.contains(at));
    if let Some((_, widest)) = others.max_by_key(|(_, width)| **width) {
        *widest = (*widest + free).max(1);
    }
    Some(written(new))
}

fn written(widths: Vec<i32>) -> Vec<u8> {
    let widths = widths.into_iter();
    widths.map(|width| width.clamp(1, 100) as u8).collect()
}

/// Changes the rows of a table on a slide.
fn edit_table(slide: &mut Slide, id: Id, edit: impl FnOnce(&str, Node<'_>) -> Vec<Edit>) -> bool {
    let Some(thing) = slide.thing(id).filter(|thing| thing.kind == Kind::Table) else {
        return false;
    };
    let mut rows = thing.lines.join("\n");
    let document = folio_format::parse(&rows);
    let Some(table) = tables(&document).next() else {
        return false;
    };
    let mut edits = edit(&rows, table);
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    for (range, text) in edits.into_iter().rev() {
        rows.replace_range(range, &text);
    }
    slide.write(id, rows.lines().map(str::to_owned).collect())
}

pub(super) fn set_widths(slide: &mut Slide, id: Id, widths: &[u8]) -> bool {
    let widths: Vec<_> = widths.iter().copied().map(Some).collect();
    edit_table(slide, id, |source, table| {
        set_column_widths(source, table, Some(&widths))
    })
}

/// The cells of a table that are in a block and begin there.
fn cells_in<'a>(table: Node<'a>, block: &Block) -> Vec<(At, Node<'a>)> {
    let grid = grid(table);
    let rows = grid.iter().enumerate();
    let cells = rows.flat_map(|(row, cells)| cells.iter().map(move |cell| (row, cell)));
    let inside = cells
        .filter(|(row, cell)| block.rows.contains(row) && block.columns.contains(&cell.column));
    inside
        .map(|(row, cell)| ((row, cell.column), cell.node))
        .collect()
}

/// The words of a text or of the cells of a table, of all if there is no block.
fn words_in(thing: &Thing, block: Option<&Block>) -> (Document, Vec<Selection>) {
    let document = folio_format::parse(&thing.lines.join("\n"));
    let words: Vec<_> = match thing.kind {
        Kind::Table => {
            let table = tables(&document).next();
            let cells = table.map(|table| match block {
                Some(block) => cells_in(table, block),
                None => cells_in(
                    table,
                    &Block {
                        rows: 0..usize::MAX,
                        columns: 0..usize::MAX,
                    },
                ),
            });
            let cells = cells.into_iter().flatten();
            cells.map(|(_, cell)| cell_content(cell)).collect()
        }
        _ if thing.kind.is_text() => vec![0..document.source().len()],
        _ => Vec::new(),
    };
    let words = words.into_iter().filter(|words| !words.is_empty());
    let words = words.map(|words| Selection {
        anchor: words.start,
        head: words.end,
    });
    let words = words.collect();
    (document, words)
}

/// That of all these words, or none if they have several.
pub(super) fn language_of(thing: &Thing, block: Option<&Block>) -> Option<Option<Language>> {
    let (document, words) = words_in(thing, block);
    look_state(&document, &words).language
}

pub(super) fn set_language(
    slide: &mut Slide,
    id: Id,
    block: Option<&Block>,
    language: Option<Language>,
) -> bool {
    let Some(thing) = slide.thing(id) else {
        return false;
    };
    let (document, words) = words_in(thing, block);
    let mut edits = set_look(&document, &words, LookChange::Language(language)).edits;
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut text = document.source().to_owned();
    for (range, new) in edits.into_iter().rev() {
        text.replace_range(range, &new);
    }
    text != document.source() && slide.write(id, text.lines().map(str::to_owned).collect())
}

impl Slides {
    /// The chosen table, as it is on the slide.
    pub(super) fn table(&self) -> Option<&PlacedThing> {
        let thing = self.chosen_thing()?;
        let shown = self.shown()?;
        let placed = shown.layout.get(thing.id)?;
        (thing.kind == Kind::Table).then_some(placed)
    }

    /// The cell that somebody chose, or where they began to choose several.
    pub(super) fn cell(&self) -> Option<At> {
        Some(self.cells?.from)
    }

    pub(super) fn block(&self) -> Option<Block> {
        Block::of(&self.table()?.cells, self.cells?)
    }

    pub(crate) fn chosen_cells(&self) -> Vec<&PlacedCell> {
        let Some((block, placed)) = self.block().zip(self.table()) else {
            return Vec::new();
        };
        let cells = placed.cells.iter();
        cells.filter(|cell| block.has(cell)).collect()
    }

    pub(super) fn choose_all_cells(&mut self) -> bool {
        let last = self.table().and_then(|placed| {
            let rows = placed.cells.iter().map(|cell| room(cell).rows.end);
            Some((rows.max()? - 1, columns_of(&placed.cells) - 1))
        });
        let all = last.map(|to| Cells { from: (0, 0), to });
        let is_new = all.is_some() && self.cells != all;
        if is_new {
            self.cells = all;
        }
        is_new
    }

    /// The cell of the chosen table that is nearest to a point.
    pub(super) fn nearest_cell(&self, at: hand::Point) -> Option<At> {
        let placed = self.table()?;
        let away = |cell: &&PlacedCell| {
            let rect = cell.rect;
            let across = (rect.left - at.0).max(at.0 - right(rect)).max(0.);
            let down = (rect.top - at.1).max(at.1 - bottom(rect)).max(0.);
            across.hypot(down)
        };
        let cells = placed.cells.iter();
        let cell = cells.min_by(|a, b| away(a).total_cmp(&away(b)))?;
        Some((cell.row, cell.column))
    }

    /// The column whose right edge is at a point of the chosen table. The last edge is that of
    /// the table.
    pub(super) fn column_edge_at(&self, at: hand::Point, near: f32) -> Option<usize> {
        let placed = self.table()?;
        let last = columns_of(&placed.cells);
        let mut cells = placed.cells.iter();
        let cell = cells.find(|cell| {
            (right(cell.rect) - at.0).abs() <= near
                && (cell.rect.top..bottom(cell.rect)).contains(&at.1)
                && room(cell).columns.end < last
        })?;
        Some(room(cell).columns.end - 1)
    }

    /// Goes from the chosen cell to the next one. `false` where the table ends.
    pub(super) fn step_cell(&mut self, (across, down): (i32, i32), extends: bool) -> bool {
        let Some((cells, placed)) = self.cells.zip(self.table()) else {
            return false;
        };
        let at = if extends { cells.to } else { cells.from };
        let find = |(row, column): At| {
            let mut all = placed.cells.iter();
            let holds = |cell: &&PlacedCell| {
                let own = room(cell);
                own.rows.contains(&row) && own.columns.contains(&column)
            };
            all.find(holds)
        };
        let Some(own) = find(at).map(room) else {
            return false;
        };
        let next = |by: i32, at: usize, own: &Range<usize>| match by {
            0 => Some(at),
            1 => Some(own.end),
            _ => own.start.checked_sub(1),
        };
        let row = next(down, at.0, &own.rows);
        let column = next(across, at.1, &own.columns);
        let Some(to) = row.zip(column).filter(|to| find(*to).is_some()) else {
            return false;
        };
        self.cells = Some(match extends {
            true => Cells { to, ..cells },
            false => {
                let cell = find(to).expect("it is there");
                Cells::one((cell.row, cell.column))
            }
        });
        true
    }

    /// The width of the chosen columns in percent, if they have the same one.
    pub(super) fn column_width(&self, block: &Block) -> Option<f32> {
        let widths = Edges100::of(self.table()?)?.widths();
        let mut widths = widths.get(block.columns.clone())?.iter();
        let first = *widths.next()?;
        widths.all(|width| *width == first).then_some(first as f32)
    }

    /// What the chosen cells say about some of their lines, if they say the same.
    pub(super) fn line_of(&self, block: &Block, edges: Edges) -> Option<Option<Option<CellLine>>> {
        let rows = self.chosen_thing()?.lines.join("\n");
        let document = folio_format::parse(&rows);
        let grid = grid(tables(&document).next()?);
        let lines = row_lines(&grid);
        let mut found = Vec::new();
        for (row, cells) in grid.iter().enumerate() {
            for cell in cells {
                let own = Block {
                    rows: row..row + cell.rows,
                    columns: cell.column..cell.column + cell.columns,
                };
                if own.rows.start >= block.rows.end
                    || block.rows.start >= own.rows.end
                    || own.columns.start >= block.columns.end
                    || block.columns.start >= own.columns.end
                {
                    continue;
                }
                let outer = folio_format::commands::outer(cell, row, &block.rows, &block.columns);
                let of_sides = [
                    lines[row].top[cell.column],
                    lines[row].sides[own.columns.end],
                    lines[own.rows.end - 1].bottom[cell.column],
                    lines[row].sides[cell.column],
                ];
                let sides = folio_format::CellSide::EACH.into_iter().zip(outer);
                let sides = sides.zip(of_sides);
                let sides = sides.filter(|((side, is_outer), _)| edges.has(*side, *is_outer));
                found.extend(sides.map(|(_, line)| line));
            }
        }
        let first = *found.first()?;
        found.iter().all(|line| *line == first).then_some(first)
    }
}

impl DocumentView {
    /// The middle of a cell of the first table on the slide.
    #[cfg(test)]
    pub(crate) fn middle_of_cell(&self, row: usize, column: usize) -> (f32, f32) {
        let shown = self.slides.as_ref().unwrap().shown().unwrap();
        let mut cells = shown.layout.things.iter().flat_map(|thing| &thing.cells);
        let cell = cells.find(|cell| (cell.row, cell.column) == (row, column));
        hand::middle(cell.unwrap().rect)
    }

    /// Changes how cells look.
    pub(super) fn change_cells(
        &mut self,
        id: Id,
        block: &Block,
        change: CellChange,
        continues: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (rows, columns) = (block.rows.clone(), block.columns.clone());
        let edit =
            |source: &str, table: Node<'_>| change_cells(source, table, rows, columns, change);
        self.edit_cells(id, continues, edit, window, cx)
    }

    /// Changes how the chosen cells look.
    pub(crate) fn look_of_thing_cells(
        &mut self,
        change: CellChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((id, block)) = self.table_cells(cx) {
            self.change_cells(id, &block, change, false, window, cx);
        }
    }

    /// Changes a table in one step.
    pub(super) fn edit_cells(
        &mut self,
        id: Id,
        continues: bool,
        edit: impl FnOnce(&str, Node<'_>) -> Vec<Edit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.finish_writing(window, cx);
        let Some(index) = self.slides.as_ref().map(|slides| slides.slide) else {
            return false;
        };
        let change = |deck: &mut Deck| {
            let slide = deck.slide_mut(index);
            slide.is_some_and(|slide| edit_table(slide, id, edit))
        };
        self.change_deck(continues, change, window, cx)
    }

    /// The table whose cells are chosen, and which of them.
    pub(super) fn table_cells(&mut self, cx: &mut Context<Self>) -> Option<(Id, Block)> {
        self.lay_out(cx);
        let slides = self.slides.as_ref()?;
        Some((slides.one()?, slides.block()?))
    }

    /// Gives the words of the chosen cells a style, or takes it away. `false` if no cell is
    /// chosen.
    pub(super) fn style_cells(
        &mut self,
        style: InlineStyle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((id, block)) = self.table_cells(cx) else {
            return false;
        };
        let edit = |source: &str, table: Node<'_>| {
            let cells = cells_in(table, &block).into_iter();
            let words = cells.map(|(_, cell)| cell_content(cell));
            let words = words
                .filter(|words| !words.is_empty())
                .map(|words| Selection {
                    anchor: words.start,
                    head: words.end,
                });
            let document = folio_format::parse(source);
            toggle_inline(&document, &words.collect::<Vec<_>>(), style).edits
        };
        self.edit_cells(id, false, edit, window, cx);
        true
    }

    /// Takes the words out of the chosen cells. `false` if there are not several.
    pub(super) fn clear_cells(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let slides = self.slides.as_ref();
        if slides.is_none_or(|slides| slides.chosen_cells().len() < 2) {
            return false;
        }
        let Some((id, block)) = self.table_cells(cx) else {
            return false;
        };
        let edit = |_: &str, table: Node<'_>| {
            let cells = cells_in(table, &block).into_iter();
            let words = cells.map(|(_, cell)| (cell_content(cell), String::new()));
            words.filter(|(words, _)| !words.is_empty()).collect()
        };
        self.edit_cells(id, false, edit, window, cx);
        true
    }

    /// The rows of the chosen cells as a table of their own, and what they say.
    pub(super) fn copied_cells(&self) -> Option<(Vec<String>, String)> {
        let slides = self.slides.as_ref()?;
        if slides.chosen_cells().len() < 2 {
            return None;
        }
        let block = slides.block()?;
        let rows = slides.chosen_thing()?.lines.join("\n");
        let document = folio_format::parse(&rows);
        let table = tables(&document).next()?;
        let mut lines = Vec::new();
        let mut words = Vec::new();
        for row in table
            .children()
            .skip(block.rows.start)
            .take(block.rows.len())
        {
            let cells = table::cells(row).skip(block.columns.start);
            let cells: Vec<_> = cells.take(block.columns.len()).collect();
            let sources = cells.iter().map(|cell| cell.text());
            lines.push(format!("|{}|", sources.collect::<Vec<_>>().join("|")));
            let texts = cells.iter().map(|cell| match table::is_joined(*cell) {
                true => String::new(),
                false => cell_text(*cell).replace('\n', " "),
            });
            words.push(texts.collect::<Vec<_>>().join("\t"));
        }
        Some((lines, words.join("\n")))
    }

    /// Writes words over the chosen cells, each in its own. `false` if they have no room there.
    pub(super) fn paste_in_cells(
        &mut self,
        words: &[Vec<String>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((id, block)) = self.table_cells(cx) else {
            return false;
        };
        let count = words.iter().map(Vec::len).max().unwrap_or(0);
        // One value goes in all of them.
        let is_one = words.len() == 1 && count == 1;
        let block = match is_one {
            true => block,
            false => Block {
                rows: block.rows.start..block.rows.start + words.len(),
                columns: block.columns.start..block.columns.start + count,
            },
        };
        let has_room = self.slides.as_ref().and_then(|slides| slides.table());
        let has_room = has_room.is_some_and(|placed| {
            let rows = placed.cells.iter().map(|cell| room(cell).rows.end).max();
            rows.unwrap_or(0) >= block.rows.end && columns_of(&placed.cells) >= block.columns.end
        });
        if !has_room {
            return false;
        }
        let edit = |source: &str, table: Node<'_>| {
            let cells = cells_in(table, &block).into_iter();
            let write = |((row, column), cell): (At, Node<'_>)| {
                let at = match is_one {
                    true => (0, 0),
                    false => (row - block.rows.start, column - block.columns.start),
                };
                let new = words.get(at.0)?.get(at.1)?;
                let place = cell_content(cell);
                (source[place.clone()] != **new).then(|| words_edit(source, place, new))
            };
            cells.filter_map(write).collect()
        };
        self.edit_cells(id, false, edit, window, cx);
        if let Some(slides) = &mut self.slides {
            slides.cells = Some(Cells {
                from: (block.rows.start, block.columns.start),
                to: (block.rows.end - 1, block.columns.end - 1),
            });
        }
        true
    }

    pub(super) fn paste_cell_look(
        &mut self,
        look: CellLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, block)) = self.table_cells(cx) else {
            return;
        };
        self.change_cells(id, &block, CellChange::Look(look), false, window, cx);
    }

    /// Gives the chosen columns a width in percent of the table.
    pub(super) fn widen_columns(
        &mut self,
        id: Id,
        block: &Block,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lay_out(cx);
        let placed = self.slides.as_ref().and_then(|slides| slides.table());
        let widths = placed.and_then(|placed| widened(placed, &block.columns, width as i32));
        if let Some(widths) = widths {
            self.change_slide(|slide| set_widths(slide, id, &widths), window, cx);
        }
    }

    /// Changes the rows and columns of a table that was written here.
    pub(crate) fn change_table(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_writing(window, cx);
        let Some((id, block)) = self.table_cells(cx) else {
            return;
        };
        let Some(placed) = self.slides.as_ref().and_then(|slides| slides.table()) else {
            return;
        };
        let (count, wide) = (
            placed.cells.iter().map(|cell| room(cell).rows.end).max(),
            columns_of(&placed.cells),
        );
        let count = count.unwrap_or(0);
        let (rows, columns) = (block.rows.clone(), block.columns.clone());
        let chosen = match command {
            Command::TableSelectRow => Some((rows.clone(), 0..wide)),
            Command::TableSelectColumn => Some((0..count, columns.clone())),
            Command::TableSelectAll => Some((0..count, 0..wide)),
            _ => None,
        };
        if let (Some((rows, columns)), Some(slides)) = (chosen, &mut self.slides) {
            slides.cells = Some(Cells {
                from: (rows.start, columns.start),
                to: (rows.end - 1, columns.end - 1),
            });
            cx.notify();
            return;
        }
        let is_all = match command {
            Command::TableDelete => true,
            Command::TableDeleteRow => rows.len() == count,
            Command::TableDeleteColumn => columns.len() == wide,
            _ => false,
        };
        if is_all {
            self.delete_thing(window, cx);
            return;
        }
        let table = match command {
            // First the cells of each row, and then the rows.
            Command::TableMerge => TableCommand::MergeRight,
            command => match command.table_command() {
                Some(table) => table,
                None => return,
            },
        };
        let (top, left) = (rows.start, columns.start);
        // Where the command runs, one time after another.
        let steps: Vec<At> = match table {
            TableCommand::InsertRowBelow => vec![(rows.end - 1, left)],
            TableCommand::InsertColumnRight => vec![(top, columns.end - 1)],
            TableCommand::DeleteRow => rows.clone().rev().map(|row| (row, left)).collect(),
            TableCommand::DeleteColumn => columns.clone().rev().map(|at| (top, at)).collect(),
            TableCommand::Align(_) => columns.clone().map(|at| (top, at)).collect(),
            TableCommand::MergeRight => rows.clone().map(|row| (row, left)).collect(),
            TableCommand::MergeDown => columns.clone().map(|at| (top, at)).collect(),
            TableCommand::Split => {
                let all = rows.clone();
                all.flat_map(|row| columns.clone().map(move |at| (row, at)))
                    .collect()
            }
            _ => vec![(top, left)],
        };
        let mut steps: Vec<_> = steps.into_iter().map(|at| (at, table)).collect();
        if command == Command::TableMerge {
            steps.push(((top, left), TableCommand::MergeDown));
        }
        let is_block = rows.len() * columns.len() > 1;
        let Some(thing) = self
            .slides
            .as_ref()
            .and_then(|slides| slides.chosen_thing())
        else {
            return;
        };
        let source = thing.lines.join("\n");
        // The table is edited as in a document.
        let editor = cx.new(|cx| {
            let mut editor = Editor::from_bytes(source.as_bytes(), cx).expect("text");
            editor.set_formatted(Some(options_on_slide(false)), cx);
            for (at, table) in steps {
                loop {
                    let text = editor.snapshot().text();
                    let Some((place, covers)) = place_of(&text, at) else {
                        break;
                    };
                    // Cells are joined until they cover what was chosen, or once if it is one.
                    let is_done = match table {
                        TableCommand::MergeRight => at.1 + covers.1 >= columns.end && is_block,
                        TableCommand::MergeDown => at.0 + covers.0 >= rows.end && is_block,
                        TableCommand::Split => covers == (1, 1),
                        _ => false,
                    };
                    if is_done {
                        break;
                    }
                    let caret = folio_editor::Selection::caret(place.start);
                    editor.set_selections(vec![caret], window, cx);
                    editor.run_table_command(table, window, cx);
                    let is_changed = editor.snapshot().text() != text;
                    let goes_on =
                        matches!(table, TableCommand::MergeRight | TableCommand::MergeDown)
                            && is_block;
                    if !goes_on || !is_changed {
                        break;
                    }
                }
            }
            editor
        });
        let text = editor.read(cx).snapshot().text();
        let lines: Vec<_> = text.lines().map(str::to_owned).collect();
        self.change_slide(|slide| slide.write(id, lines), window, cx);
        self.lay_out(cx);
        // What is chosen goes along with a new row or column.
        let chosen = self.slides.as_ref().and_then(|slides| slides.cells);
        let Some(chosen) = chosen else {
            return;
        };
        let new = match table {
            TableCommand::InsertRowBelow => Cells::one((rows.end, chosen.from.1)),
            TableCommand::InsertRowAbove => Cells::one((top, chosen.from.1)),
            TableCommand::InsertColumnRight => Cells::one((chosen.from.0, columns.end)),
            TableCommand::InsertColumnLeft => Cells::one((chosen.from.0, left)),
            TableCommand::DeleteRow => Cells::one((top.min(count - rows.len() - 1), chosen.from.1)),
            TableCommand::DeleteColumn => {
                Cells::one((chosen.from.0, left.min(wide - columns.len() - 1)))
            }
            _ => chosen,
        };
        if let Some(slides) = &mut self.slides {
            slides.cells = Some(new);
            // It can be inside of a joined cell, which is chosen as a whole.
            if new.from == new.to
                && let Some(cell) = slides.chosen_cells().first()
            {
                slides.cells = Some(Cells::one((cell.row, cell.column)));
            }
        }
    }
}

/// Puts words in the place of others, apart from the bars.
fn words_edit(source: &str, place: Range<usize>, words: &str) -> Edit {
    let space = |is_there: bool| if is_there { "" } else { " " };
    let before = space(source[..place.start].ends_with(' '));
    let after = space(source[place.end..].starts_with(' '));
    (place, format!("{before}{words}{after}"))
}

/// Where the words of a cell are, and how many rows and columns it covers.
pub(super) fn place_of(source: &str, (row, column): At) -> Option<(Range<usize>, At)> {
    let document = folio_format::parse(source);
    let grid = grid(tables(&document).next()?);
    let rows = grid.iter().enumerate();
    let mut cells = rows.flat_map(|(row, cells)| cells.iter().map(move |cell| (row, cell)));
    let (_, cell) = cells.find(|(top, cell)| {
        (*top..top + cell.rows).contains(&row)
            && (cell.column..cell.column + cell.columns).contains(&column)
    })?;
    Some((cell_content(cell.node), (cell.rows, cell.columns)))
}

/// How a colour is written in the panel and the menus.
pub(super) fn color_value(color: TextColor) -> String {
    match color {
        TextColor::Accent(tone) => tone.name().to_owned(),
        color => super::format::code(color.rgb()),
    }
}

/// The line that somebody gets who says only its colour.
pub(super) const THIN: CellLine = CellLine {
    style: LineStyle::THIN,
    color: None,
};

/// The words of cells that were copied somewhere, with tabs between them, as they are written
/// in a table.
pub(super) fn copied_words(text: &str) -> Vec<Vec<String>> {
    let rows = text.split('\n');
    rows.map(|row| row.split('\t').map(from_cell_lines).collect())
        .collect()
}

/// The words of a table.
pub(super) fn table_words(rows: &str) -> Vec<Vec<String>> {
    let document = folio_format::parse(rows);
    let table = tables(&document).next();
    let rows = table.into_iter().flat_map(|table| table.children());
    let words = |row| {
        let cells = table::cells(row);
        cells
            .map(|cell| {
                let (words, from) = (cell_content(cell), cell.span().start);
                cell.text()[words.start - from..words.end - from].to_owned()
            })
            .collect()
    };
    rows.map(words).collect()
}

/// Whether a point is in one of the cells.
pub(super) fn has_cell_at(placed: &PlacedThing, at: hand::Point) -> bool {
    placed.cells.iter().any(|cell| holds(cell.rect, at))
}

#[cfg(test)]
mod tests {
    use super::{Block, Deck, Kind, Language, language_of, set_language};

    #[test]
    fn a_language_is_of_all_words_of_a_text_and_of_the_chosen_cells() {
        let source = "::: slide\n[text]\n  - El precio\n  - **Los** bienes {color=red}\n\
                      [table]\n  |= A |= Precio {width=50%} |\n  | One | Dos |\n:::\n";
        let spanish = Language::read("es");
        let mut deck = Deck::parse(source);
        let slide = deck.slide_mut(0).unwrap();
        let ids: Vec<_> = slide
            .root
            .all()
            .iter()
            .map(|thing| (thing.id, thing.kind.clone()))
            .collect();
        let id = |kind: Kind| ids.iter().find(|(_, own)| *own == kind).unwrap().0;
        let (text, table) = (id(Kind::Text), id(Kind::Table));
        let second = Block {
            rows: 0..2,
            columns: 1..2,
        };
        assert!(set_language(slide, text, None, spanish));
        assert!(set_language(slide, table, Some(&second), spanish));
        assert!(!set_language(slide, table, Some(&second), spanish));
        assert_eq!(language_of(slide.thing(text).unwrap(), None), Some(spanish));
        let of_table = |block| language_of(slide.thing(table).unwrap(), block);
        assert_eq!(of_table(Some(&second)), Some(spanish));
        assert_eq!(of_table(None), None);
        assert_eq!(
            deck.text(),
            "::: slide\n[text]\n  - El precio {language=es}\n  - **Los** bienes {color=red language=es}\n\
             [table]\n  |= A |= [Precio]{language=es} {width=50%} |\n  | One | [Dos]{language=es} |\n:::\n"
        );
        let slide = deck.slide_mut(0).unwrap();
        assert!(set_language(slide, text, None, None));
        assert!(set_language(slide, table, None, None));
        assert_eq!(deck.text(), source);
    }
}
