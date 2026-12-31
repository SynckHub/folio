//! Buttons that choose which records the reports of their sheet read.

use sheet_format::{ButtonColumn, Input};

use crate::{
    book::{Book, Result},
    doc::{Doc, Id, Kind, Section},
    pivot::{BLANK, EMPTY, Filter, Item, Of, written_filters},
};

/// The sections of which a report reads only some records, each with its condition.
pub(crate) type Narrowed = Vec<(String, String)>;

/// Calls a section, or one of its columns, by another name.
pub(crate) fn rename_buttons(
    columns: &mut [ButtonColumn],
    section: &str,
    column: Option<&str>,
    new: &str,
) {
    let is_same = |one: &str, other: &str| one.to_lowercase() == other.to_lowercase();
    for button in columns {
        match column {
            _ if !is_same(&button.from, section) => {}
            None => button.from = new.into(),
            Some(column) if is_same(&button.column, column) => button.column = new.into(),
            Some(_) => {}
        }
    }
}

pub(crate) fn button_lines(columns: &[ButtonColumn]) -> Vec<String> {
    columns.iter().map(ButtonColumn::write).collect()
}

pub(crate) fn buttons_in(lines: &[String]) -> Result<Vec<ButtonColumn>> {
    lines.iter().map(|line| ButtonColumn::parse(line)).collect()
}

/// What stands on a button.
pub fn button_text(button: &ButtonColumn, value: &Input) -> String {
    match value {
        Input::Empty => EMPTY.into(),
        value => Item::of(value).shown(button.part),
    }
}

fn of(button: &ButtonColumn, has_blanks: bool) -> Of {
    Of {
        column: button.column.clone(),
        part: button.part,
        has_blanks,
    }
}

/// The columns of the buttons on the sheet where a section is.
fn buttons_beside(doc: &Doc, id: Id) -> impl Iterator<Item = &ButtonColumn> {
    let tab = doc.place(id).map(|(tab, _)| &doc.tabs[tab]);
    let sections = tab.into_iter().flat_map(|tab| tab.sections());
    sections.flat_map(Section::buttons)
}

impl Book {
    /// What the buttons of its sheet let a report read of each section. Those of a column that is
    /// not there do nothing.
    pub fn button_filters(&self, id: Id) -> Vec<(Id, Vec<Filter>)> {
        let mut all: Vec<(Id, Vec<Filter>)> = Vec::new();
        for button in buttons_beside(&self.doc, id).filter(|button| !button.on.is_empty()) {
            let Some(from) = self.doc.named(&button.from) else {
                continue;
            };
            if from.id == id || !self.has_column(from, &button.column) {
                continue;
            }
            let filter = Filter {
                of: of(button, button.on.contains(&Input::Empty)),
                is_not: false,
                items: button.on.iter().map(Item::of).collect(),
            };
            match all.iter_mut().find(|(there, _)| *there == from.id) {
                Some((_, filters)) => filters.push(filter),
                None => all.push((from.id, vec![filter])),
            }
        }
        all
    }

    pub(crate) fn narrowed(&self, id: Id) -> Narrowed {
        let all = self.button_filters(id).into_iter();
        let all = all.filter_map(|(from, filters)| {
            let name = self.doc.section(from)?.name.clone();
            Some((name, written_filters(&filters).join(" and ")))
        });
        all.collect()
    }

    fn has_column(&self, section: &Section, name: &str) -> bool {
        let is_here = |own: &str| own.to_lowercase() == name.to_lowercase();
        match section.grid() {
            Some(_) => self
                .columns_named(section)
                .iter()
                .any(|own| is_here(&own.name)),
            None => section.columns().iter().any(|own| is_here(&own.name)),
        }
    }

    /// What can be chosen in a column, in order. One that is chosen and is not there any more is
    /// at the end.
    pub fn button_values(&mut self, button: &ButtonColumn) -> Result<Vec<Input>> {
        let there = self.values_to_leave(&button.from, &of(button, true))?;
        let there = there.into_iter().map(|item| match item {
            Item::Number(number) => Input::Number(number, None),
            Item::Text(text) if text == BLANK => Input::Empty,
            Item::Text(text) => Input::Text(text),
        });
        let mut values: Vec<Input> = there.collect();
        // An empty one comes last.
        values.sort_by_key(|value| *value == Input::Empty);
        for on in &button.on {
            if !values.contains(on) {
                values.push(on.clone());
            }
        }
        Ok(values)
    }

    /// The columns where something is chosen, and what, as it is shown.
    pub fn chosen(&self, id: Id) -> Vec<(String, Vec<String>)> {
        let buttons = self.section(id).map_or(&[][..], Section::buttons).iter();
        let chosen = buttons.filter(|button| !button.on.is_empty());
        let chosen = chosen.map(|button| {
            let values = button.on.iter().map(|value| button_text(button, value));
            (button.column.clone(), values.collect())
        });
        chosen.collect()
    }

    pub fn set_buttons(&mut self, id: Id, columns: Vec<ButtonColumn>) -> Result<()> {
        self.section(id)?;
        let section = self.doc_mut().section_mut(id).expect("it is there");
        match &mut section.kind {
            Kind::Buttons(there) => {
                *there = columns;
                Ok(())
            }
            _ => Err("it has no buttons".into()),
        }
    }

    /// What is wrong with the columns that buttons name.
    pub(crate) fn button_troubles(&self, section: &Section) -> Vec<String> {
        let buttons = section.buttons().iter();
        let problems = buttons.filter_map(|button| {
            let line = format!("{}[{}]", button.from, button.column);
            match self.doc.named(&button.from) {
                None => Some(format!("`{line}`: there is no section `{}`", button.from)),
                Some(from) if !self.has_column(from, &button.column) => Some(format!(
                    "`{line}`: `{}` has no column called `{}`",
                    from.name, button.column
                )),
                Some(_) => None,
            }
        });
        problems.collect()
    }
}
