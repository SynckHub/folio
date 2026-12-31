//! A workbook in memory: the engine with a sheet for each section, and what
//! the file says besides.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
};

use ironcalc_base::{
    COLUMN_WIDTH_FACTOR, Model, ROW_HEIGHT_FACTOR, SensitivityTable, Snapshot,
    expressions::token::Error,
    types::{
        Cell, Col, FormulaValue, MergedCell, Outline, Row, StoredFormula, Styles, Theme, Worksheet,
    },
};
use serde::{Deserialize, Serialize};
use sheet_format::{
    self as format, Area, Attribute, Cells, Emphasis, Input, Kind as Holds, Look, Looks,
    MAX_COLUMNS, MAX_ROWS, Marked, Miscount, ONLY_MARKS, Part, Problem, Section as Written,
    cell_name, rectangles, without_covered,
};

use crate::{
    change::{BookState, lines::next},
    doc::{
        Added, Anchor, Block, Column, Doc, Grid, Id, Item, Kind, Report, Section, Tab, Table,
        Thread,
    },
    documents::Home,
    fields::field_in,
    formula::{Piece, pieces, quote, unquote},
    look::{
        Usual, is_general, is_locked, is_usual, kind_of, look_of, marks_of, plain_style, style_of,
    },
    rules::{Marks, formula_at, link_text},
    saved::Difference,
    sql::{Database, shows_a_date},
    trace::Place,
    words::{At, Words, area_of, fixed, unfixed},
};

pub type Result<T, E = String> = std::result::Result<T, E>;

/// How many steps can be undone.
const STEPS: usize = 200;

pub struct Book {
    pub(crate) model: Model<'static>,
    pub(crate) doc: Arc<Doc>,
    pub(crate) database: Database,
    pub(crate) now: Snapshot,
    pub(crate) undo: Vec<Done>,
    pub(crate) redo: Vec<Done>,
    pub(crate) theme: Theme,
    /// Sections that use a report that needs them.
    pub(crate) circles: HashSet<Id>,
    /// Whether the loops that are intended settled.
    pub(crate) settled: bool,
    /// The looks that cells have because of their values.
    pub(crate) marks: Arc<Marks>,
    /// When the results were calculated, in seconds since 1970.
    pub(crate) calculated: i64,
    /// How the results differ from those that were saved, in which state.
    pub(crate) differences: Option<(u64, Vec<Difference>)>,
    /// Where the files are that it names.
    pub(crate) home: Home,
    /// How numbers look where the folio does not say it. It is in no file.
    pub(crate) usual_numbers: Option<folio_format::NumberFormat>,
    /// The texts of which a part stands out, by their number in the engine, which keeps their
    /// words. Like those, they stay.
    marked: HashMap<i32, Arc<Marked>>,
    numbers: HashMap<Arc<Marked>, i32>,
    /// Number formats by style, without the general one.
    formats: Mutex<HashMap<i32, Option<Arc<str>>>>,
    seen: Mutex<Seen>,
    /// Formulas whose columns went away.
    pub(crate) again: Vec<Again>,
    /// While something is being changed: the state that the kept texts and the
    /// results are of.
    pub(crate) base: Option<Step>,
    /// How many places were ever watched.
    pub(crate) watches: u64,
    /// Which state this is, and how many there were.
    pub(crate) state: u64,
    pub(crate) states: u64,
    /// The text that the last step was written in, if one can go on in it.
    pub(crate) typing: Option<(usize, usize)>,
    /// Whether it works out results, or only holds what is written in it.
    pub(crate) calculates: bool,
    /// It does what a change says, which has to come out the same for all who have the book: so
    /// nothing may depend on results.
    pub(crate) receives: bool,
    /// When it calculates, if that is not now and here.
    pub(crate) moment: Option<Moment>,
}

/// What was worked out for a state of the book, to have it again.
#[derive(Default)]
pub(crate) struct Seen {
    pub of: (u64, i64),
    /// The hash of what a reader sees in the sections that a text is made from.
    pub hashes: HashMap<Id, String>,
    /// The cells behind what each document of the folio shows.
    pub origins: HashMap<usize, Arc<HashSet<(Id, Cells)>>>,
    /// What the cells that are selected have together, which is shown all the time.
    pub totals: Option<((Id, Vec<Cells>), crate::Totals)>,
}

impl Seen {
    pub fn clear(&mut self) {
        self.hashes.clear();
        self.origins.clear();
        self.totals = None;
    }

    /// What is known of this state.
    pub fn at(&mut self, state: (u64, i64)) -> &mut Self {
        if self.of != state {
            self.clear();
            self.of = state;
        }
        self
    }
}

/// A state to go back to, and what was done from there.
#[derive(Clone)]
pub(crate) struct Step {
    pub label: String,
    pub snapshot: Snapshot,
    pub doc: Arc<Doc>,
    pub circles: HashSet<Id>,
    pub settled: bool,
    pub marks: Arc<Marks>,
    pub calculated: i64,
    pub state: u64,
    /// Formulas to read again, see [`Book::again`].
    pub again: Vec<Again>,
}

/// What one step did.
pub(crate) struct Done {
    before: Step,
    /// The state after it, once somebody else did something since. Without that it is the state
    /// before the next one, or how the book is now.
    after: Option<Step>,
}

/// The sheet with what belongs to no cell. No section can have this name.
pub(crate) const HIDDEN: &str = "[]";

/// A formula that is only there to follow its cells is not calculated.
const APART: &str = "IF(FALSE,";

/// The end of a check whose two sides can differ by what nobody can see.
const NEARLY: &str = "<1e-6,FALSE)))";

/// Calculations leave tiny differences, so a check that two sides are the same
/// does not count them. Of several results, each must be true.
fn forgiving(check: &str) -> String {
    let mut signs = outside(check).filter(|(_, c)| "=<>".contains(*c));
    match (signs.next(), signs.next()) {
        (Some((at, '=')), None) => {
            let (left, right) = (&check[..at], &check[at + 1..]);
            format!("AND(IF({check},TRUE,IFERROR(ABS(({left})-({right})){NEARLY}")
        }
        _ => format!("AND({check})"),
    }
}

/// The check that was made forgiving.
fn strict(check: &str) -> &str {
    let nearly = check
        .strip_prefix("AND(IF(")
        .filter(|c| c.ends_with(NEARLY))
        .and_then(|inside| Some(&inside[..outside(inside).find(|(_, c)| *c == ',')?.0]));
    let all = check
        .strip_prefix("AND(")
        .and_then(|inside| inside.strip_suffix(')'));
    nearly.or(all).unwrap_or(check)
}

/// The characters that are in no text, name or bracket.
fn outside(formula: &str) -> impl Iterator<Item = (usize, char)> {
    let mut quote = None;
    let mut depth = 0;
    formula.char_indices().filter(move |(_, c)| {
        match (quote, c) {
            (Some(end), c) if end == *c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(*c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth -= 1,
            _ => return depth == 0,
        }
        false
    })
}

impl Default for Book {
    fn default() -> Self {
        Self::new()
    }
}

/// Where this computer is, for what day `TODAY()` is.
pub(crate) fn time_zone() -> &'static str {
    static HERE: LazyLock<String> = LazyLock::new(|| {
        let known = ironcalc_base::get_all_timezones();
        let here = iana_time_zone::get_timezone().ok();
        let here = here.filter(|zone| known.contains(zone));
        here.unwrap_or_else(|| "UTC".into())
    });
    &HERE
}

/// When and where a workbook calculates, and by which chance. With the same one everybody has the
/// same results of `NOW()`, `TODAY()` and `RAND()`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moment {
    /// Since 1970.
    pub seconds: i64,
    /// As the IANA calls it.
    pub zone: String,
    pub seed: u64,
}

/// One result of a sensitivity table: a formula, as if some cells held other
/// values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trial {
    pub formula: String,
    /// The name or the place of each cell, and what it holds this time.
    pub inputs: Vec<(String, String)>,
}

impl Book {
    /// Without tabs.
    pub fn new() -> Self {
        let mut model = Model::new_empty(HIDDEN, "en", time_zone(), "en")
            .expect("the engine has this language");
        model.workbook.worksheets[0].set_name(HIDDEN);
        // What `CELL("filename")` says.
        model.workbook.name = "Workbook".into();
        model.workbook.styles.fonts[0] = plain_style().font;
        model.parse_again();
        let now = model.snapshot(None);
        let theme = model.get_theme();
        Self {
            model,
            doc: Arc::default(),
            database: Database::new(),
            now,
            undo: Vec::new(),
            redo: Vec::new(),
            theme,
            circles: HashSet::new(),
            settled: true,
            marks: Arc::default(),
            calculated: 0,
            differences: None,
            home: Home::default(),
            usual_numbers: None,
            marked: HashMap::new(),
            numbers: HashMap::new(),
            formats: Mutex::default(),
            seen: Mutex::default(),
            again: Vec::new(),
            base: None,
            watches: 0,
            state: 0,
            states: 0,
            typing: None,
            calculates: true,
            receives: false,
            moment: None,
        }
    }

    /// The number format of a style, if it is not the general one.
    pub(crate) fn number_format(&self, style: i32) -> Option<Arc<str>> {
        let mut formats = self.formats.lock().unwrap_or_else(PoisonError::into_inner);
        let format = formats.entry(style).or_insert_with(|| {
            let style = self.model.workbook.styles.get_style(style).ok()?;
            (!is_general(&style.num_fmt)).then(|| style.num_fmt.into())
        });
        format.clone()
    }

    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    pub(crate) fn doc_mut(&mut self) -> &mut Doc {
        self.seen().clear();
        Arc::make_mut(&mut self.doc)
    }

    pub fn section(&self, id: Id) -> Result<&Section> {
        self.doc
            .section(id)
            .ok_or_else(|| "the section is not there any more".into())
    }

    /// The sheet of a section in the engine.
    pub(crate) fn sheet(&self, id: Id) -> u32 {
        self.model
            .workbook
            .worksheets
            .iter()
            .position(|sheet| sheet.sheet_id == id)
            .expect("every section has a sheet") as u32
    }

    pub(crate) fn worksheet(&self, id: Id) -> &Worksheet {
        &self.model.workbook.worksheets[self.sheet(id) as usize]
    }

    pub(crate) fn worksheet_mut(&mut self, id: Id) -> &mut Worksheet {
        self.seen().clear();
        let sheet = self.sheet(id);
        &mut self.model.workbook.worksheets[sheet as usize]
    }

    // Steps -------------------------------------------------------------------

    /// Does something as one step to undo, or nothing at all. A change can be
    /// made of others: each sees what the ones before it did, and one that
    /// fails takes back only itself.
    pub fn change<T>(
        &mut self,
        label: &str,
        change: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let outer = self.base.take();
        let is_part = outer.is_some();
        if let Some(base) = outer {
            self.finish(&base);
        }
        let before = self.step(label);
        self.base = Some(before.clone());
        let result = change(self);
        if result.is_ok() && !is_part {
            self.drop_empty_ends(&before.snapshot);
        }
        let base = self.base.take().expect("a part leaves one");
        if result.is_err() {
            self.go_to(before.clone());
            self.base = is_part.then_some(before);
            return result;
        }
        self.finish(&base);
        if is_part {
            self.base = Some(self.step(label));
            return result;
        }
        let same = *before.doc == *self.doc && self.same_as(&before);
        if !same {
            self.typing = None;
            self.push_step(before);
        }
        result
    }

    fn push_step(&mut self, before: Step) {
        self.undo.push(Done {
            before,
            after: None,
        });
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.states += 1;
        self.state = self.states;
    }

    /// Which state the book is in. Undo gives the number of the state before.
    pub fn state(&self) -> u64 {
        self.state
    }

    /// The state, and when it was calculated, if nothing is being changed.
    pub(crate) fn settled_state(&self) -> Option<(u64, i64)> {
        self.base.is_none().then_some((self.state, self.calculated))
    }

    /// A step of its own, unless they go on in the same place.
    pub(crate) fn begin_typing(&mut self, label: &str, place: (usize, usize), goes_on: bool) {
        let is_last = |done: &Done| done.after.is_none();
        let is_last = self.undo.last().is_some_and(is_last);
        if goes_on && is_last && self.typing == Some(place) && self.redo.is_empty() {
            self.states += 1;
            self.state = self.states;
        } else {
            let before = self.step(label);
            self.push_step(before);
        }
        self.typing = Some(place);
    }

    pub(crate) fn step(&self, label: &str) -> Step {
        Step {
            label: label.into(),
            snapshot: self.now.clone(),
            doc: Arc::clone(&self.doc),
            circles: self.circles.clone(),
            settled: self.settled,
            marks: Arc::clone(&self.marks),
            calculated: self.calculated,
            state: self.state,
            again: self.again.clone(),
        }
    }

    pub(crate) fn go_to(&mut self, step: Step) {
        self.model.restore(&step.snapshot);
        self.write_as_usual();
        self.now = step.snapshot;
        self.doc = step.doc;
        self.circles = step.circles;
        self.settled = step.settled;
        self.marks = step.marks;
        self.calculated = step.calculated;
        self.state = step.state;
        self.again = step.again;
        self.typing = None;
        // It can be from before the fields were others.
        if self.documents().fields.of_files().next().is_some() {
            self.take_fields();
        }
    }

    /// Calculates, and forgets the texts that do not say the same any more.
    pub(crate) fn finish(&mut self, before: &Step) {
        debug_assert!(self.lines_are_known());
        self.now = self.model.snapshot(Some(&before.snapshot));
        if *before.doc == *self.doc && self.now.is_same(&before.snapshot) {
            return;
        }
        let is_renamed = self.define_names();
        self.follow_lists();
        if self.calculates && (is_renamed || self.can_change_results(before)) {
            self.set_loops();
            self.calculate();
        } else if self.calculates {
            #[cfg(debug_assertions)]
            self.assert_results();
        }
        self.now = self.model.snapshot(Some(&before.snapshot));
        self.forget_texts(before);
        self.forget_other_words(&before.doc);
        self.count_again();
    }

    /// Whether the lines of the tables are those that there are.
    fn lines_are_known(&self) -> bool {
        self.doc.sections().all(|section| {
            section.table().is_none_or(|table| {
                let keys = table.columns.iter().map(|column| u64::from(column.key));
                section.kept.rows.count() == table.records + 1
                    && section.kept.columns.all().into_iter().eq(keys)
            })
        })
    }

    /// Writes the lists that are in cells as those are called now.
    fn follow_lists(&mut self) {
        let mut used: Vec<(Id, String)> = Vec::new();
        for section in self.doc.sections() {
            let texts: Vec<&str> = match &section.kind {
                Kind::Grid(grid) => grid.choices.iter().map(|(_, text)| &**text).collect(),
                Kind::Table(table) => {
                    let columns = table.columns.iter();
                    columns
                        .filter_map(|column| column.look.get(Attribute::Choice))
                        .collect()
                }
                Kind::Text(_) | Kind::Report(_) | Kind::Charts(_) | Kind::Buttons(_) => continue,
            };
            for text in texts {
                let entry = (section.id, text.to_string());
                if text.starts_with('=') && !used.contains(&entry) {
                    used.push(entry);
                }
            }
        }
        if used.is_empty() && self.doc.lists.is_empty() {
            return;
        }
        let words = Words::new(&self.doc);
        let mut lists = Vec::new();
        let mut renamed: Vec<(Id, String, String)> = Vec::new();
        for (id, text) in used {
            let known = self.doc.lists.iter().find(|l| l.0 == id && l.1 == text);
            // A name that is not there any more says nothing.
            let known = known.map(|(_, _, item)| *item).filter(|item| {
                let now = words.external(&self.item(*item), At::Item(id));
                let mut left = pieces(&now).into_iter();
                !left.any(|piece| matches!(piece, Piece::Name(name) if is_hidden(name)))
            });
            let item = match known {
                Some(item) => item,
                None => {
                    let formula = self.internal(&words, &text[1..], At::Item(id));
                    self.add_item(&fixed(&formula), false)
                }
            };
            let now = format!("={}", words.external(&self.item(item), At::Item(id)));
            if now != text {
                renamed.push((id, text, now.clone()));
            }
            lists.push((id, now, item));
        }
        let gone: Vec<Item> = self.doc.lists.iter().map(|(_, _, item)| *item).collect();
        for item in gone {
            if !lists.iter().any(|(_, _, kept)| *kept == item) {
                self.remove_item(item);
            }
        }
        if self.doc.lists != lists {
            self.doc_mut().lists = lists;
        }
        for (id, old, new) in renamed {
            if let Some(section) = self.doc_mut().section_mut(id) {
                for text in section.choice_texts() {
                    if *text == old {
                        text.clone_from(&new);
                    }
                }
            }
        }
    }

    /// Goes back one step, and says what it was.
    pub fn undo(&mut self) -> Option<String> {
        let done = self.undo.pop()?;
        let undone = self.take_back(done, true);
        let label = undone.before.label.clone();
        self.redo.push(undone);
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        let done = self.redo.pop()?;
        let undone = self.take_back(done, false);
        let label = undone.before.label.clone();
        self.undo.push(undone);
        Some(label)
    }

    /// Takes back the last step as if nobody had done it.
    pub fn forget_step(&mut self) {
        if self.undo().is_some() {
            self.redo.pop();
        }
    }

    /// Takes back a step, or what took one back, and nothing that others did since.
    fn take_back(&mut self, done: Done, is_undo: bool) -> Done {
        let now = Done {
            before: self.step(&done.before.label),
            after: None,
        };
        let Some(after) = done.after else {
            self.go_to(done.before);
            return now;
        };
        let (before, after) = (BookState(done.before), BookState(after));
        let change = self.reversal(&before, &after);
        // If it cannot be done any more, everything stays as it is.
        _ = self.take_in(&change);
        self.typing = None;
        // The step before this one ended where this one began.
        let steps = if is_undo {
            &mut self.undo
        } else {
            &mut self.redo
        };
        if let Some(last) = steps.last_mut() {
            last.after.get_or_insert(before.0);
        }
        now
    }

    /// Somebody else did something in this state, which is not a part of the last step.
    pub(crate) fn end_steps(&mut self, now: &Step) {
        for last in [self.undo.last_mut(), self.redo.last_mut()]
            .into_iter()
            .flatten()
        {
            last.after.get_or_insert_with(|| now.clone());
        }
    }

    /// The state before the last step.
    pub(crate) fn before_last(&self) -> Option<&Step> {
        self.undo.last().map(|done| &done.before)
    }

    /// These files, in which others did something. It is no step to undo.
    pub fn receive_files(&mut self, files: Vec<format::TabFile>) -> Result<()> {
        let steps = (
            std::mem::take(&mut self.undo),
            std::mem::take(&mut self.redo),
        );
        let before = self.step("");
        let result = self.set_files("", files);
        (self.undo, self.redo) = steps;
        if self.state != before.state {
            self.end_steps(&before);
        }
        result
    }

    /// Makes the last step a part of the one before it.
    pub fn join_steps(&mut self) {
        if let [.., first, last] = &mut self.undo[..]
            && first.after.is_none()
        {
            first.after = last.after.take();
            self.undo.pop();
        }
    }

    /// What the next undo and the next redo are about.
    pub fn steps(&self) -> (Option<&str>, Option<&str>) {
        (
            self.undo.last().map(|done| done.before.label.as_str()),
            self.redo.last().map(|done| done.before.label.as_str()),
        )
    }

    /// The results change by themselves with the date and with `RAND`.
    pub fn recalculate(&mut self) {
        if !self.calculates {
            return;
        }
        self.calculate();
        self.now = self.model.snapshot(Some(&self.now));
    }

    fn same_as(&self, before: &Step) -> bool {
        let sections = self.doc.sections();
        (before.snapshot.sheet_count() == self.now.sheet_count())
            && sections
                .map(|section| section.id)
                .all(|id| self.same_content(&before.snapshot, id))
            && self.same_items(before)
    }

    pub(crate) fn same_items(&self, before: &Step) -> bool {
        changed_cells((&before.snapshot, 0), (&self.now, 0)).all(|(_, _, a, b)| {
            formula_of(a.as_deref(), &before.snapshot, 0) == formula_of(b.as_deref(), &self.now, 0)
        })
    }

    /// Whether what a section holds is the same as before, not what it shows.
    fn same_content(&self, before: &Snapshot, id: Id) -> bool {
        let find = |snapshot: &Snapshot| {
            (0..snapshot.sheet_count() as u32)
                .find(|sheet| snapshot.sheet(*sheet).is_some_and(|s| s.sheet_id == id))
        };
        let (Some(old), Some(new)) = (find(before), find(&self.now)) else {
            return false;
        };
        let (Some(a), Some(b)) = (before.sheet(old), self.now.sheet(new)) else {
            return false;
        };
        if a.name != b.name
            || a.cols != b.cols
            || a.rows != b.rows
            || a.merged_cells != b.merged_cells
            || a.links != b.links
        {
            return false;
        }
        let Some(section) = self.doc.section(id) else {
            return false;
        };
        if section.report().is_some() {
            return true;
        }
        let shown = self.shown_only(section);
        let sheet = self.worksheet(id);
        changed_cells((before, old), (&self.now, new)).all(|(row, column, a, b)| {
            let (a, b) = (a.as_deref(), b.as_deref());
            // A cell that is not there looks as its row or column.
            let style = |cell: Option<&Cell>| {
                cell.map_or_else(|| sheet.get_row_column_style(row, column), Cell::get_style)
            };
            if shown
                .iter()
                .any(|cells| cells.contains(row as u32, column as u32))
            {
                return style(a) == style(b);
            }
            let formulas = (formula_of(a, before, old), formula_of(b, &self.now, new));
            style(a) == style(b)
                && match formulas {
                    (Some(a), Some(b)) => a == b,
                    (None, None) => {
                        let is_result = |cell: Option<&Cell>| {
                            matches!(
                                cell,
                                None | Some(Cell::EmptyCell { .. } | Cell::SpillCell { .. })
                            )
                        };
                        a == b || is_result(a) && is_result(b)
                    }
                    _ => false,
                }
        })
    }

    /// The cells that only show results: those of `vary`.
    pub(crate) fn shown_only(&self, section: &Section) -> Vec<Cells> {
        let Kind::Grid(grid) = &section.kind else {
            return Vec::new();
        };
        let varies = grid.varies.iter();
        varies
            .filter_map(|(cells, _, _)| self.item_cells(*cells, section))
            .collect()
    }

    /// What a cell of a sensitivity table is worked out from.
    pub fn trial(&self, id: Id, row: u32, column: u32) -> Option<Trial> {
        let section = self.section(id).ok()?;
        let (cells, across, down) = section.grid()?.varies.iter().find_map(|vary| {
            let cells = self.item_cells(vary.0, section)?;
            cells
                .contains(row, column)
                .then_some((cells, vary.1, vary.2))
        })?;
        let words = Words::new(&self.doc);
        let input = |item: Option<Item>, (row, column): (u32, u32)| {
            let item = item?;
            self.input_cell(item)?;
            let name = unfixed(&words.external(&self.item(item), At::Item(id)));
            Some((name, self.shown_text(id, row, column)))
        };
        let (above, left) = (cells.row - 1, cells.column - 1);
        let inputs = [input(across, (above, column)), input(down, (row, left))];
        Some(Trial {
            formula: self.text_to_edit(id, above, left),
            inputs: inputs.into_iter().flatten().collect(),
        })
    }

    /// Which records still have too few places is in the new text.
    fn count_again(&mut self) {
        let sections = self.doc.sections();
        let again = sections.filter(|s| !s.miscounts.is_empty() && s.written.is_none());
        let again: Vec<Id> = again.map(|section| section.id).collect();
        for id in again {
            let (tab, block) = self.doc.place(id).expect("it is there");
            let Ok(text) = self.text_of(tab, block) else {
                continue;
            };
            let read = format::Tab::parse(&text);
            let miscounts = read.sections().next().map(|s| s.miscounts().to_vec());
            if let Some(section) = self.doc_mut().section_mut(id) {
                section.miscounts = miscounts.unwrap_or_default();
            }
        }
    }

    pub(crate) fn forget_texts(&mut self, before: &Step) {
        let mut stale = Vec::new();
        for section in self.doc.sections() {
            if section.written.is_none() {
                continue;
            }
            let Some(old) = before.doc.section(section.id) else {
                continue;
            };
            // Written just now.
            if old.written != section.written {
                continue;
            }
            let items = |step: &Snapshot| {
                let items = section.items().into_iter();
                items
                    .map(|item| {
                        let cell = step.cells(0)?.cell(item, 1);
                        formula_of(cell.as_deref(), step, 0).cloned()
                    })
                    .collect::<Vec<_>>()
            };
            if old.name != section.name
                || old.unknown != section.unknown
                || !same_kind(&old.kind, &section.kind)
                || items(&before.snapshot) != items(&self.now)
                || !self.same_content(&before.snapshot, section.id)
            {
                stale.push(section.id);
            }
        }
        if stale.is_empty() {
            return;
        }
        for section in self.doc_mut().sections_mut() {
            if stale.contains(&section.id) {
                section.forget_text();
                let typed = |section: &Section| {
                    let columns = section.columns().iter().filter(|c| !c.is_calculated());
                    columns.map(|column| column.key).collect::<Vec<_>>()
                };
                // The program wrote each value in the column that it is of.
                if before
                    .doc
                    .section(section.id)
                    .is_some_and(|old| typed(old) != typed(section))
                {
                    section.miscounts.clear();
                }
            }
        }
    }

    /// Something has another name, or stands for something else in a section.
    fn forget_other_words(&mut self, before: &Doc) {
        let (old, new) = (Words::new(before), Words::new(&self.doc));
        if old == new {
            return;
        }
        // Cells are referred to by the name of their section.
        let renamed: Vec<String> = self
            .doc
            .sections()
            .filter(|section| {
                before
                    .section(section.id)
                    .is_some_and(|o| o.name != section.name)
            })
            .map(|section| format!("{}!", quote(&section.name)))
            .collect();
        let items = &self.model.workbook.worksheets[0];
        let stale: Vec<Id> = self
            .doc
            .sections()
            .filter(|section| section.written.is_some())
            // One that was written just now says what it means.
            .filter(|section| {
                let old = before.section(section.id);
                old.is_some_and(|old| old.written == section.written)
            })
            .filter(|section| {
                let cells = self.worksheet(section.id).shared_formulas.iter();
                let mut cells = cells.map(|formula| (stored_text(formula), At::Cell(section.id)));
                let there = section.items().into_iter();
                let mut there = there.filter_map(|item| {
                    let index = items.cell(item, 1)?.get_formula()?;
                    let formula = &items.shared_formulas[index as usize];
                    Some((stored_text(formula), At::Item(section.id)))
                });
                let differs = |(text, at): (&str, At)| {
                    renamed.iter().any(|name| text.contains(name)) || !new.same(&old, text, at)
                };
                cells.any(differs) || there.any(differs)
            })
            .map(|section| section.id)
            .collect();
        for section in self.doc_mut().sections_mut() {
            if stale.contains(&section.id) {
                section.forget_text();
            }
        }
    }

    // Items -------------------------------------------------------------------

    /// Keeps a formula on the hidden sheet. One that is not `live` is there
    /// only to follow its cells.
    pub(crate) fn add_item(&mut self, formula: &str, live: bool) -> Item {
        let item = next(&self.doc.counters.item) as Item;
        self.set_item(item, formula, live);
        item
    }

    /// A new sheet of the engine at the end, for a section. Its number is never used again.
    pub(crate) fn new_sheet(&mut self, name: &str, id: Option<Id>) -> Id {
        // The hidden sheet is the first.
        let id = id.unwrap_or_else(|| self.doc.counters.new_section());
        let sheet = self.model.push_sheet(name);
        self.model.workbook.worksheets[sheet as usize].sheet_id = id;
        id
    }

    pub(crate) fn set_item(&mut self, item: Item, formula: &str, live: bool) {
        let text = if live {
            forgiving(formula)
        } else {
            format!("{APART}{formula})")
        };
        self.model
            .put_formula(0, item, 1, &text, 0)
            .expect("the hidden sheet has room");
    }

    /// The formula of an item, as the engine has it.
    pub(crate) fn item(&self, item: Item) -> String {
        let text = self
            .model
            .get_localized_cell_content(0, item, 1)
            .unwrap_or_default();
        let text = text.strip_prefix('=').unwrap_or(&text);
        match text.strip_prefix(APART) {
            Some(text) => text.strip_suffix(')').unwrap_or(text).into(),
            None => strict(text).into(),
        }
    }

    pub(crate) fn remove_item(&mut self, item: Item) {
        self.model.workbook.worksheets[0]
            .sheet_data
            .remove_cell(item, 1);
    }

    pub(crate) fn area_item(&mut self, name: &str, area: Area) -> Item {
        // A column by itself is `A`, which would be a name in a formula.
        let area = match area {
            Area::Columns { first, last } => {
                format!(
                    "{}:{}",
                    format::column_name(first),
                    format::column_name(last)
                )
            }
            area => area.to_string(),
        };
        self.add_item(&fixed(&format!("{}!{area}", quote(name))), false)
    }

    /// The area that an item has followed, if it was not deleted.
    pub(crate) fn item_cells(&self, item: Item, section: &Section) -> Option<Cells> {
        let (rows, columns) = section.size();
        // A grid can hold a reference outside of it.
        match area_of(&self.item(item))? {
            Area::Cells(cells) => Some(cells),
            area => area.within(rows, columns),
        }
    }

    /// For an input of a sensitivity table, as it is written in a section.
    pub(crate) fn input_item(&mut self, input: &str, id: Id) -> Item {
        let words = Words::new(&self.doc);
        let formula = self.internal(&words, input, At::Item(id));
        self.add_item(&fixed(&formula), false)
    }

    /// The cell that an input of a sensitivity table is, also by its name.
    pub(crate) fn input_cell(&self, item: Item) -> Option<Place> {
        let formula = self.item(item);
        match pieces(&formula)[..] {
            [Piece::Name(name)] => {
                let item = name.strip_prefix("_n")?.parse().ok()?;
                let formula = self.item(item);
                match pieces(&formula)[..] {
                    [Piece::Reference { .. }] => self.input_cell(item),
                    _ => None,
                }
            }
            [
                Piece::Reference {
                    sheet: Some(sheet), ..
                },
            ] => {
                let section = self.doc.named(&unquote(sheet))?;
                section.grid()?;
                match area_of(&formula)? {
                    Area::Cells(cells) if cells.is_single() => {
                        Some((section.id, cells.row, cells.column))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // Names -------------------------------------------------------------------

    /// Gives the engine our hidden names, where they are not as they should, and says whether
    /// one was not.
    pub(crate) fn define_names(&mut self) -> bool {
        let mut wanted = self.names_of_fields();
        let doc = Arc::clone(&self.doc);
        for section in doc.sections() {
            let id = section.id;
            if let Kind::Grid(grid) = &section.kind {
                for (_, item) in &grid.names {
                    wanted.insert(format!("_n{item}"), self.item(*item));
                }
                continue;
            }
            let columns = section.columns();
            if columns.is_empty() {
                continue;
            }
            let last = section.last_record().max(2);
            let sheet = quote(&section.name);
            let area = |row: u32, (first, end): (usize, usize), last: u32| {
                let cell = |row, column: usize| fixed(&cell_name(row, column as u32 + 1));
                format!("{sheet}!{}:{}", cell(row, first), cell(last, end))
            };
            let all = (0, columns.len() - 1);
            wanted.insert(format!("_q{id}"), area(2, all, last));
            wanted.insert(format!("_q{id}.a"), area(1, all, last));
            wanted.insert(format!("_q{id}.h"), area(1, all, 1));
            for (index, column) in columns.iter().enumerate() {
                let name = format!("_q{id}.{}", column.key);
                wanted.insert(name, area(2, (index, index), last));
            }
            for (_, first, end) in doc.spans.iter().filter(|(of, _, _)| *of == id) {
                let place = |key| columns.iter().position(|column| column.key == key);
                if let (Some(a), Some(b)) = (place(*first), place(*end)) {
                    let name = format!("_q{id}.{first}.{end}");
                    wanted.insert(name, area(2, (a.min(b), a.max(b)), last));
                }
            }
        }
        let names = &self.model.workbook.defined_names;
        let there: HashMap<String, String> = names
            .iter()
            .map(|name| (name.name.clone(), name.formula.clone()))
            .collect();
        let formats = self.formats_of_fields().collect();
        let mut is_other = self.model.give_names_formats(formats);
        for name in there.keys().filter(|name| !wanted.contains_key(*name)) {
            self.model.remove_name(name);
            is_other = true;
        }
        // They can stand for each other, and a name is known only once it is there.
        for name in wanted.keys().filter(|name| field_in(name).is_some()) {
            if !there.contains_key(name) {
                self.model.put_name(name, "0");
            }
        }
        for (name, formula) in &wanted {
            if there.get(name) != Some(formula) {
                self.model.put_name(name, formula);
                is_other = true;
            }
        }
        is_other
    }

    /// `FORMULATEXT` writes the names that a person sees.
    pub(crate) fn name_in_texts(&mut self) {
        let mut stored = self.model.workbook.worksheets.iter();
        let is_used = stored.any(|sheet| {
            let mut formulas = sheet.shared_formulas.iter();
            formulas.any(|formula| stored_text(formula).contains("FORMULATEXT("))
        });
        let mut names = HashMap::new();
        if is_used {
            let words = Words::new(&self.doc);
            for name in &self.model.workbook.defined_names {
                names.insert(name.name.clone(), words.external(&name.name, At::Cell(0)));
            }
        }
        self.model.write_names_as(names);
    }

    /// A formula for the engine. Names that it needs are defined.
    pub(crate) fn internal(&mut self, words: &Words, formula: &str, at: At) -> String {
        let text = words.internal(formula, at);
        let spans = words.spans.take();
        let new: Vec<_> = spans
            .into_iter()
            .filter(|span| !self.doc.spans.contains(span))
            .collect();
        if !new.is_empty() {
            self.doc_mut().spans.extend(new);
            self.define_names();
        }
        text
    }

    // Reading a file -----------------------------------------------------------

    /// Opens the tabs of a file.
    pub fn open(tabs: &[format::TabFile]) -> Self {
        let tabs = tabs.iter();
        Self::open_read(
            tabs.map(|tab| (tab.clone(), format::Tab::parse(&tab.text)))
                .collect(),
        )
    }

    /// Opens tabs that were read. What is new has no text yet.
    pub fn open_read(files: Vec<(format::TabFile, format::Tab)>) -> Self {
        let mut book = Self::new();
        let before = book.step("");
        book.replace_tabs(files);
        book.finish(&before);
        book
    }

    /// Makes the workbook hold these tabs. What has the same text stays as it
    /// is, and a section with the name of an earlier one takes its place.
    pub(crate) fn replace_tabs(&mut self, tabs: Vec<(format::TabFile, format::Tab)>) {
        let mut names = HashSet::new();
        let mut kept: HashSet<Id> = HashSet::new();
        // The sections that are new or have changed.
        let mut fill: Vec<(Id, Written)> = Vec::new();
        let mut new_tabs = Vec::new();
        let earlier: HashMap<String, Section> = self
            .doc
            .sections()
            .map(|section| (section.name.to_lowercase(), section.clone()))
            .collect();
        let mut files = Vec::new();
        for (file, tab) in tabs {
            let mut line = 0;
            let mut blocks = Vec::new();
            for part in tab.parts {
                let lines = part.text().matches('\n').count();
                blocks.push(match part {
                    Part::Space(text) => Block::Space(text.into()),
                    Part::Broken(text, problem) => Block::Broken(text.into(), problem),
                    Part::Section(section, text) => {
                        let name = section.name().to_lowercase();
                        if !names.insert(name.clone()) {
                            let message = format!(
                                "there is another section called `{}`; give this one its own name",
                                section.name()
                            );
                            let line = line + 1;
                            Block::Broken(text.into(), Problem { line, message })
                        } else {
                            let old = earlier.get(&name).filter(|old| {
                                matches!(
                                    (&old.kind, &*section),
                                    (Kind::Text(_), Written::Text(_))
                                        | (Kind::Grid(_), Written::Grid(_))
                                        | (Kind::Table(_), Written::Table(_))
                                        | (Kind::Report(_), Written::Report(_))
                                        | (Kind::Charts(_), Written::Charts(_))
                                        | (Kind::Buttons(_), Written::Buttons(_))
                                )
                            });
                            let same = old.filter(|old| old.written.as_deref() == Some(&*text));
                            if let Some(same) = same {
                                kept.insert(same.id);
                                Block::Section(Box::new(same.clone()))
                            } else {
                                let id = match old {
                                    Some(old) => old.id,
                                    None => self.new_sheet(section.name(), None),
                                };
                                kept.insert(id);
                                let mut new = Section::new(id, &section);
                                new.written = (!text.is_empty()).then(|| text.into());
                                if let Some(old) = old {
                                    new.kept = old.kept.clone();
                                }
                                if let Written::Table(table) = &*section {
                                    new.miscounts.clone_from(&table.miscounts);
                                }
                                fill.push((id, *section));
                                Block::Section(Box::new(new))
                            }
                        }
                    }
                });
                line += lines;
            }
            let newline = if file.text.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let same = |by: fn(&Tab) -> &str, of: &str| {
                let mut tabs = self.doc.tabs.iter();
                tabs.find(|tab| by(tab) == of).map(|tab| tab.key)
            };
            let key = same(|tab| &tab.id, &file.id)
                .or_else(|| same(|tab| &tab.name, &file.name))
                .or_else(|| same(|tab| &tab.file, &file.file))
                .filter(|key| new_tabs.iter().all(|tab: &Tab| tab.key != *key));
            new_tabs.push(Tab {
                key: key.unwrap_or_else(|| self.doc.key()),
                id: match file.id.is_empty() {
                    true => format::comment_id().expect("the system has random numbers"),
                    false => file.id.clone(),
                },
                file: file.file.clone(),
                name: file.name.clone(),
                newline,
                blocks,
                threads: Vec::new(),
                lost_answers: Arc::default(),
            });
            files.push(file);
        }
        // What uses the sections that go away keeps the text it has.
        let gone: Vec<Section> = self
            .doc
            .sections()
            .filter(|section| !kept.contains(&section.id))
            .cloned()
            .collect();
        let replaced: HashMap<Id, Section> = fill
            .iter()
            .filter_map(|(id, _)| Some((*id, self.doc.section(*id)?.clone())))
            .collect();
        let mut lost: Vec<String> = gone.iter().map(|s| format!("_q{}", s.id)).collect();
        for section in gone.iter().chain(replaced.values()) {
            if let Kind::Grid(grid) = &section.kind {
                lost.extend(grid.names.iter().map(|(_, item)| format!("_n{item}")));
            }
        }
        // Columns keep their keys by their names.
        let mut keys: HashMap<(Id, String), u32> = HashMap::new();
        for (id, section) in &replaced {
            let now: Vec<String> = match fill.iter().find(|(of, _)| of == id) {
                Some((_, Written::Table(table))) => table
                    .columns
                    .iter()
                    .map(|c| c.name.to_lowercase())
                    .collect(),
                _ => continue,
            };
            for column in section.columns() {
                let name = column.name.to_lowercase();
                if now.contains(&name) {
                    keys.insert((*id, name), column.key);
                } else {
                    lost.extend(self.hidden_names(*id, column.key));
                }
            }
        }
        let mut retry = self.formulas_with(&lost, &[]);
        // A section with a new text says itself what it holds.
        retry.retain(|again| {
            let (Again::Item(id, ..) | Again::Cells(id, ..)) = again;
            !replaced.contains_key(id)
        });
        for section in &gone {
            self.remove_sheet(section);
        }
        for section in replaced.values() {
            for item in section.items() {
                self.remove_item(item);
            }
        }
        self.doc_mut().tabs = new_tabs;
        let order: Vec<Id> = fill.iter().map(|(id, _)| *id).collect();
        // The looks of the columns of a report come from its new text.
        let reports = replaced.iter().filter(|(_, s)| s.report().is_some());
        let answers = reports
            .map(|(id, section)| {
                let columns = section.columns().iter().map(|column| Column {
                    look: Look::default(),
                    ..column.clone()
                });
                (*id, columns.collect())
            })
            .collect();
        self.set_up(&fill, &keys, &answers);
        for (id, section) in fill {
            self.load_section(id, section);
        }
        let words = self.new_words(&order);
        // One that lost a name knows only from before what that was called.
        let mut items = HashSet::new();
        let mut places = HashSet::new();
        for again in &retry {
            match again {
                Again::Item(_, item, _) => _ = items.insert(*item),
                Again::Cells(id, cells, _) => places.extend(cells.iter().map(|at| (*id, *at))),
            }
        }
        let mut new = self.formulas_with(&[], &words);
        new.extend(self.readers_of_new(&order));
        for mut again in new {
            let is_new = match &mut again {
                Again::Item(_, item, _) => !items.contains(item),
                Again::Cells(id, cells, _) => {
                    cells.retain(|at| !places.contains(&(*id, *at)));
                    !cells.is_empty()
                }
            };
            if is_new {
                retry.push(again);
            }
        }
        self.type_again(retry);
        for (index, file) in files.iter_mut().enumerate() {
            self.take_answers(index, std::mem::take(&mut file.answers));
        }
        self.anchor_threads(files);
    }

    /// Fills sections that were just put in their tabs.
    pub(crate) fn fill_new(&mut self, fill: Vec<(Id, Written)>) {
        let ids: Vec<Id> = fill.iter().map(|(id, _)| *id).collect();
        self.set_up(&fill, &HashMap::new(), &HashMap::new());
        for (id, section) in fill {
            self.load_section(id, section);
        }
        let words = self.new_words(&ids);
        let mut again = self.formulas_with(&[], &words);
        again.extend(self.readers_of_new(&ids));
        self.type_again(again);
    }

    /// Replaces the text of a tab.
    pub fn set_tab_text(&mut self, tab: usize, text: &str) -> Result<()> {
        // By itself, since it starts from the texts as they are now.
        self.change("", |book| book.write_tab(tab, text))
    }

    fn write_tab(&mut self, tab: usize, text: &str) -> Result<()> {
        let mut files = self.files()?;
        let file = files.get_mut(tab).ok_or("there is no such sheet")?;
        file.answers.follow(&file.text, text);
        file.text = text.into();
        self.write_files(files);
        Ok(())
    }

    /// Takes the tabs of a file that someone else changed, as one step. The
    /// sections that are still there stay the same ones.
    pub fn set_files(&mut self, label: &str, files: Vec<format::TabFile>) -> Result<()> {
        self.change(label, |book| {
            book.write_files(files);
            Ok(())
        })
    }

    pub(crate) fn write_files(&mut self, files: Vec<format::TabFile>) {
        let tabs = files
            .into_iter()
            .map(|file| {
                let parsed = format::Tab::parse(&file.text);
                (file, parsed)
            })
            .collect();
        self.replace_tabs(tabs);
        // Those that are as they were have the size that the file says, too.
        let grids = self.doc.sections();
        let grids = grids.filter(|section| section.grid().is_some());
        let grids: Vec<Id> = grids.map(|section| section.id).collect();
        for id in grids {
            if self.has_empty_end(id) {
                self.keep_empty_end(id);
            }
        }
    }

    pub(crate) fn remove_sheet(&mut self, section: &Section) {
        for item in section.items() {
            self.remove_item(item);
        }
        let sheet = self.sheet(section.id);
        self.model
            .remove_sheet(sheet)
            .expect("the hidden sheet is always there");
        let id = section.id;
        self.doc_mut().spans.retain(|(of, _, _)| *of != id);
    }

    /// The formulas in other sections that read cells of these grids. While there was no such
    /// grid, nobody knew that they can give more than one value.
    fn readers_of_new(&self, ids: &[Id]) -> Vec<Again> {
        let is_new = |section: &&Section| ids.contains(&section.id);
        if self.doc.sections().all(|section| is_new(&section)) {
            return Vec::new();
        }
        let grids = self.doc.sections().filter(is_new);
        let grids = grids.filter(|section| section.grid().is_some());
        let names: Vec<String> = grids.map(|section| section.name.to_lowercase()).collect();
        let mut again = self.formulas_with(&[], &names);
        again.retain(|again| {
            let (Again::Item(id, ..) | Again::Cells(id, ..)) = again;
            !ids.contains(id)
        });
        again
    }

    /// The names that these sections bring, in small letters.
    fn new_words(&self, ids: &[Id]) -> Vec<String> {
        let mut words = Vec::new();
        for section in self.doc.sections().filter(|s| ids.contains(&s.id)) {
            match &section.kind {
                Kind::Grid(grid) => {
                    words.extend(grid.names.iter().map(|(name, _)| name.to_lowercase()));
                }
                _ => words.push(section.name.to_lowercase()),
            }
        }
        words
    }

    /// Makes the names and the columns of new sections known, so that formulas
    /// can use them whatever the order.
    /// Columns keep their `keys`, and a report keeps its `answers` until it has
    /// new ones.
    fn set_up(
        &mut self,
        fill: &[(Id, Written)],
        keys: &HashMap<(Id, String), u32>,
        answers: &HashMap<Id, Vec<Column>>,
    ) {
        let mut names: Vec<(Id, Item, String)> = Vec::new();
        for (id, section) in fill {
            match section {
                Written::Text(text) => self.set_kind(*id, Kind::Text(text.text.clone())),
                Written::Grid(grid) => {
                    let mut kept = Vec::new();
                    for (name, value) in &grid.names {
                        let item = self.add_item("0", false);
                        kept.push((name.clone(), item));
                        names.push((*id, item, value.clone()));
                    }
                    let new = Grid {
                        rows: grid.rows,
                        columns: grid.columns,
                        freeze: grid.freeze,
                        plain: grid.plain,
                        paper: grid.paper.clone(),
                        added: added_to(grid),
                        names: kept,
                        ..Default::default()
                    };
                    self.set_kind(*id, Kind::Grid(new));
                }
                Written::Table(table) => {
                    let columns = table.columns.iter();
                    let columns = columns
                        .map(|column| {
                            let name = column.name.to_lowercase();
                            Column {
                                key: match keys.get(&(*id, name)) {
                                    Some(key) => *key,
                                    None => self.doc.key(),
                                },
                                name: column.name.clone(),
                                look: column.look.clone(),
                                formula: None,
                                question: column.question.clone(),
                            }
                        })
                        .collect();
                    let new = Table {
                        look: table.look.clone(),
                        question: table.question.clone(),
                        columns,
                        records: table.records.len() as u32,
                        ..Default::default()
                    };
                    self.set_kind(*id, Kind::Table(new));
                    self.follow_table(*id);
                }
                Written::Report(report) => {
                    let formula = report.formula.as_ref().map(|_| self.add_item("0", false));
                    let looks = report.columns.iter().filter(|(_, look)| !look.is_empty());
                    let new = Report {
                        columns: answers.get(id).cloned().unwrap_or_default(),
                        looks: looks.cloned().collect(),
                        across: report.across.clone(),
                        totals: report.totals,
                        folded: report.folded.clone(),
                        sql: report.sql.clone(),
                        formula,
                        note: report.note.clone(),
                        ..Default::default()
                    };
                    self.set_kind(*id, Kind::Report(new));
                }
                Written::Charts(_) => self.set_kind(*id, Kind::Charts(Vec::new())),
                Written::Buttons(buttons) => {
                    self.set_kind(*id, Kind::Buttons(buttons.columns.clone()));
                }
            }
        }
        self.name_answers(None);
        self.model.parse_again();
        self.define_names();
        // A name can use another one.
        let words = Words::new(&self.doc);
        for (id, item, value) in names {
            let value = self.internal(&words, &value, At::Item(id));
            self.set_item(item, &fixed(&value), false);
        }
        self.define_names();
    }

    pub(crate) fn set_kind(&mut self, id: Id, kind: Kind) {
        self.doc_mut()
            .section_mut(id)
            .expect("it was just put there")
            .kind = kind;
    }

    fn load_section(&mut self, id: Id, section: Written) {
        // Its text says what its cells hold, not what waits to be typed there again.
        let is_of = |again: &Again| matches!(again, Again::Cells(of, ..) if *of == id);
        self.again.retain(|again| !is_of(again));
        let sheet = self.sheet(id) as usize;
        let worksheet = &mut self.model.workbook.worksheets[sheet];
        worksheet.set_name(section.name());
        worksheet.sheet_data = Default::default();
        worksheet.cols.clear();
        worksheet.rows.clear();
        worksheet.merged_cells.clear();
        worksheet.links.clear();
        match section {
            Written::Text(_) | Written::Buttons(_) => self.mark_note(id, true),
            Written::Grid(grid) => self.fill_grid(id, &grid),
            Written::Table(table) => {
                self.fill_table(id, &table);
                self.add_column_rules(id, table.rules);
            }
            Written::Report(report) => {
                self.fill_report(id, &report);
                self.add_column_rules(id, report.rules);
            }
            Written::Charts(charts) => {
                self.mark_note(id, true);
                let charts = self.place_things(id, &charts.charts);
                self.set_kind(id, Kind::Charts(charts));
            }
        }
    }

    /// How the language of the folio writes what says no format of its own.
    /// How numbers are written where nothing says it.
    pub fn usual(&self) -> Usual {
        Usual::of(self.home.documents().fields.language(), self.numbers())
    }

    /// Gives the cells whose format only comes from what they hold the one that the language of
    /// the folio has now.
    pub(crate) fn write_as_usual(&mut self) {
        self.formats = Mutex::default();
        let usual = self.usual();
        let styles = &mut self.model.workbook.styles;
        for index in 0..styles.cell_xfs.len() {
            let family = styles.fonts[styles.cell_xfs[index].font_id as usize].family;
            if !is_usual(family) {
                continue;
            }
            let mut style = styles.get_style(index as i32).expect("it is one of them");
            let format = usual.format(kind_of(family).0).unwrap_or_default();
            if style.num_fmt == format {
                continue;
            }
            style.num_fmt = format;
            // Only to have the format among those of the engine.
            styles.create_new_style(&style);
            let new = styles.cell_xfs.pop().expect("it was just put there");
            styles.cell_xfs[index].num_fmt_id = new.num_fmt_id;
        }
    }

    /// The format in files of a style that only has the usual one of what it holds.
    pub(crate) fn usual_format(&self, style: i32) -> Option<String> {
        let styles = &self.model.workbook.styles;
        let font = styles.cell_xfs.get(style as usize)?.font_id;
        let family = styles.fonts.get(font as usize)?.family;
        let kind = is_usual(family).then(|| kind_of(family).0)?;
        Usual::plain().format(kind)
    }

    /// What a cell with this style holds, and whether as a box to tick.
    pub(crate) fn kind_of_style(&self, style: i32) -> (Holds, bool) {
        let styles = &self.model.workbook.styles;
        let font = styles.cell_xfs.get(style as usize);
        let font = font.and_then(|xf| styles.fonts.get(xf.font_id as usize));
        font.map_or((Holds::Text, false), |font| kind_of(font.family))
    }

    /// Whether how a number is written says its format in a cell with this style.
    pub(crate) fn takes_spelled(&self, style: i32, format: &str) -> bool {
        let look = self.look_at(style);
        look.get(Attribute::Format).is_none()
            && match look.kind() {
                Holds::Text => true,
                // As it is written it is seen that it does not fit.
                kind if kind.is_other(format) => true,
                Holds::Number => true,
                kind @ Holds::Percent => {
                    format.ends_with('%') && self.usual().format(kind).as_deref() != Some(format)
                }
                _ => false,
            }
    }

    /// The number of a style in the engine.
    pub(crate) fn style_index(&mut self, look: &Look) -> i32 {
        if look.is_empty() {
            return 0;
        }
        let style = style_of(look, &plain_style(), self.usual());
        let styles = &mut self.model.workbook.styles;
        match styles.get_style_index(&style) {
            Some(index) => index,
            None => styles.create_new_style(&style),
        }
    }

    /// The look that a style stands for.
    pub(crate) fn look_at(&self, style: i32) -> Look {
        self.look_in(&self.model.workbook.styles, style)
    }

    /// The same with the styles of another state.
    pub(crate) fn look_in(&self, styles: &Styles, style: i32) -> Look {
        let Ok(style) = styles.get_style(style) else {
            return Look::default();
        };
        let mut look = look_of(&style, &plain_style(), &self.theme);
        if style.quote_prefix
            && let Some(format) = look.get(Attribute::Format).map(str::to_string)
        {
            look.set_spelled_format(&format);
        }
        look.mark(marks_of(&style));
        if is_locked(style.font.family) {
            look.set(Attribute::Lock, "yes");
        }
        look
    }

    /// The style of an empty cell beside one with this style: the marks are only around the words
    /// of that one.
    pub(crate) fn style_beside(&mut self, sheet: usize, at: (i32, i32), style: i32) -> i32 {
        let marks = match self.model.workbook.styles.get_style(style) {
            Ok(style) => marks_of(&style),
            Err(_) => Emphasis::NONE,
        };
        if marks.is_none() {
            return style;
        }
        let around = self.model.workbook.worksheets[sheet].get_row_column_style(at.0, at.1);
        let around = self.look_at(around);
        let mut look = self.look_at(style);
        look.unmark(marks);
        for attribute in Attribute::of_words(marks) {
            if let Some(said) = around.get(attribute) {
                look.set(attribute, said);
            }
        }
        self.style_index(&look)
    }

    /// The style with these marks around the words.
    pub(crate) fn style_with_marks(&mut self, style: i32, marks: Emphasis) -> i32 {
        if marks.is_none() {
            return style;
        }
        let mut look = self.look_at(style);
        look.mark(marks);
        self.style_index(&look)
    }

    /// The text of a cell, if a part of it stands out.
    pub(crate) fn marked(&self, cell: &Cell) -> Option<&Arc<Marked>> {
        match cell {
            Cell::SharedString { si, .. } => self.marked.get(si),
            _ => None,
        }
    }

    /// The texts of which a part stands out, by row and column.
    pub fn marked_texts(&self, id: Id) -> impl Iterator<Item = (u32, u32, &Marked)> {
        let cells = self.worksheet(id).sheet_data.cells();
        cells.filter_map(|(row, column, cell)| {
            Some((row as u32, column as u32, &**self.marked(&cell)?))
        })
    }

    fn intern_marked(&mut self, marked: &Marked) -> i32 {
        if let Some(index) = self.numbers.get(marked) {
            return *index;
        }
        // Beside the same words without marks, which the engine finds by their text.
        let texts = &mut self.model.workbook.shared_strings;
        let index = texts.len() as i32;
        texts.push(marked.text().into());
        let marked = Arc::new(marked.clone());
        self.marked.insert(index, Arc::clone(&marked));
        self.numbers.insert(marked, index);
        index
    }

    pub(crate) fn cell_of(&mut self, input: &Input, style: i32) -> Option<Cell> {
        Some(match input {
            Input::Empty | Input::Formula(_) => return None,
            Input::Number(number, _) => Cell::new_number(*number, style),
            Input::Boolean(value) => Cell::new_boolean(*value, style),
            Input::Error(error) => Cell::new_error(error_of(error), style),
            Input::Text(text) => {
                let text = self.model.intern(text);
                Cell::new_string(text, style)
            }
            Input::Marked(marked) => Cell::new_string(self.intern_marked(marked), style),
        })
    }

    fn fill_grid(&mut self, id: Id, grid: &format::Grid) {
        let name = grid.name.clone();
        let sheet = self.sheet(id);
        let words = Words::new(&self.doc);
        let mut looks = GridLooks::new(grid);

        // Whole columns and rows.
        let mut cols: Vec<Col> = Vec::new();
        for column in 1..=grid.columns {
            let Some(look) = looks.of_column(column) else {
                continue;
            };
            let style = self.style_index(&of_cells(&look));
            let width = look.number(Attribute::Width);
            let level = look.number(Attribute::Level).unwrap_or(0.0) as u8;
            let folded = look.has(Attribute::Folded);
            let col = Col {
                min: column as i32,
                max: column as i32,
                width: width.map_or(ironcalc_base::DEFAULT_COLUMN_WIDTH, f64::from)
                    / COLUMN_WIDTH_FACTOR,
                custom_width: width.is_some(),
                hidden: folded || look.has(Attribute::Hidden),
                style: (style != 0).then_some(style),
                outline: Outline { level, folded },
            };
            match cols.last_mut() {
                Some(last)
                    if last.max + 1 == col.min
                        && Col {
                            min: last.min,
                            max: col.max,
                            ..col.clone()
                        } == (Col {
                            max: col.max,
                            ..last.clone()
                        }) =>
                {
                    last.max = col.max;
                }
                _ => cols.push(col),
            }
        }
        let mut rows = Vec::new();
        for row in looks.rows() {
            let Some(look) = looks.of_row(row) else {
                continue;
            };
            let style = self.style_index(&of_cells(&look));
            let height = look.number(Attribute::Height);
            let level = look.number(Attribute::Level).unwrap_or(0.0) as u8;
            let folded = look.has(Attribute::Folded);
            rows.push(Row {
                r: row as i32,
                height: height.map_or(ironcalc_base::DEFAULT_ROW_HEIGHT, f64::from)
                    / ROW_HEIGHT_FACTOR,
                custom_format: style != 0,
                custom_height: height.is_some(),
                s: style,
                hidden: folded || look.has(Attribute::Hidden),
                outline: Outline { level, folded },
            });
        }
        let worksheet = &mut self.model.workbook.worksheets[sheet as usize];
        worksheet.cols = cols;
        worksheet.rows = rows;

        // Cells with a look of their own, also where they are empty.
        let mut styles: HashMap<Vec<u32>, i32> = HashMap::new();
        let mut style_at = |book: &mut Self, looks: &GridLooks, row: u32, column: u32| -> i32 {
            let which = looks.which(row, column);
            if which.is_empty() {
                return 0;
            }
            if let Some(style) = styles.get(&which) {
                return *style;
            }
            let look = of_cells(&looks.together(&which));
            let style = book.style_index(&look);
            styles.insert(which, style);
            style
        };
        for (row, column) in looks.cells_with_look() {
            let style = style_at(self, &looks, row, column);
            self.put(sheet, row, column, Cell::EmptyCell { s: style });
        }

        let mut formats: HashMap<(i32, String), i32> = HashMap::new();
        let mut marks: HashMap<(i32, Emphasis), i32> = HashMap::new();
        // One formula for many cells is read once.
        for (cells, text) in &grid.fills {
            let formula = self.internal(&words, text, At::Cell(id));
            let mut first = true;
            let mut is_read = true;
            for (row, column) in cells.iter() {
                // The first one is where the formula is read, even if a value
                // takes its place.
                let style = style_at(self, &looks, row, column);
                let at = (row as i32, column as i32);
                let done = if first {
                    first = false;
                    let put = self.model.put_formula(sheet, at.0, at.1, &formula, style);
                    put.map(|read| is_read = read)
                } else if !is_read {
                    // Only words, which do not follow the cell when they are copied.
                    let text = formula_at(text, *cells, Cells::cell(row, column));
                    let formula = self.internal(&words, &text, At::Cell(id));
                    let put = self.model.put_formula(sheet, at.0, at.1, &formula, style);
                    put.map(|_| ())
                } else {
                    let from = (cells.row as i32, cells.column as i32);
                    self.model.copy_formula(sheet, from, at, style)
                };
                done.expect("the cells of a grid are within a sheet");
            }
        }
        let mut known = HashMap::new();
        for (row, inputs) in (1u32..).zip(&grid.cells) {
            for (column, input) in (1u32..).zip(inputs) {
                if *input == Input::Empty {
                    continue;
                }
                let mut style = style_at(self, &looks, row, column);
                if let Some(around) = grid.marks.get(&(row, column)) {
                    style = *marks
                        .entry((style, *around))
                        .or_insert_with(|| self.style_with_marks(style, *around));
                }
                if let Input::Formula(formula) = input {
                    let formula = self.internal(&words, formula, At::Cell(id));
                    let at = (row as i32, column as i32);
                    self.model
                        .put_one_of_many(&mut known, sheet, at, &formula, style)
                        .expect("the cells of a grid are within a sheet");
                    continue;
                }
                if let Input::Number(_, Some(format)) = input {
                    style = *formats.entry((style, format.clone())).or_insert_with(|| {
                        if !self.takes_spelled(style, format) {
                            return style;
                        }
                        let mut look = self.look_at(style);
                        look.set_spelled_format(format);
                        self.style_index(&look)
                    });
                }
                let answer = match self.kind_of_style(style).0 {
                    Holds::YesNo => yes_or_no(input),
                    _ => None,
                };
                if let Some(cell) = self.cell_of(answer.as_ref().unwrap_or(input), style) {
                    self.put(sheet, row, column, cell);
                }
            }
        }
        for (cells, formula) in &grid.arrays {
            let formula = self.internal(&words, formula, At::Cell(id));
            let style = style_at(self, &looks, cells.row, cells.column);
            let width = (cells.last_column - cells.column + 1) as i32;
            let height = (cells.last_row - cells.row + 1) as i32;
            let (row, column) = (cells.row as i32, cells.column as i32);
            // An array over another one stays out, and `check` says so.
            let _ = self
                .model
                .put_array_formula(sheet, row, column, &formula, style, width, height);
        }

        let mut merged: Vec<MergedCell> = Vec::new();
        let mut choices = Vec::new();
        let mut unknown = Vec::new();
        let mut scales = Vec::new();
        for (area, look) in &grid.looks {
            if let Some(scale) = look.get(Attribute::Scale) {
                scales.push((*area, scale.to_string()));
            }
            if !look.unknown().is_empty() {
                unknown.push((*area, look.unknown().to_vec()));
            }
            // Also past the end of the grid, where it is written too.
            if let Some(choice) = look.get(Attribute::Choice) {
                choices.push((*area, choice.to_string()));
            }
            let Some(cells) = area.within(grid.rows, grid.columns) else {
                continue;
            };
            if let Some(link) = look.get(Attribute::Link) {
                for (row, column) in cells.iter() {
                    self.put_link(id, row, column, Some(link));
                }
            }
            if look.has(Attribute::Merge) && !cells.is_single() {
                let merge = MergedCell {
                    row: cells.row as i32,
                    column: cells.column as i32,
                    width: (cells.last_column - cells.column + 1) as i32,
                    height: (cells.last_row - cells.row + 1) as i32,
                };
                merged
                    .retain(|m| !m.intersects(merge.row, merge.column, merge.width, merge.height));
                merged.push(merge);
            }
        }
        self.worksheet_mut(id).merged_cells = merged;

        // What follows its cells.
        let rules = grid.rules.iter();
        let rules = rules
            .map(|rule| self.area_rule(id, rule.of, rule.look.clone(), &rule.when))
            .collect();
        let scales = scales
            .into_iter()
            .map(|(area, scale)| (self.area_item(&name, area), scale))
            .collect();
        let choices = choices
            .into_iter()
            .map(|(area, choice)| (self.area_item(&name, area), choice))
            .collect();
        let unknown = unknown
            .into_iter()
            .map(|(area, words)| (self.area_item(&name, area), words))
            .collect();
        let loops = grid
            .loops
            .iter()
            .map(|(cells, start)| (self.area_item(&name, Area::Cells(*cells)), *start))
            .collect();
        let varies = grid
            .varies
            .iter()
            .map(|vary| {
                let mut input = |cell: &Option<String>| Some(self.input_item(cell.as_ref()?, id));
                let (across, down) = (input(&vary.across), input(&vary.down));
                let cells = self.area_item(&name, Area::Cells(vary.cells));
                (cells, across, down)
            })
            .collect();
        let checks = grid
            .checks
            .iter()
            .map(|check| {
                let check = self.internal(&words, check, At::Item(id));
                self.add_item(&check, true)
            })
            .collect();
        let things = self.place_things(id, &grid.things);
        if let Some(Section {
            kind: Kind::Grid(grid),
            ..
        }) = self.doc_mut().section_mut(id)
        {
            grid.things = things;
            grid.choices = choices;
            grid.rules = rules;
            grid.scales = scales;
            grid.unknown = unknown;
            grid.loops = loops;
            grid.varies = varies;
            grid.checks = checks;
        }
        self.keep_empty_end(id);
    }

    pub(crate) fn put(&mut self, sheet: u32, row: u32, column: u32, cell: Cell) {
        let worksheet = &mut self.model.workbook.worksheets[sheet as usize];
        let (row, column) = (row as i32, column as i32);
        worksheet
            .drop_spill(row, column)
            .expect("the cells are within a sheet");
        worksheet.sheet_data.set_cell(row, column, cell);
    }

    fn fill_table(&mut self, id: Id, table: &format::Table) {
        let sheet = self.sheet(id);
        let words = Words::new(&self.doc);
        let styles: Vec<i32> = table
            .columns
            .iter()
            .map(|column| self.column_style(&column.look))
            .collect();
        for (index, column) in table.columns.iter().enumerate() {
            let text = self.model.intern(&column.name);
            self.put(sheet, 1, index as u32 + 1, Cell::new_string(text, 0));
        }
        let typed: Vec<usize> = (0..table.columns.len())
            .filter(|index| table.columns[*index].formula.is_none())
            .collect();
        for (row, record) in (2u32..).zip(&table.records) {
            for (place, (index, input)) in (1u32..).zip(typed.iter().zip(record)) {
                let around = table.marks.get(&(row - 1, place)).copied();
                let style = self.style_with_marks(styles[*index], around.unwrap_or_default());
                let column = *index as u32 + 1;
                if let Input::Formula(formula) = input {
                    let formula = self.internal(&words, formula, At::Cell(id));
                    self.model
                        .put_formula(sheet, row as i32, column as i32, &formula, style)
                        .expect("the cells of a table are within a sheet");
                } else if let Some(cell) = self.cell_of(input, style) {
                    self.put(sheet, row, column, cell);
                }
            }
        }
        for (index, column) in table.columns.iter().enumerate() {
            let Some(formula) = &column.formula else {
                continue;
            };
            let formula = self.internal(&words, formula, At::Item(id));
            let item = self.add_item(&formula, false);
            if let Some(Section {
                kind: Kind::Table(table),
                ..
            }) = self.doc_mut().section_mut(id)
            {
                table.columns[index].formula = Some(item);
            }
        }
        for check in &table.checks {
            let check = self.internal(&words, check, At::Item(id));
            let item = self.add_item(&check, false);
            if let Some(Section {
                kind: Kind::Table(table),
                ..
            }) = self.doc_mut().section_mut(id)
            {
                table.checks.push(item);
            }
        }
        self.calculate_records(id, None);
    }

    pub(crate) fn column_style(&mut self, look: &Look) -> i32 {
        self.style_index(&of_cells(look))
    }

    /// Puts the formulas of the columns, and the checks, in the records, or only
    /// in those from one row to another.
    pub(crate) fn calculate_records(&mut self, id: Id, rows: Option<(u32, u32)>) {
        let Ok(section) = self.section(id) else {
            return;
        };
        let Kind::Table(table) = section.kind.clone() else {
            return;
        };
        let sheet = self.sheet(id);
        let (first, last) = rows.unwrap_or((2, table.records + 1));
        if table.records == 0 || first > last {
            return;
        }
        let place = |key| {
            let index = table.columns.iter().position(|column| column.key == key)?;
            Some(index as u32 + 1)
        };
        let mut formulas = Vec::new();
        for (index, column) in table.columns.iter().enumerate() {
            if let Some(item) = column.formula {
                formulas.push((index as u32 + 1, self.item(item), column.look.clone()));
            }
        }
        let after = table.columns.len() as u32 + 1;
        for (index, item) in table.checks.iter().enumerate() {
            let check = forgiving(&self.item(*item));
            formulas.push((after + index as u32, check, Look::default()));
        }
        for (column, formula, look) in formulas {
            let style = self.column_style(&look);
            // It is always read in the first record, which its references are
            // for, and then copied.
            let formula = Words::for_first_record(&formula, id, place);
            self.model
                .put_formula(sheet, 2, column as i32, &formula, style)
                .expect("the cells of a table are within a sheet");
            for row in first.max(3)..=last {
                self.model
                    .copy_formula(
                        sheet,
                        (2, column as i32),
                        (row as i32, column as i32),
                        style,
                    )
                    .expect("the first record has the formula");
            }
        }
    }

    // Formulas to read again ----------------------------------------------------

    /// What formulas call a column by, also with others from one to another.
    pub(crate) fn hidden_names(&self, id: Id, key: u32) -> Vec<String> {
        let mut names = vec![format!("_q{id}.{key}"), format!("_r{id}.{key}")];
        let spans = self.doc.spans.iter();
        let spans = spans.filter(|(of, first, last)| *of == id && [*first, *last].contains(&key));
        names.extend(spans.map(|(_, first, last)| format!("_q{id}.{first}.{last}")));
        names
    }

    /// The formulas that use one of the hidden names, or a word, and those that
    /// could not be read, with the text that a person sees.
    pub(crate) fn formulas_with(&self, hidden: &[String], words: &[String]) -> Vec<Again> {
        let uses = |formula: &StoredFormula| {
            if !words.is_empty() && matches!(formula, StoredFormula::Invalid(_)) {
                return true;
            }
            let text = stored_text(formula);
            let found = |word: &str, text: &str| {
                text.match_indices(word).any(|(at, _)| {
                    let after = text[at + word.len()..].chars().next();
                    let before = text[..at].chars().next_back();
                    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
                    !word(after) && !word(before)
                })
            };
            hidden.iter().any(|name| found(name, text))
                || !words.is_empty() && {
                    let text = text.to_lowercase();
                    words.iter().any(|word| found(word, &text))
                }
        };
        let names = Words::new(&self.doc);
        let mut again = Vec::new();
        for (index, worksheet) in self.model.workbook.worksheets.iter().enumerate() {
            let which: Vec<bool> = worksheet.shared_formulas.iter().map(uses).collect();
            if !which.contains(&true) {
                continue;
            }
            if index == 0 {
                for section in self.doc.sections() {
                    for item in section.items() {
                        let formula = worksheet.cell(item, 1).and_then(|cell| cell.get_formula());
                        if formula.is_some_and(|formula| which[formula as usize]) {
                            let text = names.external(&self.item(item), At::Item(section.id));
                            again.push(Again::Item(section.id, item, text));
                        }
                    }
                }
                for (id, _, item) in &self.doc.lists {
                    let formula = worksheet.cell(*item, 1).and_then(|cell| cell.get_formula());
                    if formula.is_some_and(|formula| which[formula as usize]) {
                        let text = names.external(&self.item(*item), At::Item(*id));
                        again.push(Again::Item(*id, *item, text));
                    }
                }
                continue;
            }
            let id = worksheet.sheet_id;
            let table = self.doc.section(id).and_then(Section::table);
            let mut groups: HashMap<i32, Vec<(i32, i32)>> = HashMap::new();
            for (row, column, cell) in worksheet.sheet_data.cells() {
                // Those of a calculated column come from the item.
                let calculated = table.is_some_and(|table| {
                    let column = table.columns.get(column as usize - 1);
                    column.is_none_or(Column::is_calculated)
                });
                if let Some(formula) = cell.get_formula()
                    && which[formula as usize]
                    && !calculated
                {
                    groups.entry(formula).or_default().push((row, column));
                }
            }
            for (formula, cells) in groups {
                // One that could not be read is only words, which do not follow its cell.
                let is_unread = matches!(
                    worksheet.shared_formulas[formula as usize],
                    StoredFormula::Invalid(_)
                );
                let size = if is_unread { 1 } else { cells.len() };
                for cells in cells.chunks(size) {
                    let text = self.formula_text(&names, id, cells[0].0, cells[0].1);
                    again.push(Again::Cells(id, cells.to_vec(), text));
                }
            }
        }
        again
    }

    /// The formula of a cell as a person sees it, without `=`.
    pub(crate) fn formula_text(&self, words: &Words, id: Id, row: i32, column: i32) -> String {
        let text = self
            .model
            .get_localized_cell_content(self.sheet(id), row, column)
            .unwrap_or_default();
        words.external(text.strip_prefix('=').unwrap_or(&text), At::Cell(id))
    }

    pub(crate) fn type_again(&mut self, again: Vec<Again>) {
        if again.is_empty() {
            return;
        }
        let words = Words::new(&self.doc);
        let mut tables = HashSet::new();
        for again in again {
            match again {
                Again::Item(id, item, text) => {
                    let Some(section) = self.doc.section(id) else {
                        continue;
                    };
                    let is_list = self.doc.lists.iter().any(|(_, _, list)| *list == item);
                    if !is_list && !section.items().contains(&item) {
                        continue;
                    }
                    let things = section.things().iter();
                    let section_things: Vec<_> = things.flat_map(|of| of.items()).collect();
                    let live = section
                        .grid()
                        .is_some_and(|grid| grid.checks.contains(&item));
                    let named = section
                        .grid()
                        .is_some_and(|grid| grid.names.iter().any(|(_, name)| *name == item));
                    if section.table().is_some() {
                        tables.insert(id);
                    }
                    let mut text = self.internal(&words, &text, At::Item(id));
                    let is_shown = section_things.contains(&item);
                    if named || is_list || is_shown {
                        text = fixed(&text);
                    }
                    self.set_item(item, &text, live);
                }
                Again::Cells(id, cells, text) => {
                    if self.doc.section(id).is_none() {
                        continue;
                    }
                    let sheet = self.sheet(id);
                    let text = self.internal(&words, &text, At::Cell(id));
                    let first = cells[0];
                    for at in &cells {
                        let style = self.model.workbook.worksheets[sheet as usize]
                            .cell(at.0, at.1)
                            .map_or(0, |cell| cell.get_style());
                        // An array is not put again: it has more than a cell.
                        let array = self.model.workbook.worksheets[sheet as usize]
                            .cell(at.0, at.1)
                            .and_then(|cell| match *cell {
                                Cell::ArrayFormula {
                                    r,
                                    kind: ironcalc_base::types::ArrayKind::Cse,
                                    ..
                                } => Some(r),
                                _ => None,
                            });
                        let done = if let Some((width, height)) = array {
                            self.model
                                .put_array_formula(sheet, at.0, at.1, &text, style, width, height)
                        } else if *at == first {
                            let put = self.model.put_formula(sheet, at.0, at.1, &text, style);
                            put.map(|_| ())
                        } else {
                            self.model.copy_formula(sheet, first, *at, style)
                        };
                        done.expect("there was a formula in the cell");
                    }
                }
            }
        }
        for id in tables {
            self.calculate_records(id, None);
        }
    }

    // Loops --------------------------------------------------------------------

    /// Tells the engine where loops are intended, and which cells vary.
    pub(crate) fn set_loops(&mut self) {
        let mut loops = Vec::new();
        let mut tables = Vec::new();
        let mut lost = Vec::new();
        for section in self.doc.sections() {
            let Kind::Grid(grid) = &section.kind else {
                continue;
            };
            if grid.loops.is_empty() && grid.varies.is_empty() {
                continue;
            }
            let sheet = self.sheet(section.id);
            for (item, start) in &grid.loops {
                if let Some(cells) = self.item_cells(*item, section) {
                    let cells = cells.iter();
                    loops.extend(
                        cells.map(|(row, column)| ((sheet, row as i32, column as i32), *start)),
                    );
                }
            }
            for (item, across, down) in &grid.varies {
                let input = |item: &Option<Item>| {
                    let (id, row, column) = self.input_cell((*item)?)?;
                    Some((self.sheet(id), row as i32, column as i32))
                };
                let (across, down) = (input(across), input(down));
                let Some(cells) = self.item_cells(*item, section) else {
                    continue;
                };
                if across.is_none() && down.is_none() {
                    // Its inputs went away, so it shows nothing.
                    lost.push((sheet, cells));
                } else {
                    tables.push(SensitivityTable {
                        sheet,
                        row: cells.row as i32,
                        column: cells.column as i32,
                        last_row: cells.last_row as i32,
                        last_column: cells.last_column as i32,
                        across,
                        down,
                    });
                }
            }
        }
        for (sheet, cells) in lost {
            for (row, column) in cells.iter() {
                let cells = &self.model.workbook.worksheets[sheet as usize];
                let there = cells.cell(row as i32, column as i32);
                let s = match there.as_deref() {
                    None | Some(Cell::EmptyCell { .. }) => continue,
                    Some(cell) => cell.get_style(),
                };
                self.put(sheet, row, column, Cell::EmptyCell { s });
            }
        }
        self.model.set_loop_cells(&loops);
        self.model.set_sensitivity_tables(tables);
    }

    // Writing ------------------------------------------------------------------

    /// What a cell holds, as it is written in the file.
    pub fn input(&self, id: Id, row: u32, column: u32) -> Input {
        self.input_with(&Words::new(&self.doc), id, row, column)
    }

    /// What was worked out for a state of the book.
    pub(crate) fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The formulas of a section, by row and column.
    pub fn formulas(&self, id: Id) -> Vec<(u32, u32, String)> {
        let words = Words::new(&self.doc);
        let cells = self.worksheet(id).sheet_data.cells();
        cells
            .filter_map(|(row, column, cell)| {
                let at = (row as u32, column as u32);
                match self.input_of(&words, id, at, &cell) {
                    Input::Formula(formula) => Some((at.0, at.1, formula)),
                    _ => None,
                }
            })
            .collect()
    }

    /// The engine, with a sheet for each section, and hidden names.
    pub fn engine(&self) -> &Model<'static> {
        &self.model
    }

    pub(crate) fn input_with(&self, words: &Words, id: Id, row: u32, column: u32) -> Input {
        let worksheet = self.worksheet(id);
        match worksheet.cell(row as i32, column as i32) {
            Some(cell) => self.input_of(words, id, (row, column), &cell),
            None => Input::Empty,
        }
    }

    pub(crate) fn input_of(
        &self,
        words: &Words,
        id: Id,
        (row, column): (u32, u32),
        cell: &Cell,
    ) -> Input {
        match cell {
            Cell::EmptyCell { .. } | Cell::SpillCell { .. } => Input::Empty,
            Cell::BooleanCell { v, .. } => Input::Boolean(*v),
            Cell::NumberCell { v, s } => {
                Input::Number(*v, self.number_format(*s).map(|format| format.to_string()))
            }
            Cell::ErrorCell { ei, .. } => Input::Error(ei.to_string()),
            Cell::SharedString { .. } if let Some(marked) = self.marked(cell) => {
                Input::Marked((**marked).clone())
            }
            Cell::SharedString { si, .. } => {
                let text = self.model.workbook.shared_strings.get(*si as usize);
                Input::Text(text.cloned().unwrap_or_default())
            }
            Cell::CellFormula { .. } | Cell::ArrayFormula { .. } => {
                let table = self.doc.section(id).and_then(Section::table);
                let calculated = table
                    .and_then(|table| table.columns.get(column as usize - 1)?.formula)
                    .map(|item| words.external(&self.item(item), At::Item(id)));
                Input::Formula(
                    calculated
                        .unwrap_or_else(|| self.formula_text(words, id, row as i32, column as i32)),
                )
            }
        }
    }

    /// Forgets how everything is written in the file, to write it our way.
    pub fn write_anew(&mut self) {
        for section in self.doc_mut().sections_mut() {
            section.written = None;
            section.earlier = None;
            section.miscounts.clear();
        }
    }

    /// Whether a formula fills more cells than its own.
    pub fn spills(&self, section: &str, row: u32, column: u32) -> bool {
        let section = self.doc.named(section);
        let cells = section.map(|section| self.filled(section.id, row, column));
        cells.is_some_and(|cells| cells != Cells::cell(row, column))
    }

    /// The cells that the formula in this one fills.
    pub fn filled(&self, id: Id, row: u32, column: u32) -> Cells {
        let cell = self.worksheet(id).cell(row as i32, column as i32);
        let own = Cells::cell(row, column);
        match cell.as_deref() {
            Some(Cell::ArrayFormula {
                r: (width, height), ..
            }) => Cells {
                last_row: row + (*height).max(1) as u32 - 1,
                last_column: column + (*width).max(1) as u32 - 1,
                ..own
            },
            _ => own,
        }
    }

    /// The section as the file has it.
    pub fn written(&self, id: Id) -> Result<Written> {
        let section = self.section(id)?;
        let words = Words::new(&self.doc);
        Ok(match &section.kind {
            Kind::Text(text) => Written::Text(format::Text {
                name: section.name.clone(),
                text: text.clone(),
                unknown: section.unknown.clone(),
            }),
            Kind::Grid(grid) => Written::Grid(self.write_grid(section, grid, &words)),
            Kind::Table(table) => Written::Table(self.write_table(section, table, &words)),
            Kind::Buttons(columns) => Written::Buttons(format::Buttons {
                name: section.name.clone(),
                columns: columns.clone(),
                unknown: section.unknown.clone(),
            }),
            Kind::Charts(_) => Written::Charts(format::Charts {
                name: section.name.clone(),
                charts: self.written_things(&words, section),
                unknown: section.unknown.clone(),
            }),
            Kind::Report(report) => {
                let formula = report.formula;
                let formula =
                    formula.map(|item| words.external(&self.item(item), At::Item(section.id)));
                Written::Report(format::Report {
                    name: section.name.clone(),
                    columns: report.looks_in_order(),
                    rules: self.write_column_rules(section, &words),
                    across: report.across.clone(),
                    totals: report.totals,
                    folded: report.folded.clone(),
                    sql: report.sql.clone(),
                    formula,
                    note: report.note.clone(),
                    unknown: section.unknown.clone(),
                })
            }
        })
    }

    fn write_table(&self, section: &Section, table: &Table, words: &Words) -> format::Table {
        let text = |item: Item| words.external(&self.item(item), At::Item(section.id));
        let columns: Vec<_> = table
            .columns
            .iter()
            .map(|column| format::Column {
                name: column.name.clone(),
                look: column.look.clone(),
                formula: column.formula.map(text),
                question: column.question.clone(),
            })
            .collect();
        let typed: Vec<_> = (1u32..)
            .zip(&columns)
            .filter(|(_, column)| column.formula.is_none())
            .map(|(number, _)| number)
            .collect();
        let sheet = self.worksheet(section.id);
        let mut marks = BTreeMap::new();
        let mut of_styles: HashMap<i32, Emphasis> = HashMap::new();
        let records = (2..=table.records + 1)
            .map(|row| {
                let mut record: Vec<_> = (1u32..)
                    .zip(&typed)
                    .map(
                        |(place, column)| match sheet.cell(row as i32, *column as i32) {
                            Some(cell) => {
                                let input = self.input_of(words, section.id, (row, *column), &cell);
                                let style = cell.get_style();
                                let around = of_styles
                                    .entry(style)
                                    .or_insert_with(|| self.look_at(style).marks());
                                if !around.is_none() && has_words(&input) {
                                    marks.insert((row - 1, place), *around);
                                }
                                input
                            }
                            None => Input::Empty,
                        },
                    )
                    .collect();
                while record.last() == Some(&Input::Empty) {
                    record.pop();
                }
                record
            })
            .collect();
        format::Table {
            name: section.name.clone(),
            look: table.look.clone(),
            question: table.question.clone(),
            columns,
            rules: self.write_column_rules(section, words),
            checks: table.checks.iter().map(|item| text(*item)).collect(),
            records,
            marks,
            miscounts: Vec::new(),
            unknown: section.unknown.clone(),
        }
    }

    fn write_grid(&self, section: &Section, grid: &Grid, words: &Words) -> format::Grid {
        let id = section.id;
        let worksheet = self.worksheet(id);
        let shown = self.shown_only(section);
        let mut cells: Vec<Vec<Input>> = Vec::new();
        let mut of_cells: BTreeMap<(u32, u32), Look> = BTreeMap::new();
        let mut formulas: BTreeMap<(u32, u32), OneFormula> = BTreeMap::new();
        let mut arrays = Vec::new();

        // The looks of whole columns and rows.
        let mut of_columns = vec![Look::default(); grid.columns as usize];
        for col in &worksheet.cols {
            let mut look = col.style.map_or_else(Look::default, |s| self.look_at(s));
            if col.custom_width {
                let width = (col.width * COLUMN_WIDTH_FACTOR).round();
                look.set(Attribute::Width, &width.to_string());
            }
            outline(&mut look, col.outline, col.hidden);
            for column in col.min.max(1)..=col.max.min(grid.columns as i32) {
                of_columns[column as usize - 1] = look.clone();
            }
        }
        let mut of_rows: BTreeMap<u32, Look> = BTreeMap::new();
        for row in &worksheet.rows {
            if row.r < 1 || row.r > grid.rows as i32 {
                continue;
            }
            let mut look = if row.custom_format {
                self.look_at(row.s)
            } else {
                Look::default()
            };
            if row.custom_height {
                let height = (row.height * ROW_HEIGHT_FACTOR).round();
                look.set(Attribute::Height, &height.to_string());
            }
            outline(&mut look, row.outline, row.hidden);
            if !look.is_empty() {
                of_rows.insert(row.r as u32, look);
            }
        }

        // The same formula can be there twice.
        let mut same: HashMap<&StoredFormula, i32> = HashMap::new();
        let first: Vec<i32> = (0..)
            .zip(&worksheet.shared_formulas)
            .map(|(index, formula)| *same.entry(formula).or_insert(index))
            .collect();
        let mut looks: HashMap<i32, Look> = HashMap::new();
        for (row, column, cell) in worksheet.sheet_data.cells() {
            let (row, column) = (row as u32, column as u32);
            if row > grid.rows || column > grid.columns {
                continue;
            }
            let style = cell.get_style();
            let mut look = looks
                .entry(style)
                .or_insert_with(|| self.look_at(style))
                .clone();
            if shown.iter().any(|cells| cells.contains(row, column)) {
                of_cells.insert((row, column), look);
                continue;
            }
            match *cell {
                // One that can fill more cells is one like any other: how many
                // it fills now is a result.
                Cell::CellFormula { f, .. }
                | Cell::ArrayFormula {
                    f,
                    kind: ironcalc_base::types::ArrayKind::Dynamic,
                    ..
                } => {
                    let formula = &worksheet.shared_formulas[f as usize];
                    let formula = one_formula(first[f as usize], formula, (row, column));
                    formulas.insert((row, column), formula);
                }
                Cell::ArrayFormula {
                    r: (width, height), ..
                } => {
                    let area = Cells {
                        row,
                        column,
                        last_row: row + height as u32 - 1,
                        last_column: column + width as u32 - 1,
                    };
                    let text = self.formula_text(words, id, row as i32, column as i32);
                    arrays.push((area, text));
                }
                _ => {
                    let mut input = self.input_of(words, id, (row, column), &cell);
                    if let Input::Number(_, format) = &mut input
                        && let Some(is) = format.as_deref()
                    {
                        // How a number is written says its format, if nothing
                        // else does. A date is always written as one.
                        let around = of_rows
                            .get(&row)
                            .and_then(|look| look.get(Attribute::Format))
                            .or(of_columns[column as usize - 1].get(Attribute::Format));
                        let is_spelled = look.has_spelled_format() && around.is_none();
                        // `7.5%` says more than `0.075`, and brings no other format.
                        let is_percent =
                            look.kind() == Holds::Percent && look.get(Attribute::Format).is_none();
                        if !shows_a_date(is) && !is_spelled && !is_percent {
                            *format = None;
                        } else if around.is_none() && Input::parse(&input.spell()) == input {
                            look.remove(Attribute::Format);
                        }
                    }
                    if input != Input::Empty {
                        set_input(&mut cells, row, column, input);
                    }
                }
            }
            of_cells.insert((row, column), look);
        }

        // A cell that is not there looks as its row alone, which the file has to say where the
        // column has a look too.
        let columns = worksheet.cols.iter().filter(|col| col.style.is_some());
        let columns = columns.flat_map(|col| col.min.max(1)..=col.max.min(grid.columns as i32));
        let columns: Vec<u32> = columns.map(|column| column as u32).collect();
        let rows = worksheet.rows.iter().filter(|row| row.custom_format);
        for row in rows.filter(|row| (1..=grid.rows as i32).contains(&row.r)) {
            for column in &columns {
                let look = of_cells.entry((row.r as u32, *column));
                look.or_insert_with(|| self.look_at(row.s));
            }
        }

        for (&(row, column), link) in &worksheet.links {
            let (at, link) = ((row as u32, column as u32), link_text(link));
            if at.0 > grid.rows || at.1 > grid.columns {
                continue;
            }
            let look = of_cells.entry(at);
            let look = look.or_insert_with(|| self.look_at(worksheet.get_style(row, column)));
            let _ = look.try_set(Attribute::Link, &link);
        }

        // One line for neighbours with the same formula.
        let mut fills = Vec::new();
        for (area, _) in rectangles(formulas) {
            let text =
                |row: u32, column: u32| self.formula_text(words, id, row as i32, column as i32);
            if area.last_row > area.row || area.last_column - area.column >= 3 {
                fills.push((area, text(area.row, area.column)));
            } else {
                for (row, column) in area.iter() {
                    set_input(&mut cells, row, column, Input::Formula(text(row, column)));
                }
            }
        }

        // What is around the words of a cell needs no line about it.
        let mut marks = BTreeMap::new();
        for (&(row, column), look) in &mut of_cells {
            let around = look.marks();
            let cell = cells.get(row as usize - 1);
            let cell = cell.and_then(|row| row.get(column as usize - 1));
            if !cell.is_some_and(has_words) {
                look.unmark(around & ONLY_MARKS);
                continue;
            }
            if around.is_none() {
                continue;
            }
            marks.insert((row, column), around);
            look.unmark(around);
            for attribute in Attribute::of_words(around) {
                let of_row = of_rows.get(&row).and_then(|look| look.get(attribute));
                let around = of_row.or(of_columns[column as usize - 1].get(attribute));
                if let Some(said) = around {
                    look.set(attribute, said);
                }
            }
        }

        let mut looks = Looks {
            rows: grid.rows,
            columns: grid.columns,
            of_columns: &of_columns,
            of_rows: &of_rows,
            of_cells: &of_cells,
        }
        .lines();
        let mut add = |area: Area, more: Look| match looks.iter_mut().find(|(a, _)| *a == area) {
            Some((_, look)) => look.extend(&more),
            None => looks.push((area, more)),
        };
        let one_with = |attribute: Attribute, value: &str| {
            let mut look = Look::default();
            look.set(attribute, value);
            look
        };
        let mut merges = self.merges(id);
        merges.sort_by_key(|merge| (merge.row, merge.column));
        for merge in merges {
            add(Area::Cells(merge), one_with(Attribute::Merge, "yes"));
        }
        let choices = grid.choices.iter();
        let choices: Vec<(Area, &str)> = choices
            .filter_map(|(item, choice)| Some((area_of(&self.item(*item))?, &**choice)))
            .collect();
        for (area, choice) in without_covered(&choices) {
            add(area, one_with(Attribute::Choice, choice));
        }
        let (apart, in_order) = self.seen_scales(grid);
        for (_, area, scale) in apart {
            add(area, one_with(Attribute::Scale, scale));
        }
        for (area, (_, look)) in self.seen_unknown(grid) {
            add(area, look);
        }
        let in_order = in_order.into_iter();
        looks.extend(in_order.map(|(_, area, scale)| (area, one_with(Attribute::Scale, scale))));

        let text = |item: Item| words.external(&self.item(item), At::Item(id));
        let one = |item: Option<Item>| {
            let item = item?;
            self.input_cell(item)?;
            Some(unfixed(&text(item)))
        };
        format::Grid {
            name: section.name.clone(),
            rows: grid.rows,
            columns: grid.columns,
            freeze: grid.freeze,
            plain: grid.plain,
            paper: grid.paper.clone(),
            looks,
            rules: grid
                .rules
                .iter()
                .filter_map(|rule| {
                    Some(format::Rule {
                        of: area_of(&self.item(rule.of))?,
                        look: rule.look.clone(),
                        when: text(rule.when),
                    })
                })
                .collect(),
            fills,
            arrays,
            names: grid
                .names
                .iter()
                .map(|(name, item)| (name.clone(), unfixed(&text(*item))))
                .collect(),
            things: self.written_things(words, section),
            loops: grid
                .loops
                .iter()
                .filter_map(|(item, start)| Some((self.item_cells(*item, section)?, *start)))
                .collect(),
            varies: grid
                .varies
                .iter()
                .filter_map(|(cells, across, down)| {
                    let (across, down) = (one(*across), one(*down));
                    (across.is_some() || down.is_some()).then_some(format::Vary {
                        cells: self.item_cells(*cells, section)?,
                        across,
                        down,
                    })
                })
                .collect(),
            checks: grid.checks.iter().map(|item| text(*item)).collect(),
            cells,
            marks,
            miscounts: grid.miscounts(),
            unknown: section.unknown.clone(),
        }
    }

    /// The colours by value as the file has them: first those that have no cells in common with
    /// others, by their place, and then those whose order counts.
    pub(crate) fn seen_scales<'a>(
        &self,
        grid: &'a Grid,
    ) -> (Vec<(Item, Area, &'a str)>, Vec<(Item, Area, &'a str)>) {
        Self::scales_in(grid, |item| area_of(&self.item(item)))
    }

    /// The same in a state, in which `area` says where an item is.
    pub(crate) fn scales_in(
        grid: &Grid,
        area: impl Fn(Item) -> Option<Area>,
    ) -> (Vec<(Item, Area, &str)>, Vec<(Item, Area, &str)>) {
        let scales = grid.scales.iter();
        let scales: Vec<(Item, Area, &str)> = scales
            .filter_map(|(item, scale)| Some((*item, area(*item)?, &**scale)))
            .collect();
        let on_sheet = |area: Area| area.within(MAX_ROWS, MAX_COLUMNS);
        // One under another cannot be seen.
        let is_seen = |(index, (_, area, _)): &(usize, &(Item, Area, &str))| {
            let mut later = scales[index + 1..].iter();
            !later.any(|(_, later, _)| {
                let both = on_sheet(*area).zip(on_sheet(*later));
                both.is_some_and(|(area, later)| later.common(&area) == Some(area))
            })
        };
        let seen = scales.iter().enumerate().filter(is_seen);
        let scales: Vec<_> = seen.map(|(_, scale)| *scale).collect();
        // Where they have cells in common their order counts.
        let (in_order, mut apart): (Vec<_>, Vec<_>) = scales.iter().partition(|scale| {
            let mut others = scales.iter().filter(|other| other.0 != scale.0);
            others.any(|(_, other, _)| {
                let both = on_sheet(scale.1).zip(on_sheet(*other));
                both.is_some_and(|(a, b)| a.intersects(&b))
            })
        });
        apart.sort_by_key(|(_, area, _)| *area);
        (apart, in_order)
    }

    /// The words that are not known as the file has them: those of the same cells together, with
    /// the first item of them.
    pub(crate) fn seen_unknown(&self, grid: &Grid) -> BTreeMap<Area, (Item, Look)> {
        Self::unknown_in(grid, |item| area_of(&self.item(item)))
    }

    /// The same in a state, in which `area` says where an item is.
    pub(crate) fn unknown_in(
        grid: &Grid,
        area: impl Fn(Item) -> Option<Area>,
    ) -> BTreeMap<Area, (Item, Look)> {
        let mut all = BTreeMap::new();
        for (item, words) in &grid.unknown {
            if let Some(area) = area(*item) {
                let (_, look) = all.entry(area).or_insert_with(|| (*item, Look::default()));
                look.add_unknown(words);
            }
        }
        all
    }

    /// In the middle of a change, the texts are of what it did so far.
    pub(crate) fn settle(&mut self) {
        if let Some(base) = self.base.take() {
            self.finish(&base);
            self.base = Some(self.step(&base.label));
        }
    }

    /// The text of a block of a tab.
    pub fn block_text(&mut self, tab: usize, block: usize) -> Result<Arc<str>> {
        self.settle();
        self.text_of(tab, block)
    }

    pub(crate) fn text_of(&mut self, tab: usize, block: usize) -> Result<Arc<str>> {
        let there = self.doc.tabs.get(tab).and_then(|tab| tab.blocks.get(block));
        let there = there.ok_or("it is not there")?;
        let section = match there {
            Block::Space(text) | Block::Broken(text, _) => return Ok(Arc::clone(text)),
            Block::Section(section) => section,
        };
        if let Some(text) = &section.written {
            return Ok(Arc::clone(text));
        }
        let id = section.id;
        let newline = self.doc.tabs[tab].newline;
        let earlier = section.earlier.clone();
        let short_records = !section.miscounts.is_empty();
        let mut text = self.written(id)?.write(newline);
        if let Some(earlier) = earlier {
            text = format::respell(&earlier, &text, short_records);
        }
        let text: Arc<str> = text.into();
        let written = Some(Arc::clone(&text));
        // The step before has the text too, so that it does not look as if it
        // was just written by hand.
        if let Some(section) = self
            .base
            .as_mut()
            .and_then(|base| Arc::make_mut(&mut base.doc).section_mut(id))
        {
            section.written.clone_from(&written);
        }
        let section = self.doc_mut().section_mut(id).expect("it is there");
        section.written = written;
        section.earlier = None;
        Ok(text)
    }

    /// The text of a tab, as it is saved.
    pub fn text(&mut self, tab: usize) -> Result<String> {
        Ok(self.text_and_starts(tab)?.0)
    }

    /// The text of a tab, and where each of its blocks begins in it.
    pub fn text_and_starts(&mut self, tab: usize) -> Result<(String, Vec<usize>)> {
        self.settle();
        let count = self
            .doc
            .tabs
            .get(tab)
            .ok_or("there is no such sheet")?
            .blocks
            .len();
        let newline = self.doc.tabs[tab].newline;
        let mut whole = String::new();
        let mut starts = Vec::with_capacity(count);
        for block in 0..count {
            let text = self.text_of(tab, block)?;
            // The last line of a file can have no end.
            if !whole.is_empty() && !whole.ends_with('\n') && !text.is_empty() {
                whole += newline;
            }
            starts.push(whole.len());
            whole += &text;
        }
        Ok((whole, starts))
    }

    /// The tabs as the file has them, without their results: see
    /// [`Book::put_in`].
    pub fn files(&mut self) -> Result<Vec<format::TabFile>> {
        (0..self.doc.tabs.len())
            .map(|index| {
                let text = self.text(index)?;
                let tab = &self.doc.tabs[index];
                let threads = tab.threads.iter();
                Ok(format::TabFile {
                    id: tab.id.clone(),
                    file: tab.file.clone(),
                    name: tab.name.clone(),
                    text,
                    comments: threads.map(|thread| self.write_thread(thread)).collect(),
                    answers: self.write_answers(index),
                })
            })
            .collect()
    }

    pub(crate) fn write_thread(&self, thread: &Thread) -> format::Thread {
        let anchor = match &thread.anchor {
            Anchor::Text(text) => format::Anchor::Text { text: text.clone() },
            Anchor::Lost(section, cells) => format::Anchor::Cells {
                section: section.clone(),
                cells: *cells,
            },
            Anchor::Cells(id, item) => {
                let section = self.doc.section(*id);
                let cells = section.and_then(|section| self.item_cells(*item, section));
                format::Anchor::Cells {
                    section: section.map(|s| s.name.clone()).unwrap_or_default(),
                    cells: cells.unwrap_or(Cells::cell(1, 1)),
                }
            }
        };
        format::Thread {
            id: thread.id.clone(),
            anchor,
            resolved: thread.resolved,
            comments: thread.comments.clone(),
        }
    }

    fn anchor_threads(&mut self, files: Vec<format::TabFile>) {
        for (index, file) in files.into_iter().enumerate() {
            let threads = file
                .comments
                .into_iter()
                .map(|thread| {
                    let anchor = match thread.anchor {
                        format::Anchor::Text { text } => Anchor::Text(text),
                        format::Anchor::Cells { section, cells } => {
                            let found = self.doc.named(&section);
                            match found.map(|found| (found.id, found.name.clone())) {
                                Some((id, name)) => {
                                    Anchor::Cells(id, self.area_item(&name, Area::Cells(cells)))
                                }
                                None => Anchor::Lost(section, cells),
                            }
                        }
                    };
                    Thread {
                        id: thread.id,
                        anchor,
                        resolved: thread.resolved,
                        comments: thread.comments,
                    }
                })
                .collect();
            self.doc_mut().tabs[index].threads = threads;
        }
    }
}

/// A formula to read again, with its text.
#[derive(Debug, Clone)]
pub(crate) enum Again {
    Item(Id, Item, String),
    /// The same in all of them.
    Cells(Id, Vec<(i32, i32)>, String),
}

/// Whether there can be marks around what a cell holds.
pub(crate) fn has_words(input: &Input) -> bool {
    match input.as_text() {
        Some(text) => !text.trim().is_empty(),
        None => *input != Input::Empty,
    }
}

fn set_input(cells: &mut Vec<Vec<Input>>, row: u32, column: u32, input: Input) {
    let (row, column) = (row as usize, column as usize);
    if cells.len() < row {
        cells.resize(row, Vec::new());
    }
    let row = &mut cells[row - 1];
    if row.len() < column {
        row.resize(column, Input::Empty);
    }
    row[column - 1] = input;
}

pub(crate) fn outline(look: &mut Look, outline: Outline, hidden: bool) {
    if outline.level > 0 {
        look.set(Attribute::Level, &outline.level.to_string());
    }
    if outline.folded {
        look.set(Attribute::Folded, "yes");
    } else if hidden {
        look.set(Attribute::Hidden, "yes");
    }
}

/// Whether it is one of the names that only the engine knows.
pub(crate) fn is_hidden(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next() == Some('_')
        && matches!(chars.next(), Some('n' | 'q' | 'r'))
        && chars.next().is_some_and(|c| c.is_ascii_digit())
}

/// The number of a formula, and the cell where it is if it is for that one alone.
pub(crate) type OneFormula = (i32, Option<(u32, u32)>);

/// What neighbours share if one formula says what is in all of them. One that cannot be read has
/// its words as they are, and no other cell reads them from its own place.
pub(crate) fn one_formula(number: i32, formula: &StoredFormula, at: (u32, u32)) -> OneFormula {
    let is_alone = matches!(formula, StoredFormula::Invalid(_));
    (number, is_alone.then_some(at))
}

pub(crate) fn stored_text(formula: &StoredFormula) -> &str {
    match formula {
        StoredFormula::Valid(text) => text,
        StoredFormula::Invalid(invalid) => &invalid.formula,
    }
}

pub(crate) fn formula_of<'a>(
    cell: Option<&Cell>,
    snapshot: &'a Snapshot,
    sheet: u32,
) -> Option<&'a StoredFormula> {
    let index = cell?.get_formula()?;
    snapshot.formulas(sheet)?.get(index as usize)
}

/// A cell of a sheet, with what it holds in one state and in another.
type Changed<'a> = (i32, i32, Option<Cow<'a, Cell>>, Option<Cow<'a, Cell>>);

/// The cells of a sheet that are not the same in two states. A cell has only the number of its
/// formula, which is another formula in a state that did not come from the first one.
pub(crate) fn changed_cells<'a>(
    (from, old): (&'a Snapshot, u32),
    (to, new): (&'a Snapshot, u32),
) -> impl Iterator<Item = Changed<'a>> {
    let formulas = (from.formulas(old), to.formulas(new));
    let changed: HashSet<i32> = match formulas {
        (Some(a), Some(b)) if !std::ptr::eq(a, b) => {
            let pairs = (0..).zip(a.iter().zip(b));
            let changed = pairs.filter(|(_, (a, b))| a != b);
            changed.map(|(index, _)| index).collect()
        }
        _ => HashSet::new(),
    };
    let cells = from.cells(old).zip(to.cells(new));
    let all = cells.filter(|_| !changed.is_empty());
    let same = all.into_iter().flat_map(move |(a, b)| {
        let changed = changed.clone();
        let with = b.cells().filter(move |(_, _, cell)| {
            let formula = cell.get_formula();
            formula.is_some_and(|formula| changed.contains(&formula))
        });
        with.filter_map(move |(row, column, cell)| {
            let there = a.cell(row, column).filter(|there| *there == cell)?;
            Some((row, column, Some(there), Some(cell)))
        })
    });
    let others = cells.into_iter().flat_map(|(a, b)| a.differences(b));
    others.chain(same)
}

/// Without looking at what is only an answer.
/// The rows and columns that a grid has more than its text says.
fn added_to(grid: &format::Grid) -> (Added, Added) {
    let mut added = (Added::default(), Added::default());
    for miscount in &grid.miscounts {
        match *miscount {
            Miscount::Rows { said, .. } => added.0 = Added::new(said, grid.rows),
            Miscount::Columns { said, .. } => added.1 = Added::new(said, grid.columns),
            Miscount::Record { .. } => {}
        }
    }
    added
}

pub(crate) fn same_kind(a: &Kind, b: &Kind) -> bool {
    match (a, b) {
        (Kind::Report(a), Kind::Report(b)) => {
            a.sql == b.sql
                && a.formula.is_some() == b.formula.is_some()
                && a.across == b.across
                && a.totals == b.totals
                && a.folded == b.folded
                && a.looks == b.looks
                && a.note == b.note
                && a.rules == b.rules
        }
        _ => a == b,
    }
}

pub(crate) fn error_of(text: &str) -> Error {
    match text {
        "#DIV/0!" => Error::DIV,
        "#VALUE!" => Error::VALUE,
        "#REF!" => Error::REF,
        "#NAME?" => Error::NAME,
        "#NUM!" => Error::NUM,
        "#NULL!" => Error::NULL,
        "#CIRC!" => Error::CIRC,
        "#SPILL!" => Error::SPILL,
        "#CALC!" => Error::CALC,
        _ => Error::NA,
    }
}

/// What a text says in a cell that holds a yes or no.
pub(crate) fn yes_or_no(input: &Input) -> Option<Input> {
    let text = input.as_text()?;
    let is_yes = text.eq_ignore_ascii_case("yes");
    (is_yes || text.eq_ignore_ascii_case("no")).then_some(Input::Boolean(is_yes))
}

/// Only what is of cells: the rest is of the whole column or row.
pub(crate) fn of_cells(look: &Look) -> Look {
    use Attribute::*;
    let mut cells = look.clone();
    cells.take_unknown();
    for attribute in [
        Key, In, Total, Choice, Scale, Merge, Width, Height, Level, Folded, Hidden,
    ] {
        cells.remove(attribute);
    }
    if look.is_file() {
        cells.remove(Type);
    }
    cells
}

/// The looks of a grid in the file, to find those of a cell.
struct GridLooks<'a> {
    looks: &'a [(Area, Look)],
    /// By their place in `looks`.
    columns: BTreeMap<u32, Vec<u32>>,
    rows: BTreeMap<u32, Vec<u32>>,
    cells: BTreeMap<(u32, u32), Vec<u32>>,
}

impl<'a> GridLooks<'a> {
    fn new(grid: &'a format::Grid) -> Self {
        let mut of = Self {
            looks: &grid.looks,
            columns: BTreeMap::new(),
            rows: BTreeMap::new(),
            cells: BTreeMap::new(),
        };
        for (index, (area, look)) in grid.looks.iter().enumerate() {
            let index = index as u32;
            match *area {
                Area::Columns { first, last } => {
                    for column in first..=last.min(grid.columns) {
                        of.columns.entry(column).or_default().push(index);
                    }
                }
                Area::Rows { first, last } => {
                    for row in first..=last.min(grid.rows) {
                        of.rows.entry(row).or_default().push(index);
                    }
                }
                Area::Cells(_) if of_cells(look).is_empty() => {}
                Area::Cells(_) => {
                    for cell in area
                        .within(grid.rows, grid.columns)
                        .iter()
                        .flat_map(|c| c.iter())
                    {
                        of.cells.entry(cell).or_default().push(index);
                    }
                }
            }
        }
        of
    }

    fn together(&self, which: &[u32]) -> Look {
        let mut look = Look::default();
        for index in which {
            look.extend(&self.looks[*index as usize].1);
        }
        look
    }

    fn of_column(&mut self, column: u32) -> Option<Look> {
        Some(self.together(self.columns.get(&column)?))
    }

    fn of_row(&self, row: u32) -> Option<Look> {
        Some(self.together(self.rows.get(&row)?))
    }

    fn rows(&self) -> Vec<u32> {
        self.rows.keys().copied().collect()
    }

    /// Those that a cell is in, in order.
    fn which(&self, row: u32, column: u32) -> Vec<u32> {
        let mut which = Vec::new();
        which.extend(self.columns.get(&column).into_iter().flatten());
        which.extend(self.rows.get(&row).into_iter().flatten());
        which.extend(self.cells.get(&(row, column)).into_iter().flatten());
        which.sort_unstable();
        which
    }

    /// The cells that neither their row nor their column gives a look alone.
    fn cells_with_look(&self) -> Vec<(u32, u32)> {
        let mut cells: Vec<_> = self.cells.keys().copied().collect();
        let styled = |which: &&Vec<u32>| {
            let look = self.together(which);
            !of_cells(&look).is_empty()
        };
        let columns: Vec<u32> = self
            .columns
            .iter()
            .filter(|(_, which)| styled(which))
            .map(|(column, _)| *column)
            .collect();
        for (row, _) in self.rows.iter().filter(|(_, which)| styled(which)) {
            cells.extend(columns.iter().map(|column| (*row, *column)));
        }
        cells
    }
}

/// What a formula has given.
pub(crate) fn is_error(cell: &Cell) -> Option<Error> {
    match cell {
        Cell::ErrorCell { ei, .. } => Some(ei.clone()),
        Cell::CellFormula {
            v: FormulaValue::Error { ei, .. },
            ..
        }
        | Cell::ArrayFormula {
            v: FormulaValue::Error { ei, .. },
            ..
        } => Some(ei.clone()),
        Cell::SpillCell {
            v: ironcalc_base::types::SpillValue::Error(ei),
            ..
        } => Some(ei.clone()),
        _ => None,
    }
}
