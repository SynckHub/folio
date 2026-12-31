//! The connections of the server.

use std::{
    collections::HashMap,
    io,
    pin::pin,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Sender, channel},
    },
    thread,
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{
        Path, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
    routing::get,
};
use folio_room::{Blob, Role, ToRoom, wire};
use futures_util::StreamExt;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, oneshot, watch},
    task::spawn_blocking,
    time::{Instant, MissedTickBehavior, interval, timeout},
};

use crate::{
    host::{Guest, Host, Trouble},
    place,
    room::{self, Connection, Event, Heard, Out, Times},
};

/// Larger ones are read one after the other, whoever they come from.
const LARGE: usize = 64 << 10;
/// The largest file, as in a package.
const LARGEST_FILE: usize = 128 << 20;
/// How many files come at the same time.
const UPLOADS: usize = 8;
/// Messages of one connection that wait for the room.
const WAITING: usize = 64;
/// How often rooms are looked for that a server left behind.
const RECOVER: Duration = Duration::from_secs(60);
/// How long the network can stand still.
const STILL: Duration = Duration::from_secs(30);
/// How long those who are still here are waited for in the end.
const ENDING: Duration = Duration::from_secs(5);
const PING: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct Server(Arc<Rooms>);

struct Rooms {
    host: Arc<dyn Host>,
    times: Times,
    rooms: Mutex<HashMap<String, (u64, Sender<Event>)>>,
    /// For connections and rooms.
    count: AtomicU64,
    is_ending: AtomicBool,
    /// How many connections still say something.
    talks: AtomicU64,
    uploads: Semaphore,
    large: Arc<Semaphore>,
    folios: Arc<room::Large>,
    /// Somebody was sent away since the last room began, and the log says so.
    is_full: AtomicBool,
}

impl Server {
    pub fn new(host: impl Host, times: Times) -> Self {
        Self(Arc::new(Rooms {
            host: Arc::new(host),
            times,
            rooms: Mutex::default(),
            count: AtomicU64::new(0),
            is_ending: AtomicBool::new(false),
            talks: AtomicU64::new(0),
            uploads: Semaphore::new(UPLOADS),
            large: Arc::new(Semaphore::new(2)),
            folios: Arc::default(),
            is_full: AtomicBool::new(false),
        }))
    }

    /// Serves until `stop`, and then writes what is left.
    pub async fn serve(
        self,
        listener: TcpListener,
        stop: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        let routes = Router::new()
            .route("/health", get(|| async { "ok" }))
            .route("/rooms/{room}", get(enter))
            .route("/rooms/{room}/files/{hash}", get(give).put(take))
            .with_state(self.clone());
        let own = self.clone();
        let recovers = tokio::spawn(async move {
            // The lease of a server that was killed can still go on for a while.
            let mut clock = interval(RECOVER);
            clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                clock.tick().await;
                let own = own.clone();
                _ = spawn_blocking(move || own.recover()).await;
            }
        });
        let mut http = http1::Builder::new();
        // Whoever only begins to ask does not stay.
        http.timer(TokioTimer::new()).header_read_timeout(STILL);
        let (stopped, stopping) = watch::channel(false);
        let mut stop = pin!(stop);
        loop {
            let stream = tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => stream,
                    Err(error) => {
                        // Too many are open, or one was gone at once.
                        eprintln!("a connection could not be taken: {error}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                },
                () = &mut stop => break,
            };
            _ = stream.set_nodelay(true);
            let service = TowerToHyperService::new(routes.clone());
            let connection = http.serve_connection(TokioIo::new(stream), service);
            let (own, mut ends) = (self.clone(), stopping.clone());
            tokio::spawn(async move {
                let _talk = own.talk();
                let mut connection = pin!(connection.with_upgrades());
                tokio::select! {
                    _ = &mut connection => return,
                    _ = ends.changed() => {}
                }
                connection.as_mut().graceful_shutdown();
                _ = timeout(ENDING, connection).await;
            });
        }
        drop(listener);
        recovers.abort();
        self.stop();
        _ = stopped.send(true);
        // The rooms write what they have.
        while !self.rooms().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let end = Instant::now() + ENDING;
        while self.0.talks.load(Ordering::Relaxed) > 0 && Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(())
    }

    fn rooms(&self) -> std::sync::MutexGuard<'_, HashMap<String, (u64, Sender<Event>)>> {
        let rooms = self.0.rooms.lock();
        rooms.unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a connection for as long as it is there.
    fn talk(&self) -> Talk {
        self.0.talks.fetch_add(1, Ordering::Relaxed);
        Talk(self.clone())
    }

    fn stop(&self) {
        let rooms = self.rooms();
        self.0.is_ending.store(true, Ordering::Relaxed);
        for (_, events) in rooms.values() {
            _ = events.send(Event::Stop);
        }
    }

    /// Opens the rooms that a server left behind. Nobody comes, so they are saved and closed.
    fn recover(&self) {
        match self.0.host.left_open() {
            Ok(rooms) => rooms.iter().for_each(|room| _ = self.room(room)),
            Err(Trouble::Gone | Trouble::Denied) => {
                eprintln!(
                    "the host does not know this service: is its address right, and the secret?"
                );
            }
            Err(trouble) => eprintln!("rooms that were left open: {trouble:?}"),
        }
    }

    /// The room, which begins if it is not there. There is none if the server ends, or if it has
    /// no place for one more.
    fn room(&self, name: &str) -> Option<Sender<Event>> {
        let mut rooms = self.rooms();
        if self.0.is_ending.load(Ordering::Relaxed) {
            return None;
        }
        if let Some((_, events)) = rooms.get(name) {
            return Some(events.clone());
        }
        if !place::is_there(rooms.len()) {
            if !self.0.is_full.swap(true, Ordering::Relaxed) {
                eprintln!(
                    "there is no place for more than these {} rooms",
                    rooms.len()
                );
            }
            return None;
        }
        self.0.is_full.store(false, Ordering::Relaxed);
        let (own, events) = channel();
        let number = self.0.count.fetch_add(1, Ordering::Relaxed);
        rooms.insert(name.to_owned(), (number, own.clone()));
        let (server, name, sender) = (self.clone(), name.to_owned(), own.clone());
        let work = move || {
            let ends = Ends(server, number);
            let rooms = &ends.0.0;
            let (times, folios) = (rooms.times, &rooms.folios);
            room::run(&rooms.host, &name, times, folios, &events, &sender);
        };
        let builder = thread::Builder::new().name("room".into());
        if let Err(error) = builder.stack_size(room::STACK).spawn(work) {
            eprintln!("a room could not begin: {error}");
            rooms.retain(|_, (of, _)| *of != number);
            return None;
        }
        Some(own)
    }

    async fn admit(&self, room: &str, headers: &HeaderMap) -> Result<Guest, StatusCode> {
        let ticket = headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok());
        let ticket = ticket.and_then(|value| value.strip_prefix("Bearer "));
        let ticket = ticket.ok_or(StatusCode::UNAUTHORIZED)?.to_owned();
        let (host, room) = (self.0.host.clone(), room.to_owned());
        let guest = spawn_blocking(move || host.admit(&room, &ticket)).await;
        guest
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .map_err(|trouble| status(&trouble))
    }
}

struct Talk(Server);

impl Drop for Talk {
    fn drop(&mut self) {
        self.0.0.talks.fetch_sub(1, Ordering::Relaxed);
    }
}

/// However the thread of a room ends, the next who comes begins it again.
struct Ends(Server, u64);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.rooms().retain(|_, (of, _)| *of != self.1);
    }
}

fn status(trouble: &Trouble) -> StatusCode {
    match trouble {
        Trouble::Denied => StatusCode::FORBIDDEN,
        Trouble::Gone => StatusCode::NOT_FOUND,
        Trouble::Lost => StatusCode::CONFLICT,
        Trouble::Later(reason) => {
            eprintln!("{reason}");
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
}

async fn enter(
    State(server): State<Server>,
    Path(room): Path<String>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let guest = match server.admit(&room, &headers).await {
        Ok(guest) => guest,
        Err(status) => return status.into_response(),
    };
    // The app says that it waits, and tries again by itself.
    let Some(events) = server.room(&room) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let pass = guest.pass.clone();
    // What cannot be made smaller has a little more when it was tried.
    let largest = guest.role.largest() + LARGE;
    let mut answer = upgrade
        .max_message_size(largest)
        .max_frame_size(largest)
        .on_upgrade(async move |socket| {
            let _talk = server.talk();
            talk(&server, events, guest, socket).await;
        });
    if let Ok(pass) = pass.parse() {
        answer.headers_mut().insert("x-folio-pass", pass);
    }
    answer
}

/// Carries what an app and its room say to each other, until one of them goes.
async fn talk(server: &Server, events: Sender<Event>, guest: Guest, mut socket: WebSocket) {
    let connection: Connection = server.0.count.fetch_add(1, Ordering::Relaxed);
    let (out, mut messages) = Out::new();
    let largest = guest.role.largest();
    let entered = events.send(Event::Enter {
        connection,
        guest,
        out,
    });
    if entered.is_err() {
        return;
    }
    let permits = Arc::new(Semaphore::new(WAITING));
    let mut ping = interval(PING);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut is_alive = true;
    loop {
        tokio::select! {
            message = messages.next() => match message {
                Some(bytes) => {
                    let size = bytes.len();
                    let message = Message::Binary(Bytes::from_owner(bytes));
                    if !send(&mut socket, message).await {
                        break;
                    }
                    messages.sent(size);
                }
                None => break,
            },
            message = socket.recv() => {
                is_alive = true;
                match message {
                    Some(Ok(Message::Binary(bytes))) => {
                        let permit = permits.clone().acquire_owned().await;
                        let permit = permit.expect("nobody closes it");
                        let Some(message) = read(server, bytes, largest).await else {
                            break;
                        };
                        if events.send(Event::Say(connection, message, Heard(permit))).is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    _ => break,
                }
            }
            _ = ping.tick() => {
                if !is_alive || !send(&mut socket, Message::Ping(Bytes::new())).await {
                    break;
                }
                is_alive = false;
            }
        }
    }
    _ = events.send(Event::Leave(connection));
    _ = send(&mut socket, Message::Close(None)).await;
}

/// Sends something to somebody who takes it.
async fn send(socket: &mut WebSocket, message: Message) -> bool {
    matches!(timeout(STILL, socket.send(message)).await, Ok(Ok(())))
}

async fn read(server: &Server, bytes: Bytes, largest: usize) -> Option<ToRoom> {
    if bytes.len() <= LARGE
        && let Ok(message) = wire::read(&bytes, LARGE)
    {
        return Some(message);
    }
    let turn = server.0.large.clone().acquire_owned().await.ok()?;
    let read = spawn_blocking(move || {
        let message = wire::read(&bytes, largest).ok();
        drop(turn);
        message
    });
    read.await.ok()?
}

async fn give(
    State(server): State<Server>,
    Path((room, hash)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Err(status) = server.admit(&room, &headers).await {
        return status.into_response();
    }
    let (to, bytes) = oneshot::channel();
    if let Some(events) = server.room(&room) {
        _ = events.send(Event::Give(hash, to));
    }
    match bytes.await {
        Ok(Some(bytes)) => Bytes::from_owner(bytes).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn take(
    State(server): State<Server>,
    Path((room, hash)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> StatusCode {
    match server.admit(&room, &headers).await {
        Ok(guest) if guest.role == Role::Edit => {}
        Ok(_) => return StatusCode::FORBIDDEN,
        Err(status) => return status,
    }
    let Ok(_turn) = server.0.uploads.acquire().await else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let bytes = match file(&server, body).await {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let checked = spawn_blocking(move || {
        let bytes: Arc<[u8]> = bytes.into();
        (Blob::of(&bytes).hash == hash).then_some(bytes)
    });
    let Ok(Some(bytes)) = checked.await else {
        return StatusCode::BAD_REQUEST;
    };
    let (done, is_done) = oneshot::channel();
    let Some(events) = server.room(&room) else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    _ = events.send(Event::File(bytes, done));
    match is_done.await {
        Ok(true) => StatusCode::NO_CONTENT,
        Ok(false) => StatusCode::PAYLOAD_TOO_LARGE,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

/// Takes a file while it comes and the server goes on.
async fn file(server: &Server, body: Body) -> Result<Vec<u8>, StatusCode> {
    let mut bytes = Vec::new();
    let mut parts = body.into_data_stream();
    let mut seconds = interval(Duration::from_secs(1));
    let mut last = Instant::now();
    loop {
        let part = tokio::select! {
            part = parts.next() => part,
            _ = seconds.tick() => {
                if last.elapsed() > STILL || server.0.is_ending.load(Ordering::Relaxed) {
                    return Err(StatusCode::REQUEST_TIMEOUT);
                }
                continue;
            }
        };
        last = Instant::now();
        match part {
            None => return Ok(bytes),
            Some(Err(_)) => return Err(StatusCode::REQUEST_TIMEOUT),
            Some(Ok(part)) if bytes.len() + part.len() > LARGEST_FILE => {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
            Some(Ok(part)) => bytes.extend_from_slice(&part),
        }
    }
}
