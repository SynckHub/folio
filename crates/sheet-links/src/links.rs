//! The fields and the tables of documents that come from the sheets of the
//! same folio. The document holds the source, such as `Calculation!Price`, and
//! what it gave the last time. Text that repeats holds only the source.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use folio_format::{
    Currency, Document, FieldType, FieldValue, Fields, Kind as Of, Lists, Node, Records,
    commands::{Edit, bold_source, cell_source, set_table_cells, set_table_source},
    record_value, table,
};
use sheet_core::{Book, GONE, Id, Kind as Has, Line, ShownKind, quote};
use sheet_format::{Area, Cells, Documents, Emphasis, Input, Kind, cell_name, date_of};

/// What is wrong comes as one sentence.
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Field(String),
    /// A table, by its text among those given and its place in that.
    Table {
        text: usize,
        range: Range<usize>,
    },
    /// Something about text that repeats, in the same way.
    Repeat {
        text: usize,
        range: Range<usize>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub target: Target,
    /// The source as it is written.
    pub from: String,
    /// One sentence.
    pub reason: String,
}

/// What makes documents say what the sheets have now.
#[derive(Debug, Default, PartialEq)]
pub struct Update {
    /// The fields, if any of them differs.
    pub fields: Option<Fields>,
    /// The edits of each text, in order.
    pub texts: Vec<Vec<Edit>>,
    /// The sources that cannot be read. What shows them stays as it is.
    pub problems: Vec<Problem>,
}

/// The section of a source with the cells that it has now.
pub(crate) fn cells_of(book: &Book, from: &str) -> Result<(Id, Option<Area>, Cells)> {
    let (id, area) = book.place_of(from)?;
    let section = book.section(id)?;
    if section.words().is_some() {
        return Err(format!("`{}` is a text, not cells.", section.name));
    }
    if !section.has_cells() {
        return Err(format!("`{}` has no cells.", section.name));
    }
    if let Has::Report(report) = &section.kind
        && let Some(problem) = &report.problem
    {
        let problem = problem.trim_end_matches('.');
        return Err(format!("`{}` has no answer: {problem}.", section.name));
    }
    let (rows, columns) = section.size();
    let whole = Area::Columns {
        first: 1,
        last: columns,
    };
    let cells = area.unwrap_or(whole).within(rows, columns);
    let cells = cells.ok_or_else(|| format!("There are no cells `{from}`."))?;
    Ok((id, area, cells))
}

/// What a cell shows, or why it shows nothing.
fn shown(book: &Book, id: Id, row: u32, column: u32) -> Result<String> {
    let shown = book.shown(id, row, column);
    if shown.kind != ShownKind::Error {
        return Ok(shown.text.trim().to_owned());
    }
    let name = quote(&book.section(id)?.name);
    let cell = cell_name(row, column);
    Err(format!("`{name}!{cell}` has an error: {}.", shown.text))
}

/// A number in decimal digits: the 15 that sheets keep, or as many `decimals`,
/// rounded once and half away from zero.
fn decimal(number: f64, decimals: Option<usize>) -> String {
    let text = format!("{:.14e}", number.abs());
    let (digits, exponent) = text.split_once('e').expect("it has an exponent");
    let digits: u64 = digits.replace('.', "").parse().expect("15 digits");
    let exponent: i32 = exponent.parse().expect("a number");
    let places = decimals.unwrap_or(usize::try_from(14 - exponent).unwrap_or(0));
    let shift = exponent - 14 + places as i32;
    let whole = match u32::try_from(-shift) {
        Ok(gone) => {
            let unit = 10_u64.checked_pow(gone);
            unit.map_or(0, |unit| (digits + unit / 2) / unit)
                .to_string()
        }
        Err(_) => format!("{digits}{}", "0".repeat(shift as usize)),
    };
    let whole = format!("{whole:0>width$}", width = places + 1);
    let (integer, fraction) = whole.split_at(whole.len() - places);
    let fraction = match decimals {
        Some(_) => fraction,
        None => fraction.trim_end_matches('0'),
    };
    let sign = if number < 0. { "-" } else { "" };
    let point = if fraction.is_empty() { "" } else { "." };
    format!("{sign}{integer}{point}{fraction}")
}

/// What a field of this type gets from a source, which it keeps.
pub fn field_value(book: &Book, from: &str, kind: &FieldType) -> Result<FieldValue> {
    let (id, area, mut cells) = cells_of(book, from)?;
    if area.is_none() {
        return Err(format!("`{from}` is a section, not a cell."));
    }
    // The column of a table with one record.
    if matches!(area, Some(Area::Columns { .. })) && book.section(id)?.grid().is_none() {
        cells.row += 1;
    }
    let (row, column) = (cells.row, cells.column);
    if row > cells.last_row {
        return Err(format!("`{from}` is empty."));
    }
    if (row, column) != (cells.last_row, cells.last_column) {
        return Err(format!("`{from}` is more than one cell."));
    }
    let text = shown(book, id, row, column)?;
    let value = match (kind, book.value(id, row, column)) {
        (_, Input::Empty) => Err("is empty"),
        (_, Input::Text(text)) if text.trim().is_empty() => Err("is empty"),
        (FieldType::Text, _) if text.is_empty() => Err("shows nothing"),
        (FieldType::Text, _) => Ok(text),
        (FieldType::Number, Input::Number(number, _)) => Ok(decimal(number, None)),
        (FieldType::Money(currency), Input::Number(number, _)) => {
            Ok(decimal(number, Some(currency.digits())))
        }
        (FieldType::Percent, Input::Number(number, _)) => Ok(decimal(number, None)),
        (FieldType::Number | FieldType::Money(_) | FieldType::Percent, _) => Err("is not a number"),
        // Excel counts the days before it in another way.
        (FieldType::Date, Input::Number(number, _)) if number >= 61. => {
            let day = date_of(number.min(1e9) as i64);
            day.map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
                .ok_or("is not a date")
        }
        (FieldType::Date, Input::Number(..)) => Err("is not a date from 1 March 1900 on"),
        (FieldType::Date, _) => Err("is not a date"),
        (FieldType::Time, Input::Number(number, _)) if number >= 0. => {
            // Of a date with an hour, the hour.
            let seconds = (number.fract() * 86_400.).round() as u32 % 86_400;
            let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
            Ok(format!("{hour:02}:{minute:02}:{second:02}"))
        }
        (FieldType::Time, _) => Err("is not a time"),
        (FieldType::Choice(choices), _) if !is_among(&text, choices) => {
            Err("is not one of the choices of the field")
        }
        (FieldType::Choice(_), _) => Ok(text),
        (FieldType::YesNo, Input::Boolean(value)) => Ok(value.to_string()),
        (FieldType::YesNo, _) => Err("is neither TRUE nor FALSE"),
    };
    let value = value.map_err(|reason| format!("`{from}` {reason}."))?;
    FieldValue::from_input(kind.clone(), &value)
        .and_then(|value| value.with_source(Some(from)))
        .map_err(|_| format!("`{from}` has a value that a field cannot hold."))
}

/// The same for a field that has no type yet, which gets the one that fits what
/// the cell shows. Nothing for more cells.
pub fn fitting_value(book: &Book, from: &str) -> Option<FieldValue> {
    let read = |kind| field_value(book, from, &kind).ok();
    let text = read(FieldType::Text)?;
    if let Some(answer) = read(FieldType::YesNo) {
        return Some(answer);
    }
    let Some(number) = read(FieldType::Number) else {
        return Some(text);
    };
    let (id, _, cells) = cells_of(book, from).ok()?;
    // The first record is under the name of its column.
    let has_names = book
        .section(id)
        .is_ok_and(|section| section.grid().is_none());
    let row = cells.row.max(1 + u32::from(has_names));
    let kind = match book.kind(id, row, cells.column) {
        Kind::Text | Kind::Number | Kind::YesNo => None,
        Kind::Money(currency) => Some(FieldType::Money(currency)),
        Kind::Percent => Some(FieldType::Percent),
        Kind::Date => Some(FieldType::Date),
        Kind::Time => Some(FieldType::Time),
    };
    if let Some(value) = kind.and_then(read) {
        return Some(value);
    }
    // A formula shows its number as those that it counts with.
    let shown = text.display().unwrap_or_default();
    if shown.ends_with('%') {
        return read(FieldType::Percent);
    }
    let sign = Currency::shown_in(shown);
    let words = shown.split(|c: char| !c.is_ascii_uppercase());
    let code = sign.or_else(|| words.filter(|word| word.len() == 3).find_map(Currency::new));
    if let Some(currency) = code {
        return read(FieldType::Money(currency));
    }
    let is_date = FieldValue::from_typed(FieldType::Date, shown, book.numbers()).is_ok();
    let date = is_date.then(|| read(FieldType::Date)).flatten();
    Some(date.unwrap_or(number))
}

fn is_among(text: &str, choices: &[String]) -> bool {
    choices
        .iter()
        .any(|choice| choice.to_lowercase() == text.to_lowercase())
}

/// The rows and the columns of a source that the sheet does not hide.
pub(crate) struct Seen {
    pub id: Id,
    pub rows: Vec<u32>,
    pub columns: Vec<u32>,
}

pub(crate) fn seen(book: &Book, from: &str) -> Result<Seen> {
    let (id, area, mut cells) = cells_of(book, from)?;
    if book.section(id)?.grid().is_some() && !matches!(area, Some(Area::Cells(_))) {
        // Its size says nothing about what is in it.
        let (row, column) = book.used(id);
        cells.last_row = cells.last_row.min(row);
        cells.last_column = cells.last_column.min(column);
    }
    let hides = |lines: &[Line], index: u32| {
        let mut lines = lines.iter();
        lines.any(|line| line.hidden && (line.first..=line.last).contains(&index))
    };
    let (row_lines, column_lines) = (book.row_lines(id), book.column_lines(id));
    let columns: Vec<_> = (cells.column..=cells.last_column)
        .filter(|column| !hides(&column_lines, *column))
        .collect();
    let left_out = book.rows_left_out(id);
    let is_seen = |row: &u32| !hides(&row_lines, *row) && !left_out.contains(row);
    let rows = (cells.row..=cells.last_row).filter(is_seen).collect();
    Ok(Seen { id, rows, columns })
}

/// What a chart draws of it. Totals are not drawn, so without its rows nothing would stand for a
/// group of a report that is folded.
pub(crate) fn seen_in_chart(book: &Book, from: &str) -> Result<Seen> {
    let mut seen = seen(book, from)?;
    if book.section(seen.id)?.report().is_some() {
        let (id, _, cells) = cells_of(book, from)?;
        let left_out = book.rows_left_out(id);
        let rows = cells.row..=cells.last_row;
        seen.rows = rows.filter(|row| !left_out.contains(row)).collect();
    }
    Ok(seen)
}

/// What a table gets from a source: the text of each cell, without the rows and
/// columns that the sheet hides.
pub fn table_rows(book: &Book, from: &str) -> Result<Vec<Vec<String>>> {
    let Seen { id, rows, columns } = seen(book, from)?;
    let rows = rows.iter().copied();
    let rows = rows
        .map(|row| {
            let columns = columns.iter();
            columns
                .map(|column| shown(book, id, row, *column))
                .collect()
        })
        .collect::<Result<Vec<Vec<_>>>>()?;
    if rows.iter().flatten().all(String::is_empty) {
        return Err(format!("`{from}` is empty."));
    }
    Ok(rows)
}

/// The records of a place in the sheets, whose first row has the names of the columns.
pub fn records(book: &Book, from: &str) -> Result<Records> {
    let mut rows = table_rows(book, from)?.into_iter();
    let names = rows.next().expect("a table has a row");
    let rows = rows.filter(|row| row.iter().any(|cell| !cell.is_empty()));
    Ok(Records {
        names,
        rows: rows.collect(),
    })
}

/// The first cell of a record, by its place among the [`records`].
pub fn record_cell(book: &Book, from: &str, record: usize) -> Result<(Id, u32, u32)> {
    let Seen { id, rows, columns } = seen(book, from)?;
    let mut left = record;
    for row in rows.into_iter().skip(1) {
        let mut is_empty = true;
        for column in &columns {
            is_empty &= shown(book, id, row, *column)?.is_empty();
        }
        if is_empty {
            continue;
        }
        if left == 0 {
            return Ok((id, row, columns[0]));
        }
        left -= 1;
    }
    Err(format!("`{from}` has no such row."))
}

/// The records for the text that repeats in some documents, where the sheets have them.
pub fn lists<'a>(book: &Book, documents: impl IntoIterator<Item = &'a Document>) -> Lists {
    let mut lists = Lists::new();
    for from in documents.into_iter().flat_map(Document::record_sources) {
        if !lists.contains_key(from)
            && let Ok(records) = records(book, from)
        {
            lists.insert(from.to_owned(), records);
        }
    }
    lists
}

/// Something that is not what the sheet has now.
enum Found {
    Field(FieldValue),
    Table(Vec<Edit>),
    Problem(String),
}

/// The number that a cell shows, and not a date.
pub(crate) fn is_number(shown: &str) -> bool {
    shown.contains(|c: char| c.is_ascii_digit())
        && shown
            .chars()
            .all(|c| c.is_ascii_digit() || ".,'%()+-−$\u{a0} ".contains(c) || !c.is_ascii())
        && FieldValue::from_input(FieldType::Date, shown).is_err()
}

/// Whether a cell of a source is bold as a whole, by its row and column among those seen.
fn bold_cells(book: &Book, from: &str) -> impl Fn(usize, usize) -> bool {
    let seen = seen(book, from).ok();
    move |row, column| {
        seen.as_ref().is_some_and(|seen| {
            let look = book.look(seen.id, seen.rows[row], seen.columns[column]);
            look.emphasis().has(Emphasis::BOLD)
        })
    }
}

/// The text of a table that comes from a sheet.
pub fn table_from(book: &Book, from: &str, rows: &[Vec<String>]) -> String {
    let is_bold = bold_cells(book, from);
    let has_header = rows.len() > 1 && !rows[0].iter().any(|cell| is_number(cell));
    let body = &rows[usize::from(has_header)..];
    let mut text = String::new();
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        for (column, cell) in row.iter().enumerate() {
            let is_header = has_header && index == 0;
            text += if is_header { "|= " } else { "| " };
            text += &match !is_header && is_bold(index, column) {
                true => bold_source(cell),
                false => cell_source(cell),
            };
            // The first cell says it for its column, and the first of all
            // where the table comes from.
            let mut tokens = Vec::new();
            if index == 0 {
                tokens.extend((column == 0).then(|| table::source_token(from)).flatten());
                let mut cells = body.iter().map(|row| &row[column]);
                let has_numbers = cells.clone().any(|cell| is_number(cell));
                if has_numbers && cells.all(|cell| cell.is_empty() || is_number(cell)) {
                    tokens.push("align=right".into());
                }
            }
            if !tokens.is_empty() {
                text += &format!(" {{{}}}", tokens.join(" "));
            }
            text.push(' ');
        }
        text.push('|');
    }
    text
}

/// The whole table in the place of one that says no more than where it comes
/// from, `| {from=Payments} |`.
fn written(
    book: &Book,
    source: &str,
    table: Node<'_>,
    from: &str,
    rows: &[Vec<String>],
) -> Option<Edit> {
    let line = table.text().trim();
    let cell = line.strip_prefix('|')?.trim_start_matches('=');
    let cell = cell.strip_suffix('|').unwrap_or(cell).trim();
    let text = table.text();
    let start = table.span().start + text.len() - text.trim_start().len();
    let place = start..start + line.len();
    if cell != format!("{{{}}}", table::source_token(from)?) {
        return None;
    }
    let before = &source[..start];
    let indent = &before[before.rfind('\n').map_or(0, |at| at + 1)..];
    let ending = match source[place.end..].split_once('\n') {
        Some((line, _)) if line.ends_with('\r') => "\r\n",
        None if before.ends_with("\r\n") => "\r\n",
        _ => "\n",
    };
    let new = table_from(book, from, rows).replace('\n', &format!("{ending}{indent}"));
    Some((place, new))
}

/// Looks at every field and table that has a source, in order.
fn look(book: &Book, fields: &Fields, texts: &[&str], mut found: impl FnMut(Target, &str, Found)) {
    for (name, from) in fields.sources() {
        let field = fields.get(name).expect("it has a source");
        let now = match field_value(book, from, field.kind()) {
            Ok(value) if value == *field => continue,
            Ok(value) => Found::Field(value),
            Err(reason) => Found::Problem(reason),
        };
        found(Target::Field(name.to_owned()), from, now);
    }
    for (text, source) in texts.iter().enumerate() {
        with_tables(source, |table, from| {
            let now = match table_rows(book, from) {
                Ok(rows) => {
                    let edits = match written(book, source, table, from, &rows) {
                        Some(whole) => vec![whole],
                        None => set_table_cells(source, table, &rows, bold_cells(book, from)),
                    };
                    if edits.is_empty() {
                        return;
                    }
                    Found::Table(edits)
                }
                Err(reason) => Found::Problem(reason),
            };
            let range = table.span();
            found(Target::Table { text, range }, from, now);
        });
        for problem in folio_format::parse(source).repeat_problems(|from| records(book, from)) {
            let (range, reason) = (problem.range, problem.mistake.to_string());
            found(Target::Repeat { text, range }, "", Found::Problem(reason));
        }
    }
}

/// The tables of a text that have a source.
fn with_tables(source: &str, mut each: impl FnMut(Node<'_>, &str)) {
    if !source.contains("from=") {
        return;
    }
    let document = folio_format::parse(source);
    for table in table::tables(&document) {
        if let Some(from) = table::source(table) {
            each(table, from);
        }
    }
}

/// What makes the fields and the texts of the documents show what the sheets
/// have now.
pub fn update(book: &Book, fields: &Fields, texts: &[&str]) -> Update {
    let mut update = Update {
        texts: vec![Vec::new(); texts.len()],
        ..Update::default()
    };
    look(book, fields, texts, |target, from, found| {
        match (found, target) {
            (Found::Field(value), Target::Field(name)) => {
                let fields = update.fields.get_or_insert_with(|| fields.clone());
                fields.set_field(&name, value).expect("it has this name");
            }
            (Found::Table(edits), Target::Table { text, .. }) => update.texts[text].extend(edits),
            (Found::Problem(reason), target) => update.problems.push(Problem {
                target,
                from: from.to_owned(),
                reason,
            }),
            _ => unreachable!("a field has a value and a table has edits"),
        }
    });
    update
}

/// Gives the documents of the folio to its sheets, with the records for their text that repeats.
/// Says whether formulas have other fields.
pub fn give_documents(book: &mut Book, mut documents: Documents) -> bool {
    give_lists(book, &mut documents);
    book.set_documents(documents)
}

/// Reads in the sheets the records for the text of these documents that repeats.
pub fn give_lists(book: &Book, documents: &mut Documents) {
    let texts = documents.list.iter().map(|document| &document.text);
    let texts = texts.filter(|text| text.contains(":::"));
    let parsed: Vec<_> = texts.map(|text| folio_format::parse(text)).collect();
    documents.lists = lists(book, &parsed);
}

/// Tells the sheets what the fields are, with the names that their sources have now.
pub fn give_fields(book: &mut Book, fields: Fields) {
    if book.documents().fields != fields {
        let documents = Documents {
            fields,
            ..book.documents().clone()
        };
        book.set_documents(documents);
    }
}

/// What makes the fields and the texts follow a change of the sheets: the new
/// names of their sources, and what the sheets have now. The places of the
/// problems are in the texts that have the new names.
pub fn refresh(
    book: &Book,
    renames: &BTreeMap<String, String>,
    fields: &Fields,
    texts: &[&str],
) -> Update {
    let mut renamed = fields.clone();
    renamed.rename_sources(|source| renames.get(source).cloned());
    let named: Vec<(Vec<Edit>, String)> = texts
        .iter()
        .map(|text| {
            let edits = rename_sources(text, renames);
            let new = with_edits(text, &edits);
            (edits, new)
        })
        .collect();
    let new: Vec<&str> = named.iter().map(|(_, text)| text.as_str()).collect();
    let update = update(book, &renamed, &new);
    let texts = named.iter().zip(update.texts);
    Update {
        texts: texts
            .map(|((first, text), second)| joined(first, text, &second))
            .collect(),
        fields: update.fields.or((renamed != *fields).then_some(renamed)),
        problems: update.problems,
    }
}

/// A text with its edits, which are in order.
pub fn with_edits(text: &str, edits: &[Edit]) -> String {
    let mut new = text.to_owned();
    for (range, with) in edits.iter().rev() {
        new.replace_range(range.clone(), with);
    }
    new
}

/// The edits of a text that do what its `first` edits do, which gave `between`,
/// and then the `second` ones.
fn joined(first: &[Edit], between: &str, second: &[Edit]) -> Vec<Edit> {
    // Where the first ones are in the text that they gave, and how much longer
    // each made it.
    let mut longer = 0;
    let first: Vec<(Range<usize>, isize)> = first
        .iter()
        .map(|(range, new)| {
            let start = range.start.strict_add_signed(longer);
            let more = new.len() as isize - range.len() as isize;
            longer += more;
            (start..start + new.len(), more)
        })
        .collect();
    let mut places: Vec<Range<usize>> = first.iter().map(|(range, _)| range.clone()).collect();
    places.extend(second.iter().map(|(range, _)| range.clone()));
    places.sort_by_key(|range| (range.start, range.end));
    places.dedup_by(|next, place| {
        let meets = next.start <= place.end;
        if meets {
            place.end = place.end.max(next.end);
        }
        meets
    });
    let mut joined = Vec::new();
    let mut before = 0;
    for place in places {
        let is_in = |range: &Range<usize>| place.start <= range.start && range.end <= place.end;
        let more = first.iter().filter(|(range, _)| is_in(range));
        let after = before + more.map(|(_, more)| more).sum::<isize>();
        let mut new = between[place.clone()].to_owned();
        for (range, with) in second.iter().rev().filter(|(range, _)| is_in(range)) {
            new.replace_range(range.start - place.start..range.end - place.start, with);
        }
        let old = place.start.strict_add_signed(-before)..place.end.strict_add_signed(-after);
        joined.push((old, new));
        before = after;
    }
    joined
}

/// What does not show what the sheets have now, and what cannot be read.
pub fn check(book: &Book, fields: &Fields, texts: &[&str]) -> Vec<Problem> {
    let mut problems = Vec::new();
    look(book, fields, texts, |target, from, found| {
        let reason = match found {
            Found::Field(value) => {
                let now = value.display().unwrap_or_default();
                format!("`{from}` is {now} now.")
            }
            Found::Table(_) => format!("`{from}` shows something else now."),
            Found::Problem(reason) => reason,
        };
        problems.push(Problem {
            target,
            from: from.to_owned(),
            reason,
        });
    });
    problems
}

/// Every source in the fields and the texts of the documents.
pub fn sources(fields: &Fields, texts: &[&str]) -> BTreeSet<String> {
    let mut sources: BTreeSet<_> = fields.sources().map(|(_, from)| from.to_owned()).collect();
    for source in texts {
        with_tables(source, |_, from| _ = sources.insert(from.to_owned()));
        with_repeats(source, |_, from| _ = sources.insert(from.to_owned()));
    }
    sources
}

/// Each name in the text that repeats, with the place in the sheets that it stands for: that of
/// the records, or of a column of them.
fn with_repeats(source: &str, mut each: impl FnMut(Node<'_>, &str)) {
    if !source.contains(":::") {
        return;
    }
    let document = folio_format::parse(source);
    for repeat in document.repeats() {
        let name = repeat.start.child(Of::Source);
        each(name.expect("it names a place"), repeat.from);
        // The columns of a part of a section are not known by their names.
        if repeat.from.contains(['!', '[']) {
            continue;
        }
        let body = repeat.body();
        let blocks = document.blocks().filter(|block| {
            let span = block.span();
            span.start < body.end && body.start < span.end
        });
        for node in blocks.flat_map(Node::descendants) {
            let (record, column) = record_value(node);
            if node.kind() == Of::RecordValue
                && record == repeat.name
                && body.contains(&node.span().start)
            {
                let name = node.child(Of::ColumnName).expect("it names a column");
                each(name, &format!("{}[{column}]", quote(repeat.from)));
            }
        }
    }
}

/// Whether a text can have something of the sheets.
pub fn may_follow(source: &str) -> bool {
    source.contains("from=") || source.contains(":::")
}

/// The edits of a text that give the sources of its tables and its records their new names.
pub fn rename_sources(source: &str, renames: &BTreeMap<String, String>) -> Vec<Edit> {
    let mut edits = Vec::new();
    with_tables(source, |table, from| {
        let new = renames.get(from);
        edits.extend(new.and_then(|new| set_table_source(source, table, Some(new))));
    });
    with_repeats(source, |name, from| {
        let Some(new) = renames.get(from) else {
            return;
        };
        let new = match name.kind() {
            Of::ColumnName => new
                .strip_suffix(']')
                .and_then(|new| Some(new.rsplit_once('[')?.1)),
            _ => Some(new.as_str()),
        };
        // One that has no column any more keeps the name that it had, which `check` reports.
        edits.extend(new.map(|new| (name.span(), new.to_owned())));
    });
    edits.sort_by_key(|(range, _)| range.start);
    edits
}

/// Keeps sources pointing at the same cells while a book is open.
#[derive(Debug, Default)]
pub struct Follow {
    /// By its source, what the book watches and how that was written.
    places: BTreeMap<String, (u64, String)>,
}

impl Follow {
    /// Follows these sources, and no others. A new one is followed from now on.
    pub fn watch(&mut self, book: &mut Book, sources: &BTreeSet<String>) {
        self.places.retain(|source, (key, _)| {
            let stays = sources.contains(source);
            if !stays {
                book.unwatch(*key);
            }
            stays
        });
        for source in sources {
            let known = self.places.get(source);
            if known.is_some_and(|(key, _)| book.watched(*key).is_some())
                || book.place_of(source).is_err()
            {
                continue;
            }
            let key = book.watch(source);
            if let Some(written) = book.watched(key) {
                self.places.insert(source.clone(), (key, written));
            }
        }
    }

    /// The sources that are written in another way since the last time, with
    /// how they are now. It is asked after each step, undo and redo, before
    /// `watch`.
    pub fn renames(&mut self, book: &Book) -> BTreeMap<String, String> {
        let renames = self.renamed(book);
        let places = std::mem::take(&mut self.places);
        for (source, (key, written)) in places {
            let (source, written) = match renames.get(&source) {
                Some(new) => (new.clone(), book.watched(key).unwrap_or(written)),
                None => (source, written),
            };
            self.places.insert(source, (key, written));
        }
        renames
    }

    /// The same without following them.
    pub fn renamed(&self, book: &Book) -> BTreeMap<String, String> {
        let places = self.places.iter().filter_map(|(source, (key, written))| {
            let now = book.watched(*key).filter(|now| now != written)?;
            let new = match now == GONE {
                true => format!("{source}{GONE}"),
                false => now,
            };
            Some((source.clone(), new))
        });
        places.collect()
    }
}

#[cfg(test)]
mod tests;
