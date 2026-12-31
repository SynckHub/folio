//! Columns with a question that an AI answers for each record: what it reads,
//! where its answers come from, and which are out of date.

use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::Arc,
};

use serde_json::{Value, json};
use sheet_format::{
    Answer, Answers, Area, Cells, Documents, Found, FoundRow, Input, Kind as Type, OfCell,
    check_question,
};

use crate::{
    book::{Book, Result},
    check::Trouble,
    doc::{Column, Id, Section, Table},
    documents::{Document, Home, Papers, Reader},
    notes::WHOLE,
    saved::time_now,
    trace::Source,
};

/// The answers of a table, by row and by the key of the column.
pub(crate) type OfTable = BTreeMap<(u32, u32), Answer>;

/// A column with a question.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub id: Id,
    pub column: u32,
    pub text: String,
    /// The columns that it reads, in the order in which it names them.
    pub reads: Vec<u32>,
    /// Those of them that hold files.
    pub files: Vec<u32>,
    /// What can be chosen, if not everything can be answered.
    pub choices: Option<Vec<String>>,
    /// Why it cannot be asked.
    pub problem: Option<String>,
    /// The questions that have to be answered before, whether it reads them or
    /// something calculated from them.
    pub after: Vec<u32>,
    /// It stays when columns come, go and move.
    pub key: u32,
}

/// Whether an answer is wanted for a record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wanted {
    No,
    Now,
    /// Once another question that it reads is answered.
    Later,
    /// Not before something is mended, such as a file that is not there.
    Blocked(String),
}

/// How things are with the answer of a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Nobody answered yet.
    ToAsk,
    Answered,
    /// The question, or what it read, is not the same any more.
    OutOfDate,
    /// What it asks is not in what it read.
    NotFound,
    /// A person typed or confirmed it, so nobody else changes it.
    ByPerson,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Answered<'a> {
    pub state: State,
    /// Where the value comes from. A person can have typed another one since.
    pub source: Option<&'a Answer>,
    /// Why nobody can tell whether it is out of date: a file is not there.
    pub problem: Option<String>,
}

/// An answer to put in a record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewAnswer {
    /// `None` if it was not found.
    pub value: Option<String>,
    pub quote: Option<String>,
    pub page: Option<u32>,
    pub file: Option<String>,
    pub note: Option<String>,
    pub by: String,
    /// Also over what a person typed or confirmed.
    pub replace: bool,
}

/// More cells than these are only counted.
const NAMED: usize = 5;

/// The names in brackets, each with where it is in the text.
pub fn in_brackets(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices() {
        match (c, start) {
            ('[', _) => start = Some(at + 1),
            (']', Some(from)) => {
                found.push((from..at, text[from..at].trim()));
                start = None;
            }
            _ => {}
        }
    }
    found
}

pub(crate) fn is_name(name: &str, of: &str) -> bool {
    name.to_lowercase() == of.to_lowercase()
}

/// A question about a column that has another name now.
pub(crate) fn rename_in(question: &str, old: &str, new: &str) -> String {
    let mut text = question.to_string();
    for (range, name) in in_brackets(question).into_iter().rev() {
        if is_name(name, old) {
            text.replace_range(range, new);
        }
    }
    text
}

pub(crate) fn list_of<T: AsRef<str>>(names: &[T]) -> String {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    names.join(", ")
}

impl Section {
    /// The answers that somebody asks for, with their cells, or none for the text of a report.
    /// The others only wait here until their column asks again.
    pub(crate) fn open_answers(&self) -> impl Iterator<Item = (Option<(u32, u32)>, &Answer)> {
        let is_note = self.note().is_some();
        self.answers
            .iter()
            .filter_map(move |(&(row, key), answer)| {
                if is_note && (row, key) == WHOLE {
                    return Some((None, answer));
                }
                let mut columns = self.columns().iter();
                let index = columns.position(|c| c.key == key && c.question.is_some())?;
                Some((Some((row, index as u32 + 1)), answer))
            })
    }
}

impl Book {
    /// Finds the files of the workbook where this package is. It has to be said
    /// again when the workbook is saved in another place.
    pub fn set_home(&mut self, package: &sheet_format::Package) {
        self.home = self.home.moved(Home::of(package));
        self.write_as_usual();
        self.seen().clear();
        self.take_fields();
    }

    /// Finds the files of the workbook that this one is a copy of. Without a
    /// path that one is not saved yet, and only what is in `package` is there.
    pub fn set_home_of(&mut self, path: Option<&Path>, package: &sheet_format::Package) {
        self.home = self.home.moved(Home::at(path, package));
        self.write_as_usual();
        self.seen().clear();
        self.take_fields();
    }

    /// The file of the workbook, once it has one.
    pub fn path(&self) -> Option<&Path> {
        self.home.path.as_deref()
    }

    /// The folder that the paths of its files start from.
    pub fn folder(&self) -> Option<&Path> {
        self.home.folder.as_deref()
    }

    /// The files inside the workbook, for a copy of it.
    pub fn assets(&self) -> Vec<(String, Arc<[u8]>)> {
        let assets = self.home.assets.iter();
        let mut assets: Vec<_> = assets.map(|(n, b)| (n.clone(), Arc::clone(b))).collect();
        assets.sort();
        assets
    }

    /// From now on nothing here waits for a file, and [`Self::reader`] reads
    /// what is not known.
    pub fn read_files_later(&mut self) {
        self.home.read_later();
    }

    /// Who reads the files that something here asked for and that nobody read
    /// yet, or with `again` all of them, to see which changed.
    pub fn reader(&self, again: bool) -> Option<Reader> {
        self.home.reader(again)
    }

    /// The documents of the folio, for a copy of the book.
    pub fn documents(&self) -> &Documents {
        self.home.documents()
    }

    /// Takes the documents of the folio as they are now. Without it they are as
    /// the file had them when the book was opened. Says whether formulas have other fields.
    pub fn set_documents(&mut self, documents: Documents) -> bool {
        if !self.home.give(documents) {
            return false;
        }
        self.seen().clear();
        self.write_as_usual();
        self.take_fields()
    }

    /// The document that a cell of a column of files names.
    pub fn document(&self, path: &str) -> Result<Document> {
        self.home.find(path)
    }

    /// The same, for who works elsewhere.
    pub fn papers(&self) -> Papers {
        Papers(self.home.clone())
    }

    /// Whether its file keeps where the answers come from. A `.fsheet` does not.
    pub fn keeps_sources(&self) -> bool {
        !self.home.is_sheet
    }

    /// Gives a column a question, or makes it one to type in, with the values
    /// that it has.
    pub fn set_column_question(
        &mut self,
        id: Id,
        column: u32,
        question: Option<&str>,
    ) -> Result<()> {
        let question = question.map(check_question).transpose()?;
        let there = self.column_at(id, column)?;
        if self.section(id)?.table().is_none() {
            return Err("only the columns of a table have a question".into());
        }
        if question.is_some() && there.typed().is_file() {
            return Err(format!(
                "`{}` holds files, which are typed: put the question in another column",
                there.name
            ));
        }
        self.set_column_formula(id, column, None)?;
        self.change_column(id, column, |column| column.question = question)
    }

    /// The questions of a table, in order.
    pub fn questions(&self, id: Id) -> Vec<Question> {
        let columns = self.section(id).map_or(&[][..], Section::columns);
        let columns = (1u32..).zip(columns);
        columns
            .filter_map(|(number, _)| self.question(id, number))
            .collect()
    }

    pub fn question(&self, id: Id, column: u32) -> Option<Question> {
        let section = self.section(id).ok()?;
        let table = section.table()?;
        let there = table.columns.get((column as usize).checked_sub(1)?)?;
        let text = there.question.clone()?;
        let (reads, unknown) = reads(table, column, &text);
        let problem = if let Some(name) = unknown {
            let names: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
            Some(format!(
                "the question reads `[{name}]`, and there is no such column. There are: {}. Without brackets it is only a word",
                list_of(&names)
            ))
        } else if reads.is_empty() {
            Some(
                "the question reads nothing: name in brackets the columns that it is about, such as `[Description]`"
                    .into(),
            )
        } else {
            self.circle(id, table, column)
                .map(|names| format!("the question needs its own answer: {}", names.join(" → ")))
        };
        let mut after = Vec::new();
        let mut wait = reads.clone();
        let mut seen = wait.clone();
        while let Some(number) = wait.pop() {
            if table.columns[number as usize - 1].question.is_some() {
                after.push(number);
                continue;
            }
            for next in self.needs(id, table, number) {
                if !seen.contains(&next) {
                    seen.push(next);
                    wait.push(next);
                }
            }
        }
        let is_file = |number: &&u32| table.columns[**number as usize - 1].typed().is_file();
        Some(Question {
            id,
            column,
            files: reads.iter().filter(is_file).copied().collect(),
            reads,
            choices: self.choices(id, 2, column),
            problem,
            after,
            key: there.key,
            text,
        })
    }

    /// The question of the column that has this key, wherever it is now.
    pub fn question_with(&self, id: Id, key: u32) -> Option<Question> {
        let mut columns = self.section(id).ok()?.columns().iter();
        let index = columns.position(|column| column.key == key)?;
        self.question(id, index as u32 + 1)
    }

    /// The columns of its table that a question or a formula reads.
    fn needs(&self, id: Id, table: &Table, number: u32) -> Vec<u32> {
        let there = &table.columns[number as usize - 1];
        if let Some(question) = &there.question {
            return reads(table, number, question).0;
        }
        let Some(item) = there.formula else {
            return Vec::new();
        };
        let mut needs = Vec::new();
        for source in self.sources(&self.item(item), id) {
            match source {
                Source::Column(of, key) if of == id => {
                    let index = table.columns.iter().position(|column| column.key == key);
                    needs.extend(index.map(|index| index as u32 + 1));
                }
                Source::Cells(of, cells) if of == id => {
                    needs.extend(cells.column..=cells.last_column);
                }
                _ => {}
            }
        }
        needs
    }

    /// The columns from this one back to itself, if it needs its own answers.
    fn circle(&self, id: Id, table: &Table, column: u32) -> Option<Vec<String>> {
        // How each column was reached.
        let mut from: BTreeMap<u32, u32> = BTreeMap::new();
        let mut wait = vec![column];
        while let Some(number) = wait.pop() {
            for next in self.needs(id, table, number) {
                if next == column {
                    let mut circle = vec![column, number];
                    while let Some(before) = from.get(circle.last()?).copied() {
                        circle.push(before);
                    }
                    circle.reverse();
                    let name = |number: &u32| table.columns[*number as usize - 1].name.clone();
                    return Some(circle.iter().map(name).collect());
                }
                if let std::collections::btree_map::Entry::Vacant(place) = from.entry(next) {
                    place.insert(number);
                    wait.push(next);
                }
            }
        }
        None
    }

    /// How things are with the answer of a record.
    pub fn answered(&self, question: &Question, row: u32) -> Answered<'_> {
        let (id, column) = (question.id, question.column);
        let value = self.value(id, row, column);
        let of_table = self.doc.section(id).map(|section| &section.answers);
        let source = of_table.and_then(|answers| answers.get(&(row, question.key)));
        let with = |state| Answered {
            state,
            source,
            problem: None,
        };
        let Some(answer) = source else {
            return with(match value {
                Input::Empty => State::ToAsk,
                _ => State::ByPerson,
            });
        };
        let is_same = match (&value, answer.not_found) {
            (Input::Empty, not_found) => not_found,
            (_, true) => false,
            (value, false) => {
                let there = self.column_at(id, column);
                there.is_ok_and(|column| is_value(value, &column.typed().read(&answer.value)))
            }
        };
        if !is_same && value == Input::Empty {
            return with(State::ToAsk);
        }
        if !is_same || answer.confirmed {
            return with(State::ByPerson);
        }
        let state = if answer.not_found {
            State::NotFound
        } else {
            State::Answered
        };
        match self.basis(question, row, false) {
            Ok(basis) if basis == answer.basis => with(state),
            Ok(_) => with(State::OutOfDate),
            Err(problem) => {
                // It cannot be read, but it is another one.
                let mut files = question.files.iter();
                let is_other = answer.file.as_ref().is_some_and(|file| {
                    !files.any(|column| self.path_in(id, row, *column).as_ref() == Some(file))
                });
                Answered {
                    problem: Some(problem),
                    ..with(if is_other { State::OutOfDate } else { state })
                }
            }
        }
    }

    /// The path in a cell of a column of files.
    pub fn path_in(&self, id: Id, row: u32, column: u32) -> Option<String> {
        match self.value(id, row, column) {
            Input::Text(path) => Some(path.trim().to_string()).filter(|path| !path.is_empty()),
            _ => None,
        }
    }

    /// Whether a question is to be asked for a record. With `all`, also if it has
    /// an answer, but never if a person gave it.
    pub fn wanted(&self, question: &Question, row: u32, all: bool) -> Wanted {
        if question.problem.is_some() {
            return Wanted::No;
        }
        match self.answered(question, row).state {
            State::ByPerson => return Wanted::No,
            State::Answered | State::NotFound if !all => return Wanted::No,
            _ => {}
        }
        let is_open = |number: &u32| {
            let before = self.question(question.id, *number);
            before.is_some_and(|before| {
                matches!(
                    self.wanted(&before, row, false),
                    Wanted::Now | Wanted::Later
                )
            })
        };
        let waits = question.after.iter().any(is_open);
        if !waits && !self.has_something(question, row) {
            return Wanted::No;
        }
        for column in &question.files {
            let path = self.path_in(question.id, row, *column);
            if let Some(problem) = path.and_then(|path| self.home.problem(&path)) {
                return Wanted::Blocked(problem);
            }
        }
        if let Some(circle) = self.circle_with_document(question, row) {
            return Wanted::Blocked(circle);
        }
        match waits {
            true => Wanted::Later,
            false => Wanted::Now,
        }
    }

    /// The documents of the folio that a question reads for a record, as its
    /// cells name them.
    pub(crate) fn documents_read(&self, question: &Question, row: u32) -> Vec<(String, usize)> {
        let paths = question.files.iter();
        let paths = paths.filter_map(|column| self.path_in(question.id, row, *column));
        paths
            .filter_map(|path| {
                let document = self.home.part(&path)?.ok()?;
                Some((path, document))
            })
            .collect()
    }

    /// The cells that a document of the folio shows.
    pub(crate) fn shown_by(&self, document: usize) -> Vec<(Id, Cells)> {
        let sources = self.home.sources_of_part(document).iter();
        let sources = sources.filter_map(|from| {
            let (id, area) = self.place_of(from).ok()?;
            let (rows, columns) = self.section(id).ok()?.size();
            let whole = Area::Columns {
                first: 1,
                last: columns,
            };
            Some((id, area.unwrap_or(whole).within(rows, columns)?))
        });
        sources.collect()
    }

    /// The cells behind what a document shows. They are kept for the state that
    /// the book is in, since each record can ask for them.
    pub(crate) fn origins_of_document(&self, document: usize) -> Arc<HashSet<(Id, Cells)>> {
        let work_out = || Arc::new(self.origins(self.shown_by(document)));
        let Some(now) = self.settled_state() else {
            return work_out();
        };
        let known = self.seen().at(now).origins.get(&document).cloned();
        known.unwrap_or_else(|| {
            let origins = work_out();
            let mut kept = self.seen();
            kept.at(now).origins.insert(document, Arc::clone(&origins));
            origins
        })
    }

    /// Why an answer cannot come from the document that its record names: that
    /// document shows it, or something that comes from it.
    fn circle_with_document(&self, question: &Question, row: u32) -> Option<String> {
        let mut read = self.documents_read(question, row).into_iter();
        let (name, _) = read.find(|(_, document)| {
            let origins = self.origins_of_document(*document);
            let mut origins = origins.iter();
            origins.any(|(id, cells)| *id == question.id && cells.contains(row, question.column))
        })?;
        Some(format!(
            "`{name}` shows what comes from this answer, so the answer cannot come from it: type it, or take it out of the document"
        ))
    }

    /// Whether a record has something for the question to read: a file, if it
    /// reads files, or any value.
    fn has_something(&self, question: &Question, row: u32) -> bool {
        let needed = match question.files.is_empty() {
            true => &question.reads,
            false => &question.files,
        };
        let mut needed = needed.iter();
        needed.any(|column| self.value(question.id, row, *column) != Input::Empty)
    }

    /// The hash of a question and of what it reads in a record, without the names
    /// of the columns, which can change. The error says which file is missing, or
    /// without `wait` that it is not read yet.
    fn basis(&self, question: &Question, row: u32, wait: bool) -> Result<String> {
        // A name in the text is its place among what is read.
        let mut text = question.text.clone();
        let columns = self.section(question.id)?.columns();
        for (range, name) in in_brackets(&question.text).into_iter().rev() {
            let mut reads = question.reads.iter();
            let place = reads.position(|c| is_name(name, &columns[*c as usize - 1].name));
            if let Some(place) = place {
                text.replace_range(range, &(place + 1).to_string());
            }
        }
        let column = self.column_at(question.id, question.column)?;
        let kind = column.look.kind().word();
        let mut read = Vec::new();
        for column in &question.reads {
            let path = match question.files.contains(column) {
                true => self.path_in(question.id, row, *column),
                false => None,
            };
            read.push(match path {
                Some(path) => json!({ "file": self.home.digest(&path, wait)? }),
                // Without its format, which can change too.
                None => match self.value(question.id, row, *column) {
                    Input::Number(number, _) => Input::Number(number, None).write(),
                    value => value.write(),
                }
                .into(),
            });
        }
        let whole: Value = json!([text, kind, question.choices, read]);
        Ok(sheet_format::hash_of(&whole.to_string()))
    }

    /// The question of a cell, or why nothing can be answered there.
    fn question_at(&self, id: Id, row: u32, column: u32) -> Result<Question> {
        let section = self.section(id)?;
        let question = self.question(id, column).ok_or_else(|| {
            let names = section.columns().iter();
            let names: Vec<&str> = names
                .filter(|column| column.question.is_some())
                .map(|column| column.name.as_str())
                .collect();
            let there = match &names[..] {
                [] => format!("`{}` has no column with a question", section.name),
                names => format!("the columns with a question are {}", list_of(names)),
            };
            format!(
                "{} is not a cell for an answer: {there}",
                self.place_name((id, row, column))
            )
        })?;
        if row < 2 || row > section.size().0 {
            return Err(format!(
                "there is no record in row {row}: the records of `{}` are in rows 2 to {}",
                section.name,
                section.size().0
            ));
        }
        Ok(question)
    }

    /// Puts an answer in a record, with where it comes from. Whether its quote is
    /// in the document is for who can read it to say.
    pub fn put_answer(&mut self, id: Id, row: u32, column: u32, new: NewAnswer) -> Result<()> {
        let question = self.question_at(id, row, column)?;
        if let Some(problem) = &question.problem {
            return Err(problem.clone());
        }
        let place = self.place_name((id, row, column));
        let there = self.answered(&question, row);
        if there.state == State::ByPerson && !new.replace {
            let is_confirmed = there.source.is_some_and(|source| source.confirmed);
            let shown = self.shown_text(id, row, column);
            return Err(match (is_confirmed, shown.is_empty()) {
                (true, true) => {
                    format!("a person confirmed that {place} is not to be found. Leave it so")
                }
                (true, false) => format!("a person confirmed `{shown}` in {place}. Leave it so"),
                (false, _) => format!("a person typed `{shown}` in {place}. Leave it so"),
            } + ", and only if the person asks for another answer add `\"replace\": true`");
        }
        if let Some(circle) = self.circle_with_document(&question, row) {
            return Err(circle);
        }
        let value = match &new.value {
            Some(value) => {
                let choices = question.choices.as_deref();
                self.value_for((id, column), choices, &place, value)?
            }
            None => Input::Empty,
        };
        self.settle_for(&question)?;
        let basis = self.basis(&question, row, true)?;
        let written = self.column_at(id, column)?.typed().write(&value);
        self.set_input(id, row, column, value)?;
        let answer = Answer {
            value: written,
            not_found: new.value.is_none(),
            by: new.by,
            at: time_now(),
            basis,
            quote: new.quote,
            page: new.page,
            file: new.file,
            note: new.note,
            ..Default::default()
        };
        self.answers_mut(id)?.insert((row, question.key), answer);
        Ok(())
    }

    /// A formula that a question reads can need what was changed just now.
    fn settle_for(&mut self, question: &Question) -> Result<()> {
        let columns = self.section(question.id)?.columns();
        let mut reads = question.reads.iter();
        if reads.any(|column| columns[*column as usize - 1].is_calculated()) {
            self.settle();
        }
        Ok(())
    }

    /// Puts an answer that was given in a copy of this workbook, with all that
    /// is known of it. Its record may have moved meanwhile: it is the one that
    /// has what the answer was made from. Says in which row it is. With
    /// `replace` also over what a person typed or confirmed.
    pub fn take_answer(
        &mut self,
        id: Id,
        row: u32,
        column: u32,
        answer: Answer,
        replace: bool,
    ) -> Result<u32> {
        let question = self.question(id, column);
        let question = question.ok_or("the question is not there any more")?;
        self.settle_for(&question)?;
        let records = 2..=self.section(id)?.size().0;
        let is_it = |there: &u32| {
            let basis = self.basis(&question, *there, true);
            basis.is_ok_and(|basis| basis == answer.basis)
                && (replace && *there == row
                    || self.answered(&question, *there).state != State::ByPerson)
        };
        let here = Some(row).filter(|row| records.contains(row));
        let found = here.into_iter().chain(records).find(is_it);
        let row = found.ok_or("what the answer was made from has changed")?;
        let value = match answer.not_found {
            true => Input::Empty,
            false => self.column_at(id, column)?.typed().read(&answer.value),
        };
        self.set_input(id, row, column, value)?;
        self.answers_mut(id)?.insert((row, question.key), answer);
        Ok(row)
    }

    /// Empties the cell of an answer, so that its question is asked again.
    pub fn forget_answer(&mut self, id: Id, row: u32, column: u32) -> Result<()> {
        let question = self.question_at(id, row, column)?;
        self.set_input(id, row, column, Input::Empty)?;
        self.answers_mut(id)?.remove(&(row, question.key));
        Ok(())
    }

    /// An answer as its column has it. It is never a formula.
    pub(crate) fn value_for(
        &self,
        (id, column): (Id, u32),
        choices: Option<&[String]>,
        place: &str,
        text: &str,
    ) -> Result<Input> {
        let text = text.trim();
        let column = self.column_at(id, column)?.typed();
        if text.is_empty() {
            return Err(format!(
                "{place} has no answer in `to`. If what it reads does not say it, write `\"not_found\": true` instead of `to`"
            ));
        }
        if let Some(choices) = choices {
            let choice = choices.iter().find(|choice| is_name(choice, text));
            let choice = choice.ok_or_else(|| {
                format!(
                    "`{text}` is not a choice of {place}. Write one of: {}",
                    list_of(choices)
                )
            })?;
            return Ok(match column.kind() {
                Type::Text => Input::Text(choice.clone()),
                _ => column.read(choice),
            });
        }
        let expected = match column.kind() {
            Type::Text => {
                let lower = text.trim_end_matches('.').to_lowercase();
                if matches!(lower.as_str(), "not found" | "n/a" | "not available") {
                    return Err(format!(
                        "`{text}` is not an answer for {place}: write `\"not_found\": true` instead of `to`"
                    ));
                }
                return Ok(Input::Text(text.into()));
            }
            kind => kind.takes(),
        };
        let value = column.read(text);
        match value {
            Input::Number(..) | Input::Boolean(_) if column.fits(&value) => Ok(value),
            _ => Err(format!(
                "`{text}` does not fit {place}, which takes {expected}. What there is to say about it goes in `note`"
            )),
        }
    }

    /// A person says that what is in a cell is right.
    pub fn confirm(&mut self, id: Id, row: u32, column: u32, by: &str) -> Result<()> {
        let question = self.question_at(id, row, column)?;
        let there = self.answered(&question, row);
        let value = self.value(id, row, column);
        let old = there.source.cloned();
        let answer = match (there.state, old) {
            (State::ToAsk, _) => {
                return Err(format!(
                    "{} has no answer to confirm yet",
                    self.place_name((id, row, column))
                ));
            }
            // What it was made from is still its source.
            (State::Answered | State::OutOfDate | State::NotFound, Some(old)) => old,
            (_, Some(old)) if old.confirmed && self.is_the_one(&question, &value, &old) => {
                return Ok(());
            }
            _ => Answer {
                value: self.column_at(id, column)?.typed().write(&value),
                by: by.into(),
                at: time_now(),
                basis: self.basis(&question, row, true).unwrap_or_default(),
                ..Default::default()
            },
        };
        let answer = Answer {
            confirmed: true,
            ..answer
        };
        self.answers_mut(id)?.insert((row, question.key), answer);
        Ok(())
    }

    fn is_the_one(&self, question: &Question, value: &Input, answer: &Answer) -> bool {
        let column = self.column_at(question.id, question.column);
        column.is_ok_and(|column| is_value(value, &column.typed().read(&answer.value)))
    }

    pub(crate) fn answers_mut(&mut self, id: Id) -> Result<&mut OfTable> {
        let section = self.doc_mut().section_mut(id);
        let section = section.ok_or("the section is not there any more")?;
        Ok(Arc::make_mut(&mut section.answers))
    }

    // With the records ------------------------------------------------------------

    /// The answers of a table go where their records went. `None` if a record
    /// went away.
    pub(crate) fn move_answers(&mut self, id: Id, to: impl Fn(u32) -> Option<u32>) {
        let section = self.doc.section(id);
        if section.is_some_and(|section| section.found.is_some())
            && let Ok(found) = self.found_mut(id)
        {
            found.go(&to);
        }
        let has_some = self.doc.section(id).is_some_and(|s| !s.answers.is_empty());
        if has_some && let Ok(answers) = self.answers_mut(id) {
            let old = std::mem::take(answers);
            answers.extend(
                old.into_iter()
                    .filter_map(|((row, key), answer)| Some(((to(row)?, key), answer))),
            );
        }
    }

    /// Gives a copy of a table the answers of the first one.
    pub(crate) fn copy_answers(&mut self, from: Id, to: Id) {
        let (Some(old), Some(new)) = (self.doc.section(from), self.doc.section(to)) else {
            return;
        };
        let found = old.found.clone();
        if old.answers.is_empty() && found.is_none() {
            return;
        }
        let keys: BTreeMap<u32, u32> = old
            .columns()
            .iter()
            .zip(new.columns())
            .map(|(old, new)| (old.key, new.key))
            .collect();
        let copied = old
            .answers
            .iter()
            .filter_map(|((row, key), answer)| Some(((*row, *keys.get(key)?), answer.clone())));
        let whole = old.answers.get(&WHOLE).map(|a| (WHOLE, a.clone()));
        let copied: OfTable = copied.chain(whole).collect();
        if let Some(section) = self.doc_mut().section_mut(to) {
            (section.answers, section.found) = (Arc::new(copied), found);
        }
    }

    // In the file -------------------------------------------------------------------

    pub(crate) fn write_answers(&self, tab: usize) -> Answers {
        let tab = &self.doc.tabs[tab];
        let mut answers = (*tab.lost_answers).clone();
        let mut of_cells = Vec::new();
        for section in tab.sections().filter(|s| !s.answers.is_empty()) {
            of_cells.extend(section.open_answers().map(|(cell, answer)| OfCell {
                section: section.name.clone(),
                cell,
                answer: answer.clone(),
            }));
        }
        answers.of_cells.retain(|lost| {
            let mut there = of_cells.iter();
            !there.any(|a: &OfCell| (&a.section, a.cell) == (&lost.section, lost.cell))
        });
        answers.of_cells.extend(of_cells);
        for section in tab.sections() {
            if let Some(found) = section.found() {
                answers.found.retain(|lost| lost.section != section.name);
                answers.found.push(Found {
                    section: section.name.clone(),
                    ..found.clone()
                });
            }
        }
        answers.sort();
        answers
    }

    /// Puts the answers of a file in the tables of a tab.
    pub(crate) fn take_answers(&mut self, tab: usize, answers: Answers) {
        let mut lost = Answers {
            others: answers.others,
            ..Default::default()
        };
        let mut of_tables: BTreeMap<Id, OfTable> = BTreeMap::new();
        let there = &self.doc.tabs[tab];
        for of_cell in answers.of_cells {
            let section = there.sections().find(|s| s.name == of_cell.section);
            let Some((row, column)) = of_cell.cell else {
                match section.filter(|section| section.note().is_some()) {
                    Some(section) => {
                        let of_table = of_tables.entry(section.id).or_default();
                        of_table.insert(WHOLE, of_cell.answer);
                    }
                    None => lost.of_cells.push(of_cell),
                }
                continue;
            };
            let key = section.filter(|s| (2..=s.size().0).contains(&row));
            let key = key.and_then(|section| {
                let column = section.columns().get(column as usize - 1)?;
                column.question.as_ref()?;
                Some((section.id, column.key))
            });
            match key {
                Some((id, key)) => {
                    let of_table = of_tables.entry(id).or_default();
                    of_table.insert((row, key), of_cell.answer);
                }
                None => lost.of_cells.push(of_cell),
            }
        }
        let mut searches: BTreeMap<Id, Arc<Found>> = BTreeMap::new();
        for mut found in answers.found {
            let mut sections = there.sections();
            let section = sections.find(|section| section.name == found.section);
            let section = section.filter(|section| {
                let table = section.table();
                table.is_some_and(|table| table.question.is_some())
            });
            let Some(section) = section else {
                lost.found.push(found);
                continue;
            };
            found.section.clear();
            let last = section.size().0;
            let is_there = |row: &FoundRow| row.row.is_none_or(|row| (2..=last).contains(&row));
            found.rows.retain(is_there);
            searches.insert(section.id, Arc::new(found));
        }
        let searched = there.sections().filter(|section| section.table().is_some());
        for id in searched.map(|section| section.id).collect::<Vec<_>>() {
            let found = searches.remove(&id);
            let old = self.doc.section(id).map(|section| &section.found);
            if old != Some(&found)
                && let Some(section) = self.doc_mut().section_mut(id)
            {
                section.found = found;
            }
        }
        let there = &self.doc.tabs[tab];
        let others = there.sections().filter(|s| !s.answers.is_empty());
        for id in others.map(|section| section.id).collect::<Vec<_>>() {
            of_tables.entry(id).or_default();
        }
        for (id, new) in of_tables {
            if let Ok(answers) = self.answers_mut(id) {
                *answers = new;
            }
        }
        if *self.doc.tabs[tab].lost_answers != lost {
            self.doc_mut().tabs[tab].lost_answers = Arc::new(lost);
        }
    }

    // What is said of them -------------------------------------------------------------

    pub(crate) fn check_questions(
        &self,
        section: &Section,
        add: &mut dyn FnMut(Trouble, Option<Cells>, String),
    ) {
        let questions = self.questions(section.id);
        let rows = 2..=section.size().0;
        // Those of the columns that hold files, also if nothing reads them.
        let mut bad = Vec::new();
        for (number, column) in (1u32..).zip(section.columns()) {
            if !column.typed().is_file() {
                continue;
            }
            for row in rows.clone() {
                let found = self.path_in(section.id, row, number);
                if let Some(problem) = found.and_then(|path| self.home.problem(&path)) {
                    bad.push((Cells::cell(row, number), problem));
                }
            }
        }
        some(bad, Trouble::Answers, "more files cannot be read", add);
        let (mut open, mut old, mut bare) = (0, Vec::new(), Vec::new());
        let mut idle = Vec::new();
        let mut circles = Vec::new();
        for question in &questions {
            if let Some(problem) = &question.problem {
                let place = Cells::cell(1, question.column);
                add(Trouble::Question, Some(place), problem.clone());
                continue;
            }
            for row in rows.clone() {
                let there = self.answered(question, row);
                let cell = Cells::cell(row, question.column);
                if there.state != State::ByPerson
                    && let Some(circle) = self.circle_with_document(question, row)
                {
                    circles.push((cell, circle));
                    continue;
                }
                match there.state {
                    State::ToAsk => {
                        open += usize::from(self.wanted(question, row, false) != Wanted::No);
                    }
                    State::OutOfDate => match self.has_something(question, row) {
                        true => old.push(cell),
                        false => idle.push(cell),
                    },
                    State::NotFound => {}
                    State::Answered | State::ByPerson => {
                        let source = there.source;
                        let is_shown = source.is_some_and(|source| {
                            source.confirmed
                                || source.quote.is_some() && there.state == State::Answered
                        });
                        if !question.files.is_empty() && !is_shown {
                            bare.push(cell);
                        }
                    }
                }
            }
        }
        some(
            circles,
            Trouble::Question,
            "more answers come from themselves",
            add,
        );
        let cells = |cells: &[Cells]| {
            let names: Vec<String> = cells.iter().take(NAMED).map(Cells::to_string).collect();
            match cells.len().saturating_sub(NAMED) {
                0 => names.join(", "),
                more => format!("{} and {more} more", names.join(", ")),
            }
        };
        let count = |count: usize| match count {
            1 => "1 answer".into(),
            count => format!("{count} answers"),
        };
        if !old.is_empty() {
            let message = format!(
                "{} out of date, because the question or what it read has changed: {}. `ask` gives them again",
                count(old.len()),
                cells(&old)
            );
            add(Trouble::Answers, None, message);
        }
        if !idle.is_empty() {
            let message = format!(
                "{} left from before, because what they read is empty now: {}. Fill that in, or delete these cells",
                count(idle.len()),
                cells(&idle)
            );
            add(Trouble::Answers, None, message);
        }
        if open > 0 {
            let message = format!("{} still to give; `ask` has the questions", count(open));
            add(Trouble::Answers, None, message);
        }
        if !bare.is_empty() {
            let message = if self.keeps_sources() {
                format!(
                    "{} without words of a document that show it: {}. A person should look at them, and `confirm` keeps those that are right",
                    count(bare.len()),
                    cells(&bare)
                )
            } else {
                "where the answers come from is kept only in a `.folio` file, and this is a `.fsheet`"
                    .into()
            };
            add(Trouble::Answers, None, message);
        }
    }
}

/// The columns that a question reads, and the first name that is none.
fn reads<'a>(table: &Table, column: u32, question: &'a str) -> (Vec<u32>, Option<&'a str>) {
    let names = in_brackets(question);
    if names.is_empty() {
        let is_typed = |column: &Column| !column.is_calculated() && column.question.is_none();
        let before = (1..column).zip(&table.columns);
        let before = before.filter(|(_, column)| is_typed(column));
        return (before.map(|(number, _)| number).collect(), None);
    }
    let mut reads = Vec::new();
    let mut unknown = None;
    for (_, name) in names {
        let mut columns = table.columns.iter();
        match columns.position(|column| is_name(&column.name, name)) {
            Some(index) if reads.contains(&(index as u32 + 1)) => {}
            Some(index) => reads.push(index as u32 + 1),
            None => unknown = unknown.or(Some(name)),
        }
    }
    (reads, unknown)
}

/// Adds the first of some findings, and how many `more` there are.
fn some(
    found: Vec<(Cells, String)>,
    trouble: Trouble,
    more: &str,
    add: &mut dyn FnMut(Trouble, Option<Cells>, String),
) {
    let left = found.len().saturating_sub(NAMED);
    for (cells, problem) in found.into_iter().take(NAMED) {
        add(trouble, Some(cells), problem);
    }
    if left > 0 {
        add(trouble, None, format!("{left} {more}"));
    }
}

/// Whether two values are the same, whatever their formats.
pub(crate) fn is_value(a: &Input, b: &Input) -> bool {
    match (a, b) {
        (Input::Number(a, _), Input::Number(b, _)) => a == b,
        (a, b) => a == b,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use folio_format::Fields;
    use sheet_format::{DocumentText, Package};

    use super::*;
    use crate::tests::book;

    const TABLE: &str = "::: table Deals\n\
        Title\n\
        Paper {file}\n\
        Price {number} ? What is the price in [Paper]?\n\
        Risk {choice=\"Low, High\"} ? How risky is [Title] at [Double]?\n\
        Double = Price*2\n\
        Kind ? Which kind is it?\n\n\
        | Lease | a.txt\n\
        | Loan | b.txt\n\
        | Sale | |\n:::\n";

    fn saying(value: &str) -> NewAnswer {
        NewAnswer {
            value: Some(value.into()),
            by: "Haiku".into(),
            ..Default::default()
        }
    }

    fn states(book: &Book, column: u32) -> Vec<State> {
        let id = book.doc().sections().next().unwrap().id;
        let question = book.question(id, column).unwrap();
        let rows = 2..=book.section(id).unwrap().size().0;
        rows.map(|row| book.answered(&question, row).state)
            .collect()
    }

    #[test]
    fn an_answer_is_as_good_as_what_it_read() {
        use State::*;
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| fs::write(folder.path().join(name), text).unwrap();
        write("a.txt", "The price is 4000.");
        write("b.txt", "The price is 70.");
        let path = folder.path().join("Deals.folio");
        let mut package = Package::default();
        package.tabs.push(sheet_format::TabFile {
            file: "Deals.fsheet".into(),
            name: "Deals".into(),
            text: TABLE.into(),
            ..Default::default()
        });
        package.save_as(&path, true, Default::default()).unwrap();
        let mut book = Book::open_package(&package);
        let id = book.doc().sections().next().unwrap().id;
        // Without names it reads what is typed before it.
        assert_eq!(book.question(id, 6).unwrap().reads, [1, 2]);
        assert_eq!(states(&book, 3), [ToAsk; 3]);
        let price = book.question(id, 3).unwrap();
        let risk = book.question(id, 4).unwrap();
        assert_eq!(book.wanted(&price, 2, false), Wanted::Now);
        assert_eq!(book.wanted(&price, 4, false), Wanted::No);
        // It reads what is calculated from the price.
        assert_eq!(book.wanted(&risk, 2, false), Wanted::Later);
        assert_eq!(book.wanted(&risk, 4, false), Wanted::Now);

        for (text, say) in [
            ("", "not_found"),
            ("about 4000", "a number alone"),
            ("=1+1", "a number alone"),
        ] {
            let error = book
                .change("Edit", |book| book.put_answer(id, 2, 3, saying(text)))
                .unwrap_err();
            assert!(error.contains(say), "{error}");
        }
        let error = book
            .change("Edit", |book| book.put_answer(id, 2, 4, saying("Medium")))
            .unwrap_err();
        assert!(error.contains("Low, High"), "{error}");
        let error = book
            .change("Edit", |book| book.put_answer(id, 2, 1, saying("x")))
            .unwrap_err();
        assert!(error.contains("Price, Risk, Kind"), "{error}");
        let error = book
            .change("Edit", |book| book.put_answer(id, 6, 3, saying("1")))
            .unwrap_err();
        assert!(error.contains("rows 2 to 4"), "{error}");

        book.change("Edit", |book| book.put_answer(id, 2, 3, saying("4000")))
            .unwrap();
        book.change("Edit", |book| {
            book.put_answer(id, 3, 3, NewAnswer::default())
        })
        .unwrap();
        book.change("Edit", |book| book.put_answer(id, 2, 4, saying("low")))
            .unwrap();
        // It stays a text, whatever it looks like.
        book.change("Edit", |book| book.put_answer(id, 2, 6, saying("=1+1")))
            .unwrap();
        assert_eq!(book.value(id, 2, 6), Input::Text("=1+1".into()));
        assert_eq!(book.value(id, 2, 4), Input::Text("Low".into()));
        assert_eq!(states(&book, 3), [Answered, NotFound, ToAsk]);

        // Another name changes nothing, and another value does.
        book.change("Edit", |book| {
            book.rename_column(id, 5, "Twice [the] price")
        })
        .unwrap_err();
        book.change("Edit", |book| book.rename_column(id, 5, "Twice"))
            .unwrap();
        let text = book.text(0).unwrap();
        assert!(text.contains("[Title] at [Twice]?"), "{text}");
        assert_eq!(states(&book, 4)[0], Answered);
        book.change("Edit", |book| {
            book.set_input(id, 2, 3, Input::Number(5000.0, None))
        })
        .unwrap();
        assert_eq!(states(&book, 3)[0], ByPerson);
        assert_eq!(states(&book, 4)[0], OutOfDate);
        let error = book
            .change("Edit", |book| book.put_answer(id, 2, 3, saying("4000")))
            .unwrap_err();
        assert!(error.contains("a person typed `5000`"), "{error}");
        let replace = NewAnswer {
            replace: true,
            ..saying("4000")
        };
        book.change("Edit", |book| book.put_answer(id, 2, 3, replace))
            .unwrap();
        assert_eq!(states(&book, 4)[0], Answered);

        // What a copy was told is put where its record is, and only if that is
        // the same as it was.
        let tabs = book.files().unwrap();
        let mut copy = Book::open(&tabs);
        copy.set_home_of(Some(&path), &Package::default());
        copy.change("Edit", |copy| {
            copy.forget_answer(id, 2, 3)?;
            copy.forget_answer(id, 3, 3)
        })
        .unwrap();
        assert_eq!(states(&copy, 3), [ToAsk; 3]);
        copy.change("Edit", |copy| copy.put_answer(id, 3, 3, saying("70")))
            .unwrap();
        let price = copy.question(id, 3).unwrap();
        let given = copy.answered(&price, 3).source.unwrap().clone();
        let state = book.state();
        let mut take = |given: &Answer, row| {
            let put = |book: &mut Book| book.take_answer(id, row, 3, given.clone(), false);
            book.change("Edit", put)
        };
        assert_eq!(take(&given, 2), Ok(3));
        let other = Answer {
            basis: "other".into(),
            ..given
        };
        assert!(take(&other, 3).unwrap_err().contains("has changed"));
        assert_eq!(states(&book, 3), [Answered, Answered, ToAsk]);
        assert_eq!(book.value(id, 3, 3), Input::Number(70.0, None));
        book.undo().unwrap();
        assert_eq!(book.state(), state);

        // They go with their records, and into the file.
        let all = Cells {
            row: 2,
            column: 1,
            last_row: 4,
            last_column: 6,
        };
        book.change("Edit", |book| book.sort(id, all, &[(1, true)]))
            .unwrap();
        assert_eq!(states(&book, 3), [ToAsk, NotFound, Answered]);
        package.tabs = book.files().unwrap();
        package.save(Default::default()).unwrap();
        let mut again = Book::open_package(&Package::open(&path).unwrap());
        assert_eq!(states(&again, 3), [ToAsk, NotFound, Answered]);
        assert_eq!(states(&again, 4), states(&book, 4));

        // Another text in the file, and a file that is not there.
        write("a.txt", "The price is 4100.");
        fs::remove_file(folder.path().join("b.txt")).unwrap();
        assert_eq!(states(&again, 3), [ToAsk, NotFound, OutOfDate]);
        let said: Vec<_> = again.findings().into_iter().collect();
        assert!(said.iter().all(|finding| !finding.trouble.is_wrong()));
        let has = |text: &str| said.iter().any(|finding| finding.message.contains(text));
        assert!(has("`b.txt` is not there"), "{said:#?}");
        let missing = again.wanted(&price, 3, true);
        assert!(matches!(missing, Wanted::Blocked(_)), "{missing:?}");
        assert!(
            has("1 answer out of date") || has("answers out of date"),
            "{said:#?}"
        );
        assert!(has("still to give"), "{said:#?}");
        again
            .change("Edit", |book| book.set_input(id, 4, 2, Input::Empty))
            .unwrap();
        let left = again.findings();
        let mut left = left.iter().map(|finding| finding.message.as_str());
        assert!(left.any(|text| text.contains("what they read is empty now: C4")));
        again.undo().unwrap();
        // A person has the last word.
        let id = again.doc().sections().next().unwrap().id;
        again
            .change("Edit", |book| book.confirm(id, 4, 3, "Jo"))
            .unwrap();
        assert_eq!(states(&again, 3)[2], ByPerson);
        let error = again
            .change("Edit", |book| book.put_answer(id, 4, 3, saying("1")))
            .unwrap_err();
        assert!(error.contains("a person confirmed `4000`"), "{error}");
        again.undo().unwrap();
        assert_eq!(states(&again, 3)[2], OutOfDate);
    }

    #[test]
    fn a_question_that_cannot_be_asked_says_why() {
        let book = book(
            "::: table T\n\
             A\n\
             B ? What of [Nothing]?\n\
             C = D&\"x\"\n\
             D ? What of [ c ] and [A]?\n\
             E ? What of [E]?\n\
             F ? What of [A] and [D] and [F2]?\n\n\
             | 1\n:::\n\
             ::: table U\nA ? What?\nB\n\n|\n:::\n",
        );
        let found = book.findings();
        let found: Vec<_> = found
            .iter()
            .filter(|f| f.trouble == Trouble::Question)
            .map(|f| (f.name.as_str(), f.message.as_str()))
            .collect();
        let unknown = "and there is no such column. There are: A, B, C, D, E, F. Without brackets it is only a word";
        assert_eq!(found.len(), 5, "{found:#?}");
        assert_eq!(
            found[0].1,
            format!("the question reads `[Nothing]`, {unknown}")
        );
        assert_eq!(found[1].1, "the question needs its own answer: D → C → D");
        assert_eq!(found[2].1, "the question needs its own answer: E → E");
        assert_eq!(found[3].1, format!("the question reads `[F2]`, {unknown}"));
        assert!(found[4].1.starts_with("the question reads nothing"));
    }

    #[test]
    fn a_document_of_the_folio_is_read_as_it_prints() {
        use State::*;
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("Lease.fdoc"), "Another one.").unwrap();
        fs::write(folder.path().join("b.txt"), "The price is 70.").unwrap();
        let text = TABLE
            .replace("a.txt", "lease.FDOC")
            .replace("Sale | |", "Sale | Agreement");
        let mut book = book(&text);
        book.set_home_of(
            Some(&folder.path().join("Deals.folio")),
            &Package::default(),
        );
        let id = book.doc().sections().next().unwrap().id;
        let price = book.question(id, 3).unwrap();
        let read = |book: &Book, path: &str| match book.document(path).unwrap() {
            Document::Part(file, text) => format!("{file}: {text}"),
            other => panic!("{other:?}"),
        };
        assert!(matches!(book.document("Lease.fdoc"), Ok(Document::File(_))));
        assert!(book.document("Agreement").is_err());

        let document = |file: &str, name: &str, text: &str| DocumentText {
            file: file.into(),
            name: name.into(),
            text: text.into(),
        };
        let folio = |lease: &str, fields: &str| Documents {
            lists: Default::default(),
            list: vec![
                document("Agreement.fdoc", "Agreement", "#. One\n   #. **Two**\n"),
                document("Lease.fdoc", "Lease", lease),
                document("a.fdoc", "Schedule", ""),
                document("b.fdoc", "schedule", ""),
            ],
            fields: Fields::from_json(fields.as_bytes()).unwrap(),
        };
        let fields = r#"{"price":"4000","other":"1"}"#;
        let lease = "#. The price\n   #. It is\n      #. {{price}}.\n";
        book.set_documents(folio(lease, fields));
        assert_eq!(
            read(&book, "lease.fdoc"),
            "Lease.fdoc: 2. The price\n2.1 It is\n2.1(a) 4000.\n"
        );
        assert_eq!(
            read(&book, "agreement"),
            "Agreement.fdoc: 1. One\n1.1 Two\n"
        );
        let error = book.document("Schedule").unwrap_err();
        assert!(error.contains("`a.fdoc` or `b.fdoc`"), "{error}");

        // What it prints counts, and nothing else.
        book.change("Edit", |book| book.put_answer(id, 2, 3, saying("4000")))
            .unwrap();
        assert_eq!(states(&book, 3)[0], Answered);
        book.set_documents(folio(lease, r#"{"price":"4000","other":"2"}"#));
        assert_eq!(states(&book, 3)[0], Answered);
        book.set_home(&Package::default());
        assert_eq!(states(&book, 3)[0], Answered);
        book.set_documents(folio(lease, r#"{"price":"4100","other":"2"}"#));
        assert_eq!(states(&book, 3)[0], OutOfDate);
        assert_eq!(book.wanted(&price, 2, false), Wanted::Now);

        // A document cannot be the source of what it shows, also through
        // formulas and other documents, but another record can.
        let mut circle = |lease: &str, fields: &str| {
            book.set_documents(folio(lease, fields));
            let findings = book.findings().into_iter();
            let wrong = findings.filter(|f| f.trouble == Trouble::Question);
            let names: Vec<String> = wrong.map(|finding| finding.name).collect();
            let blocks = matches!(book.wanted(&price, 2, true), Wanted::Blocked(_));
            assert_eq!(blocks, names.contains(&"Deals!C2".to_owned()));
            names
        };
        let of = |from: &str| {
            format!(
                r#"{{"price":{{"type":"number","from":"{from}"}},"half":{{"type":"number","formula":"price/2"}}}}"#
            )
        };
        assert_eq!(circle(lease, &of("Deals!C2")), ["Deals!C2"]);
        assert_eq!(circle("{{= half}}", &of("Deals!E2")), ["Deals!C2"]);
        assert_eq!(circle(lease, &of("Deals!E3")), Vec::<String>::new());
        assert_eq!(circle("Nothing", &of("Deals!C2")), Vec::<String>::new());
        assert_eq!(circle("| a {from=\"Deals[Double]\"} |", "{}"), ["Deals!C2"]);
        let error = book
            .change("Edit", |book| book.put_answer(id, 2, 3, saying("1")))
            .unwrap_err();
        assert!(error.contains("`lease.FDOC` shows"), "{error}");
        // What a person typed comes from nowhere.
        book.change("Edit", |book| {
            book.set_input(id, 2, 3, Input::Number(5.0, None))
        })
        .unwrap();
        assert_eq!(states(&book, 3)[0], ByPerson);
        let findings = book.findings();
        assert!(findings.iter().all(|f| f.trouble != Trouble::Question));

        // Each of two documents shows what comes from the other one.
        let mut both = folio(
            "{{b}}",
            r#"{"a":{"type":"number","from":"Deals!C3"},"b":{"type":"number","from":"Deals!C4"}}"#,
        );
        both.list[0].text = "{{a}}".into();
        book.set_documents(both);
        book.change("Edit", |book| {
            book.set_input(id, 3, 2, Input::Text("Lease.fdoc".into()))
        })
        .unwrap();
        let findings = book.findings().into_iter();
        let wrong = findings.filter(|f| f.trouble == Trouble::Question);
        let names: Vec<String> = wrong.map(|finding| finding.name).collect();
        assert_eq!(names, ["Deals!C3", "Deals!C4"]);
    }
}
