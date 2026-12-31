//! The connection to a room, on a thread of its own. It comes back by itself.

use std::{
    cell::Cell,
    io,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use folio_room::{Blob, Closed, Seat, ToApp, ToRoom, wire};
use futures_util::{SinkExt, StreamExt};
use tokio::{
    net::TcpStream,
    runtime::Builder,
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::spawn_blocking,
    time::{Instant, interval, sleep, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{
        Error, Message, client::IntoClientRequest, http::header::AUTHORIZATION,
        protocol::WebSocketConfig,
    },
};
use ureq::Agent;
use url::Url;

use crate::{Link, sealed::Sealed};

/// The largest message, as it is read: a whole folio without its pictures.
const LARGEST: usize = 512 << 20;
/// The server says something at least this often, if only that it is there.
pub(crate) const SILENCE: Duration = Duration::from_secs(50);
const FIRST_PAUSE: Duration = Duration::from_millis(250);
const LONGEST_PAUSE: Duration = Duration::from_secs(30);

/// What comes from the connection.
pub(crate) enum Heard {
    /// The connection with this number is there. The room waits for a hello.
    Connected(u64),
    Message(Box<ToApp>),
    /// It is not there, and is tried again by itself. It is `Busy` if the server answers, but
    /// cannot open the folio now.
    Broken,
    Busy,
    Locked,
    /// What lets this person in from now on.
    Pass(String),
    /// Trying again does not help.
    Refused(Closed),
    /// A file of the folio came.
    File(Arc<[u8]>),
    /// The room has a file, or does not take it.
    Sent(String, bool),
    /// What was sent has to be sent once more, as it is now.
    Again,
}

pub(crate) enum Order {
    /// For this connection, and not for one after it.
    Say(u64, Vec<u8>),
    /// Asks for a file, or gives one.
    Give(Blob),
    Take(String, Arc<[u8]>),
    /// Tries to connect now, and does not wait.
    Now,
    /// The app is about to end. What only it can do is done now.
    Leave,
}

/// Whether the thread has something to do that nobody else would. It goes on with it when the
/// folio is closed, but the app must not end.
#[derive(Clone, Default)]
pub struct Holds(Arc<AtomicBool>);

impl Holds {
    pub fn is_over(&self) -> bool {
        !self.0.load(Ordering::Acquire)
    }

    pub(crate) fn set(&self, holds: bool) {
        self.0.store(holds, Ordering::Release);
    }
}

pub(crate) struct Connection {
    orders: UnboundedSender<Order>,
    current: Cell<u64>,
    pub holds: Holds,
    pub heard: mpsc::Receiver<Heard>,
}

/// Where the thread says what it hears.
#[derive(Clone)]
pub(crate) struct Tell {
    pub holds: Holds,
    heard: mpsc::Sender<Heard>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Tell {
    /// Whether anybody listens.
    pub fn tell(&self, heard: Heard) -> bool {
        let is_told = self.heard.send(heard).is_ok();
        (self.wake)();
        is_told
    }
}

pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

impl Connection {
    /// `wake` is called on another thread each time something comes.
    pub fn new(link: Link, pass: String, wake: Arc<dyn Fn() + Send + Sync>) -> io::Result<Self> {
        let (orders, given) = unbounded_channel();
        let (heard, hears) = mpsc::channel();
        let holds = Holds::default();
        let tell = Tell {
            heard,
            wake,
            holds: holds.clone(),
        };
        let runtime = Builder::new_current_thread().enable_all().build()?;
        thread::Builder::new()
            .name("room".into())
            .spawn(move || runtime.block_on(run(link, pass, given, tell)))?;
        Ok(Self {
            orders,
            current: Cell::new(0),
            holds,
            heard: hears,
        })
    }

    /// Says something, if the connection is still there.
    pub fn say(&self, message: &ToRoom) {
        self.say_within(message, usize::MAX);
    }

    /// Whether it has at most `limit` bytes, and so was said.
    pub fn say_within(&self, message: &ToRoom, limit: usize) -> bool {
        let Some(bytes) = wire::write_within(message, limit) else {
            return false;
        };
        _ = self.orders.send(Order::Say(self.current.get(), bytes));
        true
    }

    /// Says hello to the room on a new connection. All that is said after it is for that one.
    pub fn hello(&self, connection: u64, seat: Option<Seat>) {
        self.current.set(connection);
        let protocol = wire::PROTOCOL;
        self.say(&ToRoom::Enter { protocol, seat });
    }

    pub fn ask_for(&self, blob: Blob) {
        _ = self.orders.send(Order::Give(blob));
    }

    pub fn give(&self, hash: String, bytes: Arc<[u8]>) {
        _ = self.orders.send(Order::Take(hash, bytes));
    }

    pub fn leave(&self) {
        _ = self.orders.send(Order::Leave);
    }

    pub fn try_now(&self) {
        _ = self.orders.send(Order::Now);
    }
}

/// Goes on until nobody holds the other end.
async fn run(link: Link, mut pass: String, mut orders: UnboundedReceiver<Order>, tell: Tell) {
    let mut pause = FIRST_PAUSE;
    let mut count = 0;
    let agent: Agent = Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .build()
        .into();
    let mut sealed = link
        .sealed
        .then(|| Sealed::new(agent.clone(), link.clone(), tell.clone()));
    loop {
        let mut why = Heard::Broken;
        let began = Instant::now();
        let talked = match &mut sealed {
            Some(sealed) => {
                let talked = sealed.talk(&mut pass, &mut count, &mut orders).await;
                tell.holds.set(false);
                talked
            }
            None => talk_to_room(&link, &agent, &mut pass, &mut count, &mut orders, &tell).await,
        };
        if talked.is_ok() && began.elapsed() > LONGEST_PAUSE {
            pause = FIRST_PAUSE;
        }
        match talked {
            Ok(Talked::Broken) => {}
            Ok(Talked::Again) => {
                sleep(FIRST_PAUSE).await;
                continue;
            }
            Ok(Talked::Over) => return,
            Err(Refused::Closed(closed)) => {
                tell.tell(Heard::Refused(closed));
                return;
            }
            Err(Refused::Busy) => why = Heard::Busy,
            Err(Refused::Locked) => why = Heard::Locked,
            Err(Refused::Broken) => {}
        }
        if !tell.tell(why) {
            return;
        }
        // Not everybody at the same moment.
        let wait = pause.mul_f64(0.5 + f64::from(std::process::id() % 100) / 100.0);
        pause = (pause * 2).min(LONGEST_PAUSE);
        let failed = Instant::now();
        let waited = sleep(wait);
        tokio::pin!(waited);
        loop {
            tokio::select! {
                () = &mut waited => break,
                order = orders.recv() => match order {
                    None => return,
                    // Somebody is there and wants it, so not after the long pause. The pause
                    // between two tries stays, for they may ask with every letter.
                    Some(Order::Now) => {
                        let soon = failed + Duration::from_secs(1);
                        if soon < waited.deadline() {
                            waited.as_mut().reset(soon);
                        }
                    }
                    // Nobody is there to hear it. It is said again after the hello.
                    Some(_) => {}
                },
            }
        }
    }
}

/// A room whose server can read the folio.
async fn talk_to_room(
    link: &Link,
    agent: &Agent,
    pass: &mut String,
    count: &mut u64,
    orders: &mut UnboundedReceiver<Order>,
    tell: &Tell,
) -> Result<Talked, Refused> {
    let (mut socket, own) = connect(link.address(&[]), pass, LARGEST).await?;
    if let Some(own) = own.filter(|own| own != pass) {
        pass.clone_from(&own);
        tell.tell(Heard::Pass(own));
    }
    *count += 1;
    if !tell.tell(Heard::Connected(*count)) {
        return Ok(Talked::Over);
    }
    let files = Files {
        is_there: Arc::new(()),
        agent: agent.clone(),
        link: link.clone(),
        pass: pass.clone(),
        tell: tell.clone(),
    };
    let talked = talk(&mut socket, *count, orders, &files).await;
    if matches!(talked, Talked::Over) {
        _ = timeout(Duration::from_secs(2), socket.close(None)).await;
    }
    Ok(talked)
}

/// Why there is no connection.
pub(crate) enum Refused {
    Broken,
    Busy,
    /// Somebody has the file for themselves.
    Locked,
    Closed(Closed),
}

/// `largest` is the largest message that comes.
pub(crate) async fn connect(
    mut address: Url,
    pass: &str,
    largest: usize,
) -> Result<(Socket, Option<String>), Refused> {
    let broken = || Refused::Broken;
    let scheme = if address.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    address.set_scheme(scheme).map_err(|()| broken())?;
    let mut request = address
        .as_str()
        .into_client_request()
        .map_err(|_| broken())?;
    let bearer = format!("Bearer {pass}").parse().map_err(|_| broken())?;
    request.headers_mut().insert(AUTHORIZATION, bearer);
    let config = WebSocketConfig::default()
        .max_message_size(Some(largest))
        .max_frame_size(Some(largest));
    let connected = connect_async_with_config(request, Some(config), true);
    match timeout(Duration::from_secs(20), connected).await {
        Ok(Ok((socket, answer))) => {
            let own = answer.headers().get("x-folio-pass");
            let own = own.and_then(|own| own.to_str().ok()).map(str::to_owned);
            Ok((socket, own))
        }
        Ok(Err(Error::Http(answer))) => Err(match answer.status().as_u16() {
            401 | 403 => Refused::Closed(Closed::NotAllowed),
            404 | 410 => Refused::Closed(Closed::Gone),
            503 => Refused::Busy,
            _ => Refused::Broken,
        }),
        _ => Err(Refused::Broken),
    }
}

pub(crate) enum Talked {
    Broken,
    /// It begins again at once, and the session need not know.
    Again,
    Over,
}

async fn talk(
    socket: &mut Socket,
    count: u64,
    orders: &mut UnboundedReceiver<Order>,
    files: &Files,
) -> Talked {
    let mut last = Instant::now();
    let mut clock = interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            order = orders.recv() => match order {
                None => return Talked::Over,
                Some(Order::Say(of, bytes)) => {
                    if of == count && socket.send(Message::Binary(bytes.into())).await.is_err() {
                        return Talked::Broken;
                    }
                }
                Some(Order::Give(blob)) => files.get(blob),
                Some(Order::Take(hash, bytes)) => files.put(hash, bytes),
                Some(Order::Now | Order::Leave) => {}
            },
            message = socket.next() => {
                last = Instant::now();
                match message {
                    Some(Ok(Message::Binary(bytes))) => {
                        let Ok(message) = wire::read::<ToApp>(&bytes, LARGEST) else {
                            return Talked::Broken;
                        };
                        if !files.tell.tell(Heard::Message(Box::new(message))) {
                            return Talked::Over;
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                    _ => return Talked::Broken,
                }
            }
            _ = clock.tick() => {
                if last.elapsed() > SILENCE {
                    return Talked::Broken;
                }
            }
        }
    }
}

/// Files go beside the socket, so that a large one stops nothing. They are tried until the
/// connection breaks, and then again with the next one.
struct Files {
    is_there: Arc<()>,
    agent: Agent,
    link: Link,
    pass: String,
    tell: Tell,
}

/// How long a file can take, also on a slow line.
pub(crate) fn time_for(size: u64) -> Duration {
    Duration::from_secs(120 + size / 20_000)
}

/// Goes on for as long as the connection is there.
pub(crate) struct Tries {
    is_there: Weak<()>,
    pause: Duration,
}

impl Tries {
    pub fn new(is_there: &Arc<()>) -> Self {
        Self {
            is_there: Arc::downgrade(is_there),
            pause: Duration::ZERO,
        }
    }
}

impl Iterator for Tries {
    type Item = ();

    fn next(&mut self) -> Option<()> {
        thread::sleep(self.pause);
        self.pause = (self.pause * 2).clamp(Duration::from_secs(1), LONGEST_PAUSE);
        self.is_there.upgrade().map(drop)
    }
}

impl Files {
    fn at(&self, hash: &str) -> (Agent, String, String, Tell) {
        (
            self.agent.clone(),
            self.link.address(&["files", hash]).into(),
            format!("Bearer {}", self.pass),
            self.tell.clone(),
        )
    }

    fn get(&self, blob: Blob) {
        let (agent, address, bearer, tell) = self.at(&blob.hash);
        let tries = Tries::new(&self.is_there);
        spawn_blocking(move || {
            for () in tries {
                let get = agent.get(&address).header(AUTHORIZATION, &bearer);
                let get = get.config().timeout_global(Some(time_for(blob.size)));
                let answer = get.build().call();
                let bytes = answer.and_then(|mut answer| {
                    let body = answer.body_mut().with_config();
                    body.limit(blob.size + 1).read_to_vec()
                });
                if let Ok(bytes) = bytes
                    && Blob::of(&bytes) == blob
                {
                    tell.tell(Heard::File(bytes.into()));
                    return;
                }
            }
        });
    }

    fn put(&self, hash: String, bytes: Arc<[u8]>) {
        let (agent, address, bearer, tell) = self.at(&hash);
        let tries = Tries::new(&self.is_there);
        spawn_blocking(move || {
            for () in tries {
                let put = agent.put(&address).header(AUTHORIZATION, &bearer);
                let time = time_for(bytes.len() as u64);
                let put = put.config().timeout_global(Some(time)).build();
                let is_taken = match put.send(&*bytes) {
                    Ok(_) => true,
                    // The room will never take it. Anything else can pass.
                    Err(ureq::Error::StatusCode(400 | 413)) => false,
                    Err(_) => continue,
                };
                tell.tell(Heard::Sent(hash, is_taken));
                return;
            }
        });
    }
}
