//! A room that its server cannot read. This runs the room for the app, on the thread of the
//! connection: to the session it says what a server says that can read the folio.
//!
//! One of the apps keeps the room. It sends what the documents show of the sheets, writes the
//! whole folio now and then so that the entries before it can go, and saves the file.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
    time::Duration,
};

use folio_package::Container;
use folio_room::{
    Blob, Checkpoint, Closed, Entry, Folio, Ordered, Person, Place, RULES, Refusal, Revision, Role,
    Seat, Seq, Site, Submit, ToApp, ToRoom, Welcome, digest_of, wire,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::spawn_blocking,
    time::{Instant, sleep, sleep_until, timeout},
};
use tokio_tungstenite::tungstenite::{Bytes, Message};
use ureq::Agent;

use crate::{
    Link,
    connection::{Heard, Order, Refused, SILENCE, Socket, Talked, Tell, Tries, connect},
    home::{Account, Failed, Home, May, Name, Opened, Version},
    seal::{Held, Key, open, seal},
};

/// The largest message, in both directions.
const LARGEST: usize = 48 << 20;
/// The largest entry that is read, before it was compressed: the same for everybody.
const LARGEST_ENTRY: usize = 40 << 20;
const LARGEST_COPY: usize = 1 << 30;
const LARGEST_FILE: usize = 64 << 20;
const LONGEST_NAME: usize = 400;
/// How long after a change the documents follow the sheets.
const FOLLOW: Duration = Duration::from_millis(300);
/// The keeper writes the whole folio after so many entries, or so many bytes.
const MANY: (usize, usize) = (500, 4 << 20);
/// Before something that did not work is tried again.
const AGAIN: Duration = Duration::from_secs(3);
/// How often somebody looks whether others began to write.
const LOOK: Duration = Duration::from_secs(10);
/// The longest that saving takes when somebody leaves. What is not saved then, the next one saves.
const LEAVING: Duration = Duration::from_secs(120);

// What is said --------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
enum Kind {
    Change,
    Follow,
    Barrier,
    Checkpoint,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Say<'a> {
    Enter {
        rules: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        seat: Option<SeatHead<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        heard: Option<Seq>,
    },
    Begin {
        generation: u64,
        item_seq: i64,
    },
    Put {
        kind: Kind,
        number: u64,
        base: Seq,
        generation: u64,
        files: Vec<&'a str>,
    },
    Checkpoint {
        at: Seq,
        generation: u64,
        files: Vec<&'a str>,
    },
    Saved {
        at: Seq,
        item_seq: i64,
    },
    Here {
        generation: u64,
    },
    /// This app is about to go. Whether it has to save first is known once this is answered.
    Leave,
    Check {
        at: Seq,
        digest: String,
    },
}

#[derive(Serialize)]
struct SeatHead<'a> {
    room: &'a str,
    site: Site,
    key: &'a str,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Hear {
    Empty,
    Welcome(Box<Hello>),
    Entry(EntryHead),
    Refused {
        kind: Kind,
        number: u64,
        reason: Reason,
    },
    Came {
        person: PersonHead,
    },
    Left {
        site: Site,
    },
    Here {
        site: Site,
        generation: u64,
    },
    Keeper {
        #[serde(default)]
        site: Option<Site>,
        #[serde(default)]
        lock_token: Option<String>,
        #[serde(default)]
        saved: Seq,
    },
    Save,
    Leave,
    Generation {
        generation: u64,
    },
    Differs,
    Closed {
        reason: Over,
    },
    /// Something of a later server.
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Hello {
    room: String,
    site: Site,
    key: String,
    head: Seq,
    saved: Seq,
    may: May,
    item_seq: i64,
    people: Vec<PersonHead>,
    #[serde(default)]
    checkpoint: Option<CheckpointHead>,
}

#[derive(Deserialize)]
struct CheckpointHead {
    at: Seq,
    generation: u64,
}

#[derive(Deserialize)]
struct PersonHead {
    site: Site,
    #[serde(flatten)]
    account: Account,
    may: May,
}

#[derive(Deserialize)]
struct EntryHead {
    seq: Seq,
    site: Site,
    kind: Kind,
    number: u64,
    base: Seq,
    generation: u64,
    at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Reason {
    Behind,
    Generation,
    Files,
    TooLarge,
    #[serde(other)]
    NotAllowed,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Over {
    NotAllowed,
    OtherRules,
    Gone,
    Begun,
    #[serde(other)]
    Restart,
}

/// The length of the head, the head, and what is sealed.
fn message(head: &Say, sealed: &[u8]) -> Message {
    let head = serde_json::to_vec(head).expect("plain values");
    let size = u32::try_from(head.len()).expect("a head is small");
    let mut out = Vec::with_capacity(4 + head.len() + sealed.len());
    out.extend(size.to_be_bytes());
    out.extend(head);
    out.extend(sealed);
    Message::Binary(out.into())
}

fn heard(bytes: &Bytes) -> Option<(Hear, Bytes)> {
    let (size, rest) = bytes.split_first_chunk::<4>()?;
    let size = u32::from_be_bytes(*size) as usize;
    let head = serde_json::from_slice(rest.get(..size)?).ok()?;
    Some((head, bytes.slice(4 + size..)))
}

// What is sealed --------------------------------------------------------------------

/// A file of the folio as the room has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SealedFile {
    id: String,
    generation: u64,
}

/// By the hash of the file.
type Files = BTreeMap<String, SealedFile>;

#[derive(Serialize, Deserialize)]
struct Sent {
    submit: Submit,
    /// Who did it. Homes can know the same person by other names, and the name can become part of
    /// the text, so everybody takes this one.
    name: String,
    /// Where the files are that the change names.
    #[serde(default)]
    files: Files,
}

#[derive(Serialize, Deserialize)]
struct Whole {
    checkpoint: Checkpoint,
    files: Files,
}

#[derive(Serialize, Deserialize)]
struct Placed {
    /// Who it is. The home of somebody else may not know this person.
    name: String,
    revision: Revision,
    place: Option<Place>,
}

/// One that is held to nothing but its room.
fn held<'a>(kind: &'a str, room: &'a str, generation: u64) -> Held<'a> {
    Held {
        kind,
        room,
        generation,
        site: 0,
        number: 0,
        base: 0,
    }
}

// The room ------------------------------------------------------------------------------

/// What stays while connections come and go.
pub(crate) struct Sealed {
    agent: Agent,
    link: Link,
    tell: Tell,
    running: Option<Running>,
    /// What the session has may be wrong, so it gets the whole folio.
    is_wrong: bool,
    version: Option<Version>,
}

struct Running {
    id: String,
    ordered: Ordered,
    files: Files,
    /// The version of the file that the room began from. It has the files that the folio had then.
    item_seq: i64,
    /// The last place at which something changed, as far as is known, and up to which the file has
    /// everything.
    changed: Seq,
    saved: Seq,
}

/// What was asked of the home, or done apart.
enum Done {
    Opened(Result<Opened, Refused>),
    Version(Option<Version>),
    Given(String, Option<SealedFile>),
    Came(Arc<[u8]>),
    Saved(Seq, Result<i64, Failed>),
}

struct Here {
    account: Account,
    may: May,
    /// The name that they said themselves.
    name: String,
}

/// One connection.
struct Talk<'a> {
    own: &'a mut Sealed,
    home: Home,
    known: Opened,
    out: UnboundedSender<Message>,
    done: UnboundedSender<Done>,
    /// Files are tried for as long as this is there.
    is_there: Arc<()>,
    session: Option<Seat>,
    site: Site,
    key: String,
    may: May,
    here: BTreeMap<Site, Here>,
    inbox: VecDeque<(EntryHead, Bytes)>,
    /// Until this place the session is told nothing.
    head: Seq,
    is_welcome: bool,
    /// The number of the last change that went to the server.
    sent: u64,
    /// The key that it was sealed with.
    sent_generation: u64,
    /// The files that it names.
    sent_files: Vec<String>,
    place: Option<(Revision, Option<Place>)>,
    // The keeper.
    is_keeper: bool,
    token: Option<String>,
    follow_at: Option<Instant>,
    is_following: bool,
    barrier_at: Option<Instant>,
    is_barrier_sent: bool,
    since: (usize, usize),
    save_at: Option<Instant>,
    is_saving: bool,
    // What is asked of the home.
    is_asking: bool,
    ask_at: Option<Instant>,
    /// Something was refused for its key, and goes again with the new one.
    is_waiting_for_key: bool,
    /// Those whose name the home does not know either.
    nameless: BTreeSet<Account>,
    wanted: BTreeMap<String, Blob>,
    is_version_asked: bool,
    leaving: Option<Instant>,
    /// It was said that this app goes, and the server answered.
    is_said: bool,
    is_answered: bool,
    /// Nobody has the folio open here any more.
    is_closed: bool,
}

fn at_most<T>(value: &mut Option<T>, new: T)
where
    T: Ord + Copy,
{
    *value = Some(value.map_or(new, |old| old.min(new)));
}

/// Does something that waits, on a thread of its own.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    spawn_blocking(work).await.ok()
}

impl Sealed {
    pub fn new(agent: Agent, link: Link, tell: Tell) -> Self {
        Self {
            agent,
            link,
            tell,
            running: None,
            is_wrong: false,
            version: None,
        }
    }

    async fn fetch(&mut self, home: &Home, item_seq: i64) -> Result<&Version, Refused> {
        if self.version.as_ref().map(|one| one.item_seq) != Some(item_seq) {
            let home = home.clone();
            let version = apart(move || home.version(item_seq)).await.flatten();
            self.version = Some(version.ok_or(Refused::Broken)?);
        }
        Ok(self.version.as_ref().expect("it was fetched"))
    }

    /// Enters the room, and stays for as long as the connection does.
    pub async fn talk(
        &mut self,
        pass: &mut String,
        count: &mut u64,
        orders: &mut UnboundedReceiver<Order>,
    ) -> Result<Talked, Refused> {
        let mut home = Home::new(self.agent.clone(), self.link.clone(), pass.clone());
        let known = {
            let home = home.clone();
            apart(move || home.open()).await.ok_or(Refused::Broken)??
        };
        if known.pass != *pass {
            pass.clone_from(&known.pass);
            home.pass.clone_from(&known.pass);
            self.tell.tell(Heard::Pass(known.pass.clone()));
        }
        *count += 1;
        if !self.tell.tell(Heard::Connected(*count)) {
            return Ok(Talked::Over);
        }
        let session = loop {
            match timeout(Duration::from_secs(20), orders.recv()).await {
                Ok(None) => return Ok(Talked::Over),
                Ok(Some(Order::Say(of, bytes))) if of == *count => {
                    if let Ok(ToRoom::Enter { seat, .. }) = wire::read(&bytes, LARGEST) {
                        break seat;
                    }
                }
                Ok(Some(_)) => {}
                Err(_) => return Err(Refused::Broken),
            }
        };
        if !known.is_open && known.may == May::Edit {
            if known.is_locked {
                return Err(Refused::Locked);
            }
            // A new room has to begin soon after it was asked for.
            self.fetch(&home, known.item_seq).await?;
        }
        let address = self.link.address(&["connect"]);
        let (mut socket, _) = connect(address, &home.pass, LARGEST).await?;
        // A session that has no room yet says so with an empty name.
        let seat = session.as_ref().filter(|seat| !seat.epoch.is_empty());
        let running = self.running.as_ref();
        let running = running.filter(|one| seat.is_some_and(|seat| seat.epoch == one.id));
        let enter = Say::Enter {
            rules: RULES,
            seat: seat.map(|seat| SeatHead {
                room: &seat.epoch,
                site: seat.site,
                key: &seat.key,
            }),
            heard: running.map(|one| one.ordered.heard()),
        };
        say(&mut socket, message(&enter, &[])).await?;
        let (hello, sealed) = loop {
            let (head, sealed) = listen(&mut socket).await?;
            match head {
                Hear::Welcome(hello) => break (*hello, sealed),
                Hear::Empty => {
                    let version = self.fetch(&home, known.item_seq).await?;
                    let whole = first(version).ok_or(Refused::Busy)?;
                    let held = held("checkpoint", "0", known.generation);
                    let sealed = seal(&known.keys[&known.generation], &held, &whole);
                    if sealed.len() + 1024 > LARGEST {
                        eprintln!("the folio is too large for this room");
                        return Err(Refused::Busy);
                    }
                    let begin = Say::Begin {
                        generation: known.generation,
                        item_seq: known.item_seq,
                    };
                    say(&mut socket, message(&begin, &sealed)).await?;
                }
                Hear::Closed { reason: Over::Gone } if known.may == May::View => {
                    drop(socket);
                    return self.only_read(&home, known, *count, orders).await;
                }
                Hear::Closed { reason } => return over(reason),
                _ => {}
            }
        };
        if let Some(checkpoint) = &hello.checkpoint {
            let new = whole(&known, &hello.room, checkpoint, &sealed);
            let Some(Whole {
                checkpoint: folio,
                files,
            }) = new
            else {
                eprintln!("the folio of the room cannot be read");
                return Err(Refused::Broken);
            };
            let ordered = Ordered::open(&folio, checkpoint.at).map_err(|error| {
                eprintln!("the folio of the room cannot be opened: {error}");
                Refused::Broken
            })?;
            // What is here already need not come again.
            let old = self.running.take();
            let is_unsaved = checkpoint.at > hello.saved;
            let mut new = Running {
                id: hello.room.clone(),
                ordered,
                files,
                item_seq: hello.item_seq,
                changed: if is_unsaved { checkpoint.at } else { 0 },
                saved: hello.saved,
            };
            if let Some(mut old) = old {
                for blob in new.ordered.folio().missing() {
                    if let Some(bytes) = old.ordered.folio().bytes(&blob.hash).cloned() {
                        new.ordered.folio().add_bytes(bytes);
                    }
                }
            }
            self.running = Some(new);
        }
        let Some(running) = &mut self.running else {
            return Err(Refused::Broken);
        };
        running.saved = running.saved.max(hello.saved);
        let (out, outs) = unbounded_channel();
        let (done, dones) = unbounded_channel();
        let since = Seq::saturating_sub(hello.head, running.ordered.heard());
        let talk = Talk {
            site: hello.site,
            key: hello.key,
            may: hello.may,
            head: hello.head,
            here: hello
                .people
                .into_iter()
                .map(|one| {
                    let PersonHead { site, account, may } = one;
                    let name = String::new();
                    (site, Here { account, may, name })
                })
                .collect(),
            own: self,
            home,
            known,
            out,
            done,
            is_there: Arc::new(()),
            session,
            inbox: VecDeque::new(),
            is_welcome: false,
            sent: 0,
            sent_generation: 0,
            sent_files: Vec::new(),
            place: None,
            is_keeper: false,
            token: None,
            follow_at: Some(Instant::now() + FOLLOW),
            is_following: false,
            // Entries that waited here can be of older rules, or of a keeper that is gone.
            barrier_at: (since > 0).then(Instant::now),
            is_barrier_sent: false,
            since: (0, 0),
            save_at: None,
            is_saving: false,
            is_asking: false,
            ask_at: None,
            is_waiting_for_key: false,
            nameless: BTreeSet::new(),
            wanted: BTreeMap::new(),
            is_version_asked: false,
            leaving: None,
            is_said: false,
            is_answered: false,
            is_closed: false,
        };
        talk.run(socket, *count, orders, outs, dones).await
    }

    /// Nobody writes, and this person only reads: they see the last version of the file. Looks from
    /// time to time whether somebody began.
    async fn only_read(
        &mut self,
        home: &Home,
        known: Opened,
        count: u64,
        orders: &mut UnboundedReceiver<Order>,
    ) -> Result<Talked, Refused> {
        let tell = self.tell.clone();
        let version = self.fetch(home, known.item_seq).await?;
        let copy = Folio::open(&version.entries).and_then(|mut folio| folio.copy());
        let copy = copy.map_err(|error| {
            eprintln!("the folio cannot be opened: {error}");
            Refused::Busy
        })?;
        let name = known.names.get(&known.account);
        let name = name.map(|one| one.name.clone());
        let welcome = Welcome {
            seat: Seat {
                epoch: String::new(),
                site: 0,
                key: String::new(),
                revision: 0,
            },
            title: known.title,
            name: name.unwrap_or_default(),
            role: Role::View,
            last: 0,
            since: Vec::new(),
            copy: Some(copy),
            people: Vec::new(),
        };
        tell.tell(Heard::Message(Box::new(ToApp::Welcome(Box::new(welcome)))));
        loop {
            tokio::select! {
                order = orders.recv() => match order {
                    None => return Ok(Talked::Over),
                    Some(Order::Give(blob)) => {
                        if let Some(bytes) = version.files.get(&blob.hash) {
                            tell.tell(Heard::File(bytes.clone()));
                        }
                    }
                    Some(Order::Say(of, _)) if of != count => {}
                    Some(_) => {}
                },
                () = sleep(LOOK) => {
                    let home = home.clone();
                    let now = apart(move || home.open()).await.ok_or(Refused::Broken)??;
                    let is_same = now.item_seq == known.item_seq && now.may == May::View;
                    if now.is_open || !is_same {
                        return Ok(Talked::Again);
                    }
                }
            }
        }
    }
}

/// The folio of a file as the first checkpoint of a room.
fn first(version: &Version) -> Option<Vec<u8>> {
    let checkpoint = Folio::open(&version.entries).and_then(|folio| {
        let mut ordered = Ordered::new(folio);
        ordered.checkpoint()
    });
    match checkpoint {
        Ok(Some(checkpoint)) => Some(wire::write(&Whole {
            checkpoint,
            files: Files::new(),
        })),
        Ok(None) => {
            eprintln!("the documents of the folio do not come to follow its sheets");
            None
        }
        Err(error) => {
            eprintln!("the folio cannot be opened: {error}");
            None
        }
    }
}

fn whole(known: &Opened, room: &str, head: &CheckpointHead, sealed: &[u8]) -> Option<Whole> {
    // The first one was written before the room had a name.
    let room = if head.at == 0 { "0" } else { room };
    let held = Held {
        base: head.at,
        ..held("checkpoint", room, head.generation)
    };
    read(
        known.keys.get(&head.generation)?,
        &held,
        sealed,
        LARGEST_COPY,
    )
}

fn read<T: DeserializeOwned>(key: &Key, held: &Held, sealed: &[u8], limit: usize) -> Option<T> {
    wire::read(&open(key, held, sealed)?, limit).ok()
}

async fn say(socket: &mut Socket, message: Message) -> Result<(), Refused> {
    let sent = timeout(Duration::from_secs(600), socket.send(message)).await;
    sent.map_err(|_| Refused::Broken)?
        .map_err(|_| Refused::Broken)
}

async fn listen(socket: &mut Socket) -> Result<(Hear, Bytes), Refused> {
    loop {
        match timeout(SILENCE, socket.next()).await {
            Ok(Some(Ok(Message::Binary(bytes)))) => return heard(&bytes).ok_or(Refused::Broken),
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            _ => return Err(Refused::Broken),
        }
    }
}

fn over(reason: Over) -> Result<Talked, Refused> {
    match reason {
        Over::NotAllowed => Err(Refused::Closed(Closed::NotAllowed)),
        Over::OtherRules => Err(Refused::Closed(Closed::OtherVersion)),
        Over::Begun => Ok(Talked::Again),
        // Whether the file is gone, the home says.
        Over::Gone | Over::Restart => Ok(Talked::Broken),
    }
}

impl Talk<'_> {
    fn running(&mut self) -> &mut Running {
        self.own.running.as_mut().expect("the room is here")
    }

    fn ordered(&mut self) -> &mut Ordered {
        &mut self.running().ordered
    }

    fn tell(&self, message: ToApp) {
        self.own.tell.tell(Heard::Message(Box::new(message)));
    }

    fn say(&self, head: &Say, sealed: &[u8]) {
        _ = self.out.send(message(head, sealed));
    }

    async fn run(
        mut self,
        socket: Socket,
        count: u64,
        orders: &mut UnboundedReceiver<Order>,
        mut outs: UnboundedReceiver<Message>,
        mut dones: UnboundedReceiver<Done>,
    ) -> Result<Talked, Refused> {
        let (mut sink, mut stream) = socket.split();
        // Sending something large does not keep it from hearing.
        let sends = tokio::spawn(async move {
            while let Some(message) = outs.recv().await {
                if sink.send(message).await.is_err() {
                    return;
                }
            }
            _ = sink.close().await;
        });
        let mut last = Instant::now();
        let ended = loop {
            if let Err(refused) = self.tick() {
                break Err(refused);
            }
            let is_left = self.is_left();
            self.own.tell.holds.set(!is_left);
            if is_left && self.is_closed {
                break Ok(Talked::Over);
            }
            let wake = self.next().min(last + SILENCE);
            tokio::select! {
                message = stream.next() => {
                    last = Instant::now();
                    let bytes = match message {
                        Some(Ok(Message::Binary(bytes))) => bytes,
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                        _ => break Ok(Talked::Broken),
                    };
                    let Some((head, sealed)) = heard(&bytes) else {
                        break Ok(Talked::Broken);
                    };
                    if let Some(ended) = self.hear(head, sealed) {
                        break ended;
                    }
                }
                Some(done) = dones.recv() => if let Err(refused) = self.is_done(done) {
                    break Err(refused);
                },
                order = orders.recv(), if !self.is_closed => match order {
                    None => {
                        self.is_closed = true;
                        self.leaving.get_or_insert(Instant::now());
                    }
                    Some(Order::Leave) => self.leaving = Some(Instant::now()),
                    Some(Order::Say(of, bytes)) if of == count => self.do_as_told(&bytes),
                    Some(Order::Say(..) | Order::Now) => {}
                    Some(Order::Give(blob)) => self.want(blob),
                    Some(Order::Take(hash, bytes)) => self.give(hash, bytes),
                },
                () = sleep_until(wake) => {
                    if last.elapsed() >= SILENCE {
                        break Ok(Talked::Broken);
                    }
                }
            }
        };
        // What was said last still goes.
        drop(self);
        _ = timeout(Duration::from_secs(5), sends).await;
        ended
    }

    // The session ----------------------------------------------------------------------

    fn do_as_told(&mut self, bytes: &[u8]) {
        match wire::read(bytes, LARGEST_COPY) {
            Ok(ToRoom::Submit(submit)) => self.submit(submit),
            Ok(ToRoom::Here(place)) => {
                let revision = self.ordered().revision();
                self.place = Some((revision, place));
                self.say_place();
            }
            Ok(ToRoom::Again) => self.welcome(true),
            Ok(ToRoom::Enter { .. }) | Err(_) => {}
        }
    }

    fn submit(&mut self, submit: Submit) {
        if !self.is_welcome {
            return;
        }
        let (site, number) = (self.site, submit.number);
        let numbers = self.ordered().numbers(site);
        if number <= numbers.heard {
            // It came before, on a connection that broke. Whether it did something is known.
            if number > numbers.done {
                self.refuse(number, Refusal::Broken);
            }
            return;
        }
        let Some(base) = self.ordered().place_of(submit.base) else {
            self.own.tell.tell(Heard::Again);
            return;
        };
        let mut files = Files::new();
        for blob in submit.change.blobs() {
            let running = self.own.running.as_mut().expect("the room is here");
            if let Some(file) = running.files.get(&blob.hash) {
                files.insert(blob.hash.clone(), file.clone());
            } else if !running.ordered.folio().has_file(&blob.hash) {
                return self.refuse(number, Refusal::Files);
            }
        }
        if let Some(place) = &submit.place {
            self.place = Some((submit.base, Some(place.clone())));
        }
        self.sent = number;
        self.sent_generation = self.known.generation;
        self.sent_files = files.keys().cloned().collect();
        let name = self.name();
        let sent = Sent {
            submit,
            name,
            files,
        };
        self.put(Kind::Change, number, base, Some(&sent));
    }

    fn refuse(&self, number: u64, reason: Refusal) {
        self.tell(ToApp::Refused { number, reason });
    }

    fn put(&mut self, kind: Kind, number: u64, base: Seq, sent: Option<&Sent>) {
        let generation = self.known.generation;
        let id = self.running().id.clone();
        let held = Held {
            site: self.site,
            number,
            base,
            ..held(word(kind), &id, generation)
        };
        let sealed = sent.map(|sent| {
            let key = &self.known.keys[&generation];
            seal(key, &held, &wire::write(sent))
        });
        let files = sent.iter().flat_map(|sent| sent.files.values());
        let put = Say::Put {
            kind,
            number,
            base,
            generation,
            files: files.map(|file| file.id.as_str()).collect(),
        };
        self.say(&put, &sealed.unwrap_or_default());
    }

    fn say_place(&mut self) {
        if !self.is_welcome {
            return;
        }
        let now = (self.ordered().revision(), None);
        let (revision, place) = self.place.clone().unwrap_or(now);
        let name = self.name();
        let generation = self.known.generation;
        let id = self.running().id.clone();
        let held = Held {
            site: self.site,
            ..held("here", &id, generation)
        };
        let placed = wire::write(&Placed {
            name,
            revision,
            place,
        });
        let sealed = seal(&self.known.keys[&generation], &held, &placed);
        self.say(&Say::Here { generation }, &sealed);
    }

    /// The name of this person.
    fn name(&self) -> String {
        let name = self.known.names.get(&self.known.account);
        name.map(|one| one.name.clone()).unwrap_or_default()
    }

    fn person(&self, site: Site, here: &Here) -> Person {
        let known = self.known.names.get(&here.account);
        let said = Some(here.name.as_str()).filter(|name| !name.is_empty());
        // What only is an address gives way to the name that they say themselves.
        let name = known.and_then(Name::real).or(said);
        let name = name.or(known.map(|one| one.name.as_str()));
        Person {
            site,
            account: here.account.text(),
            name: name.unwrap_or_default().to_owned(),
            email: known.and_then(|one| one.email.clone()),
            role: here.may.role(),
            place: None,
        }
    }

    /// All that the room has heard is here: the session gets what it does not have.
    fn welcome(&mut self, is_whole: bool) {
        let running = self.own.running.as_mut().expect("the room is here");
        let known = self.session.as_ref();
        let known = known.filter(|seat| seat.epoch == running.id && !is_whole);
        let since = known.and_then(|seat| running.ordered.room().since(seat.revision));
        let since = since.map(|since| since.cloned().collect::<Vec<_>>());
        let copy = match since {
            Some(_) => None,
            None => match running.ordered.folio().copy() {
                Ok(copy) => Some(copy),
                Err(error) => return eprintln!("the folio could not be copied: {error}"),
            },
        };
        let seat = Seat {
            epoch: running.id.clone(),
            site: self.site,
            key: self.key.clone(),
            revision: running.ordered.revision(),
        };
        let last = running.ordered.numbers(self.site).done;
        let others = self.here.iter().filter(|(site, _)| **site != self.site);
        let name = self.name();
        self.tell(ToApp::Welcome(Box::new(Welcome {
            seat,
            title: self.known.title.clone(),
            name,
            role: self.may.role(),
            last,
            since: since.unwrap_or_default(),
            copy,
            people: others
                .map(|(site, here)| self.person(*site, here))
                .collect(),
        })));
        self.is_welcome = true;
        self.say_place();
        self.own.is_wrong = false;
    }

    // The room ---------------------------------------------------------------------------

    /// Something, if the connection is over with it.
    fn hear(&mut self, head: Hear, sealed: Bytes) -> Option<Result<Talked, Refused>> {
        match head {
            Hear::Entry(head) => self.inbox.push_back((head, sealed)),
            Hear::Refused {
                kind,
                number,
                reason,
            } => self.was_refused(kind, number, reason),
            Hear::Came { person } => {
                let PersonHead { site, account, may } = person;
                let name = String::new();
                let here = Here { account, may, name };
                if self.is_new(&here.account) {
                    self.ask_at = Some(Instant::now());
                }
                if self.is_welcome && site != self.site {
                    self.tell(ToApp::Came(self.person(site, &here)));
                }
                self.here.insert(site, here);
                self.say_place();
            }
            Hear::Left { site } => {
                self.here.remove(&site);
                if self.is_welcome {
                    self.tell(ToApp::Left(site));
                }
            }
            Hear::Here { site, generation } => self.is_at(site, generation, &sealed),
            Hear::Keeper {
                site,
                lock_token,
                saved,
            } => {
                let running = self.running();
                running.saved = running.saved.max(saved);
                let is_keeper = site == Some(self.site);
                if is_keeper && !self.is_keeper {
                    // The last one may have left something undone.
                    (self.is_following, self.is_barrier_sent) = (false, false);
                    self.follow_at = Some(Instant::now());
                }
                self.is_keeper = is_keeper;
                self.token = lock_token.filter(|_| is_keeper);
            }
            Hear::Leave => self.is_answered = true,
            Hear::Save => self.save_at = Some(Instant::now()),
            Hear::Generation { generation } => {
                if generation != self.known.generation {
                    self.ask_at = Some(Instant::now());
                }
            }
            Hear::Differs => {
                eprintln!("the folio is not as the others have it, and comes again");
                self.own.running = None;
                self.own.is_wrong = true;
                return Some(Ok(Talked::Again));
            }
            Hear::Closed { reason } => return Some(over(reason)),
            Hear::Welcome(_) | Hear::Empty | Hear::Other => {}
        }
        None
    }

    fn was_refused(&mut self, kind: Kind, number: u64, reason: Reason) {
        match (kind, reason) {
            // What came meanwhile is heard before this, so it is not behind any more.
            (Kind::Change, Reason::Behind) => _ = self.own.tell.tell(Heard::Again),
            (Kind::Change, Reason::Generation) => {
                self.is_waiting_for_key = true;
                self.send_with_new_key();
            }
            (Kind::Change, Reason::Files) => {
                for hash in std::mem::take(&mut self.sent_files) {
                    self.running().files.remove(&hash);
                }
                self.refuse(number, Refusal::Files);
            }
            (Kind::Change, Reason::TooLarge) => self.refuse(number, Refusal::TooLarge),
            (Kind::Change, Reason::NotAllowed) => self.refuse(number, Refusal::Role),
            (Kind::Follow, _) => {
                self.is_following = false;
                self.follow_at = Some(Instant::now() + FOLLOW);
            }
            (Kind::Barrier | Kind::Checkpoint, _) => {
                self.is_barrier_sent = false;
                self.barrier_at = Some(Instant::now() + AGAIN);
            }
        }
        if reason == Reason::Generation {
            at_most(&mut self.ask_at, Instant::now());
        }
    }

    fn is_at(&mut self, site: Site, generation: u64, sealed: &[u8]) {
        let id = self.running().id.clone();
        let held = Held {
            site,
            ..held("here", &id, generation)
        };
        let key = self.known.keys.get(&generation);
        let placed = key.and_then(|key| read::<Placed>(key, &held, sealed, 1 << 20));
        let Some(Placed {
            name,
            revision,
            place,
        }) = placed
        else {
            return;
        };
        if let Some(here) = self.here.get_mut(&site)
            && here.name != name
            && name.len() <= LONGEST_NAME
        {
            here.name = name;
            let here = &self.here[&site];
            let known = self.known.names.get(&here.account);
            if self.is_welcome && known.and_then(Name::real).is_none() {
                self.tell(ToApp::Came(self.person(site, here)));
            }
        }
        if self.is_welcome {
            let place = place.filter(Place::is_small);
            let room = self.ordered().room();
            let place = place.and_then(|place| room.place_now(&place, revision));
            self.tell(ToApp::Here { site, place });
        }
    }

    /// Whether the home may know a name that is not known here.
    fn is_new(&self, account: &Account) -> bool {
        !self.known.names.contains_key(account) && !self.nameless.contains(account)
    }

    /// Takes what came, in its order. An entry whose key is not here yet waits, and all after it.
    fn take(&mut self) -> Result<(), Refused> {
        while let Some((head, sealed)) = self.inbox.pop_front() {
            if head.seq <= self.ordered().heard() {
                continue;
            }
            if !self.ordered().is_next(head.seq) {
                eprintln!("an entry of the room is missing");
                return Err(Refused::Broken);
            }
            if head.kind == Kind::Barrier {
                self.barrier(&head);
            } else {
                if !self.known.keys.contains_key(&head.generation) {
                    self.inbox.push_front((head, sealed));
                    if !self.is_asking {
                        at_most(&mut self.ask_at, Instant::now());
                    }
                    return Ok(());
                }
                self.entry(&head, &sealed);
            }
            self.catch_up();
        }
        self.catch_up();
        Ok(())
    }

    fn catch_up(&mut self) {
        if !self.is_welcome && self.ordered().heard() >= self.head {
            let is_wrong = self.own.is_wrong;
            self.welcome(is_wrong);
        }
    }

    fn entry(&mut self, head: &EntryHead, sealed: &[u8]) {
        let EntryHead { seq, site, .. } = *head;
        let running = self.own.running.as_mut().expect("the room is here");
        let held = Held {
            site,
            number: head.number,
            base: head.base,
            ..held(word(head.kind), &running.id, head.generation)
        };
        let key = &self.known.keys[&head.generation];
        let sent = read::<Sent>(key, &held, sealed, LARGEST_ENTRY);
        let sent = sent.filter(|sent| sent.submit.change.blobs().all(Blob::is_valid));
        let (submit, name, files) = match sent {
            Some(sent) => (Some(sent.submit), sent.name, sent.files),
            None => (None, String::new(), Files::new()),
        };
        for (hash, file) in files {
            let key = self.known.keys.get(&file.generation);
            if let (Some(blob), Some(key)) = (self.wanted.get(&hash), key) {
                let room = &running.id;
                get(
                    &self.home,
                    &self.is_there,
                    &self.done,
                    room,
                    *key,
                    blob,
                    &file,
                );
            }
            running.files.entry(hash).or_insert(file);
        }
        let follows = head.kind == Kind::Follow;
        let taken = running.ordered.take(Entry {
            seq,
            site,
            follows,
            number: head.number,
            base: head.base,
            name: &name,
            at: &head.at,
            submit,
        });
        running.changed = running.changed.max(running.ordered.changed());
        self.since.0 += 1;
        self.since.1 += sealed.len();
        self.follow_at.get_or_insert(Instant::now() + FOLLOW);
        let is_own = site == self.site && !follows;
        self.is_following &= !(follows && site == self.site);
        if !self.is_welcome {
            return;
        }
        match taken {
            Some((made, place)) => {
                let revision = made.revision;
                self.tell(match is_own {
                    true => ToApp::Taken {
                        number: made.number,
                        revision,
                        digest: digest_of(&made),
                    },
                    false => ToApp::Made(made),
                });
                match is_own {
                    true if place.is_some() => self.place = Some((revision, place)),
                    false if place.is_some() => self.tell(ToApp::Here { site, place }),
                    _ => {}
                }
            }
            None if is_own => self.refuse(head.number, Refusal::Broken),
            None => {}
        }
    }

    /// Everybody is exactly here now.
    fn barrier(&mut self, head: &EntryHead) {
        self.ordered().barrier(head.seq);
        self.since = (0, 0);
        self.is_barrier_sent = false;
        if !self.is_welcome {
            return;
        }
        let digest = self.ordered().digest();
        self.say(
            &Say::Check {
                at: head.seq,
                digest,
            },
            &[],
        );
        if self.is_keeper {
            self.write_all(head.seq);
        }
    }

    fn write_all(&mut self, at: Seq) {
        let running = self.own.running.as_mut().expect("the room is here");
        let checkpoint = match running.ordered.checkpoint() {
            Ok(Some(checkpoint)) => checkpoint,
            Ok(None) => {
                // Something has to follow first, and then there is another barrier.
                self.follow_at = Some(Instant::now());
                self.barrier_at = Some(Instant::now() + FOLLOW);
                return;
            }
            Err(error) => return eprintln!("the folio could not be written: {error}"),
        };
        let blobs = checkpoint.copy.blobs.values();
        let files = blobs.filter_map(|blob| {
            let file = running.files.get(&blob.hash)?;
            Some((blob.hash.clone(), file.clone()))
        });
        let files: Files = files.collect();
        let generation = self.known.generation;
        let held = Held {
            base: at,
            ..held("checkpoint", &running.id, generation)
        };
        let whole = wire::write(&Whole {
            checkpoint,
            files: files.clone(),
        });
        let sealed = seal(&self.known.keys[&generation], &held, &whole);
        if sealed.len() + 1024 > LARGEST {
            return eprintln!("the folio is too large to be written into its room");
        }
        let files = files.values().map(|file| file.id.as_str()).collect();
        let head = Say::Checkpoint {
            at,
            generation,
            files,
        };
        self.say(&head, &sealed);
    }

    // Files ------------------------------------------------------------------------------

    fn want(&mut self, blob: Blob) {
        let running = self.own.running.as_mut().expect("the room is here");
        if let Some(bytes) = running.ordered.folio().bytes(&blob.hash) {
            self.own.tell.tell(Heard::File(bytes.clone()));
            return;
        }
        let version = self.own.version.as_ref();
        let version = version.filter(|one| one.item_seq == running.item_seq);
        if let Some(bytes) = version.and_then(|one| one.files.get(&blob.hash)) {
            return self.came(bytes.clone());
        }
        let is_new = !self.wanted.contains_key(&blob.hash);
        self.wanted.insert(blob.hash.clone(), blob.clone());
        if !is_new {
            return;
        }
        if let Some(file) = running.files.get(&blob.hash) {
            if let Some(key) = self.known.keys.get(&file.generation) {
                get(
                    &self.home,
                    &self.is_there,
                    &self.done,
                    &running.id,
                    *key,
                    &blob,
                    file,
                );
            }
        } else if version.is_none() && !self.is_version_asked {
            // It was in the folio when the room began.
            self.is_version_asked = true;
            let (home, item_seq) = (self.home.clone(), running.item_seq);
            let mut tries = Tries::new(&self.is_there);
            let done = self.done.clone();
            spawn_blocking(move || {
                let version = tries.find_map(|()| home.version(item_seq));
                _ = done.send(Done::Version(version));
            });
        }
    }

    fn came(&mut self, bytes: Arc<[u8]>) {
        let blob = self.ordered().folio().add_bytes(bytes.clone());
        self.wanted.remove(&blob.hash);
        self.own.tell.tell(Heard::File(bytes));
    }

    /// A file goes to the room before what names it.
    fn give(&mut self, hash: String, bytes: Arc<[u8]>) {
        let running = self.own.running.as_mut().expect("the room is here");
        running.ordered.folio().add_bytes(bytes.clone());
        if running.files.contains_key(&hash) {
            self.own.tell.tell(Heard::Sent(hash, true));
            return;
        }
        if bytes.len() + 64 > LARGEST_FILE {
            self.own.tell.tell(Heard::Sent(hash, false));
            return;
        }
        let generation = self.known.generation;
        let (key, room) = (self.known.keys[&generation], running.id.clone());
        let (home, done) = (self.home.clone(), self.done.clone());
        let tries = Tries::new(&self.is_there);
        spawn_blocking(move || {
            let sealed = seal(&key, &held("file", &room, generation), &bytes);
            let id = format!("sha256:{:x}", Sha256::digest(&sealed));
            for () in tries {
                match home.put_file(&id, &sealed) {
                    Ok(()) => {
                        let file = SealedFile { id, generation };
                        _ = done.send(Done::Given(hash, Some(file)));
                        return;
                    }
                    // The room will never take it.
                    Err(Some(400 | 413)) => {
                        _ = done.send(Done::Given(hash, None));
                        return;
                    }
                    Err(_) => {}
                }
            }
        });
    }

    // What was done apart -----------------------------------------------------------------

    fn is_done(&mut self, done: Done) -> Result<(), Refused> {
        match done {
            Done::Opened(opened) => {
                self.is_asking = false;
                match opened {
                    Ok(known) => self.know(known),
                    Err(Refused::Closed(closed)) => return Err(Refused::Closed(closed)),
                    Err(_) => self.ask_at = Some(Instant::now() + AGAIN),
                }
            }
            Done::Version(version) => {
                self.is_version_asked = false;
                if version.is_some() {
                    self.own.version = version;
                    for blob in std::mem::take(&mut self.wanted).into_values() {
                        self.want(blob);
                    }
                }
            }
            Done::Given(hash, file) => {
                let is_taken = file.is_some();
                if let Some(file) = file {
                    self.running().files.insert(hash.clone(), file);
                }
                self.own.tell.tell(Heard::Sent(hash, is_taken));
            }
            Done::Came(bytes) => self.came(bytes),
            Done::Saved(at, saved) => self.was_saved(at, saved),
        }
        Ok(())
    }

    fn know(&mut self, known: Opened) {
        let old = std::mem::replace(&mut self.known, known);
        let people = self.here.values().map(|here| &here.account);
        let nameless = people.filter(|one| !self.known.names.contains_key(one));
        self.nameless = nameless.cloned().collect();
        for (site, here) in &self.here {
            let is_new = old.names.get(&here.account) != self.known.names.get(&here.account);
            if self.is_welcome && is_new && *site != self.site {
                self.tell(ToApp::Came(self.person(*site, here)));
            }
        }
        self.send_with_new_key();
        if self.is_waiting_for_key {
            // The home does not have the new key yet.
            self.ask_at = Some(Instant::now() + AGAIN);
        }
        let next = self.inbox.front();
        if next.is_some_and(|(head, _)| !self.known.keys.contains_key(&head.generation)) {
            self.ask_at = Some(Instant::now() + AGAIN);
        }
    }

    /// The new key can be here before it is said that the old one was refused.
    fn send_with_new_key(&mut self) {
        if self.is_waiting_for_key && self.known.generation != self.sent_generation {
            self.is_waiting_for_key = false;
            self.own.tell.tell(Heard::Again);
        }
    }

    // What the keeper does -----------------------------------------------------------------

    fn next(&self) -> Instant {
        let soon = Instant::now() + Duration::from_secs(5);
        let all = [self.follow_at, self.barrier_at, self.save_at, self.ask_at];
        let next = all.into_iter().flatten().min();
        let next = next.map_or(soon, |next| next.min(soon));
        next.max(Instant::now() + Duration::from_millis(5))
    }

    /// What has to happen by itself.
    fn tick(&mut self) -> Result<(), Refused> {
        self.take()?;
        let now = Instant::now();
        let is_due = |at: Option<Instant>| at.is_some_and(|at| at <= now);
        if is_due(self.ask_at) && !self.is_asking {
            self.ask_at = None;
            self.is_asking = true;
            let (home, done) = (self.home.clone(), self.done.clone());
            spawn_blocking(move || _ = done.send(Done::Opened(home.open())));
        }
        if !self.is_welcome {
            return Ok(());
        }
        if is_due(self.follow_at) {
            self.follow_at = None;
            let submit = self.ordered().follow();
            if let Some(submit) = submit.filter(|_| self.is_keeper && !self.is_following) {
                self.is_following = true;
                let (files, base) = (Files::new(), self.ordered().heard());
                let name = String::new();
                let sent = Sent {
                    submit,
                    name,
                    files,
                };
                self.put(Kind::Follow, 0, base, Some(&sent));
            }
        }
        let is_long = self.since.0 >= MANY.0 || self.since.1 >= MANY.1;
        let is_free = self.is_keeper && !self.is_barrier_sent && !self.is_following;
        // Once it was refused, it waits also if there are many.
        let is_time = self.barrier_at.map_or(is_long, |at| at <= now);
        if is_free && is_time {
            self.barrier_at = None;
            self.is_barrier_sent = true;
            let base = self.ordered().heard();
            self.put(Kind::Barrier, 0, base, None);
        }
        if self.leaving.is_some() && self.may == May::Edit && !self.is_on_its_way() {
            if !self.is_said {
                self.is_said = true;
                self.say(&Say::Leave, &[]);
            }
            if self.is_answered && self.is_keeper {
                self.save_at.get_or_insert(now);
            }
        }
        if is_due(self.save_at) && !self.is_saving {
            self.save();
        }
        Ok(())
    }

    fn is_unsaved(&mut self) -> bool {
        let running = self.running();
        running.changed > running.saved
    }

    /// Whether the room does not have all yet that was sent.
    fn is_on_its_way(&mut self) -> bool {
        let site = self.site;
        self.sent > self.ordered().numbers(site).heard || self.is_following
    }

    /// Whether this app can go. The server chooses somebody else to save the file, if anybody
    /// stays who may.
    fn is_left(&mut self) -> bool {
        if !self.is_welcome || self.may == May::View {
            return self.may == May::View || self.leaving.is_some();
        }
        let Some(since) = self.leaving else {
            return false;
        };
        let is_free = self.is_answered && !self.is_on_its_way();
        let is_due = self.is_keeper && (self.is_unsaved() || self.is_saving);
        is_free && !is_due || since.elapsed() > LEAVING
    }

    fn save(&mut self) {
        let (is_unsaved, token) = (self.is_unsaved(), self.token.clone());
        let Some(token) = token.filter(|_| is_unsaved) else {
            // The token can still come.
            self.save_at = is_unsaved.then(|| Instant::now() + AGAIN);
            return;
        };
        let missing = self.ordered().folio().missing();
        if !missing.is_empty() {
            self.save_at = Some(Instant::now() + AGAIN);
            for blob in missing {
                self.want(blob);
            }
            return;
        }
        self.save_at = None;
        let at = self.ordered().heard();
        let entries = match self.ordered().folio().entries(true) {
            Ok(entries) => entries,
            Err(error) => return eprintln!("the folio could not be saved: {error}"),
        };
        self.is_saving = true;
        let (home, done, item_seq) = (self.home.clone(), self.done.clone(), self.known.item_seq);
        spawn_blocking(move || {
            let saved = match Container::to_bytes(&entries) {
                Ok(package) => put_version(&home, item_seq, &token, &package),
                Err(error) => {
                    eprintln!("the folio could not be saved: {error}");
                    Err(None)
                }
            };
            _ = done.send(Done::Saved(at, saved));
        });
    }

    fn was_saved(&mut self, at: Seq, saved: Result<i64, Failed>) {
        self.is_saving = false;
        match saved {
            Ok(item_seq) => {
                self.known.item_seq = item_seq;
                self.running().saved = at;
                self.say(&Say::Saved { at, item_seq }, &[]);
            }
            Err(why) => {
                eprintln!("the folio of the room was not saved: {why:?}");
                self.save_at = Some(Instant::now() + AGAIN);
            }
        }
    }
}

fn word(kind: Kind) -> &'static str {
    match kind {
        Kind::Change => "change",
        Kind::Follow => "follow",
        Kind::Barrier => "barrier",
        Kind::Checkpoint => "checkpoint",
    }
}

/// Another version can have come meanwhile. The one of the room goes after it.
fn put_version(home: &Home, item_seq: i64, token: &str, package: &[u8]) -> Result<i64, Failed> {
    match home.put_version(item_seq, token, package) {
        Err(Some(409)) => {
            let now = home.open().map_err(|_| None)?;
            home.put_version(now.item_seq, token, package)
        }
        other => other,
    }
}

/// Gets a file and opens it.
fn get(
    home: &Home,
    is_there: &Arc<()>,
    done: &UnboundedSender<Done>,
    room: &str,
    key: Key,
    blob: &Blob,
    file: &SealedFile,
) {
    let (home, done) = (home.clone(), done.clone());
    let (room, blob, file) = (room.to_owned(), blob.clone(), file.clone());
    let mut tries = Tries::new(is_there);
    spawn_blocking(move || {
        let held = held("file", &room, file.generation);
        let sealed = tries.find_map(|()| home.file(&file.id, blob.size).ok());
        let bytes = sealed.and_then(|sealed| open(&key, &held, &sealed));
        match bytes.filter(|bytes| Blob::of(bytes) == blob) {
            Some(bytes) => _ = done.send(Done::Came(bytes.into())),
            None => eprintln!("a file of the room is not what it says"),
        }
    });
}
