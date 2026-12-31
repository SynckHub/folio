//! A room in work. It has a thread of its own, which does one thing after the other, and
//! another one that waits for the host.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use folio_package::{Container, Entries, Entry};
use folio_room::{
    Blob, By, Change, Closed, Copy, Folio, Follower, Made, Person, Place, Refusal, Revision, Role,
    Room, Seat, Site, Submit, ToApp, ToRoom, Welcome, digest_of, wire,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, mpsc, oneshot};

use crate::{
    host::{Author, Guest, Host, Opened, Trouble},
    now,
    place::{self, Turns},
    secret,
};

/// How often things happen that wait for a quiet moment.
#[derive(Clone, Copy, Debug)]
pub struct Times {
    /// Documents follow the sheets.
    pub follow: Duration,
    /// Everybody compares what they have.
    pub check: Duration,
    /// The folio is saved after this much quiet, and at the latest after `at_most`.
    pub save: Duration,
    pub at_most: Duration,
    /// The host is asked again what people may do.
    pub renew: Duration,
    /// A room without people ends.
    pub close: Duration,
}

impl Default for Times {
    fn default() -> Self {
        Self {
            follow: Duration::from_millis(300),
            check: Duration::from_secs(5),
            save: Duration::from_secs(3),
            at_most: Duration::from_secs(60),
            renew: Duration::from_secs(60),
            close: Duration::from_secs(30),
        }
    }
}

/// Deep formulas and long texts need more than a thread has by itself.
pub const STACK: usize = 32 << 20;

/// The state is written anew when the journal is this long.
const LONG_JOURNAL: usize = 4 << 20;

pub type Connection = u64;

/// Where the messages for one connection go. If it takes none, it is closed, and the app comes
/// back when it can.
#[derive(Clone)]
pub struct Out {
    line: mpsc::Sender<Arc<[u8]>>,
    /// How many bytes of them were not sent yet.
    waiting: Arc<AtomicUsize>,
}

/// So many messages can wait for one connection, and beside the first one so many bytes.
const LINE: usize = 512;
const HEAVY: usize = 32 << 20;

/// The other end of `Out`.
pub struct Messages {
    line: mpsc::Receiver<Arc<[u8]>>,
    waiting: Arc<AtomicUsize>,
}

impl Out {
    pub fn new() -> (Self, Messages) {
        let (line, messages) = mpsc::channel(LINE);
        let waiting = Arc::new(AtomicUsize::new(0));
        let out = Self {
            line,
            waiting: waiting.clone(),
        };
        let line = messages;
        (out, Messages { line, waiting })
    }

    /// Whether it was taken.
    fn say(&self, message: Arc<[u8]>) -> bool {
        let size = message.len();
        let before = self.waiting.fetch_add(size, Ordering::Relaxed);
        (before == 0 || before + size <= HEAVY) && self.line.try_send(message).is_ok()
    }

    fn is_waiting(&self) -> bool {
        self.waiting.load(Ordering::Relaxed) > 0
    }
}

impl Messages {
    pub async fn next(&mut self) -> Option<Arc<[u8]>> {
        self.line.recv().await
    }

    /// One of them was sent.
    pub fn sent(&self, size: usize) {
        self.waiting.fetch_sub(size, Ordering::Relaxed);
    }
}

pub enum Event {
    Enter {
        connection: Connection,
        guest: Guest,
        out: Out,
    },
    /// Whoever sends too much waits for the permit.
    #[expect(dead_code, reason = "the permit goes when it was heard")]
    Say(Connection, ToRoom, Heard),
    Leave(Connection),
    /// A file came. It is said when the host has it too, or that there is no place for it.
    File(Arc<[u8]>, oneshot::Sender<bool>),
    /// Asks for a file.
    Give(String, oneshot::Sender<Option<Arc<[u8]>>>),
    Written(Written),
    /// The server ends.
    Stop,
}

/// Is dropped when the room heard what it came with.
pub struct Heard(#[expect(dead_code, reason = "only its end counts")] pub OwnedSemaphorePermit);

/// What the other thread did.
pub enum Written {
    /// The journal has so many records.
    Journal(u64),
    Saved(Revision),
    /// The folio cannot be written as it is. The journal has it.
    Unsaved,
    Roles(Vec<(String, Option<Role>)>),
    /// The host does not take anything any more.
    Lost,
    Closed,
}

enum Work {
    /// The last of these records is the how manieth.
    Append(u64, Vec<u8>),
    File(Blob, Arc<[u8]>, Option<oneshot::Sender<bool>>),
    Checkpoint(Vec<u8>),
    Save(Revision, Entries, Vec<Author>),
    Renew(Vec<String>),
    Close(Vec<u8>),
}

/// A line of the journal.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Record {
    /// A server took the room, at this revision.
    Epoch(String, Revision),
    Seat(Site, Chair),
    Made(Box<Made>, String),
}

/// The place that somebody has in the room, for as long as it is remembered.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Chair {
    account: String,
    name: String,
    key: String,
    /// Their last change that was taken: its number, its revision and its digest.
    last: (u64, Revision, String),
    /// When they came the last time, in seconds since 1970.
    came: i64,
}

/// What a room that ended well leaves for the next one: who comes back with something that they
/// did without a connection, and what of theirs the folio has already.
#[derive(Serialize, Deserialize)]
struct Memory {
    revision: Revision,
    next_site: Site,
    chairs: BTreeMap<Site, Chair>,
}

/// So many people a closed room remembers, those who came last.
const REMEMBERED: usize = 1000;

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    revision: Revision,
    epochs: Vec<(String, Revision)>,
    next_site: Site,
    chairs: BTreeMap<Site, Chair>,
    /// Who changed something that no version has yet.
    authors: BTreeSet<Author>,
    copy: Copy,
}

struct Connected {
    guest: Guest,
    out: Out,
    /// Once they said hello.
    site: Option<Site>,
    place: Option<Place>,
}

struct Open {
    title: String,
    room: Room,
    follower: Follower,
    epochs: Vec<(String, Revision)>,
    next_site: Site,
    chairs: BTreeMap<Site, Chair>,
    people: BTreeMap<Connection, Connected>,
    work: Lines,
    /// What is said, in order. It waits until the journal has all that it knows of, so that
    /// nobody ever has something that the room could forget.
    said: VecDeque<(u64, Vec<Connection>, Arc<[u8]>)>,
    /// How many records the journal was given, and how many it has.
    recorded: u64,
    durable: u64,
    journal: usize,
    saved: Revision,
    saving: Option<Revision>,
    /// A version that waits until the journal has so many records, which are all that is in it.
    held: Option<(u64, Work)>,
    authors: BTreeSet<Author>,
    /// Those of the version that is being saved.
    saving_authors: BTreeSet<Author>,
    checked: Revision,
    /// When the last change was, and the first that is not saved.
    changed: Instant,
    unsaved: Option<Instant>,
    follows: Option<Instant>,
    renewed: Instant,
    empty: Option<Instant>,
    closing: bool,
    times: Times,
    /// The files that the host was given.
    given: BTreeSet<String>,
    /// Files that nothing in the folio may be, the oldest first.
    loose: VecDeque<Blob>,
    /// How many bytes came as files.
    came: u64,
}

/// So many bytes of files that nothing in the folio is stay at hand. Who needs one that went
/// sends it again.
const LOOSE: u64 = 256 << 20;
/// What people can send as files while a room is open. It stays on the disk of the host.
const FILES: u64 = 8 << 30;

/// Why the work in a room is over.
#[derive(Debug, PartialEq)]
enum End {
    Empty,
    Lost,
    Stopped,
}

/// A folio is there several times while it is opened or saved. So that a hundred at the same moment
/// do not need the memory of a hundred, they take turns. What people do waits for none of it.
pub struct Large {
    /// How many are opened. Nobody knows how large they are before.
    opens: Turns,
    /// How many bytes are saved. Many small ones do not wait for each other.
    saves: Turns,
}

impl Default for Large {
    fn default() -> Self {
        Self {
            opens: Turns::new(4),
            saves: Turns::new(64 << 20),
        }
    }
}

/// The room, until it ends. It is called on a thread of its own. Who comes in while it ends is
/// sent away, and comes back at once.
pub fn run(
    host: &Arc<dyn Host>,
    name: &str,
    times: Times,
    large: &Arc<Large>,
    events: &Receiver<Event>,
    own: &Sender<Event>,
) {
    let failed = |trouble: Trouble| {
        eprintln!("{name} cannot be opened: {trouble:?}");
        let reason = match trouble {
            Trouble::Gone => Closed::Gone,
            _ => Closed::Restart,
        };
        let message: Arc<[u8]> = wire::write(&ToApp::Closed(reason)).into();
        for event in events.try_iter() {
            if let Event::Enter { out, .. } = event {
                _ = out.say(message.clone());
            }
        }
    };
    let turn = large.opens.wait(1);
    // Others that came at the same moment can have taken it.
    if !place::has_memory() {
        return failed(Trouble::Later("there is no memory for it".into()));
    }
    let opened = match host.open(name) {
        Ok(opened) => opened,
        Err(trouble) => return failed(trouble),
    };
    let lease = opened.lease.clone();
    let ends = Arc::new(AtomicBool::new(false));
    let line = || {
        let (work, works) = channel();
        let (host, name, lease) = (host.clone(), name.to_owned(), lease.clone());
        let (own, ends, large) = (own.clone(), ends.clone(), large.clone());
        let write = move || {
            let written = || write(&*host, &name, &lease, &large, &works, &own, &ends);
            if catch_unwind(AssertUnwindSafe(written)).is_err() {
                _ = own.send(Event::Written(Written::Lost));
            }
        };
        let writer = thread::Builder::new().stack_size(STACK).spawn(write)?;
        Ok::<_, std::io::Error>((work, writer))
    };
    let (Ok((journal, one)), Ok((saves, two)), Ok((roles, three))) = (line(), line(), line())
    else {
        return failed(Trouble::Later("the system has no more threads".into()));
    };
    let writers = [one, two, three];
    let work = Lines {
        journal,
        saves,
        roles,
    };
    let open = catch_unwind(AssertUnwindSafe(|| {
        Open::new(&**host, name, opened, work, times)
    }));
    let mut open = match open {
        Ok(Ok(open)) => open,
        Ok(Err(trouble)) => return failed(trouble),
        Err(_) => return failed(Trouble::Later("the program made an error".into())),
    };
    drop(turn);
    let end = loop {
        let event = match events.recv_timeout(open.next()) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Event::Stop),
        };
        // An error in the program ends the room and not the server. The next one begins from
        // the journal, without what went wrong.
        let done = catch_unwind(AssertUnwindSafe(|| match event {
            Some(event) => open.hear(event),
            None => open.tick(),
        }));
        match done {
            Ok(None) => {}
            Ok(Some(end)) => break end,
            Err(_) => break End::Lost,
        }
    };
    if end == End::Stopped && open.follows.take().is_some() {
        open.follow();
    }
    let closed: Arc<[u8]> = wire::write(&ToApp::Closed(Closed::Restart)).into();
    for one in open.people.values() {
        _ = one.out.say(closed.clone());
    }
    ends.store(true, Ordering::Relaxed);
    if end == End::Stopped {
        // If the host takes the folio now, nothing is left for the next server.
        // One that is on its way may be of before the last changes.
        let mut is_last = false;
        while open.saved != open.room.revision() {
            if open.saving.is_none() {
                if is_last {
                    break;
                }
                is_last = true;
                open.save();
                continue;
            }
            match events.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Written(written)) => {
                    if open.written(written).is_some() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) if writers.iter().any(thread::JoinHandle::is_finished) => break,
                Err(_) => {}
            }
        }
        if open.saving.is_none() && open.saved == open.room.revision() {
            _ = open.work.journal.send(Work::Close(open.memory()));
        }
    }
    // What it still has to write, it writes.
    drop(open);
    for writer in writers {
        _ = writer.join();
    }
}

/// What waits for the host. A version takes long to save, and what people do must not wait for
/// it, nor the lease for a version that cannot be saved now. So each has a line of its own.
struct Lines {
    journal: Sender<Work>,
    saves: Sender<Work>,
    roles: Sender<Work>,
}

/// Does what waits for the host, in order. What fails is tried again: nothing is said to be
/// kept that is not. Once the room ends nothing is tried again, and what is left is for the next
/// server.
fn write(
    host: &dyn Host,
    room: &str,
    lease: &str,
    large: &Large,
    works: &Receiver<Work>,
    own: &Sender<Event>,
    ends: &AtomicBool,
) {
    let mut waiting: VecDeque<Work> = VecDeque::new();
    loop {
        let Some(work) = waiting.pop_front().or_else(|| works.recv().ok()) else {
            return;
        };
        waiting.extend(works.try_iter());
        // All that waits for the journal goes at once.
        let work = match work {
            Work::Append(mut last, mut records) => {
                while let Some(Work::Append(..)) = waiting.front() {
                    if let Some(Work::Append(next, more)) = waiting.pop_front() {
                        last = next;
                        records.extend(more);
                    }
                }
                Work::Append(last, records)
            }
            work => work,
        };
        let mut work = work;
        let mut pause = Duration::from_millis(500);
        let written = loop {
            let done = match &mut work {
                Work::File(blob, bytes, said) => {
                    let done = host.put_file(room, lease, &blob.hash, bytes);
                    done.map(|()| {
                        _ = said.take().map(|said| said.send(true));
                        None
                    })
                }
                Work::Append(last, records) => {
                    let done = host.append(room, lease, records);
                    done.map(|()| Some(Written::Journal(*last)))
                }
                Work::Checkpoint(state) => host.checkpoint(room, lease, state).map(|()| None),
                Work::Save(revision, entries, authors) => {
                    let size = entries.values().map(|entry| match entry {
                        Entry::File(bytes) => bytes.len(),
                        Entry::Directory => 0,
                    });
                    let _turn = large.saves.wait(size.sum());
                    match Container::to_bytes(entries) {
                        Ok(bytes) => {
                            let done = host.save(room, lease, &bytes, authors);
                            done.map(|()| Some(Written::Saved(*revision)))
                        }
                        Err(error) => {
                            eprintln!("{room} cannot be saved: {error}");
                            Ok(Some(Written::Unsaved))
                        }
                    }
                }
                Work::Renew(accounts) => {
                    let roles = host.renew(room, lease, accounts);
                    roles.map(|roles| {
                        let all = accounts.iter().cloned().zip(roles);
                        Some(Written::Roles(all.collect()))
                    })
                }
                Work::Close(memory) => host
                    .close(room, lease, memory)
                    .map(|()| Some(Written::Closed)),
            };
            match done {
                Ok(written) => break written,
                Err(Trouble::Later(reason)) => {
                    eprintln!("{room}: {reason}");
                    // A new answer comes in a minute, and nothing waits for this one.
                    if matches!(work, Work::Renew(_)) {
                        break None;
                    }
                    if ends.load(Ordering::Relaxed) {
                        _ = own.send(Event::Written(Written::Lost));
                        return;
                    }
                    thread::sleep(pause);
                    pause = (pause * 2).min(Duration::from_secs(20));
                }
                Err(_) => {
                    _ = own.send(Event::Written(Written::Lost));
                    return;
                }
            }
        };
        if let Some(written) = written {
            let is_closed = matches!(written, Written::Closed);
            if own.send(Event::Written(written)).is_err() || is_closed {
                return;
            }
        }
    }
}

fn line(record: &Record) -> Vec<u8> {
    let mut line = serde_json::to_vec(record).expect("records are plain values");
    line.push(b'\n');
    line
}

fn later(error: impl ToString) -> Trouble {
    Trouble::Later(error.to_string())
}

impl Open {
    fn new(
        host: &dyn Host,
        name: &str,
        opened: Opened,
        work: Lines,
        times: Times,
    ) -> Result<Self, Trouble> {
        let entries = Container::read(&opened.package).map_err(later)?;
        let folio = Folio::open(&entries).map_err(later)?;
        let title = opened.title;
        let checkpoint = opened
            .checkpoint
            .map(|bytes| serde_json::from_slice(&bytes));
        let checkpoint: Option<Checkpoint> = checkpoint.transpose().map_err(later)?;
        let is_left = checkpoint.is_some();
        let mut begins_at = 0;
        let mut open = match checkpoint {
            Some(checkpoint) => {
                let mut left = Folio::from_copy(&checkpoint.copy, 0).map_err(later)?;
                left.take_bytes_of(folio);
                Self::at(title, left, checkpoint.revision, work, times, |open| {
                    open.epochs = checkpoint.epochs;
                    open.next_site = checkpoint.next_site;
                    open.chairs = checkpoint.chairs;
                    open.authors = checkpoint.authors;
                })
            }
            None => {
                let memory = opened.memory.map(|bytes| serde_json::from_slice(&bytes));
                let memory: Option<Memory> = memory.transpose().map_err(later)?;
                // The numbers go on. Whoever comes back gets the whole folio, as it may have
                // changed without a room.
                let revision = memory.as_ref().map_or(0, |memory| memory.revision + 1);
                begins_at = revision;
                Self::at(title, folio, revision, work, times, |open| {
                    if let Some(memory) = memory {
                        open.next_site = memory.next_site;
                        open.chairs = memory.chairs;
                    }
                })
            }
        };
        // The last server can have ended before the documents followed the sheets.
        open.follower.watch(open.room.folio());
        let journal = opened.journal.split(|byte| *byte == b'\n');
        let left = open.room.revision();
        for record in journal.filter(|line| !line.is_empty()) {
            // The last line can be cut where the power went, and nobody was told that it was
            // kept.
            let Ok(record) = serde_json::from_slice::<Record>(record) else {
                break;
            };
            open.replay(record);
        }
        open.find_files(host, name)?;
        if open.room.revision() != left {
            open.follow();
        }
        let epoch = secret();
        let revision = open.room.revision();
        open.epochs.push((epoch, revision));
        open.saved = match is_left || revision > begins_at {
            true => Revision::MAX,
            false => revision,
        };
        if open.saved == Revision::MAX {
            open.unsaved = Some(Instant::now());
        }
        // From here on the journal has only what comes.
        open.checkpoint();
        Ok(open)
    }

    fn at(
        title: String,
        folio: Folio,
        revision: Revision,
        work: Lines,
        times: Times,
        more: impl FnOnce(&mut Self),
    ) -> Self {
        let now = Instant::now();
        let mut open = Self {
            title,
            room: Room::new(folio, revision),
            follower: Follower::default(),
            epochs: Vec::new(),
            next_site: 1,
            chairs: BTreeMap::new(),
            people: BTreeMap::new(),
            work,
            said: VecDeque::new(),
            recorded: 0,
            durable: 0,
            journal: 0,
            saved: revision,
            saving: None,
            held: None,
            authors: BTreeSet::new(),
            saving_authors: BTreeSet::new(),
            checked: revision,
            changed: now,
            unsaved: None,
            follows: None,
            renewed: now,
            empty: Some(now),
            closing: false,
            times,
            given: BTreeSet::new(),
            loose: VecDeque::new(),
            came: 0,
        };
        more(&mut open);
        open
    }

    fn replay(&mut self, record: Record) {
        match record {
            Record::Epoch(epoch, revision) => self.epochs.push((epoch, revision)),
            Record::Seat(site, chair) => {
                self.next_site = self.next_site.max(site + 1);
                self.chairs.insert(site, chair);
            }
            Record::Made(made, digest) => {
                // A checkpoint that was just written can have it already.
                if made.revision != self.room.revision() + 1 {
                    return;
                }
                self.note(&made, digest);
                let is_own = made.site == 0;
                self.room.replay(*made);
                if is_own {
                    self.follower.followed(self.room.folio());
                }
            }
        }
    }

    /// The files that the package does not have come from the host. If one is nowhere, the folio
    /// goes on without it, as nobody could work in it otherwise.
    fn find_files(&mut self, host: &dyn Host, name: &str) -> Result<(), Trouble> {
        let mut lost = Vec::new();
        for blob in self.room.folio().missing() {
            match host.file(name, &blob.hash) {
                Ok(bytes) => {
                    if self.room.folio().add_bytes(bytes.into()) != blob {
                        lost.push(blob);
                    }
                }
                Err(Trouble::Gone) => lost.push(blob),
                Err(trouble) => return Err(trouble),
            }
        }
        if lost.is_empty() {
            return Ok(());
        }
        let files = self.room.state().blobs().iter();
        let files = files.filter(|(_, blob)| lost.contains(blob));
        let blobs = files.map(|(name, _)| (name.clone(), None)).collect();
        eprintln!("{name}: these files are lost: {blobs:?}");
        let change = Change {
            blobs,
            ..Change::default()
        };
        let at = now();
        let by = By {
            site: 0,
            name: "",
            role: Role::Edit,
            at: &at,
        };
        self.room.follow(&by, |_| change);
        Ok(())
    }

    fn memory(&self) -> Vec<u8> {
        let mut chairs: Vec<_> = self.chairs.iter().collect();
        chairs.sort_by_key(|(_, chair)| std::cmp::Reverse(chair.came));
        chairs.truncate(REMEMBERED);
        let chairs = chairs
            .into_iter()
            .map(|(site, chair)| (*site, chair.clone()));
        let memory = Memory {
            revision: self.room.revision(),
            next_site: self.next_site,
            chairs: chairs.collect(),
        };
        serde_json::to_vec(&memory).expect("plain values")
    }

    fn note(&mut self, made: &Made, digest: String) {
        if let Some(chair) = self.chairs.get_mut(&made.site) {
            chair.last = (made.number, made.revision, digest);
            self.authors.insert(Author {
                account: chair.account.clone(),
                name: chair.name.clone(),
            });
        }
    }

    // The clock -------------------------------------------------------------------

    /// How long until something has to be done.
    fn next(&self) -> Duration {
        let times = &self.times;
        let mut at = vec![self.renewed + times.renew];
        at.extend(self.follows.map(|since| since + times.follow));
        if self.checked < self.room.revision() && !self.people.is_empty() {
            at.push(self.changed + times.check);
        }
        if let (Some(since), None) = (self.unsaved, self.saving) {
            at.push((self.changed + times.save).min(since + times.at_most));
        }
        at.extend(self.empty.map(|since| since + times.close));
        let now = Instant::now();
        let next = at.into_iter().min().expect("there is the first");
        next.saturating_duration_since(now)
            .max(Duration::from_millis(5))
    }

    fn tick(&mut self) -> Option<End> {
        let times = self.times;
        let is_due = |since: Option<Instant>, after: Duration| {
            since.is_some_and(|since| since.elapsed() >= after)
        };
        if is_due(self.follows, times.follow) {
            self.follows = None;
            self.follow();
        }
        // The next server knows what the documents have to follow only from the journal.
        if self.journal > LONG_JOURNAL && self.follows.is_none() {
            self.checkpoint();
        }
        let is_quiet = self.changed.elapsed() >= times.save;
        if self.saving.is_none()
            && (self.unsaved.is_some() && is_quiet || is_due(self.unsaved, times.at_most))
        {
            self.save();
        }
        if self.checked < self.room.revision()
            && !self.people.is_empty()
            && self.changed.elapsed() >= times.check
        {
            self.checked = self.room.revision();
            let checks = self.room.folio().checks();
            let revision = self.checked;
            self.tell_all(None, &ToApp::Check { revision, checks });
        }
        if self.renewed.elapsed() >= times.renew {
            self.renewed = Instant::now();
            let accounts = self.people.values().map(|one| one.guest.account.clone());
            let accounts: BTreeSet<String> = accounts.collect();
            _ = self
                .work
                .roles
                .send(Work::Renew(accounts.into_iter().collect()));
        }
        if is_due(self.empty, times.close) {
            self.empty = Some(Instant::now());
            let is_saved = self.saving.is_none() && self.saved == self.room.revision();
            match is_saved {
                true if !self.closing => {
                    self.closing = true;
                    _ = self.work.journal.send(Work::Close(self.memory()));
                }
                true => {}
                false if self.saving.is_none() => self.save(),
                false => {}
            }
        }
        None
    }

    fn save(&mut self) {
        let entries = catch_unwind(AssertUnwindSafe(|| self.room.folio().entries(true)));
        let entries = match entries {
            Ok(Ok(entries)) => entries,
            problem => {
                // The journal has everything. It is tried again after the next change.
                let reason = match problem {
                    Ok(Err(error)) => error.to_string(),
                    _ => "the program made an error".to_owned(),
                };
                eprintln!("the folio could not be written: {reason}");
                self.unsaved = None;
                return;
            }
        };
        self.saving_authors = std::mem::take(&mut self.authors);
        let authors = self.saving_authors.iter().cloned().collect();
        self.unsaved = None;
        let revision = self.room.revision();
        self.saving = Some(revision);
        self.held = Some((self.recorded, Work::Save(revision, entries, authors)));
        self.let_go();
    }

    fn let_go(&mut self) {
        if let Some((_, work)) = self.held.take_if(|(records, _)| *records <= self.durable) {
            _ = self.work.saves.send(work);
        }
    }

    fn checkpoint(&mut self) {
        let Ok(copy) = self.room.folio().copy() else {
            return;
        };
        let checkpoint = Checkpoint {
            revision: self.room.revision(),
            epochs: self.epochs.clone(),
            next_site: self.next_site,
            chairs: self.chairs.clone(),
            authors: self.authors.union(&self.saving_authors).cloned().collect(),
            copy,
        };
        let state = serde_json::to_vec(&checkpoint).expect("a checkpoint is plain values");
        self.journal = 0;
        _ = self.work.journal.send(Work::Checkpoint(state));
    }

    /// Writes something in the journal.
    fn record(&mut self, record: &Record) {
        let line = line(record);
        self.journal += line.len();
        self.recorded += 1;
        _ = self.work.journal.send(Work::Append(self.recorded, line));
    }

    // People ----------------------------------------------------------------------

    fn tell(&mut self, to: Connection, message: &ToApp) {
        self.say_to(vec![to], message);
    }

    fn tell_all(&mut self, but: Option<Connection>, message: &ToApp) {
        let people = self.people.iter();
        let all = people.filter(|(id, one)| Some(**id) != but && one.site.is_some());
        self.say_to(all.map(|(id, _)| *id).collect(), message);
    }

    fn say_to(&mut self, to: Vec<Connection>, message: &ToApp) {
        let bytes = wire::write(message).into();
        self.said.push_back((self.recorded, to, bytes));
        self.speak();
    }

    /// Sends what the journal has. A full line is a connection that does not take anything: it
    /// ends, and the app comes back when it can.
    fn speak(&mut self) {
        let mut slow = Vec::new();
        while let Some((of, ..)) = self.said.front()
            && *of <= self.durable
            && let Some((_, to, bytes)) = self.said.pop_front()
        {
            for id in to {
                if let Some(one) = self.people.get(&id)
                    && !one.out.say(bytes.clone())
                {
                    slow.push(id);
                }
            }
        }
        for connection in slow {
            self.leave(connection);
        }
    }

    fn person(&self, one: &Connected) -> Option<Person> {
        Some(Person {
            site: one.site?,
            account: one.guest.account.clone(),
            name: one.guest.name.clone(),
            email: None,
            role: one.guest.role,
            place: one.place.clone(),
        })
    }

    fn send_away(&mut self, connection: Connection, reason: Closed) {
        if let Some(one) = self.people.get(&connection) {
            let closed = wire::write(&ToApp::Closed(reason));
            _ = one.out.say(closed.into());
        }
        self.leave(connection);
    }

    fn leave(&mut self, connection: Connection) {
        let gone = self.people.remove(&connection);
        if let Some(site) = gone.and_then(|one| one.site) {
            self.tell_all(None, &ToApp::Left(site));
        }
        if self.people.is_empty() {
            self.empty = Some(Instant::now());
        }
    }

    fn hear(&mut self, event: Event) -> Option<End> {
        match event {
            Event::Enter {
                connection,
                guest,
                out,
            } => {
                self.empty = None;
                let one = Connected {
                    guest,
                    out,
                    site: None,
                    place: None,
                };
                self.people.insert(connection, one);
            }
            Event::Say(connection, message, _) => return self.say(connection, message),
            Event::Leave(connection) => self.leave(connection),
            Event::File(bytes, said) => {
                let size = bytes.len() as u64;
                if self.came + size > FILES {
                    _ = said.send(false);
                } else {
                    let blob = self.room.folio().add_bytes(bytes.clone());
                    if self.given.contains(&blob.hash) {
                        _ = said.send(true);
                    } else {
                        self.came += size;
                        self.given.insert(blob.hash.clone());
                        let work = Work::File(blob.clone(), bytes, Some(said));
                        _ = self.work.journal.send(work);
                    }
                    self.let_loose(blob);
                }
            }
            Event::Give(hash, to) => _ = to.send(self.room.folio().bytes(&hash).cloned()),
            Event::Written(written) => return self.written(written),
            Event::Stop => return Some(End::Stopped),
        }
        self.tick_if_due()
    }

    /// Lets go of what is at hand for nothing.
    fn let_loose(&mut self, blob: Blob) {
        self.loose.retain(|other| *other != blob);
        self.loose.push_back(blob);
        let mut all: u64 = self.loose.iter().map(|blob| blob.size).sum();
        while all > LOOSE
            && self.loose.len() > 1
            && let Some(blob) = self.loose.pop_front()
        {
            all -= blob.size;
            self.room.folio().forget_bytes(&blob.hash);
        }
    }

    /// Somebody who talks all the time must not keep the clock from its work.
    fn tick_if_due(&mut self) -> Option<End> {
        match self.next() <= Duration::from_millis(5) {
            true => self.tick(),
            false => None,
        }
    }

    fn written(&mut self, written: Written) -> Option<End> {
        match written {
            Written::Journal(records) => {
                self.durable = records;
                self.speak();
                self.let_go();
            }
            Written::Saved(revision) => {
                self.saving = None;
                self.saving_authors.clear();
                self.saved = revision;
                if revision < self.room.revision() && self.unsaved.is_none() {
                    self.unsaved = Some(Instant::now());
                }
            }
            Written::Unsaved => {
                self.saving = None;
                self.authors.append(&mut self.saving_authors);
            }
            Written::Roles(roles) => {
                let mut out = Vec::new();
                for (connection, one) in &self.people {
                    let now = roles.iter().find(|(of, _)| *of == one.guest.account);
                    match now {
                        Some((_, None)) => out.push((*connection, Closed::NotAllowed)),
                        // They come back with what they may do now.
                        Some((_, Some(role))) if *role != one.guest.role => {
                            out.push((*connection, Closed::Restart));
                        }
                        _ => {}
                    }
                }
                for (connection, reason) in out {
                    self.send_away(connection, reason);
                }
            }
            Written::Lost => return Some(End::Lost),
            Written::Closed => return Some(End::Empty),
        }
        None
    }

    fn say(&mut self, connection: Connection, message: ToRoom) -> Option<End> {
        let one = self.people.get(&connection)?;
        match (message, one.site) {
            (ToRoom::Enter { protocol, seat }, _) => match protocol == wire::PROTOCOL {
                true => self.enter(connection, seat),
                false => {
                    self.send_away(connection, Closed::OtherVersion);
                }
            },
            // Everybody says hello first.
            (_, None) => self.leave(connection),
            (ToRoom::Submit(submit), Some(site)) => {
                return self.submit(connection, site, submit);
            }
            (ToRoom::Here(place), Some(site)) => {
                let place = place.filter(Place::is_small);
                if let Some(one) = self.people.get_mut(&connection) {
                    one.place.clone_from(&place);
                }
                self.tell_all(Some(connection), &ToApp::Here { site, place });
            }
            // Who has not taken yet what was said before can come back instead.
            (ToRoom::Again, Some(_)) if self.is_waiting(connection) => self.leave(connection),
            (ToRoom::Again, Some(_)) => self.enter(connection, None),
        }
        self.tick_if_due()
    }

    /// Whether something was said that the connection has not taken.
    fn is_waiting(&self, connection: Connection) -> bool {
        self.people[&connection].out.is_waiting()
            || self.said.iter().any(|(_, to, _)| to.contains(&connection))
    }

    /// Gives somebody the folio, or what they missed of it.
    fn enter(&mut self, connection: Connection, seat: Option<Seat>) {
        let guest = self.people[&connection].guest.clone();
        let own = self.people[&connection].site;
        // The changes that they know are ours, if no other server began after another state.
        let epochs = self.epochs.clone();
        let is_ours = |seat: &Seat| {
            let epoch = epochs.iter().position(|(id, _)| *id == seat.epoch);
            epoch.is_some_and(|epoch| match epochs.get(epoch + 1) {
                Some((_, revision)) => seat.revision <= *revision,
                None => true,
            })
        };
        let known = seat.filter(|seat| {
            let chair = self.chairs.get(&seat.site);
            chair.is_some_and(|chair| chair.key == seat.key && chair.account == guest.account)
        });
        let site = match (known.as_ref().map(|seat| seat.site), own) {
            (Some(site), _) | (None, Some(site)) => site,
            (None, None) => {
                let site = self.next_site;
                self.next_site += 1;
                let chair = Chair {
                    account: guest.account.clone(),
                    name: guest.name.clone(),
                    key: secret(),
                    last: (0, 0, String::new()),
                    came: chrono::Utc::now().timestamp(),
                };
                // If the record makes a new checkpoint, that has it.
                self.chairs.insert(site, chair.clone());
                self.record(&Record::Seat(site, chair));
                site
            }
        };
        if let Some(chair) = self.chairs.get_mut(&site) {
            chair.came = chrono::Utc::now().timestamp();
        }
        // Somebody who comes back can still be here, on a connection that is dead.
        let twice = self.people.iter();
        let twice = twice.filter(|(id, one)| **id != connection && one.site == Some(site));
        let twice: Vec<Connection> = twice.map(|(id, _)| *id).collect();
        for old in twice {
            self.leave(old);
        }
        if guest.role == Role::Suggest {
            self.track();
        }
        let from = known.filter(|seat| is_ours(seat) && self.room.knows(seat.revision));
        let since = from.and_then(|seat| {
            let since = self.room.since(seat.revision)?;
            Some(since.cloned().collect::<Vec<_>>())
        });
        let copy = match since {
            Some(_) => None,
            None => match self.room.folio().copy() {
                Ok(copy) => Some(copy),
                Err(error) => {
                    eprintln!("the folio could not be given: {error}");
                    self.leave(connection);
                    return;
                }
            },
        };
        let others = self.people.iter().filter(|(id, _)| **id != connection);
        let people = others.filter_map(|(_, one)| self.person(one)).collect();
        let chair = &self.chairs[&site];
        let (epoch, _) = self.epochs.last().expect("the room has begun");
        let welcome = Welcome {
            seat: Seat {
                epoch: epoch.clone(),
                site,
                key: chair.key.clone(),
                revision: self.room.revision(),
            },
            title: self.title.clone(),
            name: guest.name,
            role: guest.role,
            last: chair.last.0,
            since: since.unwrap_or_default(),
            copy,
            people,
        };
        self.tell(connection, &ToApp::Welcome(Box::new(welcome)));
        // A connection that is broken by now is not here any more.
        let Some(one) = self.people.get_mut(&connection) else {
            return;
        };
        let is_new = one.site.replace(site).is_none();
        if is_new && let Some(person) = self.person(&self.people[&connection]) {
            self.tell_all(Some(connection), &ToApp::Came(person));
        }
    }

    fn submit(&mut self, connection: Connection, site: Site, submit: Submit) -> Option<End> {
        let (number, revision, digest) = self.chairs[&site].last.clone();
        if submit.number <= number {
            // It came before, on a connection that broke.
            let taken = ToApp::Taken {
                number: submit.number,
                revision,
                digest,
            };
            if submit.number == number {
                self.tell(connection, &taken);
            }
            return None;
        }
        let guest = &self.people[&connection].guest;
        let (name, role) = (guest.name.clone(), guest.role);
        let number = submit.number;
        let at = now();
        let by = By {
            site,
            name: &name,
            role,
            at: &at,
        };
        if role == Role::Suggest {
            self.track();
        }
        if role.allows(&submit.change) && !self.room.has_files(&submit.change) {
            let reason = Refusal::Files;
            self.tell(connection, &ToApp::Refused { number, reason });
            return self.tick_if_due();
        }
        let taken = catch_unwind(AssertUnwindSafe(|| self.room.take(submit, &by)));
        let Ok(taken) = taken else {
            // What is wrong is in the change, and would be again the next time. The state may
            // be half of something: the room begins again from the journal.
            eprintln!("a change of {site} made an error in the program");
            let reason = Refusal::Broken;
            let refused = wire::write(&ToApp::Refused { number, reason });
            if let Some(one) = self.people.get(&connection) {
                _ = one.out.say(refused.into());
            }
            return Some(End::Lost);
        };
        match taken {
            Ok((made, place)) => {
                let digest = digest_of(&made);
                let taken = ToApp::Taken {
                    number,
                    revision: made.revision,
                    digest: digest.clone(),
                };
                self.made(Some(connection), made, digest);
                self.tell(connection, &taken);
                let mut people = self.people.values();
                if people.any(|one| one.site.is_some() && one.guest.role == Role::Suggest) {
                    self.track();
                }
                if place.is_some() {
                    if let Some(one) = self.people.get_mut(&connection) {
                        one.place.clone_from(&place);
                    }
                    self.tell_all(Some(connection), &ToApp::Here { site, place });
                }
            }
            Err(reason) => {
                if reason == Refusal::Broken {
                    eprintln!("a change of {site} was refused");
                }
                self.tell(connection, &ToApp::Refused { number, reason });
            }
        }
        self.tick_if_due()
    }

    /// Something new is in the folio.
    fn made(&mut self, by: Option<Connection>, made: Made, digest: String) {
        self.changed = Instant::now();
        self.unsaved.get_or_insert(self.changed);
        self.follows.get_or_insert(self.changed);
        // A picture that goes is only in the version that is saved now, and somebody can bring it
        // back. The host has it before the change.
        for blob in self.room.files_gone() {
            let bytes = self.room.folio().bytes(&blob.hash).cloned();
            if let Some(bytes) = bytes.filter(|_| self.given.insert(blob.hash.clone())) {
                let work = Work::File(blob.clone(), bytes, None);
                _ = self.work.journal.send(work);
            }
            self.let_loose(blob);
        }
        self.note(&made, digest.clone());
        // Nobody has it before the journal does.
        self.record(&Record::Made(Box::new(made.clone()), digest));
        self.tell_all(by, &ToApp::Made(made));
    }

    /// What the server itself does.
    fn do_here(&mut self, work: impl FnOnce(&mut Self, &By) -> Option<Made>) -> bool {
        let at = now();
        let by = By {
            site: 0,
            name: "",
            role: Role::Edit,
            at: &at,
        };
        let made = work(self, &by);
        let is_done = made.is_some();
        if let Some(made) = made {
            let digest = digest_of(&made);
            self.made(None, made, digest);
        }
        is_done
    }

    /// While there is somebody who only suggests, the changes of the documents are tracked.
    fn track(&mut self) {
        if self.room.folio().is_tracked() {
            return;
        }
        // So that in the journal nothing of the server stands between a sheet and what follows it.
        if self.follows.take().is_some() {
            self.follow();
        }
        self.do_here(|room, by| {
            let begin = |folio: &mut Folio| {
                let begun = folio.begin_tracking("Start of tracking");
                begun.unwrap_or_else(|error| {
                    eprintln!("the changes could not be tracked: {error}");
                    Change::default()
                })
            };
            room.room.follow(by, begin)
        });
    }

    /// The documents show what the sheets have now.
    fn follow(&mut self) {
        let is_done = self.do_here(|room, by| {
            let follower = &mut room.follower;
            let made = room.room.follow(by, |folio| follower.change(folio));
            follower.followed(room.room.folio());
            made
        });
        if is_done {
            // It follows from the sheets, which did not change.
            self.follows = None;
        }
    }
}
