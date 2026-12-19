use super::{Tokens, Worker};
use crate::accounts::LOCK;

pub(crate) fn entry(client: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("Fay Pixel Studio Twitch", client)
}

pub(crate) fn valid_record(raw: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(raw).is_ok_and(|value| {
        value.as_object().is_some_and(|map| map.len() == 2) && Tokens::parse(&value).is_ok()
    })
}

pub(super) fn save(
    worker: &Worker,
    client: &str,
    access: &str,
    refresh: &str,
    register: fn(&str) -> bool,
) -> bool {
    let _guard = LOCK.lock().unwrap();
    if worker.check().is_err() || !register(client) {
        return false;
    }
    let payload = serde_json::json!({"access_token": access, "refresh_token": refresh}).to_string();
    entry(client).and_then(|e| e.set_password(&payload)).is_ok()
}

pub(super) fn load(client: &str) -> Option<Tokens> {
    let _guard = LOCK.lock().unwrap();
    let data = entry(client).ok()?.get_password().ok()?;
    Tokens::parse(&serde_json::from_str(&data).ok()?).ok()
}

pub fn forget(client: &str) -> bool {
    let _guard = LOCK.lock().unwrap();
    super::valid_client(client)
        && matches!(
            entry(client).and_then(|e| e.delete_credential()),
            Ok(()) | Err(keyring::Error::NoEntry)
        )
}
