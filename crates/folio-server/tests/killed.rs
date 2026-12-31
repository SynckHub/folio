//! The power goes: the program is killed at any moment, and nothing that somebody was told is
//! kept may be gone.

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

use folio_join::{Link, Session, Status};
use folio_package::{Container, Entries, write_file};
use folio_room::{Beside, Folio, Role};
use sheet_core::Book;
use sheet_format::{Package, TabFile};

/// It does not outlive a test that fails.
struct Running(Child);

impl Running {
    fn kill(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }

    /// As a system asks it to end.
    fn end(&mut self) {
        if cfg!(unix) {
            let id = self.0.id().to_string();
            Command::new("kill").arg(id).status().unwrap();
            self.0.wait().unwrap();
        } else {
            self.kill();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        _ = self.0.kill();
        _ = self.0.wait();
    }
}

fn serve(folder: &Path, port: u16) -> (Running, u16) {
    let mut server = Command::new(env!("CARGO_BIN_EXE_folio-server"))
        .arg("serve")
        .arg(folder)
        .args(["--listen", &format!("127.0.0.1:{port}")])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let out = server.stdout.take().unwrap();
    BufReader::new(out).read_line(&mut line).unwrap();
    let port = line.trim().rsplit(':').next().unwrap();
    (Running(server), port.parse().expect(&line))
}

fn invite(folder: &Path, name: &str, port: u16) -> Link {
    let invited = Command::new(env!("CARGO_BIN_EXE_folio-server"))
        .arg("invite")
        .arg(folder)
        .args(["Deal.folio", name, "--address"])
        .arg(format!("http://127.0.0.1:{port}"))
        .output()
        .unwrap();
    Link::parse(&String::from_utf8(invited.stdout).unwrap()).unwrap()
}

fn text(session: &Session) -> String {
    let state = session.state().unwrap();
    state.text(state.parts()[0].id()).unwrap()
}

fn write(session: &mut Session, line: &str) {
    let id = session.state().unwrap().parts()[0].id().to_owned();
    let at = text(session).len();
    let edit = [(at..at, format!("{line}\n"))];
    session.edit(|own| own.edit_text(&id, &edit)).unwrap();
}

fn wait(sessions: &mut [Session], is_so: impl Fn(&[Session]) -> bool) {
    let began = Instant::now();
    loop {
        for session in &mut *sessions {
            session.poll();
        }
        if is_so(sessions) {
            return;
        }
        assert!(
            began.elapsed() < Duration::from_secs(30),
            "it takes too long"
        );
        sleep(Duration::from_millis(2));
    }
}

const PICTURE: &str = "assets/plan.png";

fn saved(file: &Path) -> Folio {
    let bytes = std::fs::read(file).unwrap();
    Folio::open(&Container::read(&bytes).unwrap()).unwrap()
}

fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let began = Instant::now();
    while !is_so() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        sleep(Duration::from_millis(50));
    }
}

fn put(session: &mut Session, picture: Option<&[u8]>) {
    let mut entries = session.entries().unwrap();
    entries.remove(PICTURE);
    if let Some(picture) = picture {
        Container::insert(&mut entries, PICTURE, picture).unwrap();
    }
    let take = |own: &mut folio_room::Replica| {
        own.take_entries(&own.state().clone(), &entries, folio_room::Role::Edit)
    };
    session.edit(take).unwrap().unwrap();
}

/// A picture is deleted and the folio saved without it, and the server is killed. Then somebody
/// writes the file beside the room.
#[test]
fn a_room_goes_on_from_what_it_left() {
    let office = tempfile::tempdir().unwrap();
    let own = tempfile::tempdir().unwrap();
    let mut entries = Entries::new();
    Container::add_document(&mut entries, "Agreement", b"Start\n").unwrap();
    Container::insert(&mut entries, PICTURE, b"picture").unwrap();
    let file = office.path().join("Deal.folio");
    write_file(&file, &Container::to_bytes(&entries).unwrap()).unwrap();
    // The end of another room was cut in the middle.
    let half = office.path().join(".rooms/.ended-1");
    std::fs::create_dir_all(&half).unwrap();
    std::fs::write(half.join("name"), "Deal.folio").unwrap();
    let (mut server, port) = serve(office.path(), 0);
    assert!(!half.exists());
    let link = invite(office.path(), "Ana", port);
    let mut sessions = [Session::new(link, own.path().join("Ana"), || {}).unwrap()];
    let is_saved = |all: &[Session]| all[0].status() == Status::Saved;
    until("the picture comes", || {
        sessions[0].poll();
        let folio = sessions[0].folio();
        folio.is_some_and(|folio| folio.missing().is_empty())
    });
    put(&mut sessions[0], None);
    wait(&mut sessions, is_saved);
    let has_picture = || saved(&file).state().blobs().contains_key(PICTURE);
    until("it is saved without the picture", || !has_picture());
    server.kill();

    (server, _) = serve(office.path(), port);
    sessions[0].try_now();
    wait(&mut sessions, |all| all[0].status() == Status::Away);
    write(&mut sessions[0], "after");
    put(&mut sessions[0], Some(b"picture"));
    wait(&mut sessions, is_saved);
    until("it is saved with the picture", has_picture);
    server.kill();

    let theirs = Entries::from_iter(entries.clone());
    write_file(&file, &Container::to_bytes(&theirs).unwrap()).unwrap();
    (server, _) = serve(office.path(), port);
    let aside = office.path().join("Deal (aside 1).folio");
    let line = |file: &Path| {
        let folio = saved(file);
        let state = folio.state();
        state.text(state.parts()[0].id()).unwrap()
    };
    until("theirs is kept", || aside.exists());
    assert_eq!(line(&aside), "Start\n");
    until("the room goes on", || line(&file) == "Start\nafter\n");
    server.kill();
}

#[test]
fn nothing_is_lost_when_the_server_is_killed() {
    let office = tempfile::tempdir().unwrap();
    let own = tempfile::tempdir().unwrap();
    let mut entries = Entries::new();
    Container::add_document(&mut entries, "Agreement", b"Start\n").unwrap();
    let file = office.path().join("Deal.folio");
    write_file(&file, &Container::to_bytes(&entries).unwrap()).unwrap();
    let (mut server, port) = serve(office.path(), 0);
    let mut sessions: Vec<Session> = ["Ana", "Bea"]
        .iter()
        .map(|name| {
            let link = invite(office.path(), name, port);
            Session::new(link, own.path().join(name), || {}).unwrap()
        })
        .collect();
    wait(&mut sessions, |all| all.iter().all(Session::is_open));
    let mut lines = Vec::new();
    for round in 0..8 {
        for step in 0..12 {
            for (index, session) in sessions.iter_mut().enumerate() {
                let line = format!("{index} wrote {round}.{step}");
                write(session, &line);
                lines.push(line);
                session.poll();
            }
            sleep(Duration::from_millis(round * step % 7));
        }
        server.kill();
        // One of them writes on without it, and one closes the app.
        write(&mut sessions[0], &format!("alone {round}"));
        lines.push(format!("alone {round}"));
        if round % 3 == 2 {
            let bea = sessions.pop().unwrap();
            let link = bea.link().clone();
            drop(bea);
            sessions.push(Session::new(link, own.path().join("Bea"), || {}).unwrap());
        }
        (server, _) = serve(office.path(), port);
        for session in &sessions {
            session.try_now();
        }
        wait(&mut sessions, |all| {
            let is_saved = |one: &Session| one.status() == Status::Saved;
            all.iter().all(is_saved) && text(&all[0]) == text(&all[1])
        });
        let all = text(&sessions[0]);
        for line in &lines {
            assert_eq!(
                all.lines().filter(|one| one == line).count(),
                1,
                "{line}\n{all}"
            );
        }
    }
    let all = text(&sessions[0]);
    drop(sessions);
    // It saves by itself some seconds after the last change.
    let began = Instant::now();
    loop {
        let bytes = std::fs::read(&file).unwrap();
        let folio = Folio::open(&Container::read(&bytes).unwrap()).unwrap();
        let state = folio.state();
        if state.text(state.parts()[0].id()).unwrap() == all {
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "it is not saved");
        sleep(Duration::from_millis(100));
    }
    server.kill();
}

/// Documents follow a sheet a moment after it changed. If the server ends in between, in any way,
/// the next one does it.
#[test]
fn documents_follow_a_sheet_that_was_renamed_just_before_the_end() {
    for is_killed in [true, false] {
        let office = tempfile::tempdir().unwrap();
        let own = tempfile::tempdir().unwrap();
        let mut entries = Entries::new();
        let words = b"| Client {from=Sales} |\n| Ana |\n";
        Container::add_document(&mut entries, "Agreement", words).unwrap();
        let tab = TabFile {
            file: "Model.fsheet".into(),
            name: "Model".into(),
            text: "::: table Sales\nClient\n\n| Ana\n:::\n".into(),
            ..TabFile::default()
        };
        let mut package = Package::beside(&entries, vec![tab]);
        Book::open(&package.tabs).put_in(&mut package).unwrap();
        let entries = package.entries().unwrap();
        let file = office.path().join("Deal.folio");
        write_file(&file, &Container::to_bytes(&entries).unwrap()).unwrap();
        let (mut server, port) = serve(office.path(), 0);
        let link = invite(office.path(), "Ana", port);
        let mut sessions = [Session::new(link, own.path().join("Ana"), || {}).unwrap()];
        wait(&mut sessions, |all| all[0].is_open());
        let rename = |sessions: &mut [Session], new: &str| {
            let rename = |own: &mut folio_room::Replica| {
                let mut book = Book::open(&own.folio().tabs().unwrap());
                let mut beside = Beside::new(&book);
                let id = book.doc().sections().next().unwrap().id;
                book.change("Rename", |book| book.rename_section(id, new))
                    .unwrap();
                assert!(beside.tell(&mut book, own, Role::Edit));
            };
            sessions[0].edit(rename).unwrap();
        };
        // One that is followed already is not followed again.
        rename(&mut sessions, "Costs");
        wait(&mut sessions, |all| text_of(all).contains("from=Costs"));
        rename(&mut sessions, "Rates");
        wait(&mut sessions, |all| all[0].status() == Status::Saved);
        assert!(text(&sessions[0]).contains("from=Costs"), "it was too slow");
        match is_killed {
            true => server.kill(),
            false => server.end(),
        }
        (server, _) = serve(office.path(), port);
        sessions[0].try_now();
        wait(&mut sessions, |all| text_of(all).contains("from=Rates"));
        server.kill();
    }
}

fn text_of(sessions: &[Session]) -> String {
    text(&sessions[0])
}
