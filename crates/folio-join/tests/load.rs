//! Many people at work at the same time, and how long until the others have what they write.
//! `cargo test --release -p folio-join --test load -- --ignored --nocapture`

use std::time::{Duration, Instant};

use folio_join::{Link, News, Session};
use folio_package::{Container, Entries, write_file};
use folio_room::{Role, TextChange};
use folio_server::{Folder, Server, Times};
use tokio::{net::TcpListener, runtime::Runtime, sync::oneshot};

const ROOMS: usize = 25;
const PEOPLE: usize = 8;
const WRITE: Duration = Duration::from_secs(20);
/// Each writes about four letters in a second.
const PAUSE: Duration = Duration::from_millis(250);
const PATIENCE: Duration = Duration::from_secs(30);

struct Seat {
    session: Session,
    next: Instant,
    written: usize,
    heard: usize,
}

#[test]
#[ignore = "measures"]
fn many_rooms_with_many_people() {
    let folder = tempfile::tempdir().unwrap();
    let apps = tempfile::tempdir().unwrap();
    let line = "The seller delivers the goods to the buyer at the agreed place and time.\n";
    let text = format!("# Agreement\n{}", line.repeat(1400));
    for room in 0..ROOMS {
        let mut entries = Entries::new();
        Container::add_document(&mut entries, "Agreement", text.as_bytes()).unwrap();
        let bytes = Container::to_bytes(&entries).unwrap();
        write_file(&folder.path().join(format!("{room}.folio")), &bytes).unwrap();
    }
    let runtime = Runtime::new().unwrap();
    let server = Server::new(Folder::open(folder.path()).unwrap(), Times::default());
    let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel::<()>();
    let served = runtime.spawn(server.serve(listener, async move { _ = stopped.await }));
    let mut tickets: Vec<Vec<String>> = (0..ROOMS)
        .map(|room| {
            let invite = |at| {
                let (name, person) = (format!("{room}.folio"), format!("Person {at}"));
                Folder::invite(folder.path(), &name, &person, Role::Edit).unwrap()
            };
            (0..PEOPLE).map(invite).collect()
        })
        .collect();
    let began = Instant::now();
    let rooms: Vec<_> = (0..ROOMS)
        .map(|room| {
            let (address, tickets) = (address.clone(), std::mem::take(&mut tickets[room]));
            let apps = apps.path().to_owned();
            std::thread::spawn(move || {
                let name = format!("{room}.folio");
                let mut seats: Vec<_> = tickets
                    .into_iter()
                    .enumerate()
                    .map(|(at, ticket)| {
                        let link = Link {
                            server: address.parse().unwrap(),
                            room: name.clone(),
                            ticket,
                            place: None,
                            sealed: false,
                        };
                        let own = apps.join(format!("{room}-{at}"));
                        Seat {
                            session: Session::new(link, own, || {}).unwrap(),
                            next: Instant::now(),
                            written: 0,
                            heard: 0,
                        }
                    })
                    .collect();
                while !seats.iter_mut().all(|seat| {
                    seat.session.poll();
                    seat.session.is_open()
                }) {
                    assert!(began.elapsed() < Duration::from_secs(60), "all come in");
                    std::thread::sleep(Duration::from_millis(5));
                }
                let entered = began.elapsed();
                let id = seats[0].session.state().unwrap().parts()[0].id().to_owned();
                let (start, mut times) = (Instant::now(), Vec::new());
                for (at, seat) in seats.iter_mut().enumerate() {
                    seat.next = start + PAUSE * at as u32 / PEOPLE as u32;
                }
                let written = |seats: &[Seat]| seats.iter().map(|seat| seat.written).sum::<usize>();
                // Until each heard what all the others wrote.
                while start.elapsed() < WRITE
                    || start.elapsed() < WRITE + PATIENCE
                        && seats
                            .iter()
                            .any(|seat| seat.heard < written(&seats) - seat.written)
                {
                    for (at, seat) in seats.iter_mut().enumerate() {
                        for news in seat.session.poll() {
                            let News::Changed(change) = news else {
                                continue;
                            };
                            for one in change.texts.values() {
                                let TextChange::Edit(edits) = one else {
                                    continue;
                                };
                                let words = edits.iter().flat_map(|(_, new)| new.split('<'));
                                for said in words.filter_map(|word| word.split_once('>')) {
                                    let said = Duration::from_micros(said.0.parse().unwrap());
                                    times.push(began.elapsed() - said);
                                    seat.heard += 1;
                                }
                            }
                        }
                        if start.elapsed() < WRITE && Instant::now() >= seat.next {
                            seat.next += PAUSE;
                            seat.written += 1;
                            let place = 100 + at * 73 * 100;
                            let mark = format!("<{}>", began.elapsed().as_micros());
                            seat.session
                                .edit(|own| own.edit_text(&id, &[(place..place, mark)]));
                        }
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                let caught_up = start.elapsed().saturating_sub(WRITE);
                let written = written(&seats);
                let heard: Vec<_> = seats.iter().map(|seat| seat.heard + seat.written).collect();
                assert!(
                    heard.iter().all(|heard| *heard == written),
                    "of {written} each heard {heard:?} after {caught_up:?} more",
                );
                let texts: Vec<_> = seats
                    .iter()
                    .map(|seat| seat.session.state().unwrap().text(&id).unwrap())
                    .collect();
                assert!(
                    texts.iter().all(|text| *text == texts[0]),
                    "all have the same"
                );
                assert_eq!(texts[0].matches('<').count(), written, "nothing is lost");
                (entered, written, times)
            })
        })
        .collect();
    let (mut entered, mut written, mut times) = (Duration::ZERO, 0, Vec::new());
    for room in rooms {
        let (at, count, new) = room.join().unwrap();
        entered = entered.max(at);
        written += count;
        times.extend(new);
    }
    times.sort();
    let part = |part: usize| times[(times.len() - 1) * part / 1000];
    println!(
        "{} people in {ROOMS} rooms, all in after {entered:?}",
        ROOMS * PEOPLE
    );
    println!("{written} changes, heard {} times", times.len());
    println!(
        "half within {:?}, 95% {:?}, 99% {:?}, the last {:?}",
        part(500),
        part(950),
        part(990),
        part(1000)
    );
    let ended = Instant::now();
    _ = stop.send(());
    runtime.block_on(served).unwrap().unwrap();
    println!("saved and ended in {:?}", ended.elapsed());
}
