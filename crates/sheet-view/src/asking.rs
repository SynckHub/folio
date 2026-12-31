//! Has the questions of tables answered by the assistant, and the texts of reports
//! written, in the background. A run goes in batches of some records, or of one
//! text. Each batch is a new request with a copy
//! of the book, so what the program has to keep in mind does not grow, and its
//! answers come into the open book as one step.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{prelude::*, *};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sheet_core::{Book, Id, Papers, Question, State, Wanted};
use sheet_format::{Answer, Cells, Documents, OfCell, TabFile, hash_of};
use shell::agent::{Action, Assistant, Assistants, Choice, Event, Provider, Served, ask, ready};

mod finding;

use finding::Search;
pub(crate) use finding::{Finds, Made, PART, Progress};

use crate::{
    Look,
    agent::{Request, add_line, answerer, copy_failed, new_lines, write_copy},
    book_view::{BookEvent, BookView},
    l10n::tr,
};

const GUIDE: &str = include_str!("asking_guide.txt");
const WRITING_GUIDE: &str = include_str!("writing_guide.txt");
/// It answers from what the questions read, and not from the web.
const SERVED: Served = Served {
    names: &["ask", "read", "find", "edit"],
    purpose: "You answer the questions of a table about its records, each from what it reads.",
    web: false,
    action: Action::of_tool,
};
/// The same for the text of a report.
const WRITING: Served = Served {
    names: &["ask", "show", "query", "edit"],
    purpose: "You write the text of a report, from what the sections of the sheets show.",
    web: false,
    action: Action::of_tool,
};
/// The answers of a batch in its folder, one on each line.
const ANSWERS: &str = "answers.jsonl";

/// The most records in a batch: of those that read documents, and of others.
const RECORDS: (usize, usize) = (10, 20);
/// The most text that the documents of a batch have, in bytes. A longer one
/// goes alone.
const TEXT: usize = 150_000;
/// Requests at the same time. Each has its own process and its own folder.
/// Those of Codex would write the one file with its sign-in at the same time.
const AT_ONCE: (usize, usize) = (3, 1);
/// A question without an answer is asked so often.
const TRIES: u8 = 2;
/// So many requests in a row that give nothing end a run.
const FAILURES: usize = 3;

/// A cell for an answer: its table, its row and the key of its column.
pub(crate) type Place = (Id, u32, u32);

/// The row and the column of the text of a report, which has no cells.
const WHOLE: (u32, u32) = (0, 0);

/// The place of the text of a report.
pub(crate) fn whole(id: Id) -> Place {
    (id, WHOLE.0, WHOLE.1)
}

// What is asked ---------------------------------------------------------------

/// Where questions are asked.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Scope {
    Cells(Id, Vec<Cells>),
    Column(Id, u32),
    /// A table, or a report with a text.
    Table(Id),
    Book,
    /// The records of a table, in the documents that its question names.
    Records(Id, Made),
}

/// Which of the questions there are asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Which {
    /// Those without an answer, or with one that is out of date.
    #[default]
    Open,
    /// Also those that are answered, but not by a person.
    Answered,
    /// All of them, which one asks for only a single cell or text.
    All,
}

/// The questions that are asked somewhere, by record.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    /// The keys of the columns, by table and row.
    pub records: BTreeMap<(Id, u32), Vec<u32>>,
    /// Why some cannot be asked.
    pub blocked: Vec<(Place, String)>,
    pub documents: BTreeSet<String>,
}

impl Asked {
    pub fn count(&self) -> usize {
        self.records.values().map(Vec::len).sum()
    }
}

/// What is to be asked in some cells of the open book.
pub(crate) fn asked(book: &Book, scope: &Scope, which: Which) -> Asked {
    let mut asked = Asked::default();
    add(book, scope, which, &mut asked);
    asked
}

fn add(book: &Book, scope: &Scope, which: Which, asked: &mut Asked) {
    let tables: Vec<Id> = match scope {
        Scope::Cells(id, _) | Scope::Column(id, _) | Scope::Table(id) => vec![*id],
        Scope::Book => book.doc().sections().map(|section| section.id).collect(),
        Scope::Records(..) => return,
    };
    for id in tables {
        if book.section(id).is_ok_and(|s| s.note().is_some()) {
            add_note(book, id, which, asked);
            continue;
        }
        let questions = book.questions(id);
        let rows = book.section(id).map_or(0, |section| section.size().0);
        let is_there = |row: u32, column: u32| match scope {
            Scope::Cells(_, cells) => cells.iter().any(|cells| cells.contains(row, column)),
            Scope::Column(_, of) => *of == column,
            Scope::Table(_) | Scope::Book | Scope::Records(..) => true,
        };
        for row in 2..=rows {
            let mut keys: Vec<u32> = Vec::new();
            for question in questions.iter().filter(|q| is_there(row, q.column)) {
                add_question(book, &questions, question, row, which, &mut keys, asked);
            }
            if keys.is_empty() {
                continue;
            }
            for question in questions.iter().filter(|q| keys.contains(&q.key)) {
                let paths = question.files.iter();
                asked
                    .documents
                    .extend(paths.filter_map(|column| book.path_in(id, row, *column)));
            }
            let there = asked.records.entry((id, row)).or_default();
            keys.retain(|key| !there.contains(key));
            there.extend(keys);
        }
    }
}

/// Adds the text of a report, and all that it waits for.
fn add_note(book: &Book, id: Id, which: Which, asked: &mut Asked) {
    let place = (id, WHOLE.0);
    if asked.records.contains_key(&place) {
        return;
    }
    match book.wanted_note(id, which > Which::Open) {
        Wanted::No if which == Which::All => {
            let noted = book.noted(id);
            if noted.is_none_or(|noted| noted.problem.is_some() || noted.state == State::ToAsk) {
                return;
            }
        }
        Wanted::No => return,
        Wanted::Blocked(why) => {
            if !asked.blocked.iter().any(|(there, _)| *there == whole(id)) {
                asked.blocked.push((whole(id), why));
            }
            return;
        }
        Wanted::Now | Wanted::Later => {}
    }
    asked.records.insert(place, vec![WHOLE.1]);
    for before in book.before_note(id) {
        add(book, &Scope::Table(before), Which::Open, asked);
    }
}

/// Adds a question of a record, and those that it waits for.
fn add_question(
    book: &Book,
    all: &[Question],
    question: &Question,
    row: u32,
    which: Which,
    keys: &mut Vec<u32>,
    asked: &mut Asked,
) {
    if keys.contains(&question.key) {
        return;
    }
    match book.wanted(question, row, which > Which::Open) {
        Wanted::No if which == Which::All && question.problem.is_none() => {
            if book.answered(question, row).state != State::ToAsk {
                keys.push(question.key);
            }
        }
        Wanted::No => {}
        Wanted::Blocked(why) => {
            let place = (question.id, row, question.key);
            if !asked.blocked.iter().any(|(there, _)| *there == place) {
                asked.blocked.push((place, why));
            }
        }
        Wanted::Now => keys.push(question.key),
        Wanted::Later => {
            for before in all.iter().filter(|q| question.after.contains(&q.column)) {
                add_question(book, all, before, row, Which::Open, keys, asked);
            }
            keys.push(question.key);
        }
    }
}

// The request ------------------------------------------------------------------

/// The questions of one request, for the tools that serve it.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Batch {
    /// The name of the table, or of the report.
    pub table: String,
    /// The cells to answer, by row and column. The text of a report has 0 and 0.
    pub cells: BTreeSet<(u32, u32)>,
    /// It is not about cells, but about the records of the table.
    pub finds: Option<Finds>,
}

/// The sheets of a copy, in which the cells of a batch have no answer yet.
pub(crate) fn prepared(tabs: Vec<TabFile>, batch: &Batch) -> Result<Vec<TabFile>, String> {
    if batch.finds.is_some() {
        return Ok(tabs);
    }
    let mut book = Book::open(&tabs);
    let id = batch.table(&book)?;
    book.change("Ask", |book| {
        let cells = batch.cells.iter();
        cells
            .copied()
            .try_for_each(|(row, column)| match (row, column) {
                WHOLE => book.forget_note(id),
                _ => book.forget_answer(id, row, column),
            })
    })?;
    book.files()
}

impl Batch {
    fn table(&self, book: &Book) -> Result<Id, String> {
        let table = book.doc().named(&self.table).map(|section| section.id);
        table.ok_or_else(|| format!("there is no table `{}`", self.table))
    }

    fn is_text(&self) -> bool {
        self.cells.contains(&WHOLE)
    }

    /// Runs a tool. Only the cells of the batch can be answered, and nothing
    /// else can be changed, whatever a document says.
    pub fn call(
        &self,
        folder: &Path,
        book: &mut Book,
        name: &str,
        arguments: &Value,
    ) -> Result<String, String> {
        // Only the documents of these records are worth reading.
        book.read_files_later();
        let id = self.table(book)?;
        if let Some(finds) = &self.finds {
            return finds.call(folder, book, id, name, arguments);
        }
        match name {
            "ask" => sheet_tools::ask_for(book, id, &self.cells),
            "read" | "find" if !self.is_text() => sheet_tools::call(book, name, arguments),
            "show" | "query" if self.is_text() => sheet_tools::call(book, name, arguments),
            "edit" => {
                let changes = sheet_tools::changes_of(arguments)?;
                let mut cells = Vec::new();
                for change in &changes {
                    let (of, row, column) = sheet_tools::answered_cell(book, change)?;
                    if of != id || !self.cells.contains(&(row, column)) {
                        let place = change["answer"].as_str().unwrap_or_default();
                        return Err(format!(
                            "{place} is not asked: answer only what `ask` gives"
                        ));
                    }
                    cells.push((row, column));
                }
                let said = sheet_tools::call(book, name, arguments)?;
                for (row, column) in cells {
                    if (row, column) == WHOLE {
                        let noted = book.noted(id);
                        let source = noted.and_then(|noted| Some((noted.text, noted.source?)));
                        let (text, source) = source.ok_or("the text was not taken")?;
                        let line = OfCell {
                            section: self.table.clone(),
                            cell: None,
                            // The text itself goes to the open book with it.
                            answer: Answer {
                                value: text.into(),
                                ..source.clone()
                            },
                        };
                        add_line(folder, ANSWERS, &line).map_err(|error| error.to_string())?;
                        continue;
                    }
                    let question = book.question(id, column);
                    let source = question
                        .as_ref()
                        .and_then(|question| book.answered(question, row).source);
                    if let Some(answer) = source {
                        let line = OfCell {
                            section: self.table.clone(),
                            cell: Some((row, column)),
                            answer: answer.clone(),
                        };
                        add_line(folder, ANSWERS, &line).map_err(|error| error.to_string())?;
                    }
                }
                Ok(said)
            }
            _ => Err("answer the questions: `ask` gives them, and `edit` takes the answers".into()),
        }
    }
}

// The run ---------------------------------------------------------------------

/// A record that waits for its answers, or a report for its text.
#[derive(Clone, Debug)]
struct Record {
    id: Id,
    row: u32,
    /// The columns, by their keys.
    keys: Vec<u32>,
    tries: u8,
    /// Its last request failed, so the next is only about it.
    alone: bool,
}

impl Record {
    fn is_text(&self) -> bool {
        self.row == WHOLE.0
    }

    /// Whether it is a part of the documents for the records of a table.
    fn is_part(&self) -> bool {
        self.row == finding::PART
    }
}

/// A request at work.
struct AtWork {
    number: usize,
    records: Vec<Record>,
    /// The columns of the copy with their keys.
    columns: Vec<(u32, u32)>,
    left: BTreeSet<Place>,
    /// Answers that came before those of an earlier batch were all here.
    held: Vec<OfCell>,
    outcome: Option<Result<(), String>>,
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Over {
    Done,
    Stopped,
    Failed(SharedString),
}

/// What a run did, and what it is doing.
#[derive(Default)]
pub(crate) struct Run {
    pub total: usize,
    pub answered: usize,
    pub not_found: Vec<Place>,
    pub failed: Vec<(Place, String)>,
    /// `None` while it goes on.
    pub over: Option<Over>,
    /// What waits (`false`) or is with the assistant (`true`).
    pub turns: HashMap<Place, bool>,
    /// All that was asked for in this run.
    pub asked_for: Vec<(Scope, Which)>,
    /// What of it nobody looked at yet.
    scopes: Vec<(Scope, Which)>,
    waiting: VecDeque<Record>,
    at_work: Vec<AtWork>,
    count: usize,
    failures: usize,
    /// What is found in documents.
    pub searches: Vec<Search>,
    /// Also over what a person typed.
    replace: BTreeSet<Place>,
    /// The batch that was put in the book last, and the state that it left.
    step: Option<(usize, u64)>,
    task: Option<Task<()>>,
}

impl Run {
    pub fn is_going(&self) -> bool {
        self.over.is_none()
    }

    pub fn done(&self) -> usize {
        self.answered + self.not_found.len() + self.failed.len()
    }

    /// It waits for the files to be read, and nobody knows yet how many.
    pub fn is_preparing(&self) -> bool {
        self.is_going() && self.total == 0 && self.searches.is_empty()
    }

    fn fail(&mut self, place: Place, why: &str) {
        self.turns.remove(&place);
        self.failed.push((place, why.to_string()));
    }

    /// Whether nothing is left that nobody looked at.
    fn has_nothing_more(&self) -> bool {
        self.scopes.is_empty() && !self.searches.iter().any(Search::is_to_read)
    }

    /// A question that nobody has to answer any more.
    fn drop_one(&mut self, place: Place) {
        self.turns.remove(&place);
        self.total = self.total.saturating_sub(1);
    }

    /// Texts wait behind the records, since they can read them.
    fn queue(&mut self, record: Record) {
        let texts = self.waiting.iter().position(Record::is_text);
        let place = texts.filter(|_| !record.is_text());
        self.waiting
            .insert(place.unwrap_or(self.waiting.len()), record);
    }

    /// Records of one table that can go in the next batch.
    fn next(&self) -> Vec<Record> {
        let Some(first) = self.waiting.front() else {
            return Vec::new();
        };
        let most = if first.alone || first.is_text() || first.is_part() {
            1
        } else {
            RECORDS.1
        };
        let same = |record: &&Record| record.id == first.id && !record.alone && !record.is_part();
        let more = self.waiting.iter().skip(1).take_while(same);
        std::iter::once(first)
            .chain(more)
            .take(most)
            .cloned()
            .collect()
    }
}

/// What a batch has to have before it can begin.
struct Copy {
    number: usize,
    tabs: Vec<TabFile>,
    assets: Vec<(String, std::sync::Arc<[u8]>)>,
    documents: Documents,
    request: Request,
}

/// The documents of some records, with the most of them that go in a batch.
struct Reading {
    papers: Papers,
    of_records: Vec<Vec<String>>,
}

impl Reading {
    /// How many of the records go together. Reads their documents.
    fn fitting(&self) -> usize {
        let mut seen = BTreeSet::new();
        let (mut size, mut count) = (0, 0);
        for paths in &self.of_records {
            for path in paths {
                if seen.insert(path) {
                    size += sheet_tools::length(&self.papers, path).unwrap_or(0);
                }
            }
            let most = if seen.is_empty() {
                RECORDS.1
            } else {
                RECORDS.0
            };
            if count > 0 && (size > TEXT || count == most) {
                break;
            }
            count += 1;
        }
        count
    }
}

impl BookView {
    /// Has questions answered. If some are being answered now, these are added.
    pub(crate) fn ask_questions(
        &mut self,
        scope: Scope,
        which: Which,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.commit(window, cx) {
            return;
        }
        if !self.book.keeps_sources() {
            self.notice = Some(tr("answers-need-folio"));
            cx.notify();
            return;
        }
        let preferences = &cx.global::<Look>().assistants;
        if cx.global::<Assistants>().used(preferences).is_none() {
            cx.emit(BookEvent::SetUpAssistant);
            return;
        }
        Assistants::look_for::<Look>(false, false, cx);
        let is_one = matches!(&scope, Scope::Cells(_, cells)
            if matches!(&cells[..], [cells] if cells.is_single()));
        if !is_one {
            cx.emit(BookEvent::ShowAnswers);
        }
        match &mut self.asking {
            Some(run) if run.is_going() => {
                run.asked_for.push((scope.clone(), which));
                run.scopes.push((scope, which));
            }
            _ => {
                let task = cx.spawn_in(window, async move |view, cx| go(view, cx).await);
                self.asking = Some(Run {
                    asked_for: vec![(scope.clone(), which)],
                    scopes: vec![(scope, which)],
                    task: Some(task),
                    ..Run::default()
                });
            }
        }
        cx.notify();
    }

    pub(crate) fn stop_asking(&mut self, cx: &mut Context<Self>) {
        self.end_run(Over::Stopped, cx);
    }

    /// What was answered already is kept.
    fn end_run(&mut self, over: Over, cx: &mut Context<Self>) {
        let Some(run) = self.asking.as_mut().filter(|run| run.is_going()) else {
            return;
        };
        run.over = Some(over);
        run.waiting.clear();
        let numbers: Vec<usize> = run.at_work.iter().map(|batch| batch.number).collect();
        for number in numbers {
            self.put_held(number, cx);
        }
        self.put_searches(true, cx);
        if let Some(run) = &mut self.asking {
            run.at_work.clear();
            run.turns.clear();
            // The programs stop with it. It may be the one that says this, and
            // then it is over once it has said it.
            run.task = None;
        }
        self.forget_signs();
        cx.notify();
    }

    /// Adds to the run what was asked for since the last time.
    fn gather(&mut self) {
        let Some(run) = &mut self.asking else { return };
        for (scope, which) in std::mem::take(&mut run.scopes) {
            if let Scope::Records(id, made) = scope {
                run.search(id, made);
                continue;
            }
            let found = asked(&self.book, &scope, which);
            for ((id, row), mut keys) in found.records {
                keys.retain(|key| !run.turns.contains_key(&(id, row, *key)));
                if keys.is_empty() {
                    continue;
                }
                run.total += keys.len();
                for key in &keys {
                    run.turns.insert((id, row, *key), false);
                    if which == Which::All {
                        run.replace.insert((id, row, *key));
                    }
                }
                run.queue(Record {
                    id,
                    row,
                    keys,
                    tries: 0,
                    alone: false,
                });
            }
            run.total += found.blocked.len();
            run.failed.extend(found.blocked);
        }
        self.forget_signs();
    }

    /// Whether the files that are asked about are all known. It asks for them.
    fn files_are_known(&self) -> bool {
        for (scope, which) in self.asking.iter().flat_map(|run| &run.scopes) {
            asked(&self.book, scope, *which);
            if let Scope::Records(id, _) = scope
                && let Some(sought) = self.book.sought(*id)
            {
                let _ = self.book.basis_sought(&sought, false);
            }
        }
        self.book.reader(false).is_none()
    }

    /// Puts a text first that can be written now, if only texts are left. Says
    /// whether what goes next has to wait for a request that is at work.
    fn has_to_wait(&mut self) -> bool {
        let Some(run) = &mut self.asking else {
            return false;
        };
        if !run.waiting.front().is_some_and(Record::is_text) {
            return false;
        }
        let mut at_work = run.at_work.iter().flat_map(|batch| &batch.records);
        if at_work.any(|record| !record.is_text()) {
            return true;
        }
        let book = &self.book;
        let is_ready = |text: &Record| book.wanted_note(text.id, true) != Wanted::Later;
        match run.waiting.iter().position(is_ready) {
            Some(ready) => {
                run.waiting.swap(0, ready);
                false
            }
            None => !run.at_work.is_empty(),
        }
    }

    /// The records that could go next, with their documents.
    fn next_records(&mut self) -> Option<Reading> {
        if self.has_to_wait() {
            return None;
        }
        let records = self.asking.as_ref()?.next();
        let of_record = |record: &Record| {
            let mut paths = Vec::new();
            if record.is_part() {
                return paths;
            }
            for question in self.book.questions(record.id) {
                if record.keys.contains(&question.key) {
                    let files = question.files.iter();
                    paths
                        .extend(files.filter_map(|column| {
                            self.book.path_in(record.id, record.row, *column)
                        }));
                }
            }
            paths
        };
        (!records.is_empty()).then(|| Reading {
            papers: self.book.papers(),
            of_records: records.iter().map(of_record).collect(),
        })
    }

    /// Begins a batch with the next records. `None` if nobody wants an answer
    /// for them any more.
    fn begin_batch(&mut self, count: usize, cx: &App) -> Option<Result<Copy, String>> {
        let run = self.asking.as_mut()?;
        if run.waiting.front()?.is_part() {
            return self.begin_part(cx);
        }
        let id = run.waiting.front()?.id;
        let book = &self.book;
        let mut records: Vec<Record> = Vec::new();
        let mut cells = BTreeSet::new();
        let mut columns = Vec::new();
        let mut left = BTreeSet::new();
        let mut paths = BTreeSet::new();
        let count = count.min(run.waiting.len());
        for mut record in run.waiting.drain(..count).collect::<Vec<_>>() {
            let row = record.row;
            if record.is_text() {
                let place = whole(id);
                match book.wanted_note(id, true) {
                    Wanted::Later => run.fail(place, &tr("ask-text-waits")),
                    Wanted::Blocked(why) => run.fail(place, &why),
                    Wanted::No if !run.replace.contains(&place) || book.noted(id).is_none() => {
                        run.drop_one(place);
                    }
                    Wanted::Now | Wanted::No => {
                        cells.insert(WHOLE);
                        left.insert(place);
                        run.turns.insert(place, true);
                        records.push(record);
                    }
                }
                continue;
            }
            record.keys.retain(|key| {
                let place = (id, row, *key);
                let question = book.question_with(id, *key);
                let rows = book.section(id).map_or(0, |section| section.size().0);
                let Some(question) = question.filter(|_| row <= rows) else {
                    run.drop_one(place);
                    return false;
                };
                match book.wanted(&question, row, true) {
                    Wanted::Now | Wanted::Later => {}
                    Wanted::No if run.replace.contains(&place) => {}
                    Wanted::No => {
                        run.drop_one(place);
                        return false;
                    }
                    Wanted::Blocked(why) => {
                        run.fail(place, &why);
                        return false;
                    }
                }
                cells.insert((row, question.column));
                left.insert(place);
                run.turns.insert(place, true);
                if !columns.contains(&(question.column, *key)) {
                    columns.push((question.column, *key));
                }
                let files = question.files.iter();
                paths.extend(files.filter_map(|column| book.path_in(id, row, *column)));
                true
            });
            if !record.keys.is_empty() {
                records.push(record);
            }
        }
        if records.is_empty() {
            return None;
        }
        run.count += 1;
        let number = run.count;
        run.at_work.push(AtWork {
            number,
            records,
            columns,
            left,
            held: Vec::new(),
            outcome: None,
        });
        let table = book.section(id).map(|section| section.name.clone());
        let mut assets = book.assets();
        assets.retain(|(name, _)| paths.contains(name));
        let request = Request {
            path: book.path().map(PathBuf::from),
            by: answerer(cx),
            batch: Batch {
                table: table.unwrap_or_default(),
                cells,
                finds: None,
            },
        };
        let copy = self.book.files().map(|tabs| Copy {
            number,
            tabs,
            assets,
            documents: self.book.documents().clone(),
            request,
        });
        self.forget_signs();
        Some(copy)
    }

    /// Takes answers of a batch. Those of one after another wait, so that each
    /// batch is one step.
    fn take_answers(&mut self, number: usize, answers: Vec<OfCell>, cx: &mut Context<Self>) {
        let Some(run) = &mut self.asking else { return };
        let is_first = run.at_work.first().is_some_and(|b| b.number == number);
        if let Some(batch) = run.at_work.iter_mut().find(|b| b.number == number) {
            batch.held.extend(answers);
            if is_first {
                self.put_held(number, cx);
            }
        }
    }

    /// Puts the answers of a batch in the book.
    fn put_held(&mut self, number: usize, cx: &mut Context<Self>) {
        let Some(run) = &mut self.asking else { return };
        let Some(batch) = run.at_work.iter_mut().find(|b| b.number == number) else {
            return;
        };
        let held = std::mem::take(&mut batch.held);
        let Some(first) = batch.records.first().filter(|_| !held.is_empty()) else {
            return;
        };
        let id = first.id;
        let state = self.book.state();
        let goes_on = run.step == Some((number, state));
        self.remember_place();
        let Some(run) = &mut self.asking else { return };
        let batch = run.at_work.iter_mut().find(|b| b.number == number);
        let batch = batch.expect("it was there");
        let mut taken = Vec::new();
        let made = self.book.change(&tr("step-answers"), |book| {
            for OfCell { cell, answer, .. } in held {
                let Some((row, column)) = cell else {
                    let place = whole(id);
                    let Some(there) = book.noted(id).map(|noted| noted.state) else {
                        continue;
                    };
                    if !batch.left.contains(&place) && there == State::ToAsk {
                        continue;
                    }
                    let text = answer.value.clone();
                    let answer = Answer {
                        value: hash_of(&text),
                        ..answer
                    };
                    let replace = run.replace.contains(&place);
                    if book.take_note(id, &text, answer, replace).is_ok() {
                        taken.push((place, place, false));
                    }
                    continue;
                };
                let key = batch.columns.iter().find(|(at, _)| *at == column);
                let Some(question) = key.and_then(|(_, key)| book.question_with(id, *key)) else {
                    continue;
                };
                let place = (id, row, question.key);
                let there = book.answered(&question, row).state;
                if !batch.left.contains(&place) && there == State::ToAsk {
                    // Somebody took back the one that was given before.
                    continue;
                }
                let not_found = answer.not_found;
                let replace = run.replace.contains(&place);
                if let Ok(row) = book.take_answer(id, row, question.column, answer, replace) {
                    taken.push((place, (id, row, question.key), not_found));
                }
            }
            Ok(())
        });
        if made.is_err() {
            return;
        }
        for (place, there, not_found) in taken {
            // One can be corrected by the assistant after it was given.
            if batch.left.remove(&place) {
                run.turns.remove(&place);
                match not_found {
                    true => run.not_found.push(there),
                    false => run.answered += 1,
                }
            }
        }
        if self.book.state() != state {
            if goes_on {
                self.book.join_steps();
            }
            run.step = Some((number, self.book.state()));
            self.changed_outside(cx);
        }
        cx.notify();
    }

    /// A batch is over. Says whether the run goes on.
    fn end_batch(&mut self, number: usize, outcome: Result<(), String>, cx: &mut Context<Self>) {
        let Some(run) = &mut self.asking else { return };
        if let Some(batch) = run.at_work.iter_mut().find(|b| b.number == number) {
            batch.outcome = Some(outcome);
        }
        // The first one, and those that waited only for it.
        loop {
            let Some(run) = &mut self.asking else { return };
            let Some(first) = run.at_work.first() else {
                return;
            };
            let (number, is_over) = (first.number, first.outcome.is_some());
            self.put_held(number, cx);
            if !is_over {
                return;
            }
            let Some(run) = &mut self.asking else { return };
            let batch = run.at_work.remove(0);
            let failed = batch.outcome.and_then(Result::err);
            let asked: usize = batch.records.iter().map(|r| r.keys.len()).sum();
            match &failed {
                Some(_) if batch.left.len() == asked => run.failures += 1,
                _ => run.failures = 0,
            }
            for mut record in batch.records {
                record
                    .keys
                    .retain(|key| batch.left.contains(&(record.id, record.row, *key)));
                if record.keys.is_empty() {
                    continue;
                }
                record.tries += 1;
                record.alone = failed.is_some();
                if record.tries < TRIES {
                    for key in record.keys.iter().filter(|_| !record.is_part()) {
                        run.turns.insert((record.id, record.row, *key), false);
                    }
                    run.queue(record);
                    continue;
                }
                let why = failed.clone().unwrap_or_else(|| tr("ask-no-answer").into());
                if record.is_part() {
                    run.fail_part(&record, &why);
                    continue;
                }
                for key in &record.keys {
                    run.fail((record.id, record.row, *key), &why);
                }
            }
            if let Some(why) = failed.filter(|_| run.failures >= FAILURES) {
                self.end_run(Over::Failed(why.into()), cx);
                return;
            }
            self.put_searches(false, cx);
            self.forget_signs();
            cx.notify();
        }
    }
}

/// Goes through the questions until none is left.
async fn go(view: WeakEntity<BookView>, cx: &mut AsyncWindowContext) {
    let (assistant, choice) = match ready::<Look>(cx).await {
        Ok(ready) => ready,
        Err(why) => {
            let _ = view.update(cx, |view, cx| view.end_run(Over::Failed(why.into()), cx));
            return;
        }
    };
    let at_once = match assistant.provider {
        Provider::Claude => AT_ONCE.0,
        Provider::ChatGpt => AT_ONCE.1,
    };
    let (over, ended) = async_channel::unbounded();
    // They stop when this does.
    let mut tasks: HashMap<usize, Task<()>> = HashMap::new();
    loop {
        // What is asked depends on what the files are.
        while view
            .update(cx, |view, _| !view.files_are_known())
            .unwrap_or(false)
        {
            let Ok(Some(reader)) = view.update(cx, |view, _| view.book.reader(false)) else {
                break;
            };
            let read = async move { reader.read(Duration::MAX) };
            cx.background_executor().spawn(read).await;
        }
        if view
            .update(cx, |view, cx| {
                view.gather();
                cx.notify();
            })
            .is_err()
        {
            return;
        }
        while let Ok(Some(begun)) = view.update(cx, |view, cx| view.begin_search(cx)) {
            let read = cx.background_executor().spawn(async move { begun.read() });
            let read = read.await;
            if view
                .update(cx, |view, cx| view.take_parts(read, cx))
                .is_err()
            {
                return;
            }
        }
        while tasks.len() < at_once {
            let Ok(Some(reading)) = view.update(cx, |view, _| view.next_records()) else {
                break;
            };
            let count = async move { reading.fitting() };
            let count = cx.background_executor().spawn(count).await;
            let Ok(copy) = view.update(cx, |view, cx| view.begin_batch(count, cx)) else {
                return;
            };
            let Some(copy) = copy else { continue };
            let copy = match copy {
                Ok(copy) => copy,
                Err(why) => {
                    let _ = view.update(cx, |view, cx| {
                        view.end_run(Over::Failed(why.into()), cx);
                    });
                    return;
                }
            };
            let number = copy.number;
            let (view, over) = (view.clone(), over.clone());
            let (assistant, choice) = (assistant.clone(), choice.clone());
            let task = cx.spawn(async move |cx| {
                let outcome = answer(&view, &assistant, &choice, copy, cx).await;
                let _ = over.send((number, outcome)).await;
            });
            tasks.insert(number, task);
        }
        if tasks.is_empty() {
            let is_over = view.update(cx, |view, cx| {
                // More can have been asked for just now.
                let is_over = view.asking.as_ref().is_none_or(Run::has_nothing_more);
                if is_over {
                    view.end_run(Over::Done, cx);
                }
                is_over
            });
            if is_over.unwrap_or(true) {
                return;
            }
            continue;
        }
        let Ok((number, outcome)) = ended.recv().await else {
            return;
        };
        tasks.remove(&number);
        if view
            .update(cx, |view, cx| view.end_batch(number, outcome, cx))
            .is_err()
        {
            return;
        }
    }
}

/// Has one batch answered.
async fn answer(
    view: &WeakEntity<BookView>,
    assistant: &Assistant,
    choice: &Choice,
    copy: Copy,
    cx: &mut AsyncWindowContext,
) -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(copy_failed)?;
    let number = copy.number;
    let finds = copy.request.batch.finds.clone();
    let (guide, served) = match &finds {
        Some(finds) => (finds.guide(), finding::SERVED),
        None if copy.request.batch.is_text() => (WRITING_GUIDE, WRITING),
        None => (GUIDE, SERVED),
    };
    let written = cx.background_executor().spawn(async move {
        write_copy(
            folder.path(),
            copy.tabs,
            copy.assets,
            &copy.documents,
            &copy.request,
        )?;
        Ok::<_, String>(folder)
    });
    let folder = written.await?;
    let (_, messages) = async_channel::unbounded();
    let mut turn = ask(assistant, guide.into(), choice, folder, messages, served)?;
    let mut taken = 0;
    loop {
        let events = turn.next().await;
        let is_over = !matches!(events, Ok(Some(_)));
        let steps = events.iter().flatten().flatten();
        let mut steps = steps.filter(|event| matches!(event, Event::StepDone { .. }));
        if is_over || steps.next().is_some() {
            let new = new_lines(turn.folder(), ANSWERS, &mut taken).map_err(copy_failed)?;
            if !new.is_empty() {
                let _ = view.update(cx, |view, cx| view.take_answers(number, new, cx));
            }
        }
        if events?.is_none() {
            // Half of what is in a part would look like all of it.
            if finds.is_some() {
                let said = finding::said(turn.folder()).map_err(copy_failed)?;
                let _ = view.update(cx, |view, cx| view.take_said(number, said, cx));
            }
            return Ok(());
        }
    }
}
