//! Real apps on a real server: connections that are cut, servers that are killed and folders that
//! are opened again. Whatever happens, everybody ends with the same and nothing is lost.

use std::{
    io::{Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::sleep,
    time::{Duration, Instant},
};

use folio_join::{Link, News, Session, Status};
use folio_package::{Container, Entries, write_file};
use folio_room::{Closed, Folio, Role};
use folio_server::{Folder, Server, Times};
use tempfile::TempDir;
use tokio::{
    io::copy_bidirectional,
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    sync::{oneshot, watch},
    task::JoinHandle,
};

const TIMES: Times = Times {
    follow: Duration::from_millis(30),
    check: Duration::from_millis(200),
    save: Duration::from_millis(100),
    at_most: Duration::from_secs(1),
    renew: Duration::from_millis(300),
    close: Duration::from_millis(300),
};
const LONG: Duration = Duration::from_secs(20);

struct Office {
    folder: TempDir,
    runtime: Option<(Runtime, JoinHandle<std::io::Result<()>>)>,
    stop: Option<oneshot::Sender<()>>,
    /// Apps come through here, and it can be cut.
    address: SocketAddr,
    behind: Arc<std::sync::Mutex<SocketAddr>>,
    cut: watch::Sender<u64>,
    is_open: Arc<AtomicBool>,
    _line: Runtime,
}

impl Office {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let mut entries = Entries::new();
        Container::add_document(&mut entries, "Agreement", b"# Agreement\n\nFirst line\n").unwrap();
        Container::add_document(&mut entries, "Annex", b"Second document\n").unwrap();
        let bytes = Container::to_bytes(&entries).unwrap();
        write_file(&folder.path().join("Deal.folio"), &bytes).unwrap();
        let line = Runtime::new().unwrap();
        let behind = Arc::new(std::sync::Mutex::new(([127, 0, 0, 1], 1).into()));
        let (cut, cuts) = watch::channel(0);
        let is_open = Arc::new(AtomicBool::new(true));
        let listener = line.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = listener.local_addr().unwrap();
        let (to, open) = (behind.clone(), is_open.clone());
        line.spawn(async move {
            while let Ok((mut app, _)) = listener.accept().await {
                if !open.load(Ordering::Relaxed) {
                    continue;
                }
                let (to, mut cuts) = (*to.lock().unwrap(), cuts.clone());
                cuts.mark_unchanged();
                tokio::spawn(async move {
                    let Ok(mut server) = TcpStream::connect(to).await else {
                        return;
                    };
                    tokio::select! {
                        _ = copy_bidirectional(&mut app, &mut server) => {}
                        _ = cuts.changed() => {}
                    }
                });
            }
        });
        let mut office = Self {
            folder,
            runtime: None,
            stop: None,
            address,
            behind,
            cut,
            is_open,
            _line: line,
        };
        office.begin();
        office
    }

    fn begin(&mut self) {
        let runtime = Runtime::new().unwrap();
        let root = self.folder.path().to_owned();
        let folder = (0..100).find_map(|_| {
            let folder = Folder::open(&root).ok();
            if folder.is_none() {
                sleep(Duration::from_millis(50));
            }
            folder
        });
        let server = Server::new(folder.expect("the last server is gone"), TIMES);
        let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        *self.behind.lock().unwrap() = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let served = runtime.spawn(server.serve(listener, async move { _ = stopped.await }));
        self.runtime = Some((runtime, served));
        self.stop = Some(stop);
    }

    /// The server ends as it should.
    fn end(&mut self) {
        _ = self.stop.take().unwrap().send(());
        let (runtime, served) = self.runtime.take().unwrap();
        runtime.block_on(served).unwrap().unwrap();
    }

    fn cut(&self) {
        self.cut.send_modify(|count| *count += 1);
    }

    fn connect(&self, is_open: bool) {
        self.is_open.store(is_open, Ordering::Relaxed);
        self.cut();
    }

    fn link(&self, name: &str, role: Role) -> Link {
        let ticket = Folder::invite(self.folder.path(), "Deal.folio", name, role).unwrap();
        let server = format!("http://{}", self.address);
        Link {
            server: server.parse().unwrap(),
            room: "Deal.folio".into(),
            ticket,
            place: None,
            sealed: false,
        }
    }

    fn saved(&self) -> Folio {
        let bytes = std::fs::read(self.folder.path().join("Deal.folio")).unwrap();
        Folio::open(&Container::read(&bytes).unwrap()).unwrap()
    }
}

struct App {
    session: Session,
    folder: PathBuf,
    link: Link,
    refused: usize,
}

impl App {
    fn new(link: Link, folder: &Path) -> Self {
        Self {
            session: Session::new(link.clone(), folder.to_owned(), || {}).unwrap(),
            folder: folder.to_owned(),
            link,
            refused: 0,
        }
    }

    fn poll(&mut self) {
        for news in self.session.poll() {
            if matches!(news, News::Refused(..)) {
                self.refused += 1;
            }
        }
    }

    fn first(&self) -> String {
        self.session.state().unwrap().parts()[0].id().to_owned()
    }

    fn text(&self) -> String {
        let state = self.session.state().unwrap();
        state.text(&self.first()).unwrap()
    }

    /// Writes a line at the end or at the beginning.
    fn write(&mut self, line: &str, is_first: bool) {
        let (id, text) = (self.first(), self.text());
        let at = if is_first { 0 } else { text.len() };
        let edit = [(at..at, format!("{line}\n"))];
        assert!(self.session.edit(|own| own.edit_text(&id, &edit)).unwrap());
    }
}

fn wait(apps: &mut [&mut App], what: &str, is_so: impl Fn(&mut [&mut App]) -> bool) {
    let began = Instant::now();
    loop {
        for app in &mut *apps {
            app.poll();
        }
        if is_so(apps) {
            return;
        }
        let texts: Vec<_> = apps
            .iter()
            .map(|app| {
                (
                    app.session.status(),
                    app.session.state().map(|_| app.text()),
                )
            })
            .collect();
        assert!(began.elapsed() < LONG, "{what}: {texts:#?}");
        sleep(Duration::from_millis(3));
    }
}

fn wait_saved(apps: &mut [&mut App], what: &str) {
    wait(apps, what, |apps| {
        let is_saved = |app: &&mut App| app.session.status() == Status::Saved;
        apps.iter().all(is_saved) && apps.windows(2).all(|two| two[0].text() == two[1].text())
    });
}

fn has_once(text: &str, line: &str) {
    assert_eq!(
        text.lines().filter(|one| *one == line).count(),
        1,
        "{line} in\n{text}"
    );
}

#[test]
fn everybody_has_everything_after_cuts_and_restarts() {
    let mut office = Office::new();
    let own = tempfile::tempdir().unwrap();
    let mut ana = App::new(office.link("Ana", Role::Edit), &own.path().join("ana"));
    let mut bea = App::new(office.link("Bea", Role::Edit), &own.path().join("bea"));
    wait_saved(&mut [&mut ana, &mut bea], "the folio opens");
    let mut lines = Vec::new();
    for round in 0..60 {
        let line = format!("ana {round}");
        ana.write(&line, round % 3 == 0);
        lines.push(line);
        let line = format!("bea {round}");
        bea.write(&line, round % 4 == 0);
        lines.push(line);
        for _ in 0..4 {
            ana.poll();
            bea.poll();
            sleep(Duration::from_millis(2));
        }
        match round {
            10 | 20 | 35 => office.cut(),
            // It ends, and another one goes on.
            28 => {
                office.end();
                office.begin();
            }
            // Bea closes the app at once, and opens it again.
            45 => {
                let (link, folder) = (bea.link.clone(), bea.folder.clone());
                drop(bea);
                bea = App::new(link, &folder);
            }
            _ => {}
        }
    }
    wait_saved(&mut [&mut ana, &mut bea], "all is quiet");
    for line in &lines {
        has_once(&ana.text(), line);
    }
    let text = ana.text();
    drop((ana, bea));
    let began = Instant::now();
    while office
        .folder
        .path()
        .join(".rooms")
        .read_dir()
        .unwrap()
        .count()
        > 1
    {
        assert!(began.elapsed() < LONG, "the room closes");
        sleep(Duration::from_millis(20));
    }
    let saved = office.saved();
    let first = saved.state().parts()[0].id().to_owned();
    assert_eq!(saved.state().text(&first).unwrap(), text);
    office.end();
}

/// A day on the train: the room ended meanwhile, and others went on.
#[test]
fn work_without_a_connection_comes_back() {
    let mut office = Office::new();
    let own = tempfile::tempdir().unwrap();
    let mut ana = App::new(office.link("Ana", Role::Edit), &own.path().join("ana"));
    let mut bea = App::new(office.link("Bea", Role::Edit), &own.path().join("bea"));
    wait_saved(&mut [&mut ana, &mut bea], "the folio opens");
    office.connect(false);
    ana.write("on the train", false);
    drop(bea);
    wait(&mut [&mut ana], "away", |apps| {
        apps[0].session.status() == Status::Away
    });
    let (link, folder) = (ana.link.clone(), ana.folder.clone());
    drop(ana);
    let began = Instant::now();
    while office
        .folder
        .path()
        .join(".rooms")
        .read_dir()
        .unwrap()
        .count()
        > 1
    {
        assert!(began.elapsed() < LONG, "the room closes");
        sleep(Duration::from_millis(20));
    }
    let mut ana = App::new(link, &folder);
    assert!(
        ana.text().contains("on the train"),
        "it shows before any connection"
    );
    ana.write("still on the train", true);
    office.connect(true);
    let mut bea = App::new(
        office.link("Bea", Role::Edit),
        &own.path().join("bea again"),
    );
    wait(&mut [&mut bea], "Bea is back", |apps| {
        apps[0].session.is_open()
    });
    bea.write("in the office", true);
    wait_saved(&mut [&mut ana, &mut bea], "both are back");
    for line in ["on the train", "still on the train", "in the office"] {
        has_once(&bea.text(), line);
    }
    office.end();
}

#[test]
fn a_server_without_place_is_tried_until_it_has_one() {
    let (office, apps) = (Office::new(), tempfile::tempdir().unwrap());
    let mut ana = App::new(office.link("Ana", Role::Edit), &apps.path().join("ana"));
    wait_saved(&mut [&mut ana], "Ana opens it");
    // It answers everybody that there is no place.
    let full = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let place = std::mem::replace(
        &mut *office.behind.lock().unwrap(),
        full.local_addr().unwrap(),
    );
    std::thread::spawn(move || {
        for stream in full.incoming() {
            let mut stream = stream.unwrap();
            _ = stream.read(&mut [0; 4096]);
            _ = stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n");
        }
    });
    office.cut();
    let mut bea = App::new(office.link("Bea", Role::Edit), &apps.path().join("bea"));
    wait(&mut [&mut ana, &mut bea], "both hear it", |apps| {
        apps.iter().all(|app| app.session.status() == Status::Busy)
    });
    ana.write("Written meanwhile", false);
    *office.behind.lock().unwrap() = place;
    wait(&mut [&mut ana, &mut bea], "both are in", |apps| {
        apps.iter().all(|app| app.session.is_open())
    });
    wait_saved(&mut [&mut ana, &mut bea], "both have the same");
    has_once(&bea.text(), "Written meanwhile");
}

#[test]
fn files_come_before_what_names_them() {
    let mut office = Office::new();
    let own = tempfile::tempdir().unwrap();
    let mut ana = App::new(office.link("Ana", Role::Edit), &own.path().join("ana"));
    let mut bea = App::new(office.link("Bea", Role::Edit), &own.path().join("bea"));
    wait_saved(&mut [&mut ana, &mut bea], "the folio opens");
    let picture: Vec<u8> = (0..3_000_000_u32).map(|at| (at % 251) as u8).collect();
    let mut entries = ana.session.entries().unwrap();
    Container::insert(&mut entries, "assets/plan.png", &picture).unwrap();
    let taken = ana
        .session
        .edit(|own| own.take_entries(&own.state().clone(), &entries, Role::Edit));
    taken.unwrap().unwrap();
    // While the picture goes, Bea writes.
    bea.write("meanwhile", false);
    wait(&mut [&mut ana, &mut bea], "the picture comes", |apps| {
        let folio = apps[1].session.folio().unwrap();
        folio.state().blobs().contains_key("assets/plan.png") && folio.missing().is_empty()
    });
    wait_saved(&mut [&mut ana, &mut bea], "all is quiet");
    let theirs = bea.session.entries().unwrap();
    assert_eq!(theirs, ana.session.entries().unwrap());
    office.end();
    assert!(
        office
            .saved()
            .state()
            .blobs()
            .contains_key("assets/plan.png")
    );
}

#[test]
fn nobody_does_more_than_their_role() {
    let mut office = Office::new();
    let own = tempfile::tempdir().unwrap();
    let mut ana = App::new(office.link("Ana", Role::Edit), &own.path().join("ana"));
    let mut eva = App::new(office.link("Eva", Role::View), &own.path().join("eva"));
    wait_saved(&mut [&mut ana, &mut eva], "the folio opens");
    wait(&mut [&mut ana, &mut eva], "Ana hears of Eva", |apps| {
        let people = apps[0].session.people();
        people.iter().any(|person| person.name == "Eva")
    });
    eva.write("not allowed", false);
    wait(&mut [&mut eva], "it is refused", |apps| {
        apps[0].refused == 1
    });
    ana.write("allowed", false);
    wait_saved(&mut [&mut ana, &mut eva], "all is quiet");
    assert!(!eva.text().contains("not allowed"));

    let mut wrong = ana.link.clone();
    wrong.ticket = "guess".into();
    let mut nobody = App::new(wrong, &own.path().join("nobody"));
    wait(&mut [&mut nobody], "no entry", |apps| {
        apps[0].session.status() == Status::Closed(Closed::NotAllowed)
    });
    // The host takes the keys away while they are in.
    std::fs::write(office.folder.path().join("people.json"), "[]").unwrap();
    wait(&mut [&mut ana, &mut eva], "all are sent out", |apps| {
        let closed = Status::Closed(Closed::NotAllowed);
        apps.iter().all(|app| app.session.status() == closed)
    });
    office.end();
}

/// A server ends in the middle of the work, again and again, while a change is on its way and
/// another version is being saved.
#[test]
fn a_server_that_ends_well_loses_nothing() {
    let mut office = Office::new();
    let own = tempfile::tempdir().unwrap();
    let mut ana = App::new(office.link("Ana", Role::Edit), &own.path().join("ana"));
    let mut bea = App::new(office.link("Bea", Role::Edit), &own.path().join("bea"));
    wait_saved(&mut [&mut ana, &mut bea], "the folio opens");
    let mut lines = Vec::new();
    for round in 0..12 {
        for step in 0..8 {
            // Lines that are nearly the same are the hardest to tell apart.
            for (name, app) in [("ana", &mut ana), ("bea", &mut bea)] {
                let line = format!("{name} {round} {step}");
                app.write(&line, step % 3 == 0);
                app.poll();
                lines.push(line);
            }
            sleep(Duration::from_millis(round * step % 11));
        }
        office.end();
        office.begin();
        ana.session.try_now();
        bea.session.try_now();
        wait_saved(&mut [&mut ana, &mut bea], "another server");
    }
    for line in &lines {
        has_once(&ana.text(), line);
    }
    office.end();
    let saved = office.saved();
    let first = saved.state().parts()[0].id().to_owned();
    assert_eq!(saved.state().text(&first).unwrap(), ana.text());
}

/// The app is killed after the room took what waited, and before it could note that.
#[test]
fn what_an_old_file_still_has_is_not_done_twice() {
    let mut office = Office::new();
    let own = tempfile::tempdir().unwrap();
    let (folder, old) = (own.path().join("ana"), own.path().join("old"));
    let mut ana = App::new(office.link("Ana", Role::Edit), &folder);
    wait_saved(&mut [&mut ana], "the folio opens");
    office.connect(false);
    wait(&mut [&mut ana], "away", |apps| {
        apps[0].session.status() == Status::Away
    });
    ana.write("on the train", false);
    let link = ana.link.clone();
    drop(ana);
    std::fs::create_dir(&old).unwrap();
    for name in ["kept.json", "seat.json"] {
        std::fs::copy(folder.join(name), old.join(name)).unwrap();
    }
    office.connect(true);
    let mut ana = App::new(link.clone(), &folder);
    wait_saved(&mut [&mut ana], "it comes back");
    has_once(&ana.text(), "on the train");
    drop(ana);
    for names in [&["kept.json"][..], &["kept.json", "seat.json"]] {
        for name in names {
            std::fs::copy(old.join(name), folder.join(name)).unwrap();
        }
        // What is done before the room says anything is new.
        let new = format!("after the train {}", names.len());
        let mut ana = App::new(link.clone(), &folder);
        ana.write(&new, false);
        wait_saved(&mut [&mut ana], "it comes back again");
        has_once(&ana.text(), "on the train");
        has_once(&ana.text(), &new);
    }
    office.end();
}

/// Files that somebody without a ticket sends are not even read, and one that never ends keeps
/// nobody waiting.
#[test]
fn files_that_do_not_come_stop_nothing() {
    let mut office = Office::new();
    let link = office.link("Ana", Role::Edit);
    let address = *office.behind.lock().unwrap();
    let hash = "0".repeat(64);
    let begin = |ticket: &str| {
        let mut line = std::net::TcpStream::connect(address).unwrap();
        line.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        write!(
            line,
            "PUT /rooms/Deal.folio/files/{hash} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer \
             {ticket}\r\nContent-Length: 1000000\r\n\r\nabc"
        )
        .unwrap();
        let mut answer = [0; 12];
        let is_answered = line.read_exact(&mut answer).is_ok();
        (line, is_answered.then_some(answer))
    };
    let (_, answer) = begin("guess");
    assert_eq!(answer.as_ref(), Some(b"HTTP/1.1 403"));
    let (_line, answer) = begin(&link.ticket);
    assert_eq!(answer, None);
    let began = Instant::now();
    office.end();
    assert!(began.elapsed() < Duration::from_secs(8));
}

/// Another version of the app wrote what waits, or the disk broke it. Nobody stays outside for
/// that, and what waited is not gone.
#[test]
fn what_cannot_be_read_locks_nobody_out() {
    let mut office = Office::new();
    let own = tempfile::tempdir().unwrap();
    let folder = own.path().join("ana");
    let mut ana = App::new(office.link("Ana", Role::Edit), &folder);
    wait_saved(&mut [&mut ana], "the folio opens");
    office.connect(false);
    wait(&mut [&mut ana], "away", |apps| {
        apps[0].session.status() == Status::Away
    });
    ana.write("on the train", false);
    // The app has this file, too.
    let entries = ana.session.entries().unwrap();
    std::fs::write(
        folder.join("Deal.folio"),
        Container::to_bytes(&entries).unwrap(),
    )
    .unwrap();
    let link = ana.link.clone();
    drop(ana);
    office.connect(true);
    for (count, name) in ["kept.json", "seat.json"].into_iter().enumerate() {
        std::fs::write(folder.join(name), "{\"other\":1}").unwrap();
        let mut ana = App::new(link.clone(), &folder);
        wait_saved(&mut [&mut ana], "it opens");
        assert!(!ana.text().contains("on the train"));
        let copy = folder.join(format!("aside/{}.folio", count + 1));
        let copy = Container::read(&std::fs::read(copy).unwrap()).unwrap();
        let copy = Folio::open(&copy).unwrap();
        let id = copy.state().parts()[0].id().to_owned();
        assert!(copy.state().text(&id).unwrap().contains("on the train"));
    }
    office.end();
}
