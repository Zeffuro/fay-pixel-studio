use super::{LOCK, decode, encode, entry};
use crate::{Provider, oauth, social::vault::Account};
use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Saved<'a> {
    Twitch(&'a str),
    Alert(Provider),
    Counter(Account),
}

impl Saved<'_> {
    pub fn marker(self) -> Option<&'static str> {
        Some(match self {
            Self::Twitch(_) => "twitch-client",
            Self::Alert(Provider::Tipeee) => "tipeee-login",
            Self::Alert(Provider::Streamlabs) => "streamlabs-login",
            Self::Alert(Provider::YouTube) => "youtube-live-login",
            Self::Alert(Provider::StreamElements) => "streamelements-login",
            Self::Alert(_) => return None,
            Self::Counter(Account::Instagram) => "counter-Instagram",
            Self::Counter(Account::TikTok) => "counter-TikTok",
            Self::Counter(Account::SocialBlade) => "counter-SocialBlade",
        })
    }

    fn key(self) -> Option<keyring::Entry> {
        match self {
            Self::Twitch(client) if oauth::valid_client(client) => oauth::vault::entry(client).ok(),
            Self::Twitch(_) => None,
            Self::Alert(p) => entry(p),
            Self::Counter(service) => service.key().ok(),
        }
    }

    pub fn valid(self, raw: &str) -> bool {
        match self {
            Self::Twitch(client) => oauth::valid_client(client) && oauth::vault::valid_record(raw),
            Self::Alert(p) => {
                let fields = match p {
                    Provider::StreamElements => 3,
                    Provider::YouTube => 2,
                    Provider::Tipeee | Provider::Streamlabs => 1,
                    _ => return false,
                };
                serde_json::from_str::<serde_json::Value>(raw).is_ok_and(|value| {
                    value.as_object().is_some_and(|map| map.len() == fields)
                        && decode(p, raw).and_then(|c| encode(&c)).is_some()
                })
            }
            Self::Counter(service) => service.saved_login(raw).is_some(),
        }
    }
}

// Hold the same lock as refresh and save while checking and filling empty slots.
pub struct Migration {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl Migration {
    pub fn begin() -> io::Result<Self> {
        LOCK.lock()
            .map(|guard| Self { _guard: guard })
            .map_err(|_| io::Error::other("Account lock unavailable"))
    }

    pub fn read(&self, slot: Saved<'_>) -> io::Result<Option<String>> {
        let key = slot
            .key()
            .ok_or_else(|| io::Error::other("Account unavailable"))?;
        match key.get_password() {
            Ok(raw) => Ok(Some(raw)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(io::Error::other("Account unavailable")),
        }
    }

    pub fn insert(&self, slot: Saved<'_>, raw: &str) -> bool {
        slot.valid(raw)
            && slot.key().is_some_and(|key| {
                matches!(key.get_password(), Err(keyring::Error::NoEntry))
                    && key.set_password(raw).is_ok()
            })
    }

    pub fn rollback(&self, slot: Saved<'_>, raw: &str) -> bool {
        slot.key().is_some_and(|key| {
            key.get_password().is_ok_and(|value| value == raw) && key.delete_credential().is_ok()
        })
    }
}
