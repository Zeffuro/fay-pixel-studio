use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};

use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Provider {
    Chat,
    Twitch,
    Tipeee,
    StreamElements,
    Streamlabs,
    YouTube,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Kind {
    Chat,
    Sub,
    Gift,
    Bits,
    Donation,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chatter {
    pub channel: String,
    pub user: String,
    pub color: Option<[u8; 3]>,
    pub moderator: bool,
    pub subscriber: bool,
    pub emotes: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub chatter: Chatter,
    pub received_at: Instant,
    pub provider: Provider,
    pub kind: Kind,
    pub name: String,
    pub message: String,
    pub amount: f64,
    pub currency: String,
    pub resub: u32,
    pub event_id: String,
    pub chat_id: String,
}

pub fn sample(provider: Provider, kind: Kind) -> Event {
    Event {
        name: "Alex".into(),
        message: "Hello!".into(),
        amount: match kind {
            Kind::Donation if provider == Provider::StreamElements => 5.,
            Kind::Donation => 10.,
            Kind::Chat => 0.,
            Kind::Sub => 1.,
            Kind::Gift => 5.,
            Kind::Bits => 100.,
        },
        ..Event::new(provider, kind)
    }
}

fn clean(text: &str, limit: usize) -> String {
    text.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}

impl Event {
    pub(crate) fn new(provider: Provider, kind: Kind) -> Self {
        Self {
            chatter: Chatter::default(),
            received_at: Instant::now(),
            provider,
            kind,
            name: String::new(),
            message: String::new(),
            amount: 0.,
            currency: "EUR".into(),
            resub: 0,
            event_id: String::new(),
            chat_id: String::new(),
        }
    }

    pub(crate) fn finish(mut self) -> Option<Self> {
        self.name = clean(&self.name, 80);
        if self.name.is_empty() {
            self.name = "Anonymous".into();
        }
        self.message = clean(&self.message, 450);
        if self.kind == Kind::Chat && self.message.is_empty() {
            return None;
        }
        self.currency = clean(&self.currency, 12);
        if !self.amount.is_finite() || self.amount < 0. {
            return None;
        }
        if matches!(self.kind, Kind::Sub | Kind::Gift) {
            self.amount = self.amount.trunc().max(1.);
        }
        Some(self)
    }
}

pub(crate) fn first(values: &[&Value]) -> String {
    values
        .iter()
        .filter_map(|v| v.as_str())
        .find(|s| !s.trim().is_empty())
        .unwrap_or_default()
        .into()
}

pub(crate) fn id(value: &Value) -> String {
    match value {
        Value::Number(n) => n.to_string(),
        Value::String(s) if s.len() <= 256 => s.clone(),
        _ => String::new(),
    }
}

pub(crate) fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) enum Scope {
    Chat(Kind),
    Event(Kind, Provider),
    TipeeeId,
    TipeeeRef,
}

type Identity = (Scope, String);

#[derive(Default)]
pub(crate) struct History {
    ids: HashSet<Identity>,
    order: VecDeque<Identity>,
}

impl History {
    pub(crate) fn contains(&self, key: &(Scope, String)) -> bool {
        self.ids.contains(key)
    }

    pub(crate) fn remember(&mut self, scope: Scope, id: &str) -> bool {
        if id.is_empty() {
            return true;
        }
        let key = (scope, id.to_owned());
        if !self.ids.insert(key.clone()) {
            return false;
        }
        self.order.push_back(key);
        if self.order.len() > 4000
            && let Some(old) = self.order.pop_front()
        {
            self.ids.remove(&old);
        }
        true
    }

    pub(crate) fn accept(&mut self, event: &Event) -> bool {
        let new_event = self.remember(Scope::Event(event.kind, event.provider), &event.event_id);
        let new_chat = self.remember(Scope::Chat(event.kind), &event.chat_id);
        new_event && new_chat
    }
}

#[derive(PartialEq)]
struct Signature {
    kind: Kind,
    name: String,
    message: String,
    amount: Option<f64>,
    currency: Option<String>,
}

#[derive(Default)]
pub struct Router {
    history: History,
    recent: VecDeque<(Instant, Provider, Signature)>,
}

impl Router {
    pub fn accept(&mut self, event: &Event) -> bool {
        self.accept_at(event, Instant::now())
    }

    fn accept_at(&mut self, event: &Event, now: Instant) -> bool {
        if !self.history.accept(event) {
            return false;
        }
        let provider = match event.provider {
            Provider::Chat => Provider::Twitch,
            source => source,
        };
        let name = event.name.trim().to_lowercase();
        if matches!(name.as_str(), "" | "anonymous" | "anoniem") {
            return true;
        }
        let signature = Signature {
            kind: event.kind,
            name,
            message: event.message.trim().to_lowercase(),
            amount: matches!(event.kind, Kind::Gift | Kind::Bits | Kind::Donation)
                .then_some(event.amount),
            currency: (event.kind == Kind::Donation).then(|| event.currency.to_uppercase()),
        };
        while self
            .recent
            .front()
            .is_some_and(|(at, _, _)| now.duration_since(*at) >= Duration::from_secs(6))
        {
            self.recent.pop_front();
        }
        if self
            .recent
            .iter()
            .any(|(_, source, old)| provider != *source && signature == *old)
        {
            return false;
        }
        if self.recent.len() == 150 {
            self.recent.pop_front();
        }
        self.recent.push_back((now, provider, signature));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_ids_stay_filtered_after_correlation_expires() {
        let mut router = Router::default();
        let now = Instant::now();
        let mut event = sample(Provider::Twitch, Kind::Sub);
        event.event_id = "first".into();
        assert!(router.accept_at(&event, now));
        event.event_id = "second".into();
        assert!(router.accept_at(&event, now));
        event.name.make_ascii_lowercase();
        event.provider = Provider::StreamElements;
        event.event_id = "relay".into();
        assert!(!router.accept_at(&event, now));
        let later = now + Duration::from_secs(7);
        assert!(!router.accept_at(&event, later));
        event.event_id = "next".into();
        assert!(router.accept_at(&event, later));
    }

    #[test]
    fn distinguish_donations_and_avoid_correlating_anonymous_people() {
        let mut router = Router::default();
        let mut event = sample(Provider::Tipeee, Kind::Donation);
        assert!(router.accept(&event));
        event.provider = Provider::StreamElements;
        event.currency = "GBP".into();
        assert!(router.accept(&event));
        event.currency = "eur".into();
        assert!(!router.accept(&event));
        event.amount += 1.;
        assert!(router.accept(&event));
        event.name = "Anonymous".into();
        assert!(router.accept(&event));
        event.provider = Provider::Tipeee;
        assert!(router.accept(&event));
    }
}
