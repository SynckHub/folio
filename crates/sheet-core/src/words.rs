//! Formulas as people write them, and as the engine has them.
//!
//! The engine knows a column of a table by a hidden name that never changes,
//! `_q3.5`: the section 3 and the key 5. So a column can move and get another
//! name. `_r3.5` is that column in the record of the formula, `_q3` all records,
//! `_q3.a` the headings too, `_q3.h` the headings and `_q3.5.8` the columns
//! from one to another. `_n12` is what a grid calls by a name, by its item.
//! Where values go across, `_r3.0` is the value of whichever column a condition
//! is about.

use std::{cell::RefCell, collections::HashMap, fmt::Write};

use sheet_format::{Area, column_name};

use crate::{
    doc::{Doc, Id, Item, Kind},
    fields::{FIELD, field_in, is_field},
    formula::{Part, Piece, is_function, is_plain_name, part, pieces, quote, unquote},
};

#[derive(PartialEq)]
pub(crate) struct Words {
    /// By name in small letters, each with the grids that have it, in order.
    names: HashMap<String, Vec<(Id, Item)>>,
    pub items: HashMap<Item, (Id, String)>,
    sections: HashMap<String, Id>,
    columns: HashMap<Id, Columns>,
    grids: HashMap<Id, String>,
    /// The spans of columns that some formula has asked for.
    pub spans: RefCell<Vec<(Id, u32, u32)>>,
}

#[derive(PartialEq)]
struct Columns {
    name: String,
    columns: Vec<(u32, String, String)>,
    /// What the values are called that went across.
    value: Option<String>,
    /// Whether its formulas are calculated for each record.
    is_table: bool,
}

impl Columns {
    fn key(&self, name: &str) -> Option<u32> {
        let name = name.to_lowercase();
        self.columns
            .iter()
            .find(|(_, lower, _)| *lower == name)
            .map(|(key, _, _)| *key)
    }

    /// The same for a formula about one record.
    fn own_key(&self, name: &str) -> Option<u32> {
        let value = self.value.as_ref();
        match value.is_some_and(|value| value.to_lowercase() == name.to_lowercase()) {
            true => Some(0),
            false => self.key(name),
        }
    }

    fn name(&self, key: u32) -> Option<&str> {
        if key == 0 {
            return self.value.as_deref();
        }
        self.columns
            .iter()
            .find(|(k, _, _)| *k == key)
            .map(|(_, _, name)| name.as_str())
    }
}

/// Where a formula stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum At {
    /// In a cell of the section.
    Cell(Id),
    /// Apart, on the hidden sheet, for the section.
    Item(Id),
}

impl At {
    pub fn section(self) -> Id {
        match self {
            At::Cell(id) | At::Item(id) => id,
        }
    }
}

impl Words {
    pub fn new(doc: &Doc) -> Self {
        let mut words = Words {
            names: HashMap::new(),
            items: HashMap::new(),
            sections: HashMap::new(),
            columns: HashMap::new(),
            grids: HashMap::new(),
            spans: RefCell::default(),
        };
        for section in doc.sections() {
            let id = section.id;
            words.sections.insert(section.name.to_lowercase(), id);
            if let Kind::Grid(grid) = &section.kind {
                words.grids.insert(id, section.name.clone());
                for (name, item) in &grid.names {
                    let all = words.names.entry(name.to_lowercase()).or_default();
                    all.push((id, *item));
                    words.items.insert(*item, (id, name.clone()));
                }
                continue;
            }
            let columns = section.columns().iter();
            let columns = columns.map(|c| (c.key, c.name.to_lowercase(), c.name.clone()));
            let columns = Columns {
                name: section.name.clone(),
                is_table: section.table().is_some(),
                columns: columns.collect(),
                value: section
                    .report()
                    .and_then(|report| report.turned.as_ref())
                    .map(|(_, value)| value.clone()),
            };
            words.columns.insert(id, columns);
        }
        words
    }

    /// What a name means in a section: its own first.
    pub(crate) fn name(&self, name: &str, from: Id) -> Option<Item> {
        let all = self.names.get(&name.to_lowercase())?;
        let own = all.iter().find(|(id, _)| *id == from);
        own.or(all.first()).map(|(_, item)| *item)
    }

    fn name_of(&self, section: &str, name: &str) -> Option<Item> {
        let id = self.sections.get(&unquote(section).to_lowercase())?;
        let all = self.names.get(&name.to_lowercase())?;
        all.iter().find(|(of, _)| of == id).map(|(_, item)| *item)
    }

    /// For the engine. What is not known stays as it is, and the engine says
    /// that the formula is wrong.
    pub fn internal(&self, formula: &str, at: At) -> String {
        let id = at.section();
        // Only the formulas of a table are about one record.
        let own = match at {
            At::Item(id) => self.columns.get(&id),
            At::Cell(_) => None,
        };
        let mut text = String::with_capacity(formula.len());
        for piece in pieces(formula) {
            match piece {
                Piece::Other(other) => text += other,
                Piece::Function(name) if is_function(name) => text += name,
                // A name can stand for a calculation: `Penalty(30, B2)`.
                Piece::Function(name) => match self.name(name, id) {
                    Some(item) => _ = write!(text, "_n{item}"),
                    None if is_field(name) => _ = write!(text, "{FIELD}{name}"),
                    None => text += name,
                },
                Piece::Name(name) => {
                    if let Some(key) = own.and_then(|own| own.own_key(name)) {
                        _ = write!(text, "_r{id}.{key}");
                    } else if let Some(item) = self.name(name, id) {
                        _ = write!(text, "_n{item}");
                    } else if is_field(name) {
                        _ = write!(text, "{FIELD}{name}");
                    } else {
                        text += name;
                    }
                }
                Piece::NameOf(section, name) => match self.name_of(section, name) {
                    Some(item) => _ = write!(text, "_n{item}"),
                    None => _ = write!(text, "{piece}"),
                },
                // The cells of another section are the same for every record.
                Piece::Reference {
                    sheet: Some(sheet), ..
                } if own.is_some_and(|own| {
                    own.is_table && unquote(sheet).to_lowercase() != own.name.to_lowercase()
                }) =>
                {
                    text += &fixed(&piece.to_string());
                }
                Piece::Reference { sheet, .. } => {
                    if let (None, At::Item(id)) = (sheet, at)
                        && let Some(name) = self.section_name(id)
                    {
                        text += &quote(name);
                        text.push('!');
                    }
                    _ = write!(text, "{piece}");
                }
                Piece::Column { table, inside } => {
                    let found = self.column(table, inside, id, own.is_some());
                    match found {
                        Some(found) => text += &found,
                        None => _ = write!(text, "{piece}"),
                    }
                }
            }
        }
        text
    }

    /// Which section is called so, as it is written in a formula.
    pub fn section_called(&self, name: &str) -> Option<Id> {
        self.sections.get(&unquote(name).to_lowercase()).copied()
    }

    pub fn section_name(&self, id: Id) -> Option<&str> {
        if let Some(columns) = self.columns.get(&id) {
            return Some(&columns.name);
        }
        self.grids.get(&id).map(String::as_str)
    }

    fn column(&self, table: Option<&str>, inside: &str, from: Id, records: bool) -> Option<String> {
        let id = match table {
            Some(table) => *self.sections.get(&unquote(table).to_lowercase())?,
            None => from,
        };
        let columns = self.columns.get(&id)?;
        let this = |name: &str| {
            let key = columns.own_key(name)?;
            (records && id == from).then(|| format!("_r{id}.{key}"))
        };
        Some(match part(inside)? {
            Part::Records => format!("_q{id}"),
            Part::All => format!("_q{id}.a"),
            Part::Headings => format!("_q{id}.h"),
            Part::ThisRecord(name) => this(&name)?,
            Part::Column(name) if table.is_none() => this(&name)?,
            Part::Column(name) => format!("_q{id}.{}", columns.key(&name)?),
            Part::Columns(first, last) => {
                let (first, last) = (columns.key(&first)?, columns.key(&last)?);
                let mut spans = self.spans.borrow_mut();
                if !spans.contains(&(id, first, last)) {
                    spans.push((id, first, last));
                }
                format!("_q{id}.{first}.{last}")
            }
        })
    }

    /// For people.
    pub fn external(&self, formula: &str, at: At) -> String {
        let hidden = ["_q", "_n", "_r", FIELD];
        if matches!(at, At::Cell(_)) && !hidden.iter().any(|name| formula.contains(name)) {
            return formula.into();
        }
        let own = match at {
            At::Item(id) => self.section_name(id),
            At::Cell(_) => None,
        };
        let mut text = String::with_capacity(formula.len());
        for piece in pieces(formula) {
            match piece {
                Piece::Name(name) | Piece::Function(name) => match self.known(name, at) {
                    Some(known) => text += &known,
                    None => text += name,
                },
                Piece::Reference {
                    sheet: Some(sheet),
                    cells,
                } if own.is_some_and(|own| own == unquote(sheet)) => text += cells,
                piece => _ = write!(text, "{piece}"),
            }
        }
        text
    }

    /// Whether a formula of the engine is written in the same words as before.
    pub fn same(&self, before: &Words, formula: &str, at: At) -> bool {
        pieces(formula).iter().all(|piece| match piece {
            Piece::Name(name) | Piece::Function(name) if name.starts_with('_') => {
                self.known(name, at) == before.known(name, at)
            }
            _ => true,
        })
    }

    /// What one of our hidden names stands for.
    fn known(&self, name: &str, at: At) -> Option<String> {
        let from = at.section();
        if let Some(field) = field_in(name) {
            return Some(field.into());
        }
        if let Some(item) = name.strip_prefix("_n") {
            let item: Item = item.parse().ok()?;
            let (grid, name) = self.items.get(&item)?;
            // In a table, a column with the same name comes first.
            let column = matches!(at, At::Item(_))
                && self
                    .columns
                    .get(&from)
                    .is_some_and(|c| c.own_key(name).is_some());
            return Some(if !column && self.name(name, from) == Some(item) {
                name.clone()
            } else {
                format!("{}!{name}", quote(self.section_name(*grid)?))
            });
        }
        let record = name.starts_with("_r");
        let rest = name.strip_prefix("_r").or(name.strip_prefix("_q"))?;
        let mut parts = rest.split('.');
        let id: Id = parts.next()?.parse().ok()?;
        let columns = self.columns.get(&id)?;
        let table = quote(&columns.name);
        let Some(second) = parts.next() else {
            return Some(format!("{table}[]"));
        };
        match second {
            "a" => return Some(format!("{table}[#All]")),
            "h" => return Some(format!("{table}[#Headers]")),
            _ => {}
        }
        let column = columns.name(second.parse().ok()?)?;
        if record {
            return Some(column_in_formula(column));
        }
        Some(match parts.next() {
            Some(last) => {
                let last = columns.name(last.parse().ok()?)?;
                format!("{table}[[{}]:[{}]]", in_brackets(column), in_brackets(last))
            }
            None => format!("{table}[{}]", in_brackets(column)),
        })
    }

    /// The formula of a column, or a check of each record, for the first one.
    /// `place` gives the number of a column from its key.
    pub fn for_first_record(formula: &str, id: Id, place: impl Fn(u32) -> Option<u32>) -> String {
        let prefix = format!("_r{id}.");
        let mut text = String::with_capacity(formula.len());
        for piece in pieces(formula) {
            match piece {
                Piece::Name(name) => {
                    let column = name
                        .strip_prefix(&prefix)
                        .and_then(|key| place(key.parse().ok()?));
                    match column {
                        Some(column) => _ = write!(text, "${}2", column_name(column)),
                        None => text += name,
                    }
                }
                piece => _ = write!(text, "{piece}"),
            }
        }
        text
    }
}

/// The value that a record has in a column, as a formula of its table says it.
pub fn column_in_formula(column: &str) -> String {
    if is_plain_name(column) {
        column.into()
    } else {
        format!("[{}]", in_brackets(column))
    }
}

/// The name of a column as it stands between brackets.
pub fn in_brackets(column: &str) -> String {
    column.replace('\'', "''")
}

/// A name always means the same cells, wherever it is used.
pub(crate) fn fixed(formula: &str) -> String {
    references(formula, |cells| {
        let sides = cells.split(':').map(|side| {
            let side = side.replace('$', "");
            let digits = side
                .find(|c: char| c.is_ascii_digit())
                .unwrap_or(side.len());
            let (letters, digits) = side.split_at(digits);
            let mut fixed = String::new();
            for part in [letters, digits] {
                if !part.is_empty() {
                    fixed.push('$');
                    fixed += part;
                }
            }
            fixed
        });
        sides.collect::<Vec<_>>().join(":")
    })
}

/// The one spelling of it.
pub(crate) fn unfixed(formula: &str) -> String {
    references(formula, |cells| cells.replace('$', ""))
}

fn references(formula: &str, change: impl Fn(&str) -> String) -> String {
    let mut text = String::with_capacity(formula.len());
    for piece in pieces(formula) {
        match piece {
            Piece::Reference { sheet, cells } => {
                if let Some(sheet) = sheet {
                    _ = write!(text, "{sheet}!");
                }
                text += &change(cells);
            }
            piece => _ = write!(text, "{piece}"),
        }
    }
    text
}

/// The cells of `Terms!$B$2:$C$9`.
pub(crate) fn area_of(formula: &str) -> Option<Area> {
    match pieces(formula)[..] {
        [Piece::Reference { cells, .. }] => Area::parse(&cells.replace('$', "")),
        _ => None,
    }
}
