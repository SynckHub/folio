//! Buttons that filter the reports of a sheet: `Payments[Status] = "Open", "Late"`.

use crate::{look::Look, section::start_of, value::Input};

/// The values of some columns, to choose the records that the reports of the sheet read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Buttons {
    pub name: String,
    pub columns: Vec<ButtonColumn>,
    pub unknown: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ButtonColumn {
    /// The table, the report or the grid.
    pub from: String,
    pub column: String,
    pub part: DayPart,
    /// Those that are chosen: texts, numbers and nothing for an empty cell. Without any, all are.
    pub on: Vec<Input>,
}

/// What a value of a day is counted by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayPart {
    Whole,
    Year,
    Quarter,
    Month,
    /// `2026-11`
    MonthOfYear,
}

const PARTS: [(DayPart, &str); 4] = [
    (DayPart::MonthOfYear, " by month and year"),
    (DayPart::Month, " by month"),
    (DayPart::Quarter, " by quarter"),
    (DayPart::Year, " by year"),
];

impl DayPart {
    pub const ALL: [Self; 5] = [
        Self::Whole,
        Self::MonthOfYear,
        Self::Month,
        Self::Quarter,
        Self::Year,
    ];
}

type Result<T, E = String> = std::result::Result<T, E>;

impl Buttons {
    pub(crate) fn parse(
        name: &str,
        options: &Look,
        lines: &[&str],
    ) -> Result<Self, (usize, String)> {
        let mut columns = Vec::new();
        for (number, line) in lines.iter().enumerate() {
            if !line.trim().is_empty() {
                columns.push(ButtonColumn::parse(line).map_err(|problem| (number, problem))?);
            }
        }
        Ok(Self {
            name: name.into(),
            columns,
            unknown: options.unknown().to_vec(),
        })
    }

    pub(crate) fn write(&self) -> Vec<String> {
        let mut lines = vec![start_of(
            "buttons",
            &self.name,
            &Look::default(),
            &self.unknown,
        )];
        lines.extend(self.columns.iter().map(ButtonColumn::write));
        lines.push(":::".into());
        lines
    }
}

impl ButtonColumn {
    pub fn parse(line: &str) -> Result<Self> {
        let line = line.trim();
        let wrong = || {
            format!(
                "`{line}` names no column: write `Payments[Status]`, or `Payments[Status] = \"Open\", \"Late\"` with the values that are chosen"
            )
        };
        let (from, rest) = line.split_once('[').ok_or_else(wrong)?;
        let (column, rest) = rest.split_once(']').ok_or_else(wrong)?;
        let (from, column) = (from.trim(), column.trim());
        let mut parts = PARTS.iter();
        let part = parts.find_map(|(part, words)| Some((*part, rest.strip_prefix(words)?)));
        let (part, rest) = part.unwrap_or((DayPart::Whole, rest));
        let rest = rest.trim();
        let on = match rest.strip_prefix('=') {
            Some(values) => read_values(values)?,
            None if rest.is_empty() => Vec::new(),
            None => return Err(wrong()),
        };
        if from.is_empty() || column.is_empty() {
            return Err(wrong());
        }
        Ok(Self {
            from: from.into(),
            column: column.into(),
            part,
            on,
        })
    }

    pub fn write(&self) -> String {
        let mut parts = PARTS.iter();
        let part = parts.find(|(part, _)| *part == self.part);
        let part = part.map_or("", |(_, words)| words);
        let mut line = format!("{}[{}]{part}", self.from, self.column);
        for (index, input) in self.on.iter().enumerate() {
            line += if index == 0 { " = " } else { ", " };
            line += &match input {
                Input::Number(number, _) => number.to_string(),
                Input::Empty => "\"\"".into(),
                input => format!("\"{}\"", input.write().replace('"', "\"\"")),
            };
        }
        line
    }
}

/// `"Open", 12, ""`
fn read_values(text: &str) -> Result<Vec<Input>> {
    let mut values = Vec::new();
    let mut rest = text.trim_start();
    loop {
        let (value, after) = match rest.strip_prefix('"') {
            Some(inside) => {
                let mut value = String::new();
                let mut inside = inside;
                loop {
                    let (words, after) = inside
                        .split_once('"')
                        .ok_or("a value has no closing double quote")?;
                    value += words;
                    match after.strip_prefix('"') {
                        Some(more) => {
                            value.push('"');
                            inside = more;
                        }
                        None => break inside = after,
                    }
                }
                let value = match value.is_empty() {
                    true => Input::Empty,
                    false => Input::Text(value),
                };
                (value, inside)
            }
            None => {
                let end = rest.find(',').unwrap_or(rest.len());
                let number = rest[..end].trim();
                let value = number
                    .parse()
                    .ok()
                    .filter(|number: &f64| number.is_finite());
                let value = value.ok_or_else(|| {
                    format!("`{number}` is not a number: write a text in double quotes, `\"Open\"`")
                })?;
                (Input::Number(value, None), &rest[end..])
            }
        };
        values.push(value);
        let after = after.trim();
        if after.is_empty() {
            return Ok(values);
        }
        rest = after
            .strip_prefix(',')
            .ok_or_else(|| format!("write a comma before `{after}`"))?
            .trim_start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_of_buttons_is_written_as_it_is_read() {
        for line in [
            "Payments[Status]",
            "Open by client[Unit price] = 12, -0.5",
            "Payments[Status] = \"Open\", \"\", \"Smith, \"\"Jones\"\" = Co\"",
            "Payments[Day] by month and year = \"2026-01\"",
            "Payments[Day] by month = 1, 12",
            "Payments[Day] by quarter",
        ] {
            assert_eq!(ButtonColumn::parse(line).unwrap().write(), line);
        }
        for (line, problem) in [
            ("Status", "names no column"),
            ("Payments[]", "names no column"),
            ("Payments[Day] by week", "names no column"),
            ("Payments[Status] =", "`` is not a number"),
            ("Payments[Status] = Open", "`Open` is not a number"),
            ("Payments[Status] = \"Open", "no closing"),
            ("Payments[Status] = \"Open\" 2", "a comma before `2`"),
        ] {
            let found = ButtonColumn::parse(line).unwrap_err();
            assert!(found.contains(problem), "{line}: {found}");
        }
    }
}
