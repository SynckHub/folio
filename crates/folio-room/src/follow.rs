//! Fields, tables and slides that show something of the sheets. Only the server makes them
//! follow a change of the sheets, so that nobody does it twice.

use std::collections::{BTreeMap, BTreeSet};

use sheet_links::{
    links::{self, Follow},
    windows,
};

use crate::{Change, Folio, PartOfDeck, TextChange, json::Json};

/// Knows where the places are that a folio shows of its sheets.
#[derive(Debug, Default)]
pub struct Follower {
    follow: Follow,
}

impl Follower {
    /// Follows the places that the folio shows now.
    pub fn watch(&mut self, folio: &mut Folio) {
        let sources = sources(folio);
        self.follow.watch(folio.book_mut(), &sources);
    }

    /// The documents follow the sheets as they are now.
    pub fn followed(&mut self, folio: &mut Folio) {
        self.follow.renames(folio.book());
        self.watch(folio);
    }

    /// What makes the documents and the slides show what the sheets have now. Until it is in the
    /// folio and `followed` says so, it is the same each time.
    pub fn change(&self, folio: &mut Folio) -> Change {
        let renames = self.follow.renamed(folio.book());
        let state = folio.state().clone();
        let fields = state.fields();
        let mut known = fields.clone();
        known.rename_sources(|source| renames.get(source).cloned());
        links::give_fields(folio.book_mut(), known);
        let documents: Vec<(String, String)> = documents(folio);
        let texts: Vec<&str> = documents.iter().map(|(_, text)| text.as_str()).collect();
        let update = links::refresh(folio.book(), &renames, &fields, &texts);
        if !renames.is_empty() {
            links::give_fields(folio.book_mut(), fields.clone());
        }
        let mut change = Change::default();
        for ((id, _), edits) in documents.iter().zip(update.texts) {
            if !edits.is_empty() {
                change.texts.insert(id.clone(), TextChange::Edit(edits));
            }
        }
        if let Some(fields) = update.fields {
            change.jsons = Json::fields_since(&state.jsons, &fields);
        }
        if !renames.is_empty() {
            let renames: BTreeMap<String, String> = renames;
            for (id, old) in state.decks() {
                let mut new = (**old).clone();
                if new.rename_sources(&renames) {
                    let difference = PartOfDeck::Change(old.difference(&new));
                    change.decks.insert(id.clone(), difference);
                }
            }
        }
        change
    }
}

/// The documents of the folio, and not those of its earlier version.
fn documents(folio: &Folio) -> Vec<(String, String)> {
    let state = folio.state();
    let parts = state.parts().into_iter();
    parts
        .filter_map(|part| Some((part.id().to_owned(), state.text(part.id())?)))
        .collect()
}

fn sources(folio: &Folio) -> BTreeSet<String> {
    let documents = documents(folio);
    let texts: Vec<&str> = documents.iter().map(|(_, text)| text.as_str()).collect();
    let mut sources = links::sources(&folio.state().fields(), &texts);
    for (_, deck) in folio.state().decks() {
        sources.extend(windows::sources(folio.book(), deck));
    }
    sources
}
