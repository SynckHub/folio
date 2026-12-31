//! Folios in a folder of the server, for an office that has a computer for them and nothing
//! else. `people.json` says who has a key for which folio.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

use folio_package::write_file;
use folio_room::Role;
use publish::{FileIdentity, sync_directory};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    host::{Author, Guest, Host, Opened, Result, Trouble},
    secret,
};

const PEOPLE: &str = "people.json";
/// Held while somebody is invited.
const INVITING: &str = ".inviting";
/// What rooms leave behind until they end well.
const ROOMS: &str = ".rooms";
const CHECKPOINT: &str = "checkpoint.json";
const JOURNAL: &str = "journal";
const FILES: &str = "files";
/// The SHA-256 of the folio as the room knows it, and of the version that it is about to write.
const VERSIONS: &str = "versions";
/// Rooms that ended well and are on their way out.
const ENDED: &str = ".ended-";
/// What each closed room remembers.
const CLOSED: &str = ".closed";

pub struct Folder {
    root: PathBuf,
    open: Mutex<BTreeMap<String, Taken>>,
    /// No other server works in the folder.
    _lock: File,
}

struct Taken {
    lease: String,
    /// The file as it was opened or saved. Nothing if it is not the one that the room left.
    stamp: Option<FileIdentity>,
    version: String,
}

/// Somebody who has a key.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Holder {
    /// The SHA-256 of the key, so that the file alone lets nobody in.
    key: String,
    name: String,
    folio: String,
    role: Role,
}

fn later(error: impl ToString) -> Trouble {
    Trouble::Later(error.to_string())
}

fn hash(key: &str) -> String {
    sum(key.as_bytes())
}

fn sum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Writes it so that it is there whole after the power went, or as it was.
fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&new, path)?;
    sync_directory(path.parent().expect("it is in a folder"))
}

impl Folder {
    pub fn open(root: &Path) -> io::Result<Self> {
        let root = fs::canonicalize(root)?;
        let rooms = root.join(ROOMS);
        fs::create_dir_all(&rooms)?;
        fs::create_dir_all(root.join(CLOSED))?;
        let lock = File::create(rooms.join("lock"))?;
        lock.try_lock().map_err(|_| {
            let message = "another folio-server works in this folder";
            io::Error::new(io::ErrorKind::AlreadyExists, message)
        })?;
        for room in fs::read_dir(&rooms)? {
            let room = room?;
            if room.file_name().to_string_lossy().starts_with(ENDED) {
                fs::remove_dir_all(room.path())?;
            }
        }
        Ok(Self {
            root,
            open: Mutex::default(),
            _lock: lock,
        })
    }

    /// Gives somebody a key for a folio.
    pub fn invite(root: &Path, folio: &str, name: &str, role: Role) -> io::Result<String> {
        let not_there = || io::Error::new(io::ErrorKind::NotFound, format!("no folio `{folio}`"));
        let path = path_in(root, folio)
            .filter(|path| path.is_file())
            .ok_or_else(not_there)?;
        // Some systems find a file by several names, and each would be a room of its own.
        let (root, path) = (&fs::canonicalize(root)?, fs::canonicalize(path)?);
        if root.join(folio).as_os_str() != path.as_os_str() {
            let name = path.strip_prefix(root).map_err(|_| not_there())?;
            let message = format!("the folio is called `{}`", name.display());
            return Err(io::Error::new(io::ErrorKind::NotFound, message));
        }
        // One after the other, or one of two at the same time would be lost.
        let turn = File::create(root.join(INVITING))?;
        turn.lock()?;
        let mut people = people(root)?;
        let key = secret();
        people.push(Holder {
            key: hash(&key),
            name: name.to_owned(),
            folio: folio.to_owned(),
            role,
        });
        let mut json = serde_json::to_vec_pretty(&people)?;
        json.push(b'\n');
        put(&root.join(PEOPLE), &json)?;
        Ok(key)
    }

    fn path(&self, room: &str) -> Result<PathBuf> {
        path_in(&self.root, room).ok_or(Trouble::Gone)
    }

    fn room(&self, room: &str) -> PathBuf {
        self.root.join(ROOMS).join(hash(room))
    }

    fn memory(&self, room: &str) -> PathBuf {
        self.root.join(CLOSED).join(format!("{}.json", hash(room)))
    }

    fn taken(&self, room: &str, lease: &str) -> Result<()> {
        let open = self.open.lock().expect("nothing fails while it is held");
        let is_own = open.get(room).is_some_and(|taken| taken.lease == lease);
        is_own.then_some(()).ok_or(Trouble::Lost)
    }
}

fn people(root: &Path) -> io::Result<Vec<Holder>> {
    match fs::read(root.join(PEOPLE)) {
        Ok(json) => Ok(serde_json::from_slice(&json)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// The file of a folio in the folder, and nothing outside of it.
fn path_in(root: &Path, folio: &str) -> Option<PathBuf> {
    let path = Path::new(folio);
    let is_inside = path.components().all(|part| match part {
        Component::Normal(name) => !name.to_string_lossy().starts_with('.'),
        _ => false,
    });
    let is_folio = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("folio"));
    (is_inside && is_folio && !folio.contains('\\')).then(|| root.join(path))
}

impl Host for Folder {
    fn admit(&self, room: &str, ticket: &str) -> Result<Guest> {
        self.path(room)?;
        let key = hash(ticket);
        let people = people(&self.root).map_err(later)?;
        let mut people = people.into_iter();
        let holder = people.find(|holder| holder.key == key && holder.folio == room);
        let holder = holder.ok_or(Trouble::Denied)?;
        Ok(Guest {
            account: holder.key,
            name: holder.name,
            role: holder.role,
            pass: ticket.to_owned(),
        })
    }

    fn open(&self, room: &str) -> Result<Opened> {
        let path = self.path(room)?;
        let stamp = FileIdentity::read(&path).map_err(later)?;
        let stamp = stamp.ok_or(Trouble::Gone)?;
        let package = fs::read(&path).map_err(later)?;
        let folder = self.room(room);
        publish::create_directories(&folder.join(FILES)).map_err(later)?;
        put(&folder.join("name"), room.as_bytes()).map_err(later)?;
        let read = |path: PathBuf| match fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(later(error)),
        };
        let opened = Opened {
            lease: secret(),
            title: path
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            package,
            checkpoint: read(folder.join(CHECKPOINT))?,
            journal: read(folder.join(JOURNAL))?.unwrap_or_default(),
            memory: read(self.memory(room))?,
        };
        let version = sum(&opened.package);
        let versions = read(folder.join(VERSIONS))?.unwrap_or_default();
        let versions = String::from_utf8_lossy(&versions);
        // What a room left goes on from what it knew. If somebody wrote the file since, theirs is
        // put aside when the room is saved.
        let is_known = opened.checkpoint.is_none() || versions.lines().any(|one| one == version);
        if is_known {
            put(&folder.join(VERSIONS), version.as_bytes()).map_err(later)?;
        }
        let taken = Taken {
            lease: opened.lease.clone(),
            stamp: is_known.then_some(stamp),
            version: if is_known { version } else { String::new() },
        };
        let mut open = self.open.lock().expect("nothing fails while it is held");
        open.insert(room.to_owned(), taken);
        Ok(opened)
    }

    fn renew(&self, room: &str, lease: &str, accounts: &[String]) -> Result<Vec<Option<Role>>> {
        self.taken(room, lease)?;
        let people = people(&self.root).map_err(later)?;
        let role = |account: &String| {
            let mut people = people.iter();
            let holder = people.find(|one| one.key == *account && one.folio == room);
            holder.map(|holder| holder.role)
        };
        Ok(accounts.iter().map(role).collect())
    }

    fn file(&self, room: &str, hash: &str) -> Result<Vec<u8>> {
        match fs::read(self.room(room).join(FILES).join(hash)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(Trouble::Gone),
            read => read.map_err(later),
        }
    }

    fn put_file(&self, room: &str, lease: &str, hash: &str, bytes: &[u8]) -> Result<()> {
        self.taken(room, lease)?;
        put(&self.room(room).join(FILES).join(hash), bytes).map_err(later)
    }

    fn append(&self, room: &str, lease: &str, records: &[u8]) -> Result<()> {
        self.taken(room, lease)?;
        let path = self.room(room).join(JOURNAL);
        let append = || {
            let mut file = OpenOptions::new().create(true).append(true).open(path)?;
            let end = file.metadata()?.len();
            let written = file.write_all(records).and_then(|()| file.sync_data());
            if written.is_err() {
                // Half a record would hide those after it.
                file.set_len(end)?;
            }
            written
        };
        append().map_err(later)
    }

    fn checkpoint(&self, room: &str, lease: &str, state: &[u8]) -> Result<()> {
        self.taken(room, lease)?;
        let folder = self.room(room);
        put(&folder.join(CHECKPOINT), state).map_err(later)?;
        // If the power goes here, the records that the checkpoint has already are passed over.
        put(&folder.join(JOURNAL), b"").map_err(later)
    }

    fn save(&self, room: &str, lease: &str, package: &[u8], _: &[Author]) -> Result<()> {
        self.taken(room, lease)?;
        let path = self.path(room)?;
        // The others go on meanwhile.
        let open = || self.open.lock().expect("nothing fails while it is held");
        let taken = open()
            .get(room)
            .map(|taken| (taken.stamp, taken.version.clone()));
        let (stamp, old) = taken.ok_or(Trouble::Lost)?;
        let there = FileIdentity::read(&path).map_err(later)?;
        if there.is_some() && there != stamp {
            let theirs = fs::read(&path).map_err(later)?;
            if sum(&theirs) != old {
                // Somebody wrote the file beside the room. The room goes on, and theirs is kept.
                // There is never a moment without the file.
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let aside = (1..)
                    .map(|number| path.with_file_name(format!("{stem} (aside {number}).folio")))
                    .find(|aside| !aside.exists())
                    .expect("some number is free");
                write_file(&aside, &theirs).map_err(later)?;
            }
            if let Some(taken) = open().get_mut(room) {
                taken.stamp = there;
            }
        }
        // If the power goes in the middle, the file is one of the two.
        let version = sum(package);
        let versions = self.room(room).join(VERSIONS);
        put(&versions, format!("{old}\n{version}").as_bytes()).map_err(later)?;
        write_file(&path, package).map_err(later)?;
        let new = FileIdentity::read(&path).map_err(later)?;
        let new = new.ok_or(Trouble::Gone)?;
        if let Some(taken) = open().get_mut(room) {
            taken.stamp = Some(new);
            taken.version = version;
        }
        Ok(())
    }

    fn close(&self, room: &str, lease: &str, memory: &[u8]) -> Result<()> {
        self.taken(room, lease)?;
        put(&self.memory(room), memory).map_err(later)?;
        // It goes at once. Half of it would bring back an earlier state.
        let folder = self.room(room);
        let ended = self
            .root
            .join(ROOMS)
            .join(format!("{ENDED}{}", &secret()[..16]));
        fs::rename(&folder, &ended).map_err(later)?;
        sync_directory(&self.root.join(ROOMS)).map_err(later)?;
        if let Err(error) = fs::remove_dir_all(&ended) {
            eprintln!("{}: {error}", ended.display());
        }
        let mut open = self.open.lock().expect("nothing fails while it is held");
        open.remove(room);
        Ok(())
    }

    fn left_open(&self) -> Result<Vec<String>> {
        let rooms = fs::read_dir(self.root.join(ROOMS)).map_err(later)?;
        let rooms = rooms.filter(|room| {
            room.as_ref()
                .is_ok_and(|room| !room.file_name().to_string_lossy().starts_with(ENDED))
        });
        let names =
            rooms.filter_map(|room| fs::read_to_string(room.ok()?.path().join("name")).ok());
        Ok(names.collect())
    }
}
