//! What several people do to one folio at the same time, in one order for all of them. There is
//! no network and no file here: a server has a [`Room`] and an app has a [`Replica`]. Where the
//! server cannot read the folio, every app has an [`Ordered`] room too.

mod assets;
mod folio;
mod follow;
mod json;
mod merge;
mod order;
mod replica;
mod room;
mod sheets;
mod text;
mod threads;
pub mod wire;

pub use folio::{Blob, Change, Checks, Copy, Folio, PartOfDeck, State, TextChange};
pub use follow::Follower;
pub use json::{Json, JsonChange, JsonEdit};
pub use merge::{Merged, Reviewed, merge, review, without_unused};
pub use order::{Checkpoint, Entry, Numbers, Ordered, RULES, Seq};
pub use replica::{Differs, Kept, Replica};
pub use room::{By, Room, digest_of};
pub use sheets::Beside;
pub use text::edits_between;
pub use threads::{ThreadChange, ThreadsChange};
pub use wire::{
    At, Closed, Made, Person, Place, Refusal, Revision, Role, Seat, Site, Submit, ToApp, ToRoom,
    Welcome,
};

/// A short number that says whether two people have the same change.
fn digest(change: &Change) -> String {
    let json = serde_json::to_vec(change).expect("a change is plain values");
    Blob::of(&json).hash[..16].to_owned()
}
