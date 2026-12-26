mod automation;
mod setup;

use crate::{
    I18n, Project,
    preview::led::{Leds, Spacing},
};
use eframe::egui;
use pixel_show::playback::Snapshot;
use std::{
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const PAGE: &[u8] = include_bytes!("broadcast.html");
const PORT: u16 = 18715;

impl crate::Editor {
    pub(crate) fn prune_obs_links(&mut self) {
        if !self
            .broadcast
            .automation
            .prune(&self.doc, self.profiles.obs_path())
        {
            self.message = self.lang.t("obs-map-error");
        }
    }
}

#[derive(Default)]
pub(super) struct Broadcast {
    automation: automation::Automation,
    copied: Option<(usize, Instant)>,
    server: Option<Server>,
    error: String,
}

impl Broadcast {
    pub fn active(&self) -> bool {
        self.server.is_some() || self.automation.active()
    }

    pub fn reset_automation(&mut self) {
        self.automation = Default::default();
    }

    pub fn take_target(&mut self, doc: &Project) -> Option<pixel_timeline::Target> {
        self.automation.take_target(doc)
    }

    pub fn update(&self, ctx: &egui::Context, s: &Snapshot, leds: &Leds) {
        if let Some(server) = &self.server {
            server.publish(s, leds.spacing);
            let reading = server
                .last_request
                .lock()
                .unwrap()
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
            ctx.request_repaint_after(Duration::from_millis(if reading { 66 } else { 500 }));
        }
    }

    pub fn enable(&mut self) {
        self.error.clear();
        match start() {
            Ok(server) => self.server = Some(server),
            Err(error) => self.error = format!("{error:#}"),
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        lang: &I18n,
        (w, h): (u32, u32),
        doc: &Project,
        path: Option<std::path::PathBuf>,
    ) -> Option<bool> {
        let mut changed = None;
        let mut enabled = self.server.is_some() || !self.error.is_empty();
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(
                    &mut enabled,
                    egui::RichText::new(lang.t("obs-source")).strong(),
                )
                .changed()
            {
                if enabled {
                    self.enable();
                } else {
                    self.server = None;
                    self.copied = None;
                    self.error.clear();
                }
                changed = Some(enabled);
            }
            if let Some(server) = &self.server {
                let last = *server.last_request.lock().unwrap();
                if let Some(time) = last {
                    let mut args = fluent_bundle::FluentArgs::new();
                    args.set("seconds", time.elapsed().as_secs());
                    ui.weak(lang.format("obs-last-frame", Some(&args)));
                } else {
                    ui.weak(lang.t("obs-await-frame"));
                }
            }
        });
        ui.weak(lang.t("obs-hint"));
        if let Some(server) = &self.server {
            let (width, height) = dimensions(w, h);
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(lang.t("obs-drag"))
                    .on_hover_text(lang.t("obs-how"))
                    .clicked()
                {
                    server.open_setup(ui.ctx(), lang, width, height);
                }
                ui.menu_button(lang.t("obs-copy"), |ui| {
                    for (i, source) in setup::SOURCES.iter().enumerate() {
                        if ui.button(source.label(lang)).clicked() {
                            ui.ctx()
                                .copy_text(format!("{}{}", server.url, source.suffix));
                            self.copied = Some((i, Instant::now()));
                            ui.close();
                        }
                    }
                });
                ui.weak(format!("{width} × {height} px  ·  30 FPS"));
            });
            if let Some((i, time)) = self
                .copied
                .filter(|(_, t)| t.elapsed() < Duration::from_secs(3))
            {
                ui.colored_label(
                    crate::theme::accent(ui),
                    format!(
                        "{} · {}",
                        lang.t("obs-copied"),
                        setup::SOURCES[i].label(lang)
                    ),
                );
                ui.ctx()
                    .request_repaint_after(Duration::from_secs(3).saturating_sub(time.elapsed()));
            } else {
                ui.weak(lang.t("obs-tip"));
            }
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &self.error);
            if ui.button(lang.t("audio-start")).clicked() {
                self.enable();
            }
        }
        ui.add_space(6.);
        ui.separator();
        self.automation.ui(ui, lang, doc, path);
        changed
    }
}

fn setup_url(url: &str, suffix: &str, width: u32, height: u32) -> String {
    let sep = if suffix.is_empty() { '?' } else { '&' };
    format!(
        "{url}setup{suffix}{sep}layer-name=Fay%20Pixel%20Studio&layer-width={width}&layer-height={height}"
    )
}

fn dimensions(w: u32, h: u32) -> (u32, u32) {
    let pitch = (1920 / w.max(1)).min(1080 / h.max(1)).clamp(1, 16);
    (w * pitch, h * pitch)
}

fn start() -> anyhow::Result<Server> {
    let dir = crate::startup::dirs()?.data_local_dir().to_owned();
    let path = dir.join("browser-source.key");
    let token = match std::fs::read_to_string(&path) {
        Ok(key) => key,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir_all(&dir)?;
            let key = crate::local_http::token()?;
            let mut file = tempfile::NamedTempFile::new_in(&dir)?;
            file.write_all(key.as_bytes())?;
            file.persist_noclobber(path)?;
            key
        }
        Err(e) => return Err(e.into()),
    };
    anyhow::ensure!(
        token.len() == 36
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "Invalid browser source key"
    );
    Ok(Server::bind(PORT, &token)?)
}

#[derive(Default, Clone)]
struct Frame {
    spacing: Spacing,
    size: (u32, u32),
    pixels: Arc<Vec<[u8; 3]>>,
}

impl Frame {
    fn encode(&self, led: bool) -> Vec<u8> {
        let bytes_per_pixel = if led { 13 } else { 3 };
        let mut data = Vec::with_capacity(10 + self.pixels.len() * bytes_per_pixel);
        data.extend(self.size.0.to_le_bytes());
        data.extend(self.size.1.to_le_bytes());
        if !led {
            data.extend_from_slice(self.pixels.as_flattened());
            return data;
        }
        data.extend([self.spacing.gap, u8::from(self.spacing.vivid)]);
        for &rgb in self.pixels.iter() {
            let (core, near, highlight, far) = self.spacing.emit(rgb);
            data.push(u8::from(rgb != [0; 3]));
            for color in [core, near, highlight, far] {
                data.extend([color.r(), color.g(), color.b()]);
            }
        }
        data
    }
}

struct Server {
    url: String,
    frame: Arc<Mutex<Frame>>,
    last_request: Arc<Mutex<Option<Instant>>>,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
    launch: setup::Launch,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Server {
    fn bind(port: u16, token: &str) -> io::Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
        let host = listener.local_addr()?.to_string();
        let path = format!("/{token}/");
        let url = format!("http://{host}{path}");
        listener.set_nonblocking(true)?;
        let frame = Arc::<Mutex<Frame>>::default();
        let latest = frame.clone();
        let last_request = Arc::<Mutex<Option<Instant>>>::default();
        let activity = last_request.clone();
        let launch = setup::Launch::default();
        let pending = launch.clone();
        let (stop, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("browser-source".into())
            .spawn(move || {
                while rx.try_recv().is_err() {
                    match listener.accept() {
                        Ok((socket, _)) => {
                            let _ = respond(socket, &host, &path, &latest, &activity, &pending);
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            if !matches!(
                                rx.recv_timeout(Duration::from_millis(8)),
                                Err(mpsc::RecvTimeoutError::Timeout)
                            ) {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(Self {
            url,
            frame,
            last_request,
            stop,
            worker: Some(worker),
            launch,
        })
    }

    fn publish(&self, s: &Snapshot, spacing: Spacing) {
        let (w, h) = s.size;
        let mut frame = self.frame.lock().unwrap();
        if s.playing && !s.blanked && w.checked_mul(h).map(|n| n as usize) == Some(s.frame.len()) {
            frame.spacing = spacing;
            frame.size = s.size;
            frame.pixels = s.frame.clone();
        } else if !frame.pixels.is_empty() {
            *frame = Frame::default();
        }
    }
}

fn page_route(route: &str) -> bool {
    let (page, query) = route.split_once('?').unwrap_or((route, ""));
    matches!(page, "" | "setup")
        && (query.is_empty()
            || query.split('&').all(|part| {
                matches!(
                    part,
                    "transparent"
                        | "led"
                        | "layer-name=Fay%20Pixel%20Studio"
                        | "layer-name=Fay+Pixel+Studio"
                ) || part.split_once('=').is_some_and(|(key, value)| match key {
                    "layer-width" | "layer-height" => value.parse::<u16>().is_ok(),
                    "layer-name" => setup::SOURCES.iter().any(|source| source.name == value),
                    _ => false,
                })
            }))
}

fn respond(
    mut socket: TcpStream,
    host: &str,
    path: &str,
    latest: &Mutex<Frame>,
    activity: &Mutex<Option<Instant>>,
    pending: &setup::Launch,
) -> io::Result<()> {
    let timeout = Duration::from_millis(350);
    // Accepted sockets can inherit the listener's nonblocking mode on macOS.
    socket.set_nonblocking(false)?;
    socket.set_write_timeout(Some(timeout))?;
    let mut buffer = [0; 4096];
    let mut n = 0;
    let deadline = Instant::now() + timeout;
    while !buffer[..n].windows(4).any(|s| s == b"\r\n\r\n") {
        socket.set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))?;
        if n == buffer.len() {
            return Ok(());
        }
        let read = socket.read(&mut buffer[n..])?;
        if read == 0 {
            return Ok(());
        }
        n += read;
    }
    let mut headers = [httparse::EMPTY_HEADER; 36];
    let mut req = httparse::Request::new(&mut headers);
    let valid = req.parse(&buffer[..n]) == Ok(httparse::Status::Complete(n))
        && crate::local_http::valid_get(&req, host);
    if valid && let Some(location) = req.path.and_then(|route| pending.take(route)) {
        return write!(
            socket,
            "HTTP/1.1 303 See Other\r\n\
             Location: {location}\r\n\
             Cache-Control: no-store\r\n\
             Referrer-Policy: no-referrer\r\n\
             Connection: close\r\n\
             Content-Length: 0\r\n\r\n"
        );
    }
    let data;
    let route = req
        .path
        .and_then(|p| p.strip_prefix(path))
        .filter(|_| valid);
    let (kind, body) = match route {
        Some(route) if page_route(route) => ("text/html; charset=utf-8", PAGE),
        Some(route @ ("frame" | "frame?setup" | "frame-led" | "frame-led?setup")) => {
            let frame = latest.lock().unwrap().clone();
            data = frame.encode(route.starts_with("frame-led"));
            ("application/octet-stream", data.as_slice())
        }
        _ => {
            return socket.write_all(
                b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            );
        }
    };
    write!(
        socket,
        "HTTP/1.1 200 OK\r\n\
         Content-Type: {kind}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; \
         script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'\r\n\
         Connection: close\r\n\r\n",
        body.len()
    )?;
    socket.write_all(body)?;
    if matches!(route, Some("frame" | "frame-led")) {
        *activity.lock().unwrap() = Some(Instant::now());
    }
    Ok(())
}

#[test]
fn accepted_nonblocking_socket_waits_for_the_rest_of_the_headers() -> io::Result<()> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    let host = listener.local_addr()?.to_string();
    let mut client = TcpStream::connect(&host)?;
    client.set_read_timeout(Some(Duration::from_secs(2)))?;
    client.write_all(b"GET /test/frame HTTP/1.1\r\nHost: ")?;
    let (socket, _) = listener.accept()?;
    socket.set_nonblocking(true)?;
    let reader = thread::spawn(move || {
        thread::sleep(Duration::from_millis(25));
        client.write_all(b"example.com\r\n\r\n")?;
        let mut reply = Vec::new();
        client.read_to_end(&mut reply)?;
        Ok::<_, io::Error>(reply)
    });
    let result = respond(
        socket,
        &host,
        "/test/",
        &Mutex::default(),
        &Mutex::default(),
        &setup::Launch::default(),
    );
    let reply = reader.join().unwrap();
    result?;
    assert!(reply?.starts_with(b"HTTP/1.1 404"));
    Ok(())
}

#[test]
fn only_local_readers_with_the_exact_path_can_read_the_current_pixels() -> io::Result<()> {
    let server = Server::bind(0, "test")?;
    let host = server
        .url
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap();
    let request = |method: &str, route: &str, authority: &str| -> io::Result<Vec<u8>> {
        let mut client = TcpStream::connect(host)?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        write!(
            client,
            "{method} {route} HTTP/1.1\r\nHost: {authority}\r\n\r\n"
        )?;
        let mut bytes = vec![];
        client.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let mut s = Snapshot {
        playing: true,
        size: (1, 1),
        frame: Arc::new(vec![[34, 56, 78]]),
        ..Default::default()
    };
    server.publish(&s, Spacing::default());
    assert!(request("GET", "/test/", host)?.ends_with(PAGE));
    assert!(request("GET", "/test/?transparent", host)?.ends_with(PAGE));
    assert!(
        request("GET", "/test/frame?setup", host)?.ends_with(&[1, 0, 0, 0, 1, 0, 0, 0, 34, 56, 78])
    );
    assert!(request("GET", "/test/frame-led?setup", host)?.starts_with(b"HTTP/1.1 200"));
    assert!(server.last_request.lock().unwrap().is_none());
    assert!(request("GET", "/test/frame", host)?.ends_with(&[1, 0, 0, 0, 1, 0, 0, 0, 34, 56, 78]));
    assert!(server.last_request.lock().unwrap().take().is_some());
    assert_eq!(dimensions(64, 16), (1024, 256));
    for source in setup::SOURCES {
        let sep = if source.suffix.is_empty() { '?' } else { '&' };
        let route = format!(
            "/test/{}{sep}layer-name={}&layer-width=1024&layer-height=256",
            source.suffix, source.name
        );
        assert!(request("GET", &route, host)?.ends_with(PAGE));
    }
    let location = setup_url(&server.url, "?led", 1024, 256);
    let ticket = server.launch.issue(&server.url, location.clone())?;
    let ticket = url::Url::parse(&ticket).unwrap();
    assert!(request("GET", ticket.path(), "example.com")?.starts_with(b"HTTP/1.1 404"));
    let redirect = request("GET", ticket.path(), host)?;
    assert!(String::from_utf8_lossy(&redirect).contains(&format!("Location: {location}\r\n")));
    assert!(request("GET", ticket.path(), host)?.starts_with(b"HTTP/1.1 404"));
    for suffix in ["", "?led", "?transparent", "?led&transparent"] {
        let setup = setup_url("/test/", suffix, 1024, 256);
        assert!(request("GET", &setup, host)?.ends_with(PAGE));
        assert!(request("GET", &setup.replace("setup", ""), host)?.ends_with(PAGE));
    }
    let led = request("GET", "/test/frame-led", host)?;
    assert!(server.last_request.lock().unwrap().take().is_some());
    let (core, ..) = Spacing::default().emit([34, 56, 78]);
    assert_eq!(
        &led[led.len() - 13..led.len() - 9],
        &[1, core.r(), core.g(), core.b()]
    );
    for (method, path, h) in [
        ("GET", "/test/?private", host),
        ("GET", "/test/frame-led?transparent", host),
        ("GET", "/test/../frame-led", host),
        ("POST", "/test/frame", host),
        ("GET", "/test/frame", "example.com"),
        ("GET", "/frame", host),
        ("GET", "/test/../frame", host),
    ] {
        assert!(request(method, path, h)?.starts_with(b"HTTP/1.1 404"));
    }
    assert!(server.last_request.lock().unwrap().is_none());
    s.frame = Arc::new(vec![[0; 3]]);
    server.publish(&s, Spacing::default());
    let off = request("GET", "/test/frame-led", host)?;
    assert_eq!(off[off.len() - 13], 0);
    s.blanked = true;
    server.publish(&s, Spacing::default());
    assert!(request("GET", "/test/frame", host)?.ends_with(&[0; 8]));
    Ok(())
}
