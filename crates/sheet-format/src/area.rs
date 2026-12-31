use std::fmt;

/// The most rows and columns a section can have, as in Excel.
pub const MAX_ROWS: u32 = 1_048_576;
pub const MAX_COLUMNS: u32 = 16_384;

/// Cells, whole columns or whole rows. Rows and columns count from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Area {
    Columns { first: u32, last: u32 },
    Rows { first: u32, last: u32 },
    Cells(Cells),
}

/// A rectangle of cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Cells {
    pub row: u32,
    pub column: u32,
    pub last_row: u32,
    pub last_column: u32,
}

impl Cells {
    pub fn cell(row: u32, column: u32) -> Self {
        Self {
            row,
            column,
            last_row: row,
            last_column: column,
        }
    }

    pub fn contains(&self, row: u32, column: u32) -> bool {
        (self.row..=self.last_row).contains(&row)
            && (self.column..=self.last_column).contains(&column)
    }

    pub fn intersects(&self, other: &Cells) -> bool {
        self.row <= other.last_row
            && other.row <= self.last_row
            && self.column <= other.last_column
            && other.column <= self.last_column
    }

    /// The cells that both have.
    pub fn common(&self, other: &Cells) -> Option<Cells> {
        self.intersects(other).then(|| Cells {
            row: self.row.max(other.row),
            column: self.column.max(other.column),
            last_row: self.last_row.min(other.last_row),
            last_column: self.last_column.min(other.last_column),
        })
    }

    /// Whether all of the other ones are among them.
    pub fn holds(&self, other: &Cells) -> bool {
        self.common(other) == Some(*other)
    }

    pub fn rows(&self) -> u32 {
        self.last_row - self.row + 1
    }

    pub fn columns(&self) -> u32 {
        self.last_column - self.column + 1
    }

    /// As many cells from another first one on.
    pub fn moved_to(self, row: u32, column: u32) -> Self {
        Self {
            row,
            column,
            last_row: row + self.last_row - self.row,
            last_column: column + self.last_column - self.column,
        }
    }

    /// Its first and last row, or its first and last column.
    pub fn lines(&self, rows: bool) -> (u32, u32) {
        match rows {
            true => (self.row, self.last_row),
            false => (self.column, self.last_column),
        }
    }

    /// The same columns in other rows, or the same rows in other columns.
    pub fn with_lines(self, rows: bool, first: u32, last: u32) -> Self {
        match rows {
            true => Self {
                row: first,
                last_row: last,
                ..self
            },
            false => Self {
                column: first,
                last_column: last,
                ..self
            },
        }
    }

    pub fn is_single(&self) -> bool {
        self.row == self.last_row && self.column == self.last_column
    }

    pub fn iter(self) -> impl Iterator<Item = (u32, u32)> {
        (self.row..=self.last_row)
            .flat_map(move |row| (self.column..=self.last_column).map(move |c| (row, c)))
    }

    /// How many cells there are.
    pub fn count(self) -> u64 {
        u64::from(self.rows()) * u64::from(self.columns())
    }

    /// `B2`, `B2:C5`. `$` signs are ignored.
    pub fn parse(text: &str) -> Option<Self> {
        match Area::parse(text)? {
            Area::Cells(cells) => Some(cells),
            _ => None,
        }
    }
}

impl Area {
    /// `A`, `A:C`, `3`, `1:3`, `B2` or `B2:C5`, in any case and with `$` signs
    /// or without.
    pub fn parse(text: &str) -> Option<Self> {
        let (first, last) = text.split_once(':').unwrap_or((text, text));
        let (first, last) = (corner(first)?, corner(last)?);
        let order = |a: u32, b: u32| (a.min(b), a.max(b));
        match (first, last) {
            ((Some(a), Some(b)), (Some(c), Some(d))) => {
                let ((column, last_column), (row, last_row)) = (order(a, c), order(b, d));
                Some(Area::Cells(Cells {
                    row,
                    column,
                    last_row,
                    last_column,
                }))
            }
            ((Some(a), None), (Some(b), None)) => {
                let (first, last) = order(a, b);
                Some(Area::Columns { first, last })
            }
            ((None, Some(a)), (None, Some(b))) => {
                let (first, last) = order(a, b);
                Some(Area::Rows { first, last })
            }
            _ => None,
        }
    }

    /// The cells of it that a grid of this size has.
    pub fn within(self, rows: u32, columns: u32) -> Option<Cells> {
        let cells = match self {
            Area::Columns { first, last } => Cells {
                row: 1,
                column: first,
                last_row: rows,
                last_column: last,
            },
            Area::Rows { first, last } => Cells {
                row: first,
                column: 1,
                last_row: last,
                last_column: columns,
            },
            Area::Cells(cells) => cells,
        };
        (cells.row <= rows && cells.column <= columns).then(|| Cells {
            last_row: cells.last_row.min(rows),
            last_column: cells.last_column.min(columns),
            ..cells
        })
    }
}

fn corner(text: &str) -> Option<(Option<u32>, Option<u32>)> {
    let text = text.strip_prefix('$').unwrap_or(text);
    let letters = text.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (letters, digits) = text.split_at(letters);
    let column = match letters {
        "" => None,
        letters => Some(column_number(letters)?),
    };
    let digits = match digits.strip_prefix('$') {
        Some(digits) if column.is_some() && !digits.is_empty() => digits,
        _ => digits,
    };
    let row = match digits {
        "" => None,
        digits if digits.bytes().all(|b| b.is_ascii_digit()) => {
            Some(digits.parse().ok().filter(|n| (1..=MAX_ROWS).contains(n))?)
        }
        _ => return None,
    };
    (column.is_some() || row.is_some()).then_some((column, row))
}

/// 1 for `A`, 27 for `AA`.
pub fn column_number(letters: &str) -> Option<u32> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let number = letters.bytes().try_fold(0, |number, byte| {
        byte.is_ascii_alphabetic()
            .then(|| number * 26 + u32::from(byte.to_ascii_uppercase() - b'A') + 1)
    })?;
    (number <= MAX_COLUMNS).then_some(number)
}

pub fn column_name(mut number: u32) -> String {
    let mut name = Vec::new();
    while number > 0 {
        number -= 1;
        name.push(b'A' + (number % 26) as u8);
        number /= 26;
    }
    name.reverse();
    String::from_utf8(name).expect("letters")
}

pub fn cell_name(row: u32, column: u32) -> String {
    format!("{}{row}", column_name(column))
}

impl fmt::Display for Cells {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&cell_name(self.row, self.column))?;
        if !self.is_single() {
            write!(f, ":{}", cell_name(self.last_row, self.last_column))?;
        }
        Ok(())
    }
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Area::Cells(cells) => cells.fmt(f),
            Area::Rows { first, last } => write!(f, "{first}:{last}"),
            Area::Columns { first, last } if first == last => f.write_str(&column_name(first)),
            Area::Columns { first, last } => {
                write!(f, "{}:{}", column_name(first), column_name(last))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_are_read_and_written() {
        for (text, written) in [
            ("a", "A"),
            ("C:A", "A:C"),
            ("3", "3:3"),
            ("1:3", "1:3"),
            ("b2", "B2"),
            ("$C$5:B2", "B2:C5"),
            ("XFD1048576", "XFD1048576"),
        ] {
            assert_eq!(Area::parse(text).unwrap().to_string(), written);
        }
        for wrong in [
            "", "$", "A:", "A:2", "XFE1", "A0", "A1048577", "check", "A1:B", "1A", "A1$",
        ] {
            assert_eq!(Area::parse(wrong), None, "{wrong}");
        }
        for number in [1, 26, 27, 52, 702, 703, MAX_COLUMNS] {
            assert_eq!(column_number(&column_name(number)), Some(number));
        }
    }
}
