//! The seven commands.

use folio_format::NumberFormat;
use std::fmt::Write as _;

use serde_json::{Value, json};
use sheet_core::{
    About, Anchor, Answer, Block, Book, Id, Kind, Section, ShownKind, Trouble, formatted, quote,
    unquote,
};
use sheet_format::{
    Area, Cells, Comment, DATE_FORMAT, Emphasis, Input, Part, Tab, cell_name, column_name,
    read_cell,
};

use crate::{
    CHANGES, GUIDE, PART, ask,
    effect::{Miscounted, describe, miscounted},
    found, note,
};

use crate::effect::plain_shown;
pub use crate::effect::short;

type Result<T> = std::result::Result<T, String>;

/// Rows and columns that one answer shows.
const ROWS: u32 = 200;
const COLUMNS: u32 = 40;
/// Records of a table when a whole tab is read.
const RECORDS: usize = 40;

/// The tools, for a model. With `file` each takes the path of the folio.
pub fn definitions(file: bool) -> Vec<Value> {
    let tool = |name: &str, about: &str, properties: Value, required: &[&str]| {
        let mut properties = properties;
        let mut required: Vec<&str> = required.to_vec();
        if file {
            properties["file"] = json!({
                "type": "string",
                "description": "Path of the .folio or .fsheet file.",
            });
            required.insert(0, "file");
        }
        json!({
            "name": name,
            "description": about,
            "inputSchema": {
                "type": "object",
                "properties": properties,
                "required": required,
            },
        })
    };
    let place = "A section (`Sellers`), or cells of it (`Sellers!B2:D9`, `Sellers!4:20`, `Payments[Total]`).";
    vec![
        tool(
            "read",
            "The text of the sheets as it is saved, which `edit` changes. `name` is a sheet or a section; without it, everything. Long tables are cut short. It does not have the results of formulas: use `show`. `name` can also be the path of a document that a cell of a {file} column has, to read its text.",
            json!({
                "name": {"type": "string", "description": "A sheet, a section, or the path of a document as its cell has it (`contracts/a.pdf`)."},
                "from": {"type": "integer", "description": "The line to go on from, when an answer says there is more."},
                "printed": {"type": "boolean", "description": "Only to take the quotes of answers from: a document of the same folio as it prints, without what you changed in it."},
            }),
            &[],
        ),
        tool(
            "show",
            "Cells with their results, and with column letters and row numbers. Without `name`, a list of all sections with their sizes.",
            json!({
                "name": {"type": "string", "description": place},
                "formulas": {"type": "boolean", "description": "Also show the formula of each result."},
            }),
            &[],
        ),
        tool(
            "find",
            "Where a text is, in cells, formulas, names, comments and texts. For cells, a column or a name (`Terms!B1`, `Payments[Total]`, `Rate`) it also gives the formulas that use them. With `name`, only in that sheet, section or document.",
            json!({
                "text": {"type": "string"},
                "name": {"type": "string", "description": "A sheet, a section, or the path of a document that a cell of a {file} column has (`contracts/a.pdf`)."},
            }),
            &["text"],
        ),
        tool(
            "edit",
            &format!(
                "Changes the sheets, all of `changes` or nothing, and answers with the results that changed and what is wrong now. Each change is one of:\n{CHANGES}"
            ),
            json!({
                "changes": {"type": "array", "items": {"type": "object"}},
            }),
            &["changes"],
        ),
        tool(
            "ask",
            "The questions of tables and reports that wait for an answer, for you to answer with `edit`. A column written as `Law ? Which law governs [Paper]?` asks it for each record, a table with a line `? Every duty, in [Agreement]` above its columns asks for its records, and a report whose question starts with `?` asks for a text. Gives the questions, and for each record what they read: values and the text of documents. Answer them all and call it again until nothing is wanted.",
            json!({
                "name": {"type": "string", "description": "Only these: a report, a table (`Contracts`), a column (`Contracts[Law]`), records (`Contracts!4:20`) or a cell. Without it, all."},
                "part": {"type": "integer", "description": "For a table that asks for its records: which part of its documents to read."},
                "all": {"type": "boolean", "description": "Also what is answered already, but not what a person typed or confirmed."},
            }),
            &[],
        ),
        tool(
            "check",
            "Everything that is wrong in the sheets: errors and where they come from, loops, checks that fail, values that do not fit their column, formulas typed over. Also the answers that are out of date or have no source.",
            json!({}),
            &[],
        ),
        tool(
            "query",
            "The answer to a SQL `select` over the tables and reports (SQLite; dates are texts like 2026-12-23, yes and no are 1 and 0). It changes nothing.",
            json!({"sql": {"type": "string"}}),
            &["sql"],
        ),
    ]
}

/// Runs a command. An edit is one step to undo in the book.
pub fn call(book: &mut Book, name: &str, arguments: &Value) -> Result<String> {
    let text = |key: &str| {
        arguments[key]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    match name {
        "guide" => Ok(GUIDE.into()),
        "read" => {
            let from = arguments["from"].as_u64().unwrap_or(1).max(1) as usize;
            read(book, text("name"), from)
        }
        "show" => match text("name") {
            Some(name) => show(book, name, arguments["formulas"] == true),
            None => Ok(list(book)),
        },
        "find" => {
            let wanted = text("text").ok_or("give the text to find")?;
            match text("name") {
                Some(name) => match only_in(book, name) {
                    Some(only) => find(book, wanted, only),
                    None => ask::find_in_paper(book, name, wanted),
                },
                None => find(book, wanted, Only::default()),
            }
        }
        "ask" => {
            let part = arguments["part"].as_u64().map(|part| part as usize);
            ask::ask(book, text("name"), arguments["all"] == true, part)
        }
        "edit" => {
            let changes = changes_of(arguments)?;
            edit(book, &changes, text("by").unwrap_or("Assistant"), false)
        }
        "check" => Ok(list_findings(&findings(book))),
        "query" => {
            let answer = book.query(text("sql").ok_or("give the question in `sql`")?)?;
            Ok(answered(&answer))
        }
        _ => Err(format!("there is no command `{name}`")),
    }
}

pub(crate) fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The sheet with this name or file.
fn tab_named(book: &Book, name: &str) -> Option<usize> {
    let mut tabs = book.doc().tabs.iter();
    tabs.position(|tab| same(&tab.name, name) || same(&tab.file, name))
}

/// Where to look for a text: in all sheets, in one, or in one section.
#[derive(Clone, Copy, Default)]
struct Only {
    tab: Option<usize>,
    section: Option<Id>,
}

fn only_in(book: &Book, name: &str) -> Option<Only> {
    let name = unquote(name);
    if let Some(section) = book.doc().named(&name) {
        let (tab, _) = book.doc().place(section.id)?;
        return Some(Only {
            tab: Some(tab),
            section: Some(section.id),
        });
    }
    let tab = tab_named(book, &name)?;
    Some(Only {
        tab: Some(tab),
        section: None,
    })
}

impl Only {
    fn has(self, book: &Book, id: Id) -> bool {
        self.section.is_none_or(|only| only == id)
            && self
                .tab
                .is_none_or(|only| book.doc().place(id).is_some_and(|(tab, _)| tab == only))
    }
}

/// `Sellers`, `Sellers!B2:D9`, `Payments[Total]`, `'Two words'!A1`.
pub(crate) fn target(book: &Book, text: &str) -> Result<(Id, Option<Area>)> {
    let whole = unquote(text);
    if let Some(section) = book.doc().named(&whole) {
        return Ok((section.id, None));
    }
    let unknown = |name: &str| {
        let names: Vec<_> = book.doc().sections().map(|s| s.name.as_str()).collect();
        format!(
            "there is no section `{name}`; there are: {}",
            names.join(", ")
        )
    };
    if let Some(at) = text.rfind('!') {
        let name = unquote(&text[..at]);
        let section = book.doc().named(&name).ok_or_else(|| unknown(&name))?;
        let cells = text[at + 1..].replace('$', "");
        if let Some(area) = Area::parse(&cells) {
            // `4` is a row.
            return Ok((section.id, Some(area)));
        }
        let found = book.names(section.id);
        let found = found.iter().find(|(name, _)| same(name, &text[at + 1..]));
        if let Some(area) = found.and_then(|(_, of)| Area::parse(of)) {
            return Ok((section.id, Some(area)));
        }
        return Err(format!(
            "`{cells}` are not cells: write `B2`, `B2:D9`, `4:20` or `C:D`"
        ));
    }
    if let Some((table, column)) = text.strip_suffix(']').and_then(|text| text.split_once('[')) {
        let name = unquote(table);
        let section = book.doc().named(&name).ok_or_else(|| unknown(&name))?;
        let index = section.columns().iter().position(|c| same(&c.name, column));
        let index = index.ok_or_else(|| {
            let names: Vec<_> = section.columns().iter().map(|c| c.name.as_str()).collect();
            format!(
                "`{name}` has no column `{column}`; it has: {}",
                names.join(", ")
            )
        })? as u32;
        let area = Area::Columns {
            first: index + 1,
            last: index + 1,
        };
        return Ok((section.id, Some(area)));
    }
    // Cells of the only section.
    let mut sections = book.doc().sections();
    if let (Some(only), None, Some(area)) = (
        sections.next(),
        sections.next(),
        Area::parse(&text.replace('$', "")),
    ) {
        return Ok((only.id, Some(area)));
    }
    Err(unknown(&whole))
}

fn cells_of(section: &Section, area: Option<Area>) -> Option<Cells> {
    let (rows, columns) = section.size();
    let whole = Area::Columns {
        first: 1,
        last: columns.max(1),
    };
    area.unwrap_or(whole).within(rows, columns)
}

/// The cells that a text such as `Terms!B2` names.
pub fn cells_named(book: &Book, text: &str) -> Result<(Id, Cells)> {
    let (id, area) = target(book, text)?;
    let section = book.section(id)?;
    let cells = cells_of(section, area);
    let missing = || {
        format!(
            "{} does not have these cells: {}",
            section.name,
            size_of(section)
        )
    };
    Ok((id, cells.ok_or_else(missing)?))
}

fn kind_of(section: &Section) -> &'static str {
    match section.kind {
        Kind::Text(_) => "text",
        Kind::Grid(_) => "grid",
        Kind::Table(_) => "table",
        Kind::Report(_) => "report",
        Kind::Charts(_) => "chart",
        Kind::Buttons(_) => "buttons",
    }
}

pub(crate) fn records(count: u32) -> String {
    match count {
        1 => "1 record".into(),
        count => format!("{count} records"),
    }
}

fn size_of(section: &Section) -> String {
    if let Some(words) = section.words() {
        return match (words.split_whitespace().count(), section.note()) {
            (0, Some(_)) => "a text to write".into(),
            (0, None) => "empty".into(),
            (1, _) => "1 word".into(),
            (count, _) => format!("{count} words"),
        };
    }
    let (rows, columns) = section.size();
    match &section.kind {
        Kind::Charts(charts) => match charts.len() {
            1 => "1 chart".into(),
            count => format!("{count} charts"),
        },
        Kind::Buttons(columns) => match columns.len() {
            1 => "of 1 column".into(),
            count => format!("of {count} columns"),
        },
        Kind::Grid(_) => format!("{rows} rows, {columns} columns"),
        _ => format!("{}, {columns} columns", records(rows - 1)),
    }
}

/// The open comments of a tab, or those on the cells shown.
fn comments(book: &Book, tab: usize, on: Option<(Id, Cells)>) -> String {
    let mut text = String::new();
    for thread in &book.doc().tabs[tab].threads {
        let cells = book.thread_cells(thread);
        let is_shown = match (on, cells) {
            (None, _) => true,
            (Some((id, on)), Some((of, cells))) => id == of && on.intersects(&cells),
            _ => false,
        };
        if thread.resolved || !is_shown {
            continue;
        }
        let place = match (&thread.anchor, cells) {
            (Anchor::Text(anchor), _) => format!("\"{}\"", short(&anchor.quote)),
            (_, Some((id, cells))) => {
                let name = book.section(id).map_or("", |section| &section.name);
                format!("{}!{cells}", quote(name))
            }
            _ => continue,
        };
        _ = writeln!(text, "comment {} on {place}", thread.id);
        for comment in &thread.comments {
            _ = writeln!(text, "  {}: {}", comment.author, short(&comment.text));
        }
    }
    text
}

/// `, and on its cells a chart and 2 pictures`
fn on_cells(book: &Book, id: Id) -> String {
    let things = book.things(id);
    let names = ["chart", "table", "picture", "text", "line"];
    let mut counts = [0; 5];
    for on in &things {
        counts[match &on.thing.kind {
            slide_format::Kind::Window(_) if on.thing.attributes.get("show") == Some("table") => 1,
            slide_format::Kind::Window(_) => 0,
            slide_format::Kind::Picture(_) => 2,
            slide_format::Kind::Line => 4,
            _ => 3,
        }] += 1;
    }
    let said = counts.iter().zip(names).filter(|(count, _)| **count > 0);
    let said = said.map(|(count, name)| {
        format!(
            ", {count} {name}{} on its cells",
            if *count == 1 { "" } else { "s" }
        )
    });
    said.collect()
}

fn list(book: &Book) -> String {
    let mut text = String::new();
    for (index, tab) in book.doc().tabs.iter().enumerate() {
        _ = writeln!(text, "Sheet {}", tab.name);
        for section in tab.sections() {
            _ = write!(
                text,
                "- {} {}: {}",
                kind_of(section),
                section.name,
                size_of(section)
            );
            text += &on_cells(book, section.id);
            match ask::count_wanted(book, section.id) {
                0 => {}
                1 => text += ", 1 answer wanted (`ask`)",
                count => _ = write!(text, ", {count} answers wanted (`ask`)"),
            }
            text.push('\n');
        }
        let broken = tab.blocks.iter().filter(|b| matches!(b, Block::Broken(..)));
        for _ in broken {
            text += "- a section that cannot be read; `check` says why\n";
        }
        text += &comments(book, index, None);
    }
    text
}

fn read(book: &mut Book, name: Option<&str>, from: usize) -> Result<String> {
    let mut text = String::new();
    match name {
        None => {
            let count = book.doc().tabs.len();
            for tab in 0..count {
                if count > 1 {
                    _ = writeln!(text, "=== sheet {} ===", book.doc().tabs[tab].name);
                }
                text += &tab_text(book, tab)?;
                if !text.ends_with('\n') {
                    text.push('\n');
                }
            }
        }
        Some(name) => match tab_named(book, &unquote(name)) {
            Some(tab) if book.doc().named(&unquote(name)).is_none() => text = tab_text(book, tab)?,
            _ => {
                let (id, _) = match target(book, name) {
                    Ok(found) => found,
                    Err(problem) => {
                        let paper = ask::read_paper(book, name, from);
                        return paper.unwrap_or(Err(problem));
                    }
                };
                let (tab, block) = book.doc().place(id).ok_or("it is not there")?;
                text += &book.block_text(tab, block)?;
            }
        },
    }
    page(&text, from)
}

/// The lines of a text from one on, as many as one answer has.
pub fn page(text: &str, from: usize) -> Result<String> {
    let count = text.lines().count();
    if from > count.max(1) {
        return Err(format!("the last line is {count}"));
    }
    let mut part = String::new();
    for (index, line) in text.split_inclusive('\n').enumerate().skip(from - 1) {
        if !part.is_empty() && part.len() + line.len() > PART {
            _ = write!(
                part,
                "\n[Lines {from} to {index} of {count}. Go on with from={}.]\n",
                index + 1
            );
            break;
        }
        part += line;
    }
    Ok(part)
}

/// The lines of a text where a passage seems to be that is not in it as it was written: those
/// around the one that shares most words with the first of its lines that has any.
pub fn nearest(text: &str, passage: &str) -> Option<String> {
    let words = |line: &str| -> Vec<String> {
        let split = line.split(|ch: char| !ch.is_alphanumeric());
        let words = split.filter(|word| !word.is_empty());
        words.map(str::to_lowercase).collect()
    };
    let count = passage.lines().count();
    let mut wanted = passage.lines().map(words).enumerate();
    let (index, wanted) = wanted.find(|(_, words)| !words.is_empty())?;
    let lines: Vec<_> = text.lines().collect();
    let shared = |line: &str| {
        let there = words(line);
        wanted.iter().filter(|word| there.contains(word)).count()
    };
    let alike = lines.iter().map(|line| shared(line)).enumerate();
    // The first of those that are as near.
    let (at, most) = alike.rev().max_by_key(|(_, shared)| *shared)?;
    let first = at.saturating_sub(index);
    let near = lines[first..lines.len().min(first + count)].join("\n");
    (most * 2 >= wanted.len() && near.len() < PART / 2).then_some(near)
}

/// The text of a tab, with long tables cut short.
pub fn tab_text(book: &mut Book, tab: usize) -> Result<String> {
    let mut whole = String::new();
    for block in 0..book.doc().tabs[tab].blocks.len() {
        let text = book.block_text(tab, block)?;
        let Block::Section(section) = &book.doc().tabs[tab].blocks[block] else {
            whole += &text;
            continue;
        };
        let records = section.table().map_or(0, |table| table.records as usize);
        if records <= RECORDS * 2 {
            whole += &text;
            continue;
        }
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let first = lines.iter().position(|line| line.starts_with('|'));
        let first = first.unwrap_or(0);
        lines[..first + RECORDS]
            .iter()
            .for_each(|line| whole += line);
        _ = writeln!(
            whole,
            "[{} more records of {}: read or show it by itself, or use query]",
            records - RECORDS,
            section.name
        );
        lines[first + records..]
            .iter()
            .for_each(|line| whole += line);
    }
    Ok(whole)
}

fn show(book: &Book, name: &str, formulas: bool) -> Result<String> {
    show_in(book, name, formulas, PART)
}

/// What lies on the cells of a grid, or stands in a section of charts, and what each chart draws.
fn things_of(book: &Book, id: Id) -> String {
    let mut text = String::new();
    for (index, on) in book.things(id).iter().enumerate() {
        let thing = book.thing(id, on.key).expect("it is there");
        let place = match book.section(id).is_ok_and(Section::is_charts) {
            true => format!("{}.", index + 1),
            false => "on its cells:".into(),
        };
        _ = write!(text, "{place} {}", slide_format::write_thing(&thing)[0]);
        match sheet_links::windows::made(book, &on.thing, sheet_links::windows::ENGLISH) {
            Ok(None) => {}
            Ok(Some(made)) if made.chart.series.is_empty() => text.push_str(" draws nothing"),
            Ok(Some(made)) => {
                let series = made.chart.series.iter();
                let names: Vec<_> = series.map(|series| series.name.as_str()).collect();
                _ = write!(text, " draws {}", names.join(", "));
            }
            Err(problem) => _ = write!(text, " cannot be drawn: {problem}"),
        }
        text.push('\n');
    }
    text
}

/// The cells of a section, as many as there is room for.
pub(crate) fn show_in(book: &Book, name: &str, formulas: bool, room: usize) -> Result<String> {
    let (id, area) = target(book, name)?;
    let section = book.section(id)?;
    let mut text = format!(
        "{} ({}, {})\n",
        section.name,
        kind_of(section),
        size_of(section)
    );
    if section.note().is_some() {
        return Ok(text + &note::show(book, id, room));
    }
    if let Some(words) = section.words() {
        note::add_words(&mut text, &section.name, words, room);
        return Ok(text);
    }
    if let Kind::Report(report) = &section.kind
        && let Some(problem) = &report.problem
    {
        _ = writeln!(text, "No answer: {problem}");
    }
    if section.is_charts() {
        text.push_str(&things_of(book, id));
        return Ok(text);
    }
    if let Kind::Buttons(columns) = &section.kind {
        for column in columns {
            _ = writeln!(text, "{}", column.write());
        }
        return Ok(text);
    }
    let Some(cells) = cells_of(section, area) else {
        return Err(format!(
            "{} does not have these cells: {}",
            section.name,
            size_of(section)
        ));
    };
    let is_grid = section.grid().is_some();
    if is_grid {
        text.push_str(&things_of(book, id));
        for (name, of) in book.names(id) {
            _ = writeln!(text, "name {name} = {of}");
        }
    }
    let shown = Cells {
        last_row: cells.last_row.min(cells.row + ROWS - 1),
        last_column: cells.last_column.min(cells.column + COLUMNS - 1),
        ..cells
    };
    text.push_str("  ");
    for column in shown.column..=shown.last_column {
        _ = write!(text, " | {}", column_name(column));
    }
    text.push('\n');
    let mut last_row = shown.last_row;
    for row in shown.row..=shown.last_row {
        let mut line = format!("{row}");
        for column in shown.column..=shown.last_column {
            let mut value = short(&plain_shown(book, (id, row, column)).text).replace('|', "\\|");
            if formulas {
                match book.input(id, row, column) {
                    Input::Formula(formula) => _ = write!(value, " ={formula}"),
                    _ if row == 2 => {
                        if let Some(formula) = book.column_formula(id, column) {
                            _ = write!(value, " ={formula}");
                        }
                    }
                    _ => {}
                }
            }
            line += " | ";
            line += &value;
        }
        let line = line.trim_end_matches([' ', '|']);
        if text.len() + line.len() > room && row > shown.row {
            last_row = row - 1;
            break;
        }
        text += line;
        text.push('\n');
    }
    if last_row < cells.last_row {
        _ = writeln!(
            text,
            "[{} more rows; go on with {}!{}:{}]",
            cells.last_row - last_row,
            quote(&section.name),
            last_row + 1,
            cells.last_row
        );
    }
    if cells.last_row == section.size().0 {
        let totals: Vec<_> = (shown.column..=shown.last_column)
            .map(|column| book.column_total(id, column, &Default::default(), NumberFormat::ENGLISH))
            .collect();
        if totals.iter().any(Option::is_some) {
            let totals = totals.into_iter().map(|total| match total {
                Some((kind, shown)) => format!(" | {kind} {shown}"),
                None => " | ".into(),
            });
            let line = format!("total{}", totals.collect::<String>());
            text += line.trim_end_matches([' ', '|']);
            text.push('\n');
        }
    }
    if shown.last_column < cells.last_column {
        _ = writeln!(
            text,
            "[more columns, up to {}; ask for them as {}!{}:{}]",
            column_name(cells.last_column),
            quote(&section.name),
            cell_name(shown.row, shown.last_column + 1),
            cell_name(shown.last_row, cells.last_column)
        );
    }
    let (tab, _) = book.doc().place(id).ok_or("it is not there")?;
    if area.is_some() {
        text += &ask::sources(book, id, cells);
    }
    text += &comments(book, tab, Some((id, cells)));
    Ok(text)
}

fn find(book: &mut Book, wanted: &str, only: Only) -> Result<String> {
    let lower = wanted.to_lowercase();
    let mut lines: Vec<String> = Vec::new();
    // What uses these cells.
    let name = book.doc().sections().find_map(|section| {
        let names = book.names(section.id).into_iter();
        let mut names = names.filter(|(name, _)| same(name, wanted));
        let area = Area::parse(&names.next()?.1)?;
        Some((section.id, Some(area)))
    });
    let place = name.or_else(|| target(book, wanted).ok());
    if let Some((id, area)) = place
        && let Some(cells) = cells_of(book.section(id)?, area)
    {
        for reader in book.readers(id, cells) {
            let (of, row, column) = reader;
            // Those of the same section, only when some cells are asked for.
            if area.is_none() && of == id || !only.has(book, of) {
                continue;
            }
            let shown = plain_shown(book, (of, row, column)).text;
            let formula = match book.column_formula(of, column) {
                Some(formula) => format!("={formula}"),
                None => book.input(of, row, column).write(),
            };
            lines.push(format!(
                "used in {}: {} ({})",
                book.place_name(reader),
                short(&formula),
                short(&shown)
            ));
        }
        let table = book.section(id)?.name.clone();
        let sections = book.doc().sections();
        for section in sections.filter(|section| only.has(book, section.id)) {
            let question = book.report_question(section.id).unwrap_or_default();
            if question.to_lowercase().contains(&table.to_lowercase()) {
                lines.push(format!("used in the question of {}", section.name));
            }
        }
    }
    let doc = book.doc();
    for (index, tab) in doc.tabs.iter().enumerate() {
        if only.tab.is_some_and(|only| only != index) {
            continue;
        }
        for block in &tab.blocks {
            match block {
                Block::Section(section) if !only.has(book, section.id) => {}
                Block::Space(_) => {}
                Block::Broken(..) if only.section.is_some() => {}
                Block::Broken(text, _) => {
                    for line in text
                        .lines()
                        .filter(|line| line.to_lowercase().contains(&lower))
                    {
                        lines.push(format!("text of {}: {}", tab.name, short(line)));
                    }
                }
                Block::Section(section) => {
                    if section.name.to_lowercase().contains(&lower) {
                        lines.push(format!("{} {}", kind_of(section), section.name));
                    }
                    if let Some(question) = book.report_question(section.id) {
                        let found = question.lines();
                        for line in found.filter(|line| line.to_lowercase().contains(&lower)) {
                            lines.push(format!("question of {}: {}", section.name, line.trim()));
                        }
                    }
                    let found = section.words().unwrap_or_default().lines();
                    for line in found.filter(|line| line.to_lowercase().contains(&lower)) {
                        lines.push(format!("text of {}: {}", section.name, short(line)));
                    }
                    lines.extend(ask::find_questions(section, &lower));
                    for (name, of) in book.names(section.id) {
                        if name.to_lowercase().contains(&lower)
                            || of.to_lowercase().contains(&lower)
                        {
                            lines.push(format!("name in {}: {name} = {of}", section.name));
                        }
                    }
                    let (rows, columns) = section.size();
                    for (index, column) in (1u32..).zip(section.columns()) {
                        if let Some(formula) = book.column_formula(section.id, index)
                            && formula.to_lowercase().contains(&lower)
                        {
                            lines.push(format!(
                                "column of {}: {} = {formula}",
                                section.name, column.name
                            ));
                        }
                    }
                    for row in 1..=rows {
                        for column in 1..=columns {
                            let shown = plain_shown(book, (section.id, row, column));
                            if shown.kind == ShownKind::Empty {
                                continue;
                            }
                            let input = match section.grid() {
                                Some(_) => book.input(section.id, row, column).write(),
                                None => String::new(),
                            };
                            let found = shown.text.to_lowercase().contains(&lower)
                                || input.to_lowercase().contains(&lower);
                            if found {
                                let place = book.place_name((section.id, row, column));
                                let shown = short(&shown.text);
                                lines.push(if input.starts_with('=') {
                                    format!("{place}: {shown} {}", short(&input))
                                } else {
                                    format!("{place}: {shown}")
                                });
                            }
                        }
                        if lines.len() > 2000 {
                            break;
                        }
                    }
                }
            }
        }
        for thread in &tab.threads {
            let place = book.thread_cells(thread).map(|(id, _)| id);
            if only.section.is_some() && place != only.section {
                continue;
            }
            for comment in &thread.comments {
                if comment.text.to_lowercase().contains(&lower) {
                    let place = book.thread_cells(thread).map_or_else(
                        || tab.name.clone(),
                        |(id, cells)| book.place_name((id, cells.row, cells.column)),
                    );
                    lines.push(format!("comment at {place}: {}", short(&comment.text)));
                }
            }
        }
    }
    if lines.is_empty() {
        return Ok(format!("`{wanted}` is nowhere in the sheets.\n"));
    }
    let count = lines.len();
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        if text.len() + line.len() > PART / 2 {
            _ = writeln!(text, "[and {} more]", count - index);
            break;
        }
        text += line;
        text.push('\n');
    }
    Ok(text)
}

/// What is wrong, and then what is only good to know.
pub fn findings(book: &Book) -> [Vec<String>; 2] {
    let (wrong, known): (Vec<_>, Vec<_>) = book
        .findings()
        .into_iter()
        .partition(|finding| finding.trouble.is_wrong());
    [wrong, known].map(|findings| {
        let lines = findings.iter();
        lines
            .map(|finding| format!("{}: {}", finding.name, short(&finding.message)))
            .collect()
    })
}

/// How `check` says it.
pub fn list_findings([wrong, known]: &[Vec<String>; 2]) -> String {
    let mut text = String::new();
    if wrong.is_empty() {
        text += "Nothing is wrong.\n";
    } else {
        text += "Wrong:\n";
    }
    for line in wrong {
        _ = writeln!(text, "- {line}");
    }
    if !known.is_empty() {
        text += "Good to know:\n";
    }
    for line in known {
        _ = writeln!(text, "- {line}");
    }
    text
}

fn answered(answer: &Answer) -> String {
    let mut text = format!("| {}\n", answer.columns.join(" | "));
    let count = answer.rows.len();
    for (index, row) in answer.rows.iter().enumerate() {
        let values: Vec<String> = row
            .iter()
            .map(|value| {
                let text = match value {
                    Input::Number(_, Some(_)) => {
                        formatted(value, DATE_FORMAT, NumberFormat::ENGLISH).text
                    }
                    Input::Number(number, None) => number.to_string(),
                    Input::Text(text) => text.clone(),
                    value => value.write(),
                };
                short(&text).replace('|', "\\|")
            })
            .collect();
        let line = values.join(" | ");
        if index >= ROWS as usize || text.len() + line.len() > PART {
            _ = writeln!(
                text,
                "[{} more rows: ask for less, or add a limit]",
                count - index
            );
            break;
        }
        _ = writeln!(text, "| {line}");
    }
    if count == 0 {
        text += "[no rows]\n";
    }
    text
}

/// The changes that the arguments of an edit have. A null among them is a change
/// that somebody else made, in its place so that the others keep their number.
pub fn changes_of(arguments: &Value) -> Result<Vec<Value>> {
    Ok(match &arguments["changes"] {
        Value::Array(changes) => changes.clone(),
        change @ Value::Object(_) => vec![change.clone()],
        // Some models write the list as a text.
        Value::String(text) => match serde_json::from_str(text) {
            Ok(Value::Array(changes)) => changes,
            Ok(change @ Value::Object(_)) => vec![change],
            Ok(_) => return Err("`changes` is a list of changes".into()),
            Err(error) => {
                return Err(format!(
                    "`changes` cannot be read as JSON: {error}. In a text a new line is written \\n; the shell command `echo` can turn it into a real one, and a file does not"
                ));
            }
        },
        _ => return Err("`changes` is a list of changes".into()),
    })
}

/// The whole sheet that one of these changes would delete, also by a name that it only gets
/// from them.
pub fn deleted_sheet(book: &Book, changes: &[Value]) -> Option<String> {
    let is_sheet = |name: &str| book.doc().named(name).is_none() && tab_named(book, name).is_some();
    let mut renamed: Vec<String> = Vec::new();
    for change in changes {
        let place = |key: &str| change[key].as_str().map(unquote);
        if let (Some(from), Some(to)) = (place("rename"), place("to"))
            && (is_sheet(&from) || renamed.iter().any(|name| same(name, &from)))
        {
            renamed.push(to.to_string());
        }
        if let Some(name) = place("delete")
            && (is_sheet(&name) || renamed.iter().any(|renamed| same(renamed, &name)))
        {
            return Some(name.to_string());
        }
    }
    None
}

/// Makes changes that were made in a copy of the sheets, whose answers have
/// what [`crate::note_sources`] says, so no document is read again.
pub fn repeat(book: &mut Book, changes: &[Value], by: &str) -> Result<String> {
    edit(book, changes, by, true)
}

fn edit(book: &mut Book, changes: &[Value], by: &str, is_copy: bool) -> Result<String> {
    if changes.is_empty() {
        return Err(format!(
            "there is no change to make. A change is one of:\n{CHANGES}"
        ));
    }
    let before = book.troubles();
    // They are over with this edit, so this is the last time to say it.
    let findings = book.findings().into_iter();
    let saved: Vec<String> = findings
        .filter(|finding| finding.trouble == Trouble::Saved)
        .map(|finding| format!("- {}: {}\n", finding.name, finding.message))
        .collect();
    let was = miscounted(book);
    let mut resolved = changes.to_vec();
    if !is_copy {
        found::resolve(book, &mut resolved, by)?;
    }
    let changes = &resolved[..];
    book.change("Edit", |book| {
        let mut problems = String::new();
        let ours = changes.iter().enumerate();
        for (index, change) in ours.filter(|(_, change)| !change.is_null()) {
            let Err(problem) = one_change(book, change, by, is_copy) else {
                continue;
            };
            if changes.len() > 1 {
                _ = write!(problems, "change {} of {}: ", index + 1, changes.len());
            }
            problems += &problem;
            problems += ". ";
            // The other answers are looked at too, to correct them all at once.
            if change.get("answer").is_none() {
                break;
            }
            problems.push('\n');
        }
        match problems.trim_end().is_empty() {
            true => Ok(()),
            false => Err(problems + "Nothing was changed."),
        }
    })?;
    let is = miscounted(book);
    let of = |all: &[Miscounted], id| all.iter().filter(|one| one.id == id).count();
    let settled = was.iter().filter(|before| {
        book.section(before.id).is_ok() && of(&is, before.id) < of(&was, before.id)
    });
    let settled: Vec<&str> = settled.map(|before| &*before.line).collect();
    let mut touched = is;
    touched.retain(|now| {
        let mut was = was.iter();
        !was.any(|before| before.id == now.id && before.text == now.text)
    });
    let mut answer = describe(book, &before, &touched);
    if !touched.is_empty() {
        answer += "\nTo settle in what this edit touched:\n";
        answer.extend(touched.iter().map(|now| &*now.line));
    }
    // Whoever changes the text by hand settles it on purpose.
    let mut ours = changes.iter().filter(|change| !change.is_null());
    let is_by_hand = ours.all(|change| change.get("new").is_some());
    if !settled.is_empty() && !is_by_hand {
        answer += "\nSettled by this edit. Look whether all is in its place, since `check` does not say it any more:\n";
        answer.extend(settled);
    }
    if !saved.is_empty() {
        answer += "\nBefore this edit, these results were not as they were saved:\n";
        answer.extend(saved);
    }
    Ok(answer)
}

fn one_change(book: &mut Book, change: &Value, by: &str, is_copy: bool) -> Result<()> {
    let text = |key: &str| change[key].as_str();
    // Numbers can come as numbers.
    let value = |key: &str| match &change[key] {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(yes) => Some(if *yes { "TRUE" } else { "FALSE" }.into()),
        Value::Null if change.get(key).is_some() => Some(String::new()),
        _ => None,
    };
    if let Some(new) = text("new") {
        let old = text("old").unwrap_or_default();
        return replace(book, old, new, text("sheet"), change["all"] == true);
    }
    if let Some(place) = text("answer") {
        return ask::answer(book, place, change, by, is_copy);
    }
    if let Some(name) = text("found") {
        return found::put(book, name, change);
    }
    if let Some(place) = text("confirm") {
        return ask::confirm(book, place, by);
    }
    if let Some(place) = text("set") {
        let to = value("to").ok_or("say in `to` what to put there")?;
        return set(book, place, &to);
    }
    if let Some(name) = text("add") {
        let rows = text("rows").ok_or("give the rows in `rows`, as `| a | b`")?;
        return add(book, name, rows);
    }
    if let Some(place) = text("insert") {
        let (id, area) = target(book, place)?;
        return match area {
            Some(Area::Rows { first, last }) => book.insert_rows(id, first, last - first + 1),
            Some(Area::Columns { first, last }) => book.insert_columns(id, first, last - first + 1),
            _ => Err("say whole rows or columns, as `Sellers!4:5` or `Sellers!C:C`".into()),
        };
    }
    if let Some(place) = text("delete") {
        return delete(book, place);
    }
    if let Some(place) = text("rename") {
        let to = text("to").ok_or("say the new name in `to`")?;
        return rename(book, place, to);
    }
    if let Some(name) = text("new_sheet") {
        let at = book.doc().tabs.len();
        let tab = book.add_tab(at, Some(name))?;
        let written = text("text").unwrap_or_default();
        let written = ended(written);
        read_whole(&written)?;
        return book.set_tab_text(tab, &written);
    }
    let comment = || {
        let written = text("text").filter(|text| !text.trim().is_empty());
        let written = written.ok_or("give the comment in `text`")?;
        let author = text("by").unwrap_or("Assistant");
        Comment::new(author.into(), written.into()).map_err(|error| error.to_string())
    };
    if let Some(place) = text("comment") {
        let (id, area) = target(book, place)?;
        let cells = cells_of(book.section(id)?, area).ok_or("there are no such cells")?;
        return book
            .add_thread(About::Cells(id, cells), comment()?)
            .map(drop);
    }
    if let Some(id) = text("reply") {
        return book.reply(id, comment()?);
    }
    if let Some(id) = text("resolve") {
        return book.resolve(id, true);
    }
    Err(format!("a change is one of:\n{CHANGES}"))
}

fn ended(text: &str) -> String {
    let mut text = text.to_string();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Says what cannot be read in the text of a tab.
fn read_whole(text: &str) -> Result<()> {
    for part in Tab::parse(text).parts {
        if let Part::Broken(_, problem) = part {
            let line = text.lines().nth(problem.line - 1).unwrap_or_default();
            return Err(format!(
                "line {} of the text, `{}`: {}",
                problem.line,
                short(line),
                problem.message
            ));
        }
    }
    Ok(())
}

fn replace(book: &mut Book, old: &str, new: &str, tab: Option<&str>, all: bool) -> Result<()> {
    let tabs = match tab {
        Some(name) => {
            vec![
                tab_named(book, name)
                    .ok_or_else(|| format!("there is no sheet called `{name}`"))?,
            ]
        }
        None => (0..book.doc().tabs.len()).collect(),
    };
    if old.is_empty() {
        let [tab] = tabs[..] else {
            return Err("say in `sheet` to which one to add".into());
        };
        let mut whole = ended(&book.text(tab)?);
        whole += new;
        let whole = ended(&whole);
        return put_text(book, tab, &whole);
    }
    let mut found = Vec::new();
    for &tab in &tabs {
        let text = book.text(tab)?;
        // The file may end its lines with CR LF, which a model drops.
        let crlf = text.contains("\r\n") && !old.contains("\r\n");
        let write = |text: &str| {
            if crlf {
                text.replace('\n', "\r\n")
            } else {
                text.into()
            }
        };
        let (old, new): (String, String) = (write(old), write(new));
        let count = text.matches(&old).count();
        if count > 0 {
            found.push((tab, text, old, new, count));
        }
    }
    let count: usize = found.iter().map(|(.., count)| count).sum();
    if count == 0 {
        let mut near = tabs.iter();
        let near = near.find_map(|tab| nearest(&book.text(*tab).ok()?, old));
        let near = near.map_or("read it again and copy it exactly".into(), |near| {
            format!("what comes nearest is:\n{near}\nCopy it exactly")
        });
        return Err(format!("`{}` is not in the text; {near}", short(old)));
    }
    if count > 1 && !all {
        return Err(format!(
            "`{}` is there {count} times: give more of the text around it, or `\"all\": true`",
            short(old)
        ));
    }
    for (tab, text, old, new, _) in found {
        put_text(book, tab, &text.replace(&old, &new))?;
    }
    Ok(())
}

fn put_text(book: &mut Book, tab: usize, text: &str) -> Result<()> {
    let broken = |book: &Book| {
        let blocks = book.doc().tabs[tab].blocks.iter();
        blocks
            .filter(|block| matches!(block, Block::Broken(..)))
            .count()
    };
    // One that was wrong before can stay so.
    if broken(book) == 0 {
        read_whole(text)?;
    }
    book.set_tab_text(tab, text)
}

/// Rows as they are in the file.
fn rows_of(text: &str) -> Result<Vec<Vec<(Input, Emphasis)>>> {
    let whole = format!("::: grid Rows\n\n{}:::\n", ended(text));
    for part in Tab::parse(&whole).parts {
        match part {
            Part::Section(section, _) => {
                if let sheet_format::Section::Grid(grid) = *section {
                    let marks = |row, column| grid.marks.get(&(row, column)).copied();
                    let rows = (1u32..).zip(grid.cells);
                    let rows = rows.map(|(row, cells)| {
                        let cells = (1u32..).zip(cells);
                        let cells = cells
                            .map(|(column, input)| (input, marks(row, column).unwrap_or_default()));
                        cells.collect()
                    });
                    return Ok(rows.collect());
                }
            }
            Part::Broken(_, problem) => return Err(problem.message),
            Part::Space(_) => {}
        }
    }
    Err("the rows cannot be read: write each as `| a | b` on a line of its own".into())
}

fn set(book: &mut Book, place: &str, to: &str) -> Result<()> {
    let (id, area) = target(book, place)?;
    let section = book.section(id)?;
    let (rows, columns) = section.size();
    let cells = match area {
        Some(Area::Cells(cells)) => cells,
        Some(area) => {
            let mut cells = area
                .within(rows, columns)
                .ok_or("there are no such cells")?;
            if section.table().is_some() {
                // The first row has the names, and a formula is for the column.
                if let Area::Columns { first, last } = area
                    && first == last
                {
                    if let Some(formula) = to.strip_prefix('=') {
                        return book.set_column_formula(id, first, Some(formula));
                    }
                    if let Some(question) = to.trim_start().strip_prefix('?') {
                        return book.set_column_question(id, first, Some(question));
                    }
                }
                if cells.last_row < 2 {
                    return Err("the table has no records".into());
                }
                cells.row = cells.row.max(2);
            }
            cells
        }
        None => {
            let question = to.trim_start().strip_prefix('?');
            return match question.filter(|_| section.table().is_some()) {
                Some(question) => book.set_table_question(id, Some(question)),
                None => Err("say which cells: `Sellers!B2`".into()),
            };
        }
    };
    if to.trim_start().starts_with('|') {
        for (row, inputs) in (cells.row..).zip(rows_of(to)?) {
            for (column, input) in (cells.column..).zip(inputs) {
                book.set_typed(id, row, column, input)?;
            }
        }
        return Ok(());
    }
    let (input, marks) = read_cell(to.trim_end_matches(['\n', '\r']), &Input::parse);
    book.set_all(id, cells, input)?;
    book.put_marks(id, cells, marks)
}

fn add(book: &mut Book, name: &str, rows: &str) -> Result<()> {
    let (id, _) = target(book, name)?;
    let rows = rows_of(rows)?;
    let section = book.section(id)?;
    let (last, columns) = section.size();
    let typed: Vec<u32> = (1u32..)
        .zip(section.columns())
        .filter(|(_, column)| !column.is_calculated())
        .map(|(index, _)| index)
        .collect();
    let is_table = section.table().is_some();
    for (row, inputs) in (last + 1..).zip(rows) {
        // As in the file, a record has no place for what is calculated.
        if is_table && inputs.len() > typed.len() {
            return Err(format!(
                "a record of `{name}` has {} values, without those that are calculated, and this one has {}",
                typed.len(),
                inputs.len()
            ));
        }
        if is_table {
            book.insert_rows(id, row, 1)?;
        } else {
            book.grow(id, row, columns)?;
        }
        for (index, input) in inputs.into_iter().enumerate() {
            let column = if is_table {
                typed[index]
            } else {
                index as u32 + 1
            };
            if input.0 != Input::Empty {
                book.set_typed(id, row, column, input)?;
            }
        }
    }
    Ok(())
}

fn delete(book: &mut Book, place: &str) -> Result<()> {
    let name = unquote(place);
    if book.doc().named(&name).is_none()
        && let Some(tab) = tab_named(book, &name)
    {
        return book.delete_tab(tab);
    }
    let (id, area) = target(book, place)?;
    match area {
        None => book.delete_section(id),
        Some(Area::Rows { first, last }) => book.delete_rows(id, first, last - first + 1),
        Some(Area::Columns { first, last }) => book.delete_columns(id, first, last - first + 1),
        Some(Area::Cells(cells)) => book.clear(id, cells),
    }
}

fn rename(book: &mut Book, place: &str, to: &str) -> Result<()> {
    let name = unquote(place);
    if book.doc().named(&name).is_none()
        && let Some(tab) = tab_named(book, &name)
    {
        return book.rename_tab(tab, to);
    }
    if let Some((section, name)) = place.rsplit_once('!')
        && let Some(section) = book.doc().named(&unquote(section))
    {
        let id = section.id;
        if let Some(Area::Cells(cells)) = Area::parse(name)
            && cells.is_single()
            && section.table().is_some()
        {
            let of_column = book.section(id)?.columns().get(cells.column as usize - 1);
            if cells.row < 2 || of_column.is_none() || Some(cells.column) != book.key_column(id) {
                return Err(format!(
                    "`{place}` does not name a record: give the cell in the column with `{{key}}`, or `set` it"
                ));
            }
            return book.rename_record(id, cells.row, Input::parse(to));
        }
        return book.rename_name(id, name, to);
    }
    match target(book, place)? {
        (id, None) => book.rename_section(id, to),
        (id, Some(Area::Columns { first, .. })) => book.rename_column(id, first, to),
        _ => Err("this has no name".into()),
    }
}
