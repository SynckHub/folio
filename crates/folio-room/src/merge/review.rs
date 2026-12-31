//! What only one of two people did in a folio, one thing after the other, for the other one who
//! keeps it or not. The words of a document are not asked about: whoever reviews them sees them in
//! the document, beside those from before. If its changes are tracked, they are shown against
//! another version there, and then each line is asked, where both texts are settled.

use folio_format::{
    field_of,
    settle::{Choose, Clash, Side},
};

use super::{
    ASSETS, INFO, States, edits_of, find, forget_edits, is_of_part, is_own, jsons_of, said,
    value_at, value_text,
};
use crate::{
    Change, PartOfDeck,
    folio::{State, TRACKED, TRACKED_INFO},
    json::{JsonChange, JsonEdit},
};
use folio_package::PartKind;

/// What was there, and is as it was in mine, and what they made of it.
fn asked(
    part: &str,
    what: &'static str,
    place: String,
    [was, theirs]: [Option<String>; 2],
) -> Clash {
    Clash {
        part: part.to_owned(),
        what,
        place,
        base: was.clone(),
        mine: was,
        theirs,
        is_alone: true,
    }
}

impl States {
    /// Asks about all that only they did, but for the sheets, which came together before. What is
    /// refused is taken out of `other`.
    pub(super) fn refuse(&self, own: &Change, other: &mut Change, choose: &mut Choose<'_>) {
        // What both changed is mine there, so that the rest is what only they did.
        let mut alone = other.clone();
        self.settle(&mut own.clone(), &mut alone, false, &mut |_| Side::Mine);
        self.refuse_parts(&alone, other, choose);
        self.refuse_jsons(&alone, other, choose);
        self.refuse_files(&alone, other, choose);
    }

    fn refuse_parts(&self, alone: &Change, other: &mut Change, choose: &mut Choose<'_>) {
        let (was, own, now) = (self.base.parts(), self.mine.parts(), self.theirs.parts());
        let name = |part: &folio_package::FolioDocument| Some(part.name().to_owned());
        for part in now.iter().filter(|part| part.kind() != PartKind::Sheet) {
            let id = part.id();
            if find(&was, id).is_some() || find(&own, id).is_some() {
                continue;
            }
            let texts = [None, name(part)];
            if choose(asked(id, "part", part.name().to_owned(), texts)) == Side::Mine {
                for info in [INFO, TRACKED_INFO] {
                    forget_edits(other, info, |edit| is_of_part(edit, id));
                }
                other.texts.remove(id);
                other.texts.remove(&format!("{TRACKED}{id}"));
                other.decks.remove(id);
                other.threads.remove(id);
            }
        }
        for part in was.iter().filter(|part| part.kind() != PartKind::Sheet) {
            let id = part.id();
            let is_gone = find(&now, id).is_none() && find(&own, id).is_some();
            if !is_gone || !edits_of(alone, INFO).any(|edit| is_of_part(edit, id)) {
                continue;
            }
            let texts = [name(part), None];
            if choose(asked(id, "part", part.name().to_owned(), texts)) == Side::Mine {
                forget_edits(other, INFO, |edit| is_of_part(edit, id));
            }
        }
        let is_order = |edit: &JsonEdit| matches!(edit, JsonEdit::Order { .. });
        for name in &jsons_of([alone, other]) {
            // The parts are listed in one order, and the fields in another.
            let place = if name == INFO { "" } else { "fields" };
            if edits_of(alone, name).any(is_order)
                && choose(asked("", "order", place.to_owned(), [None, None])) == Side::Mine
                && let Some(JsonChange::Do(edits)) = other.jsons.get_mut(name)
            {
                edits.retain(|edit| !is_order(edit));
            }
        }
    }

    /// The fields, and what is said of the parts: their names and their pages.
    fn refuse_jsons(&self, alone: &Change, other: &mut Change, choose: &mut Choose<'_>) {
        let (was, now) = (self.base.parts(), self.theirs.parts());
        for name in &jsons_of([alone, other]) {
            if name != INFO && matches!(alone.jsons.get(name), Some(JsonChange::Gone)) {
                let was = self.base.json(name).map(|json| value_text(json.value()));
                if choose(asked("", "file", name.to_owned(), [was, None])) == Side::Mine {
                    other.jsons.remove(name);
                }
                continue;
            }
            let mut paths: Vec<Vec<String>> = Vec::new();
            for (at, _) in edits_of(alone, name).filter_map(said) {
                let is_of_part = name == INFO && at.len() > 2 && at[1] == "parts";
                let path = match is_of_part {
                    // One that is new or gone is asked as a part.
                    true if at.len() == 3 => continue,
                    true if find(&was, &at[2]).is_none() || find(&now, &at[2]).is_none() => {
                        continue;
                    }
                    true => &at[..4],
                    _ if name != INFO => &at[..at.len().min(1)],
                    _ => at,
                };
                // The file goes with the name.
                let is_file = is_of_part && path[3] == "file";
                if !is_file && !paths.iter().any(|there| there == path) {
                    paths.push(path.to_vec());
                }
            }
            for path in paths {
                let last = path.last().map_or("", String::as_str);
                let part = path.get(2).filter(|_| name == INFO);
                let part = part.and_then(|id| find(&now, id));
                let value = |state: &State| {
                    let value = state.json(name)?.value().clone();
                    value_at(&value, &path).map(value_text)
                };
                let texts = [value(&self.base), value(&self.theirs)];
                let clash = match part {
                    Some(part) if last == "name" => {
                        let names = [&was, &now]
                            .map(|parts| find(parts, part.id()).map(|part| part.name().to_owned()));
                        asked(part.id(), "part", part.name().to_owned(), names)
                    }
                    Some(part) => {
                        let place = format!("{}, {last}", part.name());
                        asked(part.id(), "pages", place, texts)
                    }
                    None if name != INFO => asked("", "field", field_of(name, last), texts),
                    None => asked("", "part", last.to_owned(), texts),
                };
                if choose(clash) != Side::Mine {
                    continue;
                }
                let file = (last == "name").then(|| {
                    let mut file = path.clone();
                    *file.last_mut().expect("it has one") = "file".into();
                    file
                });
                forget_edits(other, name, |edit| {
                    said(edit).is_some_and(|(at, _)| {
                        at.starts_with(&path) || file.as_ref().is_some_and(|file| at == file)
                    })
                });
            }
        }
    }

    /// Files that they put in the place of others. A picture that is new or gone is seen where it
    /// is shown.
    fn refuse_files(&self, alone: &Change, other: &mut Change, choose: &mut Choose<'_>) {
        for (name, theirs) in &alone.blobs {
            let was = self.base.blobs.get(name);
            let is_replaced = was.is_some() && theirs.is_some();
            if !is_own(name) || name.starts_with(ASSETS) && !is_replaced {
                continue;
            }
            let texts = [was, theirs.as_ref()].map(|blob| blob.map(super::blob_text));
            if choose(asked("", "file", name.clone(), texts)) == Side::Mine {
                other.blobs.remove(name);
            }
        }
    }

    /// The presentations that only they changed.
    pub(super) fn refuse_decks(&self, own: &Change, other: &mut Change, choose: &mut Choose<'_>) {
        for (id, part) in &mut other.decks {
            let (PartOfDeck::Change(other), false) = (part, own.decks.contains_key(id)) else {
                continue;
            };
            let decks = [&self.base, &self.mine, &self.theirs].map(|state| state.decks.get(id));
            if let [Some(base), Some(mine), Some(theirs)] = decks {
                let mut choose = |clash| {
                    choose(Clash {
                        part: id.clone(),
                        ..clash
                    })
                };
                [_, *other] = base.settle(mine, theirs, true, &mut choose);
            }
        }
    }
}
