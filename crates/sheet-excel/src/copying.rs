//! Formulas of cells that are copied for Excel. It takes them from a page as if the first copied
//! cell was `A1`, and moves every reference with the cells, also one with a `$`. So a formula goes
//! along where all that it reads was copied too, and the others are what they show.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
};

use ironcalc_base::{expressions::parser::static_analysis::is_only_right_as_array, types::Cell};
use sheet_core::{Book, Column, Id, Piece, Section, pieces, unquote};
use sheet_format::{Area, Cells};

use crate::{
    export::{Sheet, Words, names},
    pivots::Plan,
};

/// The formula of a cell for Excel.
#[derive(Clone, Debug, PartialEq)]
pub struct CopiedFormula {
    /// None where another one fills the cell.
    pub text: Option<String>,
    /// The cells that it fills, if it works with many values.
    pub fills: Option<Cells>,
}

/// The formulas that Excel can have, by their row and column in the copied cells from 1.
pub fn copied_formulas(book: &Book, id: Id, cells: Cells) -> HashMap<(u32, u32), CopiedFormula> {
    let mut copied = HashMap::new();
    let Ok(section) = book.section(id) else {
        return copied;
    };
    let sheets = book.doc().sections().map(|section| Sheet {
        id: section.id,
        name: section.name.clone(),
    });
    let sheets: Vec<Sheet> = sheets.collect();
    let names = names(book, &mut Vec::new());
    let plan = Plan::default();
    let words = Words {
        book,
        sheets: &sheets,
        names: &names,
        single: HashMap::new(),
        tables: HashMap::new(),
        plan: &plan,
    };
    let mut meanings = HashMap::new();
    for section in book.doc().sections() {
        for (name, formula) in book.names(section.id) {
            let mut names = names.iter();
            if let Some((.., new)) = names.find(|(of, own, _)| *of == section.id && *own == name) {
                let formula = words.excel(&formula, section, None, true);
                meanings.insert(new.to_lowercase(), formula);
            }
        }
    }
    let here = Here {
        section,
        cells,
        meanings,
    };
    let worksheets = &book.engine().workbook.worksheets;
    let sheet = worksheets.iter().position(|sheet| sheet.sheet_id == id);
    let loops: HashSet<(u32, u32)> = book.loops(id).into_iter().flat_map(Cells::iter).collect();
    for (row, column, formula) in book.formulas(id) {
        if !cells.contains(row, column) || loops.contains(&(row, column)) {
            continue;
        }
        let there = section.columns().get(column as usize - 1);
        let record = there.is_some_and(Column::is_calculated).then_some(row);
        let formula = words.excel(&formula, section, record, false);
        let Some(text) = here.moved(&formula, 0) else {
            continue;
        };
        let fills = book.filled(id, row, column);
        // A name of ours can be many cells, so the engine takes some for more than they are.
        let is_many = !fills.is_single() || has_range(&text);
        let is_many = is_many && sheet.is_some_and(|sheet| is_array(book, sheet, row, column));
        if is_many && cells.common(&fills) != Some(fills) {
            continue;
        }
        let (top, left) = (cells.row - 1, cells.column - 1);
        let fills = is_many.then(|| Cells {
            row: fills.row - top,
            column: fills.column - left,
            last_row: fills.last_row - top,
            last_column: fills.last_column - left,
        });
        for at in fills.into_iter().flat_map(Cells::iter) {
            copied.insert(at, CopiedFormula { text: None, fills });
        }
        let text = Some(text);
        copied.insert((row - top, column - left), CopiedFormula { text, fills });
    }
    copied
}

fn is_array(book: &Book, sheet: usize, row: u32, column: u32) -> bool {
    let model = book.engine();
    let data = &model.workbook.worksheets[sheet].sheet_data;
    match data.cell(row as i32, column as i32).as_deref() {
        Some(Cell::ArrayFormula { .. }) => true,
        Some(Cell::CellFormula { f, .. }) => {
            let formula = model.parsed_formulas[sheet].get(*f as usize);
            formula.is_some_and(|(formula, _)| is_only_right_as_array(formula))
        }
        _ => false,
    }
}

fn has_range(formula: &str) -> bool {
    let mut pieces = pieces(formula).into_iter();
    pieces.any(|piece| matches!(piece, Piece::Reference { cells, .. } if cells.contains(':')))
}

struct Here<'a> {
    section: &'a Section,
    cells: Cells,
    /// What each name stands for, in small letters.
    meanings: HashMap<String, String>,
}

impl Here<'_> {
    /// The formula with its references from the first copied cell. None if it needs anything
    /// that was not copied.
    fn moved(&self, formula: &str, depth: usize) -> Option<String> {
        let mut text = String::new();
        let mut was_reference = false;
        for piece in pieces(formula) {
            let is_after = std::mem::replace(&mut was_reference, false);
            match piece {
                Piece::Reference { sheet, cells } => {
                    let is_own = |sheet| unquote(sheet).eq_ignore_ascii_case(&self.section.name);
                    sheet.is_none_or(is_own).then_some(())?;
                    text += &self.reference(cells)?;
                    was_reference = true;
                }
                Piece::Name(name) => match self.meanings.get(&name.to_lowercase()) {
                    // A name can stand for others, but not for itself.
                    Some(meaning) => {
                        let meaning = (depth < 8).then(|| self.moved(meaning, depth + 1))??;
                        match pieces(&meaning).len() {
                            1 => text += &meaning,
                            _ => _ = write!(text, "({meaning})"),
                        }
                    }
                    None => text += name,
                },
                Piece::NameOf(..) | Piece::Column { .. } => return None,
                // `A1#` is all that a formula fills, which an older Excel does not read.
                Piece::Other(other) if is_after && other.starts_with('#') => return None,
                Piece::Other(_) | Piece::Function(_) => _ = write!(text, "{piece}"),
            }
        }
        Some(text)
    }

    /// `$B2:C5` from the first copied cell, if all of it that is in use was copied.
    fn reference(&self, text: &str) -> Option<String> {
        let (rows, columns) = self.section.size();
        let area = Area::parse(text)?;
        if let Some(read) = area.within(rows, columns) {
            (self.cells.common(&read) == Some(read)).then_some(())?;
        }
        let sides = text.split(':').map(|side| {
            let mut moved = String::new();
            let digits = side.find(|c: char| c.is_ascii_digit());
            let (letters, row) = side.split_at(digits.unwrap_or(side.len()));
            let (letters, is_fixed) = match letters.strip_suffix('$') {
                Some(letters) if !row.is_empty() => (letters, true),
                _ => (letters, false),
            };
            let column = letters.trim_start_matches('$');
            if !column.is_empty() {
                let column = sheet_format::column_number(column)?;
                let column = (column + 1).checked_sub(self.cells.column)?;
                let sign = if letters.starts_with('$') { "$" } else { "" };
                let column = (column > 0).then(|| sheet_format::column_name(column))?;
                _ = write!(moved, "{sign}{column}");
            }
            if !row.is_empty() {
                let row = (row.parse::<u32>().ok()? + 1).checked_sub(self.cells.row)?;
                let sign = if is_fixed { "$" } else { "" };
                (row > 0).then(|| _ = write!(moved, "{sign}{row}"))?;
            }
            Some(moved)
        });
        Some(sides.collect::<Option<Vec<_>>>()?.join(":"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_format::TabFile;

    #[test]
    fn a_formula_goes_along_with_all_that_it_reads() {
        let tab = |name: &str, text: &str| TabFile {
            name: name.into(),
            text: text.into(),
            ..TabFile::default()
        };
        let book = Book::open(&[
            tab(
                "Plan",
                "::: grid Plan {rows=9 columns=5}\nname Rate = C3\nname Twice = Rate*2\nname Far = A1\n\n\
                 | 7\n\
                 | | 1 | 2 | =$B2+C$2\n\
                 | | 3 | 4 | =SUM(B2:C3)\n\
                 | | 5 | 6 | =A1*2\n\
                 | | 7 | 8 | =Rate+Twice\n\
                 | | 9 | 1 | =Far+1\n\
                 | | 1 | 1 | =Plan!B7&\"B2\"\n\
                 | | 1 | 1 | =Other!A1\n\
                 | | 1 | 1 | =SUM((B2:B3>1)*B2:B3)\n:::\n",
            ),
            tab("Other", "::: grid Other {rows=1 columns=1}\n| 1\n:::\n"),
            tab(
                "Fills",
                "::: grid Fills {rows=3 columns=2}\n| 1 | =A1:A3*2\n| 2 |\n| 3 |\n:::\n",
            ),
            tab(
                "Sales",
                "::: table Sales\nPrice {number}\nCount {number}\nTotal = Price*Count\n\n\
                 | 2 | 3\n| 4 | 5\n:::\n",
            ),
        ]);
        let copied = |section: &str, cells: &str| {
            let id = book.doc().named(section).unwrap().id;
            let all = copied_formulas(&book, id, Cells::parse(cells).unwrap());
            let all = all.iter().map(|((row, column), formula)| {
                let place = Cells::cell(*row, *column);
                let text = formula.text.as_deref().unwrap_or("-");
                let fills = formula.fills.map(|fills| format!(" [{fills}]"));
                format!("{place} {text}{}", fills.unwrap_or_default())
            });
            let mut all: Vec<String> = all.collect();
            all.sort();
            all
        };
        assert_eq!(
            copied("Plan", "B2:D9"),
            [
                "C1 $A1+B$1",
                "C2 SUM(A1:B2)",
                "C4 $B$2+($B$2*2)",
                "C6 A6&\"B2\"",
                "C8 SUM((A1:A2>1)*A1:A2) [C8]",
            ]
        );
        assert_eq!(copied("Plan", "D2:D9"), [""; 0]);
        assert_eq!(
            copied("Fills", "A1:B3"),
            ["B1 A1:A3*2 [B1:B3]", "B2 - [B1:B3]", "B3 - [B1:B3]"]
        );
        assert_eq!(copied("Fills", "A1:B2"), [""; 0]);
        assert_eq!(copied("Sales", "A2:C3"), ["C1 $A1*$B1", "C2 $A2*$B2"]);
    }
}
