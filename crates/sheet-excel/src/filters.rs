//! The filters of Excel, both ways. Excel keeps which rows are hidden beside what was asked, so
//! what is read is only believed if it hides those rows.
use std::collections::{BTreeSet, HashSet};

use ironcalc_base::{
    Model,
    autofilters::types::{
        AutoFilter, Filter as Excel, FilterColumn, FilterCondition, FilterOperator as Operator,
    },
    cell::CellValue,
    types::CellType,
};
use sheet_core::{Ask, Book, Filter, Filtered, Id, number_in_formula};
use sheet_format::{Cells, Input};

/// A filter of these rows by one of their columns.
pub(crate) struct Found {
    pub cells: Cells,
    pub column: u32,
    pub filter: Filter,
}

/// The filters that hide the rows that are hidden here, down to the last one that is used.
/// Nothing if they hide others, or if it is not known what they ask.
pub(crate) fn found(
    model: &Model,
    sheet: u32,
    from: &AutoFilter,
    last: u32,
    is_1904: bool,
) -> Option<Vec<Found>> {
    let all = Cells::parse(&from.range)?;
    let cells = Cells {
        row: all.row + 1,
        last_row: all.last_row.min(last),
        ..all
    };
    if from.columns.is_empty() || cells.row > cells.last_row {
        return None;
    }
    let worksheet = model.workbook.worksheet(sheet).ok()?;
    let rows = || cells.row as i32..=cells.last_row as i32;
    let hidden = worksheet
        .rows
        .iter()
        .filter(|row| row.hidden)
        .map(|row| row.r);
    let hidden: BTreeSet<i32> = hidden.filter(|row| rows().contains(row)).collect();
    // Of one that is not known, what the others do not hide says enough.
    let mut out = Vec::new();
    for column in &from.columns {
        out.push(match column.filter {
            Excel::Other => None,
            _ => Some(
                model
                    .rows_left_out(sheet, rows(), cells.column as i32, column)
                    .ok()?,
            ),
        });
    }
    let known: BTreeSet<i32> = out.iter().flatten().flatten().copied().collect();
    let is_known = match out.iter().filter(|out| out.is_none()).count() {
        0 => known == hidden,
        1 => known.is_subset(&hidden),
        _ => false,
    };
    if !is_known {
        return None;
    }
    let mut found = Vec::new();
    for (there, out) in from.columns.iter().zip(out) {
        let column = cells.column + there.column as u32;
        let mut values = Vec::new();
        for row in rows() {
            let is_out = match &out {
                Some(out) => out.contains(&row),
                None if known.contains(&row) => continue,
                None => hidden.contains(&row),
            };
            values.push((value(model, sheet, (row, column as i32), is_1904)?, is_out));
        }
        let filter = match ask_of(&there.filter, &values) {
            Some((ask, values)) => Filter::Ask(ask, values),
            None => by_values(&values)?,
        };
        found.push(Found {
            cells,
            column,
            filter,
        });
    }
    Some(found)
}

/// What a cell has, as a formula says it.
struct Value {
    literal: String,
    /// The format of a number.
    format: Option<String>,
}

impl Value {
    fn is_text(&self) -> bool {
        self.literal.starts_with('"')
    }
}

fn value(model: &Model, sheet: u32, (row, column): (i32, i32), is_1904: bool) -> Option<Value> {
    let cell = model.workbook.worksheet(sheet).ok()?.cell(row, column);
    if cell.is_some_and(|cell| cell.get_type() == CellType::ErrorValue) {
        return None;
    }
    let mut format = None;
    let literal = match model.get_cell_value_by_index(sheet, row, column).ok()? {
        CellValue::None => "\"\"".into(),
        CellValue::String(text) => quoted(&text),
        CellValue::Boolean(is_on) => if is_on { "TRUE" } else { "FALSE" }.into(),
        CellValue::Number(number) => {
            let style = model.get_style_for_cell(sheet, row, column).ok()?;
            if is_1904 && style.num_fmt.contains('y') {
                return None;
            }
            let own = &*format.insert(style.num_fmt);
            number_in_formula(number, Some(own))
        }
    };
    Some(Value { literal, format })
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// The values that are seen, or those that are not if they are fewer. Nothing if one is both.
fn by_values(values: &[(Value, bool)]) -> Option<Filter> {
    let mut sets = [Vec::new(), Vec::new()];
    let mut seen: [HashSet<String>; 2] = Default::default();
    for (value, is_out) in values {
        let side = usize::from(*is_out);
        if seen[side].insert(value.literal.to_lowercase()) {
            sets[side].push(value.literal.clone());
        }
    }
    if !seen[0].is_disjoint(&seen[1]) {
        return None;
    }
    let [shown, out] = sets;
    let is_out = shown.is_empty() || !out.is_empty() && out.len() < shown.len();
    Some(Filter::Values {
        values: if is_out { out } else { shown },
        is_out,
    })
}

/// A question that has the same answer for these values.
fn ask_of(filter: &Excel, values: &[(Value, bool)]) -> Option<(Ask, [String; 2])> {
    let Excel::Custom { and, conditions } = filter else {
        return None;
    };
    let none = String::new;
    if let [FilterCondition { operator, value }] = &conditions[..]
        && value.trim().is_empty()
    {
        return match operator {
            Operator::Equal => Some((Ask::Empty, [none(), none()])),
            Operator::NotEqual => Some((Ask::Filled, [none(), none()])),
            _ => None,
        };
    }
    if values.iter().all(|(value, _)| value.format.is_some()) {
        let format = values.first()?.0.format.as_deref();
        let number = |text: &str| Some(number_in_formula(text.trim().parse().ok()?, format));
        return Some(match (&conditions[..], and) {
            ([one], _) => (of_operator(&one.operator), [number(&one.value)?, none()]),
            ([a, b], and) => {
                let (from, to, ask) = match (&a.operator, &b.operator, and) {
                    (Operator::GreaterThanOrEqual, Operator::LessThanOrEqual, true) => {
                        (a, b, Ask::Between)
                    }
                    (Operator::LessThanOrEqual, Operator::GreaterThanOrEqual, true) => {
                        (b, a, Ask::Between)
                    }
                    (Operator::LessThan, Operator::GreaterThan, false) => (a, b, Ask::NotBetween),
                    (Operator::GreaterThan, Operator::LessThan, false) => (b, a, Ask::NotBetween),
                    _ => return None,
                };
                (ask, [number(&from.value)?, number(&to.value)?])
            }
            _ => return None,
        });
    }
    let [FilterCondition { operator, value }] = &conditions[..] else {
        return None;
    };
    if !values.iter().all(|(value, _)| value.is_text()) {
        return None;
    }
    let inside = value.trim_matches('*');
    if inside.is_empty() || inside.contains(['*', '?', '~']) {
        return None;
    }
    let (ask, text) = match (operator, value.starts_with('*'), value.ends_with('*')) {
        (Operator::Equal, true, true) => (Ask::Contains, inside.into()),
        (Operator::NotEqual, true, true) => (Ask::NotContains, inside.into()),
        (Operator::Equal, false, true) => (Ask::Begins, inside.into()),
        (Operator::Equal, true, false) => (Ask::Ends, inside.into()),
        (Operator::Equal | Operator::NotEqual, false, false) => {
            (of_operator(operator), quoted(value))
        }
        _ => return None,
    };
    Some((ask, [text, none()]))
}

fn of_operator(operator: &Operator) -> Ask {
    match operator {
        Operator::Equal => Ask::Equal,
        Operator::NotEqual => Ask::NotEqual,
        Operator::GreaterThan => Ask::Greater,
        Operator::GreaterThanOrEqual => Ask::AtLeast,
        Operator::LessThan => Ask::Less,
        Operator::LessThanOrEqual => Ask::AtMost,
    }
}

/// The filters of a section as Excel has them. It has one place for them in a sheet, so those of
/// other rows only hide them.
pub(crate) fn of_section(book: &Book, id: Id) -> Option<AutoFilter> {
    let mut filters = book.filters(id);
    let cells = filters.first()?.cells;
    filters.retain(|there| there.cells == cells);
    let range = Cells {
        row: cells.row.checked_sub(1).filter(|row| *row > 0)?,
        ..cells
    };
    let mut columns: Vec<FilterColumn> = Vec::new();
    for there in &filters {
        let column = (there.column - cells.column) as i32;
        if columns.iter().all(|other| other.column != column) {
            let filter = in_excel(book, id, there);
            columns.push(FilterColumn { column, filter });
        }
    }
    Some(AutoFilter {
        range: range.to_string(),
        sort: None,
        columns,
    })
}

fn in_excel(book: &Book, id: Id, there: &Filtered) -> Excel {
    let rows = there.cells.row..=there.cells.last_row;
    let hidden = book.rows_left_out(id);
    let is_seen = |row: u32| match &there.filter {
        Filter::Values { values, is_out } => {
            let own = book
                .in_formula(id, row, there.column)
                .map(|own| own.to_lowercase());
            own.is_none_or(|own| values.iter().any(|value| value.to_lowercase() == own) != *is_out)
        }
        _ => !hidden.contains(&row),
    };
    if let Filter::Ask(ask, values) = &there.filter
        && let Some(filter) = in_conditions(*ask, values)
    {
        return filter;
    }
    let (mut values, mut blanks) = (Vec::new(), false);
    let mut known = HashSet::new();
    for row in rows.filter(|row| is_seen(*row)) {
        let text = book.shown_text(id, row, there.column);
        blanks |= text.is_empty();
        if !text.is_empty() && known.insert(text.to_lowercase()) {
            values.push(text);
        }
    }
    Excel::Values { values, blanks }
}

fn in_conditions(ask: Ask, [first, second]: &[String; 2]) -> Option<Excel> {
    use Operator::*;
    // A star would stand for any text.
    let plain = |text: &str| (!text.contains(['*', '?', '~'])).then(|| text.to_owned());
    let value = |literal: &str| match Input::parse(literal) {
        Input::Number(number, _) => Some(number.to_string()),
        _ if literal.starts_with("DATE(") => {
            let mut parts = literal.strip_prefix("DATE(")?.strip_suffix(')')?.split(',');
            let mut next = || parts.next()?.parse::<i32>().ok();
            let (year, month, day) = (next()?, next()?, next()?);
            match Input::parse(&format!("{year:04}-{month:02}-{day:02}")) {
                Input::Number(number, _) => Some(number.to_string()),
                _ => None,
            }
        }
        _ => plain(
            &literal
                .strip_prefix('"')?
                .strip_suffix('"')?
                .replace("\"\"", "\""),
        ),
    };
    let one = |operator, value| (false, vec![(operator, value)]);
    let (and, conditions) = match ask {
        Ask::Greater => one(GreaterThan, value(first)?),
        Ask::AtLeast => one(GreaterThanOrEqual, value(first)?),
        Ask::Less => one(LessThan, value(first)?),
        Ask::AtMost => one(LessThanOrEqual, value(first)?),
        Ask::Equal => one(Equal, value(first)?),
        Ask::NotEqual => one(NotEqual, value(first)?),
        Ask::Contains => one(Equal, format!("*{}*", plain(first)?)),
        Ask::NotContains => one(NotEqual, format!("*{}*", plain(first)?)),
        Ask::Begins => one(Equal, format!("{}*", plain(first)?)),
        Ask::Ends => one(Equal, format!("*{}", plain(first)?)),
        Ask::Filled => one(NotEqual, " ".into()),
        Ask::Between => {
            let both = [
                (GreaterThanOrEqual, value(first)?),
                (LessThanOrEqual, value(second)?),
            ];
            (true, both.into())
        }
        Ask::NotBetween => {
            let both = [(LessThan, value(first)?), (GreaterThan, value(second)?)];
            (false, both.into())
        }
        _ => return None,
    };
    let conditions = conditions.into_iter();
    Some(Excel::Custom {
        and,
        conditions: conditions
            .map(|(operator, value)| FilterCondition { operator, value })
            .collect(),
    })
}
