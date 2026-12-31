//! One copy of a document for each row of a sheet, whose columns fill its fields.

use std::collections::BTreeSet;

use folio_format::{FieldType, FieldValue, Fields};
use sheet_core::{Book, Id, quote};
use sheet_format::{Input, cell_name};

use crate::links::{field_value, seen};

/// The rows of a table, a report, or a grid with a line of headings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rows {
    /// The name of the section.
    pub name: String,
    id: Id,
    /// The columns that have a heading.
    pub columns: Vec<Heading>,
    /// Without those that the sheet hides, and without empty ones.
    pub rows: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub name: String,
    column: u32,
}

/// All that a book has rows of, without those that are filtered out.
pub fn rows(book: &Book, filtered: impl Fn(Id) -> BTreeSet<u32>) -> Vec<Rows> {
    let sections = book.doc().sections().filter(|section| section.has_cells());
    let found = sections.filter_map(|section| {
        let seen = seen(book, &quote(&section.name)).ok()?;
        let text = |row, column| book.shown(seen.id, row, column).text.trim().to_owned();
        let mut rows = seen.rows.into_iter();
        let is_grid = section.grid().is_some();
        // What stands alone above a list is its title.
        let columns = rows.by_ref().find_map(|row| {
            let headings = seen.columns.iter().filter_map(|&column| {
                let name = text(row, column);
                let is_words = !matches!(book.value(seen.id, row, column), Input::Number(..));
                (!name.is_empty() && (is_words || !is_grid)).then_some(Heading { name, column })
            });
            let headings: Vec<_> = headings.collect();
            let is_list = !is_grid || headings.len() > 1 || seen.columns.len() == 1;
            (is_list && !headings.is_empty()).then_some(headings)
        })?;
        let filtered = filtered(seen.id);
        let rows = rows.filter(|row| {
            let mut columns = columns.iter();
            !filtered.contains(row) && columns.any(|heading| !text(*row, heading.column).is_empty())
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| Rows {
            name: section.name.clone(),
            id: seen.id,
            columns,
            rows,
        })
    });
    found.collect()
}

/// A name as it compares: `Client name`, `client_name` and `client.name` are one.
fn plain(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

impl Rows {
    /// The column that fills a field: the one it comes from, or the one with its
    /// name, with or without that of its group.
    pub fn column_for(&self, field: &str, value: Option<&FieldValue>) -> Option<usize> {
        let of = |wanted: &str| {
            let wanted = plain(wanted);
            let mut names = self.columns.iter();
            names.position(|heading| !wanted.is_empty() && plain(&heading.name) == wanted)
        };
        let source = value.and_then(FieldValue::source);
        let source = source.and_then(|source| {
            let (section, column) = source.strip_suffix(']')?.split_once('[')?;
            (plain(section) == plain(&self.name)).then(|| of(column))?
        });
        let last = || field.rsplit_once('.').and_then(|(_, last)| of(last));
        source.or_else(|| of(field)).or_else(last)
    }

    /// What a cell shows.
    pub fn text(&self, book: &Book, row: usize, column: usize) -> String {
        let shown = book.shown(self.id, self.rows[row], self.columns[column].column);
        shown.text.trim().to_owned()
    }

    /// What a row gives a field. An empty cell leaves it blank.
    pub fn value(
        &self,
        book: &Book,
        row: usize,
        column: usize,
        kind: &FieldType,
    ) -> Result<FieldValue, String> {
        let (row, column) = (self.rows[row], self.columns[column].column);
        let shown = book.shown(self.id, row, column).text;
        if shown.trim().is_empty() {
            return Ok(FieldValue::unfilled(kind.clone()));
        }
        let from = format!("{}!{}", quote(&self.name), cell_name(row, column));
        let value = field_value(book, &from, kind)?;
        Ok(value.with_source(None).expect("no source is a valid one"))
    }

    /// The fields as a row has them, and what it cannot give.
    pub fn fill(
        &self,
        book: &Book,
        row: usize,
        fields: &Fields,
        chosen: &[(String, usize)],
    ) -> (Fields, Vec<String>) {
        let mut filled = fields.clone();
        let mut problems = Vec::new();
        for (name, column) in chosen {
            let kind = fields.get(name).map_or(&FieldType::Text, FieldValue::kind);
            let value = self
                .value(book, row, *column, kind)
                .unwrap_or_else(|problem| {
                    problems.push(problem);
                    FieldValue::unfilled(kind.clone())
                });
            if filled.set_field(name, value).is_err() {
                problems.push(format!("`{name}` is not a name for a field."));
            }
        }
        (filled, problems)
    }
}

#[cfg(test)]
mod tests {
    use folio_format::{Currency, FieldType};
    use sheet_format::TabFile;

    use super::*;

    #[test]
    fn each_row_fills_the_fields_with_its_columns() {
        let text = "\
::: table Clients
Client name
Fee {number format=\"£#,##0\"}
Start {date format=\"d mmm yyyy\"}

| Ana Torres | 1500 | 2027-03-01
| Bo Lind |  | soon
:::

::: grid List {rows=9 columns=4}
3:3 {hidden}

| Guests
| Name | City
| Hidden | Oslo
| Cy | Rome
:::

::: grid Numbers {rows=3 columns=2}
| 1 | 2
:::
";
        let book = Book::open(&[TabFile {
            file: "Model.fsheet".into(),
            name: "Model".into(),
            text: text.into(),
            ..TabFile::default()
        }]);
        let found = rows(&book, |_| BTreeSet::new());
        let names: Vec<_> = found
            .iter()
            .map(|rows| (rows.name.as_str(), rows.rows.len()))
            .collect();
        assert_eq!(names, [("Clients", 2), ("List", 1)]);

        let filtered = rows(&book, |_| BTreeSet::from([2]));
        assert_eq!(filtered[0].text(&book, 0, 0), "Bo Lind");

        let clients = &found[0];
        let fields = Fields::from_json(
            br#"{"fee": {"type": "money", "currency": "GBP"},
                 "begins": {"type": "date", "from": "Clients[Start]"}, "place": "Oslo"}"#,
        )
        .unwrap();
        let names = ["client.name", "fee", "begins", "place"];
        let chosen: Vec<_> = names
            .iter()
            .filter_map(|name| {
                Some((
                    name.to_string(),
                    clients.column_for(name, fields.get(name))?,
                ))
            })
            .collect();
        let columns: Vec<_> = chosen.iter().map(|(_, column)| *column).collect();
        assert_eq!(columns, [0, 1, 2]);

        let (ana, problems) = clients.fill(&book, 0, &fields, &chosen);
        assert!(problems.is_empty(), "{problems:?}");
        let shown = |fields: &Fields, name: &str| {
            let value = fields.get(name).unwrap();
            assert_eq!(value.source(), None);
            value.canonical().map(str::to_owned)
        };
        assert_eq!(shown(&ana, "client.name").as_deref(), Some("Ana Torres"));
        assert_eq!(shown(&ana, "fee").as_deref(), Some("1500.00"));
        assert_eq!(shown(&ana, "begins").as_deref(), Some("2027-03-01"));
        assert_eq!(shown(&ana, "place").as_deref(), Some("Oslo"));

        // Nothing of the row before stays in the next one.
        let (bo, problems) = clients.fill(&book, 1, &fields, &chosen);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(shown(&bo, "fee"), None);
        assert_eq!(shown(&bo, "begins"), None);
        let money = FieldType::Money(Currency::new("GBP").unwrap());
        assert_eq!(bo.get("fee").unwrap().kind(), &money);

        let list = &found[1];
        assert_eq!(list.column_for("guest.name", None), Some(0));
        assert_eq!(list.text(&book, 0, 1), "Rome");
    }
}
