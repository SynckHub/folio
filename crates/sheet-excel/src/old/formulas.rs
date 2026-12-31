//! Formulas as an old workbook has them, in steps for a calculator, as people write them.

use std::fmt::Write as _;

use sheet_core::quote;
use sheet_format::column_name;

use super::records::Data;

include!("../../../../vendor/calamine/functions.rs");

/// The last row and column of a sheet, from 0.
pub const LAST: (u16, u16) = (0xFFFF, 0xFF);

/// Where formulas find what they are about.
#[derive(Default)]
pub struct Words {
    pub sheets: Vec<String>,
    pub names: Vec<String>,
    pub books: Vec<Other>,
    /// A book, and the first and the last of its sheets.
    pub places: Vec<(u16, i16, i16)>,
}

/// A book that formulas are about.
pub enum Other {
    This,
    /// Functions that came with Excel in a file of their own, or later.
    Functions(Vec<String>),
    Elsewhere,
}

impl Words {
    /// The formula of a cell, or what starts there. None if it is about another file, or if
    /// there is anything unknown in it. `extra` has the values of its lists.
    pub fn formula(&self, steps: &[u8], extra: &mut Data, cell: (u16, u16)) -> Option<String> {
        let mut steps = Data::of(steps);
        let mut stack: Vec<String> = Vec::new();
        while !steps.is_empty() {
            let step = steps.u8()?;
            // The class of what it gives does not matter for its text.
            let kind = match step {
                0x40.. => step & 0x1F | 0x20,
                _ => step,
            };
            let text = match kind {
                0x03..=0x11 => {
                    let sign = [
                        "+", "-", "*", "/", "^", "&", "<", "<=", "=", ">=", ">", "<>", " ", ",",
                        ":",
                    ][usize::from(kind) - 3];
                    let (last, first) = (stack.pop()?, stack.pop()?);
                    format!("{first}{sign}{last}")
                }
                0x12 => format!("+{}", stack.pop()?),
                0x13 => format!("-{}", stack.pop()?),
                0x14 => format!("{}%", stack.pop()?),
                0x15 => format!("({})", stack.pop()?),
                0x16 => String::new(),
                0x17 => written(&steps.short_text()?),
                0x19 => {
                    let about = steps.u8()?;
                    let count = steps.u16()?;
                    if about & 0x04 != 0 {
                        // Where each value of a CHOOSE starts.
                        steps.take(2 * (usize::from(count) + 1))?;
                    }
                    if about & 0x10 != 0 {
                        let sum = format!("SUM({})", stack.pop()?);
                        stack.push(sum);
                    }
                    continue;
                }
                0x1C => error(steps.u8()?)?.into(),
                0x1D => ["FALSE", "TRUE"][usize::from(steps.u8()? != 0)].into(),
                0x1E => steps.u16()?.to_string(),
                0x1F => number(steps.f64()?),
                0x20 => {
                    steps.take(7)?;
                    list(extra)?
                }
                0x21 => {
                    let function = usize::from(steps.u16()?);
                    let count = *FTAB_ARGC.get(function)?;
                    call(FTAB.get(function)?, count.into(), &mut stack)?
                }
                0x22 => {
                    let count = usize::from(steps.u8()? & 0x7F);
                    match usize::from(steps.u16()? & 0x7FFF) {
                        // One with a name of its own, which comes first.
                        0xFF => {
                            let first = stack.len().checked_sub(count)?;
                            let name = (first < stack.len()).then(|| stack.remove(first))?;
                            call(&name, count - 1, &mut stack)?
                        }
                        function => call(FTAB.get(function)?, count, &mut stack)?,
                    }
                }
                0x23 => {
                    let name = usize::try_from(steps.u32()?).ok()?.checked_sub(1)?;
                    self.names.get(name)?.clone()
                }
                0x24 => one(steps.u16()?, steps.u16()?),
                0x25 => area(&mut steps, None)?,
                // What a part of the formula is about, which comes after it anyway.
                0x26 => {
                    steps.take(6)?;
                    let areas = extra.u16()?;
                    extra.take(8 * usize::from(areas))?;
                    continue;
                }
                0x27 | 0x28 => {
                    steps.take(6)?;
                    continue;
                }
                0x29 => {
                    steps.take(2)?;
                    continue;
                }
                0x2A => {
                    steps.take(4)?;
                    "#REF!".into()
                }
                0x2B => {
                    steps.take(8)?;
                    "#REF!".into()
                }
                0x2C => {
                    let (row, column) = from(cell, steps.u16()?, steps.u16()?);
                    one(row, column)
                }
                0x2D => area(&mut steps, Some(cell))?,
                0x39 => {
                    let (place, name) = (steps.u16()?, usize::from(steps.u16()?));
                    steps.take(2)?;
                    let (book, sheet, _) = *self.places.get(usize::from(place))?;
                    let name = name.checked_sub(1)?;
                    match self.books.get(usize::from(book))? {
                        Other::Functions(names) => names.get(name)?.clone(),
                        Other::This => {
                            let name = self.names.get(name)?;
                            match usize::try_from(sheet) {
                                Ok(sheet) => format!("{}!{name}", quote(self.sheets.get(sheet)?)),
                                Err(_) => name.clone(),
                            }
                        }
                        Other::Elsewhere => return None,
                    }
                }
                0x3A => {
                    let sheet = self.sheet(steps.u16()?)?;
                    let cell = one(steps.u16()?, steps.u16()?);
                    sheet.map_or("#REF!".into(), |sheet| format!("{sheet}!{cell}"))
                }
                0x3B => {
                    let sheet = self.sheet(steps.u16()?)?;
                    let cells = area(&mut steps, None)?;
                    sheet.map_or("#REF!".into(), |sheet| format!("{sheet}!{cells}"))
                }
                0x3C => {
                    steps.take(6)?;
                    "#REF!".into()
                }
                0x3D => {
                    steps.take(10)?;
                    "#REF!".into()
                }
                _ => return None,
            };
            stack.push(text);
        }
        let text = stack.pop()?;
        stack.is_empty().then_some(text)
    }

    /// `Terms`, `'Jan:Mar'`, or nothing if it is not there any more. None if it is in another file.
    fn sheet(&self, place: u16) -> Option<Option<String>> {
        let (book, first, last) = *self.places.get(usize::from(place))?;
        if !matches!(self.books.get(usize::from(book))?, Other::This) {
            return None;
        }
        let name = |sheet: i16| self.sheets.get(usize::try_from(sheet).ok()?);
        Some(name(first).zip(name(last)).map(|(from, to)| {
            if first == last {
                return quote(from).to_string();
            }
            let both = format!("{from}:{to}");
            format!("'{}'", both.replace('\'', "''"))
        }))
    }
}

/// The name of a function that Excel had after this form of its files.
pub fn plain_name(name: &str) -> &str {
    let name = name.strip_prefix("_xlfn.").unwrap_or(name);
    name.strip_prefix("_xlws.").unwrap_or(name)
}

pub fn error(code: u8) -> Option<&'static str> {
    Some(match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2A => "#N/A",
        _ => return None,
    })
}

pub fn written(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn number(number: f64) -> String {
    match number.abs() {
        0. | 1e-9..1e15 => number.to_string(),
        _ => format!("{number:E}"),
    }
}

fn call(name: &str, count: usize, stack: &mut Vec<String>) -> Option<String> {
    let given = stack.split_off(stack.len().checked_sub(count)?);
    Some(format!("{}({})", plain_name(name), given.join(",")))
}

/// `{1,2;3,4}`
fn list(extra: &mut Data) -> Option<String> {
    let columns = usize::from(extra.u8()?) + 1;
    let rows = usize::from(extra.u16()?) + 1;
    let mut text = String::from("{");
    for index in 0..rows * columns {
        if index > 0 {
            text.push(if index % columns == 0 { ';' } else { ',' });
        }
        match extra.u8()? {
            0x01 => text += &number(extra.f64()?),
            0x02 => text += &written(&extra.text()?),
            kind => {
                let value = extra.take(8)?[0];
                match kind {
                    0x00 => text += "\"\"",
                    0x04 => text += ["FALSE", "TRUE"][usize::from(value != 0)],
                    0x10 => text += error(value)?,
                    _ => return None,
                }
            }
        }
    }
    text.push('}');
    Some(text)
}

const RELATIVE_COLUMN: u16 = 0x4000;
const RELATIVE_ROW: u16 = 0x8000;

/// A cell that is so many rows and columns from another.
fn from(cell: (u16, u16), row: u16, column: u16) -> (u16, u16) {
    let row = match column & RELATIVE_ROW {
        0 => row,
        _ => row.wrapping_add(cell.0),
    };
    let there = match column & RELATIVE_COLUMN {
        0 => column & LAST.1,
        _ => (column & LAST.1).wrapping_add(cell.1) & LAST.1,
    };
    (row, column & (RELATIVE_COLUMN | RELATIVE_ROW) | there)
}

fn column_of(field: u16) -> String {
    let sign = match field & RELATIVE_COLUMN {
        0 => "$",
        _ => "",
    };
    format!("{sign}{}", column_name(u32::from(field & LAST.1) + 1))
}

fn row_of(row: u16, field: u16) -> String {
    let sign = match field & RELATIVE_ROW {
        0 => "$",
        _ => "",
    };
    format!("{sign}{}", u32::from(row) + 1)
}

fn one(row: u16, field: u16) -> String {
    column_of(field) + &row_of(row, field)
}

fn area(steps: &mut Data, near: Option<(u16, u16)>) -> Option<String> {
    let mut rows = (steps.u16()?, steps.u16()?);
    let mut fields = (steps.u16()?, steps.u16()?);
    // A whole column is one wherever it is.
    let is_columns = rows == (0, LAST.0);
    let is_rows = (fields.0 & LAST.1, fields.1 & LAST.1) == (0, LAST.1);
    if let Some(cell) = near {
        (rows.0, fields.0) = from(cell, rows.0, fields.0);
        (rows.1, fields.1) = from(cell, rows.1, fields.1);
    }
    let mut text = String::new();
    _ = match (is_columns, is_rows) {
        (true, _) => write!(text, "{}:{}", column_of(fields.0), column_of(fields.1)),
        (_, true) => write!(
            text,
            "{}:{}",
            row_of(rows.0, fields.0),
            row_of(rows.1, fields.1)
        ),
        _ => write!(text, "{}:{}", one(rows.0, fields.0), one(rows.1, fields.1)),
    };
    Some(text)
}
