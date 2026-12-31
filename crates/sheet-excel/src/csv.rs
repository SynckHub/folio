//! Lists of values in plain text, `.csv` and `.tsv`, in and out.

use std::collections::HashSet;

use sheet_core::{Book, Id, Kind, Result};
use sheet_format::{
    Attribute, Column, Grid, Input, Kind as Holds, Look, Section, TabFile, Table, check_name,
    date_serial, is_date_format,
};

/// A tab with what the file has: a table if each of its columns has a name.
pub fn read_csv(bytes: &[u8], name: &str) -> Result<TabFile> {
    let text = decode(bytes);
    let delimiter = delimiter_of(&text);
    let mut records = records(&text, delimiter)?;
    while records
        .last()
        .is_some_and(|r| r.iter().all(String::is_empty))
    {
        records.pop();
    }
    let columns = records.iter().map(Vec::len).max().unwrap_or(0);
    let section_name = clean_name(name).unwrap_or_else(|| "Data".into());
    // Where a comma does not divide, it can be the one of the decimals.
    let commas = delimiter != b',';
    let headings = headings(&records, columns);
    let first = usize::from(headings.is_some());
    let mut kinds = Vec::new();
    for column in 0..columns {
        let cells = records[first.min(records.len())..].iter();
        let cells = cells.filter_map(|record| record.get(column));
        let cells: Vec<&str> = cells.map(|cell| cell.trim()).collect();
        kinds.push(kind_of(&cells, commas));
    }
    let value = |column: usize, text: &str| read_value(text, kinds[column].as_ref());
    let section = match headings {
        Some(headings) => Section::Table(Table {
            name: section_name,
            columns: headings
                .into_iter()
                .zip(&kinds)
                .map(|(name, kind)| Column {
                    name,
                    look: kind.as_ref().map_or_else(Look::default, look_of_kind),
                    formula: None,
                    question: None,
                })
                .collect(),
            records: records[1..]
                .iter()
                .map(|record| {
                    let cells = record.iter().enumerate();
                    cells.map(|(column, text)| value(column, text)).collect()
                })
                .collect(),
            ..Default::default()
        }),
        None => Section::Grid(Grid {
            name: section_name,
            rows: records.len().max(1) as u32,
            columns: columns.max(1) as u32,
            cells: records
                .iter()
                .map(|record| {
                    let cells = record.iter().map(|text| match Input::parse(text.trim()) {
                        // What another program wrote is not to be calculated.
                        Input::Formula(_) => Input::Text(text.clone()),
                        input => input,
                    });
                    cells.collect()
                })
                .collect(),
            ..Default::default()
        }),
    };
    let name = clean_name(name).unwrap_or_else(|| "Data".into());
    Ok(TabFile {
        file: format!("{name}.fsheet"),
        name,
        text: section.write("\n"),
        ..Default::default()
    })
}

/// The results of a section. Numbers and dates are as they are, without a look,
/// so that any program reads them.
pub fn write_csv(book: &Book, id: Id) -> Result<String> {
    let section = book.section(id)?;
    if section.words().is_some() {
        return Err(format!(
            "`{}` is a text, and a CSV file has only cells",
            section.name
        ));
    }
    let (rows, columns) = section.size();
    let mut writer = csv::Writer::from_writer(Vec::new());
    for row in 1..=rows {
        let record = (1..=columns).map(|column| match book.value(id, row, column) {
            Input::Text(text) => text,
            // In a table a column says that its numbers are dates.
            input => input.write(),
        });
        writer.write_record(record).map_err(|e| e.to_string())?;
    }
    let bytes = writer.into_inner().map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// The section to write when none is named: the only one with something, or
/// the only table.
pub fn section_for_csv(book: &Book) -> Option<Id> {
    let all: Vec<_> = book.doc().sections().collect();
    if let [only] = all[..] {
        return Some(only.id);
    }
    let is_table = |section: &&&sheet_core::Section| matches!(section.kind, Kind::Table(_));
    let tables: Vec<_> = all.iter().filter(is_table).collect();
    match tables[..] {
        [only] => Some(only.id),
        _ => None,
    }
}

fn decode(bytes: &[u8]) -> String {
    if let Some((encoding, length)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode(&bytes[length..]).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.into(),
        // Most often from Excel on Windows in western Europe.
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

fn records(text: &str, delimiter: u8) -> Result<Vec<Vec<String>>> {
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    reader
        .records()
        .map(|record| {
            let record = record.map_err(|error| error.to_string())?;
            Ok(record.iter().map(Into::into).collect())
        })
        .collect()
}

/// The one that divides the first lines in the most columns, all in as many.
fn delimiter_of(text: &str) -> u8 {
    let end = text
        .match_indices('\n')
        .nth(50)
        .map_or(text.len(), |(at, _)| at);
    let start = &text[..end];
    let score = |delimiter: &u8| {
        let records = records(start, *delimiter).unwrap_or_default();
        let most = records.iter().map(Vec::len).max().unwrap_or(1);
        let same = records.iter().filter(|record| record.len() == most).count();
        // Without a second column it does not divide anything.
        (most > 1).then(|| (same * 100 / records.len(), most))
    };
    // The first one, where two are as good.
    let candidates = *b"|\t;,";
    let best = candidates.into_iter().max_by_key(score);
    best.filter(|delimiter| score(delimiter).is_some())
        .unwrap_or(b',')
}

fn clean_name(name: &str) -> Option<String> {
    let clean: String = name
        .chars()
        .map(|c| {
            if check_name(&format!("a{c}a")).is_ok() {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<_> = clean.split_whitespace().collect();
    let clean: String = words.join(" ").chars().take(31).collect();
    let clean = clean.trim().trim_matches('\'').to_string();
    check_name(&clean).is_ok().then_some(clean)
}

/// The names of the columns, if the first line has them.
fn headings(records: &[Vec<String>], columns: usize) -> Option<Vec<String>> {
    let first = records.first()?;
    if records.len() < 2 || first.len() != columns {
        return None;
    }
    let mut taken = HashSet::new();
    let names = first.iter().map(|text| {
        // A number is not a name, but the year of a column can be.
        let is_year = text
            .trim()
            .parse::<u32>()
            .is_ok_and(|n| (1900..2200).contains(&n));
        if !is_year && !matches!(Input::parse(text.trim()), Input::Text(_)) {
            return None;
        }
        let clean = clean_name(text)?;
        let mut name = clean.clone();
        let mut number = 1;
        while !taken.insert(name.to_lowercase()) {
            number += 1;
            name = format!("{clean} {number}");
        }
        Some(name)
    });
    names.collect()
}

enum KindOf {
    Number {
        format: Option<String>,
        commas: bool,
    },
    /// In the order of the parts of a date.
    Date([usize; 3]),
    IsoDate,
    YesNo,
}

fn look_of_kind(kind: &KindOf) -> Look {
    let mut look = Look::default();
    match kind {
        KindOf::Number { format, .. } => {
            let kind = format.as_deref().map_or(Holds::Number, Holds::of_format);
            look.set_kind(kind);
            if let Some(format) = format.as_ref().filter(|format| !kind.has_format(format)) {
                look.set(Attribute::Format, format);
            }
        }
        KindOf::Date(_) | KindOf::IsoDate => look.set_kind(Holds::Date),
        KindOf::YesNo => look.set_kind(Holds::YesNo),
    }
    look
}

/// `1.234,56` as `1,234.56`.
fn with_points(text: &str) -> String {
    let swap = |c| match c {
        ',' => '.',
        '.' => ',',
        c => c,
    };
    text.chars().map(swap).collect()
}

/// Of what kind all the cells of a column are. `None` is text.
fn kind_of(cells: &[&str], commas: bool) -> Option<KindOf> {
    let cells: Vec<&str> = cells
        .iter()
        .copied()
        .filter(|cell| !cell.is_empty())
        .collect();
    if cells.is_empty() {
        return None;
    }
    let numbers = |commas: bool| {
        let mut formats: Vec<Option<String>> = Vec::new();
        for cell in &cells {
            let text = if commas {
                with_points(cell)
            } else {
                cell.to_string()
            };
            let Input::Number(_, format) = Input::parse(&text) else {
                return None;
            };
            if format.as_deref().is_some_and(is_date_format) {
                return None;
            }
            formats.push(format);
        }
        let first = formats[0].clone();
        let same = formats.iter().all(|format| *format == first);
        let format = first.filter(|_| same);
        Some(KindOf::Number { format, commas })
    };
    if let Some(kind) = numbers(false) {
        return Some(kind);
    }
    if commas && let Some(kind) = numbers(true) {
        return Some(kind);
    }
    let is = |test: &dyn Fn(Input) -> bool| cells.iter().all(|cell| test(Input::parse(cell)));
    if cells.iter().all(|cell| yes_or_no(cell).is_some()) {
        return Some(KindOf::YesNo);
    }
    let is_iso = is(&|input| match input {
        Input::Number(_, Some(format)) => is_date_format(&format),
        _ => false,
    });
    if is_iso {
        return Some(KindOf::IsoDate);
    }
    // 23/12/2026 or 12/23/2026: only if some day says which.
    let parts: Option<Vec<_>> = cells.iter().map(|cell| date_parts(cell)).collect();
    let parts = parts?;
    let fits = |order: [usize; 3]| parts.iter().all(|parts| serial(parts, order).is_some());
    let points = cells.iter().all(|cell| cell.contains('.'));
    match (fits([2, 1, 0]), fits([2, 0, 1])) {
        (true, false) => Some(KindOf::Date([2, 1, 0])),
        (false, true) => Some(KindOf::Date([2, 0, 1])),
        // 03.04.2026 is only written with the day first.
        (true, true) if points => Some(KindOf::Date([2, 1, 0])),
        _ => None,
    }
}

fn date_parts(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split(['/', '.', '-']);
    let mut next = || {
        let part = parts.next()?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let found = [next()?, next()?, next()?];
    parts.next().is_none().then_some(found)
}

/// `order` says where the year, the month and the day are.
fn serial(parts: &[u32; 3], order: [usize; 3]) -> Option<i64> {
    let [year, month, day] = order.map(|place| parts[place]);
    date_serial(year as i32, month, day).filter(|day| *day > 60)
}

fn yes_or_no(text: &str) -> Option<bool> {
    match text.to_lowercase().as_str() {
        "yes" | "true" => Some(true),
        "no" | "false" => Some(false),
        _ => None,
    }
}

fn read_value(text: &str, kind: Option<&KindOf>) -> Input {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Input::Empty;
    }
    match kind {
        None => Input::Text(text.into()),
        Some(KindOf::Number { commas: true, .. }) => Input::parse(&with_points(trimmed)),
        Some(KindOf::Date(order)) => {
            let serial = date_parts(trimmed).and_then(|parts| serial(&parts, *order));
            match serial {
                Some(serial) => Input::Number(serial as f64, Some("yyyy-mm-dd".into())),
                None => Input::Text(text.into()),
            }
        }
        Some(KindOf::YesNo) => {
            yes_or_no(trimmed).map_or_else(|| Input::Text(text.into()), Input::Boolean)
        }
        Some(_) => Input::parse(trimmed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> String {
        read_csv(text.as_bytes(), "Sales").unwrap().text
    }

    #[test]
    fn yes_and_no_are_answers() {
        let text = read("Bill,Paid\nA,yes\nB,No\n");
        assert!(
            text.ends_with("Paid {yesno}\n\n| A | TRUE\n| B | FALSE\n:::\n"),
            "{text}"
        );
    }

    #[test]
    fn a_list_with_headings_is_a_table() {
        assert_eq!(
            read(
                "Date,Client,Amount,Share,Paid,Code\n\
                 2026-11-03,\"Alder, Ltd\",\"£1,250.50\",10%,true,007\n\
                 2026-11-04,Birch,£480.00,20%,false,=1+1\n"
            ),
            "\
::: table Sales
Date {date}
Client
Amount {money=GBP}
Share {percent format=\"0%\"}
Paid {yesno}
Code

| 2026-11-03 | Alder, Ltd | 1250.5 | 10% | TRUE | 007
| 2026-11-04 | Birch | 480 | 20% | FALSE | '=1+1
:::
"
        );
    }

    #[test]
    fn other_countries_write_it_in_another_way() {
        assert_eq!(
            read("Fecha;Importe;Importe\n23/12/2026;1.250,50;3\n01/02/2026;-3,5;\n"),
            "\
::: table Sales
Fecha {date}
Importe {number}
Importe 2 {number}

| 2026-12-23 | 1250.5 | 3
| 2026-02-01 | -3.5 | |
:::
"
        );
        // Nothing says which is the day.
        assert!(read("Date,N\n01/02/2026,1\n").contains("| 01/02/2026 | 1"));
        let latin = b"Name\tPrice\nCaf\xe9\t3\n";
        let text = read_csv(latin, "a").unwrap().text;
        assert!(text.contains("| Café | 3"), "{text}");
    }

    #[test]
    fn anything_else_is_a_grid() {
        assert_eq!(
            read("Report\n\nTotal,5\n"),
            "::: grid Sales {rows=2 columns=2}\n| Report\n| Total | 5\n:::\n"
        );
        assert!(read("").starts_with("::: grid Sales"));
    }

    #[test]
    fn a_section_is_written_with_its_plain_values() {
        let text = "Date,Client,Amount\n2026-11-03,\"Alder, Ltd\",1250.5\n2026-11-04,,-3\n";
        let book = Book::open(&[read_csv(text.as_bytes(), "Sales").unwrap()]);
        let id = section_for_csv(&book).unwrap();
        assert_eq!(write_csv(&book, id).unwrap(), text);
    }
}
