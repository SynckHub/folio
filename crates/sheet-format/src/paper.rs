//! How the cells of a grid go on paper: `print A1:F40 {fit=width break="13 F" letters}`.

use std::collections::BTreeSet;

use crate::{
    area::{Area, Cells, MAX_COLUMNS, MAX_ROWS, column_name, column_number},
    look::{Attribute, Look, why_unknown},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paper {
    /// Only these are printed.
    pub area: Option<Area>,
    pub fit: Option<Fit>,
    /// Whether the page lies on its long side. If nobody says so, the program chooses.
    pub is_landscape: Option<bool>,
    /// Each of them starts a page.
    pub rows: BTreeSet<u32>,
    pub columns: BTreeSet<u32>,
    /// With the letters of the columns and the numbers of the rows.
    pub letters: bool,
}

/// What gets as small as one page needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// All the columns.
    Width,
    /// All the cells.
    Page,
}

impl Paper {
    fn attributes(attribute: Attribute) -> bool {
        use Attribute::*;
        matches!(attribute, Fit | Paper | Break | Letters)
    }

    /// What `write` gives.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (area, look) = text.split_at(text.find('{').unwrap_or(text.len()));
        let look = Look::parse(if look.is_empty() { "{}" } else { look }, Self::attributes)?;
        if let Some(word) = look.unknown().first() {
            return Err(why_unknown(word));
        }
        let area = match area.trim() {
            "" => None,
            area => Some(
                Area::parse(area)
                    .ok_or_else(|| format!("`{area}` is not a range to print, such as `A1:F40`"))?,
            ),
        };
        Ok(Self::read(area, &look))
    }

    fn read(area: Option<Area>, look: &Look) -> Self {
        let breaks = || {
            let breaks = look.get(Attribute::Break).into_iter();
            breaks.flat_map(str::split_whitespace).filter_map(line)
        };
        Self {
            area,
            fit: match look.get(Attribute::Fit) {
                Some("width") => Some(Fit::Width),
                Some("page") => Some(Fit::Page),
                _ => None,
            },
            is_landscape: match look.get(Attribute::Paper) {
                Some("landscape") => Some(true),
                Some("portrait") => Some(false),
                _ => None,
            },
            rows: breaks()
                .filter_map(|(is_row, line)| is_row.then_some(line))
                .collect(),
            columns: breaks()
                .filter_map(|(is_row, line)| (!is_row).then_some(line))
                .collect(),
            letters: look.has(Attribute::Letters),
        }
    }

    /// The line that says it, after `print`. Empty if there is nothing to say.
    pub fn write(&self) -> String {
        let mut look = Look::default();
        if let Some(fit) = self.fit {
            let fit = match fit {
                Fit::Width => "width",
                Fit::Page => "page",
            };
            look.set(Attribute::Fit, fit);
        }
        if let Some(is_landscape) = self.is_landscape {
            let paper = if is_landscape {
                "landscape"
            } else {
                "portrait"
            };
            look.set(Attribute::Paper, paper);
        }
        let rows = self.rows.iter().map(u32::to_string);
        let columns = self.columns.iter().map(|column| column_name(*column));
        let breaks: Vec<_> = rows.chain(columns).collect();
        if !breaks.is_empty() {
            look.set(Attribute::Break, &breaks.join(" "));
        }
        if self.letters {
            look.set(Attribute::Letters, "yes");
        }
        let area = self.area.map(|area| area.to_string());
        let look = (look != Look::default()).then(|| look.write());
        let parts: Vec<_> = area.into_iter().chain(look).collect();
        parts.join(" ")
    }

    /// Its rows or its columns after others came or went. A line that went gives the one that
    /// has its place now, before the end of a range (`true`) or at its start. What leaves the
    /// sheet is gone.
    pub fn moved(&self, is_row: bool, to: impl Fn(u32, bool) -> Option<u32>) -> Self {
        let mut new = self.clone();
        let most = if is_row { MAX_ROWS } else { MAX_COLUMNS };
        let range = |first, last| {
            let (first, last) = (to(first, false)?, to(last, true)?.min(most));
            (first <= last).then_some((first, last))
        };
        new.area = match self.area {
            Some(Area::Rows { first, last }) if is_row => {
                range(first, last).map(|(first, last)| Area::Rows { first, last })
            }
            Some(Area::Columns { first, last }) if !is_row => {
                range(first, last).map(|(first, last)| Area::Columns { first, last })
            }
            Some(Area::Cells(cells)) if is_row => {
                range(cells.row, cells.last_row).map(|(row, last_row)| {
                    Area::Cells(Cells {
                        row,
                        last_row,
                        ..cells
                    })
                })
            }
            Some(Area::Cells(cells)) => {
                range(cells.column, cells.last_column).map(|(column, last_column)| {
                    Area::Cells(Cells {
                        column,
                        last_column,
                        ..cells
                    })
                })
            }
            area => area,
        };
        let lines = match is_row {
            true => &mut new.rows,
            false => &mut new.columns,
        };
        // Nothing is before the first one.
        let there = lines.iter().filter_map(|line| to(*line, false));
        *lines = there.filter(|line| (2..=most).contains(line)).collect();
        new
    }
}

/// `13` is a row, and `F` a column.
fn line(word: &str) -> Option<(bool, u32)> {
    match Area::parse(word)? {
        Area::Rows { first, .. } if !word.contains(':') => Some((true, first)),
        Area::Columns { .. } => Some((false, column_number(word)?)),
        _ => None,
    }
}

/// The lines that start a page, in their one spelling.
pub(crate) fn breaks(value: &str) -> Option<String> {
    let lines = value.split_whitespace().map(|word| {
        let word = word.to_uppercase();
        line(&word).filter(|(_, line)| *line > 1).map(|_| word)
    });
    let lines: Vec<_> = lines.collect::<Option<_>>()?;
    (!lines.is_empty()).then(|| lines.join(" "))
}
