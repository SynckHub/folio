//! Everything that changes a workbook. Each function does one thing, within a
//! step that [`Book::change`] makes whole or takes back.

use std::collections::{BTreeMap, HashMap, HashSet};

use ironcalc_base::{
    COLUMN_WIDTH_FACTOR, DEFAULT_COLUMN_WIDTH, DEFAULT_ROW_HEIGHT, ROW_HEIGHT_FACTOR,
    expressions::types::{Area as EngineArea, CellReferenceIndex},
    types::{ArrayKind, Cell, Col, MergedCell, Outline, Row, StoredFormula},
};
use sheet_format::{
    self as format, Area, Attribute, Cells, Emphasis, Input, Kind as Type, Look, MAX_COLUMNS,
    MAX_ROWS, ONLY_MARKS, Paper, Section as Written, cell_name, check_name,
};

use crate::{
    answers::rename_in,
    book::{Again, Book, Result, has_words, yes_or_no},
    buttons::rename_buttons,
    change::lines::{LineOp, Lines, Local, steps},
    doc::{Anchor, Block, Column, Grid, Id, Item, Kind, Section, Tab, Table},
    example::Way,
    formula::{Piece, pieces, quote, unquote},
    look::is_locked,
    notes::rename_section_in,
    paste::{Clip, Copied, What},
    rules::{End, deleted, inserted, renamed},
    sql::shows_a_date,
    trace::Place,
    words::{At, Words, area_of, fixed},
};

/// How cells are filled from those beside them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filling {
    /// Goes on with a series if there is one. A number alone is no series.
    Usual,
    /// Also from a number alone.
    GoOn,
    Copy,
    Looks,
    /// As usual, with the looks that the cells have.
    Contents,
    Series(Series),
}

/// Numbers or dates that go on from a first one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Series {
    pub by: By,
    pub step: f64,
    /// None is past this one.
    pub until: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Add,
    Multiply,
    /// From Monday to Friday.
    Workdays,
    Months,
    Years,
}

impl Series {
    /// The one that is so many steps after the first.
    fn at(&self, first: f64, index: u32) -> Option<f64> {
        let steps = self.step * f64::from(index);
        let next = match self.by {
            By::Add => clean(first + steps),
            By::Multiply => clean(first * self.step.powi(index as i32)),
            By::Workdays => {
                let (mut day, mut left) = (first.floor() as i64, steps.abs().round() as i64);
                while left > 0 {
                    day += if steps < 0. { -1 } else { 1 };
                    left -= i64::from(!matches!(day.rem_euclid(7), 0 | 1));
                }
                day as f64
            }
            By::Months => months_after(first, steps.round() as i32, false)?,
            By::Years => months_after(first, (steps * 12.).round() as i32, false)?,
        };
        let is_past = self.until.is_some_and(|until| match next < first {
            true => next < until,
            false => next > until,
        });
        (next.is_finite() && !is_past).then_some(next)
    }
}

/// Without the noise of adding 0.1 many times.
fn clean(number: f64) -> f64 {
    format!("{number:.12}").parse().unwrap_or(number)
}

/// The same day so many months later, or the last one of a shorter month.
fn months_after(date: f64, months: i32, to_end: bool) -> Option<f64> {
    let (year, month, day) = format::date_of(date.floor() as i64)?;
    let at = year * 12 + month as i32 - 1 + months;
    let (year, month) = (at.div_euclid(12), at.rem_euclid(12) as u32 + 1);
    let end = days_in(year, month);
    let day = if to_end { end } else { day.min(end) };
    Some(format::date_serial(year, month, day)? as f64)
}

/// Where a border goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    All,
    Outside,
    Top,
    Bottom,
    Left,
    Right,
}

impl Book {
    pub(crate) fn grid(&self, id: Id) -> Result<&Grid> {
        self.section(id)?
            .grid()
            .ok_or_else(|| "this works only in a grid".into())
    }

    pub(crate) fn grid_mut(&mut self, id: Id) -> Result<&mut Grid> {
        match self
            .doc_mut()
            .section_mut(id)
            .map(|section| &mut section.kind)
        {
            Some(Kind::Grid(grid)) => Ok(grid),
            _ => Err("this works only in a grid".into()),
        }
    }

    pub(crate) fn table(&self, id: Id) -> Result<&Table> {
        self.section(id)?
            .table()
            .ok_or_else(|| "this works only in a table".into())
    }

    pub(crate) fn table_mut(&mut self, id: Id) -> Result<&mut Table> {
        match self
            .doc_mut()
            .section_mut(id)
            .map(|section| &mut section.kind)
        {
            Some(Kind::Table(table)) => Ok(table),
            _ => Err("this works only in a table".into()),
        }
    }

    /// The part of these cells that a section has.
    pub(crate) fn inside(&self, id: Id, cells: Cells) -> Result<Cells> {
        let (rows, columns) = self.section(id)?.size();
        Area::Cells(cells)
            .within(rows, columns)
            .ok_or_else(|| "there are no such cells here".into())
    }

    // Cells --------------------------------------------------------------------

    /// Refuses to change what is in these cells if one of them is locked.
    pub(crate) fn check_locks(&self, id: Id, cells: Cells) -> Result<()> {
        let fonts = &self.model.workbook.styles.fonts;
        if !fonts.iter().any(|font| is_locked(font.family)) {
            return Ok(());
        }
        let section = self.section(id)?;
        let place = if section.table().is_some() {
            let columns = (1u32..).zip(section.columns());
            let mut locked = columns.filter(|(index, column)| {
                (cells.column..=cells.last_column).contains(index)
                    && column.look.has(Attribute::Lock)
            });
            let locked = locked.next().filter(|_| cells.last_row > 1);
            locked.map(|(_, column)| format!("`{}`", column.name))
        } else {
            let sheet = self.worksheet(id);
            let mut styles = HashMap::new();
            let mut has_lock = |(row, column): &(u32, u32)| {
                let style = sheet.get_style(*row as i32, *column as i32);
                *styles
                    .entry(style)
                    .or_insert_with(|| self.look_at(style).has(Attribute::Lock))
            };
            let inside = self.inside(id, cells).ok();
            let mut locked = inside.iter().flat_map(|cells| cells.iter());
            let locked = locked.find(|cell| has_lock(cell));
            locked.map(|(row, column)| cell_name(row, column))
        };
        match place {
            Some(place) => Err(format!("{place} is locked, so it has to be unlocked first")),
            None => Ok(()),
        }
    }

    /// Puts something in a cell. A grid grows to hold it, and a table gets a new
    /// record when it is written right after the last one.
    pub fn set_input(&mut self, id: Id, row: u32, column: u32, input: Input) -> Result<()> {
        self.check_locks(id, Cells::cell(row, column))?;
        let section = self.section(id)?;
        match &section.kind {
            Kind::Text(_) => Err("it is a text, without cells: change the text itself".into()),
            Kind::Charts(_) => Err("it is charts, without cells: change what they show".into()),
            Kind::Buttons(_) => Err("it is buttons, without cells: change its lines".into()),
            Kind::Report(report) if report.note.is_some() => {
                Err("it is a text that an AI writes, without cells: change its question, or the text itself".into())
            }
            Kind::Report(_) => {
                Err("a report shows an answer; change its question, or what it reads".into())
            }
            Kind::Grid(_) => {
                let shown = self.shown_only(section);
                if let Some(cells) = shown.iter().find(|cells| cells.contains(row, column)) {
                    return Err(format!(
                        "{cells} shows results for other inputs, so nothing is typed in it"
                    ));
                }
                let style = self.worksheet(id).get_style(row as i32, column as i32);
                let answer = match self.kind_of_style(style).0 {
                    Type::YesNo => yes_or_no(&input),
                    _ => None,
                };
                self.grow(id, row, column)?;
                self.put_input(id, row, column, answer.unwrap_or(input))
            }
            Kind::Table(table) => {
                if row == 1 {
                    let Some(name) = input.as_text() else {
                        return Err("the name of a column is text".into());
                    };
                    return self.rename_column(id, column, name);
                }
                let there = table
                    .columns
                    .get(column as usize - 1)
                    .ok_or("the table ends there; add a column first")?;
                if there.is_calculated() {
                    return Err(format!(
                        "`{}` is calculated: it has one formula for all records",
                        there.name
                    ));
                }
                // A code such as 007 is text in a column of text.
                let input = match (&input, there.typed().kind()) {
                    (Input::Number(..) | Input::Boolean(_) | Input::Error(_), Type::Text) => {
                        Input::Text(input.write())
                    }
                    (Input::Text(_), Type::YesNo) => there.typed().read(&input.write()),
                    (Input::Number(_, Some(format)), kind) if kind.is_other(format) => {
                        Input::Text(input.spell())
                    }
                    _ => input,
                };
                let records = table.records;
                if row > records + 1 {
                    if input == Input::Empty {
                        return Ok(());
                    }
                    self.insert_records(id, records + 2, row - records - 1)?;
                }
                self.put_input(id, row, column, input)
            }
        }
    }

    /// Makes a grid have this cell.
    pub fn grow(&mut self, id: Id, row: u32, column: u32) -> Result<()> {
        if row == 0 || column == 0 || row > MAX_ROWS || column > MAX_COLUMNS {
            return Err(format!(
                "a grid has {MAX_ROWS} rows and {MAX_COLUMNS} columns at most"
            ));
        }
        let grid = self.grid(id)?;
        if row > grid.rows || column > grid.columns {
            let grid = self.grid_mut(id)?;
            grid.rows = grid.rows.max(row);
            grid.columns = grid.columns.max(column);
        }
        Ok(())
    }

    /// The size of a grid, which it keeps also while it is empty. What is outside
    /// of it is deleted.
    pub fn resize(&mut self, id: Id, rows: u32, columns: u32) -> Result<()> {
        let (rows, columns) = (rows.max(1), columns.max(1));
        let (now, across) = {
            let grid = self.grid(id)?;
            (grid.rows, grid.columns)
        };
        if rows < now {
            self.take_rows(id, rows + 1, now - rows)?;
        }
        if columns < across {
            self.take_columns(id, columns + 1, across - columns)?;
        }
        self.grow(id, rows, columns)?;
        let grid = self.grid_mut(id)?;
        if rows != now {
            grid.least.0 = rows;
        }
        if columns != across {
            grid.least.1 = columns;
        }
        Ok(())
    }

    /// The rows and columns that someone added in the text of a grid are where
    /// they should be, so there is nothing more to say of them.
    pub fn accept_size(&mut self, id: Id) -> Result<()> {
        self.grid_mut(id)?.added = Default::default();
        Ok(())
    }

    pub(crate) fn put_input(&mut self, id: Id, row: u32, column: u32, input: Input) -> Result<()> {
        let sheet = self.sheet(id);
        let (r, c) = (row as i32, column as i32);
        let is_table = self.section(id)?.table().is_some();
        self.model.clear_for_input(sheet, r, c).map_err(|_| {
            let merge = self.merges(id).into_iter();
            let merge = merge.into_iter().find(|merge| merge.contains(row, column));
            match merge {
                Some(merge) => format!("{} is part of {merge}", cell_name(row, column)),
                None => "these cells are filled by one formula; change it where it starts".into(),
            }
        })?;
        let mut style = self.model.workbook.worksheets[sheet as usize].get_style(r, c);
        if is_table {
            let look = self.table(id)?.columns.get(column as usize - 1);
            let look = look.map(|column| column.look.clone()).unwrap_or_default();
            let marks = self.look_at(style).marks();
            style = self.column_style(&look);
            if input != Input::Empty {
                style = self.style_with_marks(style, marks);
            }
        }
        match &input {
            Input::Empty => {
                let mut look = self.look_at(style);
                if !(look.marks() & ONLY_MARKS).is_none() {
                    look.unmark(ONLY_MARKS);
                    style = self.style_index(&look);
                }
                let data = &mut self.model.workbook.worksheets[sheet as usize].sheet_data;
                data.set_cell(r, c, Cell::EmptyCell { s: style });
            }
            Input::Formula(formula) => {
                let words = Words::new(&self.doc);
                let formula = self.internal(&words, formula, At::Cell(id));
                self.model.put_formula(sheet, r, c, &formula, style)?;
                // Money times two is money.
                if !is_table
                    && self.number_format(style).is_none()
                    && let Some(format) = self.model.implied_format(sheet, r, c)
                {
                    self.set_format(id, row, column, &format, false);
                }
            }
            _ => {
                let cell = self.cell_of(&input, style);
                self.put(sheet, row, column, cell.expect("it is a value"));
                if let Input::Number(_, Some(format)) = &input
                    && !is_table
                    && self.takes_spelled(style, format)
                {
                    self.set_format(id, row, column, format, true);
                }
            }
        }
        Ok(())
    }

    /// `spelled` if it only comes from how a number was written.
    pub(crate) fn set_format(
        &mut self,
        id: Id,
        row: u32,
        column: u32,
        format: &str,
        spelled: bool,
    ) {
        let style = self.worksheet(id).get_style(row as i32, column as i32);
        let mut look = self.look_at(style);
        let kind = Type::of_format(format);
        if spelled {
            look.set_spelled_format(format);
        } else if self.usual().format(kind).as_deref() == Some(format) {
            // It is that of what the cells have that it is calculated from.
            look.set_kind(kind);
        } else {
            look.set(Attribute::Format, format);
        }
        let style = self.style_index(&look);
        let data = &mut self.worksheet_mut(id).sheet_data;
        if let Some(cell) = data.cell_mut(row as i32, column as i32) {
            cell.set_style(style);
        }
    }

    /// Puts one formula in all these cells, whose references move with them.
    pub fn set_all(&mut self, id: Id, cells: Cells, input: Input) -> Result<()> {
        for (row, column) in cells.iter() {
            let input = match &input {
                Input::Formula(formula) if (row, column) != (cells.row, cells.column) => {
                    let sheet = self.sheet(id);
                    let words = Words::new(&self.doc);
                    let formula = self.internal(&words, formula, At::Cell(id));
                    let at = |row: u32, column: u32| CellReferenceIndex {
                        sheet,
                        row: row as i32,
                        column: column as i32,
                    };
                    let moved = self.model.extend_copied_value(
                        &format!("={formula}"),
                        &at(cells.row, cells.column),
                        &at(row, column),
                    )?;
                    Input::Formula(words.external(&moved[1..], At::Cell(id)))
                }
                input => input.clone(),
            };
            self.set_input(id, row, column, input)?;
        }
        Ok(())
    }

    /// Empties cells and leaves their looks.
    pub fn clear(&mut self, id: Id, cells: Cells) -> Result<()> {
        // Outside there is nothing to empty.
        let Ok(cells) = self.inside(id, cells) else {
            return Ok(());
        };
        self.check_locks(id, cells)?;
        let section = self.section(id)?;
        let shown = self.shown_only(section);
        let calculated: Vec<u32> = match &section.kind {
            Kind::Table(table) => (1u32..)
                .zip(&table.columns)
                .filter(|(_, column)| column.is_calculated())
                .map(|(index, _)| index)
                .collect(),
            Kind::Text(_) | Kind::Report(_) | Kind::Charts(_) | Kind::Buttons(_) => {
                return Err("only the cells of a grid or a table can be emptied".into());
            }
            Kind::Grid(_) => Vec::new(),
        };
        let first = if section.table().is_some() { 2 } else { 1 };
        let sheet = self.sheet(id);
        // As in Excel, a link goes with the text that it is on.
        let links = &mut self.worksheet_mut(id).links;
        links.retain(|(row, column), _| !cells.contains(*row as u32, *column as u32));
        // An array goes whole or not at all.
        for (row, column, cell) in self.cells_in(id, cells) {
            if let Cell::ArrayFormula {
                r: (width, height),
                kind: ArrayKind::Cse,
                ..
            } = cell
                && !(cells.last_row >= row + height as u32 - 1
                    && cells.last_column >= column + width as u32 - 1)
            {
                return Err(format!(
                    "the formula of {} fills more cells than these",
                    cell_name(row, column)
                ));
            }
        }
        let area = EngineArea {
            sheet,
            row: cells.row.max(first) as i32,
            column: cells.column as i32,
            width: (cells.last_column as i32 - cells.column as i32) + 1,
            height: (cells.last_row as i32 - cells.row.max(first) as i32) + 1,
        };
        if area.width < 1 || area.height < 1 {
            return Ok(());
        }
        if calculated.is_empty() && shown.is_empty() {
            return self.model.range_clear_contents(&area);
        }
        for (row, column, cell) in self.cells_in(id, cells) {
            if row < first
                || calculated.contains(&column)
                || shown.iter().any(|cells| cells.contains(row, column))
            {
                continue;
            }
            let s = cell.get_style();
            self.put(sheet, row, column, Cell::EmptyCell { s });
        }
        Ok(())
    }

    /// The cells that hold something or have a look.
    pub(crate) fn cells_in(&self, id: Id, cells: Cells) -> Vec<(u32, u32, Cell)> {
        let data = &self.worksheet(id).sheet_data;
        let mut found = Vec::new();
        let mut look = |row: i32| {
            if row < cells.row as i32 || row > cells.last_row as i32 {
                return;
            }
            let between =
                data.cells_in_row_between(row, cells.column as i32, cells.last_column as i32);
            found.extend(
                between
                    .into_iter()
                    .map(|(column, cell)| (row as u32, column as u32, cell.into_owned())),
            );
        };
        if cells.last_row - cells.row < 1000 {
            (cells.row as i32..=cells.last_row as i32).for_each(&mut look);
        } else {
            data.rows().into_iter().for_each(look);
        }
        found
    }

    // Looks --------------------------------------------------------------------

    /// Gives cells a look, over what they have. An attribute with its default
    /// value goes away.
    pub fn set_look(&mut self, id: Id, area: Area, change: &Look) -> Result<()> {
        let section = self.section(id)?;
        let (rows, columns) = section.size();
        let cells = area
            .within(rows, columns)
            .ok_or("there are no such cells here")?;
        // No line says these of many cells.
        let only_marks = change.marks() & ONLY_MARKS;
        if !only_marks.is_none() {
            self.mark_each(id, cells, only_marks)?;
            let mut rest = change.clone();
            rest.unmark(only_marks);
            return match rest.is_empty() {
                true => Ok(()),
                false => self.set_look(id, area, &rest),
            };
        }
        match &section.kind {
            Kind::Grid(_) => {
                if let Some(link) = change.get(Attribute::Link) {
                    for (row, column) in cells.iter() {
                        self.put_link(id, row, column, Some(link));
                    }
                }
                self.unmark(id, cells, change);
                let mut change = change.clone();
                // One line says it of many cells, and marks of one.
                if matches!(area, Area::Cells(_))
                    && cells.is_single()
                    && has_words(&self.input(id, cells.row, cells.column))
                {
                    change.mark(change.emphasis());
                }
                self.change_styles(id, area, &|look, _, _| look.extend(&change))?;
                if change.kind() == Type::YesNo {
                    self.read_answers(id, cells);
                }
                Ok(())
            }
            // A look belongs to the whole column.
            _ => {
                for column in cells.column..=cells.last_column {
                    if !self.mark_records(id, column, cells, change)? {
                        self.set_column_look(id, column, change)?;
                        self.unmark(
                            id,
                            Cells {
                                column,
                                last_column: column,
                                ..cells
                            },
                            change,
                        );
                    }
                }
                Ok(())
            }
        }
    }

    /// Puts marks around the words of each of these cells.
    fn mark_each(&mut self, id: Id, cells: Cells, marks: Emphasis) -> Result<()> {
        let mut all = Look::default();
        all.mark(marks);
        self.unmark(id, cells, &all);
        let is_table = self.section(id)?.table().is_some();
        let sheet = self.sheet(id);
        for (row, column, cell) in self.cells_in(id, cells) {
            // The names and the formulas of a table are of the whole column.
            let is_of_column =
                is_table && (row == 1 || self.column_at(id, column)?.is_calculated());
            if !is_of_column && has_words(&self.input(id, row, column)) {
                let style = self.style_with_marks(cell.get_style(), marks);
                self.set_style(sheet, row, column, style);
            }
        }
        Ok(())
    }

    /// Marks the words of some records of a table. Whether that is what the change is about: the
    /// rest of a look belongs to the whole column.
    fn mark_records(&mut self, id: Id, column: u32, cells: Cells, change: &Look) -> Result<bool> {
        let said = change.says_of_words();
        let there = self.column_at(id, column)?;
        let is_calculated = there.is_calculated();
        let of_column = there.look.emphasis();
        let Ok(table) = self.table(id) else {
            return Ok(false);
        };
        let is_all = cells.row <= 2 && cells.last_row > table.records;
        let is_of_words = change.iter().all(|(a, _)| !a.emphasis().is_none());
        let is_off = !(of_column & (said - change.emphasis())).is_none();
        if is_all || !is_of_words || is_calculated || is_off || cells.last_row == 1 {
            return Ok(false);
        }
        let cells = Cells {
            row: cells.row.max(2),
            column,
            last_column: column,
            ..cells
        };
        self.unmark(id, cells, change);
        let sheet = self.sheet(id);
        for (row, column, cell) in self.cells_in(id, cells) {
            if has_words(&self.value_of(&cell)) {
                let style = self.style_with_marks(cell.get_style(), change.emphasis());
                self.set_style(sheet, row, column, style);
            }
        }
        Ok(true)
    }

    /// Takes the marks out of cells that say what the change says for all of them.
    fn unmark(&mut self, id: Id, cells: Cells, change: &Look) {
        let said = change.says_of_words();
        if said.is_none() {
            return;
        }
        let is_table = self.table(id).is_ok();
        let sheet = self.sheet(id);
        let mut known: HashMap<(i32, u32), i32> = HashMap::new();
        for (row, column, cell) in self.cells_in(id, cells) {
            let style = cell.get_style();
            if let Some(marked) = self.marked(&cell).cloned() {
                let text = self.cell_of(&marked.without(said), style);
                self.put(sheet, row, column, text.expect("it is a text"));
            }
            // In a grid the change itself is about their styles.
            if is_table {
                let style = match known.get(&(style, column)) {
                    Some(style) => *style,
                    None => {
                        let new = self.style_unmarked(id, column, style, said);
                        known.insert((style, column), new);
                        new
                    }
                };
                self.set_style(sheet, row, column, style);
            }
        }
    }

    /// The style of a cell of a table without some of its marks.
    fn style_unmarked(&mut self, id: Id, column: u32, style: i32, said: Emphasis) -> i32 {
        let mut look = self.look_at(style);
        let gone = look.marks() & said;
        if gone.is_none() {
            return style;
        }
        let of_column = self.column_at(id, column).map(|c| c.look.emphasis());
        let of_column = of_column.unwrap_or_default();
        look.unmark(gone);
        for attribute in Attribute::of_words(gone) {
            if of_column.has(attribute.emphasis()) {
                look.set(attribute, "yes");
            }
        }
        self.style_index(&look)
    }

    fn set_style(&mut self, sheet: u32, row: u32, column: u32, style: i32) {
        let data = &mut self.model.workbook.worksheets[sheet as usize].sheet_data;
        if let Some(cell) = data.cell_mut(row as i32, column as i32) {
            cell.set_style(style);
        }
    }

    /// Writes in a cell what was read with its marks. Bold and the like stay without them, but not
    /// those that a person sees where one types.
    pub fn set_typed(
        &mut self,
        id: Id,
        row: u32,
        column: u32,
        (input, marks): (Input, Emphasis),
    ) -> Result<()> {
        let is_formula = matches!(input, Input::Formula(_));
        self.set_input(id, row, column, input)?;
        if !is_formula {
            let style = self.worksheet(id).get_style(row as i32, column as i32);
            let mut look = self.look_at(style);
            if !(look.marks() & ONLY_MARKS).is_none() {
                look.unmark(ONLY_MARKS);
                let style = self.style_index(&look);
                self.set_style(self.sheet(id), row, column, style);
            }
        }
        let section = self.section(id)?;
        // The names and the formulas of a table are of the whole column.
        let is_of_column =
            section.table().is_some() && (row == 1 || self.column_at(id, column)?.is_calculated());
        if is_of_column {
            return Ok(());
        }
        self.put_marks(id, Cells::cell(row, column), marks)
    }

    /// Makes the words of these cells stand out: with marks around those of one, and with a line
    /// for several of a grid.
    pub fn put_marks(&mut self, id: Id, cells: Cells, marks: Emphasis) -> Result<()> {
        let mut look = Look::default();
        Attribute::of_words(marks).for_each(|a| look.set(a, "yes"));
        look.mark(marks & ONLY_MARKS);
        if look.is_empty() {
            return Ok(());
        }
        self.set_look(id, Area::Cells(cells), &look)
    }

    /// Changes the look of cells: `change` gets what each has, its row and its
    /// column, where 0 is any of them.
    fn change_styles(
        &mut self,
        id: Id,
        area: Area,
        change: &dyn Fn(&mut Look, u32, u32),
    ) -> Result<()> {
        let (rows, columns) = self.section(id)?.size();
        let cells = area
            .within(rows, columns)
            .ok_or("there are no such cells here")?;
        let sheet = self.sheet(id) as usize;
        let mut known: HashMap<(i32, u32, u32), i32> = HashMap::new();
        // The place counts only when it can make a difference.
        let mut changed = |book: &mut Self, style: i32, row: u32, column: u32| -> i32 {
            *known.entry((style, row, column)).or_insert_with(|| {
                let mut look = book.look_at(style);
                change(&mut look, row, column);
                book.style_index(&tidy(&look))
            })
        };
        let edges = |row: u32, column: u32| {
            let side = |at: u32, first: u32, last: u32| {
                u32::from(at == first) | u32::from(at == last) << 1
            };
            (
                side(row, cells.row, cells.last_row),
                side(column, cells.column, cells.last_column),
            )
        };
        match area {
            Area::Columns { .. } => {
                for column in cells.column..=cells.last_column {
                    let style = self.model.workbook.worksheets[sheet]
                        .get_column_style(column as i32)?
                        .unwrap_or(0);
                    let new = changed(self, style, 0, edges(1, column).1);
                    self.set_col(sheet, column as i32, |col| {
                        col.style = (new != 0).then_some(new);
                    });
                }
                // Where a row has a look, the cells need one that has both.
                let styled: Vec<i32> = self.model.workbook.worksheets[sheet]
                    .rows
                    .iter()
                    .filter(|row| row.custom_format && row.r as u32 <= rows)
                    .map(|row| row.r)
                    .collect();
                for row in styled {
                    for column in cells.column..=cells.last_column {
                        self.make_cell(sheet, row, column as i32);
                    }
                }
            }
            Area::Rows { .. } => {
                // The style of a row takes the place of that of its columns.
                let styled: Vec<i32> = (1..=columns as i32)
                    .filter(|column| {
                        let sheet = &self.model.workbook.worksheets[sheet];
                        matches!(sheet.get_column_style(*column), Ok(Some(style)) if style != 0)
                    })
                    .collect();
                for row in cells.row..=cells.last_row {
                    for column in &styled {
                        self.make_cell(sheet, row as i32, *column);
                    }
                }
                for row in cells.row..=cells.last_row {
                    let style = self.model.workbook.worksheets[sheet]
                        .rows
                        .iter()
                        .find(|r| r.r == row as i32 && r.custom_format)
                        .map_or(0, |row| row.s);
                    let new = changed(self, style, edges(row, 1).0, 0);
                    self.set_row(sheet, row as i32, |row| {
                        row.s = new;
                        row.custom_format = new != 0;
                    });
                }
            }
            Area::Cells(_) => {
                for (row, column) in cells.iter() {
                    self.make_cell(sheet, row as i32, column as i32);
                }
            }
        }
        for (row, column, cell) in self.cells_in(id, cells) {
            let (vertical, horizontal) = edges(row, column);
            let new = changed(self, cell.get_style(), vertical, horizontal);
            let data = &mut self.model.workbook.worksheets[sheet].sheet_data;
            if let Some(cell) = data.cell_mut(row as i32, column as i32) {
                cell.set_style(new);
            }
        }
        Ok(())
    }

    /// A cell that is not there yet gets the look of its row or column.
    pub(crate) fn make_cell(&mut self, sheet: usize, row: i32, column: i32) {
        let worksheet = &mut self.model.workbook.worksheets[sheet];
        if worksheet.sheet_data.cell(row, column).is_none() {
            let s = worksheet.get_style(row, column);
            worksheet
                .sheet_data
                .set_cell(row, column, Cell::EmptyCell { s });
        }
    }

    pub(crate) fn set_row(&mut self, sheet: usize, number: i32, change: impl FnOnce(&mut Row)) {
        let rows = &mut self.model.workbook.worksheets[sheet].rows;
        let index = rows.partition_point(|row| row.r < number);
        if rows.get(index).is_none_or(|row| row.r != number) {
            let row = Row {
                r: number,
                height: DEFAULT_ROW_HEIGHT / ROW_HEIGHT_FACTOR,
                custom_format: false,
                custom_height: false,
                s: 0,
                hidden: false,
                outline: Outline::default(),
            };
            rows.insert(index, row);
        }
        change(&mut rows[index]);
        let row = &rows[index];
        let plain = !row.custom_format
            && !row.custom_height
            && !row.hidden
            && row.outline == Outline::default();
        if plain {
            rows.remove(index);
        }
    }

    pub(crate) fn set_col(&mut self, sheet: usize, number: i32, change: impl FnOnce(&mut Col)) {
        let cols = &mut self.model.workbook.worksheets[sheet].cols;
        let mut col = Col {
            min: number,
            max: number,
            width: DEFAULT_COLUMN_WIDTH / COLUMN_WIDTH_FACTOR,
            custom_width: false,
            hidden: false,
            style: None,
            outline: Outline::default(),
        };
        if let Some(index) = cols.iter().position(|c| c.min <= number && number <= c.max) {
            let whole = cols.remove(index);
            col = Col {
                min: number,
                max: number,
                ..whole.clone()
            };
            let mut at = index;
            if whole.min < number {
                let before = Col {
                    max: number - 1,
                    ..whole.clone()
                };
                cols.insert(at, before);
                at += 1;
            }
            if whole.max > number {
                let after = Col {
                    min: number + 1,
                    ..whole
                };
                cols.insert(at, after);
            }
        }
        change(&mut col);
        let plain = !col.custom_width
            && !col.hidden
            && col.style.unwrap_or(0) == 0
            && col.outline == Outline::default();
        if !plain {
            let at = cols.partition_point(|c| c.min < number);
            cols.insert(at, col);
        }
    }

    pub fn set_border(&mut self, id: Id, cells: Cells, edge: Edge, value: &str) -> Result<()> {
        self.grid(id)?;
        let sides = |vertical: u32, horizontal: u32| {
            let (first_row, last_row) = (vertical & 1 != 0, vertical & 2 != 0);
            let (first_column, last_column) = (horizontal & 1 != 0, horizontal & 2 != 0);
            [
                (
                    Attribute::Top,
                    match edge {
                        Edge::All => true,
                        Edge::Outside | Edge::Top => first_row,
                        _ => false,
                    },
                ),
                (
                    Attribute::Bottom,
                    match edge {
                        Edge::All => true,
                        Edge::Outside | Edge::Bottom => last_row,
                        _ => false,
                    },
                ),
                (
                    Attribute::Left,
                    match edge {
                        Edge::All => true,
                        Edge::Outside | Edge::Left => first_column,
                        _ => false,
                    },
                ),
                (
                    Attribute::Right,
                    match edge {
                        Edge::All => true,
                        Edge::Outside | Edge::Right => last_column,
                        _ => false,
                    },
                ),
            ]
        };
        self.change_styles(id, Area::Cells(cells), &|look, vertical, horizontal| {
            for (side, change) in sides(vertical, horizontal) {
                if change {
                    look.set(side, value);
                }
            }
        })?;
        // The side of the next cell is the same line.
        let (rows, columns) = self.section(id)?.size();
        let all = matches!(edge, Edge::All | Edge::Outside);
        let mut next = Vec::new();
        if (all || edge == Edge::Top) && cells.row > 1 {
            let (row, last_row) = (cells.row - 1, cells.row - 1);
            next.push((
                Cells {
                    row,
                    last_row,
                    ..cells
                },
                Attribute::Bottom,
            ));
        }
        if (all || edge == Edge::Bottom) && cells.last_row < rows {
            let (row, last_row) = (cells.last_row + 1, cells.last_row + 1);
            next.push((
                Cells {
                    row,
                    last_row,
                    ..cells
                },
                Attribute::Top,
            ));
        }
        if (all || edge == Edge::Left) && cells.column > 1 {
            let (column, last_column) = (cells.column - 1, cells.column - 1);
            next.push((
                Cells {
                    column,
                    last_column,
                    ..cells
                },
                Attribute::Right,
            ));
        }
        if (all || edge == Edge::Right) && cells.last_column < columns {
            let (column, last_column) = (cells.last_column + 1, cells.last_column + 1);
            next.push((
                Cells {
                    column,
                    last_column,
                    ..cells
                },
                Attribute::Left,
            ));
        }
        for (cells, side) in next {
            // Only where there is a line to take away.
            let has = |book: &Self, (row, column): (u32, u32)| {
                let style = book.worksheet(id).get_style(row as i32, column as i32);
                book.look_at(style).has(side) || book.look_at(style).get(side).is_some()
            };
            if cells.iter().any(|cell| has(self, cell)) {
                self.change_styles(id, Area::Cells(cells), &|look, _, _| {
                    look.remove(side);
                })?;
            }
        }
        Ok(())
    }

    /// Takes the looks of cells away, also those with a condition. Their links
    /// stay: they are more than a look.
    pub fn clear_looks(&mut self, id: Id, area: Area) -> Result<()> {
        let (rows, columns) = self.section(id)?.size();
        if let Some(cells) = area.within(rows, columns) {
            // Also those that are not known.
            let mut unknown = self.grid(id)?.unknown.clone();
            unknown.retain(|(item, _)| {
                let there = area_of(&self.item(*item)).and_then(|area| area.within(rows, columns));
                !there.is_some_and(|there| {
                    cells.contains(there.row, there.column)
                        && cells.contains(there.last_row, there.last_column)
                })
            });
            self.grid_mut(id)?.unknown = unknown;
            self.clear_rules(id, cells)?;
            let mut all = Look::default();
            all.mark(Emphasis::ALL);
            self.unmark(id, cells, &all);
        }
        self.change_styles(id, area, &|look, _, _| *look = Look::default())
    }

    /// The look of a cell, with that of its row or column.
    pub fn look(&self, id: Id, row: u32, column: u32) -> Look {
        let Ok(section) = self.section(id) else {
            return Look::default();
        };
        if let Some(of_column) = section.columns().get(column as usize - 1)
            && section.grid().is_none()
        {
            let mut look = of_column.look.clone();
            if row > 1 {
                let style = self.worksheet(id).get_style(row as i32, column as i32);
                look.mark(self.look_at(style).marks());
                if section.is_total(row) || column > section.columns_of_records() {
                    look.set(Attribute::Bold, "yes");
                }
            }
            return look;
        }
        let mut look = self.look_at(self.worksheet(id).get_style(row as i32, column as i32));
        if let Some(link) = self.own_link(id, row, column) {
            look.set(Attribute::Link, &link);
        }
        look
    }

    /// Without a width, a column gets the usual one.
    pub fn set_width(&mut self, id: Id, first: u32, last: u32, width: Option<f64>) -> Result<()> {
        let width = width.map(|width| width.clamp(8.0, 2000.0).round());
        let sheet = self.sheet(id) as usize;
        if self.section(id)?.grid().is_some() {
            for column in first..=last {
                self.set_col(sheet, column as i32, |col| {
                    col.custom_width = width.is_some();
                    col.width = width.unwrap_or(DEFAULT_COLUMN_WIDTH) / COLUMN_WIDTH_FACTOR;
                });
            }
            return Ok(());
        }
        let text = width.map(|width| width.to_string());
        for column in first..=last {
            self.change_column(id, column, |column| {
                match &text {
                    Some(width) => column.look.set(Attribute::Width, width),
                    None => _ = column.look.remove(Attribute::Width),
                };
            })?;
        }
        Ok(())
    }

    pub fn set_height(&mut self, id: Id, first: u32, last: u32, height: Option<f64>) -> Result<()> {
        self.grid(id)?;
        let sheet = self.sheet(id) as usize;
        let height = height.map(|height| height.clamp(8.0, 1000.0).round());
        for row in first..=last {
            self.set_row(sheet, row as i32, |row| {
                row.custom_height = height.is_some();
                row.height = height.unwrap_or(DEFAULT_ROW_HEIGHT) / ROW_HEIGHT_FACTOR;
            });
        }
        Ok(())
    }

    /// Hides whole rows or columns, or shows them again.
    pub fn hide(&mut self, id: Id, area: Area, hidden: bool) -> Result<()> {
        let sheet = self.sheet(id) as usize;
        match area {
            Area::Columns { first, last } => {
                if self.section(id)?.grid().is_none() {
                    for column in first..=last {
                        self.change_column(id, column, |column| {
                            let value = if hidden { "yes" } else { "no" };
                            column.look.set(Attribute::Hidden, value);
                            column.look = tidy(&column.look);
                        })?;
                    }
                    return Ok(());
                }
                for column in first..=last {
                    self.set_col(sheet, column as i32, |col| {
                        col.hidden = hidden;
                        col.outline.folded = false;
                    });
                }
            }
            Area::Rows { first, last } => {
                self.grid(id)?;
                for row in first..=last {
                    self.set_row(sheet, row as i32, |row| {
                        row.hidden = hidden;
                        row.outline.folded = false;
                    });
                }
            }
            Area::Cells(_) => return Err("choose whole rows or columns".into()),
        }
        Ok(())
    }

    /// Puts rows or columns one level deeper in a group, or one less.
    pub fn group(&mut self, id: Id, area: Area, deeper: bool) -> Result<()> {
        self.grid(id)?;
        let sheet = self.sheet(id) as usize;
        let level = |outline: &mut Outline, hidden: &mut bool| {
            outline.level = if deeper {
                (outline.level + 1).min(7)
            } else {
                outline.level.saturating_sub(1)
            };
            if outline.level == 0 && outline.folded {
                outline.folded = false;
                *hidden = false;
            }
        };
        match area {
            Area::Columns { first, last } => {
                for column in first..=last {
                    self.set_col(sheet, column as i32, |col| {
                        level(&mut col.outline, &mut col.hidden);
                    });
                }
            }
            Area::Rows { first, last } => {
                for row in first..=last {
                    self.set_row(sheet, row as i32, |row| {
                        level(&mut row.outline, &mut row.hidden);
                    });
                }
            }
            Area::Cells(_) => return Err("choose whole rows or columns".into()),
        }
        Ok(())
    }

    /// Folds a group, or opens it.
    pub fn fold(&mut self, id: Id, area: Area, folded: bool) -> Result<()> {
        if let Area::Rows { last, .. } = area
            && self.section(id)?.report().is_some()
        {
            return self.fold_group(id, last, folded);
        }
        self.grid(id)?;
        let sheet = self.sheet(id) as usize;
        match area {
            Area::Columns { first, last } => {
                for column in first..=last {
                    self.set_col(sheet, column as i32, |col| {
                        col.outline.folded = folded;
                        col.hidden = folded;
                    });
                }
            }
            Area::Rows { first, last } => {
                for row in first..=last {
                    self.set_row(sheet, row as i32, |row| {
                        row.outline.folded = folded;
                        row.hidden = folded;
                    });
                }
            }
            Area::Cells(_) => return Err("choose whole rows or columns".into()),
        }
        Ok(())
    }

    pub fn merge(&mut self, id: Id, cells: Cells) -> Result<()> {
        self.grid(id)?;
        let shown = self.shown_only(self.section(id)?);
        if shown.iter().any(|there| there.intersects(&cells)) {
            return Err("cells that show results for other inputs cannot be joined".into());
        }
        self.grow(id, cells.last_row, cells.last_column)?;
        self.unmerge(id, cells)?;
        if cells.is_single() {
            return Ok(());
        }
        // What is not in the first cell would be lost, so the first one that
        // holds something goes there.
        let first = Cells::cell(cells.row, cells.column);
        if self.input(id, cells.row, cells.column) == Input::Empty {
            let mut found = cells.iter();
            let found = found.find(|(row, column)| self.input(id, *row, *column) != Input::Empty);
            if let Some((row, column)) = found {
                self.move_cells(id, Cells::cell(row, column), id, (first.row, first.column))?;
            }
        }
        for (row, column, cell) in self.cells_in(id, cells) {
            if (row, column) != (cells.row, cells.column) && !matches!(cell, Cell::EmptyCell { .. })
            {
                self.clear(id, Cells::cell(row, column))?;
            }
        }
        self.worksheet_mut(id).merged_cells.push(MergedCell {
            row: cells.row as i32,
            column: cells.column as i32,
            width: (cells.last_column - cells.column + 1) as i32,
            height: (cells.last_row - cells.row + 1) as i32,
        });
        Ok(())
    }

    pub fn unmerge(&mut self, id: Id, cells: Cells) -> Result<()> {
        self.grid(id)?;
        self.worksheet_mut(id).merged_cells.retain(|merge| {
            !merge.intersects(
                cells.row as i32,
                cells.column as i32,
                (cells.last_column - cells.column + 1) as i32,
                (cells.last_row - cells.row + 1) as i32,
            )
        });
        Ok(())
    }

    pub fn merges(&self, id: Id) -> Vec<Cells> {
        let merged = self.worksheet(id).merged_cells.iter();
        merged
            .map(|merge| Cells {
                row: merge.row as u32,
                column: merge.column as u32,
                last_row: merge.last_row() as u32,
                last_column: merge.last_column() as u32,
            })
            .collect()
    }

    pub fn set_freeze(&mut self, id: Id, cell: Option<(u32, u32)>) -> Result<()> {
        self.grid_mut(id)?.freeze = cell.filter(|cell| *cell != (1, 1));
        Ok(())
    }

    /// How it goes on paper.
    pub fn set_paper(&mut self, id: Id, paper: Paper) -> Result<()> {
        self.grid_mut(id)?.paper = paper;
        Ok(())
    }

    pub fn set_plain(&mut self, id: Id, plain: bool) -> Result<()> {
        self.grid_mut(id)?.plain = plain;
        Ok(())
    }

    // Rows and columns ----------------------------------------------------------

    /// Puts empty rows before one, with the looks of the one above. A formula
    /// that goes on from the row above to the one below fills them too.
    pub fn insert_rows(&mut self, id: Id, row: u32, count: u32) -> Result<()> {
        if self.section(id)?.table().is_some() {
            return self.insert_records(id, row, count);
        }
        let grid = self.grid(id)?;
        if grid.rows + count > MAX_ROWS {
            return Err(format!("a grid has {MAX_ROWS} rows at most"));
        }
        let sheet = self.sheet(id);
        let fills = self.fills_through(id, row)?;
        self.put_in_rows(id, row, count, Local::default())?;
        if row > 1 {
            let above = row as i32 - 1;
            let cells = Cells {
                row: row - 1,
                column: 1,
                last_row: row - 1,
                last_column: MAX_COLUMNS,
            };
            let cells = self.cells_in(id, cells);
            let styled = self.model.workbook.worksheets[sheet as usize]
                .rows
                .iter()
                .find(|r| r.r == above && r.custom_format)
                .map(|row| row.s);
            for new in row..row + count {
                if let Some(style) = styled {
                    self.set_row(sheet as usize, new as i32, |row| {
                        row.s = style;
                        row.custom_format = true;
                    });
                }
                for (_, column, cell) in &cells {
                    let at = (new as i32, *column as i32);
                    let s = self.style_beside(sheet as usize, at, cell.get_style());
                    if s != self.worksheet(id).get_style(at.0, at.1) {
                        self.put(sheet, new, *column, Cell::EmptyCell { s });
                    }
                }
            }
        }
        for fill in fills {
            self.fill_new_rows(id, row, count, fill)?;
        }
        Ok(())
    }

    /// Rows of a grid with nothing in them. `keys` are those that they had before.
    pub(crate) fn put_in_rows(
        &mut self,
        id: Id,
        row: u32,
        count: u32,
        keys: Local<Vec<(u64, u32)>>,
    ) -> Result<()> {
        if self.grid(id)?.rows + count > MAX_ROWS {
            return Err(format!("a grid has {MAX_ROWS} rows at most"));
        }
        let sheet = self.sheet(id);
        let held = self.hold_rules(id, true);
        self.model.insert_rows(sheet, row as i32, count as i32)?;
        self.unread_follow(id, |is_row, line, _| match is_row {
            true => inserted(line, row, count),
            false => Some(line),
        });
        self.release_rules(held, |is_row, line, _| match is_row {
            true => inserted(line, row, count),
            false => Some(line),
        });
        let grid = self.grid_mut(id)?;
        grid.rows += count;
        grid.added.0.insert(row, count);
        if row + count > grid.rows {
            grid.least.0 = grid.rows;
        } else if row <= grid.least.0 {
            grid.least.0 += count;
        }
        if let Some((freeze, _)) = &mut grid.freeze
            && *freeze > row
        {
            *freeze += count;
        }
        grid.paper = grid.paper.moved(true, |line, _| inserted(line, row, count));
        let (rows, at) = (true, row);
        self.record(
            id,
            LineOp::Insert {
                rows,
                at,
                count,
                keys,
            },
        );
        Ok(())
    }

    /// The formulas of a grid that fill cells from above a row into it.
    fn fills_through(&self, id: Id, row: u32) -> Result<Vec<Fill>> {
        let section = self.section(id)?;
        let (rows, columns) = section.size();
        if row < 2 || row > rows {
            return Ok(Vec::new());
        }
        // The results of a sensitivity table are not formulas of its cells.
        let shown = self.shown_only(section);
        let above =
            self.worksheet(id)
                .sheet_data
                .cells_in_row_between(row as i32 - 1, 1, columns as i32);
        let mut fills = Vec::new();
        for (column, _) in above {
            let column = column as u32;
            let formula = self.filled_formula(id, row - 1, column);
            let same = |there: u32| self.filled_formula(id, there, column) == formula;
            if formula.is_none()
                || !same(row)
                || shown.iter().any(|cells| cells.contains(row, column))
            {
                continue;
            }
            let first = (1..row).rev().take_while(|there| same(*there)).last();
            let last = (row..=rows).take_while(|there| same(*there)).last();
            let (first, last) = (first.unwrap_or(row), last.unwrap_or(row));
            let own = &section.name;
            let text = self.raw_formula((id, row - 1, column)).unwrap_or_default();
            // How far away the rows are that it reads, of this grid and of others.
            let (mut near, mut far) = (false, false);
            for piece in pieces(&text) {
                let Piece::Reference { sheet, cells } = piece else {
                    continue;
                };
                let is_own = sheet.is_none_or(|sheet| unquote(sheet).eq_ignore_ascii_case(own));
                with_rows(cells, |there, is_fixed| {
                    let distance = there.abs_diff(row - 1);
                    if !is_fixed {
                        near |= is_own && distance > 0;
                        far |= !is_own || distance > last - first;
                    }
                    there
                });
            }
            fills.push(Fill {
                column,
                first,
                last,
                neighbours: (near && !far).then_some(text),
            });
        }
        Ok(fills)
    }

    /// The formula of a cell, the same one in all the cells that it fills.
    pub(crate) fn filled_formula(&self, id: Id, row: u32, column: u32) -> Option<&StoredFormula> {
        let sheet = self.worksheet(id);
        let cell = sheet.cell(row as i32, column as i32)?;
        if let Cell::ArrayFormula {
            kind: ArrayKind::Cse,
            ..
        } = &*cell
        {
            return None;
        }
        let formula = sheet.shared_formulas.get(cell.get_formula()? as usize)?;
        matches!(formula, StoredFormula::Valid(_)).then_some(formula)
    }

    /// Fills rows that were put within the cells of a formula.
    fn fill_new_rows(&mut self, id: Id, row: u32, count: u32, fill: Fill) -> Result<()> {
        let sheet = self.sheet(id);
        let column = fill.column as i32;
        let style = |book: &Self, row: u32| book.worksheet(id).get_style(row as i32, column);
        let copy = |book: &mut Self, from: u32, to: u32| {
            let style = style(book, to);
            let (from, to) = ((from as i32, column), (to as i32, column));
            book.model.copy_formula(sheet, from, to, style)
        };
        let Some(formula) = fill.neighbours else {
            for new in row..row + count {
                copy(self, row - 1, new)?;
            }
            return Ok(());
        };
        // It reads rows next to its own, as a balance does. Those that were next
        // to the new ones are apart now, and would pass over them, so all get the
        // formula as it was. Only its fixed rows have moved.
        let mut moved = String::from("=");
        let own = &self.section(id)?.name;
        for piece in pieces(&formula) {
            match piece {
                Piece::Reference { sheet, cells }
                    if sheet.is_none_or(|sheet| unquote(sheet).eq_ignore_ascii_case(own)) =>
                {
                    let cells = with_rows(cells, |there, is_fixed| match is_fixed {
                        true if there >= row => there + count,
                        _ => there,
                    });
                    let cells = &cells;
                    moved += &Piece::Reference { sheet, cells }.to_string();
                }
                piece => moved += &piece.to_string(),
            }
        }
        let at = |row: u32| CellReferenceIndex {
            sheet,
            row: row as i32,
            column,
        };
        let moved = self
            .model
            .extend_copied_value(&moved, &at(row - 1), &at(row))?;
        let first = style(self, row);
        self.model
            .put_formula(sheet, row as i32, column, &moved[1..], first)?;
        for there in fill.first..=fill.last + count {
            if self.filled_formula(id, there, fill.column)
                != self.filled_formula(id, row, fill.column)
            {
                copy(self, row, there)?;
            }
        }
        Ok(())
    }

    pub fn insert_columns(&mut self, id: Id, column: u32, count: u32) -> Result<()> {
        if self.section(id)?.table().is_some() {
            for index in 0..count {
                self.add_column(id, column + index, None)?;
            }
            return Ok(());
        }
        let grid = self.grid(id)?;
        if grid.columns + count > MAX_COLUMNS {
            return Err(format!("a grid has {MAX_COLUMNS} columns at most"));
        }
        let sheet = self.sheet(id);
        self.put_in_columns(id, column, count, Local::default())?;
        if column > 1 {
            let before = column as i32 - 1;
            let style = self.model.workbook.worksheets[sheet as usize].get_column_style(before)?;
            for new in column..column + count {
                self.set_col(sheet as usize, new as i32, |col| col.style = style);
            }
            let cells = Cells {
                row: 1,
                column: column - 1,
                last_row: MAX_ROWS,
                last_column: column - 1,
            };
            for (row, _, cell) in self.cells_in(id, cells) {
                let at = (row as i32, column as i32);
                let s = self.style_beside(sheet as usize, at, cell.get_style());
                for new in column..column + count {
                    if s != self.model.workbook.worksheets[sheet as usize]
                        .get_style(row as i32, new as i32)
                    {
                        self.put(sheet, row, new, Cell::EmptyCell { s });
                    }
                }
            }
        }
        Ok(())
    }

    /// Columns of a grid with nothing in them.
    pub(crate) fn put_in_columns(
        &mut self,
        id: Id,
        column: u32,
        count: u32,
        keys: Local<Vec<(u64, u32)>>,
    ) -> Result<()> {
        if self.grid(id)?.columns + count > MAX_COLUMNS {
            return Err(format!("a grid has {MAX_COLUMNS} columns at most"));
        }
        let sheet = self.sheet(id);
        let held = self.hold_rules(id, false);
        self.model
            .insert_columns(sheet, column as i32, count as i32)?;
        self.unread_follow(id, |is_row, line, _| match is_row {
            true => Some(line),
            false => inserted(line, column, count),
        });
        self.release_rules(held, |is_row, line, _| match is_row {
            true => Some(line),
            false => inserted(line, column, count),
        });
        let grid = self.grid_mut(id)?;
        grid.columns += count;
        grid.added.1.insert(column, count);
        if column + count > grid.columns {
            grid.least.1 = grid.columns;
        } else if column <= grid.least.1 {
            grid.least.1 += count;
        }
        if let Some((_, freeze)) = &mut grid.freeze
            && *freeze > column
        {
            *freeze += count;
        }
        let to = |line, _| inserted(line, column, count);
        grid.paper = grid.paper.moved(false, to);
        let (rows, at) = (false, column);
        self.record(
            id,
            LineOp::Insert {
                rows,
                at,
                count,
                keys,
            },
        );
        Ok(())
    }

    /// Something happened to the lines of a section.
    pub(crate) fn record(&mut self, id: Id, op: LineOp) {
        let counters = self.doc.counters.clone();
        if let Some(section) = self.doc_mut().section_mut(id) {
            section.kept.apply(&op, &counters);
        }
    }

    fn record_delete(&mut self, id: Id, rows: bool, at: u32, count: u32) {
        self.record(id, LineOp::Delete { rows, at, count });
    }

    fn record_move(&mut self, id: Id, rows: bool, first: u32, count: u32, to: u32) {
        self.record(
            id,
            LineOp::Move {
                rows,
                first,
                count,
                to,
            },
        );
    }

    /// The lines of a table that was read are those of the one before it, by the names of its
    /// columns, and records come and go at its end.
    pub(crate) fn follow_table(&mut self, id: Id) {
        let Some(table) = self.doc.section(id).and_then(Section::table) else {
            return;
        };
        let rows = table.records + 1;
        let columns = table.columns.iter().map(|column| u64::from(column.key));
        let columns = Lines::from_keys(columns);
        let kept = self.doc.section(id).expect("it is there").kept.clone();
        if kept.rows.is_empty() {
            if let Some(section) = self.doc_mut().section_mut(id) {
                (section.kept.rows, section.kept.columns) = (Lines::first(rows), columns);
            }
            return;
        }
        let count = kept.rows.count();
        if rows < count {
            self.record_delete(id, true, rows + 1, count - rows);
        } else if rows > count {
            let (at, count) = (count + 1, rows - count);
            let (rows, keys) = (true, Default::default());
            self.record(
                id,
                LineOp::Insert {
                    rows,
                    at,
                    count,
                    keys,
                },
            );
        }
        for op in steps(&kept.columns, &columns, false) {
            self.record(id, op);
        }
    }

    pub fn delete_rows(&mut self, id: Id, row: u32, count: u32) -> Result<()> {
        if let Some(grid) = self.section(id)?.grid() {
            let cells = Cells {
                row,
                column: 1,
                last_row: row + count - 1,
                last_column: grid.columns,
            };
            self.check_locks(id, cells)?;
        }
        self.take_rows(id, row, count)
    }

    /// The same, whatever is locked.
    pub(crate) fn take_rows(&mut self, id: Id, row: u32, count: u32) -> Result<()> {
        if self.section(id)?.table().is_some() {
            return self.delete_records(id, row, count);
        }
        let rows = self.grid(id)?.rows;
        let count = count.min((rows + 1).saturating_sub(row));
        if count == 0 {
            return Ok(());
        }
        let sheet = self.sheet(id);
        let held = self.hold_rules(id, true);
        let things = self.hold_things(id);
        self.model.delete_rows(sheet, row as i32, count as i32)?;
        self.unread_follow(id, |is_row, line, end| match is_row {
            true => deleted(line, row, count, end),
            false => Some(line),
        });
        self.release_rules(held, |is_row, line, end| match is_row {
            true => deleted(line, row, count, end),
            false => Some(line),
        });
        self.record_delete(id, true, row, count);
        let grid = self.grid_mut(id)?;
        grid.rows = (grid.rows - count).max(1);
        grid.added.0.delete(row, count, grid.rows);
        if row <= grid.least.0 {
            grid.least.0 = grid.least.0.saturating_sub(count).max(row - 1);
        }
        if let Some((freeze, column)) = grid.freeze
            && freeze > row
        {
            let freeze = freeze.saturating_sub(count).max(row);
            grid.freeze = Some((freeze, column)).filter(|cell| *cell != (1, 1));
        }
        let to = |line, is_last| deleted(line, row, count, End::at(is_last));
        grid.paper = grid.paper.moved(true, to);
        self.release_things(id, things, true, row)?;
        self.drop_lost_items(id);
        Ok(())
    }

    pub fn delete_columns(&mut self, id: Id, column: u32, count: u32) -> Result<()> {
        if let Some(grid) = self.section(id)?.grid() {
            let cells = Cells {
                row: 1,
                column,
                last_row: grid.rows,
                last_column: column + count - 1,
            };
            self.check_locks(id, cells)?;
        }
        self.take_columns(id, column, count)
    }

    /// The same, whatever is locked.
    pub(crate) fn take_columns(&mut self, id: Id, column: u32, count: u32) -> Result<()> {
        if self.section(id)?.table().is_some() {
            for _ in 0..count {
                self.delete_column(id, column)?;
            }
            return Ok(());
        }
        let columns = self.grid(id)?.columns;
        let count = count.min((columns + 1).saturating_sub(column));
        if count == 0 {
            return Ok(());
        }
        let sheet = self.sheet(id);
        let held = self.hold_rules(id, false);
        let things = self.hold_things(id);
        self.model
            .delete_columns(sheet, column as i32, count as i32)?;
        self.unread_follow(id, |is_row, line, end| match is_row {
            true => Some(line),
            false => deleted(line, column, count, end),
        });
        self.release_rules(held, |is_row, line, end| match is_row {
            true => Some(line),
            false => deleted(line, column, count, end),
        });
        self.record_delete(id, false, column, count);
        let grid = self.grid_mut(id)?;
        grid.columns = (grid.columns - count).max(1);
        grid.added.1.delete(column, count, grid.columns);
        if column <= grid.least.1 {
            grid.least.1 = grid.least.1.saturating_sub(count).max(column - 1);
        }
        if let Some((row, freeze)) = grid.freeze
            && freeze > column
        {
            let freeze = freeze.saturating_sub(count).max(column);
            grid.freeze = Some((row, freeze)).filter(|cell| *cell != (1, 1));
        }
        let to = |line, is_last| deleted(line, column, count, End::at(is_last));
        grid.paper = grid.paper.moved(false, to);
        self.release_things(id, things, false, column)?;
        self.drop_lost_items(id);
        Ok(())
    }

    /// What was about cells that are not there any more goes with them.
    fn drop_lost_items(&mut self, id: Id) {
        let Some(section) = self.doc.section(id) else {
            return;
        };
        let (rows, columns) = section.size();
        let there: HashSet<i32> = section
            .items()
            .into_iter()
            .filter(|item| {
                area_of(&self.item(*item)).is_some_and(|area| area.within(rows, columns).is_some())
            })
            .collect();
        let lost: Vec<String> = self
            .doc
            .tabs
            .iter()
            .flat_map(|tab| &tab.threads)
            .filter(|thread| match &thread.anchor {
                Anchor::Cells(_, item) => area_of(&self.item(*item)).is_none(),
                _ => false,
            })
            .map(|thread| thread.id.clone())
            .collect();
        if !lost.is_empty() {
            for tab in &mut self.doc_mut().tabs {
                tab.threads.retain(|thread| !lost.contains(&thread.id));
            }
        }
        if let Ok(grid) = self.grid_mut(id) {
            grid.choices.retain(|(item, _)| there.contains(item));
            grid.unknown.retain(|(item, _)| there.contains(item));
            grid.scales.retain(|(item, _)| there.contains(item));
            grid.rules.retain(|rule| there.contains(&rule.of));
            grid.loops.retain(|(item, _)| there.contains(item));
            grid.varies.retain(|(cells, _, _)| there.contains(cells));
        }
        self.drop_lost_varies();
    }

    /// Without its inputs a sensitivity table is only values.
    pub(crate) fn drop_lost_varies(&mut self) {
        let is_there = |item: &Option<i32>| item.is_none_or(|item| self.input_cell(item).is_some());
        let lost: Vec<(Id, i32)> = self
            .doc
            .sections()
            .filter_map(|section| Some((section, section.grid()?)))
            .flat_map(|(section, grid)| {
                // The values to try are above the results and at their left.
                let has_room = |item: i32| {
                    let cells = self.item_cells(item, section);
                    cells.is_some_and(|cells| cells.row > 1 && cells.column > 1)
                };
                let lost = grid.varies.iter();
                lost.filter(|(cells, across, down)| {
                    !is_there(across) || !is_there(down) || !has_room(*cells)
                })
                .map(|(cells, _, _)| (section.id, *cells))
                .collect::<Vec<_>>()
            })
            .collect();
        for (id, item) in lost {
            let cells = self.section(id).ok();
            let cells = cells.and_then(|section| self.item_cells(item, section));
            if let Some(cells) = cells.filter(|_| self.receives) {
                self.empty(id, cells);
            }
            if let Ok(grid) = self.grid_mut(id) {
                grid.varies.retain(|(cells, _, _)| *cells != item);
            }
        }
    }

    /// Takes what cells show away. Their looks stay.
    fn empty(&mut self, id: Id, cells: Cells) {
        let sheet = self.sheet(id);
        for (row, column) in cells.iter() {
            let data = &self.model.workbook.worksheets[sheet as usize].sheet_data;
            if let Some(cell) = data.cell(row as i32, column as i32) {
                let s = cell.get_style();
                self.put(sheet, row, column, Cell::EmptyCell { s });
            }
        }
    }

    // Tables ---------------------------------------------------------------------

    /// Puts empty records before a row; the first record is in row 2.
    pub fn insert_records(&mut self, id: Id, row: u32, count: u32) -> Result<()> {
        self.put_in_records(id, row, count, Local::default())
    }

    pub(crate) fn put_in_records(
        &mut self,
        id: Id,
        row: u32,
        count: u32,
        keys: Local<Vec<(u64, u32)>>,
    ) -> Result<()> {
        let records = self.table(id)?.records;
        if count == 0 {
            return Ok(());
        }
        if records + count >= MAX_ROWS {
            return Err(format!("a table has {} records at most", MAX_ROWS - 1));
        }
        let row = row.clamp(2, records + 2);
        let sheet = self.sheet(id);
        if records > 0 && row < records + 2 {
            self.model.insert_rows(sheet, row as i32, count as i32)?;
            self.unread_follow(id, |is_row, line, _| match is_row {
                true => inserted(line, row, count),
                false => Some(line),
            });
        }
        self.table_mut(id)?.records += count;
        let (rows, at) = (true, row);
        self.record(
            id,
            LineOp::Insert {
                rows,
                at,
                count,
                keys,
            },
        );
        self.move_answers(id, |at| Some(if at < row { at } else { at + count }));
        self.calculate_records(id, Some((row, row + count - 1)));
        Ok(())
    }

    pub fn delete_records(&mut self, id: Id, row: u32, count: u32) -> Result<()> {
        let records = self.table(id)?.records;
        let (first, last) = (row.max(2), (row + count - 1).min(records + 1));
        if first > last {
            return Err("the names of the columns stay".into());
        }
        let sheet = self.sheet(id);
        let count = last - first + 1;
        self.model.delete_rows(sheet, first as i32, count as i32)?;
        self.unread_follow(id, |is_row, line, end| match is_row {
            true => deleted(line, first, count, end),
            false => Some(line),
        });
        self.table_mut(id)?.records -= count;
        self.record_delete(id, true, first, count);
        self.move_answers(id, |row| match row {
            row if row < first => Some(row),
            row => (row > last).then(|| row - count),
        });
        self.drop_lost_items(id);
        Ok(())
    }

    pub(crate) fn column_at(&self, id: Id, column: u32) -> Result<&Column> {
        self.section(id)?
            .columns()
            .get((column as usize).wrapping_sub(1))
            .ok_or_else(|| "there is no such column".into())
    }

    pub(crate) fn change_column(
        &mut self,
        id: Id,
        column: u32,
        change: impl FnOnce(&mut Column),
    ) -> Result<()> {
        self.column_at(id, column)?;
        let index = column as usize - 1;
        match self
            .doc_mut()
            .section_mut(id)
            .map(|section| &mut section.kind)
        {
            Some(Kind::Table(table)) => change(&mut table.columns[index]),
            Some(Kind::Report(report)) => {
                let mut column = report.columns[index].clone();
                change(&mut column);
                report.set_look(index, &column.look);
            }
            _ => {}
        }
        Ok(())
    }

    /// Adds a column to a table, before the one with this number.
    pub fn add_column(&mut self, id: Id, column: u32, name: Option<&str>) -> Result<()> {
        self.put_in_column(id, column, name, None)
    }

    /// `key` is the one that it had before.
    pub(crate) fn put_in_column(
        &mut self,
        id: Id,
        column: u32,
        name: Option<&str>,
        key: Option<u32>,
    ) -> Result<()> {
        let table = self.table(id)?;
        let count = table.columns.len() as u32;
        let column = column.clamp(1, count + 1);
        if count >= MAX_COLUMNS {
            return Err(format!("a table has {MAX_COLUMNS} columns at most"));
        }
        let name = match name {
            Some(name) => {
                self.check_column_name(id, name, None)?;
                name.to_string()
            }
            None => free_name("Column", |name| {
                table
                    .columns
                    .iter()
                    .any(|column| column.name.to_lowercase() == name.to_lowercase())
            }),
        };
        let sheet = self.sheet(id);
        // The checks of the records are after the last column.
        self.model.insert_columns(sheet, column as i32, 1)?;
        self.unread_follow(id, |is_row, line, _| match is_row {
            true => Some(line),
            false => inserted(line, column, 1),
        });
        let text = self.model.intern(&name);
        self.put(sheet, 1, column, Cell::new_string(text, 0));
        let key = key.unwrap_or_else(|| self.doc.key());
        let new = Column {
            key,
            name: name.clone(),
            look: Look::default(),
            formula: None,
            question: None,
        };
        self.table_mut(id)?.columns.insert(column as usize - 1, new);
        let lower = name.to_lowercase();
        let (at, key) = (column, key.into());
        self.record(id, LineOp::AddColumn { at, name, key });
        self.define_names();
        let again = self.formulas_with(&[], &[lower]);
        self.type_again(again);
        Ok(())
    }

    fn check_column_name(&self, id: Id, name: &str, except: Option<u32>) -> Result<()> {
        check_name(name)?;
        let lower = name.to_lowercase();
        let taken = (1u32..)
            .zip(self.section(id)?.columns())
            .any(|(index, column)| column.name.to_lowercase() == lower && Some(index) != except);
        if taken {
            return Err(format!("there is already a column called `{name}`"));
        }
        Ok(())
    }

    pub fn rename_column(&mut self, id: Id, column: u32, name: &str) -> Result<()> {
        if let Some(report) = self.section(id)?.report() {
            return Err(match (report.formula, &report.across) {
                (_, Some(_)) => "what goes across gives the names of these columns",
                (Some(_), _) => "the first row of the cells that it reads gives the names",
                _ => "the question gives the names of its columns, with `as`",
            }
            .into());
        }
        let name = name.trim();
        self.check_column_name(id, name, Some(column))?;
        let old = self.column_at(id, column)?.clone();
        if old.name == name {
            return Ok(());
        }
        let table = self.section(id)?.name.clone();
        self.change_questions(&table, Some(&old.name), name);
        self.change_column(id, column, |column| column.name = name.into())?;
        if let Some(rules) = self.rules_of_columns(id) {
            let of_old = rules.iter_mut().filter_map(|rule| rule.of.as_mut());
            of_old
                .filter(|of| of.to_lowercase() == old.name.to_lowercase())
                .for_each(|of| *of = name.into());
        }
        for column in &mut self.table_mut(id)?.columns {
            if let Some(question) = &mut column.question {
                *question = rename_in(question, &old.name, name);
            }
        }
        if self.section(id)?.found.is_some() {
            self.found_mut(id)?.rename(&old.name, name);
        }
        let sheet = self.sheet(id);
        let text = self.model.intern(name);
        self.put(sheet, 1, column, Cell::new_string(text, 0));
        let again = self.formulas_with(&[], &[name.to_lowercase()]);
        self.type_again(again);
        Ok(())
    }

    pub fn delete_column(&mut self, id: Id, column: u32) -> Result<()> {
        let old = self.column_at(id, column)?.clone();
        if self.table(id)?.columns.len() == 1 {
            return Err("a table needs a column".into());
        }
        let hidden = self.hidden_names(id, old.key);
        let again = self.formulas_with(&hidden, &[]);
        let sheet = self.sheet(id);
        self.model.delete_columns(sheet, column as i32, 1)?;
        self.unread_follow(id, |is_row, line, end| match is_row {
            true => Some(line),
            false => deleted(line, column, 1, end),
        });
        self.table_mut(id)?.columns.remove(column as usize - 1);
        self.record(id, LineOp::DeleteColumn { at: column });
        if let Some(item) = old.formula {
            self.remove_item(item);
        }
        if let Some(rules) = self.rules_of_columns(id) {
            let of = Some(old.name.to_lowercase());
            rules.retain(|rule| rule.of.as_ref().map(|of| of.to_lowercase()) != of);
        }
        self.doc_mut()
            .spans
            .retain(|(of, first, last)| *of != id || (*first != old.key && *last != old.key));
        self.define_names();
        self.type_again(again);
        self.drop_lost_items(id);
        Ok(())
    }

    /// Puts whole columns before another one, and what refers to them goes on doing so.
    /// Gives where the first of them is now.
    pub fn move_columns(&mut self, id: Id, first: u32, count: u32, before: u32) -> Result<u32> {
        let columns = self.section(id)?.size().1;
        let Some(by) = distance(first, count, before, (1, columns))? else {
            return Ok(first);
        };
        self.check_lines_move(id, false, first, count, by)?;
        let sheet = self.sheet(id);
        if self.section(id)?.table().is_some() {
            self.model
                .move_columns_action(sheet, first as i32, count as i32, by)?;
            self.unread_follow(id, |is_row, line, _| {
                Some(if is_row {
                    line
                } else {
                    moved(line, first, count, by)
                })
            });
            let from = first as usize - 1;
            let to = (from as i32 + by) as usize;
            let table = self.table_mut(id)?;
            let moved: Vec<_> = table.columns.drain(from..from + count as usize).collect();
            table.columns.splice(to..to, moved);
            self.record_move(id, false, first, count, to as u32 + 1);
            return Ok(to as u32 + 1);
        }
        let place = |line: u32| moved(line, first, count, by);
        let (low, high) = passed(first, count, by);
        let of = |cols: &[Col], number: i32| {
            let col = cols.iter().find(|c| c.min <= number && number <= c.max);
            col.cloned()
        };
        let cols = &self.worksheet(id).cols;
        let kept: Vec<_> = (low..=high).map(|at| (at, of(cols, at as i32))).collect();
        let held = self.hold_rules(id, false);
        self.model
            .move_columns_action(sheet, first as i32, count as i32, by)
            .map_err(|_| SPLIT)?;
        self.unread_follow(id, |is_row, line, _| {
            Some(if is_row { line } else { place(line) })
        });
        self.release_rules(held, |is_row, line, _| {
            Some(if is_row { line } else { place(line) })
        });
        for (at, kept) in kept {
            let number = place(at) as i32;
            self.set_col(sheet as usize, number, |col| {
                *col = match kept {
                    Some(kept) => Col {
                        min: number,
                        max: number,
                        ..kept
                    },
                    None => Col {
                        custom_width: false,
                        hidden: false,
                        style: None,
                        outline: Outline::default(),
                        ..*col
                    },
                };
            });
        }
        self.record_move(id, false, first, count, place(first));
        Ok(place(first))
    }

    /// The same for the rows of a grid, or the records of a table.
    pub fn move_rows(&mut self, id: Id, first: u32, count: u32, before: u32) -> Result<u32> {
        let section = self.section(id)?;
        let is_table = section.table().is_some();
        let bounds = (if is_table { 2 } else { 1 }, section.size().0);
        let Some(by) = distance(first, count, before, bounds)? else {
            return Ok(first);
        };
        self.check_lines_move(id, true, first, count, by)?;
        let sheet = self.sheet(id);
        let place = |line: u32| moved(line, first, count, by);
        let held = self.hold_rules(id, true);
        self.model
            .move_rows_action(sheet, first as i32, count as i32, by)
            .map_err(|_| SPLIT)?;
        self.unread_follow(id, |is_row, line, _| {
            Some(if is_row { place(line) } else { line })
        });
        self.release_rules(held, |is_row, line, _| {
            Some(if is_row { place(line) } else { line })
        });
        if is_table {
            self.move_answers(id, |row| Some(place(row)));
            self.calculate_records(id, Some(passed(first, count, by)));
        }
        self.record_move(id, true, first, count, place(first));
        Ok(place(first))
    }

    /// Whether lines can go away without taking something apart.
    fn check_lines_move(
        &self,
        id: Id,
        is_row: bool,
        first: u32,
        count: u32,
        by: i32,
    ) -> Result<()> {
        let section = self.section(id)?;
        if section.words().is_some() {
            return Err("a text has no rows or columns".into());
        }
        if matches!(section.kind, Kind::Report(_)) {
            return Err("a report has the order that its question gives".into());
        }
        let (low, high) = passed(first, count, by);
        let last = first + count - 1;
        let (from, to) = if by > 0 {
            (last + 1, high)
        } else {
            (low, first - 1)
        };
        let stays_whole = |start: u32, end: u32| {
            end < low
                || start > high
                || (start >= first && end <= last)
                || (start >= from && end <= to)
        };
        let span = |cells: &Cells| match is_row {
            true => (cells.row, cells.last_row),
            false => (cells.column, cells.last_column),
        };
        let is_whole = |cells: &Cells| {
            let (start, end) = span(cells);
            stays_whole(start, end)
        };
        if !self.merges(id).iter().all(is_whole) {
            return Err("take apart the joined cells first".into());
        }
        let varies = section.grid().into_iter().flat_map(|grid| &grid.varies);
        // Their formula is above them and at their left.
        let mut results = varies.filter_map(|(results, _, _)| self.item_cells(*results, section));
        if !results.all(|cells| {
            let (start, end) = span(&cells);
            stays_whole(start.saturating_sub(1), end)
        }) {
            return Err("cells that show results for other inputs stay where they are".into());
        }
        Ok(())
    }

    /// The words yes and no in these cells of a grid are answers from now on.
    fn read_answers(&mut self, id: Id, cells: Cells) {
        let numbers = self.numbers();
        let sheet = self.sheet(id);
        for (row, column, cell) in self.cells_in(id, cells) {
            if cell.has_formula() {
                continue;
            }
            let value = self.value_of(&cell);
            let is_it = |is_yes: bool| {
                let word = numbers.words.yes_no(is_yes).to_lowercase();
                value
                    .as_text()
                    .is_some_and(|text| text.to_lowercase() == word)
            };
            let own = [true, false].into_iter().find(|is_yes| is_it(*is_yes));
            let answer = own.map(Input::Boolean).or_else(|| yes_or_no(&value));
            if let Some(answer) = answer
                && let Some(new) = self.cell_of(&answer, cell.get_style())
            {
                self.put(sheet, row, column, new);
            }
        }
    }

    /// The look of a column of a table or a report, over what it has.
    pub fn set_column_look(&mut self, id: Id, column: u32, change: &Look) -> Result<()> {
        let before = self.column_at(id, column)?.clone();
        let mut look = before.look.clone();
        look.extend(change);
        self.replace_column_look(id, column, tidy(&look))
    }

    /// The whole look of a column. Values that can be read as its new kind are.
    pub fn replace_column_look(&mut self, id: Id, column: u32, look: Look) -> Result<()> {
        let before = self.column_at(id, column)?.clone();
        self.change_column(id, column, |column| column.look = look.clone())?;
        if self.table(id).is_err() {
            return Ok(());
        }
        let sheet = self.sheet(id);
        let after = self.column_at(id, column)?.clone();
        let style = self.column_style(&look);
        let kinds = (before.typed().kind(), after.typed().kind());
        let last = self.table(id)?.records + 1;
        let mut with_marks: HashMap<i32, i32> = HashMap::new();
        for row in 2..=last {
            let data = &self.model.workbook.worksheets[sheet as usize].sheet_data;
            let Some(cell) = data.cell(row as i32, column as i32) else {
                continue;
            };
            let mut cell = cell.into_owned();
            if kinds.0 != kinds.1 && !after.is_calculated() && !cell.has_formula() {
                let input = self.value_of(&cell);
                let text = match input {
                    Input::Text(text) => text,
                    Input::Number(number, _) if kinds.0.is_date() || kinds.0 == Type::Percent => {
                        before.typed().write(&Input::Number(number, None))
                    }
                    input => input.write(),
                };
                let input = after.typed().read(&text);
                if let Some(new) = self.cell_of(&input, cell.get_style()) {
                    cell = new;
                }
            }
            let old = cell.get_style();
            let new = *with_marks.entry(old).or_insert_with(|| {
                let marks = self.look_at(old).marks();
                self.style_with_marks(style, marks)
            });
            cell.set_style(new);
            self.put(sheet, row, column, cell);
        }
        Ok(())
    }

    /// Gives a column one formula for all records, or makes it one to type in
    /// again, with the values it shows.
    pub fn set_column_formula(&mut self, id: Id, column: u32, formula: Option<&str>) -> Result<()> {
        let old = self.column_at(id, column)?.clone();
        let records = self.table(id)?.records;
        match formula {
            Some(formula) => {
                let words = Words::new(&self.doc);
                let formula = self.internal(&words, formula, At::Item(id));
                match old.formula {
                    Some(item) => self.set_item(item, &formula, false),
                    None => {
                        let item = self.add_item(&formula, false);
                        self.change_column(id, column, |column| {
                            column.formula = Some(item);
                            column.question = None;
                        })?;
                    }
                }
                self.calculate_records(id, None);
            }
            None => {
                let Some(item) = old.formula else {
                    return Ok(());
                };
                self.remove_item(item);
                let sheet = self.sheet(id);
                // It goes on being a column of numbers.
                let mut look = old.look.clone();
                if !self.receives && old.typed().kind() == Type::Text {
                    let data = &self.model.workbook.worksheets[sheet as usize].sheet_data;
                    let mut values = (2..=records + 1)
                        .filter_map(|row| data.cell(row as i32, column as i32))
                        .map(|cell| self.value_of(&cell))
                        .filter(|value| *value != Input::Empty)
                        .peekable();
                    if values.peek().is_some() && values.all(|v| matches!(v, Input::Number(..))) {
                        look.set_kind(Type::Number);
                    }
                }
                self.change_column(id, column, |column| {
                    column.formula = None;
                    column.look = look.clone();
                })?;
                let style = self.column_style(&look);
                let new = self.column_at(id, column)?.typed();
                if self.receives && records > 0 {
                    // The change says what they are now.
                    self.empty(
                        id,
                        Cells {
                            row: 2,
                            column,
                            last_row: records + 1,
                            last_column: column,
                        },
                    );
                }
                for row in 2..=records + 1 {
                    let data = &self.model.workbook.worksheets[sheet as usize].sheet_data;
                    let Some(cell) = data.cell(row as i32, column as i32) else {
                        continue;
                    };
                    let value = self.value_of(&cell);
                    let value = if new.kind() == Type::Text {
                        new.read(&value.write())
                    } else {
                        value
                    };
                    let cell = self
                        .cell_of(&value, style)
                        .unwrap_or(Cell::EmptyCell { s: style });
                    self.put(sheet, row, column, cell);
                }
            }
        }
        Ok(())
    }

    /// Puts the records of a table, or the rows of a grid between two, in order.
    pub fn sort(&mut self, id: Id, cells: Cells, keys: &[(u32, bool)]) -> Result<()> {
        let (cells, table) = self.rows_to_move(id, cells)?;
        let values: Vec<Vec<Input>> = keys
            .iter()
            .map(|(column, _)| {
                let index = column.saturating_sub(cells.column) as usize;
                let cells = table.iter().map(|row| row.get(index).cloned().flatten());
                cells
                    .map(|cell| cell.map_or(Input::Empty, |cell| self.value_of(&cell)))
                    .collect()
            })
            .collect();
        let mut order: Vec<usize> = (0..table.len()).collect();
        order.sort_by(|a, b| {
            let mut result = std::cmp::Ordering::Equal;
            for ((_, down), values) in keys.iter().zip(&values) {
                let (a, b) = (&values[*a], &values[*b]);
                // Empty cells are always last.
                result = match (a, b) {
                    (Input::Empty, Input::Empty) => std::cmp::Ordering::Equal,
                    (Input::Empty, _) => std::cmp::Ordering::Greater,
                    (_, Input::Empty) => std::cmp::Ordering::Less,
                    (a, b) if *down => compare(b, a),
                    (a, b) => compare(a, b),
                };
                if result.is_ne() {
                    break;
                }
            }
            result
        });
        self.put_in_order(id, cells, &table, &order)
    }

    /// Takes away the rows that say the same in these columns as one above them, and
    /// says how many there were. What is under them in a grid moves up.
    pub fn remove_duplicates(&mut self, id: Id, cells: Cells, columns: &[u32]) -> Result<u32> {
        let (cells, table) = self.rows_to_move(id, cells)?;
        let mut seen: HashSet<Vec<String>> = HashSet::new();
        let is_first = |row: &Vec<Option<Cell>>| {
            let values = columns.iter().map(|column| {
                let cell = row.get(column.saturating_sub(cells.column) as usize);
                match cell.cloned().flatten().map(|cell| self.value_of(&cell)) {
                    None | Some(Input::Empty) => String::new(),
                    Some(Input::Text(text)) => format!("t{}", text.trim().to_lowercase()),
                    Some(Input::Number(number, _)) => format!("n{number}"),
                    Some(other) => format!("o{}", other.write()),
                }
            });
            seen.insert(values.collect())
        };
        let firsts: Vec<bool> = table.iter().map(is_first).collect();
        let firsts = &firsts;
        let of = |first: bool| (0..table.len()).filter(move |row| firsts[*row] == first);
        let order: Vec<usize> = of(true).chain(of(false)).collect();
        let count = of(false).count() as u32;
        if count == 0 {
            return Ok(0);
        }
        self.put_in_order(id, cells, &table, &order)?;
        let row = cells.last_row + 1 - count;
        match self.section(id)?.table() {
            Some(_) => self.delete_records(id, row, count)?,
            None => self.clear(id, Cells { row, ..cells })?,
        }
        Ok(count)
    }

    /// Puts the parts of the texts of a column beside each other. It makes room for them
    /// where something is, and says how many columns they fill.
    pub fn split_text(&mut self, id: Id, cells: Cells, separator: &str) -> Result<u32> {
        let mut cells = self.inside(id, cells)?;
        let column = cells.column;
        cells.last_column = column;
        let is_table = self.section(id)?.table().is_some();
        if is_table {
            cells.row = cells.row.max(2);
            if self.column_at(id, column)?.is_calculated() {
                return Err("a formula fills this column, so its texts cannot be split".into());
            }
        }
        let parts = |text: &str| -> Vec<String> {
            let parts: Vec<&str> = match separator.trim().is_empty() && separator != "\t" {
                true => text.split_whitespace().collect(),
                false => text.split(separator).map(str::trim).collect(),
            };
            parts.into_iter().map(String::from).collect()
        };
        let mut rows = Vec::new();
        for row in cells.row..=cells.last_row {
            if matches!(self.input(id, row, column), Input::Formula(_)) {
                continue;
            }
            if let Input::Text(text) = self.value(id, row, column) {
                let parts = parts(&text);
                if parts.len() > 1 {
                    rows.push((row, parts));
                }
            }
        }
        let count = rows.iter().map(|(_, parts)| parts.len()).max().unwrap_or(1) as u32;
        if count == 1 {
            return Ok(1);
        }
        let input = |text: &String| match text.is_empty() {
            true => Input::Empty,
            false => Input::parse(text),
        };
        if is_table {
            for index in 1..count {
                let there = self.section(id)?.columns();
                let stem = there[column as usize - 1].name.clone();
                let is_taken = |name: &str| {
                    there
                        .iter()
                        .any(|column| column.name.to_lowercase() == name.to_lowercase())
                };
                let name = free_name(&stem, is_taken);
                self.add_column(id, column + index, Some(&name))?;
                // One in which all are numbers or dates is a column of them.
                let values = rows
                    .iter()
                    .filter_map(|(_, parts)| parts.get(index as usize));
                let values: Vec<Input> = values.map(input).collect();
                let kind = match values
                    .iter()
                    .all(|value| matches!(value, Input::Number(..)))
                {
                    true if values.iter().all(is_date) => Some(Type::Date),
                    true => Some(Type::Number),
                    false => None,
                };
                if let Some(kind) = kind {
                    let mut look = Look::default();
                    look.set_kind(kind);
                    self.set_column_look(id, column + index, &look)?;
                }
            }
        } else {
            let (last_row, columns) = (cells.last_row, self.grid(id)?.columns);
            let mut beside = (cells.row..=last_row).flat_map(|row| {
                (column + 1..=(column + count - 1).min(columns)).map(move |at| (row, at))
            });
            if beside.any(|(row, at)| self.is_filled(id, row, at)) {
                self.insert_columns(id, column + 1, count - 1)?;
            } else if column + count - 1 > columns {
                self.insert_columns(id, columns + 1, column + count - 1 - columns)?;
            }
        }
        for (row, parts) in rows {
            for (at, part) in (column..).zip(&parts) {
                let input = match is_table {
                    true => self.column_at(id, at)?.typed().read(part),
                    false => input(part),
                };
                self.set_input(id, row, at, input)?;
            }
        }
        Ok(count)
    }

    /// The cells whose rows can change places, with what is in them.
    pub(crate) fn rows_to_move(
        &self,
        id: Id,
        cells: Cells,
    ) -> Result<(Cells, Vec<Vec<Option<Cell>>>)> {
        let mut cells = self.inside(id, cells)?;
        if let Some(table) = self.section(id)?.table() {
            cells.row = cells.row.max(2);
            (cells.column, cells.last_column) = (1, table.columns.len() as u32);
        } else {
            self.grid(id)?;
            self.check_locks(id, cells)?;
        }
        if cells.row >= cells.last_row {
            return Ok((cells, Vec::new()));
        }
        let across = cells.last_column - cells.column + 1;
        let inside = |merge: &MergedCell| {
            merge.intersects(
                cells.row as i32,
                cells.column as i32,
                across as i32,
                (cells.last_row - cells.row + 1) as i32,
            )
        };
        if self.worksheet(id).merged_cells.iter().any(inside) {
            return Err("take apart the joined cells first".into());
        }
        let mut table: Vec<Vec<Option<Cell>>> = Vec::new();
        for row in cells.row..=cells.last_row {
            let data = &self.worksheet(id).sheet_data;
            let row = (cells.column..=cells.last_column)
                .map(|column| Some(data.cell(row as i32, column as i32)?.into_owned()));
            table.push(row.collect());
        }
        let array = |cell: &Option<Cell>| {
            matches!(
                cell,
                Some(
                    Cell::SpillCell { .. }
                        | Cell::ArrayFormula {
                            kind: ArrayKind::Cse,
                            ..
                        }
                )
            )
        };
        if table.iter().flatten().any(array) {
            return Err("a formula there fills several cells, so they cannot be sorted".into());
        }
        Ok((cells, table))
    }

    pub(crate) fn put_in_order(
        &mut self,
        id: Id,
        cells: Cells,
        table: &[Vec<Option<Cell>>],
        order: &[usize],
    ) -> Result<()> {
        let sheet = self.sheet(id);
        let across = cells.last_column - cells.column + 1;
        if order.iter().enumerate().all(|(new, old)| new == *old) {
            return Ok(());
        }
        let calculated: Vec<bool> = match &self.section(id)?.kind {
            Kind::Table(table) => table.columns.iter().map(Column::is_calculated).collect(),
            _ => vec![false; across as usize],
        };
        // The formulas are read before anything moves.
        let mut formulas = Vec::new();
        for (new, old) in order.iter().enumerate() {
            let (from, row) = (cells.row + *old as u32, cells.row + new as u32);
            for (index, cell) in table[*old].iter().enumerate() {
                let column = cells.column + index as u32;
                if let Some(cell) = cell
                    && cell.has_formula()
                    && !calculated[index]
                {
                    let text = self.raw_formula((id, from, column)).unwrap_or_default();
                    let at = |row: u32| CellReferenceIndex {
                        sheet,
                        row: row as i32,
                        column: column as i32,
                    };
                    let text =
                        self.model
                            .extend_copied_value(&format!("={text}"), &at(from), &at(row))?;
                    formulas.push((row, column, text[1..].to_string(), cell.get_style()));
                }
            }
        }
        // What a formula fills below these cells does not move with it.
        for (row, column) in cells.iter() {
            let worksheet = &mut self.model.workbook.worksheets[sheet as usize];
            worksheet.drop_spill(row as i32, column as i32)?;
        }
        for (new, old) in order.iter().enumerate() {
            let row = cells.row + new as u32;
            for (index, cell) in table[*old].iter().enumerate() {
                let column = cells.column + index as u32;
                match cell {
                    _ if calculated[index] => {}
                    Some(cell) if cell.has_formula() => {}
                    Some(cell) => self.put(sheet, row, column, cell.clone()),
                    None => {
                        let data = &mut self.model.workbook.worksheets[sheet as usize].sheet_data;
                        data.remove_cell(row as i32, column as i32);
                    }
                }
            }
        }
        for (row, column, text, style) in formulas {
            self.model
                .put_formula(sheet, row as i32, column as i32, &text, style)?;
        }
        let mut rows = vec![0; order.len()];
        for (new, old) in order.iter().enumerate() {
            rows[*old] = cells.row as i32 + new as i32;
        }
        let links = std::mem::take(&mut self.worksheet_mut(id).links);
        let links = links.into_iter().map(|((row, column), link)| {
            let is_inside = cells.contains(row as u32, column as u32);
            let row = if is_inside {
                rows[(row - cells.row as i32) as usize]
            } else {
                row
            };
            ((row, column), link)
        });
        self.worksheet_mut(id).links = links.collect();
        self.sort_followers(id, cells, order);
        if let Some(table) = self.section(id)?.table() {
            let first = cells.row as usize - 2;
            let mut all: Vec<u32> = (0..table.records).collect();
            for (new, old) in order.iter().enumerate() {
                all[first + new] = (first + old) as u32;
            }
            self.record(id, LineOp::Order(all));
        }
        let mut places = vec![0; order.len()];
        for (new, old) in order.iter().enumerate() {
            places[*old] = new as u32 + cells.row;
        }
        self.move_answers(id, |row| {
            let place = places.get(row.wrapping_sub(cells.row) as usize);
            Some(place.copied().unwrap_or(row))
        });
        Ok(())
    }

    /// What is about cells of one row goes with it.
    fn sort_followers(&mut self, id: Id, cells: Cells, order: &[usize]) {
        let Ok(section) = self.section(id) else {
            return;
        };
        let name = section.name.clone();
        let mut moves = Vec::new();
        let threads = self.doc.tabs.iter().flat_map(|tab| &tab.threads);
        let about = threads.filter_map(|thread| match thread.anchor {
            Anchor::Cells(of, item) if of == id => Some(item),
            _ => None,
        });
        let watched = self.watched_items();
        for item in about.chain(watched.filter(|item| self.is_about(*item, &name))) {
            if let Some(at) = self.item_cells(item, section)
                && at.row == at.last_row
                && (cells.row..=cells.last_row).contains(&at.row)
                && let Some(new) = order
                    .iter()
                    .position(|old| *old == (at.row - cells.row) as usize)
            {
                let row = cells.row + new as u32;
                let to = Cells {
                    row,
                    last_row: row,
                    ..at
                };
                moves.push((item, to));
            }
        }
        for (item, to) in moves {
            let text = fixed(&format!("{}!{}", quote(&name), Area::Cells(to)));
            self.set_item(item, &text, false);
        }
    }

    pub fn set_checks(&mut self, id: Id, checks: &[String]) -> Result<()> {
        let section = self.section(id)?;
        let is_grid = section.grid().is_some();
        let old = match &section.kind {
            Kind::Grid(grid) => grid.checks.clone(),
            Kind::Table(table) => table.checks.clone(),
            Kind::Text(_) | Kind::Report(_) | Kind::Charts(_) | Kind::Buttons(_) => {
                return Err("only a grid or a table has checks".into());
            }
        };
        let width = section.columns().len() as u32;
        for item in &old {
            self.remove_item(*item);
        }
        let words = Words::new(&self.doc);
        let new: Vec<i32> = checks
            .iter()
            .map(|check| {
                let check = check.trim().trim_start_matches('=');
                let check = self.internal(&words, check, At::Item(id));
                self.add_item(&check, is_grid)
            })
            .collect();
        if is_grid {
            self.grid_mut(id)?.checks = new;
            return Ok(());
        }
        let records = self.table(id)?.records;
        self.table_mut(id)?.checks = new;
        let data = &mut self.worksheet_mut(id).sheet_data;
        for row in 2..=records + 1 {
            for index in 0..old.len() as u32 {
                data.remove_cell(row as i32, (width + 1 + index) as i32);
            }
        }
        self.calculate_records(id, None);
        Ok(())
    }

    /// The checks of a section, as they are written.
    pub fn checks(&self, id: Id) -> Vec<String> {
        let words = Words::new(&self.doc);
        let checks = match self.section(id).map(|section| &section.kind) {
            Ok(Kind::Grid(grid)) => &grid.checks,
            Ok(Kind::Table(table)) => &table.checks,
            _ => return Vec::new(),
        };
        checks
            .iter()
            .map(|item| words.external(&self.item(*item), At::Item(id)))
            .collect()
    }

    /// The formula of a column, as it is written.
    pub fn column_formula(&self, id: Id, column: u32) -> Option<String> {
        let item = self.column_at(id, column).ok()?.formula?;
        Some(Words::new(&self.doc).external(&self.item(item), At::Item(id)))
    }

    // Names, lists and loops -----------------------------------------------------

    /// Gives a name to cells or to a formula. An empty formula takes it away.
    pub fn set_name(&mut self, id: Id, name: &str, formula: &str) -> Result<()> {
        let formula = formula.trim().trim_start_matches('=').trim();
        let lower = name.to_lowercase();
        let old = self.grid(id)?.names.iter();
        let old = old
            .clone()
            .position(|(name, _)| name.to_lowercase() == lower);
        if formula.is_empty() {
            let Some(index) = old else { return Ok(()) };
            let item = self.grid(id)?.names[index].1;
            let again = self.formulas_with(&[format!("_n{item}")], &[]);
            self.grid_mut(id)?.names.remove(index);
            self.remove_item(item);
            self.define_names();
            self.type_again(again);
            self.drop_lost_varies();
            return Ok(());
        }
        check_cell_name(name)?;
        let words = Words::new(&self.doc);
        let text = fixed(&self.internal(&words, formula, At::Item(id)));
        match old {
            Some(index) => {
                let item = self.grid(id)?.names[index].1;
                self.set_item(item, &text, false);
                self.grid_mut(id)?.names[index].0 = name.into();
                self.drop_lost_varies();
            }
            None => {
                let item = self.add_item(&text, false);
                self.grid_mut(id)?.names.push((name.into(), item));
                self.define_names();
                let again = self.formulas_with(&[], &[lower]);
                self.type_again(again);
            }
        }
        Ok(())
    }

    /// Gives a name another spelling, and what uses it follows.
    pub fn rename_name(&mut self, id: Id, name: &str, new: &str) -> Result<()> {
        check_cell_name(new)?;
        let find = |grid: &Grid, name: &str| {
            let name = name.to_lowercase();
            grid.names
                .iter()
                .position(|(there, _)| there.to_lowercase() == name)
        };
        let grid = self.grid(id)?;
        let index = find(grid, name).ok_or_else(|| format!("there is no name `{name}`"))?;
        if find(grid, new).is_some_and(|other| other != index) {
            return Err(format!("there is already a name `{new}`"));
        }
        self.grid_mut(id)?.names[index].0 = new.into();
        let again = self.formulas_with(&[], &[new.to_lowercase()]);
        self.type_again(again);
        Ok(())
    }

    /// The names of a grid with what they stand for.
    pub fn names(&self, id: Id) -> Vec<(String, String)> {
        let words = Words::new(&self.doc);
        let Ok(grid) = self.grid(id) else {
            return Vec::new();
        };
        let names = grid.names.iter();
        names
            .map(|(name, item)| {
                let text = words.external(&self.item(*item), At::Item(id));
                (name.clone(), crate::words::unfixed(&text))
            })
            .collect()
    }

    /// A list to choose from in these cells, or none.
    pub fn set_choice(&mut self, id: Id, area: Area, choice: Option<&str>) -> Result<()> {
        if self.section(id)?.grid().is_none() {
            let (rows, columns) = self.section(id)?.size();
            let cells = area
                .within(rows, columns)
                .ok_or("there are no such cells")?;
            for column in cells.column..=cells.last_column {
                let mut look = self.column_at(id, column)?.look.clone();
                look.remove(Attribute::In);
                match choice {
                    Some(choice) => look.set(Attribute::Choice, choice),
                    None => _ = look.remove(Attribute::Choice),
                }
                self.change_column(id, column, |column| column.look = look)?;
            }
            return Ok(());
        }
        let section = self.section(id)?;
        let name = section.name.clone();
        let (rows, columns) = section.size();
        let new = area
            .within(rows, columns)
            .ok_or("there are no such cells")?;
        // What is left of the lists that were there.
        let mut kept: Vec<(Area, String)> = Vec::new();
        let old = self.grid(id)?.choices.clone();
        for (item, choice) in &old {
            let Some(area) = area_of(&self.item(*item)) else {
                continue;
            };
            match area.within(rows, columns) {
                Some(cells) if cells.intersects(&new) => {
                    let mut left = BTreeMap::new();
                    for cell in cells.iter().filter(|(r, c)| !new.contains(*r, *c)) {
                        left.insert(cell, ());
                    }
                    let left = format::rectangles(left).into_iter();
                    kept.extend(left.map(|(cells, ())| (Area::Cells(cells), choice.clone())));
                }
                _ => kept.push((area, choice.clone())),
            }
        }
        if let Some(choice) = choice.filter(|choice| !choice.trim().is_empty()) {
            kept.push((area, choice.into()));
        }
        for (item, _) in old {
            self.remove_item(item);
        }
        let choices = kept
            .into_iter()
            .map(|(area, choice)| (self.area_item(&name, area), choice))
            .collect();
        self.grid_mut(id)?.choices = choices;
        Ok(())
    }

    /// What can be chosen in a cell.
    pub fn choices(&self, id: Id, row: u32, column: u32) -> Option<Vec<String>> {
        let section = self.section(id).ok()?;
        let text = match &section.kind {
            Kind::Grid(grid) => {
                let choice = grid.choices.iter().rev().find(|(item, _)| {
                    let cells = self.item_cells(*item, section);
                    cells.is_some_and(|cells| cells.contains(row, column))
                });
                choice?.1.clone()
            }
            _ if row == 1 => return None,
            _ => {
                if let Some(names) = self.names_to_choose(id, column) {
                    return Some(names);
                }
                let column = section.columns().get(column as usize - 1)?;
                column.look.get(Attribute::Choice)?.to_string()
            }
        };
        (text != Attribute::Choice.default()).then(|| self.choice_list(id, &text))
    }

    /// `Open, Paid`, or what cells or a column hold: `=Clients[Name]`.
    pub(crate) fn choice_list(&self, id: Id, text: &str) -> Vec<String> {
        let Some(formula) = text.trim().strip_prefix('=') else {
            let choices = text.split(',').map(|choice| choice.trim().to_string());
            return choices.filter(|choice| !choice.is_empty()).collect();
        };
        let words = Words::new(&self.doc);
        let formula = words.internal(formula.trim(), At::Item(id));
        let mut list = Vec::new();
        for (of, cells) in self.cells_of_sources(&formula, id) {
            for (_, _, cell) in self.cells_in(of, cells) {
                let text = match self.value_of(&cell) {
                    Input::Empty => continue,
                    Input::Text(text) => text,
                    input => input.write(),
                };
                if !list.contains(&text) {
                    list.push(text);
                }
            }
        }
        list
    }

    /// Says that a loop is intended in these cells, or that it is not.
    pub fn set_loop(&mut self, id: Id, cells: Cells, intended: bool) -> Result<()> {
        self.put_loop(id, cells, intended.then_some(None))
    }

    /// A loop with the value that it starts with, if it has one.
    pub(crate) fn put_loop(
        &mut self,
        id: Id,
        cells: Cells,
        new: Option<Option<f64>>,
    ) -> Result<()> {
        let cells = self.inside(id, cells)?;
        let name = self.section(id)?.name.clone();
        let old = self.grid(id)?.loops.clone();
        let mut kept = Vec::new();
        for (item, start) in old {
            let section = self.section(id)?;
            match self.item_cells(item, section) {
                Some(there) if there.intersects(&cells) => {
                    let mut left = BTreeMap::new();
                    for cell in there.iter().filter(|(r, c)| !cells.contains(*r, *c)) {
                        left.insert(cell, ());
                    }
                    self.remove_item(item);
                    for (cells, ()) in format::rectangles(left) {
                        kept.push((self.area_item(&name, Area::Cells(cells)), start));
                    }
                }
                _ => kept.push((item, start)),
            }
        }
        if let Some(start) = new {
            kept.push((self.area_item(&name, Area::Cells(cells)), start));
        }
        self.grid_mut(id)?.loops = kept;
        Ok(())
    }

    /// Makes cells show the formula in their corner for other values of one or
    /// two inputs.
    pub fn set_vary(
        &mut self,
        id: Id,
        cells: Cells,
        across: Option<&str>,
        down: Option<&str>,
    ) -> Result<()> {
        if cells.row < 2 || cells.column < 2 {
            return Err("it needs a row above it and a column on its left".into());
        }
        self.grow(id, cells.last_row, cells.last_column)?;
        self.unset_vary(id, cells)?;
        if across.is_none() && down.is_none() {
            return Ok(());
        }
        let mut input = |input: Option<&str>| -> Result<Option<i32>> {
            let Some(input) = input else {
                return Ok(None);
            };
            let mut look = Look::default();
            look.try_set(Attribute::Across, input)?;
            let item = self.input_item(input, id);
            let place = self.input_cell(item);
            let place = place.ok_or_else(|| format!("there is no cell `{input}` to vary"))?;
            if place.0 == id && cells.contains(place.1, place.2) {
                return Err("the inputs to vary are outside of the results".into());
            }
            Ok(Some(item))
        };
        let (across, down) = (input(across)?, input(down)?);
        self.unmerge(id, cells)?;
        self.clear(id, cells)?;
        let name = self.section(id)?.name.clone();
        let item = self.area_item(&name, Area::Cells(cells));
        self.grid_mut(id)?.varies.push((item, across, down));
        Ok(())
    }

    fn unset_vary(&mut self, id: Id, cells: Cells) -> Result<()> {
        let section = self.section(id)?;
        let sheet = self.sheet(id);
        let gone: Vec<(i32, Cells)> = self
            .grid(id)?
            .varies
            .iter()
            .filter_map(|(item, _, _)| Some((*item, self.item_cells(*item, section)?)))
            .filter(|(_, there)| there.intersects(&cells))
            .collect();
        for (item, there) in gone {
            self.grid_mut(id)?.varies.retain(|(of, _, _)| *of != item);
            for (row, column, cell) in self.cells_in(id, there) {
                let s = cell.get_style();
                self.put(sheet, row, column, Cell::EmptyCell { s });
            }
        }
        Ok(())
    }

    // Copying ----------------------------------------------------------------------

    /// Moves cells, and what refers to them goes on doing so.
    pub fn move_cells(
        &mut self,
        id: Id,
        cells: Cells,
        to: Id,
        (row, column): (u32, u32),
    ) -> Result<Cells> {
        self.grid(id)?;
        let cells = self.inside(id, cells)?;
        let target = cells.moved_to(row, column);
        if id == to && target == cells {
            return Ok(cells);
        }
        if self.section(to)?.grid().is_none() {
            // A table takes the values.
            let clip = self.copy(id, cells)?;
            let end = self.paste(to, target, &clip, What::Values.into())?.cells;
            self.clear(id, cells)?;
            return Ok(end);
        }
        // The results for other inputs stay with their inputs.
        let varies = |of: Id| -> Vec<Cells> {
            let (Ok(section), Ok(grid)) = (self.section(of), self.grid(of)) else {
                return Vec::new();
            };
            let varies = grid.varies.iter();
            varies
                .filter_map(|(results, _, _)| self.item_cells(*results, section))
                .collect()
        };
        let whole = |there: &Cells| cells.holds(there);
        let breaks = varies(id)
            .iter()
            .any(|results| results.intersects(&cells) && (id != to || !whole(results)))
            || varies(to)
                .iter()
                .any(|there| there.intersects(&target) && !(id == to && whole(there)));
        if breaks {
            return Err("cells that show results for other inputs stay where they are".into());
        }
        // Their formula is above them and at their left.
        let has_room = |there: &Cells| {
            row + there.row - cells.row > 1 && column + there.column - cells.column > 1
        };
        if !varies(id).iter().filter(|there| whole(there)).all(has_room) {
            return Err(
                "the results for other inputs need a row above them and a column on their left"
                    .into(),
            );
        }
        self.grow(to, target.last_row, target.last_column)?;
        let clip = self.copy(id, cells)?;
        let (from_name, to_name) = (
            self.section(id)?.name.clone(),
            self.section(to)?.name.clone(),
        );
        let went = |there: Cells| {
            whole(&there).then(|| {
                Went::To(there.moved_to(
                    row + there.row - cells.row,
                    column + there.column - cells.column,
                ))
            })
        };
        let moving = Moving {
            from: &from_name,
            to: &to_name,
            went: &went,
        };
        // The formulas elsewhere, before anything moves.
        let is_put = |place: Place| {
            place.0 == id && cells.contains(place.1, place.2)
                || place.0 == to && target.contains(place.1, place.2)
        };
        let following = self.following(id, &moving, &is_put);
        self.lift(id, cells)?;
        self.lift(to, target)?;
        self.clear_rules(to, target)?;
        self.put_down(to, target, &clip, &moving)?;
        self.follow(following)?;
        if id != to {
            self.give_items(id, to);
        }
        Ok(target)
    }

    /// The formulas that refer to cells that go elsewhere, as they will be. Those in the cells
    /// that `is_put` says are not among them.
    fn following(&self, id: Id, moving: &Moving<'_>, is_put: &dyn Fn(Place) -> bool) -> Following {
        let mut following = Following::default();
        for section in self.doc.sections() {
            // The formula of a rule is about each of its cells.
            let sizes: HashMap<Item, (u32, u32)> = section
                .grid()
                .iter()
                .flat_map(|grid| &grid.rules)
                .filter_map(|rule| {
                    let area = area_of(&self.item(rule.of))?;
                    let cells = area.within(MAX_ROWS, MAX_COLUMNS)?;
                    let more = (cells.last_row - cells.row, cells.last_column - cells.column);
                    Some((rule.when, more))
                })
                .collect();
            for item in section.items() {
                let text = self.item(item);
                let more = sizes.get(&item).copied().unwrap_or_default();
                if let Some(moved) = moving.formula_of(&text, "", "", more) {
                    let live = section
                        .grid()
                        .is_some_and(|grid| grid.checks.contains(&item));
                    following.items.push((item, moved, live));
                }
            }
            for (r, c, cell) in self.worksheet(section.id).sheet_data.cells() {
                let place = (section.id, r as u32, c as u32);
                if cell.has_formula()
                    && !is_put(place)
                    && let Some(text) = self.raw_formula(place)
                    && let Some(moved) = moving.formula(&text, &section.name, &section.name)
                {
                    following.cells.push((place, moved, cell.get_style()));
                }
            }
        }
        let threads = self.doc.tabs.iter().flat_map(|tab| &tab.threads);
        let about = threads.filter_map(|thread| match thread.anchor {
            Anchor::Cells(of, item) if of == id => Some(item),
            _ => None,
        });
        for item in about.chain(self.watched_items()) {
            if let Some(moved) = moving.formula(&self.item(item), "", "") {
                following.items.push((item, moved, false));
            }
        }
        following
    }

    /// Leaves nothing in cells, and no looks.
    fn lift(&mut self, id: Id, cells: Cells) -> Result<()> {
        self.unmerge(id, cells)?;
        self.clear(id, cells)?;
        self.change_styles(id, Area::Cells(cells), &|look, _, _| {
            *look = Look::default()
        })
    }

    /// Puts copied cells into empty ones, with what they refer to where it is now.
    fn put_down(&mut self, to: Id, at: Cells, clip: &Clip, moving: &Moving<'_>) -> Result<()> {
        let sheet = self.sheet(to);
        for (row, copied) in (at.row..).zip(&clip.rows) {
            for (column, copied) in (at.column..).zip(copied) {
                let look = copied.look.clone().unwrap_or_default();
                let style = self.style_index(&look);
                self.put_link(to, row, column, look.get(Attribute::Link));
                let (r, c) = (row as i32, column as i32);
                match &copied.input {
                    Input::Formula(text) => {
                        let moved = moving.formula(text, moving.from, moving.to);
                        let text = moved.as_ref().unwrap_or(text);
                        self.model.put_formula(sheet, r, c, text, style)?;
                    }
                    input => {
                        let cell = self.cell_of(input, style);
                        let cell = cell.unwrap_or(Cell::EmptyCell { s: style });
                        self.put(sheet, row, column, cell);
                    }
                }
            }
        }
        for merge in &clip.merges {
            let merge = merge.moved_to(merge.row + at.row - 1, merge.column + at.column - 1);
            self.merge(to, merge)?;
        }
        Ok(())
    }

    fn follow(&mut self, following: Following) -> Result<()> {
        for ((of, row, column), text, style) in following.cells {
            let sheet = self.sheet(of);
            self.model
                .put_formula(sheet, row as i32, column as i32, &text, style)?;
        }
        for (item, text, live) in following.items {
            self.set_item(item, &text, live);
        }
        // The formulas of the columns of tables are with the items.
        let tables = self
            .doc
            .sections()
            .filter(|section| section.table().is_some());
        let tables: Vec<Id> = tables.map(|section| section.id).collect();
        for table in tables {
            self.calculate_records(table, None);
        }
        Ok(())
    }

    /// Puts empty cells where these are, which go down with all that is below them, or to the
    /// right with all that is there. What refers to them follows.
    pub fn insert_cells(&mut self, id: Id, cells: Cells, down: bool) -> Result<()> {
        let band = self.band(id, cells, down)?;
        let count = if down { cells.rows() } else { cells.columns() };
        let (rows, columns) = self.section(id)?.size();
        // Looks alone do not make a grid larger.
        let mut last = 0;
        for (row, column, cell) in self.cells_in(id, band) {
            let (line, size) = if down { (row, rows) } else { (column, columns) };
            if !matches!(cell, Cell::EmptyCell { .. }) || line + count <= size {
                last = last.max(line);
            }
        }
        let start = if down { cells.row } else { cells.column };
        let went = |there: Cells| {
            let (first, end) = lines_in(there, cells, down).filter(|(_, end)| *end >= start)?;
            let first = if first >= start { first + count } else { first };
            Some(Went::To(there.with_lines(down, first, end + count)))
        };
        let rest = (last >= start).then(|| band.with_lines(down, start, last));
        self.shift(id, rest, &went)?;
        self.look_as_beside(id, cells, down)
    }

    /// Takes these cells away. What is below them goes up, or what is at their right goes left.
    pub fn delete_cells(&mut self, id: Id, cells: Cells, up: bool) -> Result<()> {
        let cells = self.inside(id, cells)?;
        let band = self.band(id, cells, up)?;
        let count = if up { cells.rows() } else { cells.columns() };
        let start = if up { cells.row } else { cells.column };
        let next = start + count;
        let is_cut = |merge: &Cells| {
            let (first, last) = merge.lines(up);
            merge.intersects(&band) && first < next && last >= next
        };
        if self.merges(id).iter().any(is_cut) {
            return Err(JOINED.into());
        }
        let things = self.hold_things(id);
        self.lift(id, cells)?;
        let went = |there: Cells| {
            let (first, last) = lines_in(there, cells, up).filter(|(_, last)| *last >= start)?;
            let first = deleted(first, start, count, End::First);
            let last = deleted(last, start, count, End::Last);
            Some(
                match first.zip(last).filter(|(first, last)| first <= last) {
                    Some((first, last)) => Went::To(there.with_lines(up, first, last)),
                    None => Went::Away,
                },
            )
        };
        let (_, last) = band.lines(up);
        let rest = (last >= next).then(|| band.with_lines(up, next, last));
        self.shift(id, rest, &went)?;
        self.release_things(id, things, up, start)?;
        self.drop_lost_items(id);
        Ok(())
    }

    /// These cells with all that is below them, or at their right, if all of it can move.
    fn band(&self, id: Id, cells: Cells, down: bool) -> Result<Cells> {
        let grid = self.grid(id)?;
        let end = if down { grid.rows } else { grid.columns };
        let (first, last) = cells.lines(down);
        let band = cells.with_lines(down, first, end.max(last));
        let is_split = |merge: &Cells| merge.intersects(&band) && !band.holds(merge);
        if self.merges(id).iter().any(is_split) {
            return Err(JOINED.into());
        }
        let shown = self.shown_only(self.section(id)?);
        if shown.iter().any(|there| there.intersects(&band)) {
            return Err("cells that show results for other inputs stay where they are".into());
        }
        self.check_locks(id, band)?;
        Ok(band)
    }

    fn shift(
        &mut self,
        id: Id,
        rest: Option<Cells>,
        went: &dyn Fn(Cells) -> Option<Went>,
    ) -> Result<()> {
        let name = self.section(id)?.name.clone();
        let moving = Moving {
            from: &name,
            to: &name,
            went,
        };
        let is_put = |place: Place| {
            place.0 == id && rest.is_some_and(|rest| rest.contains(place.1, place.2))
        };
        let following = self.following(id, &moving, &is_put);
        if let Some(rest) = rest
            && let Some(Went::To(target)) = went(rest)
        {
            self.grow(id, target.last_row, target.last_column)?;
            let clip = self.copy(id, rest)?;
            self.lift(id, rest)?;
            self.put_down(id, target, &clip, &moving)?;
        }
        self.follow(following)
    }

    /// Gives empty cells the looks of those above them, or at their left.
    fn look_as_beside(&mut self, id: Id, cells: Cells, above: bool) -> Result<()> {
        let sheet = self.sheet(id);
        for (row, column) in cells.iter() {
            let beside = match above {
                true => (cells.row - 1, column),
                false => (row, cells.column - 1),
            };
            if beside.0 == 0 || beside.1 == 0 {
                continue;
            }
            let style = self
                .worksheet(id)
                .get_style(beside.0 as i32, beside.1 as i32);
            let s = self.style_beside(sheet as usize, (row as i32, column as i32), style);
            if s != self.worksheet(id).get_style(row as i32, column as i32) {
                self.put(sheet, row, column, Cell::EmptyCell { s });
            }
        }
        Ok(())
    }

    /// The names, lists and comments of cells that are in another grid now.
    fn give_items(&mut self, from: Id, to: Id) {
        let Ok(name) = self.section(to).map(|section| section.name.clone()) else {
            return;
        };
        let is_there = |book: &Self, item: i32| match &pieces(&book.item(item))[..] {
            [Piece::Reference { sheet, .. }] => sheet.is_some_and(|sheet| unquote(sheet) == name),
            _ => false,
        };
        let Ok(grid) = self.grid(from).cloned() else {
            return;
        };
        let mut left = grid.clone();
        let mut given = Grid::default();
        // One that is taken there stays with the grid that has it.
        let taken: Vec<String> = match self.grid(to) {
            Ok(grid) => grid
                .names
                .iter()
                .map(|(name, _)| name.to_lowercase())
                .collect(),
            Err(_) => return,
        };
        left.names.retain(|(name, item)| {
            let there = is_there(self, *item) && !taken.contains(&name.to_lowercase());
            if there {
                given.names.push((name.clone(), *item));
            }
            !there
        });
        left.choices.retain(|(item, choice)| {
            let there = is_there(self, *item);
            if there {
                given.choices.push((*item, choice.clone()));
            }
            !there
        });
        left.unknown.retain(|(item, words)| {
            let there = is_there(self, *item);
            if there {
                given.unknown.push((*item, words.clone()));
            }
            !there
        });
        left.scales.retain(|(item, scale)| {
            let there = is_there(self, *item);
            if there {
                given.scales.push((*item, scale.clone()));
            }
            !there
        });
        left.rules.retain(|rule| {
            let there = is_there(self, rule.of);
            if there {
                given.rules.push(rule.clone());
            }
            !there
        });
        left.loops.retain(|(item, start)| {
            let there = is_there(self, *item);
            if there {
                given.loops.push((*item, *start));
            }
            !there
        });
        left.things.retain(|placed| {
            let there = is_there(self, placed.at);
            if there {
                given.things.push(placed.clone());
            }
            !there
        });
        if left != grid {
            if let Ok(grid) = self.grid_mut(from) {
                *grid = left;
            }
            if let Ok(grid) = self.grid_mut(to) {
                grid.names.extend(given.names);
                grid.choices.extend(given.choices);
                grid.unknown.extend(given.unknown);
                grid.scales.extend(given.scales);
                grid.rules.extend(given.rules);
                grid.loops.extend(given.loops);
                grid.things.extend(given.things);
            }
        }
        let moved: Vec<String> = self
            .doc
            .tabs
            .iter()
            .flat_map(|tab| &tab.threads)
            .filter(
                |thread| matches!(thread.anchor, Anchor::Cells(id, item) if id == from && is_there(self, item)),
            )
            .map(|thread| thread.id.clone())
            .collect();
        if moved.is_empty() {
            return;
        }
        let Some((tab, _)) = self.doc.place(to) else {
            return;
        };
        let doc = self.doc_mut();
        let mut threads = Vec::new();
        for tab in &mut doc.tabs {
            tab.threads.retain(|thread| {
                let moves = moved.contains(&thread.id);
                if moves {
                    let mut thread = thread.clone();
                    if let Anchor::Cells(id, _) = &mut thread.anchor {
                        *id = to;
                    }
                    threads.push(thread);
                }
                !moves
            });
        }
        doc.tabs[tab].threads.extend(threads);
    }

    /// Goes on with what cells hold into the ones next to them: a series, or the
    /// same formula. `to` is the whole range, with `from` at one of its ends.
    pub fn fill(&mut self, id: Id, from: Cells, to: Cells, how: Filling) -> Result<()> {
        self.grid(id)?;
        let from = self.inside(id, from)?;
        if !to.contains(from.row, from.column) || !to.contains(from.last_row, from.last_column) {
            return Err("start with the cells to go on from".into());
        }
        let down = to.last_row > from.last_row || to.row < from.row;
        let before = to.row < from.row || to.column < from.column;
        // What is filled is all but the cells to go on from.
        for (row, column) in to.iter().filter(|(r, c)| !from.contains(*r, *c)) {
            self.check_locks(id, Cells::cell(row, column))?;
        }
        self.grow(id, to.last_row, to.last_column)?;
        let clip = self.copy(id, from)?;
        let (lines, length, count) = if down {
            let new = if before {
                from.row - to.row
            } else {
                to.last_row - from.last_row
            };
            (
                from.last_column - from.column + 1,
                from.last_row - from.row + 1,
                new,
            )
        } else {
            let new = if before {
                from.column - to.column
            } else {
                to.last_column - from.last_column
            };
            (
                from.last_row - from.row + 1,
                from.last_column - from.column + 1,
                new,
            )
        };
        let sheet = self.sheet(id);
        for line in 0..lines {
            let at =
                |index: u32| -> (u32, u32) { if down { (index, line) } else { (line, index) } };
            let mut source: Vec<&Copied> = (0..length)
                .map(|index| {
                    let (row, column) = at(index);
                    &clip.rows[row as usize][column as usize]
                })
                .collect();
            if before {
                source.reverse();
            }
            let series = match how {
                Filling::Copy | Filling::Looks => None,
                Filling::Usual | Filling::Contents => self.series(&source, count as usize, false),
                Filling::GoOn => self.series(&source, count as usize, true),
                Filling::Series(series) => {
                    let Some(Input::Number(first, _)) = source.last().map(|last| &last.input)
                    else {
                        return Err("a series starts with a number or a date".into());
                    };
                    let next = (1..=count).map_while(|index| series.at(*first, index));
                    Some(next.map(|next| Input::Number(next, None)).collect())
                }
            };
            for index in 0..count {
                let which = index % length;
                let copied = source[which as usize];
                let place = |step: u32| -> (u32, u32) {
                    let (start, end) = if down {
                        (from.row, from.last_row)
                    } else {
                        (from.column, from.last_column)
                    };
                    let along = if before {
                        start - 1 - step
                    } else {
                        end + 1 + step
                    };
                    if down {
                        (along, from.column + line)
                    } else {
                        (from.row + line, along)
                    }
                };
                let (row, column) = place(index);
                if let (Filling::Series(_), Some(series)) = (how, &series)
                    && index as usize >= series.len()
                {
                    break;
                }
                let input = match &copied.input {
                    Input::Formula(formula) => {
                        let original = if before { length - 1 - which } else { which };
                        let (r, c) = at(original);
                        let at = |row: u32, column: u32| CellReferenceIndex {
                            sheet,
                            row: row as i32,
                            column: column as i32,
                        };
                        let text = self.model.extend_copied_value(
                            &format!("={formula}"),
                            &at(from.row + r, from.column + c),
                            &at(row, column),
                        )?;
                        let words = Words::new(&self.doc);
                        Input::Formula(words.external(&text[1..], At::Cell(id)))
                    }
                    _ => match &series {
                        Some(series) => series[index as usize].clone(),
                        None => copied.input.clone(),
                    },
                };
                let input = match input {
                    Input::Number(number, _) => Input::Number(number, None),
                    input => input,
                };
                if how != Filling::Looks {
                    self.put_input(id, row, column, input)?;
                }
                if how == Filling::Contents {
                    continue;
                }
                let look = copied.look.clone().unwrap_or_default();
                let mut own = tidy(&look);
                // A copy of a locked cell is free.
                own.remove(Attribute::Lock);
                let style = self.style_index(&own);
                self.make_cell(sheet as usize, row as i32, column as i32);
                let data = &mut self.model.workbook.worksheets[sheet as usize].sheet_data;
                if let Some(cell) = data.cell_mut(row as i32, column as i32) {
                    cell.set_style(style);
                }
                self.put_link(id, row, column, look.get(Attribute::Link));
            }
        }
        match how {
            Filling::Contents => Ok(()),
            _ => self.fill_rules(id, from, to),
        }
    }

    /// Goes on from the first ones of these cells with a series, down or to the right. If there
    /// is only one line of them it goes as far as the series does.
    pub fn fill_series(
        &mut self,
        id: Id,
        cells: Cells,
        down: bool,
        series: Series,
    ) -> Result<Cells> {
        let (first, last) = cells.lines(down);
        let from = cells.with_lines(down, first, first);
        let mut to = cells;
        if first == last {
            let Input::Number(start, _) = self.value(id, cells.row, cells.column) else {
                return Err("a series starts with a number or a date".into());
            };
            let most = if down { MAX_ROWS } else { MAX_COLUMNS } - first;
            let count = (1..=most).take_while(|index| series.at(start, *index).is_some());
            let count = count.count() as u32;
            if count == most {
                return Err("this series does not come to an end".into());
            }
            to = cells.with_lines(down, first, first + count);
        }
        self.fill(id, from, to, Filling::Series(series))?;
        Ok(to)
    }

    /// Fills the empty cells of a column from what is beside them, in the way of those that
    /// somebody wrote. `cells` are the rows, with all the columns that are read.
    pub fn fill_from_example(&mut self, id: Id, cells: Cells, column: u32) -> Result<u32> {
        let beside: Vec<u32> = (cells.column..=cells.last_column)
            .filter(|other| *other != column)
            .collect();
        let read = |book: &Self, row: u32| -> Vec<String> {
            let texts = beside
                .iter()
                .map(|column| book.shown_text(id, row, *column));
            texts.collect()
        };
        let (mut written, empty): (Vec<u32>, Vec<u32>) = (cells.row..=cells.last_row)
            .partition(|row| self.input(id, *row, column) != Input::Empty);
        if written.is_empty() {
            return Err("write the first one as it should be, and the others follow".into());
        }
        let find = |rows: &[u32]| {
            let examples = rows.iter().rev().take(20).rev();
            let examples =
                examples.map(|row| (read(self, *row), self.shown_text(id, *row, column)));
            Way::find(&examples.collect::<Vec<_>>())
        };
        let mut way = find(&written);
        // The first row can have the names of the columns.
        if way.is_none() && written.len() > 1 && written[0] == cells.row {
            written.remove(0);
            way = find(&written);
        }
        let Some(way) = way else {
            return Err(
                "it is not clear how these come from what is beside them, so write one more".into(),
            );
        };
        let is_number = |row: &u32| matches!(self.value(id, *row, column), Input::Number(..));
        let are_numbers = written.iter().all(is_number);
        let mut count = 0;
        for row in empty {
            let Some(text) = way.apply(&read(self, row)) else {
                continue;
            };
            let input = match are_numbers {
                true => Input::parse(&text),
                false => Input::Text(text),
            };
            self.set_input(id, row, column, input)?;
            count += 1;
        }
        Ok(count)
    }

    /// What goes on from these values, if they are a series.
    fn series(&self, source: &[&Copied], count: usize, from_one: bool) -> Option<Vec<Input>> {
        let numbers: Option<Vec<f64>> = source
            .iter()
            .map(|copied| match copied.input {
                Input::Number(number, _) => Some(number),
                _ => None,
            })
            .collect();
        if let Some(numbers) = numbers {
            let is_date = source.iter().all(|copied| {
                let format = copied.look.as_ref().and_then(|l| l.get(Attribute::Format));
                format.is_some_and(shows_a_date)
            });
            let last = *numbers.last()?;
            let next: Vec<f64> = if is_date {
                let dates: Vec<_> = numbers
                    .iter()
                    .filter_map(|number| format::date_of(number.floor() as i64))
                    .collect();
                if dates.len() < numbers.len() {
                    return None;
                }
                let month = |(year, month, _): (i32, u32, u32)| year * 12 + month as i32 - 1;
                let step = match dates[..] {
                    [_] => None,
                    [a, b, ..] => Some(month(b) - month(a)),
                    [] => return None,
                };
                let is_end = |(year, m, day): (i32, u32, u32)| day == days_in(year, m);
                let ends = dates.len() > 1 && dates.iter().all(|date| is_end(*date));
                let monthly = step.filter(|step| {
                    *step != 0
                        && dates
                            .windows(2)
                            .all(|pair| month(pair[1]) - month(pair[0]) == *step)
                        && (ends || dates.windows(2).all(|pair| pair[0].2 == pair[1].2))
                });
                match monthly {
                    Some(step) => {
                        let next = (1..=count as i32).map(|index| {
                            months_after(last, step * index, ends).unwrap_or_default()
                        });
                        next.collect()
                    }
                    None => {
                        let step = match numbers[..] {
                            [_] => 1.0,
                            [a, b, ..] => b - a,
                            [] => return None,
                        };
                        let same = |pair: &[f64]| pair[1] - pair[0] == step;
                        if !numbers.windows(2).all(same) {
                            return None;
                        }
                        (1..=count).map(|i| last + step * i as f64).collect()
                    }
                }
            } else {
                let step = match numbers[..] {
                    [_] if from_one => 1.,
                    [a, b, ..] => b - a,
                    _ => return None,
                };
                let close = |pair: &[f64]| {
                    (pair[1] - pair[0] - step).abs() <= 1e-9 * step.abs().max(pair[1].abs())
                };
                if !numbers.windows(2).all(close) {
                    return None;
                }
                (1..=count)
                    .map(|index| clean(last + step * index as f64))
                    .collect()
            };
            return Some(
                next.into_iter()
                    .map(|number| Input::Number(number, None))
                    .collect(),
            );
        }
        let texts: Option<Vec<String>> = source
            .iter()
            .map(|copied| match &copied.input {
                Input::Text(text) => Some(text.clone()),
                _ => None,
            })
            .collect();
        let next = self.model.continue_series(&texts?, count)?;
        Some(next.into_iter().map(Input::Text).collect())
    }

    // Sections and tabs ------------------------------------------------------------

    /// Puts a new section in a tab, before the block with this number.
    pub fn add_section(&mut self, tab: usize, block: usize, mut section: Written) -> Result<Id> {
        let wanted = section.name().to_string();
        check_name(&wanted)?;
        let taken = |name: &str| self.doc.named(name).is_some();
        if taken(&wanted) {
            let stem = wanted
                .trim_end_matches(|c: char| c.is_ascii_digit())
                .trim_end();
            let stem = if stem.is_empty() { &wanted } else { stem };
            let name = free_name(stem, taken);
            match &mut section {
                Written::Text(text) => text.name = name,
                Written::Grid(grid) => grid.name = name,
                Written::Table(table) => table.name = name,
                Written::Report(report) => report.name = name,
                Written::Charts(charts) => charts.name = name,
                Written::Buttons(buttons) => buttons.name = name,
            }
        }
        if tab >= self.doc.tabs.len() {
            return Err("there is no such sheet".into());
        }
        let id = self.new_sheet(section.name(), None);
        let new = Section::new(id, &section);
        let tab = &mut self.doc_mut().tabs[tab];
        let at = block.min(tab.blocks.len());
        tab.blocks.insert(at, Block::Section(Box::new(new)));
        tab.space_around(at);
        let fill = vec![(id, section)];
        self.fill_new(fill);
        Ok(id)
    }

    /// The file ends each line of text before a section.
    pub fn delete_section(&mut self, id: Id) -> Result<()> {
        let section = self.section(id)?.clone();
        let mut hidden = vec![format!("_q{id}")];
        if let Kind::Grid(grid) = &section.kind {
            hidden.extend(grid.names.iter().map(|(_, item)| format!("_n{item}")));
        }
        let again = self.formulas_with(&hidden, &[]);
        let (tab, block) = self.doc.place(id).ok_or("it is not there")?;
        self.unread_follow(id, |_, _, _| None);
        self.remove_sheet(&section);
        let tab = &mut self.doc_mut().tabs[tab];
        tab.take_block(block);
        tab.threads
            .retain(|thread| !matches!(thread.anchor, Anchor::Cells(of, _) if of == id));
        self.define_names();
        self.drop_lost_varies();
        self.type_again(again);
        Ok(())
    }

    pub fn rename_section(&mut self, id: Id, name: &str) -> Result<()> {
        let name = name.trim();
        check_name(name)?;
        let old = self.section(id)?.name.clone();
        if old == name {
            return Ok(());
        }
        if self.doc.named(name).is_some_and(|other| other.id != id) {
            return Err(format!("there is already a section called `{name}`"));
        }
        let sheet = self.sheet(id);
        self.model.name_sheet(sheet, name)?;
        self.change_questions(&old, None, name);
        self.rename_links(&old, name);
        self.rename_in_things(&old, name);
        self.doc_mut()
            .section_mut(id)
            .ok_or("it is not there")?
            .name = name.into();
        self.define_names();
        let mut again = self.formulas_with(&[], &[name.to_lowercase(), old.to_lowercase()]);
        // Those that could not be read, as with a report that has no answer, follow it too.
        let names = [(old, name.to_owned())];
        for again in &mut again {
            let (Again::Item(_, _, text) | Again::Cells(_, _, text)) = again;
            *text = with_names(text, &names);
        }
        self.type_again(again);
        Ok(())
    }

    /// A copy right after a section.
    pub fn duplicate_section(&mut self, id: Id) -> Result<Id> {
        let written = self.written(id)?;
        let (tab, block) = self.doc.place(id).ok_or("it is not there")?;
        let copy = self.add_section(tab, block + 1, written)?;
        self.copy_answers(id, copy);
        Ok(copy)
    }

    /// Moves a section before the block at a place of a tab, or to its end. The
    /// empty lines between sections stay between them.
    pub fn move_block(&mut self, from: (usize, usize), to: (usize, usize)) -> Result<()> {
        let doc = self.doc_mut();
        let block = doc.tabs.get(from.0).and_then(|tab| tab.blocks.get(from.1));
        let (Some(block), true) = (block.cloned(), to.0 < doc.tabs.len()) else {
            return Err("there is no such place".into());
        };
        let at = to.1.min(doc.tabs[to.0].blocks.len());
        let is_there = from.0 == to.0 && (at == from.1 || at == from.1 + 1);
        if is_there || matches!(block, Block::Space(_)) {
            return Ok(());
        }
        if let Block::Section(section) = &block
            && from.0 != to.0
        {
            let id = section.id;
            let mut moved = Vec::new();
            doc.tabs[from.0].threads.retain(|thread| {
                let moves = matches!(thread.anchor, Anchor::Cells(of, _) if of == id);
                if moves {
                    moved.push(thread.clone());
                }
                !moves
            });
            doc.tabs[to.0].threads.extend(moved);
        }
        // It is put there before it is taken away, so that the place is known.
        let there = &mut doc.tabs[to.0];
        let count = there.blocks.len();
        there.blocks.insert(at, block);
        there.space_around(at);
        let more = there.blocks.len() - count;
        let is_before = from.0 == to.0 && at < from.1;
        let was = from.1 + if is_before { more } else { 0 };
        doc.tabs[from.0].take_block(was);
        Ok(())
    }

    /// Someone corrects what cannot be read.
    pub fn write_broken(&mut self, tab: usize, block: usize, text: &str) -> Result<()> {
        self.check_broken(tab, block)?;
        let mut whole = String::new();
        for index in 0..self.doc.tabs[tab].blocks.len() {
            if index == block {
                whole += text;
            } else {
                whole += &self.block_text(tab, index)?;
            }
        }
        self.set_tab_text(tab, &whole)
    }

    pub fn delete_broken(&mut self, tab: usize, block: usize) -> Result<()> {
        self.check_broken(tab, block)?;
        self.doc_mut().tabs[tab].take_block(block);
        Ok(())
    }

    fn check_broken(&self, tab: usize, block: usize) -> Result<()> {
        let there = self.doc.tabs.get(tab).and_then(|tab| tab.blocks.get(block));
        match there {
            Some(Block::Broken(..)) => Ok(()),
            _ => Err("everything there can be read".into()),
        }
    }

    /// The formula that a column has in each of these rows, with the names of
    /// the columns for the cells of its row. None if it reads other cells of
    /// the grid.
    fn record_formula(
        &self,
        id: Id,
        cells: Cells,
        rows: std::ops::RangeInclusive<u32>,
        column: u32,
        columns: &[format::Column],
    ) -> Option<String> {
        let sheet = self.worksheet(id);
        let first = *rows.start();
        let shared = |row: u32| match sheet.cell(row as i32, column as i32).as_deref() {
            Some(Cell::CellFormula { f, .. }) => Some(*f),
            _ => None,
        };
        let one = shared(first)?;
        if !rows.into_iter().all(|row| shared(row) == Some(one)) {
            return None;
        }
        let Input::Formula(formula) = self.input(id, first, column) else {
            return None;
        };
        let mut text = String::new();
        for piece in pieces(&formula) {
            match piece {
                Piece::Reference {
                    sheet: None,
                    cells: read,
                } => {
                    let read = Cells::parse(&read.replace('$', ""))?;
                    let is_of_record =
                        read.is_single() && read.row == first && cells.contains(first, read.column);
                    if !is_of_record {
                        return None;
                    }
                    let name = &columns[(read.column - cells.column) as usize].name;
                    text += &format!("[{name}]");
                }
                Piece::Name(_) | Piece::Column { table: None, .. } => return None,
                piece => text += &piece.to_string(),
            }
        }
        Some(text)
    }

    /// What a formula adds up its column with, such as `=SUM(B2:B9)` in `B10`.
    pub fn total_in(&self, id: Id, row: u32, column: u32) -> Option<&'static str> {
        let Input::Formula(formula) = self.input(id, row, column) else {
            return None;
        };
        let (function, rest) = formula.split_once('(')?;
        let cells = Cells::parse(&rest.strip_suffix(')')?.replace('$', ""))?;
        let is_above = cells.column == column
            && cells.last_column == column
            && cells.row < cells.last_row
            && cells.last_row < row;
        let total = match &*function.to_uppercase() {
            "SUM" => "sum",
            "AVERAGE" => "average",
            "COUNT" | "COUNTA" => "count",
            "MIN" => "min",
            "MAX" => "max",
            _ => return None,
        };
        is_above.then_some(total)
    }

    /// What is behind the names of the columns of a table, and behind every second record.
    pub fn set_table_look(&mut self, id: Id, look: Look) -> Result<()> {
        self.table_mut(id)?.look = look;
        Ok(())
    }

    /// Makes a table of cells of a grid whose first row has the names.
    pub fn table_from(&mut self, id: Id, cells: Cells, name: &str) -> Result<Id> {
        self.grid(id)?;
        let totals: Vec<_> = (cells.column..=cells.last_column)
            .map(|column| self.total_in(id, cells.last_row, column))
            .collect();
        // A last row that only adds up is no record.
        let last_row = cells.last_row - u32::from(totals.iter().any(Option::is_some));
        let mut table = format::Table {
            name: name.into(),
            ..Default::default()
        };
        let mut names: HashSet<String> = HashSet::new();
        let has_names = (cells.column..=cells.last_column)
            .any(|column| matches!(self.value(id, cells.row, column), Input::Text(_)));
        for column in cells.column..=cells.last_column {
            let heading = match has_names {
                true => self.shown_text(id, cells.row, column),
                false => String::new(),
            };
            let clean: String = heading
                .chars()
                .map(|c| {
                    if c.is_control() || "\\/*?:[]{}|=!\"@#".contains(c) {
                        ' '
                    } else {
                        c
                    }
                })
                .take(28)
                .collect();
            let clean = clean.trim_matches([' ', '\'']).to_string();
            let clean = if clean.is_empty() {
                "Column".into()
            } else {
                clean
            };
            let heading = if names.contains(&clean.to_lowercase()) {
                free_name(&clean, |name| names.contains(&name.to_lowercase()))
            } else {
                clean
            };
            names.insert(heading.to_lowercase());
            let values: Vec<Input> = (cells.row + u32::from(has_names)..=last_row)
                .map(|row| {
                    let cell = self.worksheet(id).cell(row as i32, column as i32);
                    cell.map_or(Input::Empty, |cell| self.value_of(&cell))
                })
                .collect();
            let filled = values.iter().filter(|value| **value != Input::Empty);
            let mut look = Look::default();
            let count = filled.clone().count();
            if count > 0
                && filled
                    .clone()
                    .all(|value| matches!(value, Input::Number(..)))
            {
                let formats: HashSet<Option<String>> = filled
                    .clone()
                    .map(|value| match value {
                        Input::Number(_, format) => format.clone(),
                        _ => None,
                    })
                    .collect();
                let one = (formats.len() == 1).then(|| formats.into_iter().next().flatten());
                match one.flatten() {
                    Some(format) if shows_a_date(&format) => {
                        look.set_kind(Type::Date);
                        if format != format::DATE_FORMAT {
                            look.set(Attribute::Format, &format);
                        }
                    }
                    format => {
                        look.set_kind(Type::Number);
                        if let Some(format) = format {
                            look.set(Attribute::Format, &format);
                        }
                    }
                }
            } else if count > 0
                && filled
                    .clone()
                    .all(|value| matches!(value, Input::Boolean(_)))
            {
                look.set_kind(Type::YesNo);
            }
            if let Some(total) = totals[(column - cells.column) as usize] {
                look.set(Attribute::Total, total);
            }
            let column = format::Column {
                name: heading,
                look,
                ..Default::default()
            };
            table.records.resize(values.len(), Vec::new());
            for (record, value) in table.records.iter_mut().zip(values) {
                record.push(match (&value, column.kind()) {
                    (Input::Empty | Input::Text(_), _) => value,
                    (_, Type::Text) => Input::Text(value.write()),
                    _ => value,
                });
            }
            table.columns.push(column);
        }
        // One formula for all records stays one.
        let first = cells.row + u32::from(has_names);
        let formulas: Vec<Option<String>> = (cells.column..=cells.last_column)
            .map(|column| self.record_formula(id, cells, first..=last_row, column, &table.columns))
            .collect();
        for (column, formula) in table.columns.iter_mut().zip(&formulas) {
            if formula.is_some() {
                column.formula.clone_from(formula);
                if column.kind() == Type::Number {
                    column.look.remove(Attribute::Type);
                }
            }
        }
        for record in &mut table.records {
            let mut formulas = formulas.iter();
            record.retain(|_| formulas.next().is_some_and(Option::is_none));
        }
        table
            .records
            .retain(|record| record.iter().any(|value| *value != Input::Empty));
        let (tab, block) = self.doc.place(id).ok_or("it is not there")?;
        let whole = Cells {
            row: 1,
            column: 1,
            last_row: self.grid(id)?.rows,
            last_column: self.grid(id)?.columns,
        };
        let empty_around = self.cells_in(id, whole).iter().all(|(row, column, cell)| {
            cells.contains(*row, *column) || matches!(cell, Cell::EmptyCell { .. })
        });
        let new = self.add_section(tab, block + 1, Written::Table(table))?;
        if empty_around {
            self.delete_section(id)?;
        } else {
            self.clear(id, cells)?;
        }
        Ok(new)
    }

    pub fn add_tab(&mut self, at: usize, name: Option<&str>) -> Result<usize> {
        let taken = |name: &str| {
            let name = name.to_lowercase();
            self.doc
                .tabs
                .iter()
                .any(|tab| tab.name.to_lowercase() == name)
        };
        let name = match name.map(str::trim).filter(|name| !name.is_empty()) {
            Some(name) if !taken(name) => name.to_string(),
            Some(name) => free_name(name, taken),
            None => free_name("Sheet", taken),
        };
        let files: Vec<format::TabFile> = self
            .doc
            .tabs
            .iter()
            .map(|tab| format::TabFile {
                file: tab.file.clone(),
                ..Default::default()
            })
            .collect();
        let file = format::Package::file_for(&name, &files);
        let id = format::comment_id().map_err(|error| error.to_string())?;
        let doc = self.doc_mut();
        let at = at.min(doc.tabs.len());
        let key = doc.key();
        doc.tabs.insert(
            at,
            Tab {
                key,
                id,
                file,
                name,
                newline: "\n",
                blocks: Vec::new(),
                threads: Vec::new(),
                lost_answers: Default::default(),
            },
        );
        Ok(at)
    }

    pub fn rename_tab(&mut self, tab: usize, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err("give the sheet a name".into());
        }
        let lower = name.to_lowercase();
        let taken = self
            .doc
            .tabs
            .iter()
            .enumerate()
            .any(|(index, tab_)| index != tab && tab_.name.to_lowercase() == lower);
        if taken {
            return Err(format!("there is already a sheet called `{name}`"));
        }
        let tab = self
            .doc_mut()
            .tabs
            .get_mut(tab)
            .ok_or("there is no such sheet")?;
        tab.name = name.into();
        Ok(())
    }

    pub fn delete_tab(&mut self, tab: usize) -> Result<()> {
        if self.doc.tabs.len() < 2 {
            return Err("a file needs a sheet".into());
        }
        self.remove_tab(tab)
    }

    /// Takes a sheet away, also the last one, for which another one comes.
    pub(crate) fn remove_tab(&mut self, tab: usize) -> Result<()> {
        let there = self.doc.tabs.get(tab).ok_or("there is no such sheet")?;
        let ids: Vec<Id> = there.sections().map(|section| section.id).collect();
        for id in ids {
            self.delete_section(id)?;
        }
        self.doc_mut().tabs.remove(tab);
        Ok(())
    }

    pub fn move_tab(&mut self, from: usize, to: usize) -> Result<()> {
        let doc = self.doc_mut();
        if from >= doc.tabs.len() || to >= doc.tabs.len() {
            return Err("there is no such sheet".into());
        }
        let tab = doc.tabs.remove(from);
        doc.tabs.insert(to, tab);
        Ok(())
    }

    /// A copy of a tab right after it. Its sections get names of their own, and
    /// what they use of each other is that of the copy.
    pub fn duplicate_tab(&mut self, tab: usize) -> Result<usize> {
        let text = self.text(tab)?;
        let name = self.doc.tabs[tab].name.clone();
        let new = self.add_tab(tab + 1, Some(&name))?;
        let copies = self.add_texts(vec![(new, text)]);
        let first: Vec<Id> = self.doc.tabs[tab].sections().map(|s| s.id).collect();
        for (from, to) in first.into_iter().zip(copies) {
            self.copy_answers(from, to);
        }
        Ok(new)
    }

    /// Adds the sheets of another file at the end, and gives the key of the
    /// first one. What is called as something here gets another name.
    pub fn add_files(&mut self, files: &[format::TabFile]) -> Result<u32> {
        let mut texts = Vec::new();
        for file in files {
            let new = self.add_tab(self.doc.tabs.len(), Some(&file.name))?;
            texts.push((new, file.text.clone()));
        }
        let first = texts.first().ok_or("the file has no sheets")?.0;
        self.add_texts(texts);
        Ok(self.doc.tabs[first].key)
    }

    /// Writes texts in new tabs. The sections whose name is taken get another
    /// one, which all of the texts use then.
    fn add_texts(&mut self, texts: Vec<(usize, String)>) -> Vec<Id> {
        let mut parsed: Vec<_> = texts
            .iter()
            .map(|(new, text)| (*new, format::Tab::parse(text)))
            .collect();
        let mut names: Vec<(String, String)> = Vec::new();
        for section in parsed.iter().flat_map(|(_, tab)| tab.sections()) {
            let old = section.name().to_string();
            if self.doc.named(&old).is_none() {
                continue;
            }
            let stem = old
                .trim_end_matches(|c: char| c.is_ascii_digit())
                .trim_end();
            let stem = if stem.is_empty() { &old } else { stem };
            let taken = |name: &str| {
                self.doc.named(name).is_some()
                    || names.iter().any(|(_, new)| new.eq_ignore_ascii_case(name))
            };
            names.push((old.clone(), free_name(stem, taken)));
        }
        let mut fill = Vec::new();
        for (new, mut tab) in parsed.drain(..) {
            for part in &mut tab.parts {
                if let format::Part::Section(section, text) = part
                    && !names.is_empty()
                {
                    rename_within(section, &names);
                    *text = format::respell(text, &section.write("\n"), true);
                }
            }
            for part in tab.parts {
                let block = match part {
                    format::Part::Space(text) => Block::Space(text.into()),
                    format::Part::Broken(text, problem) => Block::Broken(text.into(), problem),
                    format::Part::Section(section, text) => {
                        let id = self.new_sheet(section.name(), None);
                        let mut block = Section::new(id, &section);
                        if let Written::Table(table) = &*section
                            && !table.miscounts.is_empty()
                        {
                            // Its records keep the places they have.
                            block.earlier = Some(text.into());
                            block.miscounts.clone_from(&table.miscounts);
                        }
                        fill.push((id, *section));
                        Block::Section(Box::new(block))
                    }
                };
                self.doc_mut().tabs[new].blocks.push(block);
            }
        }
        let added = fill.iter().map(|(id, _)| *id).collect();
        self.fill_new(fill);
        added
    }

    /// Replaces the names of a table, or of one of its columns, in questions.
    fn change_questions(&mut self, table: &str, column: Option<&str>, new: &str) {
        let doc = self.doc.clone();
        let mut changed = Vec::new();
        for section in doc.sections() {
            let Kind::Report(report) = &section.kind else {
                continue;
            };
            if report.note.is_some() {
                continue;
            }
            let mut is_whose = false;
            let sql = match column {
                None => rename_table_in(&report.sql, table, new),
                Some(column) => {
                    let words = question_words(&report.sql);
                    let reads =
                        |name: &str| words.iter().any(|word| word.eq_ignore_ascii_case(name));
                    if !reads(table) {
                        continue;
                    }
                    // Another table that it reads can have a column called so.
                    let other = doc.sections().any(|other| {
                        !other.name.eq_ignore_ascii_case(table)
                            && reads(&other.name)
                            && other
                                .columns()
                                .iter()
                                .any(|c| c.name.eq_ignore_ascii_case(column))
                    });
                    let sql = rename_column_in(&report.sql, table, column, new, !other);
                    // The answer calls it so, if the question does not still say
                    // the earlier name, as in `sum(Net) as Amount`.
                    let is_said = question_words(&sql)
                        .iter()
                        .any(|word| word.eq_ignore_ascii_case(column));
                    is_whose = !other && !is_said;
                    sql
                }
            };
            if is_whose || sql != report.sql {
                changed.push((section.id, sql, column.filter(|_| is_whose)));
            }
        }
        if column.is_none() {
            self.rename_in_searches(table, new);
        }
        for section in self.doc_mut().sections_mut() {
            match &mut section.kind {
                Kind::Report(crate::doc::Report {
                    note: Some(note), ..
                }) if column.is_none() => {
                    note.question = rename_section_in(&note.question, table, new);
                }
                Kind::Buttons(columns) => rename_buttons(columns, table, column, new),
                _ => {}
            }
        }
        for (id, sql, column) in changed {
            if let Some(Kind::Report(report)) = self
                .doc_mut()
                .section_mut(id)
                .map(|section| &mut section.kind)
            {
                report.sql = sql;
                let Some(column) = column else {
                    continue;
                };
                let names = report.looks.iter_mut().map(|(name, _)| name);
                let of_rules = report.rules.iter_mut();
                let names = names.chain(of_rules.filter_map(|rule| rule.of.as_mut()));
                for name in names.chain(&mut report.across) {
                    if name.eq_ignore_ascii_case(column) {
                        *name = new.into();
                    }
                }
                let rules: Vec<Item> = report.rules.iter().map(|rule| rule.when).collect();
                self.rename_in_conditions(id, &rules, column, new);
            }
        }
    }

    /// The conditions of a report call its column by the new name. They find it
    /// when the report has its answer again.
    pub(crate) fn rename_in_conditions(&mut self, id: Id, rules: &[Item], column: &str, new: &str) {
        let words = Words::new(&self.doc);
        for item in rules {
            let when = words.external(&self.item(*item), At::Item(id));
            let renamed = renamed(&when, column, new);
            if renamed != when {
                self.set_item(*item, &renamed, false);
            }
        }
    }
}

const JOINED: &str = "joined cells are in the way, so they have to be separated first";

/// Where cells went that a formula refers to.
enum Went {
    To(Cells),
    Away,
}

struct Moving<'a> {
    from: &'a str,
    to: &'a str,
    /// Nothing for cells that stay.
    went: &'a dyn Fn(Cells) -> Option<Went>,
}

/// The formulas of cells and of other things that refer to what moves.
#[derive(Default)]
struct Following {
    cells: Vec<(Place, String, i32)>,
    items: Vec<(Item, String, bool)>,
}

/// The rows of cells that are in the columns of others, or their columns if they are in their rows.
fn lines_in(there: Cells, of: Cells, rows: bool) -> Option<(u32, u32)> {
    let (first, last) = there.lines(!rows);
    let (from, to) = of.lines(!rows);
    (first >= from && last <= to).then(|| there.lines(rows))
}

impl Moving<'_> {
    /// The formula with its references to the cells that moved, if it has any.
    /// It was in one section and will be in another.
    fn formula(&self, formula: &str, was: &str, will: &str) -> Option<String> {
        self.formula_of(formula, was, will, (0, 0))
    }

    /// The same for one that goes along with so many more rows and columns of
    /// cells: a reference moves if what all of them read does.
    fn formula_of(
        &self,
        formula: &str,
        was: &str,
        will: &str,
        (more_rows, more_columns): (u32, u32),
    ) -> Option<String> {
        let mut changed = false;
        let mut text = String::with_capacity(formula.len());
        for piece in pieces(formula) {
            let Piece::Reference { sheet, cells } = piece else {
                text += &piece.to_string();
                continue;
            };
            let of = sheet.map_or(was.to_string(), unquote);
            let end = cells.rsplit(':').next().unwrap_or(cells);
            let down = if end.trim_start_matches('$').contains('$') {
                0
            } else {
                more_rows
            };
            let right = if end.starts_with('$') {
                0
            } else {
                more_columns
            };
            let there = match Area::parse(&cells.replace('$', "")) {
                Some(Area::Cells(there)) if of.eq_ignore_ascii_case(self.from) => Some(there),
                _ => None,
            };
            let went = there.and_then(|there| {
                let all = Cells {
                    last_row: there.last_row + down,
                    last_column: there.last_column + right,
                    ..there
                };
                Some((there, (self.went)(all)?))
            });
            let of = match &went {
                Some((_, Went::Away)) => {
                    changed = true;
                    text += "#REF!";
                    continue;
                }
                Some((_, Went::To(_))) => self.to.to_string(),
                None => of,
            };
            if of != will {
                text += &quote(&of);
                text.push('!');
            }
            let Some((there, Went::To(mut new))) = went else {
                changed |= was != will && sheet.is_none();
                text += cells;
                continue;
            };
            changed = true;
            if down > 0 {
                new.last_row = new.row + there.last_row - there.row;
            }
            if right > 0 {
                new.last_column = new.column + there.last_column - there.column;
            }
            let sides = cells.split(':').map(|side| {
                let plain = Cells::parse(&side.replace('$', "")).expect("it is a cell");
                let pick = |line, first, new_first, new_last| match line == first {
                    true => new_first,
                    false => new_last,
                };
                let row = pick(plain.row, there.row, new.row, new.last_row);
                let column = pick(plain.column, there.column, new.column, new.last_column);
                let fixed_column = if side.starts_with('$') { "$" } else { "" };
                let fixed_row = if side[1..].contains('$') { "$" } else { "" };
                format!(
                    "{fixed_column}{}{fixed_row}{row}",
                    format::column_name(column)
                )
            });
            text += &sides.collect::<Vec<_>>().join(":");
        }
        changed.then_some(text)
    }
}

impl Tab {
    /// Leaves a blank line before and after a section, for who reads the file.
    fn space_around(&mut self, at: usize) {
        let newline = self.newline;
        match self.blocks.get(at + 1) {
            Some(Block::Space(_)) | None => {}
            Some(_) => self.blocks.insert(at + 1, Block::Space(newline.into())),
        }
        if at == 0 {
            return;
        }
        match &mut self.blocks[at - 1] {
            Block::Space(text) if text.ends_with('\n') => {}
            Block::Space(text) => *text = format!("{text}{newline}").into(),
            _ => self.blocks.insert(at, Block::Space(newline.into())),
        }
    }

    /// Takes a block away, and one of the empty lines around it.
    pub(crate) fn take_block(&mut self, at: usize) {
        self.blocks.remove(at);
        self.close_gap(at);
        self.join_spaces(at);
    }

    /// One of the empty lines around a section goes with it.
    pub(crate) fn close_gap(&mut self, at: usize) {
        let has_line = match at.checked_sub(1).map(|before| &self.blocks[before]) {
            Some(Block::Space(text)) => {
                let text = text.replace("\r\n", "\n");
                text == "\n" || text.ends_with("\n\n")
            }
            Some(_) => false,
            None => true,
        };
        // Nothing comes after it.
        if at == self.blocks.len() {
            if let (true, Some(Block::Space(text))) = (has_line, self.blocks.last()) {
                let rest = text.strip_suffix("\r\n").or(text.strip_suffix('\n'));
                match rest.unwrap_or(text) {
                    "" => _ = self.blocks.pop(),
                    rest => self.blocks[at - 1] = Block::Space(rest.into()),
                }
            }
            return;
        }
        if let (true, Some(Block::Space(text))) = (has_line, self.blocks.get(at)) {
            let rest = text.strip_prefix("\r\n").or(text.strip_prefix('\n'));
            match rest.unwrap_or(text) {
                "" => _ = self.blocks.remove(at),
                rest => self.blocks[at] = Block::Space(rest.into()),
            }
        }
    }

    /// Makes one of the empty lines that are neighbours.
    pub(crate) fn join_spaces(&mut self, at: usize) {
        for index in [at, at.wrapping_sub(1)] {
            if let (Some(Block::Space(a)), Some(Block::Space(b))) = (
                self.blocks.get(index),
                self.blocks.get(index.wrapping_add(1)),
            ) {
                let mut whole = a.to_string();
                if !whole.is_empty() && !whole.ends_with('\n') && !b.is_empty() {
                    whole += self.newline;
                }
                whole += b;
                self.blocks[index] = Block::Space(whole.into());
                self.blocks.remove(index + 1);
            }
        }
    }
}

/// `Payments 2`, the first that is free.
pub(crate) fn free_name(stem: &str, taken: impl Fn(&str) -> bool) -> String {
    let short: String = stem.chars().take(26).collect();
    let short = short.trim_end();
    (2..)
        .map(|number| format!("{short} {number}"))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

pub(crate) fn check_cell_name(name: &str) -> Result<()> {
    let start = name.chars().next();
    let good = start.is_some_and(|c| c.is_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'))
        && !matches!(Area::parse(name), Some(Area::Cells(_)))
        && !name.eq_ignore_ascii_case("true")
        && !name.eq_ignore_ascii_case("false");
    if good {
        Ok(())
    } else {
        Err(format!(
            "`{name}` cannot be a name: use letters, digits, `_` and `.`, and not the name of a cell"
        ))
    }
}

/// A formula that fills cells above and below the place of new rows.
struct Fill {
    column: u32,
    first: u32,
    last: u32,
    /// The formula of the row above, if it reads rows among those that it fills.
    neighbours: Option<String>,
}

/// Cells, as `$B2:B$5`, with other rows. Each comes with whether it is fixed.
fn with_rows(cells: &str, mut change: impl FnMut(u32, bool) -> u32) -> String {
    let mut changed = String::new();
    let mut rest = cells;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        changed += &rest[..start];
        let digits = &rest[start..];
        let end = digits.find(|c: char| !c.is_ascii_digit());
        let (row, after) = digits.split_at(end.unwrap_or(digits.len()));
        match row.parse() {
            Ok(row) => changed += &change(row, changed.ends_with('$')).to_string(),
            Err(_) => changed += row,
        }
        rest = after;
    }
    changed + rest
}

/// Without what says nothing.
pub(crate) fn tidy(look: &Look) -> Look {
    let mut tidy = look.clone();
    for (attribute, value) in look.iter() {
        if value == attribute.default() {
            tidy.remove(attribute);
        }
    }
    tidy
}

fn is_date(input: &Input) -> bool {
    matches!(input, Input::Number(_, Some(format)) if format == format::DATE_FORMAT)
}

fn compare(a: &Input, b: &Input) -> std::cmp::Ordering {
    let rank = |input: &Input| match input {
        Input::Number(..) => 0,
        Input::Text(_) | Input::Marked(_) | Input::Formula(_) => 1,
        Input::Boolean(_) => 2,
        Input::Error(_) => 3,
        Input::Empty => 4,
    };
    match (a, b) {
        (Input::Number(a, _), Input::Number(b, _)) => a.total_cmp(b),
        (Input::Text(a), Input::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        (Input::Boolean(a), Input::Boolean(b)) => a.cmp(b),
        _ => rank(a).cmp(&rank(b)),
    }
}

fn days_in(year: i32, month: u32) -> u32 {
    let next = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    match (
        format::date_serial(year, month, 1),
        format::date_serial(next.0, next.1, 1),
    ) {
        (Some(first), Some(last)) => (last - first) as u32,
        _ => 31,
    }
}

fn new_name(name: &str, names: &[(String, String)]) -> Option<String> {
    let name = unquote(name);
    let mut names = names.iter();
    let found = names.find(|(old, _)| old.eq_ignore_ascii_case(&name));
    found.map(|(_, new)| new.clone())
}

/// A formula with the new names of sections.
fn with_names(formula: &str, names: &[(String, String)]) -> String {
    let new = |name: &str| new_name(name, names);
    let pieces = pieces(formula).into_iter().map(|piece| match piece {
        Piece::Reference {
            sheet: Some(sheet),
            cells,
        } if new(sheet).is_some() => {
            format!("{}!{cells}", quote(&new(sheet).unwrap_or_default()))
        }
        Piece::NameOf(sheet, name) if new(sheet).is_some() => {
            format!("{}!{name}", quote(&new(sheet).unwrap_or_default()))
        }
        Piece::Column {
            table: Some(table),
            inside,
        } if new(table).is_some() => {
            format!("{}[{inside}]", quote(&new(table).unwrap_or_default()))
        }
        piece => piece.to_string(),
    });
    pieces.collect()
}

/// Changes the names of sections in the formulas of a copy.
fn rename_within(section: &mut Written, names: &[(String, String)]) {
    let new = |name: &str| new_name(name, names);
    let formula = |formula: &mut String| *formula = with_names(formula, names);
    let link = |look: &mut Look| {
        let to = look
            .get(Attribute::Link)
            .and_then(|link| link.strip_prefix('#'));
        if let Some(name) = to.and_then(new) {
            look.set(Attribute::Link, &format!("#{name}"));
        }
        if let Some(name) = look.get(Attribute::In).and_then(new) {
            look.set(Attribute::In, &name);
        }
    };
    let window = |thing: &mut slide_format::Thing| {
        thing.rename_places(&mut |place| {
            let now = new(place).unwrap_or_else(|| with_names(place, names));
            (now != place).then_some(now)
        });
    };
    match section {
        Written::Text(text) => text.name = new(&text.name).unwrap_or(text.name.clone()),
        Written::Charts(charts) => {
            charts.name = new(&charts.name).unwrap_or(charts.name.clone());
            charts.charts.iter_mut().for_each(window);
        }
        Written::Buttons(buttons) => {
            buttons.name = new(&buttons.name).unwrap_or(buttons.name.clone());
            for (old, new) in names {
                rename_buttons(&mut buttons.columns, old, None, new);
            }
        }
        Written::Grid(grid) => {
            grid.name = new(&grid.name).unwrap_or(grid.name.clone());
            grid.things.iter_mut().for_each(window);
            let fills = grid.fills.iter_mut().map(|(_, text)| text);
            fills
                .chain(grid.arrays.iter_mut().map(|(_, text)| text))
                .chain(grid.names.iter_mut().map(|(_, text)| text))
                .chain(&mut grid.checks)
                .chain(grid.rules.iter_mut().map(|rule| &mut rule.when))
                .for_each(formula);
            grid.looks.iter_mut().for_each(|(_, look)| link(look));
            for input in grid.cells.iter_mut().flatten() {
                if let Input::Formula(text) = input {
                    formula(text);
                }
            }
        }
        Written::Table(table) => {
            table.name = new(&table.name).unwrap_or(table.name.clone());
            let formulas = table.columns.iter_mut().filter_map(|c| c.formula.as_mut());
            formulas
                .chain(&mut table.checks)
                .chain(table.rules.iter_mut().map(|rule| &mut rule.when))
                .for_each(formula);
            if let Some(question) = &mut table.question {
                for (old, new) in names {
                    *question = rename_section_in(question, old, new);
                }
            }
            table
                .columns
                .iter_mut()
                .for_each(|column| link(&mut column.look));
            for input in table.records.iter_mut().flatten() {
                if let Input::Formula(text) = input {
                    formula(text);
                }
            }
        }
        Written::Report(report) => {
            report.name = new(&report.name).unwrap_or(report.name.clone());
            if let Some(note) = &mut report.note {
                for (old, new) in names {
                    note.question = rename_section_in(&note.question, old, new);
                }
            }
            for (old, new) in names {
                report.sql = rename_table_in(&report.sql, old, new);
            }
            let rules = report.rules.iter_mut();
            rules.for_each(|rule| formula(&mut rule.when));
            report.formula.iter_mut().for_each(formula);
            report.columns.iter_mut().for_each(|(_, look)| link(look));
        }
    }
}

/// A question in pieces: its words, and what is between them.
pub(crate) fn question_pieces(sql: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    let mut at = 0;
    while at < sql.len() {
        let rest = &sql[at..];
        let c = rest.chars().next().unwrap_or(' ');
        let until = |end: char| {
            let mut skip = false;
            let mut chars = rest.char_indices().skip(1).peekable();
            while let Some((index, c)) = chars.next() {
                if skip {
                    skip = false;
                    continue;
                }
                if c == end {
                    if chars.peek().is_some_and(|(_, next)| *next == end) {
                        skip = true;
                        continue;
                    }
                    return index + 1;
                }
            }
            rest.len()
        };
        let (length, word) = match c {
            '\'' => (until('\''), false),
            '"' => (until('"'), true),
            '`' => (until('`'), true),
            '[' => (rest.find(']').map_or(rest.len(), |end| end + 1), true),
            '-' if rest.starts_with("--") => (rest.find('\n').unwrap_or(rest.len()), false),
            '/' if rest.starts_with("/*") => {
                (rest.find("*/").map_or(rest.len(), |end| end + 2), false)
            }
            c if c.is_alphanumeric() || c == '_' => {
                let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'));
                (end.unwrap_or(rest.len()), !c.is_ascii_digit())
            }
            c => (c.len_utf8(), false),
        };
        parts.push((&rest[..length], word));
        at += length;
    }
    parts
}

fn unquote_word(word: &str) -> String {
    let inner = |quote: char| {
        word.strip_prefix(quote)
            .and_then(|word| word.strip_suffix(quote))
            .map(|word| word.replace(&format!("{quote}{quote}"), &quote.to_string()))
    };
    inner('"')
        .or_else(|| inner('`'))
        .or_else(|| Some(word.strip_prefix('[')?.strip_suffix(']')?.into()))
        .unwrap_or_else(|| word.into())
}

pub(crate) fn question_words(sql: &str) -> Vec<String> {
    let parts = question_pieces(sql).into_iter();
    parts
        .filter(|(_, word)| *word)
        .map(|(text, _)| unquote_word(text))
        .collect()
}

/// The tables that a question names.
pub(crate) fn question_tables(sql: &str) -> Vec<String> {
    let parts = question_pieces(sql);
    let uses = question_uses(&parts).into_iter();
    uses.filter(|(_, of)| *of == Use::Table)
        .map(|(index, _)| unquote_word(parts[index].0))
        .collect()
}

const SPLIT: &str = "a formula there fills several cells, which stay together";

/// How far lines go that are put before another one, if they go anywhere.
fn distance(first: u32, count: u32, before: u32, (from, to): (u32, u32)) -> Result<Option<i32>> {
    let end = first + count;
    if count == 0 || first < from || end > to + 1 || !(from..=to + 1).contains(&before) {
        return Err("those rows or columns are not there".into());
    }
    let by = match before {
        _ if (first..=end).contains(&before) => return Ok(None),
        before if before > end => before as i32 - end as i32,
        before => before as i32 - first as i32,
    };
    Ok(Some(by))
}

/// The first and the last line that are somewhere else after lines moved.
fn passed(first: u32, count: u32, by: i32) -> (u32, u32) {
    let last = first + count - 1;
    match by > 0 {
        true => (first, last + by.unsigned_abs()),
        false => (first - by.unsigned_abs(), last),
    }
}

/// Where a line is after lines moved.
fn moved(line: u32, first: u32, count: u32, by: i32) -> u32 {
    let (low, high) = passed(first, count, by);
    match line {
        line if line < low || line > high => line,
        line if (first..first + count).contains(&line) => line.saturating_add_signed(by),
        line if by > 0 => line - count,
        line => line + count,
    }
}

/// How a name is written in a question.
pub fn question_name(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !KEYWORDS.contains(&name.to_ascii_lowercase().as_str());
    if plain {
        name.into()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

/// The words of SQLite that cannot be a name as they are.
const KEYWORDS: &[&str] = &[
    "add",
    "all",
    "alter",
    "and",
    "as",
    "autoincrement",
    "between",
    "case",
    "check",
    "collate",
    "commit",
    "constraint",
    "create",
    "default",
    "deferrable",
    "delete",
    "distinct",
    "drop",
    "else",
    "escape",
    "except",
    "exists",
    "foreign",
    "from",
    "group",
    "having",
    "in",
    "index",
    "insert",
    "intersect",
    "into",
    "is",
    "isnull",
    "join",
    "limit",
    "not",
    "notnull",
    "nothing",
    "null",
    "on",
    "or",
    "order",
    "primary",
    "references",
    "returning",
    "select",
    "set",
    "table",
    "then",
    "to",
    "transaction",
    "union",
    "unique",
    "update",
    "using",
    "values",
    "when",
    "where",
];

/// What a word of a question is about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Table,
    /// A column, with the table that it is written with, by its piece.
    Column(Option<usize>),
    /// A name that the question gives.
    Alias,
}

/// The words of a question that are names, by their piece.
fn question_uses(parts: &[(&str, bool)]) -> Vec<(usize, Use)> {
    let mut uses = Vec::new();
    // Whether tables are named here, and the clause outside of parentheses.
    let (mut tables, mut clause) = (false, String::new());
    let mut outside = Vec::new();
    let mut last = String::new();
    let is_space = |text: &str| text.trim().is_empty() || text.starts_with("--");
    for (index, (text, word)) in parts.iter().enumerate() {
        if is_space(text) || text.starts_with("/*") {
            continue;
        }
        let lower = text.to_lowercase();
        let next = parts[index + 1..].iter().find(|(text, _)| !is_space(text));
        if !word {
            match *text {
                "(" => outside.push((tables, clause.clone())),
                ")" => (tables, clause) = outside.pop().unwrap_or_default(),
                _ => {}
            }
        } else if last == "." {
            // The table is two pieces before, without spaces.
            uses.push((index, Use::Column(index.checked_sub(2))));
        } else if KEYWORDS.contains(&lower.as_str()) {
            match lower.as_str() {
                "from" | "join" => tables = true,
                "as" => {}
                _ => tables = false,
            }
            if ["select", "from", "where", "group", "having", "order"].contains(&lower.as_str()) {
                clause.clone_from(&lower);
            }
        } else if next.is_some_and(|(text, _)| *text == ".") {
            uses.push((index, Use::Table));
        } else if last == "as" {
            uses.push((index, Use::Alias));
        } else if tables {
            let first = ["from", "join", ",", "("].contains(&last.as_str());
            uses.push((index, if first { Use::Table } else { Use::Alias }));
        } else if next.is_none_or(|(text, _)| *text != "(") {
            uses.push((index, Use::Column(None)));
            if clause == "order" {
                // It can be a name that the question gives.
                let name = unquote_word(text);
                let given = uses.iter().any(|(index, of)| {
                    *of == Use::Alias && unquote_word(parts[*index].0).eq_ignore_ascii_case(&name)
                });
                if given {
                    uses.pop();
                }
            }
        }
        last = lower;
    }
    uses
}

fn change_words(parts: &[(&str, bool)], new: &str, change: impl Fn(usize) -> bool) -> String {
    let parts = parts.iter().enumerate();
    parts
        .map(|(index, (text, _))| {
            if change(index) {
                question_name(new)
            } else {
                (*text).into()
            }
        })
        .collect()
}

pub(crate) fn rename_table_in(sql: &str, old: &str, new: &str) -> String {
    let parts = question_pieces(sql);
    let uses = question_uses(&parts);
    change_words(&parts, new, |index| {
        uses.contains(&(index, Use::Table))
            && unquote_word(parts[index].0).eq_ignore_ascii_case(old)
    })
}

/// The name of a column of a table. Without the name of its table it is only
/// changed if it is `sure` whose it is.
pub(crate) fn rename_column_in(sql: &str, table: &str, old: &str, new: &str, sure: bool) -> String {
    let parts = question_pieces(sql);
    let uses = question_uses(&parts);
    let is = |index: usize, name: &str| unquote_word(parts[index].0).eq_ignore_ascii_case(name);
    // What the question calls the table.
    let tables: Vec<usize> = uses
        .iter()
        .filter(|(index, of)| *of == Use::Table && is(*index, table))
        .map(|(index, _)| *index)
        .collect();
    let aliases: Vec<String> = uses
        .windows(2)
        .filter(|pair| tables.contains(&pair[0].0) && pair[1].1 == Use::Alias)
        .map(|pair| unquote_word(parts[pair[1].0].0))
        .collect();
    change_words(&parts, new, |index| {
        is(index, old)
            && uses.iter().any(|(at, of)| {
                *at == index
                    && match of {
                        Use::Column(Some(of)) => {
                            is(*of, table) || aliases.iter().any(|alias| is(*of, alias))
                        }
                        Use::Column(None) => sure,
                        _ => false,
                    }
            })
    })
}
