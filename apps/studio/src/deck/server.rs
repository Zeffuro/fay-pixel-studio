use super::{Command, Grants, native};
use eframe::egui::{Context, ViewportId};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(super) const PORT: u16 = 18714;
const MAX_TARGET: usize = 4096;
const TIMEOUT: Duration = Duration::from_millis(750);
const MAX_AGE: Duration = Duration::from_secs(2);

pub(super) fn button(action: &str, item: &str) -> Option<(String, [u8; 32])> {
    let token = native::token().ok()?;
    let mut path = format!("/action/{token}/{action}");
    if !item.is_empty() {
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("item", item)
            .finish();
        path.push('?');
        path.push_str(&query);
    }
    let digest = Sha256::digest(path.as_bytes()).into();
    (path.len() <= MAX_TARGET && parse(&path).is_some()).then_some((path, digest))
}

fn parse(path: &str) -> Option<Command> {
    let (token, rest) = path.strip_prefix("/action/")?.split_once('/')?;
    if token.len() != 36
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    native::command(rest)
}

type Targets = Vec<(String, String)>;
type Response = Result<Option<serde_json::Value>, &'static str>;

#[derive(Debug, serde::Serialize)]
pub(super) struct Toggles {
    #[serde(rename = "football-toggle")]
    pub football: bool,
    #[serde(rename = "alerts-toggle")]
    pub alerts: bool,
}

pub(super) enum Event {
    Website(Command, [u8; 32]),
    Run(Command, SyncSender<bool>),
    Targets(&'static str, SyncSender<Targets>),
    State(SyncSender<Toggles>),
    Preview(String, SyncSender<Option<super::thumbnails::Thumbnail>>),
}

struct Incoming {
    event: Event,
    deadline: Instant,
}

struct Listener {
    host: String,
    ctx: Context,
    session: native::Session,
    sender: SyncSender<Incoming>,
    grants: Arc<RwLock<Grants>>,
    stopped: Arc<AtomicBool>,
}

pub(super) struct Server {
    thread: Option<JoinHandle<()>>,
    #[cfg(test)]
    host: String,
    receiver: Receiver<Incoming>,
    grants: Arc<RwLock<Grants>>,
    stopped: Arc<AtomicBool>,
}

impl Server {
    pub fn bind(ctx: &Context, port: u16, keys: Grants, directory: &Path) -> io::Result<Self> {
        let socket = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
        socket.set_nonblocking(true)?;
        let host = socket.local_addr()?.to_string();
        let (sender, receiver) = mpsc::sync_channel(16);
        let grants = Arc::new(RwLock::new(keys));
        let stopped = Arc::new(AtomicBool::new(false));
        let worker = Listener {
            ctx: ctx.clone(),
            session: native::Session::create(directory)?,
            host: host.clone(),
            sender,
            grants: grants.clone(),
            stopped: stopped.clone(),
        };
        let thread = thread::Builder::new()
            .name("stream-deck".into())
            .spawn(move || {
                while !worker.stopped.load(Ordering::Acquire) {
                    match socket.accept() {
                        Ok((stream, _)) => {
                            let _ = worker.serve(stream);
                        }
                        Err(_) => thread::park_timeout(Duration::from_millis(25)),
                    }
                }
            })?;
        Ok(Self {
            thread: Some(thread),
            receiver,
            stopped,
            grants,
            #[cfg(test)]
            host,
        })
    }

    pub fn update(&self, keys: Grants) {
        *self.grants.write().unwrap() = keys;
    }

    pub fn next(&self) -> Option<Event> {
        while let Ok(Incoming { event, deadline }) = self.receiver.try_recv() {
            if let Event::Website(_, digest) = &event
                && !self.grants.read().unwrap().contains(digest)
            {
                continue;
            }
            if Instant::now() < deadline {
                return Some(event);
            }
        }
        None
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

impl Listener {
    fn serve(&self, mut stream: TcpStream) -> io::Result<()> {
        let start = Instant::now();
        let mut bytes = [0u8; 16384];
        let mut used = 0;
        stream.set_read_timeout(Some(Duration::from_millis(75)))?;
        stream.set_write_timeout(Some(Duration::from_millis(75)))?;
        let response = loop {
            if self.stopped.load(Ordering::Acquire) {
                return Ok(());
            }
            if start.elapsed() >= TIMEOUT {
                break Err("408 Request Timeout");
            }
            if used == bytes.len() {
                break Err("431 Request Header Fields Too Large");
            }
            match stream.read(&mut bytes[used..]) {
                Ok(0) => return Ok(()),
                Ok(n) => used += n,
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(err) => return Err(err),
            }
            if bytes[..used].ends_with(b"\r\n\r\n") {
                break self.accept(&bytes[..used]);
            }
        };
        let (status, body) = match response {
            Ok(Some(body)) => ("200 OK", serde_json::to_vec(&body)?),
            Ok(None) => ("204 No Content", vec![]),
            Err(error) => (error, vec![]),
        };
        let mut headers =
            format!("HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\n");
        if !body.is_empty() {
            headers.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        headers.push_str("\r\n");
        stream.write_all(headers.as_bytes())?;
        let mut remaining = body.as_slice();
        while !remaining.is_empty() && !self.stopped.load(Ordering::Acquire) {
            let n = stream.write(remaining)?;
            if n == 0 {
                break;
            }
            remaining = &remaining[n..];
        }
        Ok(())
    }

    fn accept(&self, bytes: &[u8]) -> Response {
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut request = httparse::Request::new(&mut headers);
        if request.parse(bytes) != Ok(httparse::Status::Complete(bytes.len())) {
            return Err("400 Bad Request");
        }
        let mut hosts = request
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case("host"));
        if request.method != Some("GET")
            || hosts.next().map(|h| h.value) != Some(self.host.as_bytes())
            || hosts.next().is_some()
            || request.headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("origin")
                    || h.name.eq_ignore_ascii_case("transfer-encoding")
                    || h.name.eq_ignore_ascii_case("content-length") && h.value != b"0"
            })
        {
            return Err("403 Forbidden");
        }
        let path = request.path.unwrap_or_default();
        if path.len() > MAX_TARGET {
            return Err("404 Not Found");
        }
        if let Some(route) = path.strip_prefix("/native/") {
            if !self.session.authorized(request.headers) {
                return Err("403 Forbidden");
            }
            if route == "ping" {
                return Ok(None);
            }
            let deadline = Instant::now() + MAX_AGE;
            if route == "state" {
                let state = self.ask(deadline, Event::State)?;
                return Ok(Some(serde_json::json!(state)));
            }
            if let Some(query) = route.strip_prefix("preview?") {
                let command =
                    native::command(&format!("scene?{query}")).ok_or("400 Bad Request")?;
                let deadline = Instant::now() + Duration::from_millis(250);
                let preview = self
                    .ask(deadline, |reply| Event::Preview(command.item, reply))?
                    .ok_or("404 Not Found")?;
                return Ok(Some(serde_json::json!(preview)));
            }
            if let Some(id) = route.strip_prefix("targets/") {
                let action = native::target_action(id).ok_or("404 Not Found")?;
                let targets = self.ask(deadline, |reply| Event::Targets(action, reply))?;
                return Ok(Some(serde_json::json!(targets)));
            }
            let id = route.strip_prefix("run/").ok_or("404 Not Found")?;
            let command = native::command(id).ok_or("400 Bad Request")?;
            let expires = native::deadline(request.headers).ok_or("408 Request Timeout")?;
            return if self.ask(deadline.min(expires), |reply| Event::Run(command, reply))? {
                Ok(None)
            } else {
                Err("409 Conflict")
            };
        }
        let digest: [u8; 32] = Sha256::digest(path.as_bytes()).into();
        if !self.grants.read().unwrap().contains(&digest) {
            return Err("404 Not Found");
        }
        let command = parse(path).ok_or("400 Bad Request")?;
        self.enqueue(Event::Website(command, digest), Instant::now() + MAX_AGE)?;
        Ok(None)
    }

    fn enqueue(&self, event: Event, deadline: Instant) -> Result<(), &'static str> {
        self.sender
            .try_send(Incoming { event, deadline })
            .map_err(|_| "503 Service Unavailable")?;
        self.ctx.request_repaint_of(ViewportId::ROOT);
        Ok(())
    }

    fn ask<T>(
        &self,
        deadline: Instant,
        request: impl FnOnce(SyncSender<T>) -> Event,
    ) -> Result<T, &'static str> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.enqueue(request(tx), deadline)?;
        while !self.stopped.load(Ordering::Acquire) {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return Err("504 Gateway Timeout");
            };
            match rx.recv_timeout(left.min(Duration::from_millis(25))) {
                Ok(result) => return Ok(result),
                Err(RecvTimeoutError::Disconnected) => return Err("503 Service Unavailable"),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        Err("503 Service Unavailable")
    }
}

#[cfg(test)]
mod tests;
