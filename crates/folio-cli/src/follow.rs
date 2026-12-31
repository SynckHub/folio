//! The fields and the tables of documents that come from the sheets of the
//! same folio, kept as the sheets are.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write as _,
};

use folio_format::{Document, FieldValue, Fields, Lists, parse, shown_fields, table};
use folio_package::Container;
use sheet_core::Book;
use sheet_format::{DocumentText, Documents};
use sheet_links::{
    links::{self, Problem, Target},
    windows,
};
use sheet_tools::short;
use slide_format::Deck;

use crate::parts::{Open, Result, place_of, values};

/// What an edit made the documents say.
#[derive(Default)]
pub struct Followed {
    /// What is said of it, or nothing.
    pub answer: String,
    /// The fields that it is said of.
    pub fields: Vec<String>,
}

fn texts(documents: &Documents) -> Vec<&str> {
    let list = documents.list.iter();
    list.map(|document| document.text.as_str()).collect()
}

/// The sources of the tables of a text, in order, each with its table.
fn tables(document: &Document) -> Vec<(&str, &str)> {
    let tables = table::tables(document);
    tables
        .filter_map(|of| Some((table::source(of)?, of.text())))
        .collect()
}

pub fn has_sources(documents: &Documents) -> bool {
    let says_so = |text: &&str| parse(text).has_repeats();
    texts(documents).iter().any(says_so)
        || !links::sources(&documents.fields, &texts(documents)).is_empty()
}

/// Gives the sheets the fields that they have now, and says which results are others.
pub fn take_fields(book: &mut Book, was: &Documents, now: &Documents) -> String {
    /// More than these are only counted.
    const SHOWN: usize = 20;
    links::give_documents(book, was.clone());
    let before = book.now();
    if !links::give_documents(book, now.clone()) {
        return String::new();
    }
    let effects = book.effects_since(&before);
    let mut text = String::new();
    if !effects.is_empty() {
        text += "\nIn the sheets, because the fields changed:\n";
    }
    for effect in effects.iter().take(SHOWN) {
        let place = book.place_name(effect.place);
        _ = writeln!(text, "- {place}: {} -> {}", effect.before, effect.after);
    }
    if effects.len() > SHOWN {
        _ = writeln!(text, "- and {} more", effects.len() - SHOWN);
    }
    text
}

pub fn watch(documents: &Documents, decks: &[(String, Deck)], book: &mut Book) -> links::Follow {
    let mut sources = links::sources(&documents.fields, &texts(documents));
    for (_, deck) in decks {
        sources.extend(windows::sources(book, deck));
    }
    let mut follow = links::Follow::default();
    follow.watch(book, &sources);
    follow
}

impl Open {
    pub fn texts(&self) -> Result<Documents> {
        let list = self.documents()?.into_iter().map(|document| {
            Ok(DocumentText {
                file: document.file().into(),
                name: document.name().into(),
                text: self.text(document.file())?,
            })
        });
        Ok(Documents {
            list: list.collect::<Result<_>>()?,
            fields: self.fields()?,
            lists: Lists::new(),
        })
    }

    /// The presentations that show something of the sheets, each with its file.
    pub fn decks_with_windows(&self) -> Result<Vec<(String, Deck)>> {
        let mut decks = Vec::new();
        for part in self.slides()? {
            let deck = Deck::parse(&self.text(part.file())?);
            if !deck.windows().is_empty() {
                decks.push((part.file().to_owned(), deck));
            }
        }
        Ok(decks)
    }

    /// Gives fields without a type the one that fits what their source has.
    pub fn fit(
        &mut self,
        book: &Book,
        renames: &BTreeMap<String, String>,
        names: &[String],
    ) -> Result<()> {
        let mut fields = self.fields()?;
        for name in names {
            let Some(from) = fields.get(name).and_then(FieldValue::source) else {
                continue;
            };
            let from = from.to_owned();
            let now = renames.get(&from).unwrap_or(&from);
            if let Some(value) = links::fitting_value(book, now) {
                let empty = FieldValue::unfilled(value.kind().clone()).with_source(Some(&from));
                let empty = empty.expect("it has no formula");
                _ = fields.set_field(name, empty).expect("a field with a name");
            }
        }
        match names {
            [] => Ok(()),
            _ => self.put_fields(&fields),
        }
    }

    /// Makes the documents say what the sheets have now. A source that `was` not
    /// there before this edit has to be one that can be read.
    pub fn follow(
        &mut self,
        book: &mut Book,
        renames: &BTreeMap<String, String>,
        was: &Documents,
    ) -> Result<Followed> {
        let old = self.texts()?;
        let mut fields = old.fields.clone();
        fields.rename_sources(|source| renames.get(source).cloned());
        links::give_fields(book, fields);
        let update = links::refresh(book, renames, &old.fields, &texts(&old));
        let is_changed = update.fields.is_some() || update.texts.iter().any(|e| !e.is_empty());
        if let Some(fields) = &update.fields {
            self.put_fields(fields)?;
        }
        for (document, edits) in self.documents()?.iter().zip(&update.texts) {
            if !edits.is_empty() {
                Container::edit_document(&mut self.entries, document, edits)
                    .map_err(|error| error.to_string())?;
            }
        }
        let new = self.texts()?;
        let problems = links::check(book, &new.fields, &texts(&new));
        self.refuse_new(book, &problems, renames, was, &new)?;

        let mut followed = Followed::default();
        let before: HashMap<_, _> = values(&old.fields).into_iter().collect();
        let mut fields = values(&new.fields);
        fields.retain(|(name, now)| before.get(name) != Some(now));
        let mut left = fields.clone();
        for (old, now) in old.list.iter().zip(&new.list) {
            let parsed = parse(&now.text);
            let shown = shown_fields(&parsed, &new.fields);
            let of_fields = fields.iter().filter(|(name, _)| shown.contains(name));
            let mut said: Vec<String> = of_fields.map(|field| change_of(field, &before)).collect();
            left.retain(|(name, _)| !shown.contains(name));
            let before = parse(&old.text);
            for ((_, before), (from, now)) in tables(&before).into_iter().zip(tables(&parsed)) {
                if before != now {
                    said.push(format!("the table from `{from}`"));
                }
            }
            say(&mut followed.answer, &now.name, &said);
        }
        let left: Vec<_> = left.iter().map(|field| change_of(field, &before)).collect();
        if !left.is_empty() {
            let left = left.join(", ");
            _ = writeln!(followed.answer, "The fields follow the sheets: {left}");
        }
        followed.fields = fields.into_iter().map(|(name, _)| name).collect();

        if !problems.is_empty() {
            followed.answer += "\nCannot be read, so what shows it stays as it was:\n";
            for line in self.places(&problems, &new)? {
                _ = writeln!(followed.answer, "- {line}");
            }
        }
        if is_changed {
            let before = sheet_tools::findings(book).concat();
            links::give_documents(book, new);
            let mut now = sheet_tools::findings(book).concat();
            now.retain(|line| !before.contains(line));
            if !now.is_empty() {
                followed.answer += "\nIn the sheets, because the documents changed:\n";
            }
            for line in now {
                _ = writeln!(followed.answer, "- {line}");
            }
        }
        Ok(followed)
    }

    /// Refuses a source that was given just now and that cannot be read.
    fn refuse_new(
        &self,
        book: &Book,
        problems: &[Problem],
        renames: &BTreeMap<String, String>,
        was: &Documents,
        now: &Documents,
    ) -> Result<()> {
        let renamed = |from: &str| renames.get(from).map_or(from, String::as_str).to_owned();
        let mut of_tables: Vec<String> = Vec::new();
        for document in &was.list {
            let parsed = parse(&document.text);
            of_tables.extend(tables(&parsed).iter().map(|(from, _)| renamed(from)));
        }
        // What the text said before, about the sheets as they are now.
        let was_said = was.list.iter().map(|document| {
            let edits = links::rename_sources(&document.text, renames);
            links::with_edits(&document.text, &edits)
        });
        let was_said: Vec<_> = was_said.collect();
        let was_said: Vec<_> = was_said.iter().map(String::as_str).collect();
        let of_repeats = links::check(book, &Fields::default(), &was_said).into_iter();
        let of_repeats: HashSet<_> = of_repeats.map(|problem| problem.reason).collect();
        for problem in problems {
            let is_old = match &problem.target {
                Target::Field(name) => {
                    let from = was.fields.get(name).and_then(|field| field.source());
                    from.map(renamed).as_ref() == Some(&problem.from)
                }
                Target::Table { .. } => {
                    let at = of_tables.iter().position(|from| *from == problem.from);
                    at.map(|at| of_tables.swap_remove(at)).is_some()
                }
                Target::Repeat { .. } => of_repeats.contains(&problem.reason),
            };
            if !is_old {
                let line = self.places(std::slice::from_ref(problem), now)?.concat();
                return Err(format!("{line} Nothing was changed."));
            }
        }
        Ok(())
    }

    /// The problems of sources, each with the place of its table, or with the
    /// first one that shows its field.
    pub fn places(&self, problems: &[Problem], documents: &Documents) -> Result<Vec<String>> {
        if problems.is_empty() {
            return Ok(Vec::new());
        }
        let numbers = self.numbers()?;
        let place = |document: &DocumentText, at: usize| {
            let index = document.text[..at].matches('\n').count();
            place_of(&document.name, index, &numbers[&document.file])
        };
        let of_field = |name: &str| {
            let mut list = documents.list.iter();
            let place = list.find_map(|document| {
                let parsed = parse(&document.text);
                let field = parsed.fields().find(|field| field.name == name)?;
                Some(place(document, field.node.span().start))
            });
            format!(
                "{}: {name}",
                place.unwrap_or_else(|| folio_format::entry_of(name))
            )
        };
        let lines = problems.iter().map(|problem| {
            let place = match &problem.target {
                Target::Field(name) => of_field(name),
                Target::Table { text, range } | Target::Repeat { text, range } => {
                    place(&documents.list[*text], range.start)
                }
            };
            format!("{place}: {}", problem.reason)
        });
        Ok(lines.collect())
    }
}

/// `price: £100.00 -> £120.00`
fn change_of((name, now): &(String, String), before: &HashMap<String, String>) -> String {
    let before = before.get(name).map_or("empty", String::as_str);
    format!("{name} {} -> {}", short(before), short(now))
}

fn say(answer: &mut String, name: &str, changed: &[String]) {
    if !changed.is_empty() {
        _ = writeln!(answer, "{name} follows the sheets: {}", changed.join(", "));
    }
}

/// The sources that are out of date or cannot be read, and where they are.
pub fn check(folio: &Open, book: &Book, documents: &Documents) -> Result<Vec<String>> {
    let problems = links::check(book, &documents.fields, &texts(documents));
    folio.places(&problems, documents)
}
