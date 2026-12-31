//! What a workbook showed when it was saved, to know when it shows something
//! else.

use folio_format::NumberFormat;
use std::collections::HashSet;

use chrono::{DateTime, Local, NaiveDate, SecondsFormat};
use ironcalc_base::{
    clock::at_time,
    types::{Cell, StoredFormula},
};
use sheet_format::{Input, Package, Results, SectionResults, hash_of, is_tab};

use crate::{
    book::{Book, Result, stored_text},
    doc::{Id, Item, Section},
    formula::{Piece, pieces},
    look::GENERAL,
    trace::{Place, Source},
    view::formatted,
};

/// A result that is not the one that the file was saved with.
#[derive(Clone, Debug, PartialEq)]
pub struct Difference {
    pub place: Place,
    pub saved: String,
    pub now: String,
}

/// Two results that differ by less are the same.
const NEARLY: f64 = 1e-9;

pub(crate) fn is_nearly(a: &Input, b: &Input) -> bool {
    match (a, b) {
        (Input::Number(a, _), Input::Number(b, _)) => {
            (a - b).abs() <= NEARLY * a.abs().max(b.abs()).max(1.0)
        }
        (a, b) => a == b,
    }
}

/// How a time is written, and which time that is here. `TODAY()` in another part
/// of the world is what the clock on the wall said there.
fn written_time(seconds: i64) -> String {
    let time = DateTime::from_timestamp(seconds, 0).unwrap_or_default();
    time.with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// This moment, as it is written.
pub(crate) fn time_now() -> String {
    written_time(Local::now().timestamp())
}

/// The day that it is here, as sheets count days.
pub fn today() -> f64 {
    let first = NaiveDate::from_ymd_opt(1899, 12, 30).expect("a day");
    (Local::now().date_naive() - first).num_days() as f64
}

fn read_time(text: &str) -> Option<i64> {
    let time = DateTime::parse_from_rfc3339(text).ok()?;
    let here = time.naive_local().and_local_timezone(Local).earliest();
    Some(here.map_or(time.timestamp(), |here| here.timestamp()))
}

/// Whether a question can have another answer without a change in what it reads.
pub(crate) fn asks_by_chance(sql: &str) -> bool {
    let sql: String = sql.to_lowercase().split_whitespace().collect();
    let words = [
        "random",
        "'now'",
        "current_",
        "date()",
        "time()",
        "julianday()",
        "unixepoch()",
    ];
    words.iter().any(|word| sql.contains(word))
}

impl Book {
    /// Opens what a file has, and compares the results with those saved in it.
    pub fn open_package(package: &Package) -> Self {
        let mut book = Self::open(&package.tabs);
        book.set_home(package);
        book.compare(package);
        book
    }

    /// Puts the tabs in a package, with their results, to save it. A file whose
    /// texts are the same keeps what it has.
    pub fn put_in(&mut self, package: &mut Package) -> Result<()> {
        let files = self.files()?;
        let is_there = package.path().is_some_and(|path| !is_tab(path));
        if is_there && files == package.tabs {
            return Ok(());
        }
        self.differences = None;
        let by_chance = self.sections_by_chance();
        let of_tabs: Vec<Vec<SectionResults>> = self
            .doc
            .tabs
            .iter()
            .map(|tab| {
                let sections = tab.sections().filter(|s| !by_chance.contains(&s.id));
                sections.filter_map(|s| self.results_of(s)).collect()
            })
            .collect();
        package.results.clear();
        // What a result reads can be in a tab without any.
        if of_tabs.iter().any(|sections| !sections.is_empty()) {
            let calculated = written_time(self.calculated);
            let fields = self.fields_read();
            for (file, sections) in files.iter().zip(of_tabs) {
                let results = Results {
                    calculated: calculated.clone(),
                    text: hash_of(&(fields.clone() + &file.text)),
                    sections,
                };
                package
                    .results
                    .insert(file.id.clone(), results.write().into());
            }
        }
        package.tabs = files;
        Ok(())
    }

    /// The results that were not those saved in the file, when it was opened.
    /// After a change there is nothing to compare.
    pub fn differences(&self) -> &[Difference] {
        match &self.differences {
            Some((state, differences)) if *state == self.state() => differences,
            _ => &[],
        }
    }

    /// Finds how the results differ from those that were saved in a file that has
    /// the tabs of this book. If somebody changed a text without the program,
    /// there is nothing to compare: a result can read another tab, or a field.
    pub fn compare(&mut self, package: &Package) {
        self.differences = None;
        let fields = self.fields_read();
        let saved = package.tabs.iter().map(|tab| {
            let results = Results::read(package.results.get(&tab.id)?)?;
            (results.text == hash_of(&(fields.clone() + &tab.text))).then_some(results)
        });
        let Some(saved) = saved.collect::<Option<Vec<Results>>>() else {
            return;
        };
        let Some(first) = saved.first() else {
            return;
        };
        // What depends on the time is compared as it was then.
        let time = read_time(&first.calculated).filter(|_| self.uses_time());
        if let Some(time) = time {
            at_time(time * 1000, || self.calculate());
        }
        let differences: Vec<_> = saved
            .into_iter()
            .flat_map(|results| results.sections)
            .flat_map(|section| self.compare_section(section))
            .collect();
        if time.is_some() {
            self.recalculate();
        }
        if !differences.is_empty() {
            self.differences = Some((self.state(), differences));
        }
    }

    fn compare_section(&self, saved: SectionResults) -> Vec<Difference> {
        let Some(section) = self.doc.named(&saved.name) else {
            return Vec::new();
        };
        // Both go row by row.
        let mut saved = saved.cells;
        saved.sort_by_key(|(cell, _)| *cell);
        let mut saved = saved.into_iter().peekable();
        let mut differences = Vec::new();
        let mut add = |(row, column), saved: &Input, now: &Input| {
            let format = match now {
                Input::Number(_, Some(format)) => format,
                _ => GENERAL,
            };
            let show = |value: &Input| match value {
                Input::Empty => "empty".into(),
                value => formatted(value, format, NumberFormat::ENGLISH).text,
            };
            let (mut was, mut is) = (show(saved), show(now));
            if was == is {
                // The format hides it.
                let plain = |value: &Input| match value {
                    Input::Number(number, _) => number.to_string(),
                    value => value.write(),
                };
                (was, is) = (plain(saved), plain(now));
            }
            differences.push(Difference {
                place: (section.id, row, column),
                saved: was,
                now: is,
            });
        };
        let now = self.results_of(section).map(|results| results.cells);
        for (cell, now) in now.unwrap_or_default() {
            while let Some((cell, gone)) = saved.next_if(|(there, _)| *there < cell) {
                add(cell, &gone, &Input::Empty);
            }
            let was = saved.next_if(|(there, _)| *there == cell);
            let was = was.map(|(_, value)| value).unwrap_or_default();
            if !is_nearly(&was, &now) {
                add(cell, &was, &now);
            }
        }
        for (cell, gone) in saved {
            add(cell, &gone, &Input::Empty);
        }
        differences
    }

    /// What nobody typed in a section. `None` if nothing in it is calculated.
    fn results_of(&self, section: &Section) -> Option<SectionResults> {
        let (rows, columns) = section.size();
        let shown = self.shown_only(section);
        let is_report = section.report().is_some();
        let mut is_calculated = is_report;
        let mut cells = Vec::new();
        for (row, column, cell) in self.worksheet(section.id).sheet_data.cells() {
            let (row, column) = (row as u32, column as u32);
            // Beside a table are its checks, and above a report its names.
            if row > rows || column > columns || is_report && row == 1 {
                continue;
            }
            let is_result = is_report
                || cell.has_formula()
                || matches!(*cell, Cell::SpillCell { .. })
                || shown.iter().any(|cells| cells.contains(row, column));
            if !is_result {
                continue;
            }
            is_calculated = true;
            match self.value_of(&cell) {
                Input::Empty => {}
                value => cells.push(((row, column), value)),
            }
        }
        let name = section.name.clone();
        is_calculated.then_some(SectionResults { name, cells })
    }

    /// Every formula once, also those of names, as the engine has them.
    pub(crate) fn all_formulas(&self) -> impl Iterator<Item = &str> {
        let sheets = self.model.workbook.worksheets.iter();
        let formulas = sheets.flat_map(|sheet| &sheet.shared_formulas);
        formulas.map(|formula: &StoredFormula| stored_text(formula))
    }

    fn uses_time(&self) -> bool {
        self.all_formulas()
            .any(|text| text.contains("NOW(") || text.contains("TODAY("))
    }

    /// The sections with results that are others each time, and those that read
    /// them. There is nothing to compare in them.
    pub(crate) fn sections_by_chance(&self) -> HashSet<Id> {
        let is_possible = self.all_formulas().any(|text| text.contains("RAND"))
            || self
                .doc
                .sections()
                .filter_map(Section::report)
                .any(|report| asks_by_chance(&report.sql));
        let mut by_chance = HashSet::new();
        if !is_possible {
            return by_chance;
        }
        let mut reads: Vec<(Id, HashSet<Id>)> = Vec::new();
        for section in self.doc.sections() {
            let (read, is_by_chance) = self.sections_read_by(section);
            if is_by_chance {
                by_chance.insert(section.id);
            }
            reads.push((section.id, read));
        }
        loop {
            let before = by_chance.len();
            for (id, read) in &reads {
                if !read.is_disjoint(&by_chance) {
                    by_chance.insert(*id);
                }
            }
            if by_chance.len() == before {
                return by_chance;
            }
        }
    }

    /// The sections that the question or the formulas of one read, and whether
    /// its results are others each time.
    pub(crate) fn sections_read_by(&self, section: &Section) -> (HashSet<Id>, bool) {
        let mut read = HashSet::new();
        let mut is_by_chance = false;
        let mut formulas: Vec<String> = Vec::new();
        if let Some(report) = section.report() {
            is_by_chance = asks_by_chance(&report.sql);
            if let Ok((_, seen)) = self.database.ask(&report.sql, false) {
                read.extend(self.columns_read(&seen).into_iter().map(|(id, _)| id));
            }
            formulas.extend(report.formula.map(|item| self.item(item)));
        } else {
            let mut seen = HashSet::new();
            for (row, column, cell) in self.worksheet(section.id).sheet_data.cells() {
                if let Some(formula) = cell.get_formula()
                    && seen.insert(formula)
                    && let Some(text) = self.raw_formula((section.id, row as u32, column as u32))
                {
                    formulas.push(text);
                }
            }
        }
        for text in formulas {
            let mut names = HashSet::new();
            match self.reads_by_name(&text, &mut names) {
                Reads::Chance => is_by_chance = true,
                Reads::Anything => read.extend(self.doc.sections().map(|section| section.id)),
                Reads::Known => {}
            }
            let sources = self.sources(&text, section.id).into_iter();
            read.extend(sources.map(Source::section));
        }
        (read, is_by_chance)
    }

    /// What the functions of a formula read, and those of the names it uses.
    fn reads_by_name(&self, formula: &str, seen: &mut HashSet<Item>) -> Reads {
        let mut reads = Reads::Known;
        for piece in pieces(formula) {
            reads = reads.max(match piece {
                Piece::Function(name) if name.starts_with("RAND") => Reads::Chance,
                Piece::Function("INDIRECT" | "OFFSET") => Reads::Anything,
                Piece::Name(name) => {
                    let item = name.strip_prefix("_n").and_then(|item| item.parse().ok());
                    match item.filter(|item| seen.insert(*item)) {
                        Some(item) => self.reads_by_name(&self.item(item), seen),
                        None => Reads::Known,
                    }
                }
                _ => Reads::Known,
            });
        }
        reads
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Reads {
    Known,
    /// It is only known when it is calculated.
    Anything,
    Chance,
}
