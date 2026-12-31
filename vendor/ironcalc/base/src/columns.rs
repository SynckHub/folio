//! The values of columns that many formulas read, kept while one pass runs.
//!
//! A thousand lookups over a table of ten thousand rows read the same column a
//! thousand times. From the second time on its values are kept here, with an
//! index of its texts and numbers, and a lookup looks only at the cells that
//! can be the ones it wants.
//!
//! This never changes a result. A column is kept only once each of its cells
//! holds what it holds until the pass ends: a constant, or a formula that has
//! run and is on no loop that is repeated. It is read the first time as it
//! always was, cell by cell, so what a formula depends on is found as before.
//! The index only leaves cells out: those that it gives are still compared as
//! the function compares them.

use std::{collections::HashMap, sync::Arc};

use crate::{
    calc_result::CalcResult,
    evaluation::{CellState, KeyBuild},
    expressions::{token::is_english_error_string, types::CellReferenceIndex},
    functions::util::parse_date_criterion,
    locale::Locale,
    model::Model,
    number_format::{parse_finite_number, to_excel_precision},
    types::{Cell, DateSystem},
};

/// Shorter ones are read as fast as they are found here.
const FEWEST_ROWS: i32 = 16;
/// A column that is read in too many different places is not worth keeping.
const MOST_REBUILDS: u32 = 8;

#[cfg(test)]
thread_local! {
    /// Lets a test read every cell as if nothing was kept.
    pub(crate) static KEEPS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

#[derive(Default)]
pub(crate) struct Columns {
    /// Whether values may be kept now: every cell is evaluated once.
    pub(crate) are_kept: bool,
    /// The one cell whose value is not what it will be.
    pub(crate) except: Option<CellReferenceIndex>,
    kept: HashMap<(u32, i32, i32), Kept, KeyBuild>,
    /// What `SUM` gave from a cell down: `(sheet, row, column)`.
    sums: HashMap<(u32, i32, i32), Sum, KeyBuild>,
}

impl Columns {
    pub(crate) fn clear(&mut self) {
        self.kept.clear();
        self.sums.clear();
    }

    /// Cells of a sheet were written that were not there before.
    pub(crate) fn forget_sheet(&mut self, sheet: u32) {
        self.kept.retain(|key, _| key.0 != sheet);
        self.sums.retain(|key, _| key.0 != sheet);
    }

    fn may_keep(&self, sheet: u32, column: i32, first: i32, last: i32) -> bool {
        let is_in = |cell: &CellReferenceIndex| {
            cell.sheet == sheet && cell.column == column && (first..=last).contains(&cell.row)
        };
        #[cfg(test)]
        if !KEEPS.get() {
            return false;
        }
        self.are_kept && last - first + 1 >= FEWEST_ROWS && !self.except.as_ref().is_some_and(is_in)
    }
}

#[derive(Default)]
struct Kept {
    uses: u32,
    rebuilds: u32,
    column: Arc<Column>,
}

#[derive(Clone, Copy, Default)]
struct Sum {
    uses: u32,
    /// Up to this row, or nothing yet.
    last: Option<(i32, f64)>,
}

/// Neighbouring cells of a column, from `first` down.
#[derive(Clone, Default)]
pub(crate) struct Column {
    first: i32,
    values: Vec<CalcResult>,
    /// How many of them are in the index.
    indexed: usize,
    numbers: HashMap<u64, Vec<u32>>,
    texts: HashMap<String, Vec<u32>>,
    /// Texts that may be read as a date.
    dates: Vec<u32>,
}

/// What a cell has to be equal to.
pub(crate) enum Wanted {
    Number(f64),
    Text(String),
}

impl Wanted {
    /// What a lookup without wildcards looks for.
    pub(crate) fn of_lookup(value: &CalcResult) -> Option<Self> {
        match value {
            CalcResult::Number(number) => Some(Self::Number(*number)),
            CalcResult::String(text) => Some(Self::Text(text_key(text))),
            _ => None,
        }
    }

    /// What a criterion wants, if it wants one thing: see `build_criteria`.
    pub(crate) fn of_criterion(
        criterion: &CalcResult,
        locale: &Locale,
        date_system: DateSystem,
    ) -> Option<Self> {
        let text = match criterion {
            CalcResult::Number(number) => return Some(Self::Number(*number)),
            CalcResult::String(text) => text,
            _ => return None,
        };
        if text.starts_with(['<', '>']) {
            return None;
        }
        let text = text.strip_prefix('=').unwrap_or(text);
        if let Some(number) = parse_finite_number(text) {
            return Some(Self::Number(number));
        }
        if text.is_empty()
            || text.contains(['*', '?'])
            || text.to_lowercase().parse::<bool>().is_ok()
            || is_english_error_string(text)
        {
            return None;
        }
        match parse_date_criterion(text, locale, date_system) {
            Some(date) => Some(Self::Number(date)),
            None => Some(Self::Text(text_key(text))),
        }
    }
}

/// The same for texts that are equal but for their capitals, in whichever way
/// they are compared.
fn text_key(text: &str) -> String {
    match text.is_ascii() {
        true => text.to_ascii_uppercase(),
        false => text.to_lowercase().to_uppercase(),
    }
}

/// The same for numbers that are equal in their first 15 digits.
fn number_key(number: f64) -> u64 {
    let rounded = match number.fract() == 0.0 && number.abs() < 1e15 {
        true => number,
        false => to_excel_precision(number, 15),
    };
    // -0 is 0
    (rounded + 0.0).to_bits()
}

impl Column {
    fn end(&self) -> i32 {
        self.first + self.values.len() as i32
    }

    fn covers(&self, first: i32, last: i32) -> bool {
        self.first <= first && last < self.end()
    }

    pub(crate) fn value(&self, row: i32) -> &CalcResult {
        &self.values[(row - self.first) as usize]
    }

    pub(crate) fn values(&self, first: i32, last: i32) -> &[CalcResult] {
        &self.values[(first - self.first) as usize..=(last - self.first) as usize]
    }

    fn index(&mut self) {
        for (place, value) in self.values.iter().enumerate().skip(self.indexed) {
            let place = place as u32;
            match value {
                CalcResult::Number(number) => {
                    let places = self.numbers.entry(number_key(*number));
                    places.or_default().push(place);
                }
                CalcResult::String(text) => {
                    if let Some(number) = parse_finite_number(text) {
                        let places = self.numbers.entry(number_key(number));
                        places.or_default().push(place);
                    } else if text.contains(['/', '-', '.']) && text.contains(char::is_numeric) {
                        self.dates.push(place);
                    }
                    self.texts.entry(text_key(text)).or_default().push(place);
                }
                _ => {}
            }
        }
        self.indexed = self.values.len();
    }

    /// The cells from `first` to `last` that may hold it, as their places from
    /// the first one kept, in order. The second are texts that may be a date,
    /// which a criterion takes as a number and a lookup does not.
    fn places_with(&self, wanted: &Wanted, first: i32, last: i32) -> (&[u32], &[u32]) {
        let (first, last) = ((first - self.first) as u32, (last - self.first) as u32);
        let within = |places: &'_ [u32]| {
            let start = places.partition_point(|place| *place < first);
            let end = places.partition_point(|place| *place <= last);
            start..end
        };
        let empty: &[u32] = &[];
        let (places, dates) = match wanted {
            Wanted::Text(text) => (self.texts.get(text), empty),
            Wanted::Number(number) => (self.numbers.get(&number_key(*number)), &self.dates[..]),
        };
        let places = places.map_or(empty, Vec::as_slice);
        (&places[within(places)], &dates[within(dates)])
    }

    /// How many rows `rows_with` gives.
    pub(crate) fn count_with(&self, wanted: &Wanted, first: i32, last: i32) -> usize {
        let (places, dates) = self.places_with(wanted, first, last);
        places.len() + dates.len()
    }

    /// The rows that may meet a criterion, in order.
    pub(crate) fn rows_with(&self, wanted: &Wanted, first: i32, last: i32) -> Vec<i32> {
        let (places, dates) = self.places_with(wanted, first, last);
        let mut rows: Vec<i32> = places
            .iter()
            .chain(dates)
            .map(|place| self.first + *place as i32)
            .collect();
        if !dates.is_empty() {
            rows.sort_unstable();
        }
        rows
    }

    /// The first row, or the last one, that a lookup finds.
    pub(crate) fn row_of(
        &self,
        wanted: &Wanted,
        (first, last): (i32, i32),
        from_the_end: bool,
        is_it: impl Fn(&CalcResult) -> bool,
    ) -> Option<i32> {
        let (places, _) = self.places_with(wanted, first, last);
        let mut places = places
            .iter()
            .filter(|place| is_it(&self.values[**place as usize]));
        let place = match from_the_end {
            true => places.next_back(),
            false => places.next(),
        };
        place.map(|place| self.first + *place as i32)
    }
}

impl Model<'_> {
    /// The value of a cell that will not change until the pass ends.
    fn settled_value(&self, cell: CellReferenceIndex) -> Option<CalcResult> {
        let evaluation = &self.evaluation;
        let at = (cell.sheet, cell.row, cell.column);
        let is_varied = evaluation.inputs.contains(&at)
            || evaluation.sensitivity_tables.iter().any(|table| {
                table.sheet == cell.sheet
                    && (table.row..=table.last_row).contains(&cell.row)
                    && (table.column..=table.last_column).contains(&cell.column)
            });
        if is_varied {
            return None;
        }
        let has_run = |source: &(u32, i32, i32)| {
            !evaluation.unsteady.contains(source)
                && (evaluation.cells.get(source) == Some(&CellState::Evaluated)
                    || evaluation.steady.contains(source))
        };
        let found = self.fetch_cell(cell);
        let Some(found) = found.as_deref() else {
            return Some(CalcResult::EmptyCell);
        };
        let is_settled = match found {
            Cell::CellFormula { .. } | Cell::ArrayFormula { .. } => has_run(&at),
            Cell::SpillCell { a, .. } => has_run(&(cell.sheet, a.0, a.1)),
            _ => true,
        };
        is_settled.then(|| self.get_cell_value(found, cell))
    }

    /// The values of cells of a column, if they can be kept. They are evaluated
    /// first if the formula reads all of them anyway (`reads_all`). Otherwise
    /// they are only given if there is nothing to evaluate.
    pub(crate) fn column(
        &mut self,
        (sheet, column): (u32, i32),
        (first, last): (i32, i32),
        reads_all: bool,
    ) -> Option<Arc<Column>> {
        let columns = &mut self.evaluation.columns;
        if !columns.may_keep(sheet, column, first, last) {
            return None;
        }
        let kept = columns.kept.entry((sheet, 0, column)).or_default();
        if kept.column.covers(first, last) {
            return Some(Arc::clone(&kept.column));
        }
        kept.uses += 1;
        if kept.uses < 2 || kept.rebuilds > MOST_REBUILDS {
            return None;
        }
        // What is read on goes on from what there is.
        let goes_on = !kept.column.values.is_empty()
            && kept.column.first <= first
            && first <= kept.column.end();
        let from = if goes_on { kept.column.end() } else { first };
        if !goes_on {
            kept.rebuilds += 1;
        }
        let mut values = Vec::with_capacity((last + 1 - from) as usize);
        for row in from..=last {
            let cell = CellReferenceIndex { sheet, row, column };
            if reads_all {
                self.evaluate_cell(cell);
                if self.evaluation.restart.is_some() || self.evaluation.unwinding {
                    return None;
                }
            }
            values.push(self.settled_value(cell)?);
        }
        let kept = self.evaluation.columns.kept.get_mut(&(sheet, 0, column))?;
        // What those cells read may have read the same column.
        if kept.column.covers(first, last) {
            return Some(Arc::clone(&kept.column));
        }
        if !goes_on || kept.column.end() != from {
            if goes_on {
                return None;
            }
            kept.column = Arc::new(Column {
                first,
                ..Default::default()
            });
        }
        let kept_column = Arc::make_mut(&mut kept.column);
        kept_column.values.append(&mut values);
        kept_column.index();
        Some(Arc::clone(&kept.column))
    }

    /// The sum of the start of these cells, and the row up to which it is one.
    pub(crate) fn sum_so_far(
        &mut self,
        (sheet, column): (u32, i32),
        (first, last): (i32, i32),
    ) -> (f64, i32, bool) {
        let columns = &mut self.evaluation.columns;
        if !columns.may_keep(sheet, column, first, last) {
            return (0.0, first - 1, false);
        }
        let sum = columns.sums.entry((sheet, first, column)).or_default();
        sum.uses += 1;
        match sum.last {
            Some((row, value)) if row <= last => (value, row, row < last),
            // A shorter one does not take the place of a longer one.
            Some(_) => (0.0, first - 1, false),
            None => (0.0, first - 1, sum.uses > 1),
        }
    }

    /// Keeps a sum, of which the cells from `from` on were added now.
    pub(crate) fn keep_sum(
        &mut self,
        (sheet, column): (u32, i32),
        (first, from, last): (i32, i32, i32),
        value: f64,
    ) {
        let is_settled = (from..=last).all(|row| {
            let cell = CellReferenceIndex { sheet, row, column };
            self.settled_value(cell).is_some()
        });
        if !is_settled || self.evaluation.restart.is_some() || self.evaluation.unwinding {
            return;
        }
        let sums = &mut self.evaluation.columns.sums;
        if let Some(sum) = sums.get_mut(&(sheet, first, column)) {
            sum.last = Some((last, value));
        }
    }
}
