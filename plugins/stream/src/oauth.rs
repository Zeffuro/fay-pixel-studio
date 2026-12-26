use std::{
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

use crate::{
    Config, Feed, Status,
    network::{Failure, HTTPS, Result, Worker, response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(crate) mod vault;
pub use vault::forget;
pub const REDIRECT: &str = "http://localhost:17583/twitch/callback";
pub const SCOPES: [&str; 3] = ["user:read:chat", "channel:read:subscriptions", "bits:read"];
const HOST: &str = "localhost:17583";

pub fn valid_client(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn form(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

fn nonce() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

fn authorize(client: &str, state: &str, verifier: &str) -> String {
    let params = form(&[
        ("client_id", client),
        ("redirect_uri", REDIRECT),
        ("response_type", "code"),
        ("scope", &SCOPES.join(" ")),
        ("state", state),
        ("code_challenge_method", "S256"),
        (
            "code_challenge",
            &URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
        ),
    ]);
    format!("https://id.twitch.tv/oauth2/authorize?{params}")
}

pub fn sign_in(client: String, remember: Option<fn(&str) -> bool>) -> io::Result<(Feed, String)> {
    if !valid_client(&client) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let listener = TcpListener::bind(("127.0.0.1", 17583))?;
    listener.set_nonblocking(true)?;
    let (feed, worker) = Feed::pair();
    let state = nonce();
    let verifier = nonce();
    let url = authorize(&client, &state, &verifier);
    worker.set(Status::Authorizing);
    thread::Builder::new()
        .name("Twitch login".into())
        .spawn(move || {
            let code = match callback(listener, &worker, &state) {
                Ok(code) => code,
                Err(Failure::Retry) => return worker.set(Status::Expired),
                Err(_) => return worker.set(Status::Rejected),
            };
            worker.set(Status::Connecting);
            let params = form(&[
                ("client_id", &client),
                ("code", &code),
                ("code_verifier", &verifier),
                ("grant_type", "authorization_code"),
                ("redirect_uri", REDIRECT),
            ]);
            match exchange(&worker, params) {
                Ok(pair) => start(worker, client, pair, remember),
                Err(_) => worker.set(Status::Rejected),
            }
        })?;
    Ok((feed, url))
}

pub fn resume(client: String) -> io::Result<Feed> {
    if !valid_client(&client) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (feed, worker) = Feed::pair();
    thread::Builder::new()
        .name("Twitch reconnect".into())
        .spawn(move || {
            if let Some(pair) = vault::load(&client) {
                start(worker, client, pair, Some(|_| true));
            } else {
                *worker.storage.lock().unwrap() = Some(false);
                worker.set(Status::Rejected);
            }
        })?;
    Ok(feed)
}

fn start(mut worker: Worker, client: String, pair: Tokens, remember: Option<fn(&str) -> bool>) {
    worker.oauth = Some(Grant {
        refresh: pair.refresh,
        remember,
        dirty: true,
    });
    worker.run(
        Config::Twitch {
            client,
            token: pair.access,
        },
        None,
    );
}

fn callback(listener: TcpListener, worker: &Worker, state: &str) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline {
        worker.check()?;
        match listener.accept() {
            Ok((mut stream, _)) => {
                let result = read_request(&mut stream)
                    .ok()
                    .and_then(|r| parse(&r, state));
                let (status, body) = match &result {
                    Some(Ok(_)) => (
                        "200 OK",
                        "Return to Fay Pixel Studio to check the connection.",
                    ),
                    Some(Err(_)) => ("200 OK", "Sign-in cancelled. Return to Fay Pixel Studio."),
                    None => ("400 Bad Request", "Invalid callback."),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\n\
                     Content-Type: text/plain\r\n\
                     Cache-Control: no-store\r\n\
                     Referrer-Policy: no-referrer\r\n\
                     Content-Security-Policy: default-src 'none'\r\n\
                     Connection: close\r\n\
                     Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                if let Some(result) = result {
                    return result;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                worker.wait(Duration::from_millis(80))?
            }
            Err(_) => return Err(Failure::Retry),
        }
    }
    Err(Failure::Retry)
}

fn read_request(stream: &mut TcpStream) -> io::Result<String> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_millis(450)))?;
    stream.set_write_timeout(Some(Duration::from_millis(450)))?;
    let mut buffer = [0; 8192];
    let mut len = 0;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        let n = stream.read(&mut buffer[len..])?;
        if n == 0 {
            break;
        }
        len += n;
        if buffer[..len].ends_with(b"\r\n\r\n") {
            return String::from_utf8(buffer[..len].to_vec())
                .map_err(|_| io::ErrorKind::InvalidData.into());
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

fn parse(request: &str, expected: &str) -> Option<Result<String>> {
    let mut lines = request.lines();
    let query = lines
        .next()?
        .strip_prefix("GET /twitch/callback?")?
        .strip_suffix(" HTTP/1.1")?;
    let mut hosts = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("host"));
    if !hosts.next()?.1.trim().eq_ignore_ascii_case(HOST) || hosts.next().is_some() {
        return None;
    }
    let mut state = None;
    let mut code = None;
    let mut denied = false;
    for (k, v) in form_urlencoded::parse(query.as_bytes()) {
        match k.as_ref() {
            "state" if state.is_none() => state = Some(v),
            "code" if code.is_none() => code = Some(v),
            "error" => denied = true,
            "state" | "code" => return None,
            _ => (),
        }
    }
    if state.as_deref() != Some(expected) {
        return None;
    }
    if denied {
        return Some(Err(Failure::Rejected));
    }
    Some(Ok(code
        .filter(|s| !s.is_empty() && s.len() <= 1024)?
        .into_owned()))
}

struct Tokens {
    access: String,
    refresh: String,
}

impl Tokens {
    fn parse(data: &Value) -> Result<Self> {
        let token = |key: &str| {
            data[key]
                .as_str()
                .filter(|s| {
                    !s.is_empty() && s.len() <= 8192 && s.bytes().all(|b| b.is_ascii_graphic())
                })
                .map(String::from)
                .ok_or(Failure::Rejected)
        };
        Ok(Self {
            access: token("access_token")?,
            refresh: token("refresh_token")?,
        })
    }
}

fn exchange(worker: &Worker, params: String) -> Result<Tokens> {
    worker.check()?;
    let reply = response(
        HTTPS
            .post("https://id.twitch.tv/oauth2/token")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(params),
        200,
    )?;
    Tokens::parse(&reply)
}

pub(crate) struct Grant {
    refresh: String,
    remember: Option<fn(&str) -> bool>,
    dirty: bool,
}

pub(crate) fn refresh(worker: &mut Worker, client: &str, token: &mut String) -> Result<()> {
    let grant = worker.oauth.as_ref().ok_or(Failure::Rejected)?;
    let params = form(&[
        ("client_id", client),
        ("grant_type", "refresh_token"),
        ("refresh_token", &grant.refresh),
    ]);
    let pair = exchange(worker, params)?;
    *token = pair.access;
    if let Some(grant) = worker.oauth.as_mut() {
        grant.refresh = pair.refresh;
        grant.dirty = true;
    }
    persist(worker, client, token);
    Ok(())
}

pub(crate) fn persist(worker: &mut Worker, client: &str, access: &str) {
    if let Some(grant) = &worker.oauth
        && let Some(register) = grant.remember
        && grant.dirty
    {
        let saved = vault::save(worker, client, access, &grant.refresh, register);
        *worker.storage.lock().unwrap() = Some(saved);
        worker.oauth.as_mut().unwrap().dirty = !saved;
    }
}

#[cfg(test)]
mod tests;
