//! Who has the folios. The server has rooms, and keeps nothing of its own: a host says who may
//! enter, gives the folio, and keeps what is done in it.

use folio_room::Role;
use serde::{Deserialize, Serialize};

/// Somebody that the host lets in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guest {
    /// Always the same for the same person.
    pub account: String,
    pub name: String,
    pub role: Role,
    /// What lets them in the next times, also after the first ticket is no good any more.
    pub pass: String,
}

/// A folio that nobody else has a room for now.
#[derive(Clone, Debug, Default)]
pub struct Opened {
    /// Says that the room is this server's. Every call has it, so that another server that
    /// took the room over is not disturbed by the first one.
    pub lease: String,
    /// The name of the folio, for its window.
    pub title: String,
    /// The folio as it was last saved.
    pub package: Vec<u8>,
    /// What a room left behind that did not end well, with what was done after it.
    pub checkpoint: Option<Vec<u8>>,
    pub journal: Vec<u8>,
    /// What the last room gave when it closed.
    pub memory: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// They may not do that.
    Denied,
    /// There is no such folio.
    Gone,
    /// Another server has the room.
    Lost,
    /// It may work later.
    Later(String),
}

pub type Result<T> = std::result::Result<T, Trouble>;

/// All of it can wait for a disk or a network. A room calls one at a time, in order.
pub trait Host: Send + Sync + 'static {
    /// Who a ticket or a pass is of, in a room.
    fn admit(&self, room: &str, ticket: &str) -> Result<Guest>;

    fn open(&self, room: &str) -> Result<Opened>;

    /// Keeps the lease, and says what these people may do now: `None` is nothing.
    fn renew(&self, room: &str, lease: &str, accounts: &[String]) -> Result<Vec<Option<Role>>>;

    /// A file of the folio that came since it was saved.
    fn file(&self, room: &str, hash: &str) -> Result<Vec<u8>>;

    fn put_file(&self, room: &str, lease: &str, hash: &str, bytes: &[u8]) -> Result<()>;

    /// Adds to the journal. It is on a disk when this is over.
    fn append(&self, room: &str, lease: &str, records: &[u8]) -> Result<()>;

    /// A state that has everything until now: the journal begins again after it.
    fn checkpoint(&self, room: &str, lease: &str, state: &[u8]) -> Result<()>;

    /// A new version of the folio, by these people.
    fn save(&self, room: &str, lease: &str, package: &[u8], by: &[Author]) -> Result<()>;

    /// Nobody is there and all is saved. `memory` is for the next room of the folio, for as long
    /// as somebody may come back with something that they did without a connection: it says what
    /// the folio has of everybody. Without it they come back too, and something can be there
    /// twice.
    fn close(&self, room: &str, lease: &str, memory: &[u8]) -> Result<()>;

    /// The rooms that did not end well, to save what is in them.
    fn left_open(&self) -> Result<Vec<String>>;
}

/// Somebody who did something since the last version.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Author {
    pub account: String,
    pub name: String,
}
