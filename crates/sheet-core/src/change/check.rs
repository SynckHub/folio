//! Whether two books hold the same.

use std::hash::{Hash, Hasher};

use ironcalc_base::types::{ArrayKind, Cell};
use sheet_format::{Emphasis, Look, ONLY_MARKS};

use super::{
    Content, List,
    apply::OfLines,
    make::only_marks,
    skeleton::{numbers, skeleton},
};
use crate::{
    book::{Book, stored_text},
    buttons::button_lines,
    doc::{Doc, Item, Kind, Section},
    formula::{Piece, pieces, unquote},
    words::{At, Words},
};

/// The same in every program and on every computer, unlike the one of the standard library.
struct Sum(u64);

impl Sum {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn of(what: impl Hash) -> u64 {
        let mut sum = Self::new();
        what.hash(&mut sum);
        sum.finish()
    }
}

impl Hasher for Sum {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn write_u32(&mut self, number: u32) {
        self.write(&number.to_le_bytes());
    }

    fn write_u64(&mut self, number: u64) {
        self.write(&number.to_le_bytes());
    }

    fn write_usize(&mut self, number: usize) {
        self.write_u64(number as u64);
    }

    fn finish(&self) -> u64 {
        // Sums of these are added, so every bit counts.
        let mixed = (self.0 ^ (self.0 >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93);
        mixed ^ (mixed >> 32)
    }
}

/// The sum of all that a book holds, in no order.
#[derive(Default)]
struct All {
    sum: u64,
    /// All of it in words, to find what differs.
    #[cfg(test)]
    said: Vec<String>,
}

impl All {
    fn add(&mut self, section: &str, what: impl Hash + std::fmt::Debug) {
        #[cfg(test)]
        self.said.push(format!("{section}: {what:?}"));
        self.sum = self.sum.wrapping_add(Sum::of((section, what)));
    }
}

/// Whether its number format came with the value is not said: some files cannot tell.
fn of_look(look: &Look) -> u64 {
    of_look_with(look, look.marks())
}

fn of_look_with(look: &Look, marks: Emphasis) -> u64 {
    let all = look
        .iter()
        .map(|(attribute, value)| Sum::of((attribute.name(), value)));
    let all = all.fold(0u64, u64::wrapping_add);
    Sum::of((all, marks.bits(), look.unknown()))
}

/// Without what makes no difference to what it says.
pub(super) fn of_formula(text: &str) -> u64 {
    let mut sum = Sum::new();
    let mut quoted = false;
    for c in text.chars() {
        quoted ^= c == '"';
        if quoted || !c.is_whitespace() {
            c.to_lowercase().collect::<String>().hash(&mut sum);
        }
    }
    sum.finish()
}

impl Book {
    /// A number that is the same for all books that hold the same, however they came to it. It
    /// is about what people wrote, not about results.
    pub fn check(&self) -> u64 {
        self.all().sum
    }

    #[cfg(test)]
    pub(super) fn said(&self) -> Vec<String> {
        let mut said = self.all().said;
        said.sort();
        said
    }

    fn all(&self) -> All {
        let doc = self.doc();
        let words = Words::new(doc);
        let numbers = numbers(&[doc]);
        let mut all = All::default();
        for (index, tab) in doc.tabs.iter().enumerate() {
            let text = skeleton(tab, &numbers);
            let names: Vec<&str> = tab.sections().map(|section| &*section.name).collect();
            all.add(
                "",
                (
                    index,
                    &tab.id,
                    &tab.name,
                    &tab.file,
                    tab.newline,
                    names,
                    text,
                ),
            );
            for thread in &tab.threads {
                let text = serde_json::to_string(&self.write_thread(thread));
                all.add("", (&tab.id, text.unwrap_or_default()));
            }
            for section in tab.sections() {
                self.sum_up(&mut all, doc, &words, section);
            }
        }
        all
    }

    /// A formula that reads a report says it by its hidden names only while the report has an
    /// answer, which a book without results does not know.
    fn check_formula(&self, doc: &Doc, words: &Words, formula: &str, at: At) -> u64 {
        let is_report = |section: Option<&Section>| {
            section.is_some_and(|section| matches!(section.kind, Kind::Report(_)))
        };
        let (At::Cell(own) | At::Item(own)) = at;
        let reads = is_report(doc.section(own))
            || pieces(formula).iter().any(|piece| match piece {
                Piece::Name(name) => {
                    let id = name.strip_prefix("_q").or(name.strip_prefix("_r"));
                    let id = id.and_then(|rest| rest.split('.').next()?.parse().ok());
                    is_report(id.and_then(|id| doc.section(id)))
                }
                Piece::Reference {
                    sheet: Some(of), ..
                }
                | Piece::NameOf(of, _)
                | Piece::Column {
                    table: Some(of), ..
                } => is_report(doc.named(&unquote(of))),
                _ => false,
            });
        match reads {
            true => 0,
            false => of_formula(&words.external(formula, at)),
        }
    }

    fn sum_up(&self, all: &mut All, doc: &Doc, words: &Words, section: &Section) {
        let id = section.id;
        let name = &*section.name;
        let of_item = |item: Item| self.check_formula(doc, words, &self.item(item), At::Item(id));
        all.add(name, ("unknown", &section.unknown));
        for (cell, answer) in section.open_answers() {
            let answer = serde_json::to_string(answer).unwrap_or_default();
            all.add(name, ("answer", cell, answer));
        }
        if let Some(found) = section.found() {
            for row in &found.rows {
                let row = serde_json::to_string(row).unwrap_or_default();
                all.add(name, ("found", row));
            }
            let search = serde_json::to_string(&found.search).unwrap_or_default();
            all.add(name, ("search", search));
        }
        for (list, entries) in self.entries(words, section) {
            for (index, (_, entry)) in entries.iter().enumerate() {
                // The file has the others in the order of their places.
                let has_order = matches!(list, List::Rules | List::ColumnRules | List::Things);
                let place = has_order.then_some(index);
                let formulas = entry.formulas.iter().map(|text| of_formula(text));
                let is_known = matches!(section.kind, Kind::Report(_));
                let formulas: Vec<u64> = formulas.filter(|_| !is_known).collect();
                let of = entry.of.map(|of| of.to_string());
                let look = of_look(&entry.look.look());

                all.add(
                    name,
                    (list as u8, place, name, of, formulas, &entry.words, look),
                );
            }
        }
        match &section.kind {
            Kind::Text(text) => {
                all.add(name, ("text", text));
                return;
            }
            Kind::Charts(_) => return,
            Kind::Buttons(columns) => {
                all.add(name, ("buttons", button_lines(columns)));
                return;
            }
            Kind::Grid(grid) => {
                for (area, choice) in self.painted_choices(grid) {
                    all.add(name, ("choice", area.to_string(), choice));
                }
                let freeze = grid.freeze;
                all.add(name, ("grid", grid.rows, grid.columns, freeze, grid.plain));
                all.add(name, ("print", grid.paper.write()));
            }
            Kind::Table(table) => {
                all.add(name, ("table", table.records, table.look.write()));
                all.add(name, ("sought", &table.question));
                for (index, column) in table.columns.iter().enumerate() {
                    let formula = column.formula.map(of_item);
                    let look = of_look(&column.look);
                    all.add(name, (index, &column.name, look, formula, &column.question));
                }
            }
            Kind::Report(report) => {
                let is_formula = report.formula.is_some();
                all.add(
                    name,
                    (
                        "report",
                        &report.sql,
                        &report.across,
                        report.totals,
                        &report.folded,
                        is_formula,
                    ),
                );
                for (name, look) in report.looks.iter().filter(|(_, look)| !look.is_empty()) {
                    all.add(name, (name.to_lowercase(), of_look(look)));
                }
                if let Some(note) = &report.note {
                    all.add(name, ("note", &note.question, &note.text));
                }
                return;
            }
        }

        let sheet = self.worksheet(id);
        let is_table = section.table().is_some();
        let styles = &self.model.workbook.styles;
        // What is after the end is not in the file.
        let (rows, columns) = section.size();
        let is_inside = |row: i32, column: i32| row <= rows as i32 && column <= columns as i32;
        for row in sheet.rows.iter().filter(|row| is_inside(row.r, 1)) {
            let look = self.row_look(styles, row);
            if !look.is_empty() {
                all.add(name, ("row", row.r, of_look(&look)));
            }
        }
        for col in &sheet.cols {
            let look = self.column_look(styles, col);
            if !look.is_empty() && !is_table {
                let look = of_look(&look);
                (col.min..=col.max.min(columns as i32))
                    .for_each(|column| all.add(name, ("column", column, look)));
            }
        }
        for cells in self.merges(id) {
            all.add(name, ("merge", cells.to_string()));
        }
        for (at, link) in sheet.links.iter().filter(|(at, _)| is_inside(at.0, at.1)) {
            all.add(name, ("link", at, crate::rules::link_text(link)));
        }

        let shown = self.shown_only(section);
        let lines = OfLines::new(sheet, section.size());
        let mut looks: std::collections::HashMap<i32, u64> = Default::default();
        let mut formulas: std::collections::HashMap<i32, u64> = Default::default();
        for (row, column, cell) in sheet.sheet_data.cells() {
            if !is_inside(row, column) {
                continue;
            }
            let (at, along) = (row as u32, column as u32);
            if is_table {
                let there = section.columns().get(along as usize - 1);
                if at == 1 || there.is_none_or(|column| column.is_calculated()) {
                    continue;
                }
            }
            let style = cell.get_style();
            let mut look_of = |style: i32| {
                *looks.entry(style).or_insert_with(|| {
                    let look = self.look_at(style);
                    of_look(&if is_table { only_marks(&look) } else { look })
                })
            };
            let look = look_of(style);
            let around = if is_table {
                0
            } else {
                lines.style(row, column)
            };
            let is_shown = shown.iter().any(|cells| cells.contains(at, along));
            let holds = match &*cell {
                _ if is_shown => 0,
                Cell::EmptyCell { .. } | Cell::SpillCell { .. } => 0,
                Cell::CellFormula { f, .. } | Cell::ArrayFormula { f, .. } => {
                    let formula = *formulas.entry(*f).or_insert_with(|| {
                        let text = stored_text(&sheet.shared_formulas[*f as usize]);
                        self.check_formula(doc, words, text, At::Cell(id))
                    });
                    let size = match &*cell {
                        Cell::ArrayFormula {
                            r,
                            kind: ArrayKind::Cse,
                            ..
                        } => Some(r),
                        _ => None,
                    };
                    Sum::of((formula, size))
                }
                cell => match Content::of(self.input_of(words, id, (at, along), cell)) {
                    Content::Number(number) => Sum::of(("number", number.to_bits())),
                    content => Sum::of(serde_json::to_string(&content).unwrap_or_default()),
                },
            };
            // What an empty cell of a table looks like is not in the file.
            let is_own = look != look_of(around) && (holds != 0 || !is_table);
            // It has no words that marks could be around, and so the file has them as its look.
            let look = match holds == 0 && is_own {
                true => {
                    let look = self.look_at(style);
                    of_look_with(&look, look.marks() & ONLY_MARKS)
                }
                false => look,
            };
            if holds != 0 || is_own {
                all.add(name, (row, column, holds, is_own.then_some(look)));
            }
        }
    }
}
