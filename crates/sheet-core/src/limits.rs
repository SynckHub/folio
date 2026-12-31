//! What can be typed in cells: a check that people do not have to write themselves.
use sheet_format::{Area, DATE_FORMAT, Input};

use crate::{Book, Id, Result, column_in_formula};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitKind {
    Number,
    Whole,
    Date,
    /// How many letters a text has.
    Length,
}

/// Something between two values, with both of them. Each can be left out, and be a
/// number, a date or a cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limit {
    pub kind: LimitKind,
    pub from: String,
    pub to: String,
}

impl Limit {
    /// The check for some cells, as formulas call them.
    fn write(&self, cells: &str) -> Result<String> {
        let mut parts = Vec::new();
        match self.kind {
            LimitKind::Whole => parts.push(format!("{cells}=INT({cells})")),
            LimitKind::Number | LimitKind::Date => parts.push(format!("ISNUMBER({cells})")),
            LimitKind::Length => {}
        }
        for (sign, bound) in [(">=", &self.from), ("<=", &self.to)] {
            let bound = bound.trim();
            if bound.is_empty() {
                continue;
            }
            let bound = match Input::parse(bound) {
                Input::Number(number, _) if self.kind == LimitKind::Date => {
                    let date = Input::Number(number, Some(DATE_FORMAT.into())).write();
                    let parts: Vec<&str> = date.split('-').collect();
                    let parts = parts.iter().map(|part| part.trim_start_matches('0'));
                    format!("DATE({})", parts.collect::<Vec<_>>().join(","))
                }
                Input::Number(number, _) => number.to_string(),
                Input::Formula(formula) => formula,
                // The name of a cell, without its sign.
                Input::Text(text) if !text.contains(char::is_whitespace) => text,
                _ => return Err(format!("{bound} is not a number, a date or a cell")),
            };
            parts.push(match self.kind {
                LimitKind::Length => format!("LEN({cells}){sign}{bound}"),
                _ => format!("{cells}{sign}{bound}"),
            });
        }
        let check = match &parts[..] {
            [] => return Err("write from which value, or to which one".into()),
            [one] => one.clone(),
            parts => {
                // As a formula is written here: only what compares needs them.
                let parts = parts.iter().map(|part| match part.starts_with("ISNUMBER") {
                    true => part.clone(),
                    false => format!("({part})"),
                });
                parts.collect::<Vec<_>>().join("*")
            }
        };
        Ok(format!("IF({cells}=\"\",TRUE,{check})"))
    }

    /// The limit that a check is, if it is one of these cells. Those of Excel leave
    /// out what follows from the rest.
    fn read(check: &str, cells: &str) -> Option<Self> {
        let of_empty = format!("IF({cells}=\"\",TRUE,");
        let mut check = match check.strip_prefix(&of_empty) {
            Some(check) => check.strip_suffix(')')?,
            None => check,
        };
        let is_number = format!("ISNUMBER({cells})");
        let mut kind = None;
        if let Some(rest) = check.strip_prefix(&is_number) {
            kind = Some(LimitKind::Number);
            check = rest.trim_start_matches('*');
        }
        if let Some(rest) = check.strip_prefix('(') {
            check = rest.strip_suffix(')')?;
        }
        let whole = format!("{cells}=INT({cells})");
        let length = format!("LEN({cells})");
        let (mut from, mut to) = (String::new(), String::new());
        for part in check.split(")*(").filter(|part| !part.is_empty()) {
            if part == whole {
                kind = Some(LimitKind::Whole);
                continue;
            }
            let rest = match part.strip_prefix(&length) {
                Some(rest) => {
                    kind = Some(LimitKind::Length);
                    rest
                }
                None => part.strip_prefix(cells)?,
            };
            let (place, bound) = match rest.strip_prefix(">=") {
                Some(bound) => (&mut from, bound),
                None => (&mut to, rest.strip_prefix("<=")?),
            };
            let date = bound.strip_prefix("DATE(");
            *place = match date.and_then(|date| date.strip_suffix(')')) {
                Some(date) => {
                    kind = Some(LimitKind::Date);
                    let parts = date.split(',').map(|part| format!("{:0>2}", part.trim()));
                    parts.collect::<Vec<_>>().join("-")
                }
                None => bound.into(),
            };
        }
        Some(Self {
            kind: kind.unwrap_or(LimitKind::Number),
            from,
            to,
        })
    }
}

impl Book {
    /// How formulas call cells: in a table, each of its columns.
    fn limited(&self, id: Id, area: Area) -> Result<Vec<String>> {
        let section = self.section(id)?;
        let (rows, columns) = section.size();
        let mut cells = area
            .within(rows, columns)
            .ok_or("there are no such cells")?;
        if section.grid().is_some() {
            // The name over a column is not one of its values.
            let is_name = |column| matches!(self.value(id, 1, column), Input::Text(_));
            if (cells.row == 1 && cells.last_row > 1)
                && (cells.column..=cells.last_column).any(is_name)
            {
                cells.row = 2;
            }
            return Ok(vec![cells.to_string()]);
        }
        let there = section.columns().iter();
        let there = there.skip(cells.column as usize - 1);
        let there = there.take((cells.last_column - cells.column + 1) as usize);
        Ok(there
            .map(|column| column_in_formula(&column.name))
            .collect())
    }

    /// What can be typed in these cells, if it was said.
    pub fn limit(&self, id: Id, area: Area) -> Option<Limit> {
        let names = self.limited(id, area).ok()?;
        let checks = self.checks(id);
        let first = names.first()?;
        checks.iter().find_map(|check| Limit::read(check, first))
    }

    pub fn set_limit(&mut self, id: Id, area: Area, limit: Option<&Limit>) -> Result<()> {
        let mut checks = self.checks(id);
        for name in self.limited(id, area)? {
            checks.retain(|check| Limit::read(check, &name).is_none());
            if let Some(limit) = limit {
                checks.push(limit.write(&name)?);
            }
        }
        self.set_checks(id, &checks)
    }
}
