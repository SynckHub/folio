//! Questions about tables, answered by SQLite in memory. It is never saved.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::Ordering},
    time::Duration,
};

use folio_format::NumberFormat;
pub use folio_format::shows_a_date;
use ironcalc_base::{
    clock::{at_time, with_seed},
    get_milliseconds_since_epoch,
    types::{Cell, SheetData},
};
use rusqlite::{
    Connection, Statement,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::{Value, ValueRef},
};
use sheet_format::{
    Attribute, Cells, DATE_FORMAT, DATE_TIME_FORMAT, Input, Kind as Type, Look, MAX_COLUMNS,
    MAX_ROWS, Totals,
};
use web_time::Instant;

use crate::{
    book::{Again, Book, Result, is_error, stored_text, time_zone},
    buttons::Narrowed,
    change::lines::next,
    doc::{Column, Group, Id, Item, Kind, Section},
    edit::{question_name, question_pieces, question_tables},
    formula::quote,
    pivot::{Order, Question, Show},
    report::{as_name, distinct},
    trace::Source,
    words::{At, Words},
};

/// How long a question can take.
const PATIENCE: Duration = Duration::from_secs(10);

pub(crate) struct Database {
    /// Only one thread asks, but a book can be read by several.
    connection: Mutex<Connection>,
    /// The tables with their columns, as they were made.
    made: HashMap<Id, String>,
    loaded: HashMap<Id, Loaded>,
    /// The columns of the grids that questions name, by what their first row shows. The key of
    /// each is its number there.
    grids: HashMap<Id, Vec<Column>>,
}

struct Loaded {
    cells: SheetData,
    records: u32,
    /// The row that only adds up.
    total: Option<u32>,
    /// The columns that hold an error, and which one.
    errors: HashMap<u32, String>,
}

/// The answer to a question.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub columns: Vec<String>,
    /// The column that each one shows as it is, if it does.
    pub(crate) sources: Vec<Option<(Id, u32)>>,
    /// The column that each one adds up, or is the lowest or highest of.
    pub(crate) totals: Vec<Option<(Id, u32)>>,
    pub rows: Vec<Vec<Input>>,
    /// If the values of a column became columns: how many stay at the left, and
    /// what the values are called.
    pub(crate) turned: Option<(usize, String)>,
    /// The rows that add up others, and how many of the first columns say which.
    pub(crate) total_rows: BTreeMap<usize, usize>,
    /// Whether the last column does.
    pub(crate) has_side: bool,
    /// The values of the columns that went across.
    pub(crate) crossed: Vec<Input>,
}

/// A row of an answer, or one that adds up some.
#[derive(Clone, Debug, Default)]
pub(crate) struct Made {
    pub values: Vec<Input>,
    /// How many of the first columns say what it adds up, if it does.
    pub total_of: Option<usize>,
    /// It is of all that goes across.
    pub is_side: bool,
}

/// What a question looks at.
pub(crate) type Reads = Vec<(String, String)>;

/// So many cells of a table are written again one by one, and not all of it.
const FEW: usize = 1000;

/// What SQLite calls the number of a record, unless a column is called so.
fn row_name(columns: &[Column]) -> Option<&'static str> {
    ["rowid", "_rowid_", "oid"].into_iter().find(|name| {
        let mut columns = columns.iter();
        !columns.any(|column| column.name.eq_ignore_ascii_case(name))
    })
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl Database {
    pub fn new() -> Self {
        let connection = Connection::open_in_memory().expect("SQLite works in memory");
        let _ = connection.set_limit(Limit::SQLITE_LIMIT_COLUMN, 2000);
        let _ = connection.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0);
        // Sorting a long list stays in memory.
        let _ = connection.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA cache_size = -200000");
        Self {
            connection: Mutex::new(connection),
            made: HashMap::new(),
            loaded: HashMap::new(),
            grids: HashMap::new(),
        }
    }

    fn connection(&self) -> MutexGuard<'_, Connection> {
        let connection = self.connection.lock();
        connection.unwrap_or_else(PoisonError::into_inner)
    }

    /// What a question finds in a section.
    fn columns<'a>(&'a self, section: &'a Section) -> &'a [Column] {
        match section.grid() {
            Some(_) => self.grids.get(&section.id).map_or(&[], |columns| columns),
            None => section.columns(),
        }
    }

    /// Makes a table for a section, if it is not there as it should.
    fn make(&mut self, section: &Section) -> Result<()> {
        let columns: Vec<_> = self
            .columns(section)
            .iter()
            // A type that SQLite does not know leaves the values as they are,
            // and tells us later where a column comes from.
            .map(|c| format!("{} BLOB_k{}_{}", quoted(&c.name), section.id, c.key))
            .collect();
        let text = format!(
            "CREATE TABLE {} ({})",
            quoted(&section.name),
            columns.join(", ")
        );
        if self.made.get(&section.id) == Some(&text) {
            return Ok(());
        }
        self.drop(section.id);
        if columns.is_empty() {
            return Ok(());
        }
        self.connection()
            .execute_batch(&text)
            .map_err(|error| error.to_string())?;
        self.made.insert(section.id, text);
        Ok(())
    }

    fn drop(&mut self, id: Id) {
        self.loaded.remove(&id);
        if let Some(text) = self.made.remove(&id) {
            // Up to the columns, and the name can have a `(` in it.
            let mut inside = false;
            let end = text.find(|c: char| {
                inside ^= c == '"';
                c == '(' && !inside
            });
            let name = &text["CREATE TABLE ".len()..end.unwrap_or(text.len())];
            let _ = self
                .connection()
                .execute_batch(&format!("DROP TABLE {name}"));
        }
    }

    /// Runs a question that can only read. Without rows it only says what the
    /// columns are.
    pub(crate) fn ask(&self, sql: &str, rows: bool) -> Result<(Answer, Reads)> {
        self.ask_of(&Vec::new(), sql, rows)
    }

    /// The same where only some records of these sections are there.
    pub(crate) fn ask_of(
        &self,
        narrowed: &Narrowed,
        sql: &str,
        rows: bool,
    ) -> Result<(Answer, Reads)> {
        let reads: Arc<Mutex<Reads>> = Arc::default();
        let seen = Arc::clone(&reads);
        let allow = move |context: AuthContext<'_>| match context.action {
            AuthAction::Select | AuthAction::Recursive => Authorization::Allow,
            AuthAction::Function { function_name }
                if !function_name.eq_ignore_ascii_case("load_extension") =>
            {
                Authorization::Allow
            }
            AuthAction::Read {
                table_name,
                column_name,
            } => {
                if let Ok(mut seen) = seen.lock() {
                    seen.push((table_name.into(), column_name.into()));
                }
                Authorization::Allow
            }
            _ => Authorization::Deny,
        };
        let start = Instant::now();
        let connection = self.connection();
        // A view of the session stands before the table with its name.
        for (name, only) in narrowed {
            let name = quoted(name);
            let view = format!("CREATE TEMP VIEW {name} AS SELECT * FROM main.{name} WHERE {only}");
            connection.execute_batch(&view).map_err(explain)?;
        }
        connection.authorizer(Some(allow)).map_err(explain)?;
        connection
            .progress_handler(10_000, Some(move || start.elapsed() > PATIENCE))
            .map_err(explain)?;
        let answer = Self::read(&connection, sql, rows);
        let none: Option<fn(AuthContext<'_>) -> Authorization> = None;
        connection.authorizer(none).map_err(explain)?;
        let none: Option<fn() -> bool> = None;
        connection.progress_handler(0, none).map_err(explain)?;
        for (name, _) in narrowed {
            let view = format!("DROP VIEW temp.{}", quoted(name));
            connection.execute_batch(&view).map_err(explain)?;
        }
        let reads = std::mem::take(&mut *reads.lock().map_err(|_| "it stopped")?);
        Ok((answer?, reads))
    }

    fn read(connection: &Connection, sql: &str, rows: bool) -> Result<Answer> {
        let mut statement = connection.prepare(sql).map_err(explain)?;
        if !statement.readonly() || statement.column_count() == 0 {
            return Err("a question starts with `select`".into());
        }
        if statement.parameter_count() > 0 {
            return Err("a question has no `?` or `:name` to fill in".into());
        }
        if statement.column_count() as u32 > MAX_COLUMNS {
            return Err("the answer has too many columns".into());
        }
        let mut answer = Answer::default();
        let names = statement.column_names().into_iter();
        answer.columns = distinct(names.map(|name| name.trim().to_string()));
        answer.sources = sources(&statement);
        // Without `sum` the same question shows the column that was added up.
        let of_sums = match Question::read(sql).filter(|question| !question.values.is_empty()) {
            Some(question) => Some(question.of_sums()),
            None => without_totals(sql),
        };
        answer.totals = match of_sums.map(|sql| connection.prepare(&sql)) {
            Some(Ok(statement)) if statement.column_count() == answer.columns.len() => {
                sources(&statement)
            }
            _ => vec![None; answer.columns.len()],
        };
        if !rows {
            return Ok(answer);
        }
        let count = answer.columns.len();
        let mut found = statement.query([]).map_err(explain)?;
        while let Some(row) = found.next().map_err(explain)? {
            if answer.rows.len() as u32 >= MAX_ROWS - 1 {
                return Err(format!("the answer has more than {} rows", MAX_ROWS - 1));
            }
            let row = (0..count).map(|index| match row.get_ref(index) {
                Ok(ValueRef::Integer(number)) => Input::Number(number as f64, None),
                Ok(ValueRef::Real(number)) => Input::Number(number, None),
                Ok(ValueRef::Text(text)) => {
                    let text = String::from_utf8_lossy(text);
                    match Input::parse(&text) {
                        // Dates are text for SQLite.
                        Input::Number(number, Some(format))
                            if format == DATE_FORMAT || format == DATE_TIME_FORMAT =>
                        {
                            Input::Number(number, Some(format))
                        }
                        _ => Input::Text(text.into()),
                    }
                }
                _ => Input::Empty,
            });
            answer.rows.push(row.collect());
        }
        Ok(answer)
    }
}

fn explain(error: rusqlite::Error) -> String {
    let text = match &error {
        rusqlite::Error::SqliteFailure(_, Some(text)) => text.clone(),
        rusqlite::Error::SqlInputError { msg, .. } => msg.clone(),
        rusqlite::Error::MultipleStatement => return "ask one question at a time".into(),
        error => error.to_string(),
    };
    if text == "interrupted" {
        return format!("the question took more than {} seconds", PATIENCE.as_secs());
    }
    if text.starts_with("not authorized") {
        return "a question can only read tables, reports and grids".into();
    }
    for (prefix, clear) in [
        (
            "no such table: ",
            "there is no table, report or grid called",
        ),
        ("no such column: ", "there is no column called"),
        ("no such function: ", "there is no function called"),
    ] {
        if let Some(name) = text.strip_prefix(prefix) {
            return format!("{clear} `{name}`");
        }
    }
    text
}

impl Book {
    /// The last row of a grid, if it adds up what is over it and so is no record.
    fn total_row(&self, section: &Section) -> Option<u32> {
        section.grid()?;
        let (rows, columns) = section.size();
        let is_filled = |row: &u32| {
            let mut columns = 1..=columns;
            columns.any(|column| self.value(section.id, *row, column) != Input::Empty)
        };
        let last = (2..=rows).rev().find(is_filled)?;
        let mut columns = 1..=columns;
        columns
            .any(|column| self.total_in(section.id, last, column).is_some())
            .then_some(last)
    }

    /// Puts the records of a table, or of a report, where questions find them.
    fn load(&mut self, id: Id) -> Result<()> {
        let sheet = self.sheet(id);
        let Some(section) = self.doc.section(id) else {
            return Ok(());
        };
        self.database.make(section)?;
        let columns = &self.database.columns(section).to_vec()[..];
        if columns.is_empty() {
            return Ok(());
        }
        let records = section.size().0 - 1;
        let total = self.total_row(section);
        let cells = &self.model.workbook.worksheets[sheet as usize].sheet_data;
        let mut errors = HashMap::new();
        let name = quoted(&section.name);
        let marks = vec!["?"; columns.len()].join(",");
        let typed: Vec<_> = columns.iter().map(Column::typed).collect();
        let is_grid = section.grid().is_some();
        let is_free = is_grid || section.report().is_some();
        // The column of the sheet that has it, and the other way round.
        let place = |index: usize| match is_grid {
            true => columns[index].key as i32,
            false => index as i32 + 1,
        };
        let index_of = |column: i32| match is_grid {
            true => columns.iter().position(|there| there.key as i32 == column),
            false => Some(column as usize - 1).filter(|index| *index < columns.len()),
        };
        let value = |index: usize, cell: &Cell| {
            let free = columns[index].formula.is_some() || is_free;
            value_for(&typed[index], free, &self.value_of(cell))
        };
        // Only the records that changed are written again, if they are few.
        if let Some(loaded) = self.database.loaded.get(&id)
            && loaded.records == records
            && loaded.total == total
            && loaded.errors.is_empty()
        {
            let mut differences = loaded.cells.differences(cells);
            let few: Vec<_> = differences.by_ref().take(FEW).collect();
            let are_all = differences.next().is_none();
            drop(differences);
            let known = |(row, column, _, cell): &(i32, i32, _, Option<Cow<Cell>>)| {
                // The names of the columns are in the table itself.
                let is_error = cell.as_deref().is_some_and(|cell| is_error(cell).is_some());
                *row == 1 || !is_error && (is_grid || index_of(*column).is_some())
            };
            if few.is_empty() {
                return Ok(());
            }
            if are_all
                && few.iter().all(known)
                && let Some(row_name) = row_name(columns)
            {
                // Empty rows of a grid are no records, so there can be more or fewer of them.
                let is_blank = |row: i32| {
                    let mut all = 0..columns.len();
                    all.all(|index| {
                        let cell = cells.cell(row, place(index));
                        cell.is_none_or(|cell| value(index, &cell) == Value::Null)
                    })
                };
                let write = || -> rusqlite::Result<bool> {
                    let connection = self.database.connection();
                    for (row, column, _, cell) in &few {
                        let is_record = *row > 1 && Some(*row as u32) != total;
                        let Some(index) = index_of(*column).filter(|_| is_record) else {
                            continue;
                        };
                        if *row as u32 > records + 1 {
                            continue;
                        }
                        let column = quoted(&columns[index].name);
                        let value = cell.as_deref().map_or(Value::Null, |c| value(index, c));
                        let sql = format!("UPDATE {name} SET {column} = ? WHERE {row_name} = ?");
                        let mut update = connection.prepare_cached(&sql)?;
                        let count = update.execute((value, *row))?;
                        if is_grid && (count == 0 || is_blank(*row)) {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                };
                let is_written = write().map_err(|error| error.to_string())?;
                if is_written {
                    let cells = cells.clone();
                    drop(few);
                    if let Some(loaded) = self.database.loaded.get_mut(&id) {
                        loaded.cells = cells;
                    }
                    return Ok(());
                }
            }
        }
        let mut fill = || -> rusqlite::Result<()> {
            let connection = self.database.connection();
            connection.execute_batch(&format!("BEGIN; DELETE FROM {name}"))?;
            {
                // Each record has the number of its row in the sheet.
                let sql = match row_name(columns) {
                    Some(row_name) => {
                        let names: Vec<_> = columns.iter().map(|c| quoted(&c.name)).collect();
                        let names = names.join(",");
                        format!("INSERT INTO {name} ({names},{row_name}) VALUES ({marks},?)")
                    }
                    None => format!("INSERT INTO {name} VALUES ({marks})"),
                };
                let has_number = row_name(columns).is_some();
                let mut insert = connection.prepare(&sql)?;
                let is_record = |row: &u32| !section.is_total(*row) && Some(*row) != total;
                for row in (2..=records + 1).filter(is_record) {
                    let mut is_blank = is_grid;
                    for (index, column) in columns.iter().enumerate() {
                        let cell = cells.cell(row as i32, place(index));
                        let value = match cell.as_deref() {
                            None => Value::Null,
                            Some(cell) => {
                                if let Some(error) = is_error(cell) {
                                    errors
                                        .entry(column.key)
                                        .or_insert_with(|| format!("{error} in row {row}"));
                                }
                                value(index, cell)
                            }
                        };
                        is_blank &= value == Value::Null;
                        insert.raw_bind_parameter(index + 1, value)?;
                    }
                    if is_blank {
                        continue;
                    }
                    if has_number {
                        insert.raw_bind_parameter(columns.len() + 1, row)?;
                    }
                    insert.raw_execute()?;
                }
            }
            connection.execute_batch("COMMIT")
        };
        if let Err(error) = fill() {
            let _ = self.database.connection().execute_batch("ROLLBACK");
            return Err(error.to_string());
        }
        let loaded = Loaded {
            cells: cells.clone(),
            records,
            total,
            errors,
        };
        self.database.loaded.insert(id, loaded);
        Ok(())
    }

    /// The value that a cell shows, with its number format.
    pub fn value_of(&self, cell: &Cell) -> Input {
        use ironcalc_base::cell::CellValue;
        if let Some(error) = is_error(cell) {
            return Input::Error(error.to_string());
        }
        let shared = &self.model.workbook.shared_strings;
        let language = ironcalc_base::language::get_default_language();
        match cell.value(shared, language) {
            CellValue::None => Input::Empty,
            CellValue::String(text) => Input::Text(text),
            CellValue::Boolean(value) => Input::Boolean(value),
            CellValue::Number(number) => {
                let format = self.number_format(cell.get_style());
                let format = format.map(|format| format.to_string());
                Input::Number(number, format)
            }
        }
    }

    /// The grids that questions name, with the columns that their first rows name now.
    fn grids_asked<'a>(&self, sql: impl Iterator<Item = &'a str>) -> HashMap<Id, Vec<Column>> {
        let tables = sql.flat_map(question_tables);
        let grids = tables.filter_map(|name| self.doc.named(&name));
        let grids = grids.filter(|section| section.grid().is_some());
        grids
            .map(|section| (section.id, self.columns_named(section)))
            .collect()
    }

    /// The columns of a grid that have a name in its first row, with the look of their first
    /// record.
    pub(crate) fn columns_named(&self, section: &Section) -> Vec<Column> {
        let sheet = self.worksheet(section.id);
        let named: Vec<(u32, String)> = (1..=section.size().1)
            .filter_map(|column| {
                let cell = sheet.sheet_data.cell(1, column as i32)?;
                let name = as_name(&self.show_cell(&cell, NumberFormat::ENGLISH).text);
                (!name.is_empty()).then_some((column, name))
            })
            .collect();
        let names = distinct(named.iter().map(|(_, name)| name.clone()));
        let columns = named.into_iter().zip(names);
        columns
            .map(|((key, _), name)| {
                let mut look = Look::default();
                let first = self.look(section.id, 2, key);
                for attribute in [Attribute::Format, Attribute::Align, Attribute::Type] {
                    if let Some(value) = first.get(attribute) {
                        look.set(attribute, value);
                    }
                }
                Column {
                    key,
                    name,
                    look,
                    formula: None,
                    question: None,
                }
            })
            .collect()
    }

    /// Whether a question names this grid.
    pub(crate) fn is_asked(&self, grid: Id) -> bool {
        self.database.grids.contains_key(&grid)
    }

    /// Whether the first row of a grid that a question names is not as it was then.
    fn are_grids_renamed(&self) -> bool {
        let mut grids = self.database.grids.iter();
        grids.any(|(id, columns)| {
            let section = self.doc.section(*id);
            section.is_none_or(|section| self.columns_named(section) != *columns)
        })
    }

    /// Finds the columns of the reports, without answering them, and those of the grids that they
    /// or this question name.
    pub(crate) fn name_answers(&mut self, sql: Option<&str>) {
        let doc = Arc::clone(&self.doc);
        let reports = doc.sections().filter_map(Section::report);
        let all = reports.map(|report| report.sql.as_str()).chain(sql);
        self.database.grids = self.grids_asked(all);
        let there: HashSet<Id> = doc.sections().map(|section| section.id).collect();
        let gone: Vec<Id> = self.database.made.keys().copied().collect();
        // Two sections can have changed names with each other.
        for id in gone {
            let same = doc.section(id).is_some_and(|section| {
                self.database.made[&id]
                    .starts_with(&format!("CREATE TABLE {} (", quoted(&section.name)))
            });
            if !there.contains(&id) || !same {
                self.database.drop(id);
            }
        }
        let mut waiting = Vec::new();
        for section in doc.sections() {
            match &section.kind {
                Kind::Text(_) | Kind::Charts(_) | Kind::Buttons(_) => {}
                // One that nobody asks about has no columns, and is not made.
                Kind::Table(_) | Kind::Grid(_) => _ = self.database.make(section),
                Kind::Report(report) => {
                    self.database.drop(section.id);
                    match report.formula {
                        _ if report.note.is_some() => {}
                        Some(_) => _ = self.database.make(section),
                        None => waiting.push((section.id, report.sql.clone())),
                    }
                }
            }
        }
        // One can ask about another.
        while !waiting.is_empty() {
            let mut later = Vec::new();
            let count = waiting.len();
            for (id, sql) in waiting {
                match self.database.ask(&sql, false) {
                    Ok((answer, _)) => {
                        // What goes across is only known with the answer.
                        let report = self.doc.section(id).and_then(Section::report);
                        if report.is_some_and(|report| report.across.is_none()) {
                            self.set_answer_columns(id, &answer);
                        }
                        if let Some(section) = self.doc.section(id) {
                            let _ = self.database.make(section);
                        }
                    }
                    Err(problem) => later.push((id, sql, problem)),
                }
            }
            if later.len() == count {
                for (id, sql, problem) in later {
                    let problem = self.explain_names(&sql, problem);
                    self.set_answer_columns(id, &Answer::default());
                    self.set_problem(id, Some(problem));
                }
                break;
            }
            waiting = later.into_iter().map(|(id, sql, _)| (id, sql)).collect();
        }
    }

    /// Adds to what is wrong with a question which name needs double quotes: one
    /// that is a word of SQL too, such as `Order`, or that has a space.
    fn explain_names(&self, sql: &str, problem: String) -> String {
        if let Some(name) = problem
            .strip_prefix("there is no table, report or grid called `")
            .and_then(|rest| rest.strip_suffix('`'))
            && let Some(section) = self.doc.named(name)
        {
            if let Some(why) = self.is_text_only(&section.name) {
                return why;
            }
            return match &section.kind {
                Kind::Report(report) => match &report.problem {
                    Some(problem) => format!("`{name}` has no answer: {problem}"),
                    None => format!("`{name}` has no answer"),
                },
                _ => format!(
                    "`{name}` has no names in its first row, which is where a question finds its columns: write them there, or make a report with `= {}!A3:D9`, and ask that one",
                    quote(&section.name)
                ),
            };
        }
        // It goes above the question.
        let mut lines = sql.lines().skip(1);
        if lines.any(|line| line.split_whitespace().next() == Some("across")) {
            return format!("{problem}: a line `across …` goes above the question");
        }
        let near = problem
            .strip_prefix("near \"")
            .and_then(|rest| rest.strip_suffix("\": syntax error"));
        let missing = problem
            .strip_prefix("there is no column called `")
            .and_then(|rest| rest.strip_suffix('`'));
        let columns = || self.doc.sections().flat_map(|s| s.columns());
        let name = if let Some(missing) = missing {
            let start = format!("{} ", missing.to_lowercase());
            columns().find(|column| column.name.to_lowercase().starts_with(&start))
        } else {
            let pieces = question_pieces(sql);
            columns()
                .find(|c| near.is_some_and(|near| c.name.eq_ignore_ascii_case(near)))
                .filter(|column| question_name(&column.name) != column.name)
                .or_else(|| {
                    // The word after it can be the one that cannot be read, and
                    // a name with a space is more than one word.
                    let text = sql.to_lowercase();
                    columns().find(|c| {
                        question_name(&c.name) != c.name
                            && match c.name.contains(' ') {
                                true => {
                                    text.contains(&c.name.to_lowercase())
                                        && !text.contains(&quoted(&c.name).to_lowercase())
                                }
                                false => pieces.iter().any(|(word, _)| *word == c.name),
                            }
                    })
                })
                .filter(|_| near.is_some() || problem == "incomplete input")
        };
        match name {
            Some(column) => format!(
                "{problem}: write the column {} in double quotes",
                quoted(&column.name)
            ),
            None => problem,
        }
    }

    fn set_problem(&mut self, id: Id, problem: Option<String>) {
        let report = self.doc.section(id).and_then(Section::report);
        if report.is_some_and(|report| report.problem != problem)
            && let Some(Kind::Report(report)) = self
                .doc_mut()
                .section_mut(id)
                .map(|section| &mut section.kind)
        {
            report.problem = problem;
        }
    }

    /// Says whether they are others than before.
    pub(crate) fn set_answer_columns(&mut self, id: Id, answer: &Answer) -> bool {
        let names = &answer.columns;
        let report = self.doc.section(id).and_then(Section::report);
        let same = report.is_some_and(|report| {
            report.columns.len() == names.len()
                && report
                    .columns
                    .iter()
                    .zip(names)
                    .all(|(c, name)| c.name == *name)
                && report.turned == answer.turned
                && report.has_side == answer.has_side
                && report.crossed == answer.crossed
                // Those of a report that was just read have none.
                && !report.looks_differ()
        });
        if same {
            return false;
        }
        let records = report.map_or(0, |report| report.records);
        let width = report.map_or(0, |report| report.columns.len());
        // Formulas that use a column that goes away keep the text they have.
        let gone: Vec<u32> = report
            .iter()
            .flat_map(|report| &report.columns)
            .filter(|column| {
                !names
                    .iter()
                    .any(|name| name.to_lowercase() == column.name.to_lowercase())
            })
            .map(|column| column.key)
            .collect();
        let is_gone = |(of, first, last): &(Id, u32, u32)| {
            *of == id && (gone.contains(first) || gone.contains(last))
        };
        let hidden: Vec<String> = gone
            .iter()
            .flat_map(|key| self.hidden_names(id, *key))
            .collect();
        let mut again = self.formulas_with(&hidden, &[]);
        // The conditions of its looks read the names again. One that waits for that already has
        // the names from before they went away.
        let waits = |item: Item| {
            let mut again = self.again.iter();
            again.any(|again| matches!(again, Again::Item(_, of, _) if *of == item))
        };
        let words = Words::new(&self.doc);
        let rules = self.doc.section(id).map_or(&[][..], Section::column_rules);
        let rules = rules.iter().filter(|rule| !waits(rule.when));
        again.extend(rules.map(|rule| {
            let text = words.external(&self.item(rule.when), At::Item(id));
            Again::Item(id, rule.when, text)
        }));
        self.again.extend(again);
        if self.doc.spans.iter().any(is_gone) {
            self.doc_mut().spans.retain(|span| !is_gone(span));
        }
        let doc = self.doc_mut();
        let counters = doc.counters.clone();
        if let Some(Kind::Report(report)) = doc.section_mut(id).map(|section| &mut section.kind) {
            let mut before = std::mem::take(&mut report.columns);
            for name in names {
                let lower = name.to_lowercase();
                let old = before.iter().position(|c| c.name.to_lowercase() == lower);
                let mut column = match old {
                    Some(index) => before.remove(index),
                    None => Column {
                        key: next(&counters.key),
                        name: name.clone(),
                        look: Look::default(),
                        formula: None,
                        question: None,
                    },
                };
                column.name = name.clone();
                report.columns.push(column);
            }
            report.turned.clone_from(&answer.turned);
            report.has_side = answer.has_side;
            report.crossed.clone_from(&answer.crossed);
            report.give_looks();
        }
        // Nothing is left of the columns that are too many.
        if names.len() < width {
            let cells = &mut self.worksheet_mut(id).sheet_data;
            for row in 1..=records + 1 {
                for column in names.len() + 1..=width {
                    cells.remove_cell(row as i32, column as i32);
                }
            }
        }
        true
    }

    /// Finds the columns of the reports again, and what uses them. `renamed` is
    /// after some were found with their answer.
    fn refresh_answers(&mut self, renamed: bool) {
        let reports = self
            .doc
            .sections()
            .filter(|section| section.report().is_some());
        // Formulas can have the name of one already, from before it had columns.
        let (words, names): (Vec<String>, Vec<String>) = reports
            .map(|section| (section.name.to_lowercase(), format!("_q{}", section.id)))
            .unzip();
        // The last one can just have become a text.
        if words.is_empty() && self.again.is_empty() {
            return;
        }
        let keys = self.doc.counters.key.load(Ordering::Relaxed);
        self.name_answers(None);
        self.define_names();
        // These have words that nothing else knows any more.
        let again = std::mem::take(&mut self.again);
        self.type_again(again);
        if renamed || self.doc.counters.key.load(Ordering::Relaxed) != keys {
            self.type_again(self.formulas_with(&names, &words));
        }
    }

    /// Calculates everything: the engine, then the reports, then what reads them.
    /// It is all at one time, in whole seconds.
    pub(crate) fn calculate(&mut self) {
        self.seen().clear();
        let moment = self.moment.as_ref();
        self.calculated = match moment {
            Some(moment) => moment.seconds,
            None => get_milliseconds_since_epoch() / 1000,
        };
        let seed = moment.map(|moment| moment.seed);
        let zone = moment.map_or(time_zone(), |moment| &moment.zone);
        if self.model.workbook.settings.tz != zone {
            let zone = zone.to_string();
            self.model
                .set_timezone(&zone)
                .expect("only zones that there are");
        }
        at_time(self.calculated * 1000, || {
            let mut run = || {
                self.calculate_now();
                self.mark();
                if self.leave_rows_out() {
                    self.calculate_now();
                    self.mark();
                }
            };
            match seed {
                Some(seed) => with_seed(seed, run),
                None => run(),
            }
        });
    }

    fn calculate_now(&mut self) {
        // Each time, at least the next one of those that need each other finds
        // its columns.
        let reports = self.doc.sections().filter(|s| s.report().is_some());
        let rounds = reports.count() + self.database.grids.len() + 1;
        for round in 0..=rounds {
            if !self.calculate_once(round > 0) {
                break;
            }
        }
    }

    /// Says whether a report has other columns than before, which others can
    /// read. Those of a question are known before it is answered, and those of a
    /// formula, or that go across, are not.
    fn calculate_once(&mut self, renamed: bool) -> bool {
        self.refresh_answers(renamed);
        self.name_in_texts();
        self.model.evaluate();
        self.settled = self.model.loop_result().1;
        if self.are_grids_renamed() {
            return true;
        }
        let reports: Vec<Id> = self
            .doc
            .sections()
            .filter(|section| section.report().is_some())
            .map(|section| section.id)
            .collect();
        if reports.is_empty() {
            return false;
        }
        // What each asks about; those that others need come first.
        let mut reads: HashMap<Id, Vec<Source>> = HashMap::new();
        for id in &reports {
            reads.extend(self.read_by_report(*id).map(|read| (*id, read)));
        }
        let mut order: Vec<Id> = Vec::new();
        while order.len() < reads.len() {
            let next = reports.iter().find(|id| {
                !order.contains(id)
                    && reads.get(id).is_some_and(|read| {
                        let mut read = read.iter().map(|source| source.section());
                        read.all(|from| !reads.contains_key(&from) || order.contains(&from))
                    })
            });
            match next {
                Some(id) => order.push(*id),
                None => break,
            }
        }
        let mut graph = reads.clone();
        graph.extend(self.reads_of_late(&reports));
        let circles = self.circles_of_reports(&graph);
        for id in &reports {
            if circles.contains(id) || (reads.contains_key(id) && !order.contains(id)) {
                let problem = "it depends on itself, through what it reads";
                self.set_problem(*id, Some(problem.into()));
            }
        }
        self.circles = circles;
        let is_read = self.formulas_mention(&reports);
        let mut renamed = false;
        for round in 0..=reports.len() + 1 {
            let mut changed = false;
            for id in &reports {
                let circle = self.circles.contains(id) || !order.contains(id);
                let answer = if circle {
                    None
                } else {
                    let read = reads.get(id).cloned().unwrap_or_default();
                    Some(self.answer(*id, &read))
                };
                let report = self.doc.section(*id).and_then(Section::report);
                if report.is_some_and(|r| r.across.is_some() || r.formula.is_some()) {
                    let none = Answer::default();
                    let answer = answer.as_ref().and_then(|answer| answer.as_ref().ok());
                    renamed |= self.set_answer_columns(*id, answer.unwrap_or(&none));
                } else if renamed {
                    // A `select *` can have more columns now than names. It
                    // gets them, and its answer, the next time.
                    continue;
                }
                let answer = match answer {
                    Some(Ok(answer)) => {
                        self.set_problem(*id, None);
                        Some(answer)
                    }
                    Some(Err(problem)) => {
                        self.set_problem(*id, Some(problem));
                        None
                    }
                    None => None,
                };
                changed |= self.show_answer(*id, answer);
            }
            if renamed {
                return true;
            }
            if !changed {
                break;
            }
            if round == reports.len() + 1 {
                // It cannot happen without a circle, and those were found.
                break;
            }
            self.define_names();
            if is_read {
                self.model.evaluate();
                self.settled = self.model.loop_result().1;
                if self.are_grids_renamed() {
                    return true;
                }
            }
        }
        false
    }

    /// What the questions about reports whose columns come late can read, going
    /// by the words of each. So a circle is found whether or not those columns
    /// are there now, and a file gives the same each time.
    fn reads_of_late(&self, reports: &[Id]) -> HashMap<Id, Vec<Source>> {
        let mut late: HashSet<Id> = HashSet::new();
        let mut asked: HashMap<Id, Vec<Id>> = HashMap::new();
        for id in reports {
            let Some(report) = self.doc.section(*id).and_then(Section::report) else {
                continue;
            };
            if report.formula.is_some() || report.across.is_some() {
                late.insert(*id);
            }
            let tables = question_tables(&report.sql).into_iter();
            let tables = tables.filter_map(|name| self.doc.named(&name));
            asked.insert(*id, tables.map(|section| section.id).collect());
        }
        let mut reads = HashMap::new();
        loop {
            let next = asked
                .iter()
                .find(|(id, read)| {
                    !reads.contains_key(*id) && read.iter().any(|id| late.contains(id))
                })
                .map(|(id, _)| *id);
            let Some(id) = next else {
                return reads;
            };
            late.insert(id);
            let sources = asked[&id].iter().flat_map(|id| {
                let section = self.doc.section(*id);
                let columns = section.map_or(&[][..], |section| match section.report() {
                    Some(_) => &[],
                    None => self.database.columns(section),
                });
                let columns = columns.iter().map(|column| column.key);
                // Without a column it is still read.
                let columns = columns.chain([0]);
                columns.map(|key| self.read_from(*id, key))
            });
            reads.insert(id, sources.collect());
        }
    }

    /// Whether a formula can use what some reports show. It can say yes when
    /// none does.
    fn formulas_mention(&self, reports: &[Id]) -> bool {
        let words: Vec<(String, String)> = reports
            .iter()
            .filter_map(|id| self.doc.section(*id).map(|section| (id, section)))
            .map(|(id, section)| (format!("_q{id}"), section.name.replace('\'', "''")))
            .collect();
        let mentions = |text: &str| {
            // These can make the name of anything.
            text.contains("INDIRECT(")
                || text.contains("OFFSET(")
                || words
                    .iter()
                    .any(|(name, sheet)| text.contains(&**name) || text.contains(&**sheet))
        };
        let book = &self.model.workbook;
        let mut formulas = book
            .worksheets
            .iter()
            .flat_map(|sheet| &sheet.shared_formulas);
        formulas.any(|formula| mentions(stored_text(formula)))
            || book
                .defined_names
                .iter()
                .any(|name| name.name.starts_with("_n") && mentions(&name.formula))
    }

    /// What a report is made from, unless its question cannot be read.
    pub(crate) fn read_by_report(&self, id: Id) -> Option<Vec<Source>> {
        let report = self.doc.section(id)?.report()?;
        if let Some(item) = report.formula {
            return Some(self.sources_and_late(&self.item(item), id));
        }
        let narrowed = self.narrowed(id);
        let (_, seen) = self.database.ask_of(&narrowed, &report.sql, false).ok()?;
        let read = self.columns_read(&seen).into_iter();
        Some(read.map(|(id, key)| self.read_from(id, key)).collect())
    }

    /// A column that a question reads, or all of it if it has no number: cells of a grid.
    fn read_from(&self, id: Id, key: u32) -> Source {
        match self
            .doc
            .section(id)
            .filter(|section| section.grid().is_some())
        {
            Some(grid) => {
                let (last_row, columns) = grid.size();
                Source::Cells(
                    id,
                    Cells {
                        row: 1,
                        last_row,
                        column: key.max(1),
                        last_column: if key == 0 { columns } else { key },
                    },
                )
            }
            None => Source::Column(id, key),
        }
    }

    pub(crate) fn columns_read(&self, seen: &Reads) -> Vec<(Id, u32)> {
        let mut read = Vec::new();
        for (table, column) in seen {
            let Some(section) = self.doc.named(table) else {
                continue;
            };
            let column = column.to_lowercase();
            let mut columns = self.database.columns(section).iter();
            let key = columns
                .find(|c| c.name.to_lowercase() == column)
                // `count(*)` reads no column.
                .map_or(0, |column| column.key);
            if !read.contains(&(section.id, key)) {
                read.push((section.id, key));
            }
        }
        read
    }

    fn answer(&mut self, id: Id, read: &[Source]) -> Result<Answer> {
        let is_formula = self
            .section(id)?
            .report()
            .is_some_and(|report| report.formula.is_some());
        for source in read {
            let from = &source.section();
            if let Some(problem) = self
                .doc
                .section(*from)
                .and_then(Section::report)
                .and_then(|report| report.problem.as_ref())
            {
                let name = &self.section(*from)?.name;
                return Err(format!("`{name}` has no answer: {problem}"));
            }
            if is_formula {
                continue;
            }
            let key = match source {
                Source::Column(_, key) => key,
                Source::Cells(_, cells) if cells.column == cells.last_column => &cells.column,
                Source::Cells(..) => &0,
            };
            self.load(*from)?;
            if let Some(error) = self
                .database
                .loaded
                .get(from)
                .and_then(|loaded| loaded.errors.get(key))
            {
                let section = self.section(*from)?;
                let mut columns = self.database.columns(section).iter();
                let column = columns.find(|column| column.key == *key);
                return Err(format!(
                    "`{}[{}]` has {error}",
                    section.name,
                    column
                        .map(|column| column.name.as_str())
                        .unwrap_or_default(),
                ));
            }
        }
        let narrowed = self.narrowed(id);
        let report = self.section(id)?.report().ok_or("it is not a report")?;
        let across = report.across.clone();
        let totals = report.totals;
        let (answer, question) = match report.formula {
            Some(item) => (self.results_of_formula(id, item)?, None),
            None => {
                let answer = self.database.ask_of(&narrowed, &report.sql, true)?.0;
                (answer, Question::read(&report.sql))
            }
        };
        let (rows, order) = self.with_totals(
            &narrowed,
            &answer,
            question.as_ref(),
            across.as_deref(),
            totals,
        )?;
        match across {
            Some(across) => self.turn(id, answer, rows, &across, &order),
            None => {
                let totals = rows.iter().enumerate();
                let totals = totals.filter_map(|(index, row)| Some((index, row.total_of?)));
                Ok(Answer {
                    total_rows: totals.collect(),
                    rows: rows.into_iter().map(|row| row.values).collect(),
                    ..answer
                })
            }
        }
    }

    /// The rows of an answer with those that add them up, and what goes across in its order, if
    /// the question says one.
    fn with_totals(
        &self,
        narrowed: &Narrowed,
        answer: &Answer,
        question: Option<&Question>,
        across: Option<&str>,
        totals: Totals,
    ) -> Result<(Vec<Made>, Vec<Input>)> {
        let own = answer.rows.iter().map(|values| Made {
            values: values.clone(),
            ..Default::default()
        });
        let mut own: Vec<Made> = own.collect();
        let Some(question) = question else {
            return match totals == Totals::default() {
                true => Ok((own, Vec::new())),
                false => Err("totals need a question that groups the rows of one section by its columns and adds up others, without anything else".into()),
            };
        };
        let across = across.and_then(|name| {
            let mut fields = question.fields.iter();
            fields.position(|field| field.name.to_lowercase() == name.to_lowercase())
        });
        let fields = question.fields.len();
        let left: Vec<usize> = (0..fields).filter(|at| Some(*at) != across).collect();
        // Those of some of the fields, each at its place.
        let ask = |by: &[usize], order: Option<Order>| -> Result<Vec<Vec<Input>>> {
            let mut question = question.grouped(by);
            question.order.extend(order);
            let rows = self
                .database
                .ask_of(narrowed, &question.write(), true)?
                .0
                .rows;
            let rows = rows.into_iter().map(|row| {
                let mut all = vec![Input::Empty; answer.columns.len()];
                let mut row = row.into_iter();
                for at in by {
                    all[*at] = row.next().unwrap_or_default();
                }
                for ((value, there), input) in
                    question.values.iter().zip(&mut all[fields..]).zip(row)
                {
                    if value.show != Show::Running {
                        *there = input;
                    }
                }
                all
            });
            Ok(rows.collect())
        };
        let mut order = Vec::new();
        if let Some(across) = across
            && let Some(own) = question.order.get(across)
        {
            let by_itself = Order {
                by_value: None,
                ..*own
            };
            let rows = ask(&[across], Some(by_itself))?;
            order.extend(
                rows.into_iter()
                    .map(|mut row| std::mem::take(&mut row[across])),
            );
        }
        if totals == Totals::default() {
            return Ok((own, order));
        }
        let key = |row: &[Input], count: usize| {
            let of = left[..count].iter().map(|at| row[*at].write());
            of.collect::<Vec<_>>()
        };
        // Those of each group of the first columns, in the order of what they are of.
        let all = left.len();
        let mut found: HashMap<Vec<String>, Vec<Made>> = HashMap::new();
        for count in 0..=all {
            let is_total = count < all;
            let is_asked = match count {
                0 if is_total => totals.below,
                _ => is_total && totals.groups,
            };
            let mut add = |by: &[usize], is_side: bool| -> Result<()> {
                for mut values in ask(by, None)? {
                    let key = key(&values, count);
                    if is_total {
                        values[left[count]] = Input::Text("Total".into());
                    }
                    let made = Made {
                        values,
                        total_of: is_total.then_some(count),
                        is_side,
                    };
                    found.entry(key).or_default().push(made);
                }
                Ok(())
            };
            let own = &left[..count];
            if is_asked {
                let by: Vec<_> = own.iter().copied().chain(across).collect();
                add(&by, false)?;
            }
            if across.is_some() && totals.right && (is_asked || !is_total) {
                add(own, true)?;
            }
        }
        // They come after the last row that they are of.
        let mut ends: HashMap<Vec<String>, usize> = HashMap::new();
        for (index, row) in own.iter().enumerate() {
            for count in 0..=all {
                ends.insert(key(&row.values, count), index);
            }
        }
        let mut rows = Vec::new();
        for (index, row) in own.drain(..).enumerate() {
            let keys: Vec<_> = (0..=all)
                .rev()
                .map(|count| key(&row.values, count))
                .collect();
            rows.push(row);
            for key in keys {
                if ends.get(&key) == Some(&index) {
                    rows.extend(found.remove(&key).unwrap_or_default());
                }
            }
        }
        Ok((rows, order))
    }

    /// Puts an answer in the sheet of a report. Says whether it changed.
    fn show_answer(&mut self, id: Id, answer: Option<Answer>) -> bool {
        let sheet = self.sheet(id);
        let Some(section) = self.doc.section(id) else {
            return false;
        };
        let columns = section.columns().to_vec();
        let before = section.size().0 - 1;
        let mut changed = false;
        let mut put = |book: &mut Self, row: u32, column: u32, cell: Option<Cell>| {
            let cells = &mut book.model.workbook.worksheets[sheet as usize].sheet_data;
            let (row, column) = (row as i32, column as i32);
            if cells.cell(row, column).as_deref() == cell.as_ref() {
                return;
            }
            changed = true;
            match cell {
                Some(cell) => _ = cells.set_cell(row, column, cell),
                None => _ = cells.remove_cell(row, column),
            }
        };
        for (index, column) in (1u32..).zip(&columns) {
            let text = self.model.intern(&column.name);
            put(self, 1, index, Some(Cell::new_string(text, 0)));
        }
        let records;
        let mut total_rows = BTreeMap::new();
        match answer {
            None => {
                // What reads it is wrong too, and not simply empty.
                records = 1;
                for index in 1..=columns.len() as u32 {
                    let error = if self.circles.contains(&id) {
                        "#CIRC!"
                    } else {
                        "#VALUE!"
                    };
                    let cell = Cell::new_error(crate::book::error_of(error), 0);
                    put(self, 2, index, Some(cell));
                }
            }
            Some(answer) => {
                records = answer.rows.len() as u32;
                total_rows = answer
                    .total_rows
                    .iter()
                    .map(|(total, depth)| {
                        let of = |row: usize| &answer.rows[row][..*depth];
                        let is_of_it = |row: &usize| of(*row) == of(*total);
                        let first = (0..*total).rev().take_while(is_of_it).last();
                        let group = Group {
                            first: first.unwrap_or(*total) as u32 + 2,
                            depth: *depth,
                        };
                        (*total as u32 + 2, group)
                    })
                    .collect();
                let last = columns.len().wrapping_sub(1);
                let looks: Vec<(Look, bool)> = columns
                    .iter()
                    .zip(answer.sources.iter().zip(&answer.totals))
                    .map(|(column, (source, total))| self.look_of_answer(column, *source, *total))
                    .collect();
                let bold = |look: &Look| {
                    let mut look = look.clone();
                    look.set(Attribute::Bold, "yes");
                    look
                };
                let styles: Vec<[i32; 2]> = looks
                    .iter()
                    .map(|(look, _)| [self.column_style(look), self.column_style(&bold(look))])
                    .collect();
                for (row, values) in (2u32..).zip(&answer.rows) {
                    for (index, value) in values.iter().enumerate() {
                        let is_total =
                            total_rows.contains_key(&row) || answer.has_side && index == last;
                        let mut style = styles[index][usize::from(is_total)];
                        let mut value = value.clone();
                        if looks[index].1
                            && let Input::Number(number, _) = value
                        {
                            value = Input::Boolean(number != 0.0);
                        }
                        if let Input::Number(_, Some(format)) = &value
                            && looks[index].0.get(Attribute::Format).is_none()
                        {
                            let mut look = looks[index].0.clone();
                            look.set(Attribute::Format, format);
                            style = match is_total {
                                true => self.column_style(&bold(&look)),
                                false => self.column_style(&look),
                            };
                        }
                        let cell = self.cell_of(&value, style);
                        put(self, row, index as u32 + 1, cell);
                    }
                }
            }
        }
        if records != before {
            changed = true;
            let cells = &mut self.model.workbook.worksheets[sheet as usize].sheet_data;
            for row in records + 2..=before + 1 {
                cells.remove_row(row as i32);
            }
            if let Some(Kind::Report(report)) = self
                .doc_mut()
                .section_mut(id)
                .map(|section| &mut section.kind)
            {
                report.records = records;
            }
        }
        if self
            .report_mut(id)
            .is_ok_and(|report| report.total_rows != total_rows)
            && let Ok(report) = self.report_mut(id)
        {
            changed = true;
            report.total_rows = total_rows;
        }
        changed
    }

    /// The look of a column of an answer, from the column it shows or adds up if
    /// it has none, and whether it holds yes or no.
    pub(crate) fn look_of_answer(
        &self,
        column: &Column,
        source: Option<(Id, u32)>,
        total: Option<(Id, u32)>,
    ) -> (Look, bool) {
        let column_of = |(id, key)| {
            let section = self.doc.section(id)?;
            let mut columns = self.database.columns(section).iter();
            columns.find(|column| column.key == key)
        };
        let source = source.and_then(column_of);
        let mut look = Look::default();
        // A total of pounds is in pounds.
        if source.is_none()
            && let Some(of) = total.and_then(column_of)
        {
            if let Some(format) = of.look.get(Attribute::Format)
                && !shows_a_date(format)
            {
                look.set(Attribute::Format, format);
            }
            if of.look.kind().is_number() && !of.look.kind().is_date() {
                look.set_kind(of.look.kind());
            }
        }
        if let Some(source) = source {
            for attribute in [Attribute::Format, Attribute::Align] {
                if let Some(value) = source.look.get(attribute) {
                    look.set(attribute, value);
                }
            }
            if let Some(holds) = source.look.get(Attribute::Type)
                && !source.look.is_file()
            {
                look.set(Attribute::Type, holds);
            }
        }
        look.extend(&column.look);
        let yes = look.kind() == Type::YesNo;
        (look, yes)
    }

    /// Answers a question without keeping it.
    pub fn query(&mut self, sql: &str) -> Result<Answer> {
        let sql = sql.trim().trim_end_matches(';').trim_end();
        self.name_answers(Some(sql));
        let asked = self.database.ask(sql, false);
        let (_, seen) = asked.map_err(|problem| self.explain_names(sql, problem))?;
        let read = self.columns_read(&seen);
        for (id, key) in &read {
            if let Some(problem) = self
                .doc
                .section(*id)
                .and_then(Section::report)
                .and_then(|report| report.problem.as_ref())
            {
                return Err(format!(
                    "`{}` has no answer: {problem}",
                    self.section(*id)?.name
                ));
            }
            self.load(*id)?;
            let loaded = self.database.loaded.get(id);
            if let Some(error) = loaded.and_then(|loaded| loaded.errors.get(key)) {
                return Err(format!(
                    "a column of `{}` has {error}",
                    self.section(*id)?.name
                ));
            }
        }
        let mut answer = self.database.ask(sql, true)?.0;
        // Yes and no are numbers for SQLite.
        for (index, source) in answer.sources.iter().enumerate() {
            let column = source.and_then(|(id, key)| {
                let section = self.doc.section(id)?;
                let mut columns = self.database.columns(section).iter();
                columns.find(|column| column.key == key)
            });
            if column.is_some_and(|column| column.look.kind() == Type::YesNo) {
                for row in &mut answer.rows {
                    if let Input::Number(number, _) = row[index] {
                        row[index] = Input::Boolean(number != 0.0);
                    }
                }
            }
        }
        Ok(answer)
    }
}

/// The column of a section that each column of an answer shows.
fn sources(statement: &Statement<'_>) -> Vec<Option<(Id, u32)>> {
    let columns = statement.columns().into_iter();
    columns
        .map(|column| {
            let (id, key) = column
                .decl_type()?
                .strip_prefix("BLOB_k")?
                .split_once('_')?;
            Some((id.parse().ok()?, key.parse().ok()?))
        })
        .collect()
}

/// A question with `(Due)` for `sum(Due)`, if it has any. An average is not one:
/// it can need more digits than its column.
fn without_totals(sql: &str) -> Option<String> {
    let mut found = String::new();
    let mut rest = sql;
    let mut any = false;
    while let Some(at) = rest.find('(') {
        let before = rest[..at].trim_end();
        let start = before
            .rfind(|c: char| !c.is_alphanumeric() && c != '_')
            .map_or(0, |at| {
                at + before[at..].chars().next().map_or(1, char::len_utf8)
            });
        let is_total = ["sum", "total", "min", "max"]
            .iter()
            .any(|name| before[start..].eq_ignore_ascii_case(name));
        found.push_str(if is_total {
            &rest[..start]
        } else {
            &rest[..at]
        });
        found.push('(');
        any |= is_total;
        rest = &rest[at + 1..];
    }
    found.push_str(rest);
    any.then_some(found)
}

/// A value for SQLite. `free` is a column whose values are calculated: its kind
/// is that of its results.
fn value_for(column: &sheet_format::Column, free: bool, input: &Input) -> Value {
    if !free && !column.fits(input) {
        return Value::Null;
    }
    match input {
        Input::Empty | Input::Error(_) | Input::Formula(_) => Value::Null,
        Input::Text(text) => Value::Text(text.clone()),
        Input::Marked(marked) => Value::Text(marked.text().into()),
        Input::Boolean(value) => Value::Integer((*value).into()),
        Input::Number(number, format) => {
            let date = match (column.kind(), format) {
                (Type::Date, _) => Some(DATE_FORMAT),
                (_, Some(format)) => shows_a_date(format).then_some(DATE_FORMAT),
                _ => None,
            };
            match date {
                Some(date) => {
                    let date = if number.fract() == 0.0 {
                        date
                    } else {
                        DATE_TIME_FORMAT
                    };
                    let text = Input::Number(*number, Some(date.into())).write();
                    match Input::parse(&text) {
                        Input::Number(_, Some(_)) => Value::Text(text),
                        _ => Value::Real(*number),
                    }
                }
                None => Value::Real(*number),
            }
        }
    }
}
