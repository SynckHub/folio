//! What one person did in a workbook, for the others who have the same one open.
//!
//! A change is against one exact state, and everybody has that state when it comes to them. The
//! server of a room puts all changes in one order: it moves each to the newest state with
//! [`Book::rebase`], and an app does the same with what waits there.
//!
//! First it says what happens to whole tabs, sections, rows and columns, with the operations of
//! the program itself, so that all formulas follow. The rest is about the state after that:
//! cells, looks and all else of a section, each by itself. Results are never in it. It says only
//! what the change left different, so what others did elsewhere stays.
//!
//! Sections, columns and names are called as people call them, and lines have their numbers. So
//! nothing in a file or a change has an identity of its own: which line is which is only known
//! between two states of the same book.

mod apply;
mod book;
mod check;
pub(crate) mod lines;
mod list;
mod make;
mod merge;
mod patch;
mod rebase;
mod respell;
mod reversal;
mod skeleton;
#[cfg(test)]
mod tests;

use std::{borrow::Cow, sync::Arc};

use folio_format::commands::Edit;
use serde::{Deserialize, Serialize};
use sheet_format::{Answer, Area, Cells, Comment, FoundRow, Search, Thread, Totals};

use crate::{
    book::{Book, Step},
    doc::{Doc, Id, Item},
};
pub(crate) use lines::{Counters, LineOp, Lines, Local, steps};
use list::ListChange;
pub use merge::common;
use patch::LookPatch;

/// A state of a book, to go back to it or to say what was done since. It costs little.
#[derive(Clone)]
pub struct BookState(pub(crate) Step);

impl std::fmt::Debug for BookState {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.debug_tuple("BookState").field(&self.0.state).finish()
    }
}

impl BookState {
    pub(crate) fn doc(&self) -> &Arc<Doc> {
        &self.0.doc
    }
}

/// A change of more cells than this is refused.
const MOST_CELLS: u64 = 5_000_000;

/// What somebody did in a book, against a state of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BookChange {
    /// Sections that are deleted, by their name before.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    gone: Vec<String>,
    /// Sections with another name, one after the other. From here on all have their new one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    renamed: Vec<(String, String)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    lines: Vec<(String, Vec<LineOp>)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tabs: Vec<TabChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    added: Vec<Added>,
    /// The sections that have their place in the texts that are put in, where a sign with their
    /// number here stands for them. Empty for one that is not there any more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    placed: Vec<String>,
    /// What is around the sections of a tab, by its id. Each section is one sign in it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    texts: Vec<(String, Vec<Edit>)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sections: Vec<SectionChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    threads: Vec<ThreadChange>,
    /// The book that gave what is new here its numbers.
    #[serde(skip)]
    book: Local<Counters>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct TabChange {
    id: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    gone: bool,
    /// Only for one that is new, or that has another one.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    /// It stands after the tab with this id, or before all if it is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<String>,
    /// Whether its lines end as those of Windows, if that is new.
    #[serde(skip_serializing_if = "Option::is_none")]
    crlf: Option<bool>,
    #[serde(skip)]
    key: Local<u32>,
}

/// A new section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Added {
    name: String,
    /// As the file has it.
    text: String,
    #[serde(skip)]
    id: Local<Id>,
    /// The numbers from which on it got those of its parts.
    #[serde(skip)]
    counts: Local<lines::Counts>,
}

/// What is different in a section after its lines are where they go.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct SectionChange {
    name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    facts: Vec<Fact>,
    /// Of the text of a report.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    text: Vec<Edit>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    lists: Vec<(List, ListChange)>,
    /// Cells that are joined, or not any more.
    #[serde(skip_serializing_if = "Vec::is_empty", with = "pairs")]
    merges: Vec<(Cells, bool)>,
    /// What can be chosen in cells, `none` for anything.
    #[serde(skip_serializing_if = "Vec::is_empty", with = "pairs")]
    choices: Vec<(Area, String)>,
    /// Whole rows and columns.
    #[serde(skip_serializing_if = "Vec::is_empty", with = "pairs")]
    lines: Vec<(Area, LookPatch)>,
    #[serde(skip_serializing_if = "Vec::is_empty", with = "pairs")]
    cells: Vec<(Cells, Vec<Content>)>,
    #[serde(skip_serializing_if = "Vec::is_empty", with = "pairs")]
    looks: Vec<(Cells, LookPatch)>,
    #[serde(skip_serializing_if = "Vec::is_empty", with = "pairs")]
    links: Vec<(Cells, Option<String>)>,
    #[serde(skip_serializing_if = "Vec::is_empty", with = "pairs")]
    answers: Vec<(Cells, Option<Answer>)>,
    /// What was found for its records, and whether it is there now.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    found: Vec<(FoundRow, bool)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    search: Option<Search>,
    /// Where the text of a report comes from.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "is_said")]
    source: Option<Option<Answer>>,
}

/// One thing that a section says of itself. The last one who says it wins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Fact {
    Size(u32, u32),
    Least(u32, u32),
    Added((u32, u32), (u32, u32)),
    Freeze(Option<(u32, u32)>),
    Plain(bool),
    /// As the line after `print` says it.
    Paper(String),
    Unknown(Vec<String>),
    // Of a table, as its first line says it.
    TableLook(String),
    // Of a column of a table, by its number.
    Look(u32, LookPatch),
    Formula(u32, Option<String>),
    Question(u32, Option<String>),
    /// The question of a table for its records.
    Sought(Option<String>),
    // Of a report.
    Sql(String),
    Result(Option<String>),
    Across(Option<String>),
    Totals(Totals),
    /// The groups that are folded, as they are written.
    Folded(Vec<String>),
    /// The lines of columns with buttons.
    Buttons(Vec<String>),
    ColumnLook(String, LookPatch),
    Asked(String),
}

/// What a section has several of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum List {
    Names,
    Rules,
    ColumnRules,
    Scales,
    Loops,
    Varies,
    Checks,
    Unknown,
    Things,
}

impl List {
    const ALL: [Self; 9] = [
        Self::Names,
        Self::Rules,
        Self::ColumnRules,
        Self::Scales,
        Self::Loops,
        Self::Varies,
        Self::Checks,
        Self::Unknown,
        Self::Things,
    ];
}

/// One of them. Each list uses what it needs of this.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    /// Of a name, or of the column that a rule is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", with = "area")]
    of: Option<Area>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    formulas: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    words: Vec<String>,
    #[serde(skip_serializing_if = "LookPatch::is_empty")]
    look: LookPatch,
}

/// What a cell holds, as people write it. Its number format is a part of its look.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Content {
    Empty(()),
    Boolean(bool),
    Number(f64),
    Text(String),
    Formula {
        f: String,
    },
    /// One formula that fills so many rows and columns.
    Array {
        array: String,
        size: (u32, u32),
    },
    /// Words of which some stand out: from where to where, and how.
    Marked {
        marked: String,
        runs: Vec<(usize, usize, u8)>,
    },
    Error {
        error: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ThreadChange {
    id: String,
    #[serde(flatten)]
    what: OfThread,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OfThread {
    /// In the tab with this id.
    New(String, Thread),
    Gone,
    Resolved(bool),
    /// It is about something else.
    About(sheet_format::Anchor),
    /// A new comment, or one that says something else.
    Comment(Comment),
    CommentGone(String),
}

impl BookChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it is about more cells than can be done at once, or says other than so many
    /// things of some. Such a change is not received, and nothing is left of it in another state.
    pub fn is_too_large(&self) -> bool {
        let area = |rows: u32, columns: u32| u64::from(rows) * u64::from(columns);
        let mut count = 0_u64;
        for of in &self.sections {
            for (cells, contents) in &of.cells {
                count = count.saturating_add(cells.count());
                if contents.len() != 1 && contents.len() as u64 != cells.count() {
                    return true;
                }
                count = contents.iter().fold(count, |count, content| match content {
                    Content::Array { size, .. } => count.saturating_add(area(size.0, size.1)),
                    _ => count,
                });
            }
            let areas = of.looks.iter().map(|(cells, _)| cells);
            let areas = areas.chain(of.links.iter().map(|(cells, _)| cells));
            let areas = areas.chain(of.answers.iter().map(|(cells, _)| cells));
            let joined = of.merges.iter().filter(|(_, is_joined)| *is_joined);
            let areas = areas.chain(joined.map(|(cells, _)| cells));
            count = areas.fold(count, |count, cells| count.saturating_add(cells.count()));
        }
        count > MOST_CELLS
    }

    /// Whether it does nothing but comment.
    pub fn is_comments(&self) -> bool {
        !self.is_empty() && *self == self.only_comments()
    }

    /// Whether its comments are by somebody with this name, and it changes nobody else's in a
    /// book as it is now. Anybody can settle what is said.
    pub fn is_by(&self, name: &str, book: &Book) -> bool {
        self.threads.iter().all(|ThreadChange { id, what }| {
            let mut threads = book.doc().tabs.iter().flat_map(|tab| &tab.threads);
            let there = threads.find(|thread| thread.id == *id);
            let is_own = |comment: Option<&Comment>| comment.is_none_or(|one| one.author == name);
            let was = |id: &str| {
                let mut comments = there?.comments.iter();
                comments.find(|comment| comment.id == id)
            };
            match what {
                OfThread::New(_, thread) => {
                    let mut comments = thread.comments.iter();
                    comments.all(|comment| is_own(Some(comment)))
                }
                OfThread::Gone | OfThread::About(_) => {
                    is_own(there.and_then(|thread| thread.comments.first()))
                }
                OfThread::Resolved(_) => true,
                OfThread::Comment(comment) => is_own(Some(comment)) && is_own(was(&comment.id)),
                OfThread::CommentGone(id) => is_own(was(id)),
            }
        })
    }

    /// Only what it does to comments.
    pub fn only_comments(&self) -> Self {
        Self {
            threads: self.threads.clone(),
            ..Self::default()
        }
    }

    /// The same for a book, which gives what is new its own numbers unless it did so before.
    fn of(&self, book: &Counters) -> Cow<'_, Self> {
        if self.book.get_or(|| book.clone()).is_same(book) {
            return Cow::Borrowed(self);
        }
        let mut change = self.clone();
        change.book = book.clone().into();
        for op in change.lines.iter_mut().flat_map(|(_, ops)| ops) {
            match op {
                LineOp::Insert { keys, .. } => *keys = Local::default(),
                LineOp::AddColumn { key, .. } => *key = Local::default(),
                _ => {}
            }
        }
        for tab in &mut change.tabs {
            tab.key = Local::default();
        }
        for added in &mut change.added {
            (added.id, added.counts) = Default::default();
        }
        let sections = change.sections.iter_mut();
        for (_, list) in sections.flat_map(|section| &mut section.lists) {
            list.put
                .iter_mut()
                .for_each(|put| put.key = Local::default());
        }
        Cow::Owned(change)
    }

    /// Whether it gives nothing new a number that only this book knows.
    pub fn is_plain(&self) -> bool {
        let mut sections = self.sections.iter();
        !self.has_structure()
            && sections.all(|section| section.lists.is_empty() && section.choices.is_empty())
    }

    fn has_structure(&self) -> bool {
        !(self.gone.is_empty()
            && self.renamed.is_empty()
            && self.lines.is_empty()
            && self.tabs.is_empty()
            && self.added.is_empty()
            && self.texts.is_empty())
    }
}

impl SectionChange {
    fn is_empty(&self) -> bool {
        let none = Self {
            name: self.name.clone(),
            ..Default::default()
        };
        *self == none
    }
}

/// The items of a list in a state, in the order in which the file has them.
type Items = Vec<Item>;

/// Those of a section.
type Bases = std::collections::BTreeMap<List, Items>;

/// Places in a sheet are written as people write them.
trait Place: Sized + std::fmt::Display {
    fn read(text: &str) -> Option<Self>;
}

impl Place for Cells {
    fn read(text: &str) -> Option<Self> {
        Cells::parse(text)
    }
}

impl Place for Area {
    fn read(text: &str) -> Option<Self> {
        Area::parse(text)
    }
}

fn read<'a, P: Place, D: serde::Deserializer<'a>>(text: &str) -> Result<P, D::Error> {
    let error = || serde::de::Error::custom(format!("`{text}` is no place in a sheet"));
    P::read(text).ok_or_else(error)
}

mod area {
    use super::*;

    pub fn serialize<S: serde::Serializer>(area: &Option<Area>, to: S) -> Result<S::Ok, S::Error> {
        area.map(|area| area.to_string()).serialize(to)
    }

    pub fn deserialize<'a, D: serde::Deserializer<'a>>(from: D) -> Result<Option<Area>, D::Error> {
        let text = Option::<String>::deserialize(from)?;
        text.map(|text| read::<Area, D>(&text)).transpose()
    }
}

mod pairs {
    use super::*;

    pub fn serialize<P: Place, T: Serialize, S: serde::Serializer>(
        all: &[(P, T)],
        to: S,
    ) -> Result<S::Ok, S::Error> {
        to.collect_seq(all.iter().map(|(place, of)| (place.to_string(), of)))
    }

    pub fn deserialize<'a, P: Place, T: Deserialize<'a>, D: serde::Deserializer<'a>>(
        from: D,
    ) -> Result<Vec<(P, T)>, D::Error> {
        let all = Vec::<(String, T)>::deserialize(from)?;
        let all = all.into_iter();
        all.map(|(place, of)| Ok((read::<P, D>(&place)?, of)))
            .collect()
    }
}

/// What is there says something, also if that is nothing.
fn is_said<'a, D: serde::Deserializer<'a>>(from: D) -> Result<Option<Option<Answer>>, D::Error> {
    Option::deserialize(from).map(Some)
}
