//! What a workbook has besides what is in the cells of the engine.

use std::{collections::BTreeMap, sync::Arc};

use sheet_format::{
    Answers, ButtonColumn, Comment, CommentAnchor, Found, Input, Look, Miscount, Note, Paper,
    Problem, Section as Written, Totals,
};

use crate::{
    answers::OfTable,
    change::lines::{Counters, Kept, next},
    things::Placed,
    watch::Watched,
};

/// A section, for as long as it exists: the number of its sheet in the engine.
pub type Id = u32;

/// A row of the hidden sheet, whose formula has a reference that must follow
/// its cells when others are inserted, deleted or moved.
pub(crate) type Item = i32;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub tabs: Vec<Tab>,
    /// The keys of columns, by which formulas know them, and of tabs; and other numbers.
    pub(crate) counters: Counters,
    /// `Payments[[Tax]:[Total]]` in some formula.
    pub(crate) spans: Vec<(Id, u32, u32)>,
    /// Lists to choose from that are in cells, as `=Clients[Name]`: the section
    /// that uses it, the text there, and what follows those cells.
    pub(crate) lists: Vec<(Id, String, Item)>,
    /// What something outside of the book shows, by a key that is never used
    /// again.
    pub(crate) watches: Vec<(u64, Watched)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    /// Which one it is, for as long as the book is open, also after it gets
    /// another name or place.
    pub key: u32,
    /// Which part of the folio it is.
    pub id: String,
    pub file: String,
    pub name: String,
    pub(crate) newline: &'static str,
    pub blocks: Vec<Block>,
    pub threads: Vec<Thread>,
    /// What its file says of answers that are not there.
    pub(crate) lost_answers: Arc<Answers>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// Folio Text.
    /// The empty lines around the sections.
    Space(Arc<str>),
    /// What cannot be read as a section.
    Broken(Arc<str>, Problem),
    Section(Box<Section>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub id: Id,
    pub name: String,
    /// Its text in the file, if it still says the same.
    pub(crate) written: Option<Arc<str>>,
    /// Its text before the last changes: what these did not touch keeps its
    /// spelling.
    pub(crate) earlier: Option<Arc<str>>,
    /// The records of a table that have too few places or too many, as long as
    /// nobody edits them. A grid has its `added`.
    pub(crate) miscounts: Vec<Miscount>,
    /// Options that are not known.
    pub(crate) unknown: Vec<String>,
    /// Where the answers in a table come from, and the text of a report. They
    /// are not in its text.
    pub(crate) answers: Arc<OfTable>,
    /// What was found for the records of a table. It is not in its text either.
    pub(crate) found: Option<Arc<Found>>,
    /// Which line is which.
    pub(crate) kept: Kept,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Folio Text.
    Text(String),
    Grid(Grid),
    Table(Table),
    Report(Report),
    /// Side by side, in order.
    Charts(Vec<Placed>),
    /// They choose what the reports of the sheet read.
    Buttons(Vec<ButtonColumn>),
}

/// A look for the cells where a formula says yes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rule<T> {
    pub of: T,
    pub look: Look,
    pub when: Item,
}

/// Those of a column of a table or a report by its name, or of all.
pub(crate) type ColumnRule = Rule<Option<String>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub rows: u32,
    pub columns: u32,
    /// How small it can get by itself when its end is emptied: the size that
    /// someone gave it.
    pub(crate) least: (u32, u32),
    /// The rows and the columns that its text has more than it says.
    pub(crate) added: (Added, Added),
    pub freeze: Option<(u32, u32)>,
    pub plain: bool,
    pub paper: Paper,
    pub(crate) names: Vec<(String, Item)>,
    pub(crate) loops: Vec<(Item, Option<f64>)>,
    /// The cells, and the inputs that take the values above and on the left.
    pub(crate) varies: Vec<(Item, Option<Item>, Option<Item>)>,
    pub(crate) checks: Vec<Item>,
    pub(crate) choices: Vec<(Item, String)>,
    /// In order: a later one wins.
    pub(crate) rules: Vec<Rule<Item>>,
    /// Colours by the values of some cells.
    pub(crate) scales: Vec<(Item, String)>,
    /// What lies on the cells, from the back to the front.
    pub(crate) things: Vec<Placed>,
    /// Words about the look of some cells that are not known.
    pub(crate) unknown: Vec<(Item, Vec<String>)>,
}

/// How many rows or columns someone added in the text of a grid without the
/// program, as long as nobody says that they are right.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Added {
    pub count: u32,
    /// The last one. Where they were put is not known, so they are the ones at
    /// the end.
    pub last: u32,
}

impl Added {
    /// The text says this number for this size.
    pub fn new(said: u32, size: u32) -> Self {
        Added {
            count: size.saturating_sub(said),
            last: size,
        }
    }

    /// What the text says for this size, if it is another one.
    pub fn said(self, size: u32) -> Option<u32> {
        (self.count > 0 && self.count < size).then(|| size - self.count)
    }

    /// The program puts some before this one.
    pub fn insert(&mut self, at: u32, count: u32) {
        if at <= self.last {
            self.last += count;
        }
    }

    /// The program deletes some, and there are `left`.
    pub fn delete(&mut self, first: u32, count: u32, left: u32) {
        let last = first + count - 1;
        let among = |from: u32, to: u32| (last.min(to) + 1).saturating_sub(first.max(from));
        let gone = among(self.last + 1 - self.count, self.last);
        self.last -= among(1, self.last);
        self.count -= gone;
        self.shrink(left);
    }

    /// The end was emptied. That does not say that what is left is right.
    pub fn shrink(&mut self, left: u32) {
        self.last = self.last.min(left);
        if self.count >= left {
            self.count = 0;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// What is behind the names of its columns, and behind every second record.
    pub look: Look,
    /// What an AI finds its records with.
    pub question: Option<String>,
    pub columns: Vec<Column>,
    pub(crate) rules: Vec<ColumnRule>,
    pub(crate) checks: Vec<Item>,
    pub records: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub(crate) key: u32,
    pub name: String,
    pub look: Look,
    pub(crate) formula: Option<Item>,
    /// What an AI answers for each record.
    pub question: Option<String>,
}

impl Column {
    pub fn is_calculated(&self) -> bool {
        self.formula.is_some()
    }

    /// As the file has it, to read and write values of its kind.
    pub fn typed(&self) -> sheet_format::Column {
        sheet_format::Column {
            name: self.name.clone(),
            look: self.look.clone(),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// What it shows, in order. Each has all of its look, also what it takes
    /// from the values that go across.
    pub columns: Vec<Column>,
    /// The looks as they are written, by the name of a column, also of one that
    /// it does not have now.
    pub(crate) looks: Vec<(String, Look)>,
    pub(crate) rules: Vec<ColumnRule>,
    /// The column whose values become columns.
    pub across: Option<String>,
    pub totals: Totals,
    /// The groups of which only the total is seen, as they are written.
    pub folded: Vec<String>,
    /// The rows of the totals with what each adds up, and whether the last column has them.
    pub(crate) total_rows: BTreeMap<u32, Group>,
    pub(crate) has_side: bool,
    /// The values of the columns that went across.
    pub(crate) crossed: Vec<Input>,
    /// How many columns stay at the left then, and what the values are called.
    pub(crate) turned: Option<(usize, String)>,
    /// The question. Empty if there is a formula.
    pub sql: String,
    /// It takes the place of the question.
    pub(crate) formula: Option<Item>,
    /// So does the text that an AI writes. It has no columns then.
    pub note: Option<Note>,
    /// Why there is no answer.
    pub problem: Option<String>,
    pub records: u32,
}

/// The rows that a total stands under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    pub first: u32,
    /// So many of the first columns have the same value in all of them. Those of the total of
    /// everything have nothing in common.
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub id: String,
    pub anchor: Anchor,
    pub resolved: bool,
    pub comments: Vec<Comment>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Anchor {
    Cells(Id, Item),
    Text(CommentAnchor),
    /// The section is not there.
    Lost(String, sheet_format::Cells),
}

impl Doc {
    pub fn sections(&self) -> impl Iterator<Item = &Section> {
        self.tabs.iter().flat_map(Tab::sections)
    }

    pub(crate) fn sections_mut(&mut self) -> impl Iterator<Item = &mut Section> {
        self.tabs.iter_mut().flat_map(|tab| {
            tab.blocks.iter_mut().filter_map(|block| match block {
                Block::Section(section) => Some(&mut **section),
                _ => None,
            })
        })
    }

    pub fn section(&self, id: Id) -> Option<&Section> {
        self.sections().find(|section| section.id == id)
    }

    pub(crate) fn section_mut(&mut self, id: Id) -> Option<&mut Section> {
        self.sections_mut().find(|section| section.id == id)
    }

    /// Without regard to capitals, as in a formula.
    pub fn named(&self, name: &str) -> Option<&Section> {
        let name = name.to_lowercase();
        self.sections()
            .find(|section| section.name.to_lowercase() == name)
    }

    /// The tab of a section, and its place among the blocks of it.
    pub fn place(&self, id: Id) -> Option<(usize, usize)> {
        self.tabs.iter().enumerate().find_map(|(tab, it)| {
            let block = it
                .blocks
                .iter()
                .position(|b| matches!(b, Block::Section(section) if section.id == id))?;
            Some((tab, block))
        })
    }

    pub(crate) fn key(&self) -> u32 {
        next(&self.counters.key)
    }
}

impl Tab {
    pub fn sections(&self) -> impl Iterator<Item = &Section> {
        self.blocks.iter().filter_map(|block| match block {
            Block::Section(section) => Some(&**section),
            _ => None,
        })
    }
}

impl Grid {
    /// Where its text says less than it has.
    pub(crate) fn miscounts(&self) -> Vec<Miscount> {
        let (rows, columns) = (
            self.added.0.said(self.rows),
            self.added.1.said(self.columns),
        );
        let rows = rows.map(|said| Miscount::Rows {
            said,
            has: self.rows,
        });
        let columns = columns.map(|said| Miscount::Columns {
            said,
            has: self.columns,
        });
        rows.into_iter().chain(columns).collect()
    }
}

impl Section {
    /// Without what it holds, which is filled in later.
    pub(crate) fn new(id: Id, section: &Written) -> Self {
        Self {
            id,
            name: section.name().into(),
            written: None,
            earlier: None,
            miscounts: Vec::new(),
            unknown: section.unknown().to_vec(),
            answers: Arc::default(),
            found: None,
            kept: match section {
                Written::Grid(_) => Kept::of_grid(),
                _ => Kept::default(),
            },
            kind: match section {
                Written::Text(_) => Kind::Text(String::new()),
                Written::Grid(_) => Kind::Grid(Grid::default()),
                Written::Table(_) => Kind::Table(Table::default()),
                Written::Report(_) => Kind::Report(Report::default()),
                Written::Charts(_) => Kind::Charts(Vec::new()),
                Written::Buttons(_) => Kind::Buttons(Vec::new()),
            },
        }
    }

    pub fn grid(&self) -> Option<&Grid> {
        match &self.kind {
            Kind::Grid(grid) => Some(grid),
            _ => None,
        }
    }

    pub fn table(&self) -> Option<&Table> {
        match &self.kind {
            Kind::Table(table) => Some(table),
            _ => None,
        }
    }

    /// Whether it is charts.
    pub fn is_charts(&self) -> bool {
        matches!(self.kind, Kind::Charts(_))
    }

    /// Whether a formula or a question can read it.
    pub fn has_cells(&self) -> bool {
        self.words().is_none() && !matches!(self.kind, Kind::Charts(_) | Kind::Buttons(_))
    }

    /// The columns with buttons, if it has these.
    pub fn buttons(&self) -> &[ButtonColumn] {
        match &self.kind {
            Kind::Buttons(columns) => columns,
            _ => &[],
        }
    }

    /// What lies on the cells of a grid, or the charts of a section of them.
    pub(crate) fn things(&self) -> &[Placed] {
        match &self.kind {
            Kind::Grid(grid) => &grid.things,
            Kind::Charts(charts) => charts,
            _ => &[],
        }
    }

    pub(crate) fn things_mut(&mut self) -> Option<&mut Vec<Placed>> {
        match &mut self.kind {
            Kind::Grid(grid) => Some(&mut grid.things),
            Kind::Charts(charts) => Some(charts),
            _ => None,
        }
    }

    /// A report with columns, and not one with a text.
    pub fn report(&self) -> Option<&Report> {
        match &self.kind {
            Kind::Report(report) if report.note.is_none() => Some(report),
            _ => None,
        }
    }

    /// The text of a report that an AI writes.
    pub fn note(&self) -> Option<&Note> {
        match &self.kind {
            Kind::Report(report) => report.note.as_ref(),
            _ => None,
        }
    }

    /// What it says, if it is a text and has no cells, whoever wrote it.
    pub fn words(&self) -> Option<&str> {
        match &self.kind {
            Kind::Text(text) => Some(text),
            _ => self.note().map(|note| &*note.text),
        }
    }

    pub(crate) fn words_mut(&mut self) -> Option<&mut String> {
        match &mut self.kind {
            Kind::Text(text) => Some(text),
            Kind::Report(report) => report.note.as_mut().map(|note| &mut note.text),
            _ => None,
        }
    }

    /// It says something else than its text now, which is written anew.
    pub(crate) fn forget_text(&mut self) {
        self.earlier = self.written.take();
    }

    /// The named columns of a table or a report.
    pub fn columns(&self) -> &[Column] {
        match &self.kind {
            Kind::Text(_) | Kind::Grid(_) | Kind::Charts(_) | Kind::Buttons(_) => &[],
            Kind::Table(table) => &table.columns,
            Kind::Report(report) => &report.columns,
        }
    }

    /// How many rows and columns it shows. The first row of a table and of an
    /// report has the names of the columns.
    pub fn size(&self) -> (u32, u32) {
        match &self.kind {
            Kind::Text(_) | Kind::Charts(_) | Kind::Buttons(_) => (1, 0),
            Kind::Grid(grid) => (grid.rows, grid.columns),
            Kind::Table(table) => (table.records + 1, table.columns.len() as u32),
            Kind::Report(report) => (report.records + 1, report.columns.len() as u32),
        }
    }

    /// The last row of a table or of a report that is not the total of all.
    pub(crate) fn last_record(&self) -> u32 {
        let last = self.size().0;
        match self.report() {
            Some(report) if report.totals.below && report.total_rows.contains_key(&last) => {
                last - 1
            }
            _ => last,
        }
    }

    /// How many rows there are without the names and the totals.
    pub fn records(&self) -> u32 {
        let totals = self.report().map_or(0, |report| report.total_rows.len());
        self.size().0.saturating_sub(1 + totals as u32)
    }

    /// Whether a row of a report adds up others.
    pub fn is_total(&self, row: u32) -> bool {
        self.report()
            .is_some_and(|report| report.total_rows.contains_key(&row))
    }

    /// The columns without the totals at the right.
    pub fn columns_of_records(&self) -> u32 {
        self.size().1 - u32::from(self.report().is_some_and(|report| report.has_side))
    }

    /// The choices of its cells or columns, as they are written.
    pub(crate) fn choice_texts(&mut self) -> Vec<&mut String> {
        match &mut self.kind {
            Kind::Grid(grid) => grid.choices.iter_mut().map(|(_, text)| text).collect(),
            Kind::Table(table) => {
                let columns = table.columns.iter_mut();
                columns.filter_map(|c| c.look.choice_mut()).collect()
            }
            Kind::Text(_) | Kind::Report(_) | Kind::Charts(_) | Kind::Buttons(_) => Vec::new(),
        }
    }

    /// The looks with a condition of a table or a report.
    pub(crate) fn column_rules(&self) -> &[ColumnRule] {
        match &self.kind {
            Kind::Text(_) | Kind::Grid(_) | Kind::Charts(_) | Kind::Buttons(_) => &[],
            Kind::Table(table) => &table.rules,
            Kind::Report(report) => &report.rules,
        }
    }

    pub(crate) fn column_rules_mut(&mut self) -> Option<&mut Vec<ColumnRule>> {
        match &mut self.kind {
            Kind::Text(_) | Kind::Grid(_) | Kind::Charts(_) | Kind::Buttons(_) => None,
            Kind::Table(table) => Some(&mut table.rules),
            Kind::Report(report) => Some(&mut report.rules),
        }
    }

    pub(crate) fn items(&self) -> Vec<Item> {
        match &self.kind {
            Kind::Text(_) | Kind::Buttons(_) => Vec::new(),
            Kind::Charts(charts) => charts.iter().flat_map(Placed::items).collect(),
            Kind::Grid(grid) => {
                let names = grid.names.iter().map(|(_, item)| *item);
                let loops = grid.loops.iter().map(|(item, _)| *item);
                let varies = grid.varies.iter();
                let varies = varies
                    .flat_map(|(cells, across, down)| [Some(*cells), *across, *down])
                    .flatten();
                let choices = grid.choices.iter().map(|(item, _)| *item);
                let unknown = grid.unknown.iter().map(|(item, _)| *item);
                let scales = grid.scales.iter().map(|(item, _)| *item);
                let rules = grid.rules.iter().flat_map(|rule| [rule.of, rule.when]);
                let checks = grid.checks.iter().copied();
                names
                    .chain(loops)
                    .chain(varies)
                    .chain(checks)
                    .chain(choices)
                    .chain(unknown)
                    .chain(scales)
                    .chain(rules)
                    .chain(grid.things.iter().flat_map(Placed::items))
                    .collect()
            }
            Kind::Table(table) => {
                let formulas = table.columns.iter().filter_map(|column| column.formula);
                let rules = table.rules.iter().map(|rule| rule.when);
                let checks = table.checks.iter().copied();
                formulas.chain(checks).chain(rules).collect()
            }
            Kind::Report(report) => {
                let rules = report.rules.iter().map(|rule| rule.when);
                rules.chain(report.formula).collect()
            }
        }
    }
}
