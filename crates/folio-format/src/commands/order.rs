//! Tables with their columns or their rows in another order.

use std::{cmp::Ordering, iter::Peekable, ops::Range, str::Chars};

use chrono::NaiveDate;

use super::{Edit, block::indentation, line_ending};
use crate::{
    Kind, Node,
    table::{cell_text, cells, source as table_source},
};

/// Put a column before another one. `None` if it is there already, if it would part a
/// cell that covers several columns, or if the table comes from somewhere else.
pub fn move_column(
    source: &str,
    table: Node<'_>,
    column: usize,
    before: usize,
) -> Option<Vec<Edit>> {
    if table_source(table).is_some() || before == column || before == column + 1 {
        return None;
    }
    let range = column.min(before)..before.max(column + 1);
    let mut edits = Vec::new();
    for row in table.children() {
        let cells: Vec<_> = cells(row).collect();
        let joins = |at: usize| cells.get(at).is_some_and(|c| c.kind() == Kind::JoinedLeft);
        // Inside a cell that covers all of them, there is nothing to move.
        if (range.start + 1..range.end).all(joins) {
            continue;
        }
        if joins(column) || joins(column + 1) || joins(before) {
            return None;
        }
        let Some(last) = cells.len().min(range.end).checked_sub(1) else {
            continue;
        };
        if last < range.start {
            continue;
        }
        // A row can have fewer cells than the table has columns.
        let text = |at: usize| cells.get(at).map_or(" ", |cell| cell.text());
        let mut texts: Vec<_> = range.clone().map(text).collect();
        if column < before {
            texts.rotate_left(1);
        } else {
            texts.rotate_right(1);
        }
        let span = cells[range.start].span().start..cells[last].span().end;
        let is_open = !source[span.end..].starts_with('|');
        let mut text = texts.join("|");
        if is_open {
            let spaced = |text: &&str| text.ends_with([' ', '\t']);
            let ends = texts.iter().map(|text| if spaced(text) { "" } else { " " });
            let texts: Vec<_> = texts
                .iter()
                .zip(ends)
                .map(|(a, b)| [*a, b].concat())
                .collect();
            text = texts.join("|");
            match texts.last().is_some_and(|last| last.trim().is_empty()) {
                true => text.push('|'),
                false => text.truncate(text.trim_end().len()),
            }
        }
        if source[span.clone()] != text {
            edits.push((span, text));
        }
    }
    Some(edits)
}

/// Whether the rows of a table can go in another order: it is written here, there
/// are several under its headers, and none shares a cell with the next one.
pub fn can_sort(table: Node<'_>) -> bool {
    let body = body(table);
    body.len() > 1
        && table_source(table).is_none()
        && body
            .iter()
            .all(|row| cells(*row).all(|cell| cell.kind() != Kind::JoinedAbove))
}

/// Sort the rows under the headers by what a column shows. Numbers, amounts and dates
/// go by their value, and empty cells last. The order says which row was in each place.
pub fn sort_rows(
    source: &str,
    table: Node<'_>,
    column: usize,
    descending: bool,
) -> Option<(Vec<Edit>, Vec<usize>)> {
    if !can_sort(table) {
        return None;
    }
    let body = body(table);
    let texts: Vec<_> = body.iter().map(|row| shown(*row, column)).collect();
    let keys = keys(&texts);
    let mut order: Vec<_> = (0..body.len()).collect();
    order.sort_by(|a, b| match (&keys[*a], &keys[*b]) {
        (Key::Empty, Key::Empty) => Ordering::Equal,
        (Key::Empty, _) => Ordering::Greater,
        (_, Key::Empty) => Ordering::Less,
        (a, b) if descending => b.compare(a),
        (a, b) => a.compare(b),
    });
    let content = |row: Node<'_>| -> Range<usize> {
        let (span, text) = (row.span(), row.text());
        span.start + indentation(text).len()..span.end - line_ending(text).len()
    };
    let edits = body.iter().zip(&order).filter_map(|(row, from)| {
        let (span, from) = (content(*row), content(body[*from]));
        (source[span.clone()] != source[from.clone()]).then(|| (span, source[from].to_owned()))
    });
    let edits = edits.collect();
    let headers = table.children().count() - body.len();
    let order = (0..headers).chain(order.iter().map(|at| at + headers));
    Some((edits, order.collect()))
}

/// The rows after the headers.
fn body(table: Node<'_>) -> Vec<Node<'_>> {
    let rows = table.children();
    rows.skip_while(|row| row.kind() == Kind::HeaderRow)
        .collect()
}

/// What a row shows in a column, also where the cell covers the column from its left.
fn shown(row: Node<'_>, column: usize) -> String {
    let cells: Vec<_> = cells(row).take(column + 1).collect();
    let mut cells = cells.get(..column + 1).unwrap_or_default().iter().rev();
    let cell = cells.find(|cell| cell.kind() != Kind::JoinedLeft);
    cell.map_or_else(String::new, |cell| cell_text(*cell).trim().to_owned())
}

enum Key {
    Number(f64),
    Date(NaiveDate),
    Text(String),
    Empty,
}

impl Key {
    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.total_cmp(b),
            (Self::Date(a), Self::Date(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) => compare_texts(a, b),
            (Self::Number(_) | Self::Date(_), _) => Ordering::Less,
            (_, Self::Number(_) | Self::Date(_)) => Ordering::Greater,
            _ => Ordering::Equal,
        }
    }
}

fn keys(texts: &[String]) -> Vec<Key> {
    // Whether 03/04 is in April or in March shows in the others.
    let written: Vec<_> = texts.iter().filter(|text| !text.is_empty()).collect();
    let formats = [["%d/%m/%Y", "%d-%m-%Y", "%d.%m.%Y"], ["%m/%d/%Y"; 3]];
    let dates = |formats: &[&str; 3]| {
        written
            .iter()
            .filter_map(|text| date(text, formats))
            .count()
    };
    let formats = &formats[usize::from(dates(&formats[1]) > dates(&formats[0]))];
    let has_comma = comma_is_decimal(&written);
    let key = |text: &String| {
        if text.is_empty() {
            Key::Empty
        } else if let Some(date) = date(text, formats) {
            Key::Date(date)
        } else if let Some(number) = number(text, has_comma) {
            Key::Number(number)
        } else {
            Key::Text(text.to_lowercase())
        }
    };
    texts.iter().map(key).collect()
}

fn date(text: &str, formats: &[&str]) -> Option<NaiveDate> {
    let always = ["%Y-%m-%d", "%d %B %Y", "%B %d, %Y", "%B %d %Y"];
    let mut formats = always.iter().chain(formats);
    formats.find_map(|format| NaiveDate::parse_from_str(text, format).ok())
}

/// The digits of an amount with their separators, and whether it is less than zero.
fn digits(text: &str) -> Option<(String, bool)> {
    let is_mark = |c: char| matches!(c, '$' | '€' | '£' | '¥' | '₹' | '%');
    let mut text: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && !is_mark(*c))
        .collect();
    let mut is_less = false;
    if let Some(inside) = text
        .strip_prefix('(')
        .and_then(|text| text.strip_suffix(')'))
    {
        (text, is_less) = (inside.to_owned(), true);
    }
    // EUR and the like, before or after.
    let is_code = |code: &str| code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase());
    if text.get(..3).is_some_and(is_code) {
        text.drain(..3);
    } else if let Some(at) = text
        .len()
        .checked_sub(3)
        .filter(|at| text.get(*at..).is_some_and(is_code))
    {
        text.truncate(at);
    }
    if let Some(rest) = text.strip_prefix(['-', '−', '–']) {
        (text, is_less) = (rest.to_owned(), true);
    }
    let is_number = text.contains(|c: char| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '\'' | '’'));
    is_number.then_some((text, is_less))
}

/// Whether amounts are written as 1.234,50, by those where it shows.
fn comma_is_decimal(texts: &[&String]) -> bool {
    texts
        .iter()
        .filter_map(|text| digits(text))
        .any(|(text, _)| match (text.rfind(','), text.rfind('.')) {
            (Some(comma), Some(point)) => comma > point,
            (Some(comma), None) => text.len() - comma != 4 && text.matches(',').count() == 1,
            (None, Some(_)) => text.matches('.').count() > 1,
            (None, None) => false,
        })
}

fn number(text: &str, comma_is_decimal: bool) -> Option<f64> {
    let (text, is_less) = digits(text)?;
    let decimal = if comma_is_decimal { ',' } else { '.' };
    let digits = text.chars().filter(|c| c.is_ascii_digit() || *c == decimal);
    let digits: String = digits.map(|c| if c == decimal { '.' } else { c }).collect();
    let number: f64 = digits.parse().ok()?;
    Some(if is_less { -number } else { number })
}

/// Item 9 goes before item 10.
fn compare_texts(a: &str, b: &str) -> Ordering {
    fn digits(chars: &mut Peekable<Chars<'_>>) -> Option<(usize, String)> {
        let mut digits = String::new();
        while let Some(digit) = chars.next_if(char::is_ascii_digit) {
            digits.push(digit);
        }
        let digits = (!digits.is_empty()).then(|| digits.trim_start_matches('0').to_owned())?;
        Some((digits.len(), digits))
    }
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let is_number = |c: Option<&char>| c.is_some_and(char::is_ascii_digit);
        let order = if is_number(a.peek()) && is_number(b.peek()) {
            digits(&mut a).cmp(&digits(&mut b))
        } else {
            let (a, b) = (a.next(), b.next());
            if a.is_none() && b.is_none() {
                return Ordering::Equal;
            }
            a.cmp(&b)
        };
        if order.is_ne() {
            return order;
        }
    }
}
