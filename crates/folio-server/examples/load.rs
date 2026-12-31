//! How much one service can hold. Starts `folio-server` as SynckHub would, with a host that keeps
//! everything in memory and takes some time for each answer, and lets people work in many folios
//! at once, with the sessions of the app.
//!
//! ```text
//! cargo build --release -p folio-server --bins --examples
//! target/release/examples/load Alder.folio --rooms 500 --people 1 --typing 20 --seconds 70
//! ```

use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path as Name, State},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use clap::Parser;
use folio_join::{Link, Session, Status};
use folio_package::PartKind;
use serde_json::{Value, json};

#[derive(Parser, Clone)]
struct Args {
    folio: PathBuf,
    #[arg(long, default_value_t = 100)]
    rooms: usize,
    /// In each room. The first one types and the others see it.
    #[arg(long, default_value_t = 1)]
    people: usize,
    /// In how many of a hundred rooms somebody types, a letter every 200 ms.
    #[arg(long, default_value_t = 20)]
    typing: usize,
    #[arg(long, default_value_t = 70)]
    seconds: u64,
    /// How long the host takes to answer, in milliseconds.
    #[arg(long, default_value_t = 5)]
    host: u64,
}

const KEY: Duration = Duration::from_millis(200);
const WORKERS: usize = 6;
const PATIENCE: Duration = Duration::from_secs(20);
static SERVER: AtomicU32 = AtomicU32::new(0);

struct Host {
    package: String,
    delay: Duration,
    saves: AtomicU64,
    came: AtomicU64,
}

async fn answer(
    State(host): State<Arc<Host>>,
    Name(what): Name<String>,
    Json(asked): Json<Value>,
) -> Json<Value> {
    tokio::time::sleep(host.delay).await;
    if let Some(data) = asked["data"].as_str() {
        host.came.fetch_add(data.len() as u64, Ordering::Relaxed);
    }
    Json(match what.as_str() {
        "admit" => {
            let ticket = &asked["ticket"];
            json!({"account": ticket, "name": ticket, "role": "edit", "pass": ticket})
        }
        "open" => json!({"lease": "one", "title": asked["room"], "package": host.package}),
        "renew" => {
            let all = asked["accounts"].as_array().map_or(0, Vec::len);
            json!({"roles": vec!["edit"; all]})
        }
        "left_open" => json!({"rooms": []}),
        "save" => {
            host.saves.fetch_add(1, Ordering::Relaxed);
            json!({})
        }
        _ => json!({}),
    })
}

/// It does not outlive this program.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        _ = self.0.kill();
        _ = self.0.wait();
    }
}

fn start(host: Arc<Host>) -> (Running, u16) {
    let (port, is_there) = mpsc::channel();
    thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            port.send(listener.local_addr().unwrap().port()).unwrap();
            let routes = Router::new()
                .route("/{what}", post(answer))
                .layer(DefaultBodyLimit::disable())
                .with_state(host);
            axum::serve(listener, routes).await.unwrap();
        });
    });
    let host = is_there.recv().unwrap();
    let own = std::env::current_exe().unwrap();
    let program = own.parent().unwrap().parent().unwrap().join("folio-server");
    let mut server = Command::new(program)
        .args(["host", &format!("http://127.0.0.1:{host}")])
        .args(["--listen", "127.0.0.1:0"])
        .env("FOLIO_SERVER_SECRET", "load")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut out = BufReader::new(server.stdout.take().unwrap());
    out.read_line(&mut line).unwrap();
    let port = line.trim().rsplit(':').next().unwrap().parse().unwrap();
    (Running(server), port)
}

fn ask(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// The seconds of a processor that the server has used.
fn used(pid: &str) -> f64 {
    let time = ask("ps", &["-o", "cputime=", "-p", pid]);
    let (days, time) = time.split_once('-').unwrap_or(("0", &time));
    let time = time.split(':').fold(0.0, |all, part| {
        all * 60.0 + part.trim().parse::<f64>().unwrap_or(0.0)
    });
    days.parse::<f64>().unwrap_or(0.0) * 86400.0 + time
}

fn resident(pid: &str) -> f64 {
    let resident = ask("ps", &["-o", "rss=", "-p", pid]);
    resident.parse::<f64>().unwrap_or(0.0) / 1024.0
}

fn memory(pid: &str) -> String {
    let resident = resident(pid);
    // macOS compresses what nobody uses, and `ps` does not count that.
    let all = if cfg!(target_os = "macos") {
        let all = ask("footprint", &["-p", pid]);
        let line = all.lines().find(|line| line.contains("Footprint:"));
        let words = line.and_then(|line| line.split("Footprint:").nth(1));
        let words = words.map(|words| words.split_whitespace().take(2).collect::<Vec<_>>());
        words.map_or(String::new(), |words| {
            format!(" ({} in all)", words.join(" "))
        })
    } else {
        String::new()
    };
    format!("{resident:.0} MB{all}")
}

fn threads(pid: &str) -> usize {
    match cfg!(target_os = "macos") {
        true => ask("ps", &["-M", "-p", pid]).lines().count() - 1,
        false => ask("ps", &["-o", "nlwp=", "-p", pid]).parse().unwrap_or(0),
    }
}

struct Member {
    session: Session,
    room: usize,
    is_first: bool,
}

#[derive(Default)]
struct Seen {
    /// How many came in, and how many were told that there is no place.
    open: usize,
    busy: usize,
    /// From a letter until the room has kept it, and until others have it.
    kept: Vec<f64>,
    shown: Vec<f64>,
    letters: usize,
    /// How late letters were typed, as this program had too much to do.
    late: f64,
}

/// Opens the rooms from `first` on, one in `WORKERS`, and works in them.
fn work(
    args: &Args,
    first: usize,
    port: u16,
    own: &Path,
    all: &Barrier,
    ends: &AtomicBool,
) -> Seen {
    let mut members = Vec::new();
    for room in (first..args.rooms).step_by(WORKERS) {
        for person in 0..args.people {
            let link = format!(
                "folio://join?server=http%3A%2F%2F127.0.0.1%3A{port}&room=r{room}&ticket=p{person}"
            );
            let folder = own.join(format!("{room}-{person}"));
            let session = Session::new(Link::parse(&link).unwrap(), folder, || {}).unwrap();
            members.push(Member {
                session,
                room,
                is_first: person == 0,
            });
        }
    }
    // Who finds no place waits, and the others go on.
    let began = Instant::now();
    let is_in = |one: &Member| one.session.is_open();
    while !members.iter().all(is_in) && began.elapsed() < PATIENCE {
        for one in &mut members {
            one.session.poll();
        }
        thread::sleep(Duration::from_millis(5));
    }
    let busy = members.iter();
    let busy = busy.filter(|one| one.session.status() == Status::Busy);
    let mut seen = Seen {
        open: members.iter().filter(|one| is_in(one)).count(),
        busy: busy.count(),
        ..Seen::default()
    };
    all.wait(); // All are open.
    let idle = || all.wait();
    idle(); // Nobody did anything for a while.
    let types = |one: &Member| one.is_first && is_in(one) && (one.room * 37) % 100 < args.typing;
    let began = Instant::now();
    // The part, where the next letter goes, when, and when the one that is not kept was typed.
    let mut hands: Vec<_> = members
        .iter()
        .map(|one| {
            types(one).then(|| {
                let state = one.session.state().unwrap();
                let parts = state.parts();
                let mut documents = parts
                    .iter()
                    .filter(|part| part.kind() == PartKind::Document);
                let id = documents.next().expect("a document").id().to_owned();
                let at = state.text(&id).unwrap().len();
                let offset = KEY * (one.room as u32 % 97) / 97;
                (id, at, began + offset, None::<Instant>)
            })
        })
        .collect();
    let mut typed: Vec<Option<Instant>> = vec![None; args.rooms];
    while !ends.load(Ordering::Relaxed) {
        for (one, hand) in members.iter_mut().zip(&mut hands) {
            if let Some((id, at, due, waits)) = hand
                && *due <= Instant::now()
            {
                seen.late = seen.late.max(due.elapsed().as_secs_f64() * 1000.0);
                let edit = [(*at..*at, "a".to_owned())];
                one.session.edit(|own| own.edit_text(id, &edit)).unwrap();
                *at += 1;
                *due += KEY;
                seen.letters += 1;
                waits.get_or_insert_with(Instant::now);
                typed[one.room].get_or_insert_with(Instant::now);
            }
            let news = one.session.poll();
            if let Some((.., waits)) = hand
                && one.session.status() == Status::Saved
                && let Some(since) = waits.take()
            {
                seen.kept.push(since.elapsed().as_secs_f64() * 1000.0);
            }
            if !one.is_first
                && !news.is_empty()
                && let Some(since) = typed[one.room].take()
            {
                seen.shown.push(since.elapsed().as_secs_f64() * 1000.0);
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    all.wait(); // Nobody types any more.
    all.wait(); // The server ended.
    // What a session writes when it goes does not matter here.
    std::mem::forget(members);
    seen
}

fn spread(what: &str, mut times: Vec<f64>) {
    if times.is_empty() {
        return;
    }
    times.sort_by(f64::total_cmp);
    let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
    println!(
        "{what}: half within {:.0} ms, 95% within {:.0} ms, 99% within {:.0} ms, the last {:.0} ms",
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0)
    );
}

fn main() {
    let args = Args::parse();
    // The others would wait for one that is gone.
    let told = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |what| {
        told(what);
        let server = SERVER.load(Ordering::Relaxed).to_string();
        _ = Command::new("kill").arg(server).status();
        std::process::exit(1);
    }));
    let package = std::fs::read(&args.folio).unwrap();
    println!(
        "{} rooms of {} KB, {} in each, typing in {}%",
        args.rooms,
        package.len() / 1024,
        args.people,
        args.typing
    );
    let host = Arc::new(Host {
        package: STANDARD.encode(package),
        delay: Duration::from_millis(args.host),
        saves: AtomicU64::new(0),
        came: AtomicU64::new(0),
    });
    let (mut server, port) = start(host.clone());
    SERVER.store(server.0.id(), Ordering::Relaxed);
    let pid = server.0.id().to_string();
    let own = tempfile::tempdir().unwrap();
    println!("empty: {}, {} threads", memory(&pid), threads(&pid));
    let all = Barrier::new(WORKERS + 1);
    let ends = AtomicBool::new(false);
    let began = Instant::now();
    let seen: Vec<Seen> = thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|first| {
                let (args, own, all, ends) = (&args, own.path(), &all, &ends);
                scope.spawn(move || work(args, first, port, own, all, ends))
            })
            .collect();
        all.wait();
        println!(
            "opened in {:.1} s, {:.1} s of a processor",
            began.elapsed().as_secs_f64(),
            used(&pid)
        );
        thread::sleep(Duration::from_secs(5));
        let (from, before) = (Instant::now(), used(&pid));
        thread::sleep(Duration::from_secs(10));
        let share = (used(&pid) - before) / from.elapsed().as_secs_f64();
        println!(
            "nobody types: {}, {} threads, {:.2} processors",
            memory(&pid),
            threads(&pid),
            share
        );
        let (from, before) = (Instant::now(), used(&pid));
        let (saves, came) = (
            host.saves.load(Ordering::Relaxed),
            host.came.load(Ordering::Relaxed),
        );
        all.wait();
        let mut most = 0.0;
        while from.elapsed() < Duration::from_secs(args.seconds) {
            most = resident(&pid).max(most);
            thread::sleep(Duration::from_millis(200));
        }
        let took = from.elapsed().as_secs_f64();
        println!(
            "typing: {}, at most {most:.0} MB, {} threads, {:.2} processors, {} saves, {:.1} MB/s to the host",
            memory(&pid),
            threads(&pid),
            (used(&pid) - before) / took,
            host.saves.load(Ordering::Relaxed) - saves,
            (host.came.load(Ordering::Relaxed) - came) as f64 / took / 1e6
        );
        ends.store(true, Ordering::Relaxed);
        all.wait();
        let from = Instant::now();
        ask("kill", &["-TERM", &pid]);
        server.0.wait().unwrap();
        println!("ended in {:.1} s", from.elapsed().as_secs_f64());
        all.wait();
        let done = workers.into_iter().map(|worker| worker.join().unwrap());
        done.collect()
    });
    let (open, busy) = seen.iter().fold((0, 0), |(open, busy), one| {
        (open + one.open, busy + one.busy)
    });
    println!("{open} came in, and {busy} were told that the server is busy");
    let letters: usize = seen.iter().map(|one| one.letters).sum();
    let late = seen.iter().fold(0.0, |all: f64, one| all.max(one.late));
    let (mut kept, mut shown) = (Vec::new(), Vec::new());
    for one in seen {
        kept.extend(one.kept);
        shown.extend(one.shown);
    }
    println!("{letters} letters, typed at most {late:.0} ms late");
    spread("kept", kept);
    spread("seen by others", shown);
}
