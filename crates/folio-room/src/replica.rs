//! The folio of a room in an app. What the person does shows at once, and waits here until the
//! server put it in the order that everybody has. When something of somebody else comes first,
//! what waits is done again after it.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use folio_format::{
    Fields,
    commands::Edit,
    edits::{compose, difference, transform},
};
use folio_package::{Author, CommentThread, Entries};
use serde::{Deserialize, Serialize};

use slide_format::Deck;

use crate::{
    Change, Checks, Copy, Folio, Made, PartOfDeck, Place, Revision, Role, Site, State, Submit,
    TextChange, digest, folio::Typed, json::Json, room::author, text::edits_between, threads,
};

/// The change is not in the room as it is here. Only an error in the program can do that, and
/// the whole folio has to come again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Differs;

pub struct Replica {
    /// As the person sees it.
    folio: Folio,
    site: Site,
    /// The name of the person.
    name: String,
    /// The last state that everybody has or will have.
    confirmed: State,
    revision: Revision,
    /// What was sent and not taken yet. There is one at most.
    sent: Option<Sent>,
    /// What was typed after that.
    typed: Typed,
    /// Whether something may wait to be sent.
    is_changed: bool,
    number: u64,
    /// What sending it made different in the sheets here, which the window does not know yet.
    settled: Change,
    /// The state that a file had, until the room says what it knows of that.
    kept: Option<State>,
}

struct Sent {
    number: u64,
    change: Change,
    /// The state after it.
    after: State,
}

/// What somebody did between two states, which waits until the room said what it has.
pub struct Later(State, State);

/// All of it for a file, to go on another day.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kept {
    pub site: Site,
    pub revision: Revision,
    pub number: u64,
    pub copy: Copy,
    pub sent: Option<Change>,
    pub waiting: Change,
}

impl Replica {
    pub fn new(copy: &Copy, revision: Revision, site: Site) -> io::Result<Self> {
        let folio = Folio::from_copy(copy, site)?;
        Ok(Self {
            confirmed: folio.state().clone(),
            folio,
            site,
            name: String::new(),
            revision,
            sent: None,
            typed: Typed::new(),
            is_changed: false,
            number: 0,
            settled: Change::default(),
            kept: None,
        })
    }

    /// The name that the changes of this person have.
    pub fn set_name(&mut self, name: &str) {
        name.clone_into(&mut self.name);
    }

    /// The next change of the folio is by this person.
    fn sign(&mut self) {
        self.folio.set_author(Author::now(&self.name));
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

    /// The last state that the room said that it has.
    pub fn confirmed(&self) -> &State {
        &self.confirmed
    }

    /// Whether the state of a revision has these numbers. If it is not the one that is here now,
    /// nobody can say.
    pub fn is_as(&mut self, revision: Revision, checks: &Checks) -> bool {
        if revision != self.revision {
            return true;
        }
        let shown = self.state().clone();
        self.folio.go_back_to(&self.confirmed);
        let is_same = self.folio.checks() == *checks;
        self.folio.go_back_to(&shown);
        is_same
    }

    /// Whether the server has all that was done here.
    pub fn is_settled(&mut self) -> bool {
        self.sent.is_none() && self.waiting().is_empty()
    }

    fn base(&self) -> &State {
        self.sent
            .as_ref()
            .map_or(&self.confirmed, |sent| &sent.after)
    }

    // What the person does --------------------------------------------------------

    /// They edited a document: these are the places as it was before.
    pub fn edit_text(&mut self, id: &str, edits: &[Edit]) -> bool {
        self.sign();
        let is_there = self.folio.edit_text(id, edits);
        if is_there {
            self.type_in(id, edits);
        }
        is_there
    }

    /// The same, for an editor that has this text now. `guess` is what was typed since the text
    /// that shows here, if the editor knows.
    pub fn take_text(&mut self, id: &str, new: &str, guess: Vec<Edit>) -> bool {
        let Some(old) = self.state().text(id) else {
            return false;
        };
        let edits = edits_between(&old, new, guess);
        !edits.is_empty() && self.edit_text(id, &edits)
    }

    fn type_in(&mut self, id: &str, edits: &[Edit]) {
        let typed = self.typed.entry(id.to_owned()).or_default();
        *typed = compose(typed, edits);
        self.is_changed = true;
    }

    /// They did something, against the state that shows now.
    pub fn change(&mut self, change: &Change) {
        self.sign();
        self.folio.receive(change);
        for (id, one) in &change.texts {
            if let TextChange::Edit(edits) = one {
                self.type_in(id, edits);
            }
        }
        self.is_changed = true;
    }

    /// They changed a presentation, which was made from the one that shows now.
    pub fn take_deck(&mut self, id: &str, new: &Deck) -> Change {
        let mut change = Change::default();
        if let Some(deck) = self.state().deck(id) {
            let difference = deck.difference(new);
            if !difference.is_empty() {
                let difference = PartOfDeck::Change(difference);
                change.decks.insert(id.to_owned(), difference);
                self.change(&change);
            }
        }
        change
    }

    /// They changed the fields, which they had from the state that shows now.
    pub fn take_fields(&mut self, new: &Fields) -> Change {
        let change = Change {
            jsons: Json::fields_since(&self.state().jsons, new),
            ..Change::default()
        };
        if !change.jsons.is_empty() {
            self.change(&change);
        }
        change
    }

    /// They commented in a part. The threads were made from those that show now.
    pub fn take_threads(&mut self, id: &str, new: &[CommentThread]) -> Change {
        let mut change = Change::default();
        let difference = threads::difference(&self.state().threads(id), new);
        if !difference.is_empty() {
            change.threads.insert(id.to_owned(), difference);
            self.change(&change);
        }
        change
    }

    /// A program wrote the package, after it had been written for it as it was in `base`.
    pub fn take_entries(
        &mut self,
        base: &State,
        entries: &Entries,
        role: Role,
    ) -> io::Result<Change> {
        let wrote = self.read_entries(base, entries)?;
        self.take_state(base, &wrote, role)
    }

    /// What a program wrote, as a state. Whatever it writes next is against this one.
    pub fn read_entries(&mut self, base: &State, entries: &Entries) -> io::Result<State> {
        let shown = self.state().clone();
        self.folio.go_back_to(base);
        let read = self.folio.take_entries(entries);
        let wrote = self.state().clone();
        self.folio.go_back_to(&shown);
        read.map(|()| wrote)
    }

    /// Takes what a program did between two states. What was done here since then stays. Gives
    /// what differs here now. What the person may not do is not taken.
    pub fn take_state(&mut self, base: &State, wrote: &State, role: Role) -> io::Result<Change> {
        let shown = self.state().clone();
        self.folio.go_back_to(wrote);
        let mut change = self.folio.difference(base, &Typed::new());
        self.folio.go_back_to(&shown);
        if change.is_empty() {
            return Ok(change);
        }
        let since = self.folio.texts_since(base, &self.typed);
        // What a command of this app wrote together with its windows is here already.
        let is_here = |id: &String| wrote.words(id) == shown.words(id);
        change.texts.retain(|id, _| !is_here(id));
        change.decks.retain(|id, _| !is_here(id));
        let change = self.folio.rebase(base, &since, &change, &shown);
        if !role.allows(&change) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.change(&change);
        Ok(self.folio.difference(&shown, &edits_of(&change)))
    }

    /// What was done since the last that was sent.
    fn waiting(&mut self) -> Change {
        if !self.is_changed {
            return Change::default();
        }
        let base = self.base().clone();
        let change = self.folio.difference(&base, &self.typed);
        self.is_changed = !change.is_empty();
        if !self.is_changed {
            self.typed.clear();
        }
        change
    }

    // What the server says --------------------------------------------------------

    /// What to send now, if there is something and nothing is on its way.
    pub fn submit(&mut self) -> Option<Submit> {
        if self.sent.is_some() {
            return None;
        }
        let change = self.waiting();
        if change.is_empty() {
            return None;
        }
        let base = self.confirmed.clone();
        self.sign();
        let shown = self.state().clone();
        self.folio.at_once(&base, &change);
        if !change.sheets.is_empty() {
            self.settled.sheets = self.folio.sheets_since(&shown);
        }
        self.number += 1;
        self.sent = Some(Sent {
            number: self.number,
            change,
            after: self.state().clone(),
        });
        self.typed.clear();
        self.is_changed = false;
        self.sent_again()
    }

    /// What differs here since something was sent, as everybody has it the way it was sent.
    pub fn settled(&mut self) -> Option<Change> {
        let settled = std::mem::take(&mut self.settled);
        (!settled.is_empty()).then_some(settled)
    }

    /// What was sent and may not have arrived. If others did all of it meanwhile, nothing of it is
    /// left to send.
    pub fn sent_again(&mut self) -> Option<Submit> {
        if let Some(sent) = self.sent.take_if(|sent| sent.change.is_empty()) {
            self.confirmed = sent.after;
        }
        self.sent.as_ref().map(|sent| Submit {
            number: sent.number,
            base: self.revision,
            change: sent.change.clone(),
            place: None,
        })
    }

    /// Something is in the folio of everybody. Gives what differs here since, for whoever shows
    /// it.
    pub fn made(&mut self, made: &Made) -> Change {
        if made.revision <= self.revision {
            return Change::default();
        }
        if made.site == self.site && self.is_sent(made.number) {
            _ = self.taken(made.number, made.revision, None);
            return Change::default();
        }
        self.revision = made.revision;
        let news = |folio: &mut Folio| {
            folio.set_author(author(&made.by, &made.at));
            folio.receive(&made.change);
        };
        self.come(news, Some(&made.change))
    }

    fn is_sent(&self, number: u64) -> bool {
        self.sent.as_ref().is_some_and(|sent| sent.number == number)
    }

    /// The whole folio came again, as it is at this revision. It has what was done here until
    /// the change with the number `last`, if the room still knows that.
    pub fn renew(
        &mut self,
        copy: &Copy,
        revision: Revision,
        last: Option<u64>,
    ) -> io::Result<Change> {
        // It can be read, before anything changes.
        let mut new = Folio::from_copy(copy, self.site)?;
        let is_in = match (&self.sent, last) {
            (None, _) => false,
            (Some(sent), Some(last)) => sent.number <= last,
            // The room forgot who was there, and whether what was sent came before that, nobody
            // says. It did only if the folio is nearer to the state after it by all of what was
            // sent: something twice is better than something lost.
            (Some(sent), None) => {
                let (before, after) = (self.confirmed.clone(), sent.after.clone());
                let new = texts(&mut new)?;
                let shows = self.state().clone();
                self.folio.go_back_to(&after);
                let sent = texts(&mut self.folio);
                self.folio.go_back_to(&shows);
                let size = self.distance(&before, &sent?)?;
                self.distance(&after, &new)? + size <= self.distance(&before, &new)?
            }
        };
        if let Some(sent) = self.sent.take_if(|_| is_in) {
            self.confirmed = sent.after;
        }
        self.revision = revision;
        Ok(self.come(
            |folio| folio.take_copy(copy).expect("it was read before"),
            None,
        ))
    }

    /// How many bytes differ between a state and these texts.
    fn distance(&mut self, from: &State, to: &BTreeMap<String, String>) -> io::Result<usize> {
        let shown = self.state().clone();
        self.folio.go_back_to(from);
        let from = texts(&mut self.folio);
        self.folio.go_back_to(&shown);
        let from = from?;
        let nothing = String::new();
        let names: BTreeSet<&String> = from.keys().chain(to.keys()).collect();
        let differences = names.into_iter().map(|name| {
            let old = from.get(name).unwrap_or(&nothing);
            let new = to.get(name).unwrap_or(&nothing);
            match old == new {
                true => 0,
                false => size(old, new),
            }
        });
        Ok(differences.sum())
    }

    /// The confirmed state gets something new, and what waits is done again after it.
    fn come(&mut self, news: impl FnOnce(&mut Folio), theirs: Option<&Change>) -> Change {
        let waiting = self.waiting();
        if self.sent.is_none() && waiting.is_empty() {
            let before = self.state().clone();
            news(&mut self.folio);
            self.confirmed = self.state().clone();
            return match theirs {
                Some(theirs) => theirs.clone(),
                None => self.folio.difference(&before, &Typed::new()),
            };
        }
        let shown = self.state().clone();
        let old = std::mem::replace(&mut self.confirmed, shown.clone());
        self.folio.go_back_to(&old);
        news(&mut self.folio);
        self.confirmed = self.state().clone();
        self.sign();
        let known = theirs.cloned();
        let mut theirs = known.unwrap_or_else(|| self.folio.texts_since(&old, &Typed::new()));
        let mut base = old;
        if let Some(mut sent) = self.sent.take() {
            let now = self.confirmed.clone();
            let change = self.folio.rebase(&base, &theirs, &sent.change, &now);
            self.folio.receive(&change);
            let guess = passed(&theirs, &sent.change);
            theirs = self.folio.texts_since(&sent.after, &guess);
            base = std::mem::replace(&mut sent.after, self.state().clone());
            sent.change = change;
            self.sent = Some(sent);
        }
        if !waiting.is_empty() {
            let now = self.state().clone();
            let change = self.folio.rebase(&base, &theirs, &waiting, &now);
            self.folio.receive(&change);
            self.typed = edits_of(&change);
            self.is_changed = true;
        }
        self.folio.difference(&shown, &passed(&theirs, &waiting))
    }

    /// The server took what was sent.
    pub fn taken(
        &mut self,
        number: u64,
        revision: Revision,
        said: Option<&str>,
    ) -> Result<(), Differs> {
        let Some(sent) = self.sent.take_if(|sent| sent.number == number) else {
            return Ok(());
        };
        self.confirmed = sent.after;
        self.revision = revision;
        match said {
            Some(said) if *said != digest(&sent.change) => Err(Differs),
            _ => Ok(()),
        }
    }

    /// The server did not take what was sent. It goes, with what was done after it, and comes
    /// back as a change of its own to keep it elsewhere. Gives what differs here since.
    pub fn refused(&mut self, number: u64) -> Option<Change> {
        self.sent.take_if(|sent| sent.number == number)?;
        let shown = self.state().clone();
        self.folio.go_back_to(&self.confirmed);
        self.typed.clear();
        self.is_changed = false;
        Some(self.folio.difference(&shown, &Typed::new()))
    }

    /// Where a place that somebody else has in the confirmed state is here.
    pub fn place_here(&mut self, place: &Place) -> Option<Place> {
        let to = self.state().clone();
        let mut changes = Vec::new();
        if let Some(sent) = &self.sent {
            changes.push(edits_of(&sent.change));
        }
        changes.push(self.typed.clone());
        let from = self.confirmed.clone();
        self.folio.moved_place(place, &from, &changes, &to)
    }

    // Files -----------------------------------------------------------------------

    pub fn keep(&mut self) -> io::Result<Kept> {
        let waiting = self.waiting();
        let shown = self.state().clone();
        self.folio.go_back_to(&self.confirmed);
        let copy = self.folio.copy();
        self.folio.go_back_to(&shown);
        Ok(Kept {
            site: self.site,
            revision: self.revision,
            number: self.number,
            copy: copy?,
            sent: self.sent.as_ref().map(|sent| sent.change.clone()),
            waiting,
        })
    }

    pub fn from_kept(kept: &Kept) -> io::Result<Self> {
        let mut replica = Self::new(&kept.copy, kept.revision, kept.site)?;
        replica.number = kept.number;
        if let Some(change) = &kept.sent {
            replica.folio.receive(change);
            replica.sent = Some(Sent {
                number: kept.number,
                change: change.clone(),
                after: replica.state().clone(),
            });
        }
        replica.change(&kept.waiting);
        replica.kept = Some(replica.state().clone());
        Ok(replica)
    }

    /// The room has changes with these numbers already. If a file from before does not know one,
    /// what waited in it went with that. Gives what differs here since. What was done after the
    /// file was read, the room does not have: it comes back with `do_later` once all that the room
    /// has is here.
    pub fn count_from(&mut self, last: u64) -> (Change, Option<Later>) {
        let kept = self.kept.take();
        if last <= self.number {
            return (Change::default(), None);
        }
        self.number = last;
        let shown = self.state().clone();
        let base = self.base().clone();
        self.folio.go_back_to(&base);
        self.typed.clear();
        self.is_changed = false;
        let gone = self.folio.difference(&shown, &Typed::new());
        (gone, kept.map(|kept| Later(kept, shown)))
    }

    /// Does what was done in a file after it was read. Gives what differs here since.
    pub fn do_later(&mut self, Later(from, to): &Later) -> Change {
        self.take_state(from, to, Role::Edit)
            .expect("who edits may do all")
    }

    /// Somebody who comes back after the room forgot them gets another number, and what they
    /// did there is new.
    pub fn set_site(&mut self, site: Site) {
        self.site = site;
        self.number = 0;
        if let Some(sent) = &mut self.sent {
            self.number = 1;
            sent.number = 1;
        }
        self.folio.set_site(site);
    }
}

/// How many bytes differ.
fn size(old: &str, new: &str) -> usize {
    let edits = difference(old, new);
    let edits = edits.iter();
    edits.map(|(range, new)| range.len() + new.len()).sum()
}

/// Everything in a folio that is text, by its name in the package.
fn texts(folio: &mut Folio) -> io::Result<BTreeMap<String, String>> {
    Ok(folio.copy()?.entries)
}

fn edits_of(change: &Change) -> Typed {
    let texts = change.texts.iter();
    let edits = texts.filter_map(|(id, one)| match one {
        TextChange::Edit(edits) => Some((id.clone(), edits.clone())),
        TextChange::New(_) => None,
    });
    edits.collect()
}

/// The edits of `theirs` in the texts that `mine` left, which is right unless both met.
fn passed(theirs: &Change, mine: &Change) -> BTreeMap<String, Vec<Edit>> {
    let mine = edits_of(mine);
    let mut passed = edits_of(theirs);
    for (id, edits) in &mut passed {
        if let Some(mine) = mine.get(id) {
            *edits = transform(edits, mine);
        }
    }
    passed
}
