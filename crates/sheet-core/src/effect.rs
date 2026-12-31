//! What the last step changed, for who asked for it and does not see the
//! sheet.

use folio_format::NumberFormat;
use std::collections::HashMap;

use ironcalc_base::{snapshot::Snapshot, types::Cell};
use sheet_format::Input;

use crate::{
    book::{Book, Step},
    change::BookState,
    doc::{Id, Section},
    look::GENERAL,
    trace::Place,
    view::formatted,
};

/// A cell that shows something else now.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub place: Place,
    pub before: String,
    pub after: String,
    /// It is calculated, and not something that was typed.
    pub is_result: bool,
}

/// Where the lines of a section went: those before `first` stayed, and those
/// after moved by `by`.
#[derive(Clone, Copy, Default)]
struct Shift {
    first: i32,
    by: i32,
}

impl Shift {
    /// Where a line was. One that is new was nowhere.
    fn before(self, line: i32) -> Option<i32> {
        if line < self.first {
            Some(line)
        } else if self.by > 0 && line < self.first + self.by {
            None
        } else {
            Some(line - self.by)
        }
    }
}

pub(crate) fn sheet_of(snapshot: &Snapshot, id: Id) -> Option<u32> {
    (0..snapshot.sheet_count() as u32)
        .find(|sheet| snapshot.sheet(*sheet).is_some_and(|s| s.sheet_id == id))
}

/// Where lines were put in or taken away: the place that explains the most of
/// what is there now. Both sides count from 1.
fn where_put(
    was: usize,
    is: usize,
    old: impl Fn(usize) -> Vec<String>,
    now: impl Fn(usize) -> Vec<String>,
) -> usize {
    /// More lines than this between the first and the last difference are not
    /// all compared.
    const MOST: usize = 400;
    let shorter = was.min(is);
    let first = (1..=shorter).find(|index| old(*index) != now(*index));
    let first = first.unwrap_or(shorter + 1);
    let same_end = (0..=shorter - first.min(shorter))
        .take_while(|back| shorter > *back && old(was - back) == now(is - back))
        .count();
    let last = (shorter + 1).saturating_sub(same_end).max(first);
    if last - first > MOST {
        return first;
    }
    let by = is.abs_diff(was);
    let unlike = |a: Vec<String>, b: Vec<String>| a.iter().zip(&b).filter(|(a, b)| a != b).count();
    // The same number of a line before the place, and moved after it.
    let moved = |index: usize| match is > was {
        true => unlike(old(index), now(index + by)),
        false => unlike(old(index + by), now(index)),
    };
    let mut count: usize = (first..last).map(moved).sum();
    let mut best = (count, first);
    for index in first..last {
        count = count + unlike(old(index), now(index)) - moved(index);
        if count < best.0 {
            best = (count, index + 1);
        }
    }
    best.1
}

impl Book {
    /// The reports that have more or fewer records after the last step.
    pub fn answers_of_another_length(&self) -> Vec<(Id, u32, u32)> {
        let Some(before) = self.before_last() else {
            return Vec::new();
        };
        let reports = self.doc.sections().filter(|s| s.report().is_some());
        reports
            .filter_map(|section| {
                let was = before.doc.section(section.id)?.size().0;
                let is = section.size().0;
                (was != is).then_some((section.id, was - 1, is - 1))
            })
            .collect()
    }

    /// The cells that show something else after the last step. A report with
    /// another number of records has none.
    pub fn effects(&self) -> Vec<Effect> {
        self.before_last()
            .map_or(Vec::new(), |before| self.effects_from(before))
    }

    /// The same since a state of the book.
    pub fn effects_since(&self, state: &BookState) -> Vec<Effect> {
        self.effects_from(&state.0)
    }

    fn effects_from(&self, before: &Step) -> Vec<Effect> {
        let mut effects = Vec::new();
        for section in self.doc.sections() {
            // An answer of another length has other records everywhere.
            let is_report = section.report().is_some();
            let was = before.doc.section(section.id).map_or(0, |s| s.size().0);
            if is_report && was != section.size().0 {
                continue;
            }
            self.changed_cells(before, section, |row, column, old, now| {
                let old = self.text_before(&before.snapshot, old);
                self.add_effect((section.id, row, column), old, now, &mut effects);
            });
        }
        effects
    }

    /// Whether a section had nothing in it before the last step.
    pub fn was_empty(&self, id: Id) -> bool {
        let before = self.before_last().map(|step| &step.snapshot);
        let cells = before.and_then(|before| before.cells(sheet_of(before, id)?));
        cells.is_none_or(|cells| {
            cells
                .cells()
                .all(|(_, _, cell)| !cell.has_formula() && self.value_of(&cell) == Input::Empty)
        })
    }

    /// The cells that the last step wrote something in, a value or a formula,
    /// whatever they show.
    pub fn just_written(&self) -> Vec<Place> {
        let Some(before) = self.before_last() else {
            return Vec::new();
        };
        // A formula is spelled in another way when lines were put in somewhere.
        let same_sizes = self.doc.sections().all(|section| {
            let was = before.doc.section(section.id);
            was.is_none_or(|was| was.size() == section.size())
        });
        let mut written = Vec::new();
        for section in self.doc.sections().filter(|s| s.report().is_none()) {
            let id = section.id;
            let old_formulas = sheet_of(&before.snapshot, id)
                .and_then(|sheet| before.snapshot.formulas(sheet))
                .unwrap_or_default();
            let new_formulas = &self.worksheet(id).shared_formulas;
            self.changed_cells(before, section, |row, column, old, now| {
                let formula = |cell: Option<&Cell>| cell.and_then(Cell::get_formula);
                let is_new = match (formula(old), formula(now)) {
                    (Some(old), Some(now)) => {
                        same_sizes
                            && old_formulas.get(old as usize) != new_formulas.get(now as usize)
                    }
                    (None, None) => {
                        let value = |cell: Option<&Cell>| match cell {
                            None | Some(Cell::SpillCell { .. }) => Input::Empty,
                            Some(cell) => self.value_of(cell),
                        };
                        value(old) != value(now)
                    }
                    _ => true,
                };
                if is_new {
                    written.push((id, row as u32, column as u32));
                }
            });
        }
        written
    }

    /// Goes over the cells of a section that are not as they were. Each comes
    /// with what it was, also when lines were put in or taken away.
    fn changed_cells(
        &self,
        step: &Step,
        section: &Section,
        mut visit: impl FnMut(i32, i32, Option<&Cell>, Option<&Cell>),
    ) {
        let id = section.id;
        let (rows, columns) = section.size();
        let old = sheet_of(&step.snapshot, id).and_then(|sheet| step.snapshot.cells(sheet));
        let was = step.doc.section(id).map_or((0, 0), Section::size);
        let now = &self.worksheet(id).sheet_data;
        // The checks of a table are beside it, and not to be seen.
        if was == (rows, columns)
            && let Some(old) = old
        {
            for (row, column, a, b) in old.differences(now) {
                if row as u32 <= rows && column as u32 <= columns {
                    visit(row, column, a.as_deref(), b.as_deref());
                }
            }
            return;
        }
        let mut shifts = [Shift::default(); 2];
        if let Some(old) = old {
            let typed = |cell: Option<&Cell>| match cell {
                None | Some(Cell::SpillCell { .. }) => String::new(),
                Some(cell) if cell.has_formula() => "=".into(),
                Some(cell) => self.value_of(cell).write(),
            };
            let line = |data: &ironcalc_base::types::SheetData, index: usize, by_row: bool| {
                let count = if by_row {
                    columns.max(was.1)
                } else {
                    rows.max(was.0).min(200)
                };
                (1..=count as i32)
                    .map(|other| {
                        let (row, column) = if by_row {
                            (index as i32, other)
                        } else {
                            (other, index as i32)
                        };
                        typed(data.cell(row, column).as_deref())
                    })
                    .collect::<Vec<_>>()
            };
            for (shift, by_row, was, is) in [(0, true, was.0, rows), (1, false, was.1, columns)] {
                if was != is {
                    shifts[shift] = Shift {
                        first: where_put(
                            was as usize,
                            is as usize,
                            |index| line(old, index, by_row),
                            |index| line(now, index, by_row),
                        ) as i32,
                        by: is as i32 - was as i32,
                    };
                }
            }
        }
        for (row, column, cell) in now.cells() {
            if row as u32 > rows || column as u32 > columns {
                continue;
            }
            let there = shifts[0].before(row).zip(shifts[1].before(column));
            let before = there.and_then(|(row, column)| old.and_then(|old| old.cell(row, column)));
            visit(row, column, before.as_deref(), Some(&cell));
        }
    }

    fn add_effect(
        &self,
        (id, row, column): (Id, i32, i32),
        before: String,
        after: Option<&Cell>,
        effects: &mut Vec<Effect>,
    ) {
        let after_text = after.map_or_else(String::new, |cell| {
            self.show_cell(cell, NumberFormat::ENGLISH).text
        });
        if before != after_text {
            let is_report = self
                .doc
                .section(id)
                .is_some_and(|section| section.report().is_some());
            effects.push(Effect {
                place: (id, row as u32, column as u32),
                before,
                after: after_text,
                is_result: is_report
                    || after.is_some_and(|cell| {
                        cell.has_formula() || matches!(cell, Cell::SpillCell { .. })
                    }),
            });
        }
    }

    fn text_before(&self, snapshot: &Snapshot, cell: Option<&Cell>) -> String {
        let Some(cell) = cell else {
            return String::new();
        };
        let style = snapshot.styles().get_style(cell.get_style()).ok();
        let format = style.map_or(GENERAL.into(), |style| style.num_fmt);
        match self.value_of(cell) {
            Input::Empty => String::new(),
            value => formatted(&value, &format, NumberFormat::ENGLISH).text,
        }
    }

    /// How often each trouble was there, to know which are new.
    pub fn troubles(&self) -> HashMap<(String, String), usize> {
        let mut count = HashMap::new();
        for finding in self.findings() {
            *count.entry((finding.name, finding.message)).or_default() += 1;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use sheet_format::TabFile;

    use crate::Book;

    fn after(text: &str, new: &str) -> Vec<(u32, u32)> {
        let tab = TabFile {
            file: "Sheet.fsheet".into(),
            name: "Sheet".into(),
            text: text.into(),
            ..Default::default()
        };
        let mut book = Book::open(&[tab]);
        book.set_tab_text(0, new).unwrap();
        let written = book.just_written();
        written
            .into_iter()
            .map(|(_, row, column)| (row, column))
            .collect()
    }

    #[test]
    fn what_was_written_is_known_next_to_a_new_row() {
        let old =
            "::: grid A\n\n| a | 1 | =B1*2\n| b | 2 | 7\n| t | =SUM(B1:B2) | =SUM(C1:C2)\n:::\n";
        let new = "::: grid A\n\n| a | 1 | =B1*2\n| b | 2 | =B2*2\n| c | 3 | =B3*2\n| t | =SUM(B1:B3) | =SUM(C1:C3)\n:::\n";
        assert_eq!(after(old, new), [(2, 3), (3, 1), (3, 2), (3, 3)]);
        assert_eq!(after(new, old), [(2, 3)]);
    }

    #[test]
    fn another_formula_is_written_and_its_results_are_not() {
        let old = "::: grid A\n\n| 1 | =A1*2 | =B1+1\n:::\n";
        let new = "::: grid A\n\n| 1 | =A1*3 | =B1+1\n:::\n";
        assert_eq!(after(old, new), [(1, 2)]);
        assert_eq!(after(old, &old.replace("| 1 ", "| 5 ")), [(1, 1)]);
    }
}
