//! Tables that are related. `Name {key}` says that a column names each record of its table, and
//! `Client {in=Clients}` that the values of a column are such names.

use std::collections::{BTreeMap, HashSet};

use sheet_format::{Attribute, Cells, Input};

use crate::{
    book::{Book, Result},
    check::Trouble,
    doc::{Column, Doc, Id, Section},
};

/// A column that names a record of another table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordUse {
    pub id: Id,
    pub column: u32,
    /// `Payments[Client]`
    pub place: String,
    pub rows: Vec<u32>,
}

/// What a name is compared by: letters in capitals or not are the same, as elsewhere in a sheet.
fn compared(value: &Input) -> Option<String> {
    let text = match value {
        Input::Empty | Input::Error(_) => return None,
        Input::Text(text) => match Input::parse(text) {
            Input::Number(number, _) => number.to_string(),
            _ => text.trim().to_lowercase(),
        },
        Input::Number(number, _) => number.to_string(),
        value => value.write().to_lowercase(),
    };
    (!text.is_empty()).then_some(text)
}

fn table_named(column: &Column) -> Option<&str> {
    let named = column.look.get(Attribute::In)?;
    (named != Attribute::In.default()).then_some(named)
}

fn key_of(section: &Section) -> Option<u32> {
    let table = section.table()?;
    let columns = (1u32..).zip(&table.columns);
    let mut keys = columns.filter(|(_, column)| column.look.has(Attribute::Key));
    keys.next().map(|(index, _)| index)
}

impl Book {
    /// The column that names each record of a table.
    pub fn key_column(&self, id: Id) -> Option<u32> {
        key_of(self.section(id).ok()?)
    }

    /// The table whose records a column names, and the column with their names there.
    pub fn related(&self, id: Id, column: u32) -> Option<(Id, u32)> {
        let table = self.section(id).ok()?.table()?;
        let named = table_named(table.columns.get(column as usize - 1)?)?;
        let there = self.doc().named(named)?;
        Some((there.id, key_of(there)?))
    }

    fn names_in(&self, id: Id, column: u32) -> impl Iterator<Item = (u32, Input)> {
        let last = self.section(id).map_or(0, |section| section.size().0);
        (2..=last).map(move |row| (row, self.value(id, row, column)))
    }

    /// What can be chosen in a column that names records.
    pub(crate) fn names_to_choose(&self, id: Id, column: u32) -> Option<Vec<String>> {
        let (there, key) = self.related(id, column)?;
        let mut seen = HashSet::new();
        let names = self.names_in(there, key);
        let names = names.filter(|(_, name)| compared(name).is_some_and(|name| seen.insert(name)));
        let text = |name| match name {
            Input::Text(text) => text,
            name => name.write(),
        };
        Some(names.map(|(_, name)| text(name)).collect())
    }

    /// The record that a cell names: its table, and the cell with its name.
    pub fn record_of(&self, id: Id, row: u32, column: u32) -> Option<(Id, u32, u32)> {
        if row < 2 {
            return None;
        }
        let (there, key) = self.related(id, column)?;
        let name = compared(&self.value(id, row, column))?;
        let mut names = self.names_in(there, key);
        let (row, _) = names.find(|(_, other)| compared(other).as_ref() == Some(&name))?;
        Some((there, row, key))
    }

    /// The names in these rows of a table that others call its records by.
    pub fn names_of_records(&self, id: Id, rows: std::ops::RangeInclusive<u32>) -> Vec<Input> {
        let Some(key) = self.key_column(id) else {
            return Vec::new();
        };
        let names = rows.filter(|row| *row > 1);
        let names = names.map(|row| self.value(id, row, key));
        names.filter(|name| compared(name).is_some()).collect()
    }

    /// Where other tables still name records that the table does not have any more.
    pub fn uses_of_gone(&self, id: Id, names: &[Input]) -> Vec<RecordUse> {
        let Some(key) = self.key_column(id) else {
            return Vec::new();
        };
        let mut gone: HashSet<String> = names.iter().filter_map(compared).collect();
        if !gone.is_empty() {
            for (_, name) in self.names_in(id, key) {
                compared(&name).map(|name| gone.remove(&name));
            }
        }
        self.uses_of(id, &gone)
    }

    fn uses_of(&self, id: Id, names: &HashSet<String>) -> Vec<RecordUse> {
        let mut uses = Vec::new();
        if names.is_empty() {
            return uses;
        }
        for section in self.doc().sections() {
            for (column, there) in (1u32..).zip(section.columns()) {
                if there.is_calculated()
                    || self.related(section.id, column).map(|there| there.0) != Some(id)
                {
                    continue;
                }
                let all = self.names_in(section.id, column);
                let all = all
                    .filter(|(_, name)| compared(name).is_some_and(|name| names.contains(&name)));
                let rows: Vec<u32> = all.map(|(row, _)| row).collect();
                if !rows.is_empty() {
                    uses.push(RecordUse {
                        id: section.id,
                        column,
                        place: format!("{}[{}]", crate::quote(&section.name), there.name),
                        rows,
                    });
                }
            }
        }
        uses
    }

    /// Calls records by another name where other tables name them.
    pub fn rename_uses(&mut self, uses: &[RecordUse], to: &Input) -> Result<()> {
        for one in uses {
            for row in &one.rows {
                self.set_input(one.id, *row, one.column, to.clone())?;
            }
        }
        Ok(())
    }

    /// Makes a column the one that names each record of its table, or none.
    pub fn set_key(&mut self, id: Id, column: Option<u32>) -> Result<()> {
        let count = self.section(id)?.columns().len() as u32;
        for index in 1..=count {
            let mut look = self.column_at(id, index)?.look.clone();
            if column == Some(index) {
                look.set(Attribute::Key, "yes");
            } else {
                look.remove(Attribute::Key);
            }
            self.change_column(id, index, |column| column.look = look)?;
        }
        Ok(())
    }

    /// Makes a column name the records of a table, or none. If nothing names them there yet, the
    /// first column does.
    pub fn relate(&mut self, id: Id, column: u32, table: Option<Id>) -> Result<()> {
        let mut look = self.column_at(id, column)?.look.clone();
        look.remove(Attribute::In);
        if let Some(table) = table {
            let name = self.section(table)?.name.clone();
            look.set(Attribute::In, &name);
            look.remove(Attribute::Choice);
            if self.key_column(table).is_none() {
                self.set_key(table, Some(1))?;
            }
        }
        self.change_column(id, column, |column| column.look = look)
    }

    /// Gives a record another name, in its table and wherever another one names it.
    pub fn rename_record(&mut self, id: Id, row: u32, to: Input) -> Result<()> {
        let key = self.key_column(id).ok_or_else(|| {
            let name = self.section(id).map_or("", |section| &section.name);
            format!("no column of `{name}` has `{{key}}`, so its records have no name")
        })?;
        let was = self.value(id, row, key);
        self.set_input(id, row, key, to.clone())?;
        let uses = self.uses_of_gone(id, &[was]);
        self.rename_uses(&uses, &to)
    }

    /// The columns that name the records of a table follow its name.
    pub(crate) fn rename_related(&mut self, old: &str, new: &str) {
        let is_old = |column: &Column| {
            table_named(column).is_some_and(|named| named.to_lowercase() == old.to_lowercase())
        };
        let changes = |doc: &Doc| doc.sections().flat_map(Section::columns).any(is_old);
        if !changes(self.doc()) {
            return;
        }
        for section in self.doc_mut().sections_mut() {
            let crate::Kind::Table(table) = &mut section.kind else {
                continue;
            };
            for column in table.columns.iter_mut().filter(|column| is_old(column)) {
                column.look.set(Attribute::In, new);
            }
        }
    }

    /// What is wrong with the names of the records, and with those that name others.
    pub(crate) fn check_records(
        &self,
        section: &Section,
        add: &mut impl FnMut(Trouble, Option<Cells>, String),
    ) {
        let id = section.id;
        let more = |count: usize| match count {
            0 => String::new(),
            more => format!(", and {more} more"),
        };
        let key = key_of(section);
        for (index, column) in (1u32..).zip(section.columns()) {
            let head = Some(Cells::cell(1, index));
            if column.look.has(Attribute::Key) {
                if key != Some(index) {
                    let message =
                        "only one column of a table can be `{key}`: now this one does nothing";
                    add(Trouble::Unknown, head, message.into());
                    continue;
                }
                let mut unnamed = Vec::new();
                let mut named: BTreeMap<String, Vec<(u32, Input)>> = BTreeMap::new();
                for (row, name) in self.names_in(id, index) {
                    match compared(&name) {
                        Some(same) => named.entry(same).or_default().push((row, name)),
                        // An error is said where it is.
                        None if name == Input::Empty => unnamed.push(row),
                        None => {}
                    }
                }
                if let Some(first) = unnamed.first() {
                    let message = format!(
                        "a record has no `{}`, which names it{}",
                        column.name,
                        more(unnamed.len() - 1)
                    );
                    add(Trouble::Unfit, Some(Cells::cell(*first, index)), message);
                }
                let mut twice: Vec<_> = named.values().filter(|all| all.len() > 1).collect();
                twice.sort_by_key(|all| all[1].0);
                if let Some(first) = twice.first() {
                    let message = format!(
                        "`{}` names {} records of `{}`, and it must name only one{}",
                        first[0].1.write(),
                        first.len(),
                        section.name,
                        more(twice.len() - 1)
                    );
                    add(
                        Trouble::Unfit,
                        Some(Cells::cell(first[1].0, index)),
                        message,
                    );
                }
            }
            let Some(named) = table_named(column) else {
                continue;
            };
            let there = self.doc().named(named);
            let Some(there) = there.filter(|there| there.table().is_some()) else {
                let message = format!("there is no table `{named}` whose records it could name");
                add(Trouble::Unknown, head, message);
                continue;
            };
            let Some(key) = key_of(there) else {
                let message = format!(
                    "no column of `{0}` names its records: write `{{key}}` after the name of that column of `{0}`",
                    there.name
                );
                add(Trouble::Unknown, head, message);
                continue;
            };
            let names = self.names_in(there.id, key);
            let names: HashSet<String> = names.filter_map(|(_, name)| compared(&name)).collect();
            let mut missing = self
                .names_in(id, index)
                .filter(|(_, name)| compared(name).is_some_and(|name| !names.contains(&name)));
            if let Some((row, name)) = missing.next() {
                let message = format!(
                    "`{}` is not in `{}`{}",
                    name.write(),
                    there.name,
                    more(missing.count())
                );
                add(Trouble::Unfit, Some(Cells::cell(row, index)), message);
            }
        }
    }
}
