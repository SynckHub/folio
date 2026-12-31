//! The sections of a tab: texts, grids, tables, reports, charts and buttons.

use std::{collections::BTreeMap, mem::take};

use serde::{Deserialize, Serialize};
use slide_format::{Kind as Of, Thing, write_thing};

use crate::{
    area::{Area, Cells, MAX_COLUMNS, MAX_ROWS},
    buttons::Buttons,
    look::{Attribute, Kind, Look, is_of_cells, is_value_name, is_with_condition, why_unknown},
    marks::{Emphasis, read_cell, write_cell},
    note::Note,
    paper::Paper,
    text::Text,
    thing::{self, is_thing},
    value::{Input, TIME_FORMAT, percent},
};

/// The longest name, as of a sheet in Excel.
pub const MAX_NAME: usize = 31;

/// What was typed, by row, and the marks around whole cells.
type Typed = (Vec<Vec<Input>>, BTreeMap<(u32, u32), Emphasis>);

#[derive(Clone, Debug, PartialEq)]
pub enum Section {
    Text(Text),
    Grid(Grid),
    Table(Table),
    Report(Report),
    Charts(Charts),
    Buttons(Buttons),
}

/// Free cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub name: String,
    pub rows: u32,
    pub columns: u32,
    /// The first cell that moves when the grid scrolls: `B2` keeps one row and
    /// one column in view.
    pub freeze: Option<(u32, u32)>,
    /// Without the lines between the cells.
    pub plain: bool,
    /// In order: a later one wins.
    pub looks: Vec<(Area, Look)>,
    /// Looks that depend on a value, in order: a later one wins, and each wins
    /// over those above.
    pub rules: Vec<Rule<Area>>,
    /// One formula for many cells, written for the first of them.
    pub fills: Vec<(Cells, String)>,
    /// One formula whose result takes several cells.
    pub arrays: Vec<(Cells, String)>,
    pub names: Vec<(String, String)>,
    /// Where formulas are meant to depend on themselves, and what they start from.
    pub loops: Vec<(Cells, Option<f64>)>,
    pub varies: Vec<Vary>,
    pub checks: Vec<String>,
    pub paper: Paper,
    /// What lies on the cells, from the back to the front.
    pub things: Vec<Thing>,
    /// What each cell holds, by row. A row can be shorter than the grid.
    pub cells: Vec<Vec<Input>>,
    /// The marks around whole cells, by row and column: a look that wins over the others.
    pub marks: BTreeMap<(u32, u32), Emphasis>,
    /// What the text says of its size, where more is written in it. It goes on
    /// saying so when it is written.
    pub miscounts: Vec<Miscount>,
    /// Options that are not known, as they are written.
    pub unknown: Vec<String>,
}

/// A look for the cells where a formula says yes.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule<T> {
    pub of: T,
    pub look: Look,
    /// Written for the first cell, or for each record.
    pub when: String,
}

/// A size or a record that does not have as many as it should. Someone changed
/// the text without the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Miscount {
    Rows {
        said: u32,
        has: u32,
    },
    Columns {
        said: u32,
        has: u32,
    },
    /// The first record with more or fewer places than columns to type in, and
    /// how many more there are.
    Record {
        record: u32,
        places: u32,
        columns: u32,
        more: u32,
    },
}

/// Cells that show the formula in their corner for other values of one or two
/// inputs: those above them, and those on their left. An input is a cell of any
/// grid, or its name: `B2`, `Terms!B2`, `Growth`.
#[derive(Clone, Debug, PartialEq)]
pub struct Vary {
    pub cells: Cells,
    pub across: Option<String>,
    pub down: Option<String>,
}

/// Records with named columns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub name: String,
    /// What is behind the names of its columns, and behind every second record.
    pub look: Look,
    /// What an AI finds its records with, in the documents in brackets.
    pub question: Option<String>,
    pub columns: Vec<Column>,
    /// Of a column by its name, or of the whole record.
    pub rules: Vec<Rule<Option<String>>>,
    pub checks: Vec<String>,
    /// What was typed in each record: a value for each column without a formula.
    /// Empty ones at the end are left out.
    pub records: Vec<Vec<Input>>,
    /// The marks around whole values, by their record and their place in it, from 1.
    pub marks: BTreeMap<(u32, u32), Emphasis>,
    /// One at most.
    pub miscounts: Vec<Miscount>,
    pub unknown: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub name: String,
    pub look: Look,
    /// Every record has it, calculated from its other columns.
    pub formula: Option<String>,
    /// What an AI answers for every record. The answers are typed in them.
    pub question: Option<String>,
}

/// What is made from data: the answer to a question about tables, what a formula
/// gives, or a text that an AI writes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub name: String,
    /// The looks of the columns that have one, by name.
    pub columns: Vec<(String, Look)>,
    pub rules: Vec<Rule<Option<String>>>,
    /// The column whose values become columns.
    pub across: Option<String>,
    pub totals: Totals,
    /// The groups of which only the total is seen, each as [`Report::path`] writes it.
    pub folded: Vec<String>,
    /// The question. Empty if there is a formula.
    pub sql: String,
    /// It takes the place of the question.
    pub formula: Option<String>,
    /// So does this one, for an AI.
    pub note: Option<Note>,
    pub unknown: Vec<String>,
}

/// Which totals a report has beside its answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Totals {
    /// Of everything, in a last row.
    pub below: bool,
    /// Of what goes across, in a last column.
    pub right: bool,
    /// Of each value of the first columns, below its rows.
    pub groups: bool,
}

impl Totals {
    const NAMES: [(&str, fn(&mut Self) -> &mut bool); 3] = [
        ("below", |totals| &mut totals.below),
        ("right", |totals| &mut totals.right),
        ("groups", |totals| &mut totals.groups),
    ];

    /// The words after `totals`.
    fn parse(text: &str) -> Option<Self> {
        let mut totals = Self::default();
        for word in text.split_whitespace() {
            let (_, part) = Self::NAMES.iter().find(|(name, _)| *name == word)?;
            *part(&mut totals) = true;
        }
        (totals != Self::default()).then_some(totals)
    }

    /// The line of a report, if it has any.
    pub fn line(mut self) -> Option<String> {
        let words = Self::NAMES.iter();
        let words = words.filter_map(|(name, part)| part(&mut self).then_some(*name));
        let words: Vec<_> = words.collect();
        (!words.is_empty()).then(|| format!("totals {}", words.join(" ")))
    }
}

/// Charts, side by side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Charts {
    pub name: String,
    /// Windows on what they draw, in order.
    pub charts: Vec<Thing>,
    pub unknown: Vec<String>,
}

/// Why a section cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Of the tab, from 1.
    pub line: usize,
    pub message: String,
}

type Result<T, E = String> = std::result::Result<T, E>;

impl Section {
    pub fn name(&self) -> &str {
        match self {
            Section::Text(text) => &text.name,
            Section::Grid(grid) => &grid.name,
            Section::Table(table) => &table.name,
            Section::Report(report) => &report.name,
            Section::Charts(charts) => &charts.name,
            Section::Buttons(buttons) => &buttons.name,
        }
    }

    /// Takes out what was typed in it.
    pub(crate) fn take_cells(&mut self) -> Typed {
        match self {
            Section::Grid(grid) => (take(&mut grid.cells), take(&mut grid.marks)),
            Section::Table(table) => (take(&mut table.records), take(&mut table.marks)),
            _ => Typed::default(),
        }
    }

    pub(crate) fn put_cells(&mut self, cells: Typed) {
        match self {
            Section::Grid(grid) => (grid.cells, grid.marks) = cells,
            Section::Table(table) => (table.records, table.marks) = cells,
            _ => {}
        }
    }

    /// Makes each value the one that its text says: a date is written as all dates are, whatever
    /// its format was, and a column says the format of what is in it.
    pub(crate) fn read_values_back(&mut self) {
        match self {
            Section::Grid(grid) => {
                grid.cells.iter_mut().for_each(without_empty_end);
                let last = grid.cells.iter().rposition(|row| !row.is_empty());
                grid.cells.truncate(last.map_or(0, |last| last + 1));
                for input in grid.cells.iter_mut().flatten() {
                    if matches!(input, Input::Number(_, Some(_))) {
                        *input = Input::parse(&input.spell());
                    }
                }
            }
            Section::Table(table) => {
                let columns = table.columns.iter();
                let typed: Vec<_> = columns.filter(|column| column.formula.is_none()).collect();
                for record in &mut table.records {
                    without_empty_end(record);
                    for (column, input) in typed.iter().zip(record) {
                        if input.as_text().is_none() {
                            *input = column.read(&column.write(input));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Options that are not known, as they are written.
    pub fn unknown(&self) -> &[String] {
        match self {
            Section::Text(text) => &text.unknown,
            Section::Grid(grid) => &grid.unknown,
            Section::Table(table) => &table.unknown,
            Section::Report(report) => &report.unknown,
            Section::Charts(charts) => &charts.unknown,
            Section::Buttons(buttons) => &buttons.unknown,
        }
    }

    /// Where the text has more or less than it should.
    pub fn miscounts(&self) -> &[Miscount] {
        match self {
            Section::Grid(grid) => &grid.miscounts,
            Section::Table(table) => &table.miscounts,
            _ => &[],
        }
    }

    /// Reads the lines between `::: kind name` and `:::`, both included. The
    /// error is on the line with this number, from 0.
    pub(crate) fn parse(lines: &[&str]) -> Result<Self, (usize, String)> {
        let at = |line: usize| move |message: String| (line, message);
        let header = lines[0]
            .strip_prefix(":::")
            .expect("the start of a section")
            .trim();
        let (kind, rest) = header
            .split_once(char::is_whitespace)
            .unwrap_or((header, ""));
        let (name, options) = match rest.find('{') {
            Some(start) => (rest[..start].trim(), rest[start..].trim()),
            None => (rest.trim(), "{}"),
        };
        check_name(name).map_err(at(0))?;
        if lines.len() < 2 || lines.last().is_none_or(|line| line.trim() != ":::") {
            return Err((0, "the section has no end: a line with only `:::`".into()));
        }
        let body = &lines[1..lines.len() - 1];
        use Attribute::*;
        let options = Look::parse(options, |a| match kind {
            "grid" => matches!(a, Rows | Columns | Freeze | Lines),
            "table" => Table::says(a),
            _ => false,
        })
        .map_err(at(0))?;
        match kind {
            "text" => Ok(Section::Text(Text::parse(name, &options, body))),
            "grid" => Grid::parse(name, &options, body).map(Section::Grid),
            "table" => Table::parse(name, &options, body).map(Section::Table),
            "report" => Report::parse(name, &options, body).map(Section::Report),
            "chart" => Charts::parse(name, &options, body).map(Section::Charts),
            "buttons" => Buttons::parse(name, &options, body).map(Section::Buttons),
            _ => Err((
                0,
                format!("`{kind}` is not a kind of section: write `text`, `grid`, `table`, `report`, `chart` or `buttons`"),
            )),
        }
        .map_err(|(line, message)| (if kind_is_known(kind) { line + 1 } else { 0 }, message))
    }

    pub fn write(&self, newline: &str) -> String {
        let lines = match self {
            Section::Text(text) => text.write(),
            Section::Grid(grid) => grid.write(),
            Section::Table(table) => table.write(),
            Section::Report(report) => report.write(),
            Section::Charts(charts) => charts.write(),
            Section::Buttons(buttons) => buttons.write(),
        };
        let mut text = String::new();
        for line in lines {
            text += &line;
            text += newline;
        }
        text
    }
}

/// Empty places at the end of a row say nothing.
fn without_empty_end(row: &mut Vec<Input>) {
    let last = row.iter().rposition(|input| *input != Input::Empty);
    row.truncate(last.map_or(0, |last| last + 1));
}

fn kind_is_known(kind: &str) -> bool {
    matches!(
        kind,
        "text" | "grid" | "table" | "report" | "chart" | "buttons"
    )
}

/// The name of a section or of a column.
pub fn check_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err("give it a name".into());
    }
    if name.chars().count() > MAX_NAME {
        return Err(format!(
            "`{name}` is too long: a name has {MAX_NAME} characters at most"
        ));
    }
    if name.trim() != name || name.starts_with('\'') || name.ends_with('\'') {
        return Err(format!(
            "`{name}` must not start or end with a space or a `'`"
        ));
    }
    if let Some(c) = name
        .chars()
        .find(|c| c.is_control() || "\\/*?:[]{}|=!\"@#".contains(*c))
    {
        return Err(format!("`{name}` must not contain `{c}`"));
    }
    Ok(())
}

/// The question of a column, in its one spelling.
pub fn check_question(question: &str) -> Result<String> {
    let question = question.trim();
    if question.is_empty() {
        return Err("a question is missing after the `?`".into());
    }
    if question.contains('\n') {
        return Err("a question is one line".into());
    }
    Ok(question.into())
}

// Grids -----------------------------------------------------------------------

impl Grid {
    fn parse(name: &str, options: &Look, lines: &[&str]) -> Result<Self, (usize, String)> {
        let mut grid = Grid {
            name: name.into(),
            plain: options.get(Attribute::Lines) == Some("no"),
            freeze: options.get(Attribute::Freeze).and_then(cell),
            unknown: options.unknown().to_vec(),
            ..Default::default()
        };
        let said = |attribute| options.number(attribute).map(|number| number as u32);
        let mut widest = 0;
        let mut next = 0;
        for (number, line) in lines.iter().enumerate() {
            let line = line.trim_start();
            if line.is_empty() || number < next {
                continue;
            }
            if is_thing(line) {
                let read = thing::read(&lines[number..], number);
                let (thing, count) = read.map_err(|message| (number, message))?;
                next = number + count;
                grid.things.push(thing);
            } else if let Some(row) = line.strip_prefix('|') {
                let texts = read_row(row);
                // Empty places at the end count only for a grid that says its size.
                widest = widest.max(match said(Attribute::Columns) {
                    Some(_) => places(&texts),
                    None => texts
                        .iter()
                        .rposition(|t| !t.is_empty())
                        .map_or(0, |i| i + 1),
                } as u32);
                let row = grid.cells.len() as u32 + 1;
                let read = (1..).zip(&texts).map(|(column, text)| {
                    let (input, around) = read_cell(text, &Input::parse);
                    if !around.is_none() {
                        grid.marks.insert((row, column), around);
                    }
                    input
                });
                let inputs = read.collect();
                grid.cells.push(inputs);
            } else if let Err(message) = grid.read_line(line.trim_end_matches(SPACES)) {
                // Words that are not under their text look like cells with a look.
                let is_after_thing =
                    next > 0 && lines[next..number].iter().all(|l| l.trim().is_empty());
                let message = match is_after_thing {
                    true => format!(
                        "{message}. The words of a text or a shape go two spaces in, on the lines below it"
                    ),
                    false => message,
                };
                return Err((number, message));
            }
        }
        for row in &mut grid.cells {
            while row.last() == Some(&Input::Empty) {
                row.pop();
            }
        }
        // Nothing that is written falls outside.
        let (last_row, last_column) = grid.last_filled();
        grid.rows = said(Attribute::Rows)
            .unwrap_or(0)
            .max(grid.cells.len() as u32)
            .max(last_row)
            .max(1);
        grid.columns = said(Attribute::Columns)
            .unwrap_or(0)
            .max(widest)
            .max(last_column)
            .max(1);
        if grid.rows > MAX_ROWS || grid.columns > MAX_COLUMNS {
            return Err((
                0,
                format!("a grid has {MAX_ROWS} rows and {MAX_COLUMNS} columns at most"),
            ));
        }
        if let Some(said) = said(Attribute::Rows)
            && said < grid.cells.len() as u32
        {
            let has = grid.cells.len() as u32;
            grid.miscounts.push(Miscount::Rows { said, has });
        }
        if let Some(said) = said(Attribute::Columns)
            && said < widest
        {
            let has = widest;
            grid.miscounts.push(Miscount::Columns { said, has });
        }
        Ok(grid)
    }

    /// The last row and column of the lines that are about many cells.
    fn last_filled(&self) -> (u32, u32) {
        let areas = self.fills.iter().map(|(c, _)| c);
        let areas = areas
            .chain(self.arrays.iter().map(|(c, _)| c))
            .chain(self.varies.iter().map(|v| &v.cells));
        // Rows and columns under a chart can go away as well, and take it along.
        let things = self.things.iter().filter_map(thing::place);
        let things = things.flat_map(|(at, to)| [Some(at), to]).flatten();
        let areas = areas.copied().chain(things);
        areas.fold((0, 0), |(row, column), area| {
            (row.max(area.last_row), column.max(area.last_column))
        })
    }

    /// The numbers of rows and columns that the text says, if they are not the
    /// ones it has.
    fn said(&self) -> (Option<u32>, Option<u32>) {
        let (mut rows, mut columns) = (None, None);
        for miscount in &self.miscounts {
            match miscount {
                Miscount::Rows { said, .. } => rows = Some(*said),
                Miscount::Columns { said, .. } => columns = Some(*said),
                Miscount::Record { .. } => {}
            }
        }
        (rows, columns)
    }

    fn read_line(&mut self, line: &str) -> Result<()> {
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let area = |text: &str| {
            Cells::parse(text)
                .ok_or_else(|| format!("`{text}` is not a range of cells, such as `B2:C5`"))
        };
        match word {
            "check" => self.checks.push(formula(rest)?),
            "name" => {
                let (name, value) = rest
                    .split_once('=')
                    .ok_or("a name is written `name Rate = B2`")?;
                let name = name.trim();
                if !is_value_name(name) {
                    return Err(format!(
                        "`{name}` cannot be a name: use letters, digits, `_` and `.`, and not the name of a cell"
                    ));
                }
                self.names.push((name.into(), formula(value)?));
            }
            "loop" => {
                let (area_text, options) = split_look(rest);
                let options = known(options, |a| a == Attribute::Start)?;
                self.loops
                    .push((area(area_text)?, options.number(Attribute::Start)));
            }
            "vary" => {
                let (area_text, options) = split_look(rest);
                let options = known(options, |a| {
                    matches!(a, Attribute::Across | Attribute::Down)
                })?;
                let across = options.get(Attribute::Across).map(Into::into);
                let down = options.get(Attribute::Down).map(Into::into);
                let cells = area(area_text)?;
                if across.is_none() && down.is_none() {
                    return Err("say which cell takes the values above, `{across=C5}`, or at the left, `{down=C6}`".into());
                }
                if cells.row < 2 || cells.column < 2 {
                    return Err(format!(
                        "{cells} needs a row above it and a column on its left"
                    ));
                }
                self.varies.push(Vary {
                    cells,
                    across,
                    down,
                });
            }
            "print" if self.paper != Paper::default() => {
                return Err("a grid has one line `print`".into());
            }
            "print" => self.paper = Paper::parse(rest)?,
            "array" => {
                let (area_text, value) = rest
                    .split_once('=')
                    .ok_or("an array is written `array B2:B9 = …`")?;
                self.arrays.push((area(area_text.trim())?, formula(value)?));
            }
            _ => {
                let end = line
                    .find(|c: char| c.is_whitespace() || c == '{' || c == '=')
                    .unwrap_or(line.len());
                let (area_text, rest) = (&line[..end], line[end..].trim());
                let area = Area::parse(area_text).ok_or_else(|| {
                    if area_text.is_empty() && line.starts_with('{') {
                        return format!(
                            "`{line}` does not say of which cells: write them before it, as `B2:C5 {{bold}}`, or for the whole grid put it after its name, as `::: grid Name {{lines=no}}`"
                        );
                    }
                    format!("`{area_text}` is not a range, and a row starts with `|`")
                })?;
                if let Some(value) = rest.strip_prefix('=') {
                    let Area::Cells(cells) = area else {
                        return Err(format!(
                            "a formula goes in cells, such as `A1:A9`, and not in `{area}`"
                        ));
                    };
                    self.fills.push((cells, formula(value)?));
                } else if let Some((look, when)) = condition(rest) {
                    self.rules.push(Rule::parse(area, look, when)?);
                } else {
                    use Attribute::*;
                    let mut look = Look::parse(rest, |a| match area {
                        Area::Columns { .. } => {
                            matches!(a, Width | Level | Folded | Hidden | Scale)
                                || is_of_cells(a) && a != Link
                        }
                        Area::Rows { .. } => {
                            matches!(a, Height | Level | Folded | Hidden | Scale)
                                || is_of_cells(a) && a != Link
                        }
                        Area::Cells(_) => a == Scale || is_of_cells(a),
                    })?;
                    // Only the columns of a table lead to files.
                    if look.is_file() {
                        look.remove(Type);
                        look.add_unknown(&["file".into()]);
                    }
                    self.looks.push((area, look));
                }
            }
        }
        Ok(())
    }

    fn write(&self) -> Vec<String> {
        let mut options = Look::default();
        let said = self.said();
        let (rows, columns) = (said.0.unwrap_or(self.rows), said.1.unwrap_or(self.columns));
        options.set(Attribute::Rows, &rows.to_string());
        options.set(Attribute::Columns, &columns.to_string());
        if let Some((row, column)) = self.freeze {
            options.set(Attribute::Freeze, &Cells::cell(row, column).to_string());
        }
        if self.plain {
            options.set(Attribute::Lines, "no");
        }
        options.add_unknown(&self.unknown);
        let mut lines = vec![format!("::: grid {} {}", self.name, options.write())];
        for (area, look) in &self.looks {
            lines.push(format!("{area} {}", look.write()));
        }
        for rule in &self.rules {
            lines.push(rule.write(&rule.of.to_string()));
        }
        let start = lines.len();
        for (name, value) in &self.names {
            lines.push(format!("name {name} = {value}"));
        }
        for (cells, formula) in &self.fills {
            lines.push(format!("{cells} = {formula}"));
        }
        for (cells, formula) in &self.arrays {
            lines.push(format!("array {cells} = {formula}"));
        }
        for (cells, start) in &self.loops {
            let start = start
                .map(|start| format!(" {{start={start}}}"))
                .unwrap_or_default();
            lines.push(format!("loop {cells}{start}"));
        }
        for vary in &self.varies {
            let mut options = Look::default();
            for (attribute, cell) in [
                (Attribute::Across, &vary.across),
                (Attribute::Down, &vary.down),
            ] {
                if let Some(cell) = cell {
                    options.set(attribute, cell);
                }
            }
            lines.push(format!("vary {} {}", vary.cells, options.write()));
        }
        for check in &self.checks {
            lines.push(format!("check {check}"));
        }
        let paper = self.paper.write();
        if !paper.is_empty() {
            lines.push(format!("print {paper}"));
        }
        if start > 1 && lines.len() > start {
            lines.insert(start, String::new());
        }
        if !self.things.is_empty() && lines.len() > 1 {
            lines.push(String::new());
        }
        lines.extend(self.things.iter().flat_map(write_thing));
        let full = |row: &[Input]| {
            let last = row.iter().rposition(|cell| *cell != Input::Empty);
            last.map_or(0, |last| last + 1)
        };
        let last = self.cells.iter().rposition(|row| full(row) > 0);
        let mut rows = last.map_or(0, |last| last + 1);
        let widest = self.cells.iter().map(|row| full(row)).max().unwrap_or(0);
        // Where the options do not say the size, the lines do.
        let is_short = |said: Option<u32>, lines: usize, filled: u32, size: u32| {
            let lines = lines as u32;
            said.is_some_and(|said| lines <= said || lines.max(filled) < size)
        };
        let filled = self.last_filled();
        let mut first = 0;
        if is_short(said.1, widest, filled.1, self.columns) {
            first = self.columns as usize;
            rows = rows.max(1);
        }
        if is_short(said.0, rows, filled.0, self.rows) {
            rows = self.rows as usize;
        }
        if rows > 0 && lines.len() > 1 {
            lines.push(String::new());
        }
        lines.extend((0..rows).map(|index| {
            let row = self
                .cells
                .get(index)
                .map_or(&[][..], |row| &row[..full(row)]);
            let places = if index == 0 { first } else { 0 }.max(row.len());
            let row = row.iter().chain(std::iter::repeat(&Input::Empty));
            write_row((1..).zip(row.take(places)).map(|(column, input)| {
                let around = self.marks.get(&(index as u32 + 1, column));
                let around = around.copied().unwrap_or_default();
                write_cell(input, around, &Input::parse, &|| input.spell())
            }))
        }));
        lines.push(":::".into());
        lines
    }
}

/// A look that decides what is calculated, so a word that is not known is wrong.
fn known(text: &str, allowed: impl Fn(Attribute) -> bool) -> Result<Look> {
    let look = Look::parse(text, allowed)?;
    match look.unknown().first() {
        Some(word) => Err(why_unknown(word)),
        None => Ok(look),
    }
}

impl<T> Rule<T> {
    fn parse(of: T, look: &str, when: &str) -> Result<Self> {
        Ok(Self {
            of,
            look: Look::parse(look, is_with_condition)?,
            when: formula(when)?,
        })
    }

    fn write(&self, of: &str) -> String {
        let line = format!("{of} {} when {}", self.look.write(), self.when);
        line.trim_start().into()
    }
}

impl Rule<Option<String>> {
    /// `Amount {color=red} when Amount<0`, or `{bold} when Amount<0`.
    fn read(line: &str) -> Option<Result<Self>> {
        let start = line.find('{')?;
        let (look, when) = condition(&line[start..])?;
        let name = out_of_brackets(line[..start].trim());
        let of = (!name.is_empty()).then(|| name.into());
        let is_name = name.is_empty() || check_name(name).is_ok();
        is_name.then(|| Rule::parse(of, look, when))
    }

    fn line(&self, written_name: impl Fn(&str) -> String) -> String {
        self.write(&self.of.as_deref().map_or(String::new(), written_name))
    }
}

/// The look and the formula of `{…} when …`. The word counts only here, so
/// that a name can have it.
pub(crate) fn condition(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with('{') {
        return None;
    }
    let (look, rest) = text.split_at(end_of_look(text)?);
    let rest = rest.trim_start();
    let word = rest.get(..4)?;
    let when = &rest[4..];
    let ends = !when.starts_with(|c: char| c.is_alphanumeric() || c == '_');
    (word.eq_ignore_ascii_case("when") && ends).then_some((look, when.trim()))
}

/// `D2:D9 {…}` in its two parts.
fn split_look(text: &str) -> (&str, &str) {
    match text.find('{') {
        Some(start) => (text[..start].trim(), text[start..].trim()),
        None => (text, "{}"),
    }
}

fn cell(text: &str) -> Option<(u32, u32)> {
    Cells::parse(text).map(|cells| (cells.row, cells.column))
}

fn formula(text: &str) -> Result<String> {
    let text = text.trim();
    let text = text.strip_prefix('=').unwrap_or(text).trim();
    if text.is_empty() {
        Err("a formula is missing".into())
    } else {
        Ok(text.into())
    }
}

/// What means nothing around the text of a cell. Other blanks, such as one that
/// does not break, are text.
const SPACES: [char; 3] = [' ', '\t', '\r'];

/// The cells of a row, without the first `|`.
pub(crate) fn read_row(row: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    // How much of the cell is not to be trimmed.
    let mut kept = 0;
    let finish = |cell: &mut String, kept: &mut usize| {
        let end = cell.trim_end_matches(SPACES).len().max(*kept);
        cell.truncate(end);
        *kept = 0;
        std::mem::take(cell)
    };
    let mut at = 0;
    while let Some(c) = row[at..].chars().next() {
        at += c.len_utf8();
        match c {
            '|' => cells.push(finish(&mut cell, &mut kept)),
            '\\' => {
                let slashes = slashes_before_sign(&row[at - 1..]);
                let next = row[at..].chars().next();
                match next {
                    // What they say of a mark is read with the marks.
                    _ if slashes > 0 => {
                        cell.push_str(&row[at - 1..at - 1 + slashes]);
                        at += slashes - 1;
                    }
                    Some('n') => cell.push('\n'),
                    Some('t') => cell.push('\t'),
                    Some(c @ ('|' | '\\' | ' ')) => cell.push(c),
                    // A `\` before anything else is itself.
                    _ => cell.push('\\'),
                }
                if slashes == 0 && matches!(next, Some('n' | 't' | '|' | '\\' | ' ')) {
                    at += 1;
                }
                kept = cell.len();
            }
            c if SPACES.contains(&c) && cell.is_empty() => {}
            c => cell.push(c),
        }
    }
    cells.push(finish(&mut cell, &mut kept));
    cells
}

/// How many `\\` a text starts with, if a sign of a mark follows them.
fn slashes_before_sign(text: &str) -> usize {
    let after = text.trim_start_matches('\\');
    match after.starts_with(folio_format::marks::is_sign) {
        true => text.len() - after.len(),
        false => 0,
    }
}

/// How many cells a line has a place for. What follows the last `|` is one only
/// if there is something.
pub(crate) fn places(cells: &[String]) -> usize {
    cells.len() - usize::from(cells.last().is_some_and(String::is_empty))
}

/// A line with a place for each of these cells. It is closed after one that is
/// empty or ends with a space, which would be lost at the end.
fn write_row(cells: impl Iterator<Item = String>) -> String {
    let mut row = String::new();
    let mut closed = false;
    for text in cells {
        if !row.is_empty() {
            row.push(' ');
        }
        row.push('|');
        closed = text.is_empty() || text.ends_with(' ');
        if text.is_empty() {
            continue;
        }
        row.push(' ');
        let inner = text.trim_matches(' ');
        let start = text.len() - text.trim_start_matches(' ').len();
        let end = if inner.is_empty() {
            0
        } else {
            start + inner.len()
        };
        for (index, c) in text.char_indices() {
            match c {
                '\\' if slashes_before_sign(&text[index..]) > 0 => row.push(c),
                '\n' => row += "\\n",
                '\t' => row += "\\t",
                '|' => row += "\\|",
                '\\' => row += "\\\\",
                ' ' if index < start || index >= end => row += "\\ ",
                c => row.push(c),
            }
        }
    }
    match row.is_empty() {
        true => row.push('|'),
        false if closed => row += " |",
        false => {}
    }
    row
}

// Tables ----------------------------------------------------------------------

impl Table {
    /// Whether a look can say this of a whole table.
    fn says(attribute: Attribute) -> bool {
        matches!(attribute, Attribute::Head | Attribute::Bands)
    }

    /// The look of a whole table, as it is written after its name.
    pub fn read_look(text: &str) -> Result<Look> {
        Look::parse(text, Self::says)
    }

    fn parse(name: &str, options: &Look, lines: &[&str]) -> Result<Self, (usize, String)> {
        let mut look = options.clone();
        let mut table = Table {
            name: name.into(),
            unknown: look.take_unknown(),
            look,
            ..Default::default()
        };
        for (number, line) in lines.iter().enumerate() {
            let line = line.trim_start();
            let result = if line.is_empty() {
                Ok(())
            } else if let Some(row) = line.strip_prefix('|') {
                table.read_record(row)
            } else if table.records.is_empty() {
                table.read_line(line.trim_end_matches(SPACES))
            } else {
                Err("a record starts with `|`, and the columns come before the records".into())
            };
            result.map_err(|message| (number, message))?;
        }
        if table.columns.is_empty() {
            return Err((0, "a table needs a column".into()));
        }
        Ok(table)
    }

    fn read_line(&mut self, line: &str) -> Result<()> {
        if let Some(question) = line.strip_prefix('?') {
            if self.question.is_some() {
                return Err("a table has one question for its records".into());
            }
            if !self.columns.is_empty() {
                return Err("the question for the records comes before the columns, and one for a column after its name".into());
            }
            self.question = Some(check_question(question)?);
            return Ok(());
        }
        // `check {number}` is a column called so, and so is `check ? Is it right`.
        let is_column = |text: &str| {
            let after = match text.starts_with('{') {
                true => end_of_look(text).map(|end| text[end..].trim_start()),
                false => Some(text).filter(|text| text.starts_with('?')),
            };
            after.is_some_and(|after| after.is_empty() || after.starts_with('?'))
                || condition(text).is_some()
        };
        if let Some(check) = line.strip_prefix("check ")
            && !is_column(check.trim())
        {
            self.checks.push(formula(check)?);
            return Ok(());
        }
        if let Some(rule) = Rule::read(line) {
            self.rules.push(rule?);
            return Ok(());
        }
        // `Name {look} = formula` or `Name {look} ? question`, where the look can
        // hold a `=` and a `?`.
        let end = line.find(['{', '=', '?']).unwrap_or(line.len());
        let (name, mut rest) = (out_of_brackets(line[..end].trim()), &line[end..]);
        let mut look = Look::default();
        if rest.starts_with('{') {
            let end = end_of_look(rest).ok_or("the `{` is not closed")?;
            look = Look::parse(&rest[..end], |attribute| {
                matches!(attribute, Attribute::Key | Attribute::In) || is_of_columns(attribute)
            })?;
            rest = rest[end..].trim();
        }
        let mut column = Column {
            name: name.into(),
            look,
            ..Default::default()
        };
        if let Some(rest) = rest.strip_prefix('=') {
            column.formula = Some(formula(rest)?);
        } else if let Some(question) = rest.strip_prefix('?') {
            column.question = Some(check_question(question)?);
        } else if rest.contains("} when ") || rest.starts_with("when ") {
            return Err(format!(
                "`{rest}`: write a look with a condition on a line of its own, with one pair of braces, as in `{} {{color=red}} when {}<0`",
                column.name, column.name
            ));
        } else if !rest.is_empty() {
            return Err(format!("`{rest}` does not belong here"));
        }
        if column.question.is_some() && column.is_file() {
            return Err(format!(
                "`{}` holds files, which are typed: put the question in another column",
                column.name
            ));
        }
        self.add_column(column)
    }

    fn add_column(&mut self, column: Column) -> Result<()> {
        check_name(&column.name)?;
        let name = column.name.to_lowercase();
        if self.columns.iter().any(|c| c.name.to_lowercase() == name) {
            return Err(format!("there are two columns called `{}`", column.name));
        }
        if self.columns.len() as u32 >= MAX_COLUMNS {
            return Err(format!("a table has {MAX_COLUMNS} columns at most"));
        }
        self.columns.push(column);
        Ok(())
    }

    /// The columns that are typed, in order.
    pub fn typed(&self) -> impl Iterator<Item = &Column> {
        self.columns
            .iter()
            .filter(|column| column.formula.is_none())
    }

    fn read_record(&mut self, row: &str) -> Result<()> {
        let mut texts = read_row(row);
        let typed: Vec<_> = self.typed().collect();
        let places = places(&texts);
        while texts.len() > typed.len() && texts.last().is_some_and(String::is_empty) {
            texts.pop();
        }
        if texts.len() > typed.len() {
            let names: Vec<_> = typed.iter().map(|c| c.name.as_str()).collect();
            return Err(format!(
                "the record has {} values, and the columns to type in are {}: {}",
                texts.len(),
                typed.len(),
                names.join(", ")
            ));
        }
        if self.records.len() as u32 >= MAX_ROWS {
            return Err(format!("a table has {MAX_ROWS} records at most"));
        }
        let number = self.records.len() as u32 + 1;
        let mut marks = Vec::new();
        let mut record: Vec<_> = (1..)
            .zip(&typed)
            .zip(texts.into_iter().chain(std::iter::repeat(String::new())))
            .map(|((place, column), text)| {
                let (input, around) = read_cell(&text, &|text| column.read(text));
                if !around.is_none() {
                    marks.push(((number, place), around));
                }
                input
            })
            .collect();
        while record.last() == Some(&Input::Empty) {
            record.pop();
        }
        // Questions at the end that nobody answered yet need no place.
        let fewest = typed.iter().rposition(|column| column.question.is_none());
        let fewest = fewest.map_or(0, |last| last + 1);
        if !(fewest..=typed.len()).contains(&places) {
            let (places, columns) = (places as u32, typed.len() as u32);
            match self.miscounts.first_mut() {
                Some(Miscount::Record { more, .. }) => *more += 1,
                _ => {
                    self.miscounts.push(Miscount::Record {
                        record: self.records.len() as u32 + 1,
                        places,
                        columns,
                        more: 0,
                    });
                }
            }
        }
        self.records.push(record);
        self.marks.extend(marks);
        Ok(())
    }

    fn write(&self) -> Vec<String> {
        let mut lines = vec![start_of("table", &self.name, &self.look, &self.unknown)];
        lines.extend(self.question.iter().map(|question| format!("? {question}")));
        for column in &self.columns {
            let mut line = written_name(&column.name);
            if !column.look.is_empty() {
                line += " ";
                line += &column.look.write();
            }
            if let Some(formula) = &column.formula {
                line += " = ";
                line += formula;
            }
            if let Some(question) = &column.question {
                line += " ? ";
                line += question;
            }
            lines.push(line);
        }
        lines.extend(self.rules.iter().map(|rule| rule.line(written_name)));
        lines.extend(self.checks.iter().map(|check| format!("check {check}")));
        if !self.records.is_empty() {
            lines.push(String::new());
        }
        let typed: Vec<_> = self.typed().collect();
        // Each has a place for every column, also where it is empty, so that one
        // sees which value is of which column.
        lines.extend((1..).zip(&self.records).map(|(number, record)| {
            let inputs = record.iter().chain(std::iter::repeat(&Input::Empty));
            write_row(
                (1..)
                    .zip(typed.iter().zip(inputs))
                    .map(|(place, (column, input))| {
                        let around = self.marks.get(&(number, place)).copied();
                        let read = |text: &str| column.read(text);
                        write_cell(input, around.unwrap_or_default(), &read, &|| {
                            column.write(input)
                        })
                    }),
            )
        }));
        lines.push(":::".into());
        lines
    }
}

/// The line that a section starts with.
pub(crate) fn start_of(kind: &str, name: &str, look: &Look, unknown: &[String]) -> String {
    let mut options = look.clone();
    options.add_unknown(unknown);
    match options.is_empty() {
        true => format!("::: {kind} {name}"),
        false => format!("::: {kind} {name} {}", options.write()),
    }
}

/// The name of a column at the start of a line, in brackets where it would be
/// read as a check.
fn written_name(name: &str) -> String {
    match name.split(' ').next() {
        Some("check") => format!("[{name}]"),
        _ => name.into(),
    }
}

/// The same above the question of a report, where other words come first and a
/// question can give a name that no table could have.
fn written_name_in_report(name: &str) -> String {
    let word = name.split(' ').next().unwrap_or_default();
    match matches!(word, "across" | "totals" | "chart") || check_name(name).is_err() {
        true => format!("[{name}]"),
        false => name.into(),
    }
}

/// `[check digit]`, the name of a column that would be read as something else.
fn out_of_brackets(name: &str) -> &str {
    let inside = name
        .strip_prefix('[')
        .and_then(|name| name.strip_suffix(']'));
    inside.map_or(name, str::trim)
}

/// Whether a line is the name of a column and its look, `Select {bold}`, also with
/// a condition, and not a question, whatever its first word.
fn is_look(line: &str) -> bool {
    let line = line.trim();
    line.find('{').is_some_and(|start| {
        check_name(out_of_brackets(line[..start].trim())).is_ok()
            && (end_of_look(&line[start..]) == Some(line.len() - start)
                || condition(&line[start..]).is_some())
    })
}

/// Where the `}` that closes it ends.
pub(crate) fn end_of_look(text: &str) -> Option<usize> {
    let (mut quoted, mut escaped) = (false, false);
    for (index, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '}' if !quoted => return Some(index + 1),
            _ => {}
        }
    }
    None
}

fn is_of_columns(attribute: Attribute) -> bool {
    use Attribute::*;
    match attribute {
        Total | Width | Hidden | Scale => true,
        Merge => false,
        attribute => is_of_cells(attribute),
    }
}

impl Column {
    /// A column that is typed, as a table has it on a line.
    pub fn parse(line: &str) -> Result<Self> {
        let mut table = Table::default();
        table.read_line(line.trim())?;
        let column = table.columns.pop();
        let column = column.filter(|column| column.formula.is_none() && column.question.is_none());
        column.ok_or_else(|| format!("`{line}` is not a name of a column with what it holds"))
    }

    pub fn kind(&self) -> Kind {
        self.look.kind()
    }

    /// Whether its text is the path of a file.
    pub fn is_file(&self) -> bool {
        self.look.is_file()
    }

    /// The number format, if it is the one that its kind has, as a file has it.
    pub fn format(&self) -> Option<String> {
        let own = self.look.get(Attribute::Format).map(Into::into);
        own.or_else(|| self.kind().format(true, None))
    }

    /// Reads a value. In a column of text a code such as `2026` or `00123`
    /// stays as it is. In the others a value that does not fit is kept as text.
    pub fn read(&self, text: &str) -> Input {
        let input = Input::parse(text);
        match self.kind() {
            Kind::Text => match input {
                Input::Empty | Input::Formula(_) => input,
                Input::Text(text) => Input::Text(text),
                _ => Input::Text(text.into()),
            },
            Kind::YesNo => match text.to_ascii_lowercase().as_str() {
                "yes" => Input::Boolean(true),
                "no" => Input::Boolean(false),
                _ => input,
            },
            kind => match input {
                // It stays as it is written, and does not fit.
                Input::Number(_, Some(format)) if kind.is_other(&format) => {
                    Input::Text(text.into())
                }
                // The column says how it looks.
                Input::Number(number, _) => Input::Number(number, self.format()),
                input => input,
            },
        }
    }

    /// Whether the value is one that this column is for.
    pub fn fits(&self, input: &Input) -> bool {
        match (self.kind(), input) {
            (_, Input::Empty) => true,
            (Kind::Text, input) => input.as_text().is_some(),
            (Kind::YesNo, input) => matches!(input, Input::Boolean(_)),
            (_, input) => matches!(input, Input::Number(..)),
        }
    }

    /// The spelling with which [`Column::read`] gives the same value.
    pub fn write(&self, input: &Input) -> String {
        match (self.kind(), input) {
            (Kind::Text, Input::Text(text)) if self.read(text) == *input => text.clone(),
            (Kind::Date, Input::Number(number, _)) => Input::Number(*number, self.format()).write(),
            (Kind::Time, Input::Number(number, _)) => {
                Input::Number(*number, Some(TIME_FORMAT.into())).write()
            }
            (Kind::Percent, Input::Number(number, _)) => percent(*number),
            (_, Input::Text(text)) => match self.read(text) == *input {
                true => text.clone(),
                false => format!("'{text}"),
            },
            _ => input.write(),
        }
    }
}

// Reports ---------------------------------------------------------------------

impl Report {
    fn parse(name: &str, options: &Look, lines: &[&str]) -> Result<Self, (usize, String)> {
        let mut report = Report {
            name: name.into(),
            unknown: options.unknown().to_vec(),
            ..Default::default()
        };
        let Some(start) = lines.iter().position(|line| is_question(line)) else {
            return Err((
                0,
                "a report needs a question that starts with `select`, a formula that starts with `=`, or a question for an AI that starts with `?`"
                    .into(),
            ));
        };
        for (number, line) in lines[..start].iter().enumerate() {
            report
                .read_line(line.trim())
                .map_err(|message| (number, message))?;
        }
        if Note::starts(lines[start]) {
            let note = Note::parse(&lines[start..]);
            report.note = Some(note.map_err(|message| (start, message))?);
            return Ok(report);
        }
        if let Some(text) = lines[start].trim_start().strip_prefix('=') {
            report.formula = Some(formula(text).map_err(|message| (start, message))?);
            return match lines[start + 1..]
                .iter()
                .position(|line| !line.trim().is_empty())
            {
                Some(more) => Err((
                    start + 1 + more,
                    "the formula of a report is one line, and the last one".into(),
                )),
                None => Ok(report),
            };
        }
        let sql: Vec<_> = lines[start..].iter().map(|line| line.trim_end()).collect();
        report.sql = sql
            .join("\n")
            .trim_end()
            .trim_end_matches(';')
            .trim_end()
            .into();
        Ok(report)
    }

    /// Reads the lines of a report by themselves, without the name.
    pub fn read(text: &str) -> std::result::Result<Self, String> {
        let lines: Vec<&str> = text.trim_start().lines().collect();
        if lines
            .iter()
            .any(|line| line.starts_with(":::") || line.trim() == ":::")
        {
            return Err("`:::` ends a section, and cannot be in it".into());
        }
        let report = Self::parse("Report", &Look::default(), &lines);
        report.map_err(|(_, message)| message)
    }

    /// A line above the question.
    fn read_line(&mut self, line: &str) -> Result<()> {
        let end = line.find(|c: char| c.is_whitespace() || c == '{');
        let (word, rest) = line.split_at(end.unwrap_or(line.len()));
        let rest = rest.trim();
        if let Some((look, when)) = condition(line) {
            self.rules.push(Rule::parse(None, look, when)?);
            return Ok(());
        }
        // `totals {bold}` is a column called so.
        match word {
            "" if rest.is_empty() => {}
            "across" if !rest.starts_with('{') => {
                let name = out_of_brackets(rest);
                if name.is_empty() || self.across.is_some() {
                    return Err("one column goes across: `across Month`".into());
                }
                self.across = Some(name.into());
            }
            "totals" if !rest.starts_with('{') => {
                self.totals = Totals::parse(rest).ok_or(
                    "say which totals: `totals below`, `totals right` for what goes across, `totals groups`, or several of them",
                )?;
            }
            "chart" if !rest.starts_with('{') => {
                return Err("a chart is a section of its own: `::: chart Name`, then `[window Name of the report] {show=line}`".into());
            }
            "folded" if rest.starts_with('|') => {
                let mut path = read_row(&rest[1..]);
                path.truncate(places(&path));
                self.folded.push(write_row(path.into_iter()));
            }
            _ => {
                let (column, look) = match named_in_brackets(line) {
                    Some(parts) => parts,
                    None => {
                        let (column, look) = split_look(line);
                        let column = out_of_brackets(column);
                        check_name(column)?;
                        (column, look)
                    }
                };
                if let Some((look, when)) = condition(look) {
                    self.rules
                        .push(Rule::parse(Some(column.into()), look, when)?);
                    return Ok(());
                }
                self.columns
                    .push((column.into(), Look::parse(look, is_of_columns)?));
            }
        }
        Ok(())
    }

    /// What a group is of, as a row: its value in each of the first columns.
    pub fn path(values: impl Iterator<Item = Input>) -> String {
        write_row(values.map(|value| match value {
            Input::Text(text) => text,
            value => value.write(),
        }))
    }

    fn write(&self) -> Vec<String> {
        let mut lines = vec![start_of(
            "report",
            &self.name,
            &Look::default(),
            &self.unknown,
        )];
        lines.extend(self.columns.iter().map(|(name, look)| {
            let name = written_name_in_report(name);
            format!("{name} {}", look.write())
        }));
        let rules = self.rules.iter();
        lines.extend(rules.map(|rule| rule.line(written_name_in_report)));
        lines.extend(self.across.iter().map(|name| format!("across {name}")));
        lines.extend(self.totals.line());
        lines.extend(self.folded.iter().map(|path| format!("folded {path}")));
        if lines.len() > 1 {
            lines.push(String::new());
        }
        match (&self.note, &self.formula) {
            (Some(note), _) => lines.extend(note.write()),
            (None, Some(formula)) => lines.push(format!("= {formula}")),
            (None, None) => lines.extend(self.sql.lines().map(Into::into)),
        }
        lines.push(":::".into());
        lines
    }
}

/// Whether what a report is made from starts here.
pub(crate) fn is_question(line: &str) -> bool {
    let word = line.split_whitespace().next().unwrap_or_default();
    let is_sql = word.eq_ignore_ascii_case("select") || word.eq_ignore_ascii_case("with");
    word.starts_with('=') || Note::starts(line) || is_sql && !is_look(line)
}

/// `[Yes / no] {bold}`, the name of a column of a report and its look, also with a
/// condition. A question can give a name that no table could have.
fn named_in_brackets(line: &str) -> Option<(&str, &str)> {
    let inside = line.strip_prefix('[')?;
    inside.match_indices(']').find_map(|(end, _)| {
        let (name, look) = (inside[..end].trim(), inside[end + 1..].trim());
        let is_whole = look.starts_with('{') && end_of_look(look) == Some(look.len())
            || condition(look).is_some();
        (is_whole && !name.is_empty()).then_some((name, look))
    })
}

// Charts ----------------------------------------------------------------------

impl Charts {
    fn parse(name: &str, options: &Look, lines: &[&str]) -> Result<Self, (usize, String)> {
        let mut charts = Charts {
            name: name.into(),
            unknown: options.unknown().to_vec(),
            ..Default::default()
        };
        let mut next = 0;
        for (number, line) in lines.iter().enumerate() {
            if line.trim().is_empty() || number < next {
                continue;
            }
            let read = slide_format::read_thing(&lines[number..], number);
            let read = read.filter(|(thing, _)| matches!(thing.kind, Of::Window(_)));
            let (chart, count) = read.ok_or_else(|| {
                let message = format!(
                    "`{}` is not a chart: write `[window Plan!A1:C5] {{show=column}}`",
                    line.trim()
                );
                (number, message)
            })?;
            next = number + count;
            charts.charts.push(chart);
        }
        Ok(charts)
    }

    fn write(&self) -> Vec<String> {
        let mut lines = vec![start_of(
            "chart",
            &self.name,
            &Look::default(),
            &self.unknown,
        )];
        lines.extend(self.charts.iter().flat_map(write_thing));
        lines.push(":::".into());
        lines
    }
}
