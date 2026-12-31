//! Several apps in a room whose server cannot read it. The server here is as small as one can be
//! that says and keeps what the one of SynckHub does, with the home of everybody in it.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, MutexGuard},
    thread::sleep,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path as Name, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post, put},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use folio_join::{Link, News, Session, Status};
use folio_package::{Container, Entries, Entry};
use folio_room::{Beside, Folio, Replica, Role};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sheet_core::Book;
use sheet_format::{Package, TabFile};
use tempfile::TempDir;
use tokio::{
    net::TcpListener,
    runtime::Runtime,
    sync::mpsc::{UnboundedSender, unbounded_channel},
};

const LONG: Duration = Duration::from_secs(30);
const PICTURE: &str = "assets/plan.png";

struct Seat {
    key: String,
    who: String,
    last: u64,
}

struct Room {
    id: String,
    rules: u64,
    head: u64,
    barrier: u64,
    changed: u64,
    saved: u64,
    item_seq: usize,
    checkpoint: (u64, u64, Vec<u8>),
    entries: Vec<(u64, Value, Vec<u8>)>,
    seats: BTreeMap<u32, Seat>,
    here: BTreeMap<u32, UnboundedSender<Message>>,
    leaving: Vec<u32>,
    keeper: Option<u32>,
    token: String,
    files: HashMap<String, Vec<u8>>,
}

#[derive(Default)]
struct Data {
    /// The versions of the file. The first has the number 1.
    versions: Vec<Vec<u8>>,
    room: Option<Room>,
    rooms: usize,
    generation: u64,
    viewers: Vec<String>,
    /// Whoever no other home knows.
    strangers: Vec<String>,
    /// Whoever other homes only have the address of.
    addressed: Vec<String>,
    checkpoints: usize,
    /// All that the server ever had of what people wrote.
    seen: Vec<u8>,
}

type Shared = Arc<Mutex<Data>>;

fn account(who: &str) -> Value {
    json!({ "authority_id": "a", "tenant_id": "t", "user_id": who })
}

fn key(generation: u64) -> String {
    URL_SAFE_NO_PAD.encode([generation as u8 + 1; 32])
}

fn who(headers: &HeaderMap) -> String {
    let bearer = headers["authorization"].to_str().unwrap();
    bearer.strip_prefix("Bearer ").unwrap().to_owned()
}

fn message(head: Value, sealed: &[u8]) -> Message {
    let head = serde_json::to_vec(&head).unwrap();
    let mut out = (head.len() as u32).to_be_bytes().to_vec();
    out.extend(head);
    out.extend(sealed);
    Message::Binary(out.into())
}

impl Data {
    fn may(&self, who: &str) -> &'static str {
        match self.viewers.iter().any(|one| one == who) {
            true => "VIEW",
            false => "EDIT",
        }
    }
}

impl Room {
    fn say(&self, head: Value, sealed: &[u8], but: Option<u32>) {
        for (_, one) in self.here.iter().filter(|(site, _)| Some(**site) != but) {
            _ = one.send(message(head.clone(), sealed));
        }
    }

    fn choose(&mut self, viewers: &[String]) {
        let able = self
            .here
            .keys()
            .filter(|site| !viewers.contains(&self.seats[site].who));
        // Whoever goes only keeps it if nobody else can.
        let able: Vec<u32> = able.copied().collect();
        let stays = able.iter().find(|site| !self.leaving.contains(site));
        let next = stays.or(able.first()).copied();
        if next != self.keeper {
            self.keeper = next;
            self.token += "x";
        }
        self.say(
            json!({ "type": "keeper", "site": self.keeper, "saved": self.saved }),
            &[],
            self.keeper,
        );
        if let Some(site) = self.keeper {
            let token = &self.token;
            let head =
                json!({ "type": "keeper", "site": site, "saved": self.saved, "lock_token": token });
            _ = self.here[&site].send(message(head, &[]));
        }
    }

    fn put(&mut self, site: u32, head: &Value, sealed: &[u8], generation: u64) -> Option<&str> {
        let number = head["number"].as_u64().unwrap();
        let base = head["base"].as_u64().unwrap();
        let kind = head["kind"].as_str().unwrap();
        let seat = self.seats.get_mut(&site).unwrap();
        if kind == "CHANGE" && number <= seat.last {
            return None;
        }
        if kind != "CHANGE" && self.keeper != Some(site) {
            return Some("NOT_ALLOWED");
        }
        if head["generation"] != generation {
            return Some("GENERATION");
        }
        if base < self.barrier || base > self.head {
            return Some("BEHIND");
        }
        let mut files = head["files"].as_array().unwrap().iter();
        if !files.all(|file| self.files.contains_key(file.as_str().unwrap())) {
            return Some("FILES");
        }
        self.head += 1;
        match kind {
            "CHANGE" => (seat.last, self.changed) = (number, self.head),
            "FOLLOW" => self.changed = self.head,
            _ => self.barrier = self.head,
        }
        let entry = json!({
            "type": "entry", "seq": self.head, "site": site, "person": account(&seat.who),
            "kind": kind, "number": number, "base": base, "generation": generation,
            "at": "2026-12-30T10:00:00.000Z",
        });
        self.entries
            .push((self.head, entry.clone(), sealed.to_vec()));
        self.say(entry, sealed, None);
        None
    }
}

async fn open(State(data): State<Shared>, headers: HeaderMap) -> Json<Value> {
    let (data, who) = (data.lock().unwrap(), who(&headers));
    let keys = (0..=data.generation).map(|one| json!({ "generation": one, "key": key(one) }));
    let known = |one: &&str| *one == who || !data.strangers.iter().any(|name| name == one);
    let people = ["ana", "bea", "carl"].into_iter().filter(known).map(|one| {
        let mut person = account(one);
        // A home does not know the people of another one by the names that they have there.
        let name = one.to_uppercase();
        person["name"] = match one == who {
            true => name.into(),
            false => format!("{name} as {who} knows them").into(),
        };
        if one != who && data.addressed.iter().any(|name| name == one) {
            person["name"] = format!("{one}@example.com").into();
            person["email"] = person["name"].clone();
        }
        person
    });
    Json(json!({
        "pass": who, "stream": "s", "item": "i", "title": "Deal", "may": data.may(&who),
        "generation": data.generation, "keys": keys.collect::<Vec<_>>(),
        "item_seq": data.versions.len(), "account": account(&who), "people": people.collect::<Vec<_>>(),
        "open": data.room.as_ref().is_some_and(|room| !room.here.is_empty()),
    }))
}

async fn file(State(data): State<Shared>, Query(at): Query<HashMap<String, usize>>) -> Vec<u8> {
    data.lock().unwrap().versions[at["item_seq"] - 1].clone()
}

async fn version(
    State(data): State<Shared>,
    Query(at): Query<HashMap<String, usize>>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Result<Json<Value>, StatusCode> {
    let mut data = data.lock().unwrap();
    if data.room.as_ref().map(|room| room.token.as_str())
        != headers["x-synck-lock-token"].to_str().ok()
    {
        return Err(StatusCode::LOCKED);
    }
    if at["item_seq"] != data.versions.len() {
        return Err(StatusCode::CONFLICT);
    }
    data.versions.push(bytes.to_vec());
    Ok(Json(json!({ "item_seq": data.versions.len() })))
}

async fn put_file(
    State(data): State<Shared>,
    Name((_, id)): Name<(String, String)>,
    bytes: Bytes,
) -> StatusCode {
    assert_eq!(id, format!("sha256:{:x}", Sha256::digest(&bytes)));
    let mut data = data.lock().unwrap();
    data.seen.extend(&bytes);
    data.room.as_mut().unwrap().files.insert(id, bytes.to_vec());
    StatusCode::OK
}

async fn get_file(
    State(data): State<Shared>,
    Name((_, id)): Name<(String, String)>,
) -> Result<Vec<u8>, StatusCode> {
    let data = data.lock().unwrap();
    let file = data.room.as_ref().and_then(|room| room.files.get(&id));
    file.cloned().ok_or(StatusCode::NOT_FOUND)
}

async fn enter(State(data): State<Shared>, headers: HeaderMap, up: WebSocketUpgrade) -> Response {
    let who = who(&headers);
    up.max_message_size(48 << 20)
        .max_frame_size(48 << 20)
        .on_upgrade(move |socket| async move { talk(data, who, socket).await })
}

async fn hear(socket: &mut WebSocket) -> Option<(Value, Bytes)> {
    loop {
        match socket.recv().await?.ok()? {
            Message::Binary(bytes) => {
                let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
                let head = serde_json::from_slice(&bytes[4..4 + size]).unwrap();
                return Some((head, bytes.slice(4 + size..)));
            }
            Message::Close(_) => return None,
            _ => {}
        }
    }
}

async fn talk(data: Shared, who: String, mut socket: WebSocket) {
    let Some((hello, _)) = hear(&mut socket).await else {
        return;
    };
    assert_eq!(hello["type"], "enter");
    let is_there = data.lock().unwrap().room.is_some();
    let may = data.lock().unwrap().may(&who);
    if !is_there {
        if may == "VIEW" {
            _ = socket
                .send(message(json!({ "type": "closed", "reason": "GONE" }), &[]))
                .await;
            return;
        }
        _ = socket.send(message(json!({ "type": "empty" }), &[])).await;
        let Some((begin, checkpoint)) = hear(&mut socket).await else {
            return;
        };
        assert_eq!(begin["type"], "begin");
        let mut data = data.lock().unwrap();
        if data.room.is_none() {
            data.rooms += 1;
            data.seen.extend(&checkpoint);
            let generation = begin["generation"].as_u64().unwrap();
            data.room = Some(Room {
                id: format!("room-{}", data.rooms),
                rules: hello["rules"].as_u64().unwrap(),
                head: 0,
                barrier: 0,
                changed: 0,
                saved: 0,
                item_seq: begin["item_seq"].as_u64().unwrap() as usize,
                checkpoint: (0, generation, checkpoint.to_vec()),
                entries: Vec::new(),
                seats: BTreeMap::new(),
                here: BTreeMap::new(),
                leaving: Vec::new(),
                keeper: None,
                token: "token".into(),
                files: HashMap::new(),
            });
        }
    }
    let (out, mut outs) = unbounded_channel();
    let site = data.lock().unwrap().welcome(&who, may, &hello, out.clone());
    loop {
        tokio::select! {
            out = outs.recv() => match out {
                Some(Message::Close(_)) | None => break,
                Some(out) => if socket.send(out).await.is_err() {
                    break;
                }
            },
            heard = hear(&mut socket) => match heard {
                Some((head, sealed)) => data.lock().unwrap().do_as_told(site, &head, &sealed),
                None => break,
            }
        }
    }
    let mut data = data.lock().unwrap();
    let viewers = data.viewers.clone();
    let Some(room) = &mut data.room else {
        return;
    };
    if room
        .here
        .get(&site)
        .is_some_and(|one| one.same_channel(&out))
    {
        room.here.remove(&site);
        room.leaving.retain(|one| *one != site);
        room.say(json!({ "type": "left", "site": site }), &[], None);
        room.choose(&viewers);
        if room.here.is_empty() && room.saved >= room.changed {
            data.room = None;
        }
    }
}

impl Data {
    fn welcome(
        &mut self,
        who: &str,
        may: &str,
        hello: &Value,
        out: UnboundedSender<Message>,
    ) -> u32 {
        let (viewers, generation) = (self.viewers.clone(), self.generation);
        let may_of = |who: &String| match viewers.contains(who) {
            true => "VIEW",
            false => "EDIT",
        };
        let room = self.room.as_mut().unwrap();
        assert_eq!(hello["rules"], room.rules);
        let seat = &hello["seat"];
        let old = seat["site"].as_u64().map(|site| site as u32);
        let old = old.filter(|site| {
            let known = room.seats.get(site);
            seat["room"] == room.id
                && known.is_some_and(|one| one.key == seat["key"] && one.who == who)
        });
        let site = old.unwrap_or_else(|| {
            let site = room.seats.len() as u32 + 1;
            let seat = Seat {
                key: format!("key-{site}"),
                who: who.into(),
                last: 0,
            };
            room.seats.insert(site, seat);
            site
        });
        let from = hello["heard"].as_u64();
        let from = from.filter(|from| old.is_some() && *from >= room.checkpoint.0);
        let others = room.here.keys().filter(|one| **one != site);
        let people = others.map(|site| {
            let mut person = account(&room.seats[site].who);
            person["site"] = (*site).into();
            person["may"] = may_of(&room.seats[site].who).into();
            person
        });
        let mut head = json!({
            "type": "welcome", "room": room.id, "site": site, "key": room.seats[&site].key,
            "head": room.head, "barrier": room.barrier, "saved": room.saved,
            "generation": generation, "last": room.seats[&site].last, "may": may,
            "item_seq": room.item_seq, "people": people.collect::<Vec<_>>(),
        });
        let mut sealed = &[][..];
        if from.is_none() {
            head["checkpoint"] =
                json!({ "at": room.checkpoint.0, "generation": room.checkpoint.1 });
            sealed = &room.checkpoint.2;
        }
        _ = out.send(message(head, sealed));
        let from = from.unwrap_or(room.checkpoint.0);
        for (_, head, sealed) in room.entries.iter().filter(|(seq, ..)| *seq > from) {
            _ = out.send(message(head.clone(), sealed));
        }
        let mut person = account(who);
        person["site"] = site.into();
        person["may"] = may.into();
        room.here.remove(&site);
        room.say(json!({ "type": "came", "person": person }), &[], None);
        room.here.insert(site, out);
        room.choose(&viewers);
        site
    }

    fn do_as_told(&mut self, site: u32, head: &Value, sealed: &[u8]) {
        self.seen.extend(sealed);
        let versions = self.versions.len() as u64;
        let Some(room) = &mut self.room else {
            return;
        };
        match head["type"].as_str().unwrap() {
            "put" => {
                if let Some(reason) = room.put(site, head, sealed, self.generation) {
                    let refused = json!({
                        "type": "refused", "kind": head["kind"], "number": head["number"],
                        "reason": reason,
                    });
                    _ = room.here[&site].send(message(refused, &[]));
                }
            }
            "checkpoint" => {
                let at = head["at"].as_u64().unwrap();
                assert_eq!((Some(site), at), (room.keeper, room.barrier));
                let mut files = head["files"].as_array().unwrap().iter();
                assert!(files.all(|file| room.files.contains_key(file.as_str().unwrap())));
                room.checkpoint = (at, head["generation"].as_u64().unwrap(), sealed.to_vec());
                room.entries.retain(|(seq, ..)| *seq > at);
                self.checkpoints += 1;
            }
            "saved" => {
                assert!(head["item_seq"].as_u64().unwrap() <= versions);
                room.saved = head["at"].as_u64().unwrap();
            }
            "here" => {
                let generation = &head["generation"];
                let head = json!({ "type": "here", "site": site, "generation": generation });
                room.say(head, sealed, Some(site));
            }
            "check" => {}
            "leave" => {
                room.leaving.push(site);
                room.choose(&self.viewers);
                _ = room.here[&site].send(message(json!({ "type": "leave" }), &[]));
            }
            other => panic!("{other}"),
        }
    }
}

struct Office {
    data: Shared,
    port: u16,
    folders: TempDir,
    _runtime: Runtime,
}

impl Office {
    fn new() -> Self {
        let mut entries = Entries::new();
        let text = b"# Agreement\n\n| Client {from=Sales} |\n| Ana |\n\nFirst secret line\n";
        Container::add_document(&mut entries, "Agreement", text).unwrap();
        Container::insert(&mut entries, PICTURE, b"a secret picture").unwrap();
        let tab = TabFile {
            file: "Model.fsheet".into(),
            name: "Model".into(),
            text: "::: table Sales\nClient\n\n| Ana\n:::\n".into(),
            ..TabFile::default()
        };
        let mut package = Package::beside(&entries, vec![tab]);
        Book::open(&package.tabs).put_in(&mut package).unwrap();
        let entries = package.entries().unwrap();
        let data = Shared::default();
        data.lock().unwrap().versions = vec![Container::to_bytes(&entries).unwrap()];
        let at = "/v1/public/sealed-rooms/{room}";
        let app = Router::new()
            .route(&format!("{at}/open"), post(open))
            .route(&format!("{at}/file"), get(file))
            .route(&format!("{at}/version"), put(version))
            .route(&format!("{at}/connect"), get(enter))
            .route(&format!("{at}/files/{{file}}"), put(put_file).get(get_file))
            .layer(DefaultBodyLimit::max(300 << 20))
            .with_state(data.clone());
        let runtime = Runtime::new().unwrap();
        let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        runtime.spawn(async move { axum::serve(listener, app).await });
        Self {
            data,
            port,
            folders: tempfile::tempdir().unwrap(),
            _runtime: runtime,
        }
    }

    fn data(&self) -> MutexGuard<'_, Data> {
        self.data.lock().unwrap()
    }

    fn link(&self, name: &str) -> String {
        format!(
            "folio://join?server=http%3A%2F%2F127.0.0.1%3A{}&room=r&ticket={name}&sealed=1",
            self.port
        )
    }

    fn app(&self, name: &str) -> App {
        let link = Link::parse(&self.link(name)).unwrap();
        let session = Session::new(link, self.folders.path().join(name), || {}).unwrap();
        App {
            session,
            refused: 0,
        }
    }

    /// Everybody loses the connection.
    fn cut(&self) {
        if let Some(room) = &self.data().room {
            for one in room.here.values() {
                _ = one.send(Message::Close(None));
            }
        }
    }

    fn saved(&self) -> Folio {
        let data = self.data();
        Folio::open(&Container::read(data.versions.last().unwrap()).unwrap()).unwrap()
    }

    /// Nothing that somebody wrote is with the server in words.
    fn has_no_words(&self) {
        let data = self.data();
        for word in [&b"secret"[..], b"Agreement", b"wrote"] {
            assert!(!data.seen.windows(word.len()).any(|one| one == word));
        }
    }
}

struct App {
    session: Session,
    refused: usize,
}

impl App {
    fn text(&self) -> String {
        let state = self.session.state().unwrap();
        state.text(state.parts()[0].id()).unwrap()
    }

    fn write(&mut self, line: &str) {
        let id = self.session.state().unwrap().parts()[0].id().to_owned();
        let at = self.text().len();
        let edit = [(at..at, format!("{line}\n"))];
        self.session.edit(|own| own.edit_text(&id, &edit)).unwrap();
    }

    fn put(&mut self, name: &str, bytes: &[u8]) {
        let mut entries = self.session.entries().unwrap();
        Container::insert(&mut entries, name, bytes).unwrap();
        let take = |own: &mut Replica| own.take_entries(&own.state().clone(), &entries, Role::Edit);
        self.session.edit(take).unwrap().unwrap();
    }

    fn has(&mut self, name: &str) -> bool {
        let folio = self.session.folio().unwrap();
        let blob = folio.state().blobs().get(name).cloned();
        blob.is_some_and(|blob| folio.bytes(&blob.hash).is_some())
    }

    fn rename(&mut self, new: &str) {
        let rename = |own: &mut Replica| {
            let mut book = Book::open(&own.folio().tabs().unwrap());
            let mut beside = Beside::new(&book);
            let id = book.doc().sections().next().unwrap().id;
            book.change("Rename", |book| book.rename_section(id, new))
                .unwrap();
            assert!(beside.tell(&mut book, own, Role::Edit));
        };
        self.session.edit(rename).unwrap();
    }

    fn is_saved(&self) -> bool {
        self.session.status() == Status::Saved
    }
}

fn wait(apps: &mut [&mut App], what: &str, is_so: impl Fn(&mut [&mut App]) -> bool) {
    let began = Instant::now();
    loop {
        for app in apps.iter_mut() {
            let news = app.session.poll();
            let refused = news.iter().filter(|one| matches!(one, News::Refused(..)));
            app.refused += refused.count();
        }
        if is_so(apps) {
            return;
        }
        if began.elapsed() > LONG {
            let texts: Vec<_> = apps
                .iter()
                .map(|app| {
                    (
                        app.session.status(),
                        app.session.is_open().then(|| app.text()),
                    )
                })
                .collect();
            panic!("{what}: {texts:#?}");
        }
        sleep(Duration::from_millis(2));
    }
}

fn wait_same(apps: &mut [&mut App], what: &str) {
    wait(apps, what, |apps| {
        apps.iter().all(|app| app.is_saved()) && {
            let checks: Vec<_> = apps
                .iter_mut()
                .map(|app| app.session.folio().unwrap().checks())
                .collect();
            checks.iter().all(|one| *one == checks[0])
        }
    });
}

fn wait_same_when_open(apps: &mut [&mut App]) {
    wait(apps, "they are open", is_all_open);
    wait_same(apps, "all has come");
}

fn until(what: &str, is_so: impl Fn() -> bool) {
    let began = Instant::now();
    while !is_so() {
        assert!(began.elapsed() < LONG, "{what}");
        sleep(Duration::from_millis(5));
    }
}

fn has_once(text: &str, line: &str) {
    assert_eq!(
        text.lines().filter(|one| *one == line).count(),
        1,
        "{line}\n{text}"
    );
}

fn is_all_open(apps: &mut [&mut App]) -> bool {
    apps.iter().all(|app| app.is_saved())
}

#[test]
fn everybody_has_everything_and_the_file_too() {
    let office = Office::new();
    let (mut ana, mut bea) = (office.app("ana"), office.app("bea"));
    wait(&mut [&mut ana, &mut bea], "they come", is_all_open);
    assert_eq!((ana.session.title(), ana.session.name()), ("Deal", "ANA"));
    let mut lines = Vec::new();
    for round in 0..6 {
        for step in 0..10 {
            for (name, app) in [("ana", &mut ana), ("bea", &mut bea)] {
                let line = format!("{name} wrote {round}.{step}");
                app.write(&line);
                app.session.poll();
                lines.push(line);
            }
            sleep(Duration::from_millis(round * step % 5));
        }
        if round % 2 == 1 {
            office.cut();
        }
    }
    wait_same(&mut [&mut ana, &mut bea], "all has come");
    // Whoever comes later gets it from the server alone.
    let mut carl = office.app("carl");
    wait(&mut [&mut carl], "carl comes", is_all_open);
    let people = ana.session.people();
    assert!(people.iter().any(|one| one.name == "BEA as ana knows them"));
    wait_same(&mut [&mut ana, &mut bea, &mut carl], "carl has it");
    let text = carl.text();
    for line in &lines {
        has_once(&text, line);
    }
    assert_eq!(ana.refused + bea.refused, 0);
    office.has_no_words();
    // The last one saves the file, and then the room is over.
    drop((ana, bea, carl));
    until("the room ends", || office.data().room.is_none());
    let saved = office.saved();
    let id = saved.state().parts()[0].id().to_owned();
    assert_eq!(saved.state().text(&id).unwrap(), text);
    assert!(saved.missing().is_empty());
    assert_eq!(office.data().versions.len(), 2);
}

#[test]
fn a_long_session_is_kept_short() {
    let office = Office::new();
    let (mut ana, mut bea) = (office.app("ana"), office.app("bea"));
    wait(&mut [&mut ana, &mut bea], "they come", is_all_open);
    for step in 0..620 {
        let one = if step % 2 == 0 { &mut ana } else { &mut bea };
        one.write(&format!("wrote {step}"));
        wait(&mut [one], "it is there", |all| all[0].is_saved());
    }
    wait_same(&mut [&mut ana, &mut bea], "all has come");
    assert!(office.data().checkpoints > 0);
    assert!(office.data().room.as_ref().unwrap().entries.len() < 200);
    let mut carl = office.app("carl");
    wait(&mut [&mut carl], "carl comes", is_all_open);
    wait_same(&mut [&mut ana, &mut bea, &mut carl], "carl has it");
    has_once(&carl.text(), "wrote 3");
}

#[test]
fn pictures_come_to_everybody_and_into_the_file() {
    let office = Office::new();
    let mut ana = office.app("ana");
    wait(&mut [&mut ana], "ana comes", is_all_open);
    wait(&mut [&mut ana], "the first picture", |all| {
        all[0].has(PICTURE)
    });
    ana.put("assets/new.png", b"another secret one");
    wait(&mut [&mut ana], "it is sent", is_all_open);
    let mut bea = office.app("bea");
    wait(&mut [&mut ana, &mut bea], "bea has both", |all| {
        all[1].is_saved() && all[1].has(PICTURE) && all[1].has("assets/new.png")
    });
    office.has_no_words();
    drop(ana);
    until("ana is gone", || {
        office.data().room.as_ref().unwrap().here.len() == 1
    });
    drop(bea);
    until("the room ends", || office.data().room.is_none());
    assert!(office.saved().missing().is_empty());
    assert_eq!(office.saved().state().blobs().len(), 2);
}

#[test]
fn an_app_that_ends_saves_first_if_it_is_the_last() {
    let office = Office::new();
    let (mut ana, mut bea) = (office.app("ana"), office.app("bea"));
    wait(&mut [&mut ana, &mut bea], "they come", is_all_open);
    ana.write("ana wrote");
    // Bea is there and can save it later.
    wait(&mut [&mut ana, &mut bea], "ana can go", |all| {
        all[0].session.leave()
    });
    assert_eq!(office.data().versions.len(), 1);
    drop(ana);
    until("ana is gone", || {
        office.data().room.as_ref().unwrap().here.len() == 1
    });
    bea.write("bea wrote");
    assert!(!bea.session.leave());
    wait(&mut [&mut bea], "bea can go", |all| all[0].session.leave());
    assert_eq!(office.data().versions.len(), 2);
    let saved = office.saved();
    let text = saved.state().text(saved.state().parts()[0].id()).unwrap();
    has_once(&text, "ana wrote");
    has_once(&text, "bea wrote");
}

#[test]
fn everybody_has_the_same_names_in_what_is_tracked() {
    let office = Office::new();
    {
        let mut data = office.data();
        let mut entries = Container::read(&data.versions[0]).unwrap();
        let part = Container::parts(&entries).unwrap()[0].file().to_owned();
        let info = entries["info.json"].clone();
        entries.insert("tracked/info.json".into(), info);
        Container::insert(&mut entries, &format!("tracked/{part}"), b"Earlier\n").unwrap();
        data.versions[0] = Container::to_bytes(&entries).unwrap();
    }
    let (mut ana, mut bea) = (office.app("ana"), office.app("bea"));
    wait(&mut [&mut ana, &mut bea], "they come", is_all_open);
    ana.write("ana wrote");
    wait(&mut [&mut ana, &mut bea], "it is there", is_all_open);
    bea.write("bea wrote");
    wait_same(&mut [&mut ana, &mut bea], "all has come");
    let mut carl = office.app("carl");
    wait_same_when_open(&mut [&mut ana, &mut bea, &mut carl]);
    // One's own words have the time of the own clock until they are read again.
    let authors = |app: &mut App| match &app.session.entries().unwrap()["tracked/authors.json"] {
        Entry::File(bytes) => {
            let text = String::from_utf8(bytes.to_vec()).unwrap();
            let lines = text.lines().filter(|line| !line.contains("\"time\""));
            lines.map(str::to_owned).collect::<Vec<_>>()
        }
        Entry::Directory => panic!("it is a file"),
    };
    let known = authors(&mut ana);
    assert!(known.iter().any(|line| line.contains("\"ANA\"")));
    assert!(known.iter().any(|line| line.contains("\"BEA\"")));
    assert_eq!(authors(&mut bea), known);
    assert_eq!(authors(&mut carl), known);
}

#[test]
fn one_of_two_who_go_at_the_same_moment_saves() {
    for _ in 0..10 {
        let office = Office::new();
        let (mut ana, mut bea) = (office.app("ana"), office.app("bea"));
        wait(&mut [&mut ana, &mut bea], "they come", is_all_open);
        ana.write("ana wrote");
        bea.write("bea wrote");
        wait_same(&mut [&mut ana, &mut bea], "all has come");
        wait(&mut [&mut ana, &mut bea], "both can go", |all| {
            let may: Vec<_> = all.iter_mut().map(|one| one.session.leave()).collect();
            !may.contains(&false)
        });
        drop((ana, bea));
        until("the room ends", || office.data().room.is_none());
        assert_eq!(office.data().versions.len(), 2);
    }
}

#[test]
fn who_no_other_home_knows_says_the_name_itself() {
    let office = Office::new();
    office.data().strangers.push("bea".into());
    office.data().addressed.push("carl".into());
    let (mut ana, mut bea) = (office.app("ana"), office.app("bea"));
    let knows = |app: &mut App, name: &str| app.session.people().iter().any(|one| one.name == name);
    wait(&mut [&mut ana, &mut bea], "ana knows bea", |all| {
        knows(all[0], "BEA") && knows(all[1], "ANA as bea knows them")
    });
    let mut carl = office.app("carl");
    wait(&mut [&mut ana, &mut bea, &mut carl], "carl too", |all| {
        knows(all[2], "BEA")
    });
    // A name goes before an address, and the address is there too.
    wait(&mut [&mut ana, &mut bea, &mut carl], "carl's name", |all| {
        let people = all[0].session.people();
        let mut carls = people.iter().filter(|one| one.name == "CARL");
        carls.any(|one| one.email.as_deref() == Some("carl@example.com"))
    });
}

#[test]
fn a_new_key_stops_nobody() {
    let office = Office::new();
    let (mut ana, mut bea) = (office.app("ana"), office.app("bea"));
    wait(&mut [&mut ana, &mut bea], "they come", is_all_open);
    for generation in 1..4 {
        ana.write(&format!("wrote before {generation}"));
        ana.session.poll();
        {
            let mut data = office.data();
            data.generation = generation;
            let head = json!({ "type": "generation", "generation": generation });
            data.room.as_ref().unwrap().say(head, &[], None);
        }
        bea.write(&format!("wrote after {generation}"));
        wait_same(&mut [&mut ana, &mut bea], "all has come");
    }
    let mut carl = office.app("carl");
    wait(&mut [&mut carl], "carl comes", is_all_open);
    for generation in 1..4 {
        has_once(&carl.text(), &format!("wrote before {generation}"));
        has_once(&carl.text(), &format!("wrote after {generation}"));
    }
    assert_eq!(ana.refused + bea.refused, 0);
}

#[test]
fn documents_follow_the_sheets_whoever_keeps_the_room() {
    let office = Office::new();
    let (mut ana, mut bea) = (office.app("ana"), office.app("bea"));
    wait(&mut [&mut ana, &mut bea], "they come", is_all_open);
    ana.rename("Costs");
    wait(&mut [&mut ana, &mut bea], "it follows", |all| {
        all.iter().all(|one| one.text().contains("from=Costs"))
    });
    // The one who renames it, and keeps the room, is gone before anything follows.
    ana.rename("Rates");
    wait(&mut [&mut ana], "it is there", |all| all[0].is_saved());
    drop(ana);
    wait(&mut [&mut bea], "bea does it", |all| {
        all[0].text().contains("from=Rates")
    });
}

#[test]
fn work_without_a_connection_comes_back() {
    let office = Office::new();
    let mut ana = office.app("ana");
    wait(&mut [&mut ana], "ana comes", is_all_open);
    ana.write("ana wrote one");
    wait(&mut [&mut ana], "it is there", is_all_open);
    // The app is closed with something that the room does not have.
    ana.write("ana wrote two");
    drop(ana);
    let mut bea = office.app("bea");
    wait(&mut [&mut bea], "bea comes", is_all_open);
    bea.write("bea wrote");
    wait(&mut [&mut bea], "it is there", is_all_open);
    let mut ana = office.app("ana");
    wait_same(&mut [&mut ana, &mut bea], "ana is back");
    for line in ["ana wrote one", "ana wrote two", "bea wrote"] {
        has_once(&bea.text(), line);
    }
    // And so when the room ended meanwhile.
    ana.write("ana wrote three");
    ana.session.keep().unwrap();
    drop((ana, bea));
    until("the room ends", || office.data().room.is_none());
    let mut ana = office.app("ana");
    wait(&mut [&mut ana], "ana is back", is_all_open);
    has_once(&ana.text(), "ana wrote three");
}

#[test]
fn who_only_reads_sees_the_file_until_somebody_writes() {
    let office = Office::new();
    office.data().viewers.push("carl".into());
    let mut carl = office.app("carl");
    wait(&mut [&mut carl], "carl sees it", |all| {
        all[0].session.is_open() && all[0].has(PICTURE)
    });
    assert_eq!(carl.session.role(), Role::View);
    drop(carl);
    let mut ana = office.app("ana");
    let mut carl = office.app("carl");
    wait(&mut [&mut ana, &mut carl], "both are there", is_all_open);
    ana.write("ana wrote");
    wait_same(&mut [&mut ana, &mut carl], "carl sees it");
    assert_eq!(carl.session.role(), Role::View);
    // Ana is the last who may save, though carl stays.
    drop(ana);
    until("it is saved", || office.data().versions.len() == 2);
}

/// Two people at a real home, each with a new link to the same folio. It writes into that folio:
/// `FOLIO_LINKS="folio://… folio://…" cargo test -p folio-join --test sealed real -- --ignored --nocapture`
#[test]
#[ignore = "needs links to a folio that is only for this"]
fn real_homes() {
    let links = std::env::var("FOLIO_LINKS").expect("two links in FOLIO_LINKS");
    try_two_people(&links.split_whitespace().collect::<Vec<_>>());
}

#[test]
fn what_is_tried_at_real_homes_holds_here() {
    let office = Office::new();
    try_two_people(&[&office.link("ana"), &office.link("bea")]);
    until("the room ends", || office.data().room.is_none());
}

fn try_two_people(links: &[&str]) {
    let folders = tempfile::tempdir().unwrap();
    let app = |number: usize, folder: &str| App {
        session: Session::new(
            Link::parse(links[number]).expect("a link to a folio"),
            folders.path().join(folder),
            || {},
        )
        .unwrap(),
        refused: 0,
    };
    let own = std::process::id();
    let (mut one, mut two) = (app(0, "one"), app(1, "two"));
    wait(&mut [&mut one, &mut two], "they come", is_all_open);
    println!("{} and {} are in", one.session.name(), two.session.name());
    let mut lines = Vec::new();
    for step in 0..20 {
        for (name, app) in [("one", &mut one), ("two", &mut two)] {
            let line = format!("{name} wrote {own}.{step}");
            app.write(&line);
            app.session.poll();
            lines.push(line);
        }
        sleep(Duration::from_millis(50));
    }
    wait_same(&mut [&mut one, &mut two], "both have all");
    println!("both have all");
    let picture = format!("assets/test-{own}.png");
    one.put(&picture, format!("a picture {own}").as_bytes());
    wait(&mut [&mut one, &mut two], "the picture comes", |all| {
        all[1].has(&picture)
    });
    println!("the picture came");
    // The first goes, and comes back with what it kept.
    let began = Instant::now();
    wait(&mut [&mut one, &mut two], "the first can go", |all| {
        all[0].session.leave()
    });
    drop(one);
    two.write(&format!("two wrote {own} alone"));
    lines.push(format!("two wrote {own} alone"));
    wait(&mut [&mut two], "it is there", is_all_open);
    let mut one = app(0, "one");
    wait_same(&mut [&mut one, &mut two], "the first is back");
    println!("the first is back after {:?}", began.elapsed());
    for line in &lines {
        has_once(&one.text(), line);
    }
    assert_eq!(one.refused + two.refused, 0);
    wait(&mut [&mut one, &mut two], "the first goes", |all| {
        all[0].session.leave()
    });
    drop(one);
    wait(&mut [&mut two], "the first is gone", |all| {
        all[0].session.people().is_empty()
    });
    let began = Instant::now();
    wait(&mut [&mut two], "the last saves", |all| {
        all[0].session.leave()
    });
    println!("saved in {:?}", began.elapsed());
    // Whoever comes then has the file with everything.
    drop(two);
    sleep(Duration::from_secs(2));
    let mut two = app(1, "two");
    wait(&mut [&mut two], "the second is back", is_all_open);
    for line in &lines {
        has_once(&two.text(), line);
    }
    wait(&mut [&mut two], "the picture is in the file", |all| {
        all[0].has(&picture)
    });
    wait(&mut [&mut two], "the second goes", |all| {
        all[0].session.leave()
    });
}
