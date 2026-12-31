//! Somebody in a room: their copy of the folio, what waits to be sent, and who else is there.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use folio_package::{Container, Entries, write_file};
use folio_room::{
    Blob, Change, Closed, Folio, Kept, Person, Place, Refusal, Replica, Role, Seat, Site, State,
    Submit, ToApp, ToRoom, Welcome,
};
use serde::{Deserialize, Serialize};

use crate::{
    Link,
    connection::{Connection, Heard, Holds},
};

const SEAT: &str = "seat.json";
const KEPT: &str = "kept.json";
const FILES: &str = "files";
/// While there is no connection, what is done is in a file after this long.
const KEEP: Duration = Duration::from_secs(2);

/// How it is with the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// There is no connection. What is done waits.
    Away,
    /// The server has no place for the folio now. It is tried again by itself.
    Busy,
    /// Somebody has the file for themselves. It is tried again.
    Locked,
    /// The room does not have all that was done here yet.
    Sending,
    /// The room has everything.
    Saved,
    /// It is over, and trying again does not help.
    Closed(Closed),
}

/// What happened since the last time.
#[derive(Debug)]
pub enum News {
    /// The folio came for the first time, and can be shown.
    Opened,
    /// Something of others is in the folio: what differs from what showed before.
    Changed(Change),
    /// Who is here, where they are, or what one may do.
    People,
    Status,
    /// A picture or another file came.
    Files,
    /// The room does not take something that was done here. It is not in the folio any more, and
    /// this is a copy of the folio that has it.
    Refused(Refusal, PathBuf),
}

/// What a file says, to come back another day.
#[derive(Clone, Serialize, Deserialize)]
struct Visit {
    link: Link,
    pass: String,
    seat: Option<Seat>,
    /// The name of the folio.
    title: String,
    name: String,
    role: Role,
    /// Something was done that the room did not have.
    waits: bool,
}

pub struct Session {
    folder: PathBuf,
    visit: Visit,
    connection: Connection,
    wake: Arc<dyn Fn() + Send + Sync>,
    keeper: Keeper,
    replica: Option<Replica>,
    people: BTreeMap<Site, Person>,
    is_connected: bool,
    is_busy: bool,
    is_locked: bool,
    closed: Option<Closed>,
    /// The files that the room has or that are on their way there, and those that were asked for.
    given: BTreeSet<String>,
    sending: BTreeSet<String>,
    asked: BTreeSet<String>,
    /// What was sent waits here for its files.
    waits_for_files: bool,
    place: Option<Place>,
    /// The place that the others know.
    said: Option<Place>,
    status: Status,
    /// When something was done that no file has.
    unkept: Option<Instant>,
    /// What the app says of the state, kept with it.
    mark: String,
    /// A copy of the folio with something that waited and cannot be read any more.
    lost: Option<PathBuf>,
}

/// The file of what waits.
#[derive(Serialize, Deserialize)]
struct Waits {
    mark: String,
    kept: Kept,
}

impl Session {
    /// Enters a room, or comes back to it. `folder` is only for this room. `wake` is called on
    /// another thread when there may be news.
    pub fn new(
        link: Link,
        folder: PathBuf,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<Self> {
        fs::create_dir_all(folder.join(FILES))?;
        publish::clear_stages(&folder)?;
        let mut visit = Visit {
            pass: link.ticket.clone(),
            link,
            seat: None,
            title: String::new(),
            name: String::new(),
            role: Role::View,
            waits: false,
        };
        let (mut replica, mut mark) = (None, String::new());
        let mut is_unread = false;
        let before = read::<Visit>(&folder.join(SEAT)).or_else(|error| {
            is_unread = true;
            unless_broken(error)
        })?;
        if let Some(before) = before {
            // Who has a new ticket enters with that.
            if before.link == visit.link {
                visit = before;
            } else {
                visit.link.place = visit.link.place.or(before.link.place);
                visit.seat = before.seat;
                visit.title = before.title;
                visit.name = before.name;
                visit.role = before.role;
            }
            match read_kept(&folder, &visit) {
                Ok(Some((own, said))) => (replica, mark) = (Some(own), said),
                Ok(None) => {}
                Err(error) => {
                    unless_broken::<()>(error)?;
                    is_unread = visit.waits;
                    visit.waits = false;
                }
            }
        }
        // Another version of the program, or a disk, made it so that nobody can read it. The room
        // has all but what waited, and that is in the file of the folio.
        let lost = match is_unread {
            true => copy_of_folio(&folder)?,
            false => None,
        };
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let connection = Connection::new(visit.link.clone(), visit.pass.clone(), wake.clone())?;
        Ok(Self {
            keeper: Keeper::new(folder.join(KEPT))?,
            wake,
            folder,
            visit,
            connection,
            replica,
            people: BTreeMap::new(),
            is_connected: false,
            is_busy: false,
            is_locked: false,
            closed: None,
            given: BTreeSet::new(),
            sending: BTreeSet::new(),
            asked: BTreeSet::new(),
            waits_for_files: false,
            place: None,
            said: None,
            status: Status::Away,
            unkept: None,
            mark,
            lost,
        })
    }

    /// What the app said of the state that was kept last, or of the one that is here.
    pub fn mark(&self) -> &str {
        &self.mark
    }

    pub fn set_mark(&mut self, mark: String) {
        self.mark = mark;
    }

    /// The room that somebody was in, and whether something that they did waits here for it.
    pub fn kept(folder: &Path) -> io::Result<Option<(Link, bool)>> {
        let visit = read::<Visit>(&folder.join(SEAT))?;
        Ok(visit.map(|visit| (visit.link, visit.waits)))
    }

    pub fn link(&self) -> &Link {
        &self.visit.link
    }

    /// Whether the folio is here.
    pub fn is_open(&self) -> bool {
        self.replica.is_some()
    }

    /// The folio as this person sees it. Only once it is here.
    pub fn state(&self) -> Option<&State> {
        self.replica.as_ref().map(Replica::state)
    }

    pub fn folio(&mut self) -> Option<&mut Folio> {
        self.replica.as_mut().map(Replica::folio)
    }

    /// The name of the folio.
    pub fn title(&self) -> &str {
        &self.visit.title
    }

    /// The name that the others see.
    pub fn name(&self) -> &str {
        &self.visit.name
    }

    pub fn role(&self) -> Role {
        self.visit.role
    }

    pub fn status(&self) -> Status {
        self.status
    }

    /// Everybody else, with the places as they are here.
    pub fn people(&mut self) -> Vec<Person> {
        let Some(replica) = &mut self.replica else {
            return Vec::new();
        };
        let people = self.people.values().map(|person| Person {
            place: person
                .place
                .as_ref()
                .and_then(|place| replica.place_here(place)),
            ..person.clone()
        });
        people.collect()
    }

    // What the person does --------------------------------------------------------

    /// Does something with the folio. What `work` gives is given back. It is sent with the next
    /// `poll`, for which this wakes the app, so that the place after it goes along.
    pub fn edit<T>(&mut self, work: impl FnOnce(&mut Replica) -> T) -> Option<T> {
        let done = work(self.replica.as_mut()?);
        self.unkept.get_or_insert_with(Instant::now);
        if !self.is_connected {
            self.connection.try_now();
        }
        (self.wake)();
        Some(done)
    }

    /// Where they are now. It is said with the next `poll`.
    pub fn go_to(&mut self, place: Option<Place>) {
        self.place = place;
    }

    fn is_quiet(&mut self) -> bool {
        self.replica.as_mut().is_none_or(Replica::is_settled)
    }

    /// Tries to connect now and not after the pause, as when somebody comes back to the window.
    pub fn try_now(&self) {
        self.connection.try_now();
    }

    /// The app is about to end. Gives whether it can end now: nobody else may be there to save the
    /// file of a room.
    pub fn leave(&mut self) -> bool {
        if self.holds().is_over() {
            return true;
        }
        if self.is_saved() {
            self.connection.leave();
        }
        false
    }

    /// What goes on also when this is gone.
    pub fn holds(&self) -> Holds {
        self.connection.holds.clone()
    }

    /// Sends what waits, if nothing is on its way.
    fn pump(&mut self, news: &mut Vec<News>) {
        if !self.is_connected {
            return;
        }
        if let Some(submit) = self.replica.as_mut().and_then(Replica::submit) {
            self.send(submit, news);
        }
        // While something waits the others do not have the text that the place is in.
        if self.place != self.said && self.is_quiet() {
            self.connection.say(&ToRoom::Here(self.place.clone()));
            self.said.clone_from(&self.place);
        }
    }

    /// The room has to have the files of a change before it.
    fn send(&mut self, mut submit: Submit, news: &mut Vec<News>) {
        let Some(replica) = &mut self.replica else {
            return;
        };
        let mut is_ready = true;
        for blob in submit.change.blobs() {
            if self.given.contains(&blob.hash) {
                continue;
            }
            is_ready = false;
            if let Some(bytes) = replica.folio().bytes(&blob.hash)
                && self.sending.insert(blob.hash.clone())
            {
                self.connection.give(blob.hash.clone(), bytes.clone());
            }
        }
        self.waits_for_files = !is_ready;
        if !is_ready {
            return;
        }
        submit.place.clone_from(&self.place);
        self.said.clone_from(&self.place);
        let number = submit.number;
        let largest = self.visit.role.largest();
        if !self.connection.say_within(&ToRoom::Submit(submit), largest) {
            self.refused(number, Refusal::TooLarge, news);
        }
    }

    // What the room says ----------------------------------------------------------

    /// What came since the last time. It is called when there may be news, and about every
    /// second.
    pub fn poll(&mut self) -> Vec<News> {
        let mut news = Vec::new();
        if self.replica.is_some() {
            let lost = self.lost.take();
            news.extend(lost.map(|copy| News::Refused(Refusal::Broken, copy)));
        }
        while let Ok(heard) = self.connection.heard.try_recv() {
            self.hear(heard, &mut news);
        }
        self.pump(&mut news);
        let settled = self.replica.as_mut().and_then(Replica::settled);
        news.extend(settled.map(News::Changed));
        let is_quiet = self.is_quiet();
        let status = match self.closed {
            Some(closed) => Status::Closed(closed),
            None if self.is_busy => Status::Busy,
            None if self.is_locked => Status::Locked,
            None if !self.is_connected => Status::Away,
            None if is_quiet => Status::Saved,
            None => Status::Sending,
        };
        if status != self.status {
            self.status = status;
            news.push(News::Status);
        }
        match status {
            Status::Saved => {
                self.unkept = None;
                // Nobody has to come back for it.
                if self.visit.waits
                    && let Err(error) = self.keep()
                {
                    eprintln!("what the room has could not be kept: {error}");
                }
            }
            _ if self.unkept.is_some_and(|since| since.elapsed() > KEEP) => {
                if let Err(error) = self.keep() {
                    eprintln!("what waits for the room could not be kept: {error}");
                }
            }
            _ => {}
        }
        news
    }

    fn hear(&mut self, heard: Heard, news: &mut Vec<News>) {
        match heard {
            Heard::Connected(connection) => {
                (self.is_busy, self.is_locked) = (false, false);
                let seat = self.visit.seat.clone();
                let seat = seat.zip(self.replica.as_ref()).map(|(seat, replica)| Seat {
                    revision: replica.revision(),
                    ..seat
                });
                self.connection.hello(connection, seat);
            }
            Heard::Broken | Heard::Busy | Heard::Locked => {
                self.is_connected = false;
                self.is_busy = matches!(heard, Heard::Busy);
                self.is_locked = matches!(heard, Heard::Locked);
                self.waits_for_files = false;
                self.sending.clear();
                self.asked.clear();
                if !self.people.is_empty() {
                    self.people.clear();
                    news.push(News::People);
                }
            }
            Heard::Refused(closed) => self.close(closed),
            Heard::Pass(pass) => {
                self.visit.pass = pass;
                self.keep_visit();
            }
            Heard::File(bytes) => {
                if let Some(replica) = &mut self.replica {
                    let blob = replica.folio().add_bytes(bytes.clone());
                    let path = self.folder.join(FILES).join(&blob.hash);
                    // It is only to have it sooner the next time.
                    _ = fs::write(path, &bytes);
                    self.given.insert(blob.hash);
                    news.push(News::Files);
                }
            }
            Heard::Again => {
                if let Some(submit) = self.replica.as_mut().and_then(Replica::sent_again) {
                    self.send(submit, news);
                }
            }
            Heard::Sent(hash, is_taken) => {
                self.sending.remove(&hash);
                if !self.waits_for_files {
                    return;
                }
                // Meanwhile others can have changed what it is against.
                let Some(submit) = self.replica.as_mut().and_then(Replica::sent_again) else {
                    return;
                };
                match is_taken {
                    true => {
                        self.given.insert(hash);
                        self.send(submit, news);
                    }
                    false => self.refused(submit.number, Refusal::TooLarge, news),
                }
            }
            Heard::Message(message) => match is_sane(&message) {
                true => self.message(*message, news),
                false => self.close(Closed::OtherVersion),
            },
        }
    }

    fn close(&mut self, closed: Closed) {
        self.is_connected = false;
        self.closed = Some(closed);
        self.people.clear();
    }

    fn message(&mut self, message: ToApp, news: &mut Vec<News>) {
        match message {
            ToApp::Welcome(welcome) => {
                if let Err(error) = self.welcome(*welcome, news) {
                    eprintln!("the folio of the room could not be read: {error}");
                    self.close(Closed::OtherVersion);
                }
            }
            ToApp::Made(made) => {
                let Some(replica) = &mut self.replica else {
                    return;
                };
                let change = replica.made(&made);
                if !change.is_empty() {
                    news.push(News::Changed(change));
                }
                self.ask_for_files();
            }
            ToApp::Taken {
                number,
                revision,
                digest,
            } => {
                let Some(replica) = &mut self.replica else {
                    return;
                };
                if replica.taken(number, revision, Some(&digest)).is_err() {
                    self.again();
                }
            }
            ToApp::Refused { number, reason } => self.refused(number, reason, news),
            ToApp::Came(person) => {
                self.people.insert(person.site, person);
                news.push(News::People);
            }
            ToApp::Left(site) => {
                self.people.remove(&site);
                news.push(News::People);
            }
            ToApp::Here { site, place } => {
                if let Some(person) = self.people.get_mut(&site) {
                    person.place = place;
                    news.push(News::People);
                }
            }
            ToApp::Check { revision, checks } => {
                let is_same = match &mut self.replica {
                    Some(replica) => replica.is_as(revision, &checks),
                    None => true,
                };
                if !is_same {
                    self.again();
                }
            }
            // The connection ends by itself then, and tries again.
            ToApp::Closed(Closed::Restart) => {}
            ToApp::Closed(closed) => self.close(closed),
        }
    }

    /// Something went wrong in the program. The whole folio comes again.
    fn again(&mut self) {
        eprintln!("the folio is not as the room has it, and comes again");
        self.connection.say(&ToRoom::Again);
    }

    fn welcome(&mut self, welcome: Welcome, news: &mut Vec<News>) -> io::Result<()> {
        let site = welcome.seat.site;
        let revision = welcome.seat.revision;
        let seat = &welcome.seat;
        let old = self.visit.seat.as_ref();
        let is_known = old.is_some_and(|old| old.site == site && old.key == seat.key);
        match (&mut self.replica, &welcome.copy) {
            (None, Some(copy)) => {
                self.replica = Some(Replica::new(copy, revision, site)?);
                news.push(News::Opened);
            }
            (None, None) => return Err(io::ErrorKind::InvalidData.into()),
            (Some(replica), copy) => {
                let mut later = None;
                if is_known {
                    let (gone, done) = replica.count_from(welcome.last);
                    news.push(News::Changed(gone));
                    later = done;
                } else {
                    replica.set_site(site);
                }
                if let Some(copy) = copy {
                    let last = is_known.then_some(welcome.last);
                    news.push(News::Changed(replica.renew(copy, revision, last)?));
                }
                for made in &welcome.since {
                    news.push(News::Changed(replica.made(made)));
                }
                if let Some(later) = later {
                    news.push(News::Changed(replica.do_later(&later)));
                }
            }
        }
        self.said = None;
        if let Some(replica) = &mut self.replica {
            replica.set_name(&welcome.name);
        }
        self.is_connected = true;
        self.visit.title = welcome.title;
        self.visit.name = welcome.name;
        self.visit.seat = Some(welcome.seat);
        self.visit.role = welcome.role;
        self.keep_visit();
        let people = welcome.people.into_iter();
        self.people = people.map(|person| (person.site, person)).collect();
        news.push(News::People);
        // Files that the room has need not go there again.
        let state = self.replica.as_mut().expect("it is here").confirmed();
        let blobs = state.blobs().values();
        self.given.extend(blobs.map(|blob| blob.hash.clone()));
        self.ask_for_files();
        let again = self.replica.as_mut().and_then(Replica::sent_again);
        if let Some(submit) = again {
            self.send(submit, news);
        }
        Ok(())
    }

    fn ask_for_files(&mut self) {
        let Some(replica) = &mut self.replica else {
            return;
        };
        for blob in replica.folio().missing() {
            if self.asked.insert(blob.hash.clone()) {
                self.connection.ask_for(blob);
            }
        }
    }

    fn refused(&mut self, number: u64, reason: Refusal, news: &mut Vec<News>) {
        if reason == Refusal::Files {
            // The room ended and began again without them.
            self.given.clear();
            if let Some(submit) = self.replica.as_mut().and_then(Replica::sent_again) {
                self.send(submit, news);
            }
            return;
        }
        let aside = self.aside();
        let Some(replica) = &mut self.replica else {
            return;
        };
        if let Some(change) = replica.refused(number) {
            news.push(News::Changed(change));
            match aside {
                Ok(aside) => news.push(News::Refused(reason, aside)),
                Err(error) => eprintln!("what was refused could not be kept: {error}"),
            }
        }
    }

    /// Writes a copy of the folio as it shows, that no room follows.
    fn aside(&mut self) -> io::Result<PathBuf> {
        let path = free_aside(&self.folder)?;
        let entries = self.entries()?;
        write_file(&path, &Container::to_bytes(&entries)?)?;
        Ok(path)
    }

    // Files -----------------------------------------------------------------------

    /// The package as this person sees the folio. Files that did not come yet are not in it.
    pub fn entries(&mut self) -> io::Result<Entries> {
        let folio = self.folio().ok_or(io::ErrorKind::NotFound)?;
        folio.entries(false)
    }

    fn keep_visit(&self) {
        let json = serde_json::to_vec(&self.visit).expect("plain values");
        if let Err(error) = write_private(&self.folder.join(SEAT), &json) {
            eprintln!("the seat in the room could not be kept: {error}");
        }
    }

    /// Writes all that is needed to go on without the room. It is on the disk when what this gives
    /// has ended.
    pub fn keep(&mut self) -> io::Result<mpsc::Receiver<()>> {
        let waits = !self.is_quiet();
        if waits != self.visit.waits {
            self.visit.waits = waits;
            self.keep_visit();
        }
        let (done, is_done) = mpsc::channel();
        let Some(replica) = &mut self.replica else {
            return Ok(is_done);
        };
        let kept = replica.keep()?;
        for blob in kept
            .waiting
            .blobs()
            .chain(kept.sent.iter().flat_map(Change::blobs))
        {
            let path = self.folder.join(FILES).join(&blob.hash);
            if let Some(bytes) = replica.folio().bytes(&blob.hash)
                && !path.exists()
            {
                write_file(&path, bytes)?;
            }
        }
        let mark = self.mark.clone();
        self.keeper.keep(Waits { mark, kept }, done);
        self.unkept = None;
        Ok(is_done)
    }

    /// Whether nothing would be lost without the folder.
    pub fn is_saved(&mut self) -> bool {
        self.is_quiet()
    }
}

/// Whether the files that a server speaks of can be files.
fn is_sane(message: &ToApp) -> bool {
    match message {
        ToApp::Welcome(welcome) => {
            let mut files = welcome.copy.iter().flat_map(|copy| copy.blobs.values());
            let mut since = welcome.since.iter().flat_map(|made| made.change.blobs());
            files.all(Blob::is_valid) && since.all(Blob::is_valid)
        }
        ToApp::Made(made) => made.change.blobs().all(Blob::is_valid),
        _ => true,
    }
}

/// Writes on a thread of its own, as a large folio takes a while.
struct Keeper {
    kept: Option<mpsc::Sender<(Waits, mpsc::Sender<()>)>>,
    writes: Option<JoinHandle<()>>,
}

impl Keeper {
    fn new(path: PathBuf) -> io::Result<Self> {
        let (kept, comes) = mpsc::channel::<(Waits, mpsc::Sender<()>)>();
        let write = move || {
            while let Ok((mut last, done)) = comes.recv() {
                // Who waits for one of them is told by their end.
                let mut told = vec![done];
                for (kept, done) in comes.try_iter() {
                    last = kept;
                    told.push(done);
                }
                let json = serde_json::to_vec(&last).expect("plain values");
                if let Err(error) = write_private(&path, &json) {
                    eprintln!("what waits for the room could not be kept: {error}");
                }
            }
        };
        let writes = thread::Builder::new().name("keep".into()).spawn(write)?;
        Ok(Self {
            kept: Some(kept),
            writes: Some(writes),
        })
    }

    fn keep(&self, kept: Waits, done: mpsc::Sender<()>) {
        if let Some(to) = &self.kept {
            _ = to.send((kept, done));
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.kept = None;
        if let Some(writes) = self.writes.take() {
            _ = writes.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Err(error) = self.keep() {
            eprintln!("the folio of the room could not be kept: {error}");
        }
    }
}

/// The folio as it was when it was kept, with what waited, and what the app said of it.
fn read_kept(folder: &Path, visit: &Visit) -> io::Result<Option<(Replica, String)>> {
    let Some(Waits { mark, mut kept }) = read::<Waits>(&folder.join(KEPT))? else {
        return Ok(None);
    };
    if !visit.waits {
        // The file is from before the room took it.
        (kept.sent, kept.waiting) = Default::default();
    }
    let mut own = Replica::from_kept(&kept)?;
    own.set_name(&visit.name);
    let site = visit.seat.as_ref().map(|seat| seat.site);
    if let Some(site) = site.filter(|site| *site != kept.site) {
        // The room gave them another seat since.
        own.set_site(site);
    }
    for blob in own.folio().missing() {
        if let Ok(bytes) = fs::read(folder.join(FILES).join(&blob.hash)) {
            own.folio().add_bytes(bytes.into());
        }
    }
    Ok(Some((own, mark)))
}

/// Nothing, if what is wrong is in the file and not that it cannot be read.
fn unless_broken<T>(error: io::Error) -> io::Result<Option<T>> {
    match error.raw_os_error() {
        Some(_) => Err(error),
        None => Ok(None),
    }
}

/// Where the next copy of the folio goes that no room follows.
fn free_aside(folder: &Path) -> io::Result<PathBuf> {
    let folder = folder.join("aside");
    fs::create_dir_all(&folder)?;
    let mut paths = (1..).map(|number| folder.join(format!("{number}.folio")));
    Ok(paths
        .find(|path| !path.exists())
        .expect("some number is free"))
}

/// Puts a copy of the file that the app has of the folio aside, if there is one.
fn copy_of_folio(folder: &Path) -> io::Result<Option<PathBuf>> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "folio") {
            let copy = free_aside(folder)?;
            fs::copy(path, &copy)?;
            return Ok(Some(copy));
        }
    }
    Ok(None)
}

fn read<T: for<'a> Deserialize<'a>>(path: &Path) -> io::Result<Option<T>> {
    match fs::read(path) {
        Ok(json) => Ok(Some(serde_json::from_slice(&json)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// It has a key, which is only for the owner of the computer.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_file(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}
