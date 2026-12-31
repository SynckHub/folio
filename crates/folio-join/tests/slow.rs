//! What people do does not wait for a version that takes long to save.

use std::{
    thread::sleep,
    time::{Duration, Instant},
};

use folio_join::{Link, Session};
use folio_package::{Container, Entries, write_file};
use folio_room::Role;
use folio_server::{Author, Folder, Guest, Host, Opened, Server, Times, Trouble};
use tokio::{net::TcpListener, runtime::Runtime};

/// A program that needs two seconds to save.
struct Slow(Folder);

impl Host for Slow {
    fn admit(&self, room: &str, ticket: &str) -> Result<Guest, Trouble> {
        self.0.admit(room, ticket)
    }
    fn open(&self, room: &str) -> Result<Opened, Trouble> {
        self.0.open(room)
    }
    fn renew(&self, room: &str, lease: &str, who: &[String]) -> Result<Vec<Option<Role>>, Trouble> {
        self.0.renew(room, lease, who)
    }
    fn file(&self, room: &str, hash: &str) -> Result<Vec<u8>, Trouble> {
        self.0.file(room, hash)
    }
    fn put_file(&self, room: &str, lease: &str, hash: &str, bytes: &[u8]) -> Result<(), Trouble> {
        self.0.put_file(room, lease, hash, bytes)
    }
    fn append(&self, room: &str, lease: &str, records: &[u8]) -> Result<(), Trouble> {
        self.0.append(room, lease, records)
    }
    fn checkpoint(&self, room: &str, lease: &str, state: &[u8]) -> Result<(), Trouble> {
        self.0.checkpoint(room, lease, state)
    }
    fn save(&self, room: &str, lease: &str, new: &[u8], by: &[Author]) -> Result<(), Trouble> {
        sleep(Duration::from_secs(2));
        self.0.save(room, lease, new, by)
    }
    fn close(&self, room: &str, lease: &str, memory: &[u8]) -> Result<(), Trouble> {
        self.0.close(room, lease, memory)
    }
    fn left_open(&self) -> Result<Vec<String>, Trouble> {
        self.0.left_open()
    }
}

#[test]
fn nobody_waits_for_a_version_that_is_being_saved() {
    let (folder, apps) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut entries = Entries::new();
    Container::add_document(&mut entries, "Agreement", b"First\n").unwrap();
    let path = folder.path().join("Deal.folio");
    write_file(&path, &Container::to_bytes(&entries).unwrap()).unwrap();
    let times = Times {
        save: Duration::from_millis(50),
        at_most: Duration::from_millis(100),
        ..Times::default()
    };
    let runtime = Runtime::new().unwrap();
    let server = Server::new(Slow(Folder::open(folder.path()).unwrap()), times);
    let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let served = runtime.spawn(server.serve(listener, async move { _ = stopped.await }));
    let mut people = ["Ana", "Bea"].map(|name| {
        let ticket = Folder::invite(folder.path(), "Deal.folio", name, Role::Edit).unwrap();
        let link = Link {
            server: address.parse().unwrap(),
            room: "Deal.folio".into(),
            ticket,
            place: None,
            sealed: false,
        };
        Session::new(link, apps.path().join(name), || {}).unwrap()
    });
    let wait = |is_done: &dyn Fn(&[Session; 2]) -> bool, people: &mut [Session; 2]| {
        let began = Instant::now();
        while !is_done(people) {
            assert!(began.elapsed() < Duration::from_secs(20), "it comes");
            for one in people.iter_mut() {
                one.poll();
            }
            sleep(Duration::from_millis(2));
        }
        began.elapsed()
    };
    wait(&|people| people.iter().all(Session::is_open), &mut people);
    let id = people[0].state().unwrap().parts()[0].id().to_owned();
    let mut times = Vec::new();
    // A version is being saved nearly all of the time.
    for number in 0..40 {
        let line = format!("{number}\n");
        people[0].edit(|own| own.edit_text(&id, &[(0..0, line.clone())]));
        let has_it = |people: &[Session; 2]| {
            let text = people[1].state().unwrap().text(&id).unwrap();
            text.starts_with(&line)
        };
        times.push(wait(&has_it, &mut people));
        sleep(Duration::from_millis(100));
    }
    let longest = *times.iter().max().unwrap();
    assert!(longest < Duration::from_secs(1), "{longest:?}");
    // The server ends, and has all of it.
    _ = stop.send(());
    runtime.block_on(served).unwrap().unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let entries = Container::read(&bytes).unwrap();
    let saved = folio_room::Folio::open(&entries).unwrap();
    let text = saved.state().text(&id).unwrap();
    assert!(
        text.starts_with("39\n") && text.ends_with("0\nFirst\n"),
        "{text}"
    );
}
