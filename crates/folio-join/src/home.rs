//! The home of a person in a sealed room: the Hub of their company, or the app of SynckHub on the
//! same computer. It says who they are, and has the keys and the file.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use folio_package::{Container, Entries, Entry};
use folio_room::{Blob, Closed, Role};
use serde::Deserialize;
use ureq::Agent;

use crate::{
    Link,
    connection::{Refused, time_for},
    seal::Key,
};

const LONG: Duration = Duration::from_secs(60);
/// An open folio, as large as one can be.
const LARGEST_FILE: u64 = 300 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum May {
    Edit,
    View,
}

impl May {
    pub fn role(self) -> Role {
        match self {
            Self::Edit => Role::Edit,
            Self::View => Role::View,
        }
    }
}

/// Who somebody is, everywhere.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub(crate) struct Account {
    pub authority_id: String,
    pub tenant_id: String,
    pub user_id: String,
}

impl Account {
    pub fn text(&self) -> String {
        let Self {
            authority_id,
            tenant_id,
            user_id,
        } = self;
        format!("{authority_id}/{tenant_id}/{user_id}")
    }
}

#[derive(Deserialize)]
struct Named {
    #[serde(flatten)]
    account: Account,
    #[serde(flatten)]
    name: Name,
}

/// What a home knows somebody by. Where it only has the address, that is the name too.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Name {
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
}

impl Name {
    /// The name, if it is one and not the address.
    pub fn real(&self) -> Option<&str> {
        let name = Some(self.name.as_str()).filter(|name| !name.is_empty());
        name.filter(|name| Some(*name) != self.email.as_deref())
    }
}

#[derive(Deserialize)]
struct Sealing {
    generation: u64,
    key: String,
}

#[derive(Deserialize)]
struct Answer {
    pass: String,
    title: String,
    may: May,
    generation: u64,
    keys: Vec<Sealing>,
    item_seq: i64,
    account: Account,
    people: Vec<Named>,
    open: bool,
    #[serde(default)]
    locked_by: Option<String>,
}

pub(crate) struct Opened {
    pub pass: String,
    pub title: String,
    pub may: May,
    /// The one to seal with.
    pub generation: u64,
    pub keys: BTreeMap<u64, Key>,
    pub item_seq: i64,
    pub account: Account,
    pub names: BTreeMap<Account, Name>,
    /// Whether somebody is in the room.
    pub is_open: bool,
    pub is_locked: bool,
}

/// The folio as a version of its file has it.
pub(crate) struct Version {
    pub item_seq: i64,
    pub entries: Entries,
    pub files: BTreeMap<String, Arc<[u8]>>,
}

/// Asks the home. Every question waits for its answer, so it is asked on a thread of its own.
#[derive(Clone)]
pub(crate) struct Home {
    agent: Agent,
    link: Link,
    pub pass: String,
}

/// The number of the answer, or none if there was no answer.
pub(crate) type Failed = Option<u16>;

fn failed(error: ureq::Error) -> Failed {
    match error {
        ureq::Error::StatusCode(code) => Some(code),
        _ => None,
    }
}

impl Home {
    pub fn new(agent: Agent, link: Link, pass: String) -> Self {
        Self { agent, link, pass }
    }

    fn address(&self, more: &[&str], item_seq: Option<i64>) -> String {
        let mut address = self.link.address(more);
        if let Some(item_seq) = item_seq {
            let mut query = address.query_pairs_mut();
            query.append_pair("item_seq", &item_seq.to_string());
        }
        address.into()
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.pass)
    }

    pub fn open(&self) -> Result<Opened, Refused> {
        let ask = self.agent.post(self.address(&["open"], None));
        let ask = ask.header("authorization", self.bearer());
        let ask = ask.config().timeout_global(Some(LONG)).build();
        let mut answer = ask.send_empty().map_err(|error| match failed(error) {
            Some(401 | 403) => Refused::Closed(Closed::NotAllowed),
            Some(404 | 410) => Refused::Closed(Closed::Gone),
            Some(503) => Refused::Busy,
            _ => Refused::Broken,
        })?;
        let text = answer.body_mut().read_to_string();
        let answer: Option<Answer> = text.ok().and_then(|text| serde_json::from_str(&text).ok());
        answer.and_then(Opened::read).ok_or_else(|| {
            eprintln!("what the home of a room says cannot be read");
            Refused::Broken
        })
    }

    pub fn version(&self, item_seq: i64) -> Option<Version> {
        let ask = self.agent.get(self.address(&["file"], Some(item_seq)));
        let ask = ask.header("authorization", self.bearer());
        let ask = ask.config().timeout_global(Some(time_for(LARGEST_FILE)));
        let mut answer = ask.build().call().ok()?;
        let body = answer.body_mut().with_config().limit(LARGEST_FILE);
        let entries = Container::read(&body.read_to_vec().ok()?);
        let entries = entries
            .inspect_err(|error| eprintln!("the folio of a room cannot be read: {error}"))
            .ok()?;
        let files = entries.values().filter_map(|entry| match entry {
            Entry::File(bytes) => Some((Blob::of(bytes).hash, bytes.clone())),
            Entry::Directory => None,
        });
        Some(Version {
            item_seq,
            files: files.collect(),
            entries,
        })
    }

    /// The bytes that are sealed under this name.
    pub fn file(&self, id: &str, size: u64) -> Result<Vec<u8>, Failed> {
        let ask = self.agent.get(self.address(&["files", id], None));
        let ask = ask.header("authorization", self.bearer());
        let ask = ask.config().timeout_global(Some(time_for(size))).build();
        let mut answer = ask.call().map_err(failed)?;
        let body = answer.body_mut().with_config().limit(size + 1024);
        body.read_to_vec().map_err(failed)
    }

    pub fn put_file(&self, id: &str, sealed: &[u8]) -> Result<(), Failed> {
        let ask = self.agent.put(self.address(&["files", id], None));
        let ask = ask.header("authorization", self.bearer());
        let time = time_for(sealed.len() as u64);
        let ask = ask.config().timeout_global(Some(time)).build();
        ask.send(sealed).map(drop).map_err(failed)
    }

    /// The folio as the version after `item_seq`. Gives the place of the new one.
    pub fn put_version(&self, item_seq: i64, token: &str, package: &[u8]) -> Result<i64, Failed> {
        #[derive(Deserialize)]
        struct Put {
            item_seq: i64,
        }
        let ask = self.agent.put(self.address(&["version"], Some(item_seq)));
        let ask = ask.header("authorization", self.bearer());
        let ask = ask.header("x-synck-lock-token", token);
        let time = time_for(package.len() as u64);
        let ask = ask.config().timeout_global(Some(time)).build();
        let mut answer = ask.send(package).map_err(failed)?;
        let text = answer.body_mut().read_to_string().map_err(failed)?;
        let put: Put = serde_json::from_str(&text).map_err(|_| None)?;
        Ok(put.item_seq)
    }
}

impl Opened {
    fn read(answer: Answer) -> Option<Self> {
        let keys = answer.keys.iter().map(|one| {
            let key = URL_SAFE_NO_PAD.decode(&one.key).ok()?;
            Some((one.generation, key.try_into().ok()?))
        });
        let keys: BTreeMap<u64, Key> = keys.collect::<Option<_>>()?;
        let people = answer.people.into_iter();
        keys.contains_key(&answer.generation).then_some(())?;
        Some(Self {
            pass: answer.pass,
            title: answer.title,
            may: answer.may,
            generation: answer.generation,
            keys,
            item_seq: answer.item_seq,
            account: answer.account,
            names: people.map(|one| (one.account, one.name)).collect(),
            is_open: answer.open,
            is_locked: answer.locked_by.is_some(),
        })
    }
}
