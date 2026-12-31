//! What a server and an app say to each other.

use std::io::{self, Read, Write};

use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Change, Checks, Copy};

/// Both ends must speak the same.
pub const PROTOCOL: u32 = 1;

/// The number of somebody in a room, which nobody else ever has there. Zero is the server, that
/// makes the documents follow the sheets.
pub type Site = u32;

/// How many changes the folio of a room had.
pub type Revision = u64;

/// What somebody may do. Each may do what those before it may.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    View,
    Comment,
    /// Edits documents, with every change tracked.
    Suggest,
    Edit,
}

impl Role {
    /// Whether somebody with this role may do this. What a comment says is looked at apart.
    pub fn allows(self, change: &Change) -> bool {
        change.is_empty()
            || match self {
                Self::View => false,
                Self::Comment => change.is_comments(),
                Self::Suggest => change.is_suggestions(),
                Self::Edit => true,
            }
    }

    /// The largest message of somebody with this role, in JSON. One with more is refused before
    /// it is sent, and a server does not read it.
    pub fn largest(self) -> usize {
        match self {
            Self::View | Self::Comment => 256 << 10,
            Self::Suggest => 4 << 20,
            Self::Edit => 32 << 20,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub site: Site,
    /// Who it is for the host, the same in every room and every visit.
    pub account: String,
    pub name: String,
    /// Their address, if whoever sees them may know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

/// Where somebody is, in the last state that everybody has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// The document, the sheet or the presentation.
    pub part: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<At>,
}

impl Place {
    /// Whether an app says such a place. More would only be a burden for the others.
    pub fn is_small(&self) -> bool {
        let is_short = |text: &str| text.len() <= 1024;
        is_short(&self.part)
            && match &self.at {
                None => true,
                Some(At::Text(selections)) => selections.len() <= 1000,
                Some(At::Cells { section, cells }) => is_short(section) && is_short(cells),
                Some(At::Slide { things, .. }) => things.len() <= 1000,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum At {
    /// Selections in a document: where each began, and where its cursor is.
    Text(Vec<(usize, usize)>),
    /// Cells of a section, as `B2:C5`.
    Cells { section: String, cells: String },
    /// A slide and what is chosen on it, by their identities.
    Slide { slide: u64, things: Vec<u64> },
}

/// A change that is in the folio of everybody.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub revision: Revision,
    pub site: Site,
    /// The how manieth of this person it is.
    pub number: u64,
    /// Their name, and when, in RFC 3339.
    pub by: String,
    pub at: String,
    /// Against the state of the revision before.
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Submit {
    pub number: u64,
    /// The state that it was made against.
    pub base: Revision,
    pub change: Change,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

/// Somebody who was in the room before, and knows its folio until a revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seat {
    /// Of this life of the room.
    pub epoch: String,
    pub site: Site,
    /// The secret that says that the seat is theirs.
    pub key: String,
    pub revision: Revision,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToRoom {
    Enter {
        protocol: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<Seat>,
    },
    Submit(Submit),
    Here(Option<Place>),
    /// The states differ, which must not happen. Asks for the whole folio.
    Again,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToApp {
    Welcome(Box<Welcome>),
    Made(Made),
    /// Their own change is in the folio. The digest is that of the change as it was made.
    Taken {
        number: u64,
        revision: Revision,
        digest: String,
    },
    /// Their own change is not in the folio and will not be.
    Refused {
        number: u64,
        reason: Refusal,
    },
    Came(Person),
    Left(Site),
    Here {
        site: Site,
        place: Option<Place>,
    },
    /// The numbers of the state of a revision.
    Check {
        revision: Revision,
        checks: Checks,
    },
    Closed(Closed),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Welcome {
    pub seat: Seat,
    /// The name of the folio.
    pub title: String,
    /// The name that the others see.
    pub name: String,
    pub role: Role,
    /// The number of the last change of theirs that is in the folio.
    pub last: u64,
    /// The changes since the revision of their seat, if the room still has them.
    pub since: Vec<Made>,
    /// The whole folio at the revision of the seat, if not.
    pub copy: Option<Copy>,
    /// Everybody else.
    pub people: Vec<Person>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// Their role does not allow it.
    Role,
    /// It names files that were not sent before.
    Files,
    /// It would make the folio larger than one can be.
    TooLarge,
    /// It makes no sense against its state.
    Broken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Closed {
    /// They may not be in the room any more.
    NotAllowed,
    /// The app is older or newer than the server.
    OtherVersion,
    /// The server stops or moves. The app comes back by itself.
    Restart,
    /// The folio is not there any more.
    Gone,
}

/// Smaller ones are sent as they are.
const SMALL: usize = 512;

/// A message in bytes: JSON, compressed if it is not small.
pub fn write(message: &impl Serialize) -> Vec<u8> {
    write_within(message, usize::MAX).expect("it has no limit")
}

/// The same, or nothing if the JSON has more than `limit` bytes.
pub fn write_within(message: &impl Serialize, limit: usize) -> Option<Vec<u8>> {
    let json = serde_json::to_vec(message).expect("messages are plain values");
    if json.len() > limit {
        return None;
    }
    if json.len() < SMALL {
        return Some(json);
    }
    let mut out = vec![0];
    let mut deflate = DeflateEncoder::new(&mut out, Compression::fast());
    let written = deflate.write_all(&json).and_then(|()| deflate.finish());
    written.expect("writing to memory");
    Some(out)
}

/// Reads a message of at most `limit` bytes.
pub fn read<T: DeserializeOwned>(bytes: &[u8], limit: usize) -> io::Result<T> {
    let mut json = Vec::new();
    let json = match bytes.split_first() {
        Some((0, deflated)) => {
            let deflate = DeflateDecoder::new(deflated);
            deflate.take(limit as u64 + 1).read_to_end(&mut json)?;
            &json
        }
        _ => bytes,
    };
    if json.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the message is too large",
        ));
    }
    serde_json::from_slice(json).map_err(io::Error::from)
}
