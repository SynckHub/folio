//! Places, names and formulas of one state, as another state has them.
//!
//! Both have what the change does to where things are. So everything that the change names is in
//! the first one, and what of it is in the second one is known by its key.

use std::collections::BTreeMap;

use sheet_format::{
    self as format, Area, Attribute, ButtonColumn, Cells, FoundRow, Input, Look, MAX_COLUMNS,
    MAX_ROWS, Section as Written,
};
use slide_format::Thing;

use super::{
    LookPatch,
    lines::{At as Place, Way},
    make::renames,
};
use crate::{
    answers::rename_in,
    buttons::rename_buttons,
    doc::{Doc, Id, Kind, Section},
    edit::{question_words, rename_column_in, rename_table_in},
    formula::{Piece, pieces, quote, unquote},
    notes::rename_section_in,
    rules::{End, corners, followed, formula_at},
    words::{At, Words},
};

/// What stands for cells that are gone.
const GONE: &str = "#REF!";

/// A column of a table with another name.
struct Column {
    /// The table, and its name in the second state.
    id: Id,
    table: String,
    old: String,
    new: String,
}

pub(super) struct Moved {
    pub from: Doc,
    pub to: Doc,
    words: [Words; 2],
    /// Of the sections in which something is somewhere else.
    ways: BTreeMap<Id, (Way, Way)>,
    sections: Vec<(String, String)>,
    columns: Vec<Column>,
    /// Everything is where it was, with the names it had.
    is_still: bool,
}

/// Where something of a report comes from only a book that calculates knows. So nothing of it is
/// used here, for all books to come to the same.
pub(super) fn without_answers(doc: &mut Doc) {
    for section in doc.sections_mut() {
        if let Kind::Report(report) = &mut section.kind {
            report.columns.clear();
            report.turned = None;
        }
    }
}

impl Moved {
    pub fn new(from: Doc, to: Doc) -> Self {
        let words = [Words::new(&from), Words::new(&to)];
        let mut ways = BTreeMap::new();
        let mut names = Vec::new();
        let mut columns = Vec::new();
        for old in from.sections() {
            let Some(new) = to.section(old.id) else {
                continue;
            };
            if old.kept.rows != new.kept.rows || old.kept.columns != new.kept.columns {
                let rows = Way::new(&old.kept.rows, &new.kept.rows);
                let columns = Way::new(&old.kept.columns, &new.kept.columns);
                ways.insert(old.id, (rows, columns));
            }
            if old.name != new.name {
                names.push((old.name.clone(), new.name.clone()));
            }
            let both = old.columns().iter().filter_map(|old| {
                let mut there = new.columns().iter();
                let new = there.find(|new| new.key == old.key)?;
                (new.name != old.name).then(|| (old.name.clone(), new.name.clone()))
            });
            let is_taken = |name: &str| {
                let mut columns = old.columns().iter().chain(new.columns());
                columns.any(|column| column.name.to_lowercase() == name.to_lowercase())
            };
            for (before, after) in renames(both, is_taken) {
                columns.push(Column {
                    id: old.id,
                    table: new.name.clone(),
                    old: before,
                    new: after,
                });
            }
        }
        let is_taken = |name: &str| from.named(name).or_else(|| to.named(name)).is_some();
        let sections = renames(names.into_iter(), is_taken);
        Self {
            is_still: ways.is_empty() && words[0] == words[1],
            sections,
            from,
            to,
            words,
            ways,
            columns,
        }
    }

    /// Both states of a section, by the name that it has in the first one.
    pub fn section(&self, name: &str) -> Option<(&Section, &Section)> {
        let from = self.from.named(name)?;
        Some((from, self.to.section(from.id)?))
    }

    // Places ------------------------------------------------------------------------------

    pub fn row(&self, id: Id, row: u32) -> Option<u32> {
        let row = self
            .ways
            .get(&id)
            .map_or(Some(row), |(rows, _)| rows.here(row));
        row.filter(|row| *row <= MAX_ROWS)
    }

    pub fn column(&self, id: Id, column: u32) -> Option<u32> {
        let way = self.ways.get(&id);
        let column = way.map_or(Some(column), |(_, columns)| columns.here(column));
        column.filter(|column| *column <= MAX_COLUMNS)
    }

    /// Where something is that stands before a row and a column.
    pub fn before(&self, id: Id, (row, column): (u32, u32)) -> (u32, u32) {
        match self.ways.get(&id) {
            Some((rows, columns)) => (rows.insertion(row), columns.insertion(column)),
            None => (row, column),
        }
    }

    /// The last one of the first so many lines, or nothing if none of them is there.
    pub fn end(&self, id: Id, is_row: bool, last: u32) -> u32 {
        let Some((rows, columns)) = self.ways.get(&id) else {
            return last;
        };
        let (way, most) = match is_row {
            true => (rows, MAX_ROWS),
            false => (columns, MAX_COLUMNS),
        };
        let place = match last {
            0 => Some(Place::Before(1)),
            last => way.place(last),
        };
        match place {
            Some(Place::Here(at)) => at.min(most),
            Some(Place::Before(at)) => (at - 1).min(most),
            None => last,
        }
    }

    /// Some cells as one block, with what was put between them.
    pub fn stretch(&self, id: Id, cells: Cells) -> Option<Cells> {
        let Some((rows, columns)) = self.ways.get(&id) else {
            return Some(cells);
        };
        let (row, last_row) = rows.stretch(cells.row, cells.last_row)?;
        let (column, last_column) = columns.stretch(cells.column, cells.last_column)?;
        let is_on_sheet = row <= MAX_ROWS && column <= MAX_COLUMNS;
        is_on_sheet.then_some(Cells {
            row,
            column,
            last_row: last_row.min(MAX_ROWS),
            last_column: last_column.min(MAX_COLUMNS),
        })
    }

    pub fn area(&self, id: Id, area: Area) -> Option<Area> {
        let Some((rows, columns)) = self.ways.get(&id) else {
            return Some(area);
        };
        match area {
            Area::Cells(cells) => self.stretch(id, cells).map(Area::Cells),
            Area::Rows { first, last } => {
                let (first, last) = rows.stretch(first, last)?;
                let last = last.min(MAX_ROWS);
                (first <= last).then_some(Area::Rows { first, last })
            }
            Area::Columns { first, last } => {
                let (first, last) = columns.stretch(first, last)?;
                let last = last.min(MAX_COLUMNS);
                (first <= last).then_some(Area::Columns { first, last })
            }
        }
    }

    /// Whole lines, without those that came between them.
    pub fn lines(&self, id: Id, area: Area) -> Vec<Area> {
        let Some((rows, columns)) = self.ways.get(&id) else {
            return vec![area];
        };
        let all = |way: &Way, first, last, most: u32| -> Vec<(u32, u32)> {
            let all = way.split(first, last).into_iter();
            let all = all.map(|(first, last, _)| (first, last.min(most)));
            all.filter(|(first, last)| first <= last).collect()
        };
        match area {
            Area::Rows { first, last } => {
                let all = all(rows, first, last, MAX_ROWS).into_iter();
                all.map(|(first, last)| Area::Rows { first, last })
                    .collect()
            }
            Area::Columns { first, last } => {
                let all = all(columns, first, last, MAX_COLUMNS).into_iter();
                all.map(|(first, last)| Area::Columns { first, last })
                    .collect()
            }
            Area::Cells(_) => vec![area],
        }
    }

    /// Where some cells are now, block by block, each with where it was.
    pub fn split(&self, id: Id, cells: Cells) -> Vec<(Cells, Cells)> {
        let Some((rows, columns)) = self.ways.get(&id) else {
            return vec![(cells, cells)];
        };
        let columns = columns.split(cells.column, cells.last_column);
        let mut all = Vec::new();
        for (row, last_row, was_row) in rows.split(cells.row, cells.last_row) {
            for (column, last_column, was_column) in &columns {
                let now = Cells {
                    row,
                    column: *column,
                    last_row: last_row.min(MAX_ROWS),
                    last_column: (*last_column).min(MAX_COLUMNS),
                };
                if now.row > now.last_row || now.column > now.last_column {
                    continue;
                }
                let was = Cells {
                    row: was_row,
                    column: *was_column,
                    last_row: was_row + now.last_row - now.row,
                    last_column: was_column + now.last_column - now.column,
                };
                all.push((now, was));
            }
        }
        all
    }

    // Names -------------------------------------------------------------------------------

    pub fn name(&self, name: &str) -> Option<&str> {
        let (_, section) = self.section(name)?;
        Some(&section.name)
    }

    pub fn column_name<'a>(&'a self, id: Id, name: &'a str) -> Option<&'a str> {
        let from = self.from.section(id)?;
        if from.report().is_some() {
            return Some(self.report_column(id, name));
        }
        let mut columns = from.columns().iter();
        let Some(old) = columns.find(|there| there.name.to_lowercase() == name.to_lowercase())
        else {
            return Some(name);
        };
        let mut columns = self.to.section(id)?.columns().iter();
        columns
            .find(|there| there.key == old.key)
            .map(|there| there.name.as_str())
    }

    /// A report calls a column as its question does, if that does not say otherwise.
    fn report_column<'a>(&'a self, id: Id, name: &'a str) -> &'a str {
        let report = self.to.section(id).and_then(Section::report);
        let Some(report) = report.filter(|report| report.note.is_none()) else {
            return name;
        };
        let mut name = name;
        for column in &self.columns {
            if column.old.eq_ignore_ascii_case(name)
                && self.is_whose(&report.sql, column)
                && !says(&report.sql, &column.old)
            {
                name = &column.new;
            }
        }
        name
    }

    /// Whether a question reads the table of a column, and no other one with such a column.
    fn is_whose(&self, sql: &str, column: &Column) -> bool {
        says(sql, &column.table)
            && !self.to.sections().any(|other| {
                other.id != column.id
                    && says(sql, &other.name)
                    && other
                        .columns()
                        .iter()
                        .any(|there| there.name.eq_ignore_ascii_case(&column.old))
            })
    }

    pub fn sql(&self, sql: &str) -> String {
        let mut sql = sql.to_owned();
        for (old, new) in &self.sections {
            sql = rename_table_in(&sql, old, new);
        }
        for column in &self.columns {
            if says(&sql, &column.table) {
                let sure = self.is_whose(&sql, column);
                sql = rename_column_in(&sql, &column.table, &column.old, &column.new, sure);
            }
        }
        sql
    }

    /// The columns that buttons name.
    pub fn buttons(&self, columns: &mut [ButtonColumn]) {
        for (old, new) in &self.sections {
            rename_buttons(columns, old, None, new);
        }
        for column in &self.columns {
            rename_buttons(columns, &column.table, Some(&column.old), &column.new);
        }
    }

    /// What a report asks an AI.
    pub fn note(&self, question: &str) -> String {
        let sections = self.sections.iter();
        sections.fold(question.to_owned(), |question, (old, new)| {
            rename_section_in(&question, old, new)
        })
    }

    /// What was found for the records of a table.
    pub fn found(&self, id: Id, row: &mut FoundRow) {
        for column in self.columns.iter().filter(|column| column.id == id) {
            row.rename(&column.old, &column.new);
        }
    }

    /// What a column asks an AI.
    pub fn question(&self, id: Id, question: &str) -> String {
        let columns = self.columns.iter().filter(|column| column.id == id);
        columns.fold(question.to_owned(), |question, column| {
            rename_in(&question, &column.old, &column.new)
        })
    }

    pub fn link(&self, link: &str) -> String {
        let name = link.strip_prefix('#').and_then(|name| self.name(name));
        name.map_or_else(|| link.to_owned(), |name| format!("#{name}"))
    }

    /// Something to choose from, which can be in cells.
    pub fn choice(&self, id: Id, choice: &str) -> String {
        match choice.strip_prefix('=') {
            Some(cells) => format!("={}", self.formula(cells, At::Item(id))),
            None => choice.to_owned(),
        }
    }

    fn value(&self, id: Id, attribute: &str, value: &str) -> String {
        match Attribute::named(attribute) {
            Some(Attribute::Link) => self.link(value),
            Some(Attribute::In) => self.name(value).unwrap_or(value).to_owned(),
            Some(Attribute::Choice) => self.choice(id, value),
            _ => value.to_owned(),
        }
    }

    pub fn patch(&self, id: Id, patch: &LookPatch) -> LookPatch {
        let mut patch = patch.clone();
        if !self.is_still {
            for (attribute, value) in &mut patch.set {
                *value = self.value(id, attribute, value);
            }
        }
        patch
    }

    fn look(&self, id: Id, look: &mut Look) {
        for attribute in [Attribute::Link, Attribute::Choice, Attribute::In] {
            if let Some(value) = look.get(attribute) {
                let new = self.value(id, attribute.name(), value);
                if new != value {
                    look.set(attribute, &new);
                }
            }
        }
    }

    // Formulas ----------------------------------------------------------------------------

    pub fn formula(&self, formula: &str, at: At) -> String {
        if self.is_still {
            return formula.into();
        }
        let [from, to] = &self.words;
        let mut text = String::with_capacity(formula.len());
        for piece in pieces(formula) {
            match piece {
                Piece::Other(_) | Piece::Function(_) => text += &piece.to_string(),
                Piece::Name(_) | Piece::NameOf(..) | Piece::Column { .. } => {
                    text += &self.named(piece, at);
                }
                Piece::Reference { sheet, cells } => {
                    let id = match sheet {
                        Some(sheet) => from.section_called(sheet),
                        None => Some(at.section()),
                    };
                    let name = id.and_then(|id| to.section_name(id));
                    let (Some(id), Some(name)) = (id, name) else {
                        text += &piece.to_string();
                        continue;
                    };
                    let now = match (self.ways.get(&id), corners(cells)) {
                        (Some(ways), Some(corners)) => place(ways, &corners),
                        _ => Some(cells.to_owned()),
                    };
                    let Some(now) = now else {
                        text += GONE;
                        continue;
                    };
                    if let Some(sheet) = sheet {
                        text += &match unquote(sheet).eq_ignore_ascii_case(name) {
                            true => sheet.to_owned(),
                            false => quote(name),
                        };
                        text.push('!');
                    }
                    text += &now;
                }
            }
        }
        text
    }

    fn named(&self, piece: Piece, at: At) -> String {
        let [from, to] = &self.words;
        let said = piece.to_string();
        let hidden = from.internal(&said, at);
        if hidden != said {
            let new = to.external(&hidden, at);
            if new != hidden {
                return match new == from.external(&hidden, at) {
                    true => said,
                    false => new,
                };
            }
        }
        // At least the section can have another name.
        let new = |section: &str| {
            let name = to.section_name(from.section_called(section)?)?;
            (!unquote(section).eq_ignore_ascii_case(name)).then(|| quote(name))
        };
        match piece {
            Piece::NameOf(section, name) => new(section).map(|new| format!("{new}!{name}")),
            Piece::Column {
                table: Some(table),
                inside,
            } => new(table).map(|new| format!("{new}[{inside}]")),
            _ => None,
        }
        .unwrap_or(said)
    }

    /// One formula that fills cells, which is written for the first of them.
    pub fn filled(&self, id: Id, cells: Cells, formula: &str) -> Vec<(Cells, String)> {
        if self.is_still {
            return vec![(cells, formula.into())];
        }
        let is_first = |cell: Cells| (cell.row, cell.column) == (cells.row, cells.column);
        let at = |was: Cells| {
            let here = match is_first(was) {
                true => formula.to_owned(),
                false => formula_at(formula, cells, was),
            };
            self.formula(&here, At::Cell(id))
        };
        // Where another line than the next one comes after the one that a cell is about.
        let (mut rows, mut columns) = (Vec::new(), Vec::new());
        for piece in pieces(formula) {
            let Piece::Reference {
                sheet,
                cells: there,
            } = piece
            else {
                continue;
            };
            let of = sheet.map_or(Some(id), |sheet| self.words[0].section_called(sheet));
            let ways = of.and_then(|of| self.ways.get(&of));
            let (Some((row_way, column_way)), Some(corners)) = (ways, corners(there)) else {
                continue;
            };
            let cut = |line, way: &Way, start: u32, end: u32, all: &mut Vec<u32>| {
                let Some((line, false)) = line else { return };
                for cut in way.cuts() {
                    let at = i64::from(cut) - i64::from(line) + i64::from(start);
                    let at = u32::try_from(at).ok();
                    all.extend(at.filter(|at| *at > start && *at <= end));
                }
            };
            for (row, column) in corners {
                cut(row, row_way, cells.row, cells.last_row, &mut rows);
                cut(
                    column,
                    column_way,
                    cells.column,
                    cells.last_column,
                    &mut columns,
                );
            }
        }
        for cuts in [&mut rows, &mut columns] {
            cuts.sort_unstable();
            cuts.dedup();
        }
        let mut all = Vec::new();
        for (now, was) in self.split(id, cells) {
            let (down, right) = (
                i64::from(now.row) - i64::from(was.row),
                i64::from(now.column) - i64::from(was.column),
            );
            for (row, last_row) in parts(was.row, was.last_row, &rows) {
                for (column, last_column) in parts(was.column, was.last_column, &columns) {
                    let was = Cells {
                        row,
                        column,
                        last_row,
                        last_column,
                    };
                    let moved = |cells: Cells| Cells {
                        row: (i64::from(cells.row) + down) as u32,
                        column: (i64::from(cells.column) + right) as u32,
                        last_row: (i64::from(cells.last_row) + down) as u32,
                        last_column: (i64::from(cells.last_column) + right) as u32,
                    };
                    let first = Cells::cell(row, column);
                    let text = at(first);
                    let ends = [Cells::cell(last_row, column), Cells::cell(row, last_column)];
                    let is_one = ends.into_iter().all(|end| {
                        end == first || formula_at(&text, moved(first), moved(end)) == at(end)
                    });
                    if is_one {
                        all.push((moved(was), text));
                        continue;
                    }
                    // Beside lines that are gone each has its own.
                    for (row, column) in was.iter() {
                        let cell = Cells::cell(row, column);
                        all.push((moved(cell), at(cell)));
                    }
                }
            }
        }
        all
    }

    /// A formula for some cells that is written for the first of them, and goes along with the
    /// others. Gives where these cells are, too.
    pub fn for_first(&self, id: Id, of: Area, formula: &str) -> Option<(Area, String)> {
        let now = self.area(id, of)?;
        if self.is_still {
            return Some((now, formula.into()));
        }
        let cells = of.within(MAX_ROWS, MAX_COLUMNS)?;
        // Of the first one that is still there.
        let (there, was) = self.split_first(id, cells)?;
        let text = match (was.row, was.column) == (cells.row, cells.column) {
            true => self.formula(formula, At::Item(id)),
            false => self.formula(&formula_at(formula, cells, was), At::Item(id)),
        };
        let first = now.within(MAX_ROWS, MAX_COLUMNS)?;
        Some(
            match (there.row, there.column) == (first.row, first.column) {
                true => (now, text),
                false => (now, formula_at(&text, there, first)),
            },
        )
    }

    fn split_first(&self, id: Id, cells: Cells) -> Option<(Cells, Cells)> {
        let Some((rows, columns)) = self.ways.get(&id) else {
            return Some((cells, cells));
        };
        let first = |way: &Way, first, last| {
            let mut all = way.split(first, last);
            all.sort_unstable();
            all.first().copied()
        };
        let (row, _, was_row) = first(rows, cells.row, cells.last_row)?;
        let (column, _, was_column) = first(columns, cells.column, cells.last_column)?;
        Some((Cells::cell(row, column), Cells::cell(was_row, was_column)))
    }

    /// What lies on the cells of a grid, or nothing if its cells are gone.
    pub fn thing(&self, id: Id, thing: &mut Thing) -> Option<()> {
        if let Some((at, to)) = format::place(thing) {
            let at = self.stretch(id, at)?;
            let to = match to {
                Some(to) => Some(self.stretch(id, to)?),
                None => None,
            };
            format::set_place(thing, at, to);
        }
        thing.rename_places(&mut |place| {
            let new = match self.from.named(place) {
                Some(_) => self.name(place)?.to_owned(),
                None => self.formula(place, At::Item(id)),
            };
            (new != place && !new.contains(GONE)).then_some(new)
        });
        Some(())
    }

    /// A section that is new.
    pub fn written(&self, id: Id, section: &mut Written, name: &str) {
        let formula = |text: &mut String| *text = self.formula(text, At::Item(id));
        let of_cell = |input: &mut Input| {
            if let Input::Formula(text) = input {
                *text = self.formula(text, At::Cell(id));
            }
        };
        match section {
            Written::Text(text) => text.name = name.into(),
            Written::Grid(grid) => {
                grid.name = name.into();
                let fills = std::mem::take(&mut grid.fills).into_iter();
                let fills = fills.flat_map(|(cells, text)| self.filled(id, cells, &text));
                grid.fills = fills.collect();
                for (_, text) in &mut grid.arrays {
                    *text = self.formula(text, At::Cell(id));
                }
                let names = grid.names.iter_mut().map(|(_, text)| text);
                names
                    .chain(&mut grid.checks)
                    .chain(grid.rules.iter_mut().map(|rule| &mut rule.when))
                    .for_each(formula);
                let looks = grid.looks.iter_mut().map(|(_, look)| look);
                looks.for_each(|look| self.look(id, look));
                grid.cells.iter_mut().flatten().for_each(of_cell);
                for thing in &mut grid.things {
                    _ = self.thing(id, thing);
                }
            }
            Written::Charts(charts) => {
                charts.name = name.into();
                for chart in &mut charts.charts {
                    _ = self.thing(id, chart);
                }
            }
            Written::Buttons(buttons) => {
                buttons.name = name.into();
                self.buttons(&mut buttons.columns);
            }
            Written::Table(table) => {
                table.name = name.into();
                table.question = table.question.take().map(|question| self.note(&question));
                let formulas = table.columns.iter_mut().filter_map(|c| c.formula.as_mut());
                formulas
                    .chain(&mut table.checks)
                    .chain(table.rules.iter_mut().map(|rule| &mut rule.when))
                    .for_each(formula);
                let looks = table.columns.iter_mut().map(|column| &mut column.look);
                looks.for_each(|look| self.look(id, look));
                table.records.iter_mut().flatten().for_each(of_cell);
            }
            Written::Report(report) => {
                report.name = name.into();
                if let Some(note) = &mut report.note {
                    note.question = self.note(&note.question);
                }
                report.sql = self.sql(&report.sql);
                let rules = report.rules.iter_mut().map(|rule| &mut rule.when);
                rules.chain(&mut report.formula).for_each(formula);
                let looks = report.columns.iter_mut().map(|(_, look)| look);
                looks.for_each(|look| self.look(id, look));
            }
        }
    }

    pub fn is_still(&self) -> bool {
        self.is_still
    }
}

fn says(sql: &str, name: &str) -> bool {
    let words = question_words(sql);
    words.iter().any(|word| word.eq_ignore_ascii_case(name))
}

/// A reference with the lines where they are now.
fn place(
    (rows, columns): &(Way, Way),
    corners: &[(crate::rules::Line, crate::rules::Line)],
) -> Option<String> {
    let of = |is_row: bool| match is_row {
        true => (rows, MAX_ROWS),
        false => (columns, MAX_COLUMNS),
    };
    let left = |is_row, first, last| {
        let (way, most) = of(is_row);
        let (first, last) = way.left(first, last)?;
        (first <= most).then_some((first, last.min(most)))
    };
    let moved = |is_row, line, end| {
        let (way, most) = of(is_row);
        // It can be about one that is not there yet, as a record.
        let now = match (way.place(line), end) {
            (Some(Place::Here(at)), _) => Some(at),
            (Some(Place::Before(at)), End::First) => Some(at),
            (Some(Place::Before(at)), End::Last) => (at > 1).then(|| at - 1),
            (None, _) => Some(way.beyond(line)),
        };
        match end {
            End::First => now.filter(|now| *now <= most),
            End::Last => now.map(|now| now.min(most)),
        }
    };
    followed(corners, moved, left)
}

/// Lines from one to another, cut before some.
fn parts(first: u32, last: u32, cuts: &[u32]) -> Vec<(u32, u32)> {
    let mut parts = Vec::new();
    let mut start = first;
    for cut in cuts.iter().filter(|cut| **cut > first && **cut <= last) {
        parts.push((start, cut - 1));
        start = *cut;
    }
    parts.push((start, last));
    parts
}
