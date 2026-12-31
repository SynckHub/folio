//! The folio of a room on its server, which puts what everybody does in one order.

use std::collections::VecDeque;

use chrono::DateTime;
use folio_package::Author;

use crate::{
    At, Blob, Change, Folio, Made, Place, Refusal, Revision, Role, Site, State, Submit, TextChange,
    digest, folio::Typed, threads,
};

/// How many states an app can be behind before it needs the whole folio.
const STATES: usize = 1024;

pub struct Room {
    folio: Folio,
    revision: Revision,
    /// The last changes, each with the state before it.
    past: VecDeque<(State, Made)>,
}

/// Who does something, and when.
#[derive(Clone, Copy)]
pub struct By<'a> {
    pub site: Site,
    pub name: &'a str,
    pub role: Role,
    /// In RFC 3339.
    pub at: &'a str,
}

impl Room {
    pub fn new(folio: Folio, revision: Revision) -> Self {
        Self {
            folio,
            revision,
            past: VecDeque::new(),
        }
    }

    pub fn folio(&mut self) -> &mut Folio {
        &mut self.folio
    }

    pub fn state(&self) -> &State {
        self.folio.state()
    }

    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// The changes since a revision, if they are all known.
    pub fn since(&self, revision: Revision) -> Option<impl Iterator<Item = &Made>> {
        let behind = usize::try_from(self.revision.checked_sub(revision)?).ok()?;
        let first = self.past.len().checked_sub(behind)?;
        Some(self.past.iter().skip(first).map(|(_, made)| made))
    }

    /// The state of a revision, if it is known.
    fn at(&self, revision: Revision) -> Option<&State> {
        let behind = usize::try_from(self.revision.checked_sub(revision)?).ok()?;
        if behind == 0 {
            return Some(self.folio.state());
        }
        let index = self.past.len().checked_sub(behind)?;
        Some(&self.past[index].0)
    }

    /// Whether the room can take something that was made against this revision.
    pub fn knows(&self, revision: Revision) -> bool {
        self.at(revision).is_some()
    }

    /// Whether the files of a change are here, as it says. `take` does not look at that.
    pub fn has_files(&self, change: &Change) -> bool {
        change.blobs().all(|blob| {
            let bytes = self.folio.bytes(&blob.hash);
            bytes.is_some_and(|bytes| bytes.len() as u64 == blob.size)
        })
    }

    /// Puts what somebody did after all that there is.
    pub fn take(&mut self, submit: Submit, by: &By) -> Result<(Made, Option<Place>), Refusal> {
        // One that does nothing would only take the place of the others in the past.
        if submit.change.is_empty() {
            return Err(Refusal::Broken);
        }
        let is_tracked = self.folio.is_tracked();
        if !by.role.allows(&submit.change) || by.role == Role::Suggest && !is_tracked {
            return Err(Refusal::Role);
        }
        let base = self.at(submit.base).ok_or(Refusal::Broken)?;
        if !base.fits(&submit.change) {
            return Err(Refusal::Broken);
        }
        if submit.change.sheets.is_too_large() {
            return Err(Refusal::TooLarge);
        }
        let behind = (self.revision - submit.base) as usize;
        let first = self.past.len() - behind;
        let mut change = submit.change;
        let mut place = submit.place;
        // The place is in the state after their change, so it goes over each of the others that
        // passed it.
        for index in first..self.past.len() {
            let (base, theirs) = &self.past[index];
            let now = match self.past.get(index + 1) {
                Some((state, _)) => state,
                None => &self.folio.state().clone(),
            };
            let (base, theirs) = (base.clone(), theirs.change.clone());
            let now = now.clone();
            let mine = self.folio.rebase(&base, &theirs, &change, &now);
            place = place.and_then(|place| over(place, &theirs, &change));
            change = mine;
        }
        let before = self.folio.state().clone();
        if !before.fits(&change) {
            return Err(Refusal::Broken);
        }
        // What others wrote is looked at as it is now, and not as it was when they began.
        let mut threads = change.threads.iter();
        let is_own = threads
            .all(|(id, change)| threads::is_by(change, &before.threads(id), by.name))
            && change.sheets.is_by(by.name, self.folio.book());
        if by.role < Role::Edit && !is_own {
            return Err(Refusal::Role);
        }
        self.folio.set_author(author(by.name, by.at));
        if !self.folio.receive(&change) {
            self.folio.go_back_to(&before);
            return Err(Refusal::Broken);
        }
        if self.folio.is_too_large() {
            self.folio.go_back_to(&before);
            return Err(Refusal::TooLarge);
        }
        if self.folio.check_after(&change).is_err() {
            self.folio.go_back_to(&before);
            return Err(Refusal::Broken);
        }
        let place = place.filter(|place| place.is_small() && self.folio.state().has(place));
        let made = Made {
            revision: self.revision + 1,
            site: by.site,
            number: submit.number,
            by: by.name.to_owned(),
            at: by.at.to_owned(),
            change,
        };
        self.push(before, made.clone());
        Ok((made, place))
    }

    fn push(&mut self, before: State, made: Made) {
        self.revision = made.revision;
        self.past.push_back((before, made));
        if self.past.len() > STATES {
            self.past.pop_front();
        }
    }

    /// The files that the last change took out of the folio.
    pub fn files_gone(&self) -> Vec<Blob> {
        let Some((before, made)) = self.past.back() else {
            return Vec::new();
        };
        let changed = made.change.files();
        let gone = changed.filter_map(|name| before.blobs().get(name));
        gone.cloned().collect()
    }

    /// Does again what a journal says that was done.
    pub fn replay(&mut self, made: Made) {
        self.folio.set_author(author(&made.by, &made.at));
        let before = self.folio.state().clone();
        self.folio.receive(&made.change);
        self.push(before, made);
    }

    /// What the server itself does, such as making the documents follow the sheets.
    pub fn follow(&mut self, by: &By, work: impl FnOnce(&mut Folio) -> Change) -> Option<Made> {
        let change = work(&mut self.folio);
        if change.is_empty() {
            return None;
        }
        let submit = Submit {
            number: 0,
            base: self.revision,
            change,
            place: None,
        };
        self.take(submit, by).ok().map(|(made, _)| made)
    }

    /// Where a place of a revision is now.
    pub fn place_now(&mut self, place: &Place, revision: Revision) -> Option<Place> {
        let from = self.at(revision)?.clone();
        let since: Vec<Typed> = self
            .since(revision)?
            .map(|made| {
                let texts = made.change.texts.iter();
                let edits = texts.filter_map(|(id, one)| match one {
                    TextChange::Edit(edits) => Some((id.clone(), edits.clone())),
                    TextChange::New(_) => None,
                });
                edits.collect()
            })
            .collect();
        let to = self.folio.state().clone();
        self.folio.moved_place(place, &from, &since, &to)
    }
}

/// Who made a change, for the versions that show who changed what.
pub(crate) fn author(name: &str, at: &str) -> Option<Author> {
    let time = DateTime::parse_from_rfc3339(at).ok()?;
    Author::new(name, time.to_utc())
}

/// The digest of a change that is in the folio, for who made it.
pub fn digest_of(made: &Made) -> String {
    digest(&made.change)
}

/// A place in the text after `mine`, once `theirs` came before it.
fn over(mut place: Place, theirs: &Change, mine: &Change) -> Option<Place> {
    let Some(At::Text(selections)) = &mut place.at else {
        return Some(place);
    };
    let Some(TextChange::Edit(theirs)) = theirs.texts.get(&place.part) else {
        return Some(place);
    };
    let theirs = match mine.texts.get(&place.part) {
        Some(TextChange::Edit(mine)) => folio_format::edits::transform(theirs, mine),
        _ => theirs.clone(),
    };
    for (from, to) in selections {
        for at in [from, to] {
            *at = folio_format::edits::relocate(&theirs, *at, false);
        }
    }
    Some(place)
}
