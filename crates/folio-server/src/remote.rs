//! Folios of another program, such as SynckHub, that this one asks over HTTP. Every question is
//! a `POST` to `<address>/<what>` with the secret that both know. `docs/co-authoring.md` says
//! what each has.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use folio_room::Role;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use ureq::Agent;

use crate::host::{Author, Guest, Host, Opened, Result, Trouble};

const SECRET: &str = "x-folio-server-secret";
/// A folio with its journal in Base64.
const LARGEST: u64 = 1 << 30;
/// How long the host can take. Something large, such as a version of a folio, is not sent again
/// while the host is still at it.
const SHORT: Duration = Duration::from_secs(60);
const LONG: Duration = Duration::from_secs(60 * 60);
/// So many connections stay for the next question. With the three that `ureq` keeps, almost every
/// change opened one of its own, and with 500 people typing the system had none left.
const CONNECTIONS: usize = 256;

pub struct Remote {
    address: String,
    secret: String,
    agent: Agent,
}

#[derive(Serialize)]
struct Question<'a, T> {
    room: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    lease: Option<&'a str>,
    #[serde(flatten)]
    with: T,
}

#[derive(Serialize)]
struct Nothing {}

/// Bytes, in Base64.
#[derive(Serialize)]
struct Bytes {
    data: String,
}

#[derive(Deserialize)]
struct Given {
    data: String,
}

#[derive(Deserialize)]
struct OpenAnswer {
    lease: String,
    title: String,
    package: String,
    checkpoint: Option<String>,
    #[serde(default)]
    journal: String,
    memory: Option<String>,
}

fn bytes(bytes: &[u8]) -> Bytes {
    Bytes {
        data: STANDARD.encode(bytes),
    }
}

fn decode(data: &str) -> Result<Vec<u8>> {
    let bytes = STANDARD.decode(data);
    bytes.map_err(|error| Trouble::Later(error.to_string()))
}

impl Remote {
    pub fn new(address: &str, secret: String) -> Self {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .max_idle_connections(CONNECTIONS)
            .max_idle_connections_per_host(CONNECTIONS)
            .build();
        Self {
            address: address.trim_end_matches('/').to_owned(),
            secret,
            agent: agent.into(),
        }
    }

    fn ask<A: DeserializeOwned>(
        &self,
        what: &str,
        room: &str,
        lease: Option<&str>,
        with: impl Serialize,
    ) -> Result<A> {
        let later = |error: ureq::Error| Trouble::Later(format!("{what}: {error}"));
        let is_short = matches!(what, "admit" | "renew" | "left_open");
        let mut answer = self
            .agent
            .post(format!("{}/{what}", self.address))
            .config()
            .timeout_global(Some(if is_short { SHORT } else { LONG }))
            .build()
            .header(SECRET, &self.secret)
            .send_json(Question { room, lease, with })
            .map_err(later)?;
        match answer.status().as_u16() {
            200..300 => {
                let body = answer.body_mut().with_config().limit(LARGEST);
                body.read_json().map_err(later)
            }
            401 | 403 => Err(Trouble::Denied),
            404 | 410 => Err(Trouble::Gone),
            409 => Err(Trouble::Lost),
            status => Err(Trouble::Later(format!("{what}: the host said {status}"))),
        }
    }

    fn tell(&self, what: &str, room: &str, lease: &str, with: impl Serialize) -> Result<()> {
        let _: serde_json::Value = self.ask(what, room, Some(lease), with)?;
        Ok(())
    }
}

impl Host for Remote {
    fn admit(&self, room: &str, ticket: &str) -> Result<Guest> {
        #[derive(Serialize)]
        struct With<'a> {
            ticket: &'a str,
        }
        self.ask("admit", room, None, With { ticket })
    }

    fn open(&self, room: &str) -> Result<Opened> {
        let answer: OpenAnswer = self.ask("open", room, None, Nothing {})?;
        let checkpoint = answer.checkpoint.as_deref().map(decode).transpose()?;
        Ok(Opened {
            lease: answer.lease,
            title: answer.title,
            package: decode(&answer.package)?,
            checkpoint,
            journal: decode(&answer.journal)?,
            memory: answer.memory.as_deref().map(decode).transpose()?,
        })
    }

    fn renew(&self, room: &str, lease: &str, accounts: &[String]) -> Result<Vec<Option<Role>>> {
        #[derive(Serialize)]
        struct With<'a> {
            accounts: &'a [String],
        }
        #[derive(Deserialize)]
        struct Roles {
            roles: Vec<Option<Role>>,
        }
        let answer: Roles = self.ask("renew", room, Some(lease), With { accounts })?;
        match answer.roles.len() == accounts.len() {
            true => Ok(answer.roles),
            false => Err(Trouble::Later("renew: a role for each is missing".into())),
        }
    }

    fn file(&self, room: &str, hash: &str) -> Result<Vec<u8>> {
        #[derive(Serialize)]
        struct With<'a> {
            hash: &'a str,
        }
        let given: Given = self.ask("file", room, None, With { hash })?;
        decode(&given.data)
    }

    fn put_file(&self, room: &str, lease: &str, hash: &str, data: &[u8]) -> Result<()> {
        #[derive(Serialize)]
        struct With<'a> {
            hash: &'a str,
            #[serde(flatten)]
            data: Bytes,
        }
        let data = bytes(data);
        self.tell("put_file", room, lease, With { hash, data })
    }

    fn append(&self, room: &str, lease: &str, records: &[u8]) -> Result<()> {
        self.tell("append", room, lease, bytes(records))
    }

    fn checkpoint(&self, room: &str, lease: &str, state: &[u8]) -> Result<()> {
        self.tell("checkpoint", room, lease, bytes(state))
    }

    fn save(&self, room: &str, lease: &str, package: &[u8], by: &[Author]) -> Result<()> {
        #[derive(Serialize)]
        struct With<'a> {
            by: &'a [Author],
            #[serde(flatten)]
            data: Bytes,
        }
        let data = bytes(package);
        self.tell("save", room, lease, With { by, data })
    }

    fn close(&self, room: &str, lease: &str, memory: &[u8]) -> Result<()> {
        self.tell("close", room, lease, bytes(memory))
    }

    fn left_open(&self) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Rooms {
            rooms: Vec<String>,
        }
        let rooms: Rooms = self.ask("left_open", "", None, Nothing {})?;
        Ok(rooms.rooms)
    }
}
