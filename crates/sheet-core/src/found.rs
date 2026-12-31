//! Tables with a question for their records: the documents that it reads, the
//! records that an AI found in them, and what it suggests when they change.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sheet_format::{
    Area, Attribute, Cells, Column, Find, Found, FoundRow, Input, Look, Search, Unread,
};

use crate::{
    answers::{in_brackets, is_name, is_value, list_of},
    book::{Book, Result},
    check::Trouble,
    doc::{Id, Kind, Section},
    notes::rename_section_in,
    saved::time_now,
};

/// What the question of a table asks, and of what.
#[derive(Clone, Debug, PartialEq)]
pub struct Sought {
    pub id: Id,
    pub text: String,
    /// In the order in which the question names them, each once.
    pub papers: Vec<Paper>,
    /// The columns that a document fills.
    pub columns: Vec<u32>,
    /// Why it cannot be asked.
    pub problem: Option<String>,
}

/// A document that is read for the records of a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paper {
    pub path: String,
    /// The table and the row that name it, if a table does.
    pub of: Option<(Id, u32)>,
}

/// How things are with the records of a table that has a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Searched {
    ToAsk,
    Done,
    /// The question, its columns or the documents are not the same any more.
    OutOfDate,
}

/// Which record a find is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    New,
    /// The one in this row.
    Row(u32),
    /// The one that was left out with this place among them.
    LeftOut(usize),
}

/// All that was found with one search.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewFound {
    pub by: String,
    /// What [`Book::basis_sought`] said when it began.
    pub basis: String,
    /// In the order of the documents.
    pub finds: Vec<(Is, Find)>,
    pub unread: Vec<Unread>,
    /// The rows whose words are still in their documents.
    pub still: BTreeSet<u32>,
}

/// More of the same than these are only counted.
const NAMED: usize = 5;
/// A column with texts longer than this shows them on several lines.
const LONG: usize = 40;

impl Section {
    /// What was found for its records, if it asks for them.
    pub fn found(&self) -> Option<&Found> {
        self.table()?.question.as_ref()?;
        self.found.as_deref()
    }
}

impl Book {
    /// Gives a table a question for its records, or takes it away. The records
    /// stay.
    pub fn set_table_question(&mut self, id: Id, question: Option<&str>) -> Result<()> {
        let question = question.map(sheet_format::check_question).transpose()?;
        self.table_mut(id)?.question = question;
        Ok(())
    }

    /// Gives a table without records other columns, and another name if that one
    /// is free: those that an AI chose for what its question asks.
    pub fn set_sought_columns(&mut self, id: Id, name: &str, lines: &[String]) -> Result<()> {
        let count = self.table(id)?.columns.len() as u32;
        if self.section(id)?.size().0 > 1 {
            return Err("the table has records already".into());
        }
        if lines.is_empty() {
            return Err("it needs a column at least".into());
        }
        let columns = lines.iter().map(|line| {
            let column = Column::parse(line)?;
            let is_other = column.is_file()
                || column.look.has(Attribute::In)
                || column.look.has(Attribute::Key);
            match is_other {
                true => Err(format!(
                    "`{line}`: name only what a document says of each thing"
                )),
                false => Ok(column),
            }
        });
        let columns: Vec<Column> = columns.collect::<Result<_>>()?;
        // The names there may be among the new ones.
        for column in 1..=count {
            self.rename_column(id, column, &format!("({column})"))?;
        }
        for (column, new) in (1..).zip(&columns) {
            self.add_column(id, column, Some(&new.name))?;
            self.set_column_look(id, column, &new.look)?;
            if let Some(choice) = new.look.get(Attribute::Choice) {
                let area = Area::Columns {
                    first: column,
                    last: column,
                };
                self.set_choice(id, area, Some(choice))?;
            }
        }
        self.delete_columns(id, columns.len() as u32 + 1, count)?;
        let is_free = |name: &str| self.doc.named(name).is_none();
        if !name.trim().is_empty() && is_free(name.trim()) {
            self.rename_section(id, name)?;
        }
        Ok(())
    }

    /// Whether what a table has was found in a part of the documents, and the
    /// rest is still to read. They are the same as then.
    pub fn is_partly_searched(&self, id: Id, basis: &str) -> bool {
        let found = self.section(id).ok().and_then(Section::found);
        found.is_some_and(|found| found.search.basis == basis && !found.search.unread.is_empty())
    }

    pub(crate) fn found_mut(&mut self, id: Id) -> Result<&mut Found> {
        let section = self.doc_mut().section_mut(id);
        let section = section.ok_or("the section is not there any more")?;
        Ok(Arc::make_mut(section.found.get_or_insert_default()))
    }

    /// The question of a table for its records.
    pub fn sought(&self, id: Id) -> Option<Sought> {
        let section = self.section(id).ok()?;
        let table = section.table()?;
        let text = table.question.clone()?;
        let mut papers: Vec<Paper> = Vec::new();
        let mut problem = None;
        let mut tables = Vec::new();
        let names = in_brackets(&text);
        for (_, name) in &names {
            let mut add = |path: String, of| {
                if papers.iter().all(|paper| paper.path != path) {
                    papers.push(Paper { path, of });
                }
            };
            // A document of the folio comes first, then a table, then a file.
            let there = match self.home.part(name) {
                Some(_) => None,
                None => self.doc.sections().find(|section| {
                    section.table().is_some()
                        && (is_name(&section.name, name)
                            || is_name(&crate::quote(&section.name), name))
                }),
            };
            let Some(there) = there else {
                add((*name).into(), None);
                continue;
            };
            let mut columns = (1u32..).zip(there.columns());
            let files = columns.find(|(_, column)| column.typed().is_file());
            let Some((column, _)) = files.filter(|_| there.id != id) else {
                problem = problem.or(Some(format!(
                    "`[{name}]` is a table without a column of files, so it names no documents to read"
                )));
                continue;
            };
            tables.push(there.id);
            for row in 2..=there.size().0 {
                if let Some(path) = self.path_in(there.id, row, column) {
                    add(path, Some((there.id, row)));
                }
            }
        }
        if names.is_empty() {
            problem = Some(
                "the question names no document: write in brackets what it reads, such as `[Agreement]`"
                    .into(),
            );
        } else if papers.is_empty() {
            problem = problem.or(Some("the question has no documents to read yet".into()));
        }
        let problem = problem
            .or_else(|| {
                papers
                    .iter()
                    .find_map(|paper| self.home.problem(&paper.path))
            })
            .or_else(|| self.shown_in_paper(id, &papers));
        let columns = (1u32..).zip(&table.columns).filter(|(number, column)| {
            !column.is_calculated()
                && column.question.is_none()
                && !column.typed().is_file()
                && self
                    .related(id, *number)
                    .is_none_or(|(there, _)| !tables.contains(&there))
        });
        let columns: Vec<u32> = columns.map(|(number, _)| number).collect();
        let problem = problem.or_else(|| {
            let is_empty = columns.is_empty();
            is_empty.then(|| "the table has no column for what is found".into())
        });
        Some(Sought {
            id,
            text,
            papers,
            columns,
            problem,
        })
    }

    /// Why nothing can be found in the documents: one of them shows the table.
    fn shown_in_paper(&self, id: Id, papers: &[Paper]) -> Option<String> {
        let shows = |paper: &&Paper| {
            let Some(Ok(document)) = self.home.part(&paper.path) else {
                return false;
            };
            // An empty table has no cells that it could show.
            let mut sources = self.home.sources_of_part(document).iter();
            sources.any(|from| self.place_of(from).is_ok_and(|(of, _)| of == id)) || {
                let origins = self.origins_of_document(document);
                origins.iter().any(|(of, _)| *of == id)
            }
        };
        let paper = papers.iter().find(shows)?;
        Some(format!(
            "`{}` shows this table, so its records cannot come from it",
            paper.path
        ))
    }

    /// The hash of the question, of what its columns hold, and of the documents.
    /// Other names of columns and of documents do not change it.
    pub fn basis_sought(&self, sought: &Sought, wait: bool) -> Result<String> {
        let mut text = sought.text.clone();
        for (place, (range, _)) in in_brackets(&sought.text).into_iter().enumerate().rev() {
            text.replace_range(range, &(place + 1).to_string());
        }
        let columns = sought.columns.iter().map(|column| {
            let kind = self.column_at(sought.id, *column)?.look.kind().word();
            Ok(json!([kind, self.choices(sought.id, 2, *column)]))
        });
        // All of them are asked for at once, so that a reader has them all.
        let papers = sought.papers.iter();
        let papers: Vec<Result<String>> = papers
            .map(|paper| self.home.digest(&paper.path, wait))
            .collect();
        let papers = papers
            .into_iter()
            .map(|digest| Ok(json!({ "file": digest? })));
        let (columns, papers) = (
            columns.collect::<Result<Vec<Value>>>()?,
            papers.collect::<Result<Vec<Value>>>()?,
        );
        Ok(sheet_format::hash_of(
            &json!([text, columns, papers]).to_string(),
        ))
    }

    pub fn searched(&self, sought: &Sought) -> Searched {
        let found = self.section(sought.id).ok().and_then(Section::found);
        let Some(found) = found.filter(|found| !found.search.basis.is_empty()) else {
            return Searched::ToAsk;
        };
        match self.basis_sought(sought, false) {
            Ok(basis) if basis != found.search.basis => Searched::OutOfDate,
            // One that cannot be read now says nothing.
            _ => Searched::Done,
        }
    }

    /// What was found, as the columns have it. One that a document does not say
    /// is empty.
    pub fn values_found(
        &self,
        sought: &Sought,
        values: &Map<String, Value>,
    ) -> Result<BTreeMap<String, String>> {
        let columns = self.section(sought.id)?.columns();
        let names: Vec<&str> = sought
            .columns
            .iter()
            .map(|c| columns[*c as usize - 1].name.as_str())
            .collect();
        if let Some(other) = values
            .keys()
            .find(|key| !names.iter().any(|name| is_name(name, key)))
        {
            return Err(format!(
                "`{other}` is not a column to fill. They are: {}",
                list_of(&names)
            ));
        }
        let mut found = BTreeMap::new();
        for (number, name) in sought.columns.iter().zip(&names) {
            let said = values.iter().find(|(key, _)| is_name(key, name));
            let text = match said.map(|(_, value)| value) {
                Some(Value::String(text)) => text.trim().to_owned(),
                Some(Value::Number(number)) => number.to_string(),
                Some(Value::Bool(value)) => if *value { "yes" } else { "no" }.into(),
                Some(Value::Null) => String::new(),
                _ => {
                    return Err(format!(
                        "`{name}` is missing: write \"\" if the document does not say it"
                    ));
                }
            };
            let is_nothing = matches!(
                text.to_lowercase().trim_end_matches('.'),
                "" | "not found" | "n/a" | "not available" | "not stated"
            );
            let value = match is_nothing {
                true => Input::Empty,
                false => {
                    let choices = self.choices(sought.id, 2, *number);
                    self.value_for((sought.id, *number), choices.as_deref(), name, &text)?
                }
            };
            let written = columns[*number as usize - 1].typed().write(&value);
            found.insert((*name).to_owned(), written);
        }
        match found.values().all(String::is_empty) {
            true => Err("nothing is said of it: leave it out".into()),
            false => Ok(found),
        }
    }

    /// The columns whose value in a row is not what a find says, by their numbers.
    pub fn unlike(&self, id: Id, row: u32, find: &Find) -> Vec<u32> {
        let columns = self.section(id).map_or(&[][..], Section::columns);
        let mut unlike = Vec::new();
        for (number, column) in (1u32..).zip(columns) {
            if let Some(value) = find.values.get(&column.name)
                && !is_value(&self.value(id, row, number), &column.typed().read(value))
            {
                unlike.push(number);
            }
        }
        unlike
    }

    /// Takes what a search found. The first time the records go in the table.
    /// Later nothing there changes: what is new, other than it was, or gone is
    /// a suggestion. What is found in the parts that were not read before is
    /// added to the rest. Says how many records it added.
    pub fn put_found(&mut self, id: Id, mut new: NewFound) -> Result<u32> {
        let sought = self
            .sought(id)
            .ok_or("the table has no question for its records")?;
        if let Some(problem) = sought.problem {
            return Err(problem);
        }
        let last = self.section(id)?.size().0;
        let old = self.section(id)?.found().cloned().unwrap_or_default();
        let goes_on = self.is_partly_searched(id, &new.basis);
        if goes_on {
            new.unread.retain(|part| old.search.unread.contains(part));
        }
        let is_first = match goes_on {
            true => !old.rows.iter().any(FoundRow::is_open),
            false => old.rows.is_empty(),
        };
        let left_out: Vec<FoundRow> = old
            .rows
            .iter()
            .filter(|row| row.left_out)
            .cloned()
            .collect();
        let mut rows: BTreeMap<u32, FoundRow> = BTreeMap::new();
        let mut others = left_out.clone();
        for old in old.rows {
            match old.row {
                Some(row) => {
                    let there = match goes_on {
                        true => old,
                        false => FoundRow {
                            now: None,
                            gone: false,
                            ..old
                        },
                    };
                    rows.insert(row, there);
                }
                // Those of a part that was not read now are still open.
                None if !old.left_out && (goes_on || !new.unread.is_empty()) => others.push(old),
                None => {}
            }
        }
        let is_whole = new.unread.is_empty();
        let mut seen = BTreeSet::new();
        let mut added = Vec::new();
        for (is, find) in new.finds {
            let is_it = |row: &FoundRow| row.find == find;
            let is = match is {
                Is::New => match rows.values().find(|row| is_it(row)).and_then(|row| row.row) {
                    Some(row) => Is::Row(row),
                    None if others.iter().any(is_it) => continue,
                    None => Is::New,
                },
                is => is,
            };
            match is {
                Is::Row(row) if !(2..=last).contains(&row) => {
                    return Err(format!("there is no record in row {row}"));
                }
                Is::Row(row) => {
                    seen.insert(row);
                    let is_still = new.still.contains(&row);
                    let there = rows.remove(&row);
                    let there = self.with_find(id, row, there, find, is_still);
                    rows.insert(row, there);
                }
                Is::LeftOut(index) => {
                    let of = left_out
                        .get(index)
                        .ok_or("there is no such record among those left out")?;
                    if let Some(there) = others.iter_mut().find(|other| *other == of) {
                        there.find = find;
                    }
                }
                Is::New if is_first => {
                    if !added.contains(&find) {
                        added.push(find);
                    }
                }
                Is::New => others.push(FoundRow {
                    find,
                    ..Default::default()
                }),
            }
        }
        if is_whole {
            for (row, there) in &mut rows {
                let is_there = there.now.is_some() || new.still.contains(row);
                there.gone = !is_there && !seen.contains(row);
            }
        }
        let count = added.len() as u32;
        if count > 0 {
            if is_first {
                self.wrap_long(id, &sought.columns, &added)?;
            }
            self.insert_records(id, last + 1, count)?;
            for (row, find) in (last + 1..).zip(added) {
                self.fill_record(id, row, &find)?;
                rows.insert(
                    row,
                    FoundRow {
                        row: Some(row),
                        find,
                        ..Default::default()
                    },
                );
            }
        }
        let found = self.found_mut(id)?;
        found.search = Search {
            by: new.by,
            at: time_now(),
            basis: new.basis,
            read: sought.papers.into_iter().map(|paper| paper.path).collect(),
            unread: new.unread,
        };
        found.rows = rows.into_values().chain(others).collect();
        found.sort();
        Ok(count)
    }

    /// Has long texts shown whole, on several lines, in columns that nobody gave a
    /// width. Then all of a record begins at the top.
    fn wrap_long(&mut self, id: Id, columns: &[u32], finds: &[Find]) -> Result<()> {
        let mut long = Vec::new();
        for number in columns {
            let column = self.column_at(id, *number)?;
            let has_own = column.look.has(Attribute::Width) || column.look.has(Attribute::Wrap);
            let mut values = finds
                .iter()
                .filter_map(|find| find.values.get(&column.name));
            if !has_own && values.any(|value| value.chars().count() > LONG) {
                long.push(*number);
            }
        }
        if long.is_empty() {
            return Ok(());
        }
        for number in 1..=self.section(id)?.columns().len() as u32 {
            let mut look = Look::default();
            if long.contains(&number) {
                look.set(Attribute::Wrap, "yes");
            }
            if !self.column_at(id, number)?.look.has(Attribute::Vertical) {
                look.set(Attribute::Vertical, "top");
            }
            self.set_column_look(id, number, &look)?;
        }
        Ok(())
    }

    /// A record of the table that was found again.
    fn with_find(
        &self,
        id: Id,
        row: u32,
        old: Option<FoundRow>,
        find: Find,
        is_still: bool,
    ) -> FoundRow {
        let unlike = self.unlike(id, row, &find);
        let columns = self.section(id).map_or(&[][..], Section::columns);
        let is_empty = |column: &u32| self.value(id, row, *column) == Input::Empty;
        let name = |column: u32| &columns[column as usize - 1].name;
        // What nobody filled in or was asked for before.
        let mut open: BTreeSet<&String> = unlike
            .iter()
            .filter(|c| is_empty(c))
            .map(|c| name(*c))
            .collect();
        let Some(mut old) = old else {
            // A person typed the record, and now it is known where it is from.
            let mut there = FoundRow {
                row: Some(row),
                find: find.clone(),
                ..Default::default()
            };
            if !open.is_empty() {
                there.find.values.retain(|name, _| !open.contains(name));
                there.now = Some(find);
            }
            return there;
        };
        if !is_still {
            if unlike.is_empty() {
                old.confirmed &= old.find.quote == find.quote;
                old.find = find;
            } else {
                old.now = Some(find);
            }
            return old;
        }
        // The same words can be told in many ways, so only what is new counts.
        open.retain(|name| !old.find.values.contains_key(*name));
        if open.is_empty() {
            for (name, value) in find.values {
                old.find.values.entry(name).or_insert(value);
            }
        } else {
            let mut now = old.find.clone();
            now.values.extend(
                find.values
                    .into_iter()
                    .filter(|(name, _)| open.contains(name)),
            );
            old.now = Some(now);
        }
        old
    }

    /// Types what was found in an empty record.
    fn fill_record(&mut self, id: Id, row: u32, find: &Find) -> Result<()> {
        self.type_find(id, row, find, false)?;
        let sought = self.sought(id).ok_or("the table has no question")?;
        let paper = sought.papers.iter().find(|paper| paper.path == find.file);
        let of = paper.and_then(|paper| paper.of);
        for number in 1..=self.section(id)?.columns().len() as u32 {
            let column = self.column_at(id, number)?;
            if column.is_calculated() || column.question.is_some() {
                continue;
            }
            let is_file = column.typed().is_file();
            let value = match (is_file, self.related(id, number), of) {
                (true, ..) => Input::Text(find.file.clone()),
                (false, Some((there, key)), Some((table, at))) if there == table => {
                    self.value(table, at, key)
                }
                _ => continue,
            };
            self.set_input(id, row, number, value)?;
        }
        Ok(())
    }

    fn type_find(&mut self, id: Id, row: u32, find: &Find, over: bool) -> Result<()> {
        for number in self.unlike(id, row, find) {
            let column = self.column_at(id, number)?;
            if column.is_calculated() || column.question.is_some() {
                continue;
            }
            let value = column.typed().read(&find.values[&column.name]);
            if over || value != Input::Empty {
                self.set_input(id, row, number, value)?;
            }
        }
        Ok(())
    }

    /// What the records of a table hold, to know them again when somebody
    /// changed the table meanwhile.
    pub fn records(&self, id: Id) -> Vec<Vec<Input>> {
        let (rows, columns) = self.section(id).map_or((1, 0), Section::size);
        let record = |row| {
            let values = (1..=columns).map(|column| self.value(id, row, column));
            values.collect()
        };
        (2..=rows).map(record).collect()
    }

    /// What was found for a record.
    pub fn found_in(&self, id: Id, row: u32) -> Option<&FoundRow> {
        let found = self.section(id).ok()?.found()?;
        found.rows.iter().find(|there| there.row == Some(row))
    }

    fn found_row(&mut self, id: Id, row: u32) -> Result<&mut FoundRow> {
        let mut rows = self.found_mut(id)?.rows.iter_mut();
        let there = rows.find(|there| there.row == Some(row));
        there.ok_or_else(|| format!("nothing was found for row {row}"))
    }

    /// Puts what was suggested or left out in the table, in this row. A person
    /// who does it looked at it.
    pub fn add_found(&mut self, id: Id, find: &Find, row: u32) -> Result<()> {
        let is_it = |there: &FoundRow| there.row.is_none() && there.find == *find;
        let mut there = self.found_mut(id)?.rows.iter();
        let place = there.position(is_it).ok_or("it is not there any more")?;
        self.found_mut(id)?.rows.remove(place);
        self.insert_records(id, row, 1)?;
        self.fill_record(id, row, find)?;
        let found = self.found_mut(id)?;
        found.rows.push(FoundRow {
            row: Some(row),
            find: find.clone(),
            confirmed: true,
            ..Default::default()
        });
        found.sort();
        Ok(())
    }

    /// Leaves out what was suggested. It does not come back by itself.
    pub fn leave_out(&mut self, id: Id, find: &Find) -> Result<()> {
        let is_it = |there: &&mut FoundRow| there.row.is_none() && there.find == *find;
        let there = self.found_mut(id)?.rows.iter_mut().find(is_it);
        there.ok_or("it is not there any more")?.left_out = true;
        Ok(())
    }

    /// Changes a record to what the documents say now.
    pub fn change_to_found(&mut self, id: Id, row: u32) -> Result<()> {
        let now = self.found_row(id, row)?.now.clone();
        let now = now.ok_or("nothing is suggested for it")?;
        self.type_find(id, row, &now, true)?;
        let there = self.found_row(id, row)?;
        *there = FoundRow {
            row: Some(row),
            find: now,
            confirmed: true,
            ..Default::default()
        };
        Ok(())
    }

    /// Keeps a record as it is, whatever the documents say now.
    pub fn keep_found(&mut self, id: Id, row: u32) -> Result<()> {
        let there = self.found_row(id, row)?;
        if let Some(now) = there.now.take() {
            (there.find, there.confirmed) = (now, true);
        } else if there.gone {
            // It is one that a person wants.
            self.found_mut(id)?
                .rows
                .retain(|there| there.row != Some(row));
        } else {
            return Err("nothing is suggested for it".into());
        }
        Ok(())
    }

    /// A person says that a record that was found is right.
    pub fn confirm_found(&mut self, id: Id, row: u32) -> Result<()> {
        self.found_row(id, row)?.confirmed = true;
        Ok(())
    }

    /// A section that a question names has another name now.
    pub(crate) fn rename_in_searches(&mut self, old: &str, new: &str) {
        for section in self.doc_mut().sections_mut() {
            if let Kind::Table(table) = &mut section.kind
                && let Some(question) = &mut table.question
            {
                *question = rename_section_in(question, old, new);
            }
        }
    }

    pub(crate) fn check_found(
        &self,
        section: &Section,
        add: &mut dyn FnMut(Trouble, Option<Cells>, String),
    ) {
        let Some(sought) = self.sought(section.id) else {
            return;
        };
        if let Some(problem) = sought.problem {
            add(Trouble::Question, None, problem);
            return;
        }
        match self.searched(&sought) {
            Searched::ToAsk => add(Trouble::Answers, None, "its records are still to find; `ask` has the question".into()),
            Searched::OutOfDate => add(
                Trouble::Answers,
                None,
                "its records are out of date, because the question or what it read has changed. `ask` finds them again"
                    .into(),
            ),
            Searched::Done => {}
        }
        let Some(found) = section.found() else {
            return;
        };
        if !found.search.unread.is_empty() {
            let count = match found.search.unread.len() {
                1 => "1 part".into(),
                count => format!("{count} parts"),
            };
            let files: BTreeSet<&str> = found
                .search
                .unread
                .iter()
                .map(|part| part.file.as_str())
                .collect();
            let files: Vec<&str> = files.into_iter().take(NAMED).collect();
            add(
                Trouble::Answers,
                None,
                format!(
                    "not all was read: {count} of {} still to read",
                    list_of(&files)
                ),
            );
        }
        let open = found.rows.iter().filter(|row| row.is_open()).count();
        if open > 0 {
            add(
                Trouble::Answers,
                None,
                format!(
                    "{open} suggestions wait for a person, who adds, changes, keeps or leaves out each"
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests;
