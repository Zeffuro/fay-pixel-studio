use std::{
    io::{ErrorKind, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::{
        Arc, LazyLock, Mutex,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig};
use ureq::http::Response;

use crate::{Event, Kind, event::History, providers};

mod tipeee;
pub(crate) use tipeee::TipeeeServer;

#[derive(Clone)]
pub enum Config {
    Streamlabs {
        token: String,
    },
    YouTube {
        video: String,
        key: String,
    },
    Chat {
        channel: String,
    },
    Twitch {
        client: String,
        token: String,
    },
    Tipeee {
        key: String,
    },
    StreamElements {
        room: String,
        token: String,
        token_type: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Authorizing,
    Expired,
    Connecting,
    Connected,
    PollingOnly,
    ActivitiesOnly,
    ChatOnly,
    TipsOnly,
    ChatAndTips,
    Retrying,
    Rejected,
    Disconnected,
}

pub struct Feed {
    stats: crate::stats::Poll,
    room: Arc<Mutex<String>>,
    storage: Arc<Mutex<Option<bool>>>,
    identity: Arc<Mutex<String>>,
    primary: Connection,
    live: Option<Connection>,
    events: Receiver<Event>,
    chat: Receiver<Event>,
}

struct Connection {
    status: Arc<Mutex<Status>>,
    _lifetime: mpsc::Sender<()>,
}

pub(crate) struct Worker {
    pub(crate) stats: crate::stats::Poll,
    pub(crate) room: Arc<Mutex<String>>,
    pub(crate) storage: Arc<Mutex<Option<bool>>>,
    pub(crate) identity: Arc<Mutex<String>>,
    pub(crate) oauth: Option<crate::oauth::Grant>,
    status: Arc<Mutex<Status>>,
    events: SyncSender<Event>,
    chat: SyncSender<Event>,
    stop: Receiver<()>,
    history: History,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    Retry,
    Backoff(u64),
    Rejected,
    Stopped,
}

pub(crate) type Result<T> = std::result::Result<T, Failure>;

impl Config {
    pub fn public_chat(channel: &str) -> Option<Self> {
        let mut config = Self::Chat {
            channel: channel.to_owned(),
        };
        crate::providers::prepare(&mut config).then_some(config)
    }
}

impl Feed {
    pub fn start(config: Config) -> Self {
        let (mut feed, worker) = Self::pair();
        let live = matches!(config, Config::Tipeee { .. }).then(|| feed.add_live(&worker));
        if thread::Builder::new()
            .name("stream".into())
            .spawn(move || worker.run(config, live))
            .is_err()
        {
            *feed.primary.status.lock().unwrap() = Status::Disconnected;
            if let Some(live) = &feed.live {
                *live.status.lock().unwrap() = Status::Disconnected;
            }
        }
        feed
    }

    fn add_live(&mut self, poll: &Worker) -> Worker {
        let (live, worker) = Self::worker(poll.events.clone(), poll.chat.clone());
        self.live = Some(live);
        worker
    }

    pub(crate) fn pair() -> (Self, Worker) {
        let (tx, events) = mpsc::sync_channel(128);
        let (chat_tx, chat) = mpsc::sync_channel(128);
        let (primary, worker) = Self::worker(tx, chat_tx);
        let feed = Self {
            stats: worker.stats.clone(),
            storage: worker.storage.clone(),
            identity: worker.identity.clone(),
            room: worker.room.clone(),
            primary,
            live: None,
            events,
            chat,
        };
        (feed, worker)
    }

    fn worker(events: SyncSender<Event>, chat: SyncSender<Event>) -> (Connection, Worker) {
        let status = Arc::new(Mutex::new(Status::Connecting));
        let (lifetime, stop) = mpsc::channel();
        let worker = Worker {
            stats: Default::default(),
            room: Default::default(),
            storage: Default::default(),
            identity: Default::default(),
            oauth: None,
            status: status.clone(),
            events,
            chat,
            stop,
            history: History::default(),
        };
        (
            Connection {
                status,
                _lifetime: lifetime,
            },
            worker,
        )
    }

    pub fn remembered(&self) -> Option<bool> {
        *self.storage.lock().unwrap()
    }

    pub fn identity(&self) -> String {
        self.identity.lock().unwrap().clone()
    }

    pub fn room(&self) -> String {
        self.room.lock().unwrap().clone()
    }

    pub fn channel(&self) -> Option<crate::Channel> {
        self.stats.read()
    }

    pub fn status(&self) -> Status {
        let status = *self.primary.status.lock().unwrap();
        let Some(live) = &self.live else {
            return status;
        };
        match (*live.status.lock().unwrap(), status) {
            (Status::Connected, _) => Status::Connected,
            (_, Status::Connected) => Status::PollingOnly,
            (Status::Connecting, _) | (_, Status::Connecting) => Status::Connecting,
            (Status::Retrying, _) | (_, Status::Retrying) => Status::Retrying,
            (Status::Rejected, _) | (_, Status::Rejected) => Status::Rejected,
            _ => status,
        }
    }

    pub fn try_recv(&self) -> Option<Event> {
        self.events
            .try_recv()
            .ok()
            .or_else(|| self.chat.try_recv().ok())
    }
}

impl Worker {
    pub(crate) fn run(mut self, mut config: Config, live: Option<Worker>) {
        if !providers::prepare(&mut config) {
            if let Some(live) = live {
                live.set(Status::Rejected);
            }
            self.set(Status::Rejected);
            return;
        }
        let mut delay = 2;
        let mut poll = providers::Poll::default();
        if let (Config::Tipeee { key }, Some(worker)) = (&config, live) {
            poll.tipeee.start_live(worker, key.clone());
        }
        while self.check().is_ok() {
            self.set(Status::Connecting);
            let result = providers::session(&mut config, &mut self, &mut poll);
            if matches!(
                *self.status.lock().unwrap(),
                Status::Connected
                    | Status::ActivitiesOnly
                    | Status::ChatOnly
                    | Status::TipsOnly
                    | Status::ChatAndTips
            ) {
                delay = 2;
            }
            let seconds = match result {
                Err(Failure::Stopped) | Ok(()) => break,
                Err(Failure::Rejected) => {
                    self.set(Status::Rejected);
                    return;
                }
                Err(Failure::Retry) => delay,
                Err(Failure::Backoff(seconds)) => seconds,
            };
            self.set(Status::Retrying);
            if self.wait(Duration::from_secs(seconds)).is_err() {
                break;
            }
            delay = (delay * 2).min(30);
        }
        self.set(Status::Disconnected);
    }

    pub(crate) fn status_handle(&self) -> Arc<Mutex<Status>> {
        self.status.clone()
    }

    pub(crate) fn set(&self, status: Status) {
        *self.status.lock().unwrap() = status;
    }

    pub(crate) fn check(&self) -> Result<()> {
        match self.stop.try_recv() {
            Err(TryRecvError::Empty) => Ok(()),
            _ => Err(Failure::Stopped),
        }
    }

    pub(crate) fn wait(&self, duration: Duration) -> Result<()> {
        match self.stop.recv_timeout(duration) {
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(()),
            _ => Err(Failure::Stopped),
        }
    }

    fn queue(&self, kind: Kind) -> &SyncSender<Event> {
        if kind == Kind::Chat {
            &self.chat
        } else {
            &self.events
        }
    }

    pub(crate) fn emit(&mut self, event: Event) {
        if self.history.accept(&event) {
            let _ = self.queue(event.kind).try_send(event);
        }
    }

    // A paginated feed must deliver the whole page before advancing its cursor.
    pub(crate) fn emit_polled(&mut self, mut event: Event) -> Result<()> {
        if !self.history.accept(&event) {
            return Ok(());
        }
        loop {
            match self.queue(event.kind).try_send(event) {
                Ok(()) => return Ok(()),
                Err(mpsc::TrySendError::Disconnected(_)) => return Err(Failure::Stopped),
                Err(mpsc::TrySendError::Full(item)) => {
                    self.wait(Duration::from_millis(10))?;
                    event = item;
                }
            }
        }
    }
}

pub(crate) static HTTPS: LazyLock<pixel_http::Agent> =
    LazyLock::new(|| pixel_http::https(4, 10, pixel_http::Status::ReturnAll));

pub(crate) fn response(
    response: std::result::Result<Response<ureq::Body>, ureq::Error>,
    expected: u16,
) -> Result<Value> {
    let mut response = response.map_err(|_| Failure::Retry)?;
    match response.status().as_u16() {
        code if code == expected => (),
        429 => {
            let seconds = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or(25);
            return Err(Failure::Backoff(seconds.clamp(10, 180)));
        }
        300..=403 => return Err(Failure::Rejected),
        _ => return Err(Failure::Retry),
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|_| Failure::Retry)?;
    serde_json::from_slice(&bytes).map_err(|_| Failure::Retry)
}

pub(crate) const CHAT: &str = "wss://irc-ws.chat.twitch.tv/";
pub(crate) const TWITCH: &str = "wss://eventsub.wss.twitch.tv/ws";
pub(crate) const ASTRO: &str = "wss://astro.streamelements.com/";
pub(crate) const STREAMLABS: &str = "wss://sockets.streamlabs.com/socket.io/";

fn host(url: &str) -> Result<&'static str> {
    match url.split_once('?').map_or(url, |(base, _)| base) {
        CHAT => Ok("irc-ws.chat.twitch.tv"),
        TWITCH | "wss://eventsub.wss.twitch.tv" => Ok("eventsub.wss.twitch.tv"),
        ASTRO => Ok("astro.streamelements.com"),
        STREAMLABS => Ok("sockets.streamlabs.com"),
        _ => Err(Failure::Rejected),
    }
}

#[cfg(not(target_os = "macos"))]
type SecureStream = tungstenite::stream::MaybeTlsStream<TcpStream>;
#[cfg(target_os = "macos")]
type SecureStream = native_tls::TlsStream<TcpStream>;

pub(crate) struct Socket<S = SecureStream>(WebSocket<S>);

impl Socket {
    pub(crate) fn open(worker: &Worker, url: &str) -> Result<Self> {
        let host = host(url)?;
        Self::connect(worker, url, host, 443)
    }

    fn connect(worker: &Worker, url: &str, host: &str, port: u16) -> Result<Self> {
        worker.check()?;
        let mut tcp = None;
        for address in (host, port)
            .to_socket_addrs()
            .map_err(|_| Failure::Retry)?
            .take(4)
        {
            worker.check()?;
            if let Ok(stream) = TcpStream::connect_timeout(&address, Duration::from_secs(4)) {
                tcp = Some(stream);
                break;
            }
        }
        let tcp = tcp.ok_or(Failure::Retry)?;
        worker.check()?;
        tcp.set_read_timeout(Some(Duration::from_secs(8)))
            .map_err(|_| Failure::Retry)?;
        tcp.set_write_timeout(Some(Duration::from_secs(4)))
            .map_err(|_| Failure::Retry)?;
        let control = tcp.try_clone().map_err(|_| Failure::Retry)?;
        let limits = WebSocketConfig::default()
            .read_buffer_size(16 * 1024)
            .write_buffer_size(0)
            .max_write_buffer_size(128 * 1024)
            .max_message_size(Some(256 * 1024))
            .max_frame_size(Some(256 * 1024));
        // A single handshake never follows a server-supplied redirect.
        #[cfg(not(target_os = "macos"))]
        let (socket, _) = tungstenite::client_tls_with_config(url, tcp, Some(limits), None)
            .map_err(|_| Failure::Retry)?;
        // On macOS a native TLS handshake timeout can return WouldBlock, which tungstenite treats as a panic.
        #[cfg(target_os = "macos")]
        let (socket, _) = {
            let tls = native_tls::TlsConnector::new().map_err(|_| Failure::Retry)?;
            let stream = tls.connect(host, tcp).map_err(|_| Failure::Retry)?;
            tungstenite::client::client_with_config(url, stream, Some(limits))
                .map_err(|_| Failure::Retry)?
        };
        control
            .set_read_timeout(Some(Duration::from_millis(500)))
            .map_err(|_| Failure::Retry)?;
        Ok(Self(socket))
    }
}

impl<S: Read + Write> Socket<S> {
    pub(crate) fn send(&mut self, worker: &Worker, text: String) -> Result<()> {
        worker.check()?;
        self.0
            .send(Message::Text(text.into()))
            .map_err(|_| Failure::Retry)
    }

    pub(crate) fn read(&mut self, worker: &Worker, timeout: u64) -> Result<String> {
        self.read_until(worker, Instant::now() + Duration::from_secs(timeout))?
            .ok_or(Failure::Retry)
    }

    pub(crate) fn read_until(
        &mut self,
        worker: &Worker,
        deadline: Instant,
    ) -> Result<Option<String>> {
        while Instant::now() < deadline {
            worker.check()?;
            match self.0.read() {
                Ok(Message::Text(text)) => return Ok(Some(text.to_string())),
                Ok(Message::Ping(_)) => {
                    self.0.flush().map_err(|_| Failure::Retry)?;
                }
                Ok(Message::Pong(_)) => (),
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
                {
                    continue;
                }
                _ => return Err(Failure::Retry),
            }
        }
        Ok(None)
    }

    pub(crate) fn json(&mut self, worker: &Worker, timeout: u64) -> Result<Value> {
        serde_json::from_str(&self.read(worker, timeout)?).map_err(|_| Failure::Retry)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Provider, sample};
    use std::io::{self, Cursor};
    use tungstenite::protocol::Role;

    #[derive(Default)]
    pub(crate) struct Script {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.input.read(buf)
        }
    }

    impl Write for Script {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.output.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Socket<Script> {
        pub(crate) fn script(packets: &[&str]) -> Self {
            let mut input = Cursor::new(Vec::new());
            let mut server = WebSocket::from_raw_socket(&mut input, Role::Server, None);
            for packet in packets {
                server.send(Message::text(*packet)).unwrap();
            }
            input.set_position(0);
            let script = Script {
                input,
                ..Default::default()
            };
            Socket(WebSocket::from_raw_socket(script, Role::Client, None))
        }

        pub(crate) fn sent(&self) -> Vec<String> {
            let mut server = WebSocket::from_raw_socket(
                Cursor::new(self.0.get_ref().output.clone()),
                Role::Server,
                None,
            );
            let mut sent = vec![];
            while let Ok(message) = server.read() {
                sent.push(message.into_text().unwrap().to_string());
            }
            sent
        }
    }

    #[test]
    fn only_connect_to_known_tls_hosts_and_reject_http_redirects() {
        assert_eq!(
            host(&format!("{TWITCH}?reconnect=opaque")),
            Ok("eventsub.wss.twitch.tv")
        );
        for url in [
            "ws://irc-ws.chat.twitch.tv/",
            "wss://astro.streamelements.com@example.org/",
            "wss://eventsub.wss.twitch.tv.example.org/ws",
            "wss://eventsub.wss.twitch.tv:8080/ws",
        ] {
            assert_eq!(host(url), Err(Failure::Rejected));
        }
        assert_eq!(HTTPS.config().max_redirects(), 0);
        assert!(HTTPS.config().https_only());
        for status in [302, 307, 400, 401, 403] {
            let reply = Response::builder()
                .status(status)
                .header("Location", "https://example.org")
                .body(ureq::Body::builder().data("private"))
                .unwrap();
            assert_eq!(response(Ok(reply), 200), Err(Failure::Rejected));
        }
    }

    #[test]
    fn retry_after_is_bounded_and_oversized_responses_are_not_processed() {
        for (retry, expected) in [("1", 10), ("x", 25), ("900", 180)] {
            let reply = Response::builder()
                .status(429)
                .header("Retry-After", retry)
                .body(ureq::Body::builder().data(""))
                .unwrap();
            assert_eq!(response(Ok(reply), 200), Err(Failure::Backoff(expected)));
        }
        let huge = format!("{}[]", " ".repeat(1024 * 1024));
        let reply = Response::new(ureq::Body::builder().data(huge));
        assert_eq!(response(Ok(reply), 200), Err(Failure::Retry));
    }

    #[test]
    #[ignore = "Joins the public Twitch channel as an anonymous reader"]
    fn public_chat_joins_without_an_account() {
        let feed = Feed::start(Config::public_chat("#Twitch").unwrap());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            if feed.status() == Status::Connected && !feed.room().is_empty() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        panic!("No room confirmation, status {:?}", feed.status());
    }

    #[test]
    fn chat_burst_cannot_block_alerts_or_refresh_their_timestamp() {
        let (feed, mut worker) = Feed::pair();
        for n in 0..200 {
            let mut chat = sample(Provider::Twitch, Kind::Chat);
            chat.chat_id = n.to_string();
            worker.emit(chat);
        }
        let alert = sample(Provider::Twitch, Kind::Bits);
        let received_at = alert.received_at;
        worker.emit(alert);
        let first = feed.try_recv().unwrap();
        assert_eq!(first.kind, Kind::Bits);
        assert_eq!(first.received_at, received_at);
        assert_eq!(feed.try_recv().unwrap().chat_id, "0");
        assert_eq!(feed.chat.try_iter().count(), 127);
    }

    #[test]
    fn full_queue_does_not_block_and_drop_cancels_wait_and_send() {
        let (feed, mut worker) = Feed::pair();
        for n in 0..200 {
            let mut event = sample(Provider::Twitch, Kind::Sub);
            event.event_id = n.to_string();
            worker.emit(event.clone());
            worker.emit(event);
        }
        assert_eq!(feed.events.try_iter().count(), 128);
        let mut socket = Socket::script(&[]);
        drop(feed);
        assert_eq!(worker.wait(Duration::from_secs(30)), Err(Failure::Stopped));
        assert_eq!(
            socket.send(&worker, "ignored".into()),
            Err(Failure::Stopped)
        );
        assert!(socket.sent().is_empty());
    }
}
