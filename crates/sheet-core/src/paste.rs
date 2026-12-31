//! Cells that are copied, also from another workbook, and all the ways to put them somewhere.

use std::collections::{BTreeMap, BTreeSet};

use ironcalc_base::{
    COLUMN_WIDTH_FACTOR, DEFAULT_COLUMN_WIDTH, DEFAULT_ROW_HEIGHT, ROW_HEIGHT_FACTOR,
    types::{Cell, Outline},
};
use sheet_format::{
    self as format, Area, Attribute, Cells, Comment, Input, Look, MAX_COLUMNS, MAX_ROWS, Paper,
    cell_name, comment_id, place, set_place,
};

use slide_format::{Kind, Thing};

use crate::{
    book::{Book, Result, of_cells},
    comments::About,
    doc::{Column, Id, Section},
    edit::tidy,
    formula::{Piece, pieces, quote, unquote},
    rules::{Conditional, corners, with_lines},
    things::{OnCells, respelled},
    words::{At, Words},
};

/// Cells to put somewhere else, with all that is about them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    /// Where they come from, if it is this workbook.
    pub from: Option<(Id, Cells)>,
    /// Where they come from, if it is another one.
    pub outside: Option<Outside>,
    pub rows: Vec<Vec<Copied>>,
    /// Within the clip.
    pub merges: Vec<Cells>,
    /// How wide each column is, and how high each row.
    pub columns: Vec<LineLook>,
    pub lines: Vec<LineLook>,
    /// Whether they are whole columns, and whole rows.
    pub whole: (bool, bool),
    /// Which rows and which columns of the cells they are, if not all.
    kept: Option<(Vec<u32>, Vec<u32>)>,
    /// Looks that depend on a value, where they were, each with all of its cells.
    rules: Vec<(Cells, Conditional)>,
    /// Lists to choose from, within the clip.
    choices: Vec<(Cells, String)>,
    /// Comments, within the clip.
    threads: Vec<(Cells, Vec<Comment>)>,
    /// What lies on the cells, where it was.
    things: Vec<OnCells>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copied {
    /// Its formula is as the engine has it, or as people write it if it is from outside.
    pub input: Input,
    /// Nothing, to keep the look of the cell where it goes.
    pub look: Option<Look>,
    /// What it shows.
    pub value: Input,
}

/// How a column or a row is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LineLook {
    /// None for the usual one.
    pub size: Option<f64>,
    pub hidden: bool,
    outline: Outline,
}

/// What formulas from another workbook need to be understood here.
#[derive(Clone, Debug, PartialEq)]
pub struct Outside {
    pub section: String,
    pub cells: Cells,
    /// Without the lines between the cells.
    plain: bool,
    /// The first cell that is not always in sight.
    freeze: Option<(u32, u32)>,
    paper: Paper,
    sections: BTreeSet<String>,
    /// In small letters: how it is written, whose it is and what it stands for.
    names: BTreeMap<String, (String, String, String)>,
    /// Those that are intended, with what they start with.
    loops: Vec<(Cells, Option<f64>)>,
}

/// How cells are put in their place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Paste {
    pub what: What,
    pub math: Option<Math>,
    /// Cells without anything leave what is there.
    pub skips_empty: bool,
    /// Rows as columns.
    pub turned: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum What {
    #[default]
    All,
    /// And the widths of the columns.
    AllAndWidths,
    AllButBorders,
    /// The conditional formatting that is there stays.
    AllAndRules,
    Formulas,
    FormulasAndFormats,
    /// Only what they show, without formulas and looks.
    Values,
    ValuesAndFormats,
    ValuesAndLooks,
    Looks,
    Widths,
    Comments,
    Choices,
    /// Formulas that show the cells where they are.
    Links,
}

/// What to do with the number that is there and the one that comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Math {
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl From<What> for Paste {
    fn from(what: What) -> Self {
        Self {
            what,
            ..Self::default()
        }
    }
}

impl What {
    fn is_all(self) -> bool {
        use What::*;
        matches!(self, All | AllAndWidths | AllButBorders | AllAndRules)
    }

    fn has_formulas(self) -> bool {
        self.is_all() || matches!(self, Self::Formulas | Self::FormulasAndFormats)
    }

    fn has_content(self) -> bool {
        use What::*;
        self.has_formulas() || matches!(self, Values | ValuesAndFormats | ValuesAndLooks | Links)
    }

    fn has_looks(self) -> bool {
        self.is_all() || matches!(self, Self::ValuesAndLooks | Self::Looks)
    }

    fn has_formats(self) -> bool {
        matches!(self, Self::FormulasAndFormats | Self::ValuesAndFormats)
    }
}

/// Where cells went.
#[derive(Clone, Debug, PartialEq)]
pub struct Pasted {
    pub cells: Cells,
    /// How many formulas came as their values, because what they read is not here.
    pub values: usize,
    /// The sheets of the other workbook that they read.
    pub missing: BTreeSet<String>,
}

const BORDERS: [Attribute; 4] = [
    Attribute::Top,
    Attribute::Right,
    Attribute::Bottom,
    Attribute::Left,
];

impl Clip {
    /// Cells that some other program gave, which say nothing more.
    pub fn new(rows: Vec<Vec<Copied>>, merges: Vec<Cells>) -> Self {
        Self {
            rows,
            merges,
            ..Self::default()
        }
    }

    /// The cells that it is, if they are all there and in this workbook.
    pub fn source(&self) -> Option<(Id, Cells)> {
        self.from.filter(|_| self.kept.is_none())
    }

    /// The pictures that lie on the cells, as they are written.
    pub fn pictures(&self) -> impl Iterator<Item = &str> {
        self.things.iter().filter_map(|on| match &on.thing.kind {
            Kind::Picture(picture) => Some(picture.as_str()),
            _ => None,
        })
    }

    /// Only some of the rows and columns, such as those that a filter leaves. Those of another
    /// workbook say only what they show, since their formulas are about the others too.
    pub fn keep(&mut self, rows: impl Fn(usize) -> bool, columns: impl Fn(usize) -> bool) {
        fn keep<T>(all: Vec<T>, kept: &[u32]) -> Vec<T> {
            let all = all.into_iter().enumerate();
            let all = all.filter(|(index, _)| kept.contains(&(*index as u32)));
            all.map(|(_, one)| one).collect()
        }
        let width = self.rows.first().map_or(0, Vec::len);
        let rows = (0..self.rows.len()).filter(|row| rows(*row));
        let rows: Vec<u32> = rows.map(|row| row as u32).collect();
        let columns = (0..width).filter(|column| columns(*column));
        let columns: Vec<u32> = columns.map(|column| column as u32).collect();
        let old = std::mem::take(self);
        let cells = keep(old.rows, &rows).into_iter();
        *self = Self {
            from: old.from,
            rows: cells.map(|row| keep(row, &columns)).collect(),
            columns: keep(old.columns, &columns),
            kept: Some((rows, columns)),
            ..Self::default()
        };
        if self.from.is_none() {
            for copied in self.rows.iter_mut().flatten() {
                if matches!(copied.input, Input::Formula(_)) {
                    copied.input = copied.value.clone();
                }
            }
        }
    }
}

impl Book {
    pub fn copy(&self, id: Id, cells: Cells) -> Result<Clip> {
        let cells = self.inside(id, cells)?;
        let section = self.section(id)?;
        let is_grid = section.grid().is_some();
        let sheet = self.worksheet(id);
        let mut all = Vec::new();
        for row in cells.row..=cells.last_row {
            let mut copied = Vec::new();
            for column in cells.column..=cells.last_column {
                let (r, c) = (row as i32, column as i32);
                let cell = sheet.cell(r, c).map(std::borrow::Cow::into_owned);
                let style = sheet.get_style(r, c);
                let mut look = self.look_at(style);
                if let Some(value) = section.columns().get(column as usize - 1)
                    && row > 1
                {
                    // An answer can have more than its column says.
                    let mut whole = of_cells(&value.look);
                    whole.extend(&look);
                    look = whole;
                }
                if let Some(link) = self.own_link(id, row, column) {
                    look.set(Attribute::Link, &link);
                }
                let value = cell
                    .as_ref()
                    .map_or(Input::Empty, |cell| self.value_of(cell));
                let input = match &cell {
                    Some(cell) if cell.has_formula() && is_grid => {
                        let text = self.raw_formula((id, row, column)).unwrap_or_default();
                        Input::Formula(text)
                    }
                    // Its formula fills it again.
                    Some(Cell::SpillCell { a, .. })
                        if cells.contains(a.0 as u32, a.1 as u32) && is_grid =>
                    {
                        Input::Empty
                    }
                    Some(cell) if let Some(marked) = self.marked(cell) => {
                        Input::Marked((**marked).clone())
                    }
                    _ => value.clone(),
                };
                copied.push(Copied {
                    input,
                    look: Some(look),
                    value,
                });
            }
            all.push(copied);
        }
        let merges = self.merges(id).into_iter();
        let merges = merges.filter(|merge| cells.common(merge) == Some(*merge));
        let threads = self.doc().tabs.iter().flat_map(|tab| &tab.threads);
        let threads = threads.filter_map(|thread| {
            let (of, there) = self.thread_cells(thread)?;
            let is_here = of == id && !thread.resolved && cells.common(&there) == Some(there);
            is_here.then(|| (within(there, cells), thread.comments.clone()))
        });
        let mut things = self.things(id);
        things.retain(|on| {
            let is_in = |there: Cells| cells.common(&there) == Some(there);
            is_in(on.at) && on.to.is_none_or(is_in)
        });
        Ok(Clip {
            from: Some((id, cells)),
            outside: None,
            merges: merges.map(|merge| within(merge, cells)).collect(),
            rows: all,
            columns: self.looks_of_columns(id, cells),
            lines: self.looks_of_rows(id, cells),
            whole: (false, false),
            kept: None,
            rules: self.rules_on(id, cells),
            choices: self.choices_in(id, cells),
            threads: threads.collect(),
            things,
        })
    }

    /// The same to put in another workbook.
    pub fn copy_outside(&self, id: Id, cells: Cells) -> Result<Clip> {
        let mut clip = self.copy(id, cells)?;
        let (_, cells) = clip.from.take().expect("it is from here");
        let words = Words::new(self.doc());
        for (row, copied) in (cells.row..).zip(&mut clip.rows) {
            for (column, copied) in (cells.column..).zip(copied) {
                if matches!(copied.input, Input::Formula(_)) {
                    copied.input = self.input_with(&words, id, row, column);
                }
            }
        }
        let section = self.section(id)?;
        let mut names = BTreeMap::new();
        // Its own names win over those of the others.
        let others = self.doc().sections().filter(|other| other.id != id);
        for of in [section].into_iter().chain(others) {
            for (name, formula) in self.names(of.id) {
                let entry = names.entry(name.to_lowercase());
                entry.or_insert((name, of.name.clone(), formula));
            }
        }
        let grid = section.grid();
        let loops = grid.iter().flat_map(|grid| &grid.loops);
        let loops = loops.filter_map(|(item, start)| {
            let common = self.item_cells(*item, section)?.common(&cells)?;
            Some((within(common, cells), *start))
        });
        clip.outside = Some(Outside {
            section: section.name.clone(),
            cells,
            plain: grid.is_some_and(|grid| grid.plain),
            freeze: grid.and_then(|grid| grid.freeze),
            paper: grid.map(|grid| grid.paper.clone()).unwrap_or_default(),
            sections: self.doc().sections().map(|s| s.name.clone()).collect(),
            names,
            loops: loops.collect(),
        });
        Ok(clip)
    }

    fn looks_of_columns(&self, id: Id, cells: Cells) -> Vec<LineLook> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        let cols = &self.worksheet(id).cols;
        let of_table = |column: &Column| LineLook {
            size: column.look.number(Attribute::Width),
            hidden: column.look.get(Attribute::Hidden) == Some("yes"),
            ..LineLook::default()
        };
        (cells.column..=cells.last_column)
            .map(|column| {
                if section.grid().is_none() {
                    let there = section.columns().get(column as usize - 1);
                    return there.map(of_table).unwrap_or_default();
                }
                let col = cols
                    .iter()
                    .find(|col| (col.min..=col.max).contains(&(column as i32)));
                col.map_or_else(LineLook::default, |col| LineLook {
                    size: col.custom_width.then_some(col.width * COLUMN_WIDTH_FACTOR),
                    hidden: col.hidden,
                    outline: col.outline,
                })
            })
            .collect()
    }

    fn looks_of_rows(&self, id: Id, cells: Cells) -> Vec<LineLook> {
        let mut lines = vec![LineLook::default(); (cells.last_row - cells.row + 1) as usize];
        for row in &self.worksheet(id).rows {
            if let Some(line) = (row.r as u32).checked_sub(cells.row)
                && let Some(line) = lines.get_mut(line as usize)
            {
                *line = LineLook {
                    size: row.custom_height.then_some(row.height * ROW_HEIGHT_FACTOR),
                    hidden: row.hidden,
                    outline: row.outline,
                };
            }
        }
        lines
    }

    /// The lists to choose from in some cells of a grid, by their places in them.
    fn choices_in(&self, id: Id, cells: Cells) -> Vec<(Cells, String)> {
        let Ok(section) = self.section(id) else {
            return Vec::new();
        };
        let choices = section.grid().into_iter().flat_map(|grid| &grid.choices);
        choices
            .filter_map(|(item, choice)| {
                let common = self.item_cells(*item, section)?.common(&cells)?;
                Some((within(common, cells), choice.clone()))
            })
            .collect()
    }

    /// Whether nothing is in these rows or in these columns.
    fn is_blank(&self, id: Id, cells: Cells) -> bool {
        let is_there = |row: i32, column: i32, cell: &Cell| {
            !matches!(cell, Cell::EmptyCell { .. })
                && ((cells.row..=cells.last_row).contains(&(row as u32))
                    || (cells.column..=cells.last_column).contains(&(column as u32)))
        };
        let mut all = self.worksheet(id).sheet_data.cells();
        !all.any(|(row, column, cell)| is_there(row, column, &cell))
    }

    /// Gives records of a table the look of a cell. Only the marks of the words can be of some of
    /// them, and what the column holds stays.
    fn paint_records(&mut self, id: Id, column: u32, cells: Cells, from: &Look) -> Result<()> {
        use Attribute::*;
        let (rows, columns) = self.section(id)?.size();
        let area = Area::Cells(Cells {
            column,
            last_column: column,
            ..cells
        });
        let area = match area.within(rows, columns) {
            Some(_) => area,
            // Where the next record comes.
            None => Area::Columns {
                first: column,
                last: column,
            },
        };
        let said = |attributes: &[Attribute]| {
            let mut look = Look::default();
            for attribute in attributes {
                let value = from.get(*attribute).unwrap_or(attribute.default());
                look.set(*attribute, value);
            }
            look
        };
        let mut look = said(&[Font, Size, Color, Fill, Align, Vertical, Turn, Indent, Wrap]);
        let kind = match (from.kind(), from.get(Format)) {
            (format::Kind::Text, Some(format)) => format::Kind::of_format(format),
            (kind, _) => kind,
        };
        let there = self.look(id, 1, column).kind();
        if kind.is_number() && there.is_number() && kind.is_date() == there.is_date() {
            look.set_kind(kind);
            look.set(Format, from.get(Format).unwrap_or(Format.default()));
        }
        self.set_look(id, area, &look)?;
        self.set_look(id, area, &said(&[Bold, Italic, Underline, Strike]))
    }

    /// Puts cells in a place, as many times as they fit in the ones selected.
    pub fn paste(&mut self, id: Id, to: Cells, clip: &Clip, how: Paste) -> Result<Pasted> {
        let what = how.what;
        if what == What::Links && clip.from.is_none() {
            return Err("only cells of this folio can be shown somewhere else".into());
        }
        let turned;
        let clip = if how.turned {
            turned = turn(clip);
            &turned
        } else {
            clip
        };
        let height = clip.rows.len() as u32;
        let width = clip.rows.iter().map(Vec::len).max().unwrap_or(0) as u32;
        if height == 0 || width == 0 {
            return Err("there is nothing to paste".into());
        }
        let times = |space: u32, size: u32| {
            if space.is_multiple_of(size) {
                space / size
            } else {
                1
            }
        };
        let down = times(to.last_row - to.row + 1, height);
        let across = times(to.last_column - to.column + 1, width);
        let end = Cells {
            row: to.row,
            column: to.column,
            last_row: to.row + down * height - 1,
            last_column: to.column + across * width - 1,
        };
        let mut pasted = Pasted {
            cells: end,
            values: 0,
            missing: BTreeSet::new(),
        };
        let is_grid = self.section(id)?.grid().is_some();
        self.check_locks(id, end)?;
        // Cells of another workbook bring their columns and rows with them where there is room.
        let has_room = (clip.outside.is_some() || clip.whole == (true, true))
            && is_grid
            && what.is_all()
            && how.math.is_none()
            && height > 1
            && width > 1
            && self.is_blank(id, end);
        let is_first = has_room && !self.worksheet(id).sheet_data.cells().any(|_| true);
        if is_grid {
            self.grow(id, end.last_row, end.last_column)?;
            if what.is_all() && how.math.is_none() {
                self.unmerge(id, end)?;
            }
        }

        // What they say.
        let place = |row: u32, column: u32| ((row - to.row) % height, (column - to.column) % width);
        if what.has_content() {
            let reader = Reader {
                book: self,
                words: Words::new(self.doc()),
                id,
                clip,
                turned: how.turned,
                names: BTreeSet::new(),
            };
            let (inputs, names) = reader.inputs(end, &place, how, &mut pasted)?;
            for (name, formula) in names {
                self.set_name(id, &name, &formula)?;
            }
            for (row, column, input) in inputs {
                let (down, right) = place(row, column);
                let copied = &clip.rows[down as usize][right as usize];
                let marks = copied.look.as_ref().map(Look::marks);
                let marks = marks.filter(|_| !is_grid && what.has_looks());
                match marks {
                    Some(marks) => self.set_typed(id, row, column, (input, marks))?,
                    None => self.set_input(id, row, column, input)?,
                }
            }
        }

        // How they look.
        if is_grid && (what.has_looks() || what.has_formats()) {
            let sheet = self.sheet(id) as usize;
            for (row, column) in end.iter() {
                let (down, right) = place(row, column);
                let Some(copied) = clip.rows[down as usize].get(right as usize) else {
                    continue;
                };
                let Some(look) = &copied.look else { continue };
                if how.skips_empty && copied.value == Input::Empty {
                    continue;
                }
                let mut look = tidy(look);
                // A copy of a locked cell is free.
                look.remove(Attribute::Lock);
                if what.has_formats() || what == What::AllButBorders {
                    let now = self.worksheet(id).get_style(row as i32, column as i32);
                    let mut now = self.look_at(now);
                    if what.has_formats() {
                        match look.get(Attribute::Format) {
                            Some(format) => now.set(Attribute::Format, format),
                            None => _ = now.remove(Attribute::Format),
                        }
                        look = now;
                    } else {
                        for side in BORDERS {
                            match now.get(side) {
                                Some(line) => look.set(side, line),
                                None => _ = look.remove(side),
                            }
                        }
                    }
                }
                let style = self.style_index(&look);
                self.make_cell(sheet, row as i32, column as i32);
                let data = &mut self.model.workbook.worksheets[sheet].sheet_data;
                if let Some(cell) = data.cell_mut(row as i32, column as i32) {
                    cell.set_style(style);
                }
                if what.is_all() {
                    let link = copied.look.as_ref().and_then(|l| l.get(Attribute::Link));
                    self.put_link(id, row, column, link);
                }
            }
            if what.has_looks() {
                self.paste_rules_of(clip, id, end, what)?;
            }
        }
        if !is_grid && what == What::Looks {
            for column in end.column..=end.last_column {
                let (_, right) = place(to.row, column);
                let copied = clip.rows[0].get(right as usize);
                if let Some(look) = copied.and_then(|copied| copied.look.as_ref()) {
                    self.paint_records(id, column, end, look)?;
                }
            }
        }
        // What is about them, for each time that they are there.
        let places = (0..down).flat_map(|d| (0..across).map(move |a| (d * height, a * width)));
        let places: Vec<(u32, u32)> = places
            .map(|(down, right)| (to.row + down, to.column + right))
            .collect();
        let there = |cells: Cells, (row, column): (u32, u32)| Cells {
            row: cells.row + row - 1,
            column: cells.column + column - 1,
            last_row: cells.last_row + row - 1,
            last_column: cells.last_column + column - 1,
        };
        if is_grid && what.is_all() && how.math.is_none() {
            for at in &places {
                for merge in &clip.merges {
                    self.merge(id, there(*merge, *at))?;
                }
            }
        }
        if is_grid && how.math.is_none() && (what.is_all() || what == What::Choices) {
            if !self.choices_in(id, end).is_empty() {
                self.set_choice(id, Area::Cells(end), None)?;
            }
            for at in &places {
                for (cells, choice) in self.choices_for(clip, id, *at) {
                    self.set_choice(id, Area::Cells(there(cells, *at)), Some(&choice))?;
                }
            }
        }
        if how.math.is_none() && (what.is_all() || what == What::Comments) {
            for at in &places {
                for (cells, comments) in &clip.threads {
                    self.paste_comments(id, there(*cells, *at), comments)?;
                }
            }
        }
        if is_grid && what.is_all() && how.math.is_none() && !how.turned {
            for at in &places {
                self.paste_things(clip, id, *at, &mut pasted)?;
            }
            if let Some(outside) = &clip.outside {
                for at in &places {
                    for (cells, start) in &outside.loops {
                        self.put_loop(id, there(*cells, *at), Some(*start))?;
                    }
                }
                if is_first && clip.whole == (true, true) {
                    self.set_plain(id, outside.plain)?;
                    self.set_freeze(id, outside.freeze)?;
                    self.set_paper(id, outside.paper.clone())?;
                }
            }
        }
        if !how.turned {
            let is_width = matches!(what, What::Widths | What::AllAndWidths);
            let is_all = what.is_all() && how.math.is_none();
            // Whole columns are as wide wherever they go, and a whole sheet at its beginning.
            let brings = |these: bool, others: bool| {
                let is_first = (to.row, to.column) == (1, 1);
                is_grid && is_all && (has_room || these && (!others || is_first))
            };
            let (columns, rows) = clip.whole;
            let whole = brings(columns, rows);
            if whole || is_width {
                self.paste_columns(id, end, &clip.columns, whole)?;
            }
            if brings(rows, columns) {
                self.paste_rows(id, end, &clip.lines);
            }
        }
        Ok(pasted)
    }

    fn paste_columns(&mut self, id: Id, to: Cells, lines: &[LineLook], whole: bool) -> Result<()> {
        for (column, line) in (to.column..=to.last_column).zip(lines.iter().cycle()) {
            if !whole {
                self.set_width(id, column, column, line.size)?;
                continue;
            }
            self.set_col(self.sheet(id) as usize, column as i32, |col| {
                col.custom_width = line.size.is_some();
                col.width = line.size.unwrap_or(DEFAULT_COLUMN_WIDTH) / COLUMN_WIDTH_FACTOR;
                (col.hidden, col.outline) = (line.hidden, line.outline);
            });
        }
        Ok(())
    }

    fn paste_rows(&mut self, id: Id, to: Cells, lines: &[LineLook]) {
        let sheet = self.sheet(id) as usize;
        for (row, line) in (to.row..=to.last_row).zip(lines.iter().cycle()) {
            self.set_row(sheet, row as i32, |row| {
                row.custom_height = line.size.is_some();
                row.height = line.size.unwrap_or(DEFAULT_ROW_HEIGHT) / ROW_HEIGHT_FACTOR;
                (row.hidden, row.outline) = (line.hidden, line.outline);
            });
        }
    }

    fn paste_comments(&mut self, id: Id, cells: Cells, comments: &[Comment]) -> Result<()> {
        let mut thread = None;
        for comment in comments {
            let mut comment = comment.clone();
            comment.id = comment_id().map_err(|error| error.to_string())?;
            match &thread {
                None => thread = Some(self.add_thread(About::Cells(id, cells), comment)?),
                Some(thread) => self.reply(thread, comment)?,
            }
        }
        Ok(())
    }

    /// The looks that depend on a value come in the place of those that are there.
    fn paste_rules_of(&mut self, clip: &Clip, id: Id, to: Cells, what: What) -> Result<()> {
        let (source, rules) = match (&clip.outside, clip.from) {
            (Some(outside), _) => {
                let reader = self.reading(clip, id);
                let along = Shift {
                    from: (outside.cells.row, outside.cells.column),
                    to: (outside.cells.row, outside.cells.column),
                    turned: false,
                    along: Some((outside.cells, (to.row, to.column), true)),
                    is_fixed: false,
                };
                let rules = clip.rules.iter().filter_map(|(cells, rule)| {
                    let mut rule = rule.clone();
                    if let Some(when) = &rule.when {
                        rule.when = Some(reader.read(when, &outside.section, &along, 0).ok()?);
                    }
                    Some((*cells, rule))
                });
                (outside.cells, rules.collect())
            }
            (None, Some((_, cells))) => (cells, clip.rules.clone()),
            (None, None) => return Ok(()),
        };
        if clip.source() == Some((id, to)) {
            return Ok(());
        }
        // Where they are the same already, their areas stay as they are written.
        let mut now = self.rules_on(id, to);
        now.retain(|(there, _)| there.common(&to) == Some(to));
        let is_same = now.len() == self.rules_on(id, to).len()
            && now.len() == rules.len()
            && now.iter().zip(&rules).all(|((at, now), (was, rule))| {
                let first = |cells: Cells| Cells::cell(cells.row, cells.column);
                let to = first(to);
                let source = first(source);
                now.look == rule.look
                    && was.common(&source).is_some()
                    && match (&now.when, &rule.when) {
                        (Some(now), Some(when)) => {
                            crate::formula_at(now, first(*at), to)
                                == crate::formula_at(when, first(*was), to)
                        }
                        _ => false,
                    }
            });
        if is_same {
            return Ok(());
        }
        if what != What::AllAndRules {
            self.clear_rules(id, to)?;
        }
        if rules.is_empty() {
            return Ok(());
        }
        self.paste_rules(&rules, source, (id, to))
    }

    fn reading<'a>(&'a self, clip: &'a Clip, id: Id) -> Reader<'a> {
        Reader {
            book: self,
            words: Words::new(self.doc()),
            id,
            clip,
            turned: false,
            names: BTreeSet::new(),
        }
    }

    /// The lists of a clip as they are written in a grid.
    fn choices_for(&self, clip: &Clip, id: Id, to: (u32, u32)) -> Vec<(Cells, String)> {
        if clip.choices.is_empty() {
            return Vec::new();
        }
        let reader = self.reading(clip, id);
        let from = clip.from.filter(|(from, _)| *from != id);
        let from = from.and_then(|(from, _)| self.section(from).ok());
        let choices = clip.choices.iter();
        choices
            .filter_map(|(cells, choice)| {
                let Some(formula) = choice.trim().strip_prefix('=') else {
                    return Some((*cells, choice.clone()));
                };
                if let Some(outside) = &clip.outside {
                    let along = Shift::fixed(outside.cells, to);
                    let read = reader.read(formula, &outside.section, &along, 0).ok()?;
                    return Some((*cells, format!("={read}")));
                }
                let written = match from {
                    Some(from) => on_section(formula, &from.name),
                    None => formula.to_owned(),
                };
                Some((*cells, format!("={written}")))
            })
            .collect()
    }

    /// Charts, texts and pictures that lie on the cells.
    fn paste_things(
        &mut self,
        clip: &Clip,
        id: Id,
        to: (u32, u32),
        pasted: &mut Pasted,
    ) -> Result<()> {
        let Some(first) = clip.outside.as_ref().map(|outside| outside.cells) else {
            let Some((_, cells)) = clip.from else {
                return Ok(());
            };
            for on in &clip.things {
                let thing = moved(on, (cells.row, cells.column), to);
                self.add_thing(id, thing)?;
            }
            return Ok(());
        };
        let outside = clip.outside.as_ref().expect("it is from outside");
        let name = self.section(id)?.name.clone();
        for on in &clip.things {
            let thing = moved(on, (first.row, first.column), to);
            let shift = Shift::fixed(first, to);
            let reader = self.reading(clip, id);
            let mut lost = None;
            let thing = respelled(thing, |_, place| {
                match reader.place(place, outside, &shift) {
                    Ok(place) => Some(on_section(&place, &name)),
                    Err(section) => {
                        lost = Some(section);
                        None
                    }
                }
            });
            match lost {
                Some(section) => _ = pasted.missing.insert(section),
                None => _ = self.add_thing(id, thing)?,
            }
        }
        Ok(())
    }

    /// The sheets that some need to work out their formulas, and themselves, by their places.
    pub fn sheets_for(&self, sections: &BTreeSet<String>) -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        let mut open: Vec<&Section> = sections
            .iter()
            .filter_map(|name| self.doc().named(name))
            .collect();
        let of_names: BTreeMap<String, Id> = self
            .doc()
            .sections()
            .flat_map(|section| {
                let names = self.names(section.id).into_iter();
                names.map(|(name, _)| (name.to_lowercase(), section.id))
            })
            .collect();
        while let Some(section) = open.pop() {
            let Some((tab, _)) = self.doc().place(section.id) else {
                continue;
            };
            if !found.insert(tab) {
                continue;
            }
            for section in self.doc().tabs[tab].sections() {
                let formulas = self.formulas(section.id).into_iter();
                let formulas = formulas.map(|(_, _, formula)| formula);
                let names = self.names(section.id).into_iter().map(|(_, text)| text);
                for formula in formulas.chain(names) {
                    for piece in pieces(&formula) {
                        let other = match piece {
                            Piece::Reference {
                                sheet: Some(sheet), ..
                            }
                            | Piece::NameOf(sheet, _)
                            | Piece::Column {
                                table: Some(sheet), ..
                            } => self.doc().named(&unquote(sheet)),
                            Piece::Name(name) => {
                                let id = of_names.get(&name.to_lowercase());
                                id.and_then(|id| self.doc().section(*id))
                            }
                            _ => None,
                        };
                        open.extend(other);
                    }
                }
            }
        }
        found
    }
}

/// Cells by their place in others.
fn within(cells: Cells, first: Cells) -> Cells {
    Cells {
        row: cells.row - first.row + 1,
        column: cells.column - first.column + 1,
        last_row: cells.last_row - first.row + 1,
        last_column: cells.last_column - first.column + 1,
    }
}

/// A formula of a section as it is written in another one.
fn on_section(formula: &str, section: &str) -> String {
    let pieces = pieces(formula).into_iter().map(|piece| match piece {
        Piece::Reference { sheet: None, cells } => format!("{}!{cells}", quote(section)),
        piece => piece.to_string(),
    });
    pieces.collect()
}

fn moved(on: &OnCells, from: (u32, u32), to: (u32, u32)) -> Thing {
    let there = |cells: Cells| Cells {
        row: cells.row - from.0 + to.0,
        column: cells.column - from.1 + to.1,
        last_row: cells.last_row - from.0 + to.0,
        last_column: cells.last_column - from.1 + to.1,
    };
    let mut thing = on.thing.clone();
    if place(&thing).is_some() {
        set_place(&mut thing, there(on.at), on.to.map(there));
    }
    thing
}

fn turn(clip: &Clip) -> Clip {
    let width = clip.rows.iter().map(Vec::len).max().unwrap_or(0);
    let cell = |row: &Vec<Copied>, column: usize| row.get(column).cloned().unwrap_or_default();
    let rows = (0..width).map(|column| clip.rows.iter().map(|row| cell(row, column)).collect());
    let turned = |cells: &Cells| Cells {
        row: cells.column,
        column: cells.row,
        last_row: cells.last_column,
        last_column: cells.last_row,
    };
    let choices = clip.choices.iter();
    let threads = clip.threads.iter();
    Clip {
        from: clip.from,
        outside: clip.outside.clone(),
        kept: clip.kept.clone(),
        merges: clip.merges.iter().map(turned).collect(),
        rows: rows.collect(),
        choices: choices
            .map(|(at, list)| (turned(at), list.clone()))
            .collect(),
        threads: threads.map(|(at, all)| (turned(at), all.clone())).collect(),
        ..Clip::default()
    }
}

/// How the references of a formula change with its place.
struct Shift {
    from: (u32, u32),
    to: (u32, u32),
    turned: bool,
    /// Cells that came along, their new first cell, and whether only references with a `$`
    /// go along with them here.
    along: Option<(Cells, (u32, u32), bool)>,
    /// All references are about their cells, wherever the formula is.
    is_fixed: bool,
}

impl Shift {
    fn fixed(cells: Cells, to: (u32, u32)) -> Self {
        Self {
            from: to,
            to,
            turned: false,
            along: Some((cells, to, false)),
            is_fixed: true,
        }
    }

    /// Whether all of it came along.
    fn brings(&self, reference: &str) -> bool {
        let Some((corners, (cells, _, _))) = corners(reference).zip(self.along) else {
            return false;
        };
        corners.iter().all(|(row, column)| {
            row.is_none_or(|(row, _)| (cells.row..=cells.last_row).contains(&row))
                && column.is_none_or(|(at, _)| (cells.column..=cells.last_column).contains(&at))
        })
    }

    /// None if it is about no cell any more.
    fn reference(&self, reference: &str) -> Option<String> {
        let mut corners = corners(reference)?;
        let along = self.along.filter(|_| self.brings(reference));
        let further = |line: u32, from: u32, to: u32, most: u32| {
            let line = i64::from(line) + i64::from(to) - i64::from(from);
            u32::try_from(line)
                .ok()
                .filter(|line| (1..=most).contains(line))
        };
        for (row, column) in &mut corners {
            let is_fixed = |line: &Option<(u32, bool)>| line.is_some_and(|(_, fixed)| fixed);
            let fixed = (
                self.is_fixed || is_fixed(row),
                self.is_fixed || is_fixed(column),
            );
            let (from, to) = match along {
                Some((cells, to, only_fixed)) => {
                    if only_fixed && !fixed.0 && !fixed.1 {
                        continue;
                    }
                    ((cells.row, cells.column), to)
                }
                None => (self.from, self.to),
            };
            let stays = |fixed: bool| {
                fixed && along.is_none() || !fixed && along.is_some_and(|(_, _, only)| only)
            };
            if self.turned && (along.is_some() || !self.is_fixed) {
                // A row that is as far below becomes a column that is as far to the right. A
                // reference to a certain row or column stays, because it is about these cells.
                if stays(fixed.0) || stays(fixed.1) {
                    continue;
                }
                let new_column = match *row {
                    Some((line, fixed)) => Some((further(line, from.0, to.1, MAX_COLUMNS)?, fixed)),
                    None => None,
                };
                let new_row = match *column {
                    Some((line, fixed)) => Some((further(line, from.1, to.0, MAX_ROWS)?, fixed)),
                    None => None,
                };
                (*row, *column) = (new_row, new_column);
                continue;
            }
            if let Some((line, _)) = row.as_mut().filter(|_| !stays(fixed.0)) {
                *line = further(*line, from.0, to.0, MAX_ROWS)?;
            }
            if let Some((line, _)) = column.as_mut().filter(|_| !stays(fixed.1)) {
                *line = further(*line, from.1, to.1, MAX_COLUMNS)?;
            }
        }
        with_lines(&corners, |_, (line, _), _| Some(line))
    }
}

/// Reads what is in a clip for its new place.
struct Reader<'a> {
    book: &'a Book,
    words: Words,
    id: Id,
    clip: &'a Clip,
    turned: bool,
    /// Those of the other workbook that come along, because their cells do.
    names: BTreeSet<String>,
}

type Inputs = (Vec<(u32, u32, Input)>, Vec<(String, String)>);

impl Reader<'_> {
    /// What goes in each cell, and the names that come with it.
    fn inputs(
        mut self,
        to: Cells,
        place: &impl Fn(u32, u32) -> (u32, u32),
        how: Paste,
        pasted: &mut Pasted,
    ) -> Result<Inputs> {
        let is_grid = self.book.section(self.id)?.grid().is_some();
        let calculated: BTreeSet<u32> = (to.column..=to.last_column)
            .filter(|column| {
                let column = self.book.column_at(self.id, *column);
                !is_grid && column.is_ok_and(Column::is_calculated)
            })
            .collect();
        let mut inputs = Vec::new();
        // What a formula that has only its value now showed in the cells after it.
        let mut shown = BTreeMap::new();
        for (row, column) in to.iter() {
            let (down, right) = place(row, column);
            if let Some(value) = shown.remove(&(row, column)) {
                inputs.push((row, column, value));
                continue;
            }
            let Some(copied) = self.clip.rows[down as usize].get(right as usize) else {
                continue;
            };
            let is_empty = copied.value == Input::Empty && copied.input == Input::Empty;
            if calculated.contains(&column)
                || is_empty && (how.skips_empty || how.math.is_some() || how.what == What::Links)
            {
                continue;
            }
            let source = self.source(down, right);
            let mut input = match &copied.input {
                _ if how.what == What::Links => Input::Formula(self.link(source)?),
                Input::Formula(formula) if how.what.has_formulas() && is_grid => {
                    let first = (row - down, column - right);
                    match self.formula(formula, source, (row, column), first) {
                        Ok(formula) => Input::Formula(formula),
                        Err(section) => {
                            pasted.values += 1;
                            pasted.missing.insert(section);
                            for (d, r, value) in self.filled(down, right) {
                                shown.insert((row + d - down, column + r - right), value);
                            }
                            copied.value.clone()
                        }
                    }
                }
                Input::Formula(_) => copied.value.clone(),
                Input::Marked(_) | Input::Empty if !how.what.has_formulas() => copied.value.clone(),
                input => input.clone(),
            };
            if let Some(math) = how.math {
                let now = self.book.input_with(&self.words, self.id, row, column);
                let Some(result) = calculated_with(math, &now, &input, is_grid) else {
                    continue;
                };
                input = result;
            }
            // The look that comes with it says the format.
            if let Input::Number(number, _) = input
                && copied.look.is_some()
                && (how.what.has_looks() || how.what.has_formats())
                && is_grid
            {
                input = Input::Number(number, None);
            }
            inputs.push((row, column, input));
        }
        // A whole sheet brings all of its names, for the others that come after it.
        if let Some(outside) = &self.clip.outside
            && self.clip.whole == (true, true)
            && how.what.is_all()
        {
            let shift = Shift::fixed(outside.cells, (to.row, to.column));
            let mut names = outside.names.keys().cloned().collect::<Vec<_>>();
            names.retain(|name| {
                self.words.name(name, self.id).is_none() && self.comes_along(name, &shift)
            });
            self.names.extend(names);
        }
        let names = std::mem::take(&mut self.names).into_iter();
        let names = names.filter_map(|name| {
            let outside = self.clip.outside.as_ref()?;
            let (name, section, formula) = outside.names.get(&name)?;
            let shift = Shift {
                turned: self.turned,
                ..Shift::fixed(outside.cells, (to.row, to.column))
            };
            let formula = self.read(formula, section, &shift, 0).ok()?;
            Some((name.clone(), formula))
        });
        let names = names.collect();
        Ok((inputs, names))
    }

    /// The cells of the clip that the formula in one fills, but for its own.
    fn filled(&self, down: u32, right: u32) -> Vec<(u32, u32, Input)> {
        let value = |down: u32, right: u32| {
            let copied = self.clip.rows.get(down as usize)?.get(right as usize)?;
            let is_filled = copied.input == Input::Empty && copied.value != Input::Empty;
            is_filled.then(|| copied.value.clone())
        };
        let height = (1..)
            .take_while(|d| value(down + d, right).is_some())
            .count() as u32;
        let width = (1..)
            .take_while(|r| value(down, right + r).is_some())
            .count() as u32;
        let cells =
            (down..=down + height).flat_map(|d| (right..=right + width).map(move |r| (d, r)));
        let cells = cells.filter(|at| *at != (down, right));
        cells
            .filter_map(|(d, r)| Some((d, r, value(d, r)?)))
            .collect()
    }

    /// Where a cell of the clip was.
    fn source(&self, down: u32, right: u32) -> (u32, u32) {
        let (down, right) = match self.turned {
            true => (right, down),
            false => (down, right),
        };
        let (down, right) = match &self.clip.kept {
            Some((rows, columns)) => (rows[down as usize], columns[right as usize]),
            None => (down, right),
        };
        let outside = self.clip.outside.as_ref().map(|outside| outside.cells);
        let cells = outside.or(self.clip.from.map(|(_, cells)| cells));
        cells.map_or((1, 1), |cells| (cells.row + down, cells.column + right))
    }

    fn link(&self, (row, column): (u32, u32)) -> Result<String> {
        let (from, cells) = self.clip.from.ok_or("it is from another workbook")?;
        let section = self.book.section(from)?;
        if section.grid().is_none() {
            return Err("only cells of a grid can be shown somewhere else".into());
        }
        let cell = match cells.is_single() {
            true => format!("${}${row}", format::column_name(column)),
            false => cell_name(row, column),
        };
        Ok(match from == self.id {
            true => cell,
            false => format!("{}!{cell}", quote(&section.name)),
        })
    }

    /// The formula of a cell in its new place, or the section that it reads and is not here.
    fn formula(
        &mut self,
        formula: &str,
        source: (u32, u32),
        to: (u32, u32),
        first: (u32, u32),
    ) -> std::result::Result<String, String> {
        if let Some(outside) = &self.clip.outside {
            let shift = Shift {
                from: source,
                to,
                turned: self.turned,
                along: Some((outside.cells, first, false)),
                is_fixed: false,
            };
            let read = self.read(formula, &outside.section, &shift, 0);
            if read.is_ok() {
                let used: Vec<String> = self.names_along(formula, &shift).collect();
                self.names.extend(used);
            }
            return read;
        }
        let shift = Shift {
            from: source,
            to,
            turned: self.turned,
            along: None,
            is_fixed: false,
        };
        let moved = pieces(formula).into_iter().map(|piece| match piece {
            Piece::Reference { sheet, cells } => {
                let cells = shift.reference(cells);
                let cells = cells.unwrap_or_else(|| "#REF!".into());
                match sheet {
                    Some(sheet) => format!("{sheet}!{cells}"),
                    None => cells,
                }
            }
            piece => piece.to_string(),
        });
        let moved: String = moved.collect();
        Ok(self.words.external(&moved, At::Cell(self.id)))
    }

    /// Whether a name of the other workbook is about cells that came along.
    fn comes_along(&self, name: &str, shift: &Shift) -> bool {
        let Some(outside) = &self.clip.outside else {
            return false;
        };
        let Some((_, section, formula)) = outside.names.get(&name.to_lowercase()) else {
            return false;
        };
        let is_own = |sheet: Option<&str>| {
            let of = sheet.map_or_else(|| section.clone(), unquote);
            of.eq_ignore_ascii_case(&outside.section)
        };
        pieces(formula).iter().all(|piece| match piece {
            Piece::Reference { sheet, cells } => is_own(*sheet) && shift.brings(cells),
            Piece::Other(_) | Piece::Function(_) => true,
            _ => false,
        })
    }

    fn names_along(&self, formula: &str, shift: &Shift) -> impl Iterator<Item = String> {
        let pieces = pieces(formula).into_iter();
        let names = pieces.filter_map(|piece| match piece {
            Piece::Name(name) => Some(name.to_lowercase()),
            _ => None,
        });
        let used = names.filter(|name| {
            self.words.name(name, self.id).is_none() && self.comes_along(name, shift)
        });
        used.collect::<Vec<_>>().into_iter()
    }

    /// A formula of the other workbook, whose references without a sheet are about a section, or
    /// what it reads that is not here.
    fn read(
        &self,
        formula: &str,
        own: &str,
        shift: &Shift,
        depth: usize,
    ) -> std::result::Result<String, String> {
        let Some(outside) = &self.clip.outside else {
            return Ok(formula.to_owned());
        };
        let here = |section: &str| self.book.doc().named(section).is_some();
        let mut text = String::with_capacity(formula.len());
        for piece in pieces(formula) {
            match piece {
                Piece::Reference { sheet, cells } => {
                    let of = sheet.map_or_else(|| own.to_owned(), unquote);
                    if of.eq_ignore_ascii_case(&outside.section) {
                        let cells = shift.reference(cells);
                        text += cells.as_deref().unwrap_or("#REF!");
                    } else if here(&of) {
                        text += &format!("{}!{cells}", quote(&of));
                    } else {
                        return Err(of);
                    }
                }
                Piece::Name(name) | Piece::NameOf(_, name) => {
                    let known = outside.names.get(&name.to_lowercase());
                    let is_here = self.words.name(name, self.id).is_some();
                    let Some((_, section, formula)) = known.filter(|_| !is_here) else {
                        text += name;
                        continue;
                    };
                    if self.comes_along(name, shift) {
                        text += name;
                        continue;
                    }
                    if depth > 8 {
                        return Err(section.clone());
                    }
                    let shift = Shift {
                        is_fixed: true,
                        along: shift.along.map(|(cells, to, _)| (cells, to, false)),
                        ..*shift
                    };
                    let read = self.read(formula, section, &shift, depth + 1)?;
                    // The name stays about its cells wherever the formula goes from here.
                    let read = crate::words::fixed(&read);
                    text += &match pieces(&read).len() {
                        1 => read,
                        _ => format!("({read})"),
                    };
                }
                Piece::Column {
                    table: Some(table), ..
                } if !here(&unquote(table)) => return Err(unquote(table)),
                piece => text += &piece.to_string(),
            }
        }
        Ok(text)
    }

    /// What a thing shows, in its new place. It is only there if all of its cells are.
    fn place(
        &self,
        place: &str,
        outside: &Outside,
        shift: &Shift,
    ) -> std::result::Result<String, String> {
        for piece in pieces(place) {
            match piece {
                Piece::Reference { sheet, cells }
                    if sheet.is_none_or(|sheet| {
                        unquote(sheet).eq_ignore_ascii_case(&outside.section)
                    }) && !shift.brings(cells) =>
                {
                    return Err(outside.section.clone());
                }
                Piece::Name(name)
                    if self.book.doc().named(name).is_none()
                        && outside
                            .sections
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(name)) =>
                {
                    return Err(name.to_owned());
                }
                _ => {}
            }
        }
        self.read(place, &outside.section, shift, 0)
    }
}

/// The number that is there with the one that comes, or none if one of them is not a number.
fn calculated_with(math: Math, now: &Input, new: &Input, is_grid: bool) -> Option<Input> {
    let number = |input: &Input| match input {
        Input::Empty => Some(0.),
        Input::Number(number, _) => Some(*number),
        _ => None,
    };
    if let (Some(a), Some(b)) = (number(now), number(new)) {
        let result = match math {
            Math::Add => a + b,
            Math::Subtract => a - b,
            Math::Multiply => a * b,
            Math::Divide if b == 0. => return Some(Input::Formula(format!("{a}/{b}"))),
            Math::Divide => a / b,
        };
        let format = match now {
            Input::Number(_, format) => format.clone(),
            _ => None,
        };
        return Some(Input::Number(result, format));
    }
    let part = |input: &Input| match input {
        Input::Formula(formula) => Some(format!("({formula})")),
        input => number(input).map(|n| match n < 0. {
            true => format!("({n})"),
            false => n.to_string(),
        }),
    };
    let sign = match math {
        Math::Add => '+',
        Math::Subtract => '-',
        Math::Multiply => '*',
        Math::Divide => '/',
    };
    let formula = format!("{}{sign}{}", part(now)?, part(new)?);
    is_grid.then_some(Input::Formula(formula))
}
