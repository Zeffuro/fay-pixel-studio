use super::{ACTIONS, Command, named};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tempfile::{NamedTempFile, TempPath};

pub(super) fn token() -> io::Result<String> {
    let mut random = [0; 27];
    getrandom::fill(&mut random).map_err(|_| io::Error::other("No system random source"))?;
    Ok(URL_SAFE_NO_PAD.encode(random))
}

pub(super) struct Session {
    digest: [u8; 32],
    _file: TempPath,
}

impl Session {
    pub fn create(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let token = token()?;
        let path = directory.join("stream-deck.session");
        let mut file = NamedTempFile::new_in(directory)?;
        file.write_all(token.as_bytes())?;
        file.persist(&path)?;
        Ok(Self {
            digest: Sha256::digest(token.as_bytes()).into(),
            _file: TempPath::try_from_path(path)?,
        })
    }

    pub fn authorized(&self, headers: &[httparse::Header<'_>]) -> bool {
        let Some(value) = single_header(headers, "x-fay-session") else {
            return false;
        };
        value.len() == 36 && Sha256::digest(value)[..] == self.digest
    }
}

fn single_header<'a>(headers: &[httparse::Header<'a>], name: &str) -> Option<&'a [u8]> {
    let mut values = headers.iter().filter(|h| h.name.eq_ignore_ascii_case(name));
    let first = values.next()?;
    values.next().is_none().then_some(first.value)
}

pub(super) fn deadline(headers: &[httparse::Header<'_>]) -> Option<Instant> {
    let raw = single_header(headers, "x-fay-deadline")?;
    if !raw.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let end = std::str::from_utf8(raw).ok()?.parse::<u64>().ok()?;
    let start = Instant::now();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let left = Duration::from_millis(end).checked_sub(now)?;
    if left.is_zero() || left > Duration::from_millis(2500) {
        return None;
    }
    Some(start + left)
}

pub(super) fn target_action(id: &str) -> Option<&'static str> {
    let &(action, _) = ACTIONS.iter().find(|(name, _)| *name == id)?;
    named(action).then_some(action)
}

pub(super) fn command(path: &str) -> Option<Command> {
    let (id, query) = match path.split_once('?') {
        None => (path, None),
        Some((id, query)) => (id, Some(query)),
    };
    let &(action, _) = ACTIONS.iter().find(|(name, _)| *name == id)?;
    let item = match (named(action), query) {
        (false, None) => String::new(),
        (true, Some(query)) => {
            let (key, value) = form_urlencoded::parse(query.as_bytes()).next()?;
            if key != "item" || value.is_empty() || query.contains(['&', '#']) {
                return None;
            }
            value.into_owned()
        }
        _ => return None,
    };
    Some(Command { action, item })
}
