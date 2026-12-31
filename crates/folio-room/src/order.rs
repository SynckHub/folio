//! A room that every app runs for itself, because the server that puts what everybody does in one
//! order cannot read it. All take the same entries in the same order with the same rules, so all
//! have the same folio.

use std::{
    collections::{BTreeMap, VecDeque},
    io,
    panic::{AssertUnwindSafe, catch_unwind},
};

use serde::{Deserialize, Serialize};

use crate::{Blob, By, Copy, Folio, Follower, Made, Place, Revision, Role, Room, Site, Submit};

/// The number of the rules by which a change goes into a folio. People with other rules cannot be
/// in one room. It has to change with any result: `tests/order.rs` says when.
pub const RULES: u32 = 2;

/// The place of an entry in the order, from 1.
pub type Seq = u64;

/// How many places are known behind the last. A server lets an app be 1024 behind.
const PLACES: usize = 1025;

/// Something that somebody did, at its place in the order.
pub struct Entry<'a> {
    pub seq: Seq,
    pub site: Site,
    /// It is what the documents show of the sheets, and not of a person.
    pub follows: bool,
    pub number: u64,
    /// The last place that its app had heard.
    pub base: Seq,
    /// The name of the person, and when, in RFC 3339: the same for everybody.
    pub name: &'a str,
    pub at: &'a str,
    /// Nothing if nobody can read it.
    pub submit: Option<Submit>,
}

/// The last changes of somebody.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Numbers {
    /// The last that has a place in the order, and the last that did something.
    pub heard: u64,
    pub done: u64,
}

/// All that an app needs to go on from a place in the order.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Checkpoint {
    pub revision: Revision,
    pub copy: Copy,
    pub seats: BTreeMap<Site, Numbers>,
}

pub struct Ordered {
    room: Room,
    follower: Follower,
    heard: Seq,
    /// The revision at each of the last places. What did nothing has that of the place before.
    revisions: VecDeque<(Seq, Revision)>,
    seats: BTreeMap<Site, Numbers>,
    /// The last place at which the documents followed, and the last one that did something.
    followed: Seq,
    changed: Seq,
    /// The documents may show something that is not watched yet.
    is_unwatched: bool,
}

impl Ordered {
    /// A room that nobody was in. Its documents show what the sheets have now.
    pub fn new(folio: Folio) -> Self {
        let mut own = Self::at(folio, 0, 0, BTreeMap::new());
        if let Some(submit) = own.follow() {
            own.folio().receive(&submit.change);
            own.follower.followed(own.room.folio());
        }
        own
    }

    pub fn open(checkpoint: &Checkpoint, at: Seq) -> io::Result<Self> {
        let folio = Folio::from_copy(&checkpoint.copy, 0)?;
        let seats = checkpoint.seats.clone();
        Ok(Self::at(folio, checkpoint.revision, at, seats))
    }

    fn at(
        mut folio: Folio,
        revision: Revision,
        heard: Seq,
        seats: BTreeMap<Site, Numbers>,
    ) -> Self {
        let mut follower = Follower::default();
        follower.watch(&mut folio);
        Self {
            room: Room::new(folio, revision),
            follower,
            heard,
            revisions: [(heard, revision)].into(),
            seats,
            followed: 0,
            changed: 0,
            is_unwatched: false,
        }
    }

    pub fn room(&mut self) -> &mut Room {
        &mut self.room
    }

    pub fn folio(&mut self) -> &mut Folio {
        self.room.folio()
    }

    pub fn revision(&self) -> Revision {
        self.room.revision()
    }

    /// The last place that was heard.
    pub fn heard(&self) -> Seq {
        self.heard
    }

    /// The last place since the checkpoint at which the folio changed, or 0.
    pub fn changed(&self) -> Seq {
        self.changed
    }

    pub fn numbers(&self, site: Site) -> Numbers {
        self.seats.get(&site).copied().unwrap_or_default()
    }

    /// The last place at which the folio was at this revision.
    pub fn place_of(&self, revision: Revision) -> Option<Seq> {
        let mut places = self.revisions.iter().rev();
        places
            .find(|(_, one)| *one == revision)
            .map(|(seq, _)| *seq)
    }

    fn revision_at(&self, seq: Seq) -> Option<Revision> {
        let first = self.revisions.front()?.0;
        let index = usize::try_from(seq.checked_sub(first)?).ok()?;
        self.revisions.get(index).map(|(_, revision)| *revision)
    }

    fn go_to(&mut self, seq: Seq) {
        self.heard = seq;
        self.revisions.push_back((seq, self.room.revision()));
        if self.revisions.len() > PLACES {
            self.revisions.pop_front();
        }
    }

    /// Whether this is the next one.
    pub fn is_next(&self, seq: Seq) -> bool {
        seq == self.heard + 1
    }

    /// A place in the order after which nothing older comes. It does nothing.
    pub fn barrier(&mut self, seq: Seq) {
        self.go_to(seq);
    }

    /// Takes the next entry. What makes no sense does nothing, and does so for everybody.
    pub fn take(&mut self, entry: Entry) -> Option<(Made, Option<Place>)> {
        let Entry { seq, site, .. } = entry;
        if !entry.follows {
            self.seats.entry(site).or_default().heard = entry.number;
        }
        let (follows, number) = (entry.follows, entry.number);
        let done = self.done(entry);
        self.go_to(seq);
        if done.is_some() {
            self.changed = seq;
            match follows {
                true => {
                    self.followed = seq;
                    self.follower.followed(self.room.folio());
                    self.is_unwatched = false;
                }
                false => self.seats.entry(site).or_default().done = number,
            }
        }
        done
    }

    fn done(&mut self, entry: Entry) -> Option<(Made, Option<Place>)> {
        let submit = entry.submit?;
        let is_right = self.revision_at(entry.base) == Some(submit.base)
            && submit.number == entry.number
            // Two apps, one after the other, can have seen that the same has to follow.
            && !(entry.follows && self.followed > entry.base);
        if !is_right {
            return None;
        }
        let change = &submit.change;
        if self.is_unwatched && !change.sheets.is_empty() {
            self.follower.watch(self.room.folio());
            self.is_unwatched = false;
        }
        self.is_unwatched |=
            !change.texts.is_empty() || !change.decks.is_empty() || !change.jsons.is_empty();
        let by = By {
            site: if entry.follows { 0 } else { entry.site },
            name: if entry.follows { "" } else { entry.name },
            role: Role::Edit,
            at: entry.at,
        };
        let before = self.room.state().clone();
        match catch_unwind(AssertUnwindSafe(|| self.room.take(submit, &by))) {
            Ok(taken) => taken.ok(),
            Err(_) => {
                eprintln!("an entry of {} could not be taken", entry.site);
                self.room.folio().go_back_to(&before);
                None
            }
        }
    }

    /// What the documents have to show of the sheets, if it differs from what they show. Every app
    /// asks some time after a change, so that each knows where the last one was. One of them sends
    /// it.
    pub fn follow(&mut self) -> Option<Submit> {
        let change = self.follower.change(self.room.folio());
        if change.is_empty() {
            self.follower.followed(self.room.folio());
            self.is_unwatched = false;
            return None;
        }
        Some(Submit {
            number: 0,
            base: self.room.revision(),
            change,
            place: None,
        })
    }

    /// The folio at the place that was heard last. Not while something has to follow, for nobody
    /// would know that from it.
    pub fn checkpoint(&mut self) -> io::Result<Option<Checkpoint>> {
        if self.follow().is_some() {
            return Ok(None);
        }
        Ok(Some(Checkpoint {
            revision: self.room.revision(),
            copy: self.room.folio().copy()?,
            seats: self.seats.clone(),
        }))
    }

    /// A short word for the whole folio, the same for everybody who has the same.
    pub fn digest(&mut self) -> String {
        let checks = self.room.folio().checks();
        let json = serde_json::to_vec(&checks).expect("plain values");
        Blob::of(&json).hash[..32].to_owned()
    }
}
