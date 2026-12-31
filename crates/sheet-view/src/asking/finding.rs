//! Finds the records of a table in its documents. They are read in parts, each
//! with a request of its own that has to say what it found there, and all that
//! was found goes in the table as one step.
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sheet_core::{Book, Id, Is, NewFound, Papers, Section, Sought};
use sheet_format::{Documents, Find, Found, Input, TabFile, pairs};
use sheet_tools::{Part, Taken};
use shell::agent::{Action, Served};

use super::{AtWork, Batch, Copy, Over, Place, Record, Run, Scope, Which};
use crate::{
    agent::{Request, add_line, answerer, new_lines},
    book_view::BookView,
    l10n::tr,
};

const GUIDE: &str = include_str!("finding_guide.txt");
const COLUMNS_GUIDE: &str = include_str!("columns_guide.txt");

pub(super) const SERVED: Served = Served {
    names: &["ask", "read", "find", "edit"],
    purpose: "You find the records of a table in its documents.",
    web: false,
    action: Action::of_tool,
};
/// What a request found, in its folder.
const SAID: &str = "found.jsonl";

/// The row that stands for a part of the documents in a place. The column is
/// the number of the part, from 0.
pub(crate) const PART: u32 = u32::MAX;
/// The column that stands for the columns that are to be chosen.
const COLUMNS: u32 = u32::MAX;

/// What a request does for the records of a table.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) enum Finds {
    /// It chooses the columns of a new table, and its name.
    Columns,
    Part(Part),
}

/// What such a request says.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) enum Said {
    Columns { name: String, columns: Vec<String> },
    Found(Taken),
}

/// All that a request said.
pub(super) fn said(folder: &Path) -> io::Result<Vec<Said>> {
    new_lines(folder, SAID, &mut 0)
}

impl Finds {
    pub fn guide(&self) -> &'static str {
        match self {
            Self::Columns => COLUMNS_GUIDE,
            Self::Part(_) => GUIDE,
        }
    }

    /// Runs a tool. What was found is written beside the copy, and nothing in it
    /// changes.
    pub fn call(
        &self,
        folder: &Path,
        book: &mut Book,
        id: Id,
        name: &str,
        arguments: &Value,
    ) -> Result<String, String> {
        match (name, self) {
            ("read" | "find", _) => sheet_tools::call(book, name, arguments),
            ("ask", Self::Part(part)) => sheet_tools::ask_part(book, id, part),
            ("ask", Self::Columns) => {
                let sought = book.sought(id).ok_or("the table has no question")?;
                let papers: Vec<_> = sought.papers.iter().map(|p| p.path.as_str()).collect();
                Ok(format!(
                    "QUESTION\n{}\n\nDOCUMENTS\n{}\n",
                    sought.text,
                    papers.join("\n")
                ))
            }
            ("edit", Self::Part(part)) => {
                let changes = sheet_tools::changes_of(arguments)?;
                let mut count = 0;
                for change in &changes {
                    if change.get("found").is_none() {
                        return Err("say only what you found, as `ask` shows it".into());
                    }
                    let taken = sheet_tools::take_part(book, id, part, change)?;
                    count += taken.finds.len();
                    write(folder, &Said::Found(taken))?;
                }
                Ok(format!(
                    "{count} taken. If that is all of this part, say \"Done\". More of it goes in another `edit`, without these."
                ))
            }
            ("edit", Self::Columns) => {
                let changes = sheet_tools::changes_of(arguments)?;
                let [change] = &changes[..] else {
                    return Err("give one change, with `name` and `columns`".into());
                };
                let columns = change["columns"].as_array().ok_or("give the `columns`")?;
                let columns = columns.iter().filter_map(|line| line.as_str());
                let columns: Vec<String> = columns.map(str::to_owned).collect();
                let name = change["name"].as_str().unwrap_or_default().to_owned();
                book.change("Columns", |book| {
                    book.set_sought_columns(id, &name, &columns)
                })?;
                write(folder, &Said::Columns { name, columns })?;
                Ok("Taken. Say \"Done\".".into())
            }
            _ => Err("`ask` says what is wanted, and `edit` takes it".into()),
        }
    }
}

fn write(folder: &Path, said: &Said) -> Result<(), String> {
    add_line(folder, SAID, said).map_err(|error| error.to_string())
}

/// The sheets and documents as they were when a search began. All its requests
/// have the same, so that a row is the same one for each.
struct Began {
    table: String,
    basis: String,
    by: String,
    tabs: Vec<TabFile>,
    documents: Documents,
    records: Vec<Vec<Input>>,
    left_out: Vec<Find>,
}

#[derive(Default)]
enum Stage {
    #[default]
    ToRead,
    Choosing,
    /// Its documents are being divided.
    Dividing(Box<Began>),
    Reading {
        began: Box<Began>,
        parts: Vec<Part>,
        /// The rows whose words are still in their documents.
        still: BTreeSet<u32>,
        /// Those that are still to come, of so many.
        left: BTreeSet<u32>,
        count: usize,
        taken: BTreeMap<usize, Taken>,
    },
    Over,
}

/// A table that was made for a search.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Made {
    /// Its columns are chosen from the question.
    pub choose: bool,
    /// The state that it left in the book. All that follows is one step with it.
    pub state: Option<u64>,
}

/// The search for the records of one table.
pub(crate) struct Search {
    pub id: Id,
    made: Made,
    stage: Stage,
    /// How many records it added, once they are in the table.
    pub added: Option<u32>,
    /// Whether nothing is left to read.
    pub is_whole: bool,
}

/// How far a run is with its documents.
pub(crate) enum Progress {
    Choosing,
    Dividing,
    Reading(usize, usize),
}

impl Search {
    pub fn is_going(&self) -> bool {
        !matches!(self.stage, Stage::Over)
    }

    pub(super) fn is_to_read(&self) -> bool {
        matches!(self.stage, Stage::ToRead)
    }

    pub fn progress(&self) -> Option<Progress> {
        Some(match &self.stage {
            Stage::Choosing => Progress::Choosing,
            Stage::ToRead | Stage::Dividing(_) => Progress::Dividing,
            Stage::Reading { left, count, .. } => Progress::Reading(count - left.len(), *count),
            Stage::Over => return None,
        })
    }
}

/// What has to be read before a search can begin.
pub(super) struct Begun {
    id: Id,
    papers: Papers,
    sought: Sought,
    found: Option<Found>,
}

/// The parts of the documents, and the rows whose words are still in them.
pub(super) type Divided = (Id, Result<(Vec<Part>, BTreeSet<u32>), String>);

impl Begun {
    pub fn read(self) -> Divided {
        let parts = sheet_tools::parts(&self.papers, &self.sought, self.found.as_ref());
        (self.id, parts)
    }
}

impl Run {
    pub(super) fn search(&mut self, id: Id, made: Made) {
        if self.is_searching(id) {
            return;
        }
        self.searches.retain(|search| search.id != id);
        self.searches.push(Search {
            id,
            made,
            stage: Stage::ToRead,
            added: None,
            is_whole: false,
        });
    }

    /// Whether the records of a table are being found.
    pub fn is_searching(&self, id: Id) -> bool {
        self.is_going() && self.searches.iter().any(|s| s.id == id && s.is_going())
    }

    /// How far the first search is that goes on.
    pub fn finding(&self) -> Option<Progress> {
        self.searches.iter().find_map(Search::progress)
    }

    /// Whether all that there is to say of it is said by the tables themselves.
    pub fn is_said(&self) -> bool {
        self.over == Some(Over::Done)
            && self.total == 0
            && self.searches.iter().any(|search| search.is_whole)
    }

    fn searching(&mut self, id: Id) -> Option<&mut Search> {
        self.searches.iter_mut().find(|search| search.id == id)
    }

    fn queue_part(&mut self, id: Id, part: u32) {
        self.queue(Record {
            id,
            row: PART,
            keys: vec![part],
            tries: 0,
            alone: false,
        });
    }

    fn fail_search(&mut self, id: Id, part: u32, why: &str) {
        self.total += 1;
        self.failed.push(((id, PART, part), why.into()));
    }

    /// A part that nobody could read.
    pub(super) fn fail_part(&mut self, record: &Record, why: &str) {
        let part = record.keys[0];
        self.fail_search(record.id, part, why);
        if let Some(search) = self.searching(record.id) {
            match &mut search.stage {
                Stage::Reading { left, .. } => _ = left.remove(&part),
                _ => search.stage = Stage::Over,
            }
        }
    }
}

impl BookView {
    /// Begins the next search. `None` if none waits.
    pub(super) fn begin_search(&mut self, cx: &mut Context<Self>) -> Option<Begun> {
        loop {
            let run = self.asking.as_mut().filter(|run| run.is_going())?;
            let search = run.searches.iter_mut().find(|search| search.is_to_read())?;
            let id = search.id;
            let is_bare = self
                .book
                .section(id)
                .is_ok_and(|section| section.size() == (1, 1));
            let Some(sought) = self.book.sought(id) else {
                search.stage = Stage::Over;
                continue;
            };
            let began = match &sought.problem {
                Some(problem) => Err(problem.clone()),
                None if search.made.choose && is_bare => {
                    search.stage = Stage::Choosing;
                    run.queue_part(id, COLUMNS);
                    cx.notify();
                    continue;
                }
                None => began(&mut self.book, &sought, answerer(cx)),
            };
            match began {
                Ok(began) => search.stage = Stage::Dividing(Box::new(began)),
                Err(why) => {
                    search.stage = Stage::Over;
                    run.fail_search(id, 0, &why);
                    continue;
                }
            }
            cx.notify();
            let found = self.book.section(id).ok().and_then(Section::found);
            return Some(Begun {
                id,
                papers: self.book.papers(),
                sought,
                found: found.cloned(),
            });
        }
    }

    /// The parts of its documents wait for their turn.
    pub(super) fn take_parts(&mut self, (id, divided): Divided, cx: &mut Context<Self>) {
        let Some(run) = self.asking.as_mut().filter(|run| run.is_going()) else {
            return;
        };
        let Some(search) = run.searching(id) else {
            return;
        };
        let Stage::Dividing(began) = std::mem::replace(&mut search.stage, Stage::Over) else {
            return;
        };
        let divided = divided.and_then(|(parts, still)| match parts.is_empty() {
            true => Err(tr("find-no-text").into()),
            false => Ok((parts, still)),
        });
        match (divided, self.book.sought(id)) {
            (Err(why), _) => run.fail_search(id, 0, &why),
            (Ok(_), None) => {}
            (Ok((parts, still)), Some(sought)) => {
                let open = sheet_tools::open_parts(&self.book, &sought, &began.basis, &parts);
                let left: BTreeSet<u32> = open.iter().map(|part| *part as u32).collect();
                search.stage = Stage::Reading {
                    began,
                    parts,
                    still,
                    count: left.len(),
                    left: left.clone(),
                    taken: BTreeMap::new(),
                };
                for part in left {
                    run.queue_part(id, part);
                }
            }
        }
        cx.notify();
    }

    /// Begins a request for the next part, or for the columns.
    pub(super) fn begin_part(&mut self, cx: &App) -> Option<Result<Copy, String>> {
        let run = self.asking.as_mut()?;
        let record = run.waiting.pop_front()?;
        let (id, key) = (record.id, record.keys[0]);
        let place: Place = (id, PART, key);
        run.count += 1;
        let number = run.count;
        let search = run.searching(id)?;
        let Ok(section) = self.book.section(id) else {
            // Nobody wants them any more.
            search.stage = Stage::Over;
            return None;
        };
        let mut table = section.name.clone();
        let (finds, tabs, documents) = match &search.stage {
            Stage::Reading { began, parts, .. } => {
                let part = parts.get(key as usize)?.clone();
                // It can have another name now than in the copy.
                table = began.table.clone();
                (
                    Finds::Part(part),
                    Ok(began.tabs.clone()),
                    began.documents.clone(),
                )
            }
            Stage::Choosing => (
                Finds::Columns,
                self.book.files(),
                self.book.documents().clone(),
            ),
            _ => return None,
        };
        run.at_work.push(AtWork {
            number,
            records: vec![record],
            columns: Vec::new(),
            left: BTreeSet::from([place]),
            held: Vec::new(),
            outcome: None,
        });
        let papers = self
            .book
            .sought(id)
            .map_or(Vec::new(), |sought| sought.papers);
        let mut assets = self.book.assets();
        assets.retain(|(name, _)| papers.iter().any(|paper| paper.path == *name));
        let request = Request {
            path: self.book.path().map(Into::into),
            by: answerer(cx),
            batch: Batch {
                table,
                cells: BTreeSet::new(),
                finds: Some(finds),
            },
        };
        Some(tabs.map(|tabs| Copy {
            number,
            tabs,
            assets,
            documents,
            request,
        }))
    }

    /// Takes what a request said, once it is over.
    pub(super) fn take_said(&mut self, number: usize, said: Vec<Said>, cx: &mut Context<Self>) {
        let Some(run) = &mut self.asking else { return };
        let batch = run.at_work.iter_mut().find(|batch| batch.number == number);
        let Some(batch) = batch else { return };
        let id = batch.records[0].id;
        if !said.is_empty() {
            batch.left.clear();
        }
        let Some(search) = run.searching(id) else {
            return;
        };
        for said in said {
            match (said, &mut search.stage) {
                (Said::Found(new), Stage::Reading { left, taken, .. }) => {
                    left.remove(&(new.part as u32));
                    let there = taken.entry(new.part).or_insert_with(|| Taken {
                        part: new.part,
                        finds: Vec::new(),
                    });
                    // Something can be corrected after it was given.
                    let is_new =
                        |find: &Find| !new.finds.iter().any(|(_, _, new)| new.quote == find.quote);
                    there.finds.retain(|(_, _, find)| is_new(find));
                    there.finds.extend(new.finds);
                }
                (Said::Columns { name, columns }, Stage::Choosing) => {
                    let (state, before) = (self.book.state(), search.made.state);
                    let made = self.book.change(&tr("step-find"), |book| {
                        book.set_sought_columns(id, &name, &columns)
                    });
                    // Without them it goes on with what the table has.
                    search.made.choose = false;
                    search.stage = Stage::ToRead;
                    if made.is_ok() {
                        if before == Some(state) {
                            self.book.join_steps();
                        }
                        search.made.state = Some(self.book.state());
                        self.changed_outside(cx);
                    }
                    return;
                }
                _ => {}
            }
        }
        cx.notify();
    }

    /// Puts in the tables what was found, once all is read, or with `now` as far
    /// as it was. Then the questions about the new records are asked.
    pub(super) fn put_searches(&mut self, now: bool, cx: &mut Context<Self>) {
        let Some(run) = &mut self.asking else { return };
        let mut over = Vec::new();
        for search in &mut run.searches {
            let is_read = match &search.stage {
                Stage::Reading { left, .. } => left.is_empty(),
                _ => false,
            };
            if is_read || now {
                over.push((search.id, std::mem::replace(&mut search.stage, Stage::Over)));
            }
        }
        for (id, stage) in over {
            let Stage::Reading {
                began,
                parts,
                still,
                taken,
                ..
            } = stage
            else {
                continue;
            };
            if taken.is_empty() {
                continue;
            }
            let mut new = sheet_tools::put_together(&parts, taken.into_values().collect());
            self.rows_now(id, &began, still, &mut new);
            (new.by, new.basis) = (began.by, began.basis);
            let state = self.book.state();
            self.remember_place();
            let made = self
                .book
                .change(&tr("step-find"), |book| book.put_found(id, new));
            let is_whole = self
                .found_of(id)
                .is_some_and(|found| found.search.unread.is_empty());
            let Some(run) = &mut self.asking else { return };
            let Some(search) = run.searching(id) else {
                continue;
            };
            match made {
                Ok(added) => {
                    (search.added, search.is_whole) = (Some(added), is_whole);
                    if search.made.state == Some(state) && self.book.state() != state {
                        self.book.join_steps();
                    }
                    if !now {
                        run.scopes.push((Scope::Table(id), Which::Open));
                    }
                }
                Err(why) => run.fail_search(id, 0, &why),
            }
            self.changed_outside(cx);
        }
    }

    /// Somebody can have changed the table since the search began, so its rows
    /// are looked for.
    fn rows_now(&self, id: Id, began: &Began, still: BTreeSet<u32>, new: &mut NewFound) {
        let rows = pairs(&began.records, &self.book.records(id));
        let row_now = |row: u32| rows.get(row as usize - 2).copied().flatten();
        let row_now = |row: u32| row_now(row).map(|index| index as u32 + 2);
        let left_out = left_out(&self.book, id);
        let is_now = |is: Is| {
            Some(match is {
                Is::New => Is::New,
                Is::Row(row) => Is::Row(row_now(row)?),
                Is::LeftOut(index) => {
                    let find = began.left_out.get(index)?;
                    Is::LeftOut(left_out.iter().position(|there| there == find)?)
                }
            })
        };
        let finds = std::mem::take(&mut new.finds).into_iter();
        // One that a person deleted meanwhile does not come back.
        new.finds = finds
            .filter_map(|(is, find)| Some((is_now(is)?, find)))
            .collect();
        new.still = still.into_iter().filter_map(row_now).collect();
    }
}

fn left_out(book: &Book, id: Id) -> Vec<Find> {
    let found = book.section(id).ok().and_then(Section::found);
    let rows = found.into_iter().flat_map(|found| &found.rows);
    let rows = rows.filter(|row| row.left_out);
    rows.map(|row| row.find.clone()).collect()
}

fn began(book: &mut Book, sought: &Sought, by: String) -> Result<Began, String> {
    Ok(Began {
        table: book.section(sought.id)?.name.clone(),
        basis: book.basis_sought(sought, false)?,
        by,
        tabs: book.files()?,
        documents: book.documents().clone(),
        records: book.records(sought.id),
        left_out: left_out(book, sought.id),
    })
}
