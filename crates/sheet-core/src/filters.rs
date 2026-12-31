//! Filters: the conditions that hide the rows in which they are true, by the column that each is
//! about.
use std::collections::BTreeSet;

use sheet_format::{Area, Attribute, Cells, Input, Look, column_name, date_of};

use crate::{
    asks::{Among, Ask, leaves_out, values_left_out},
    book::{Book, Result},
    doc::Id,
    formula::{Piece, pieces, quote},
    rules::{Conditional, Of},
    words::{column_in_formula, in_brackets},
};

/// What a column must have for its row to be seen.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    /// One of these values, or none of them, as formulas have them.
    Values { values: Vec<String>, is_out: bool },
    /// That the answer is yes.
    Ask(Ask, [String; 2]),
    /// Something else, for which the row is hidden.
    Formula(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Filtered {
    pub column: u32,
    /// The rows that it can hide.
    pub cells: Cells,
    pub filter: Filter,
    /// Its place among the conditions of the section.
    at: usize,
}

/// A number as a formula has it: a day by its date.
pub fn number_in_formula(number: f64, format: Option<&str>) -> String {
    let is_day = number.fract() == 0. && format.is_some_and(|format| format.contains('y'));
    match date_of(number as i64).filter(|_| is_day) {
        Some((year, month, day)) => format!("DATE({year},{month},{day})"),
        None => number.to_string(),
    }
}

impl Among {
    /// Those of a column of a grid.
    pub fn in_cells(column: u32, cells: Cells) -> Self {
        let name = column_name(column);
        let (row, last) = (cells.row, cells.last_row);
        Self {
            cell: format!("${name}{row}"),
            all: vec![format!("${name}${row}:${name}${last}")],
        }
    }

    /// Those of a column of a table.
    pub fn in_table(table: &str, column: &str) -> Self {
        Self {
            cell: column_in_formula(column),
            all: vec![format!("{}[{}]", quote(table), in_brackets(column))],
        }
    }
}

impl Filter {
    /// What hides a row.
    pub fn formula(&self, among: &Among) -> String {
        match self {
            Self::Values { values, is_out } => leaves_out(&among.cell, values, *is_out),
            Self::Ask(ask, [a, b]) => format!("NOT({})", ask.formula(among, [a, b])),
            Self::Formula(formula) => formula.clone(),
        }
    }

    fn read(formula: &str, among: &Among) -> Self {
        if let Some((values, is_out)) = values_left_out(formula, &among.cell) {
            return Self::Values { values, is_out };
        }
        let asked = formula
            .strip_prefix("NOT(")
            .and_then(|f| f.strip_suffix(')'));
        match asked.and_then(|asked| Ask::read(asked, among)) {
            Some((ask, values)) => Self::Ask(ask, values),
            None => Self::Formula(formula.into()),
        }
    }
}

impl Conditional {
    /// Whether it only hides rows.
    pub fn is_filter(&self) -> bool {
        self.when.is_some()
            && self.look.iter().eq([(Attribute::Hidden, "yes")])
            && self.look.unknown().is_empty()
    }
}

impl Book {
    /// What a condition of these cells calls the values of a column.
    pub fn among(&self, id: Id, column: u32, cells: Cells) -> Option<Among> {
        let section = self.doc().section(id)?;
        if section.grid().is_some() {
            return Some(Among::in_cells(column, cells));
        }
        let name = &section.columns().get(column as usize - 1)?.name;
        Some(Among::in_table(&section.name, name))
    }

    /// The filters of a section, each of the one column that it is about.
    pub fn filters(&self, id: Id) -> Vec<Filtered> {
        let conditionals = self.conditionals(id).into_iter().enumerate();
        let filters = conditionals.filter(|(_, conditional)| conditional.is_filter());
        let filters = filters.filter_map(|(at, conditional)| {
            let when = conditional.when?;
            let section = self.doc().section(id)?;
            let (rows, columns) = section.size();
            let cells = match conditional.of {
                Of::Cells(area) => area.within(rows, columns)?,
                Of::Column(_) | Of::Record => Cells {
                    row: 2,
                    column: 1,
                    last_row: rows.max(2),
                    last_column: columns,
                },
            };
            let is_grid = section.grid().is_some();
            let pieces = pieces(&when).into_iter();
            let about: BTreeSet<u32> = pieces
                .filter_map(|piece| match piece {
                    Piece::Reference {
                        sheet: None,
                        cells: there,
                    } if is_grid => {
                        // One with a fixed row is not of the record.
                        let is_fixed = there.trim_start_matches('$').contains('$');
                        match Area::parse(&there.replace('$', ""))? {
                            Area::Cells(there) if !is_fixed && there.row == cells.row => {
                                Some(there.column)
                            }
                            _ => None,
                        }
                    }
                    Piece::Name(name)
                    | Piece::Column {
                        table: None,
                        inside: name,
                    } => {
                        let mut names = section.columns().iter();
                        let name = name.replace("''", "'").to_lowercase();
                        let is_same = |own: &str| own.to_lowercase() == name;
                        Some(names.position(|column| is_same(&column.name))? as u32 + 1)
                    }
                    _ => None,
                })
                .collect();
            let mut about = about.into_iter();
            let (Some(column), None) = (about.next(), about.next()) else {
                return None;
            };
            let filter = Filter::read(&when, &self.among(id, column, cells)?);
            Some(Filtered {
                column,
                cells,
                filter,
                at,
            })
        });
        filters.collect()
    }

    /// The rows that a filter of the column of this cell is about: those of the others that are
    /// there, or the ones under the first of the cells around it.
    pub fn rows_to_filter(&self, id: Id, row: u32, column: u32) -> Result<Cells> {
        let mut cells = self.region(id, row, column);
        let filters = self.filters(id);
        let there = filters.iter().find(|filtered| {
            let (first, last) = (filtered.cells.row - 1, filtered.cells.last_row + 1);
            (first..=last).contains(&row) && filtered.cells.contains(filtered.cells.row, column)
        });
        cells.row = match there {
            Some(there) => there.cells.row,
            None => cells.row + 1,
        };
        if cells.last_row < cells.row {
            return Err("there are no rows under the names of the columns".into());
        }
        Ok(cells)
    }

    /// Hides the rows of these cells that a column does not let through, or no row by that column.
    pub fn set_filter(
        &mut self,
        id: Id,
        column: u32,
        cells: Cells,
        filter: Option<&Filter>,
    ) -> Result<()> {
        let mut all = self.conditionals(id);
        let mut own = self.filters(id);
        own.retain(|there| there.column == column && there.cells.intersects(&cells));
        let first = own.first().map(|own| own.at);
        let new = filter.map(|filter| {
            let among = self
                .among(id, column, cells)
                .ok_or("there is no such column")?;
            let mut look = Look::default();
            look.set(Attribute::Hidden, "yes");
            Ok::<_, String>(Conditional {
                of: match self.section(id)?.grid() {
                    Some(_) => Of::Cells(Area::Cells(cells)),
                    None => Of::Record,
                },
                look,
                when: Some(filter.formula(&among)),
            })
        });
        let mut new = new.transpose()?;
        let mut at = 0;
        all.retain_mut(|conditional| {
            let is_own = own.iter().any(|own| own.at == at);
            let is_first = first == Some(at);
            at += 1;
            match new.take_if(|_| is_first) {
                Some(new) => {
                    *conditional = new;
                    true
                }
                None => !is_own,
            }
        });
        all.extend(new);
        self.set_conditionals(id, &all)
    }

    /// Shows all the rows that filters hide.
    pub fn clear_filters(&mut self, id: Id) -> Result<()> {
        let mut all = self.conditionals(id);
        let count = all.len();
        all.retain(|conditional| !conditional.is_filter());
        match all.len() == count {
            true => Ok(()),
            false => self.set_conditionals(id, &all),
        }
    }

    /// A value as a formula has it. An error has none, as nothing is equal to it.
    pub fn in_formula(&self, id: Id, row: u32, column: u32) -> Option<String> {
        Some(match self.value(id, row, column) {
            Input::Empty => "\"\"".into(),
            Input::Text(text) => format!("\"{}\"", text.replace('"', "\"\"")),
            Input::Marked(marked) => format!("\"{}\"", marked.text().replace('"', "\"\"")),
            Input::Boolean(is_on) => if is_on { "TRUE" } else { "FALSE" }.into(),
            Input::Number(number, _) => {
                let format = self.format_of(&self.look(id, row, column));
                number_in_formula(number, format.as_deref())
            }
            Input::Error(_) | Input::Formula(_) => return None,
        })
    }
}
