use pixel_core::Registry;
use pixel_stream::{Channel, Event, Kind, Provider};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
struct Counter {
    total: u64,
    last: String,
    amount: u64,
    single: u64,
    leader: String,
    high: u64,
    counts: HashMap<String, u64>,
}

impl Counter {
    fn add(&mut self, e: &Event, amount: u64) {
        self.total = self.total.saturating_add(amount);
        self.last.clone_from(&e.name);
        self.amount = amount;
        self.single = self.single.max(amount);
        if e.name.eq_ignore_ascii_case("anonymous") {
            return;
        }
        let key = e.name.to_lowercase();
        if self.counts.len() >= 50_000 && !self.counts.contains_key(&key) {
            return;
        }
        let count = self.counts.entry(key).or_default();
        *count = count.saturating_add(amount);
        if *count > self.high {
            self.high = *count;
            self.leader.clone_from(&e.name);
        }
    }
}

mod leaders;

#[derive(Default)]
struct Donations {
    leaders: leaders::Leaders,
    seen: pixel_stream::Router,
    count: u64,
    name: String,
    amount: String,
    currency: String,
    message: String,
    service: &'static str,
}

impl Donations {
    fn record(&mut self, e: &Event) {
        if e.kind != Kind::Donation || !self.seen.accept(e) {
            return;
        }
        self.count = self.count.saturating_add(1);
        self.leaders.record(e);
        self.name.clone_from(&e.name);
        self.amount = format!("{:.2}", e.amount);
        self.currency.clone_from(&e.currency);
        self.message.clone_from(&e.message);
        self.service = super::provider(e.provider);
    }
}

#[derive(Default)]
struct Counts {
    donations: Donations,
    owner: String,
    seen: pixel_stream::Router,
    room: String,
    login: String,
    channel: Channel,
    peak: u64,
    chat: Counter,
    message: String,
    bits: Counter,
    gifts: Counter,
    subs: u64,
    last_sub: String,
    months: u32,
}

impl Counts {
    fn reset(&mut self) {
        *self = Self {
            donations: Donations {
                seen: std::mem::take(&mut self.donations.seen),
                ..Default::default()
            },
            owner: std::mem::take(&mut self.owner),
            seen: std::mem::take(&mut self.seen),
            room: std::mem::take(&mut self.room),
            login: std::mem::take(&mut self.login),
            peak: self.channel.viewers.unwrap_or_default(),
            channel: std::mem::take(&mut self.channel),
            ..Default::default()
        };
    }
}

#[derive(Default, Clone)]
pub(super) struct Session(Arc<Mutex<Counts>>);

fn num(v: Option<u64>) -> String {
    v.map_or_else(|| "-".into(), |n| n.to_string())
}

fn uptime(start: Option<i64>) -> String {
    let Some(start) = start else {
        return "-".into();
    };
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(start.max(0) as u64);
    format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

impl Session {
    pub fn register(&self, registry: &mut Registry) -> anyhow::Result<()> {
        let session = self.clone();
        registry.variables.register(
            "twitch",
            [
                ("channel", "var-twitch-channel"),
                ("live", "var-twitch-live"),
                ("title", "var-twitch-title"),
                ("game", "var-twitch-game"),
                ("language", "var-twitch-language"),
                ("uptime", "var-twitch-uptime"),
                ("viewers", "var-twitch-viewers"),
                ("peak_viewers", "var-twitch-peak-viewers"),
                ("followers", "var-twitch-followers"),
                ("subscribers", "var-twitch-subscribers"),
                ("points", "var-twitch-points"),
                ("messages", "var-twitch-messages"),
                ("last_chatter", "var-twitch-last-chatter"),
                ("message", "var-twitch-message"),
                ("top_chatter", "var-twitch-top-chatter"),
                ("top_messages", "var-twitch-top-messages"),
                ("subs", "var-twitch-subs"),
                ("last_sub", "var-twitch-last-sub"),
                ("months", "var-twitch-months"),
                ("gifts", "var-twitch-gifts"),
                ("last_gifter", "var-twitch-last-gifter"),
                ("last_gifts", "var-twitch-last-gifts"),
                ("top_gifter", "var-twitch-top-gifter"),
                ("top_gifts", "var-twitch-top-gifts"),
                ("highest_gift", "var-twitch-highest-gift"),
                ("bits", "var-twitch-bits"),
                ("last_cheerer", "var-twitch-last-cheerer"),
                ("last_bits", "var-twitch-last-bits"),
                ("top_cheerer", "var-twitch-top-cheerer"),
                ("top_bits", "var-twitch-top-bits"),
                ("highest_cheer", "var-twitch-highest-cheer"),
            ],
            move || {
                let s = session.0.lock().unwrap();
                let c = &s.channel;
                Some([
                    s.login.clone(),
                    num(c.live.map(u64::from)),
                    c.title.clone(),
                    c.game.clone(),
                    c.language.clone(),
                    uptime(c.started),
                    num(c.viewers),
                    s.peak.to_string(),
                    num(c.followers),
                    num(c.subscribers),
                    num(c.points),
                    s.chat.total.to_string(),
                    s.chat.last.clone(),
                    s.message.clone(),
                    s.chat.leader.clone(),
                    s.chat.high.to_string(),
                    s.subs.to_string(),
                    s.last_sub.clone(),
                    s.months.to_string(),
                    s.gifts.total.to_string(),
                    s.gifts.last.clone(),
                    s.gifts.amount.to_string(),
                    s.gifts.leader.clone(),
                    s.gifts.high.to_string(),
                    s.gifts.single.to_string(),
                    s.bits.total.to_string(),
                    s.bits.last.clone(),
                    s.bits.amount.to_string(),
                    s.bits.leader.clone(),
                    s.bits.high.to_string(),
                    s.bits.single.to_string(),
                ])
            },
        )?;
        let session = self.clone();
        registry.variables.register(
            "donation",
            [
                ("name", "var-donation-name"),
                ("amount", "var-donation-amount"),
                ("currency", "var-donation-currency"),
                ("message", "var-donation-message"),
                ("service", "var-donation-service"),
                ("count", "var-donation-count"),
                ("top_name", "var-donation-top-name"),
                ("top_amount", "var-donation-top-amount"),
                ("top_currency", "var-donation-top-currency"),
                ("top_service", "var-donation-top-service"),
                ("largest_name", "var-donation-largest-name"),
                ("largest_amount", "var-donation-largest-amount"),
                ("largest_currency", "var-donation-largest-currency"),
                ("largest_service", "var-donation-largest-service"),
                ("largest_message", "var-donation-largest-message"),
            ],
            move || {
                let d = &session.0.lock().unwrap().donations;
                let (top, largest) = d.leaders.selected();
                Some([
                    d.name.clone(),
                    d.amount.clone(),
                    d.currency.clone(),
                    d.message.clone(),
                    d.service.into(),
                    d.count.to_string(),
                    top.name,
                    top.amount,
                    top.currency,
                    top.service.into(),
                    largest.name,
                    largest.amount,
                    largest.currency,
                    largest.service.into(),
                    largest.message,
                ])
            },
        )
    }

    pub fn channel(&self, room: String, login: String, channel: Option<Channel>) {
        let mut s = self.0.lock().unwrap();
        if (!room.is_empty() && !s.room.is_empty() && s.room != room)
            || (!login.is_empty() && !s.owner.is_empty() && s.owner != login)
        {
            *s = Counts {
                donations: std::mem::take(&mut s.donations),
                ..Default::default()
            };
        }
        if !room.is_empty() {
            s.room = room;
        }
        if !login.is_empty() {
            s.owner.clone_from(&login);
        }
        s.login = login;
        s.channel = channel.unwrap_or_default();
        s.peak = s.peak.max(s.channel.viewers.unwrap_or_default());
    }

    pub fn record(&self, e: &Event) {
        if !matches!(e.provider, Provider::Chat | Provider::Twitch) {
            self.0.lock().unwrap().donations.record(e);
            return;
        }
        let mut s = self.0.lock().unwrap();
        if s.room.is_empty() && !e.chatter.channel.is_empty() {
            s.room.clone_from(&e.chatter.channel);
        }
        if (e.provider == Provider::Chat && !s.room.is_empty() && s.room != e.chatter.channel)
            || !s.seen.accept(e)
        {
            return;
        }
        match e.kind {
            Kind::Chat => {
                s.chat.add(e, 1);
                s.message.clone_from(&e.message);
            }
            Kind::Bits => s.bits.add(e, e.amount as u64),
            Kind::Gift => s.gifts.add(e, e.amount as u64),
            Kind::Sub => {
                s.subs += 1;
                s.last_sub.clone_from(&e.name);
                s.months = e.resub.max(1);
            }
            Kind::Donation => {}
        }
    }

    pub fn reset(&self) {
        self.0.lock().unwrap().reset();
    }

    pub fn controls(&self, ui: &mut eframe::egui::Ui, lang: &crate::I18n) {
        let mut s = self.0.lock().unwrap();
        ui.horizontal_wrapped(|ui| {
            for (key, n) in [
                ("viewers", num(s.channel.viewers)),
                ("peak-viewers", s.peak.to_string()),
                ("messages", s.chat.total.to_string()),
                ("bits", s.bits.total.to_string()),
                ("gifts", s.gifts.total.to_string()),
            ] {
                ui.label(format!("{}  {n}", lang.t(&format!("var-twitch-{key}"))));
            }
            let d = &s.donations;
            ui.label(format!("{}  {}", lang.t("stream-donation"), d.count));
            if d.count > 0 {
                ui.label(format!(
                    "{}  {}  {} {}",
                    lang.t("var-donation-name"),
                    d.name,
                    d.amount,
                    d.currency
                ));
            }
            if ui.small_button(lang.t("stream-session-reset")).clicked() {
                s.reset();
            }
        });
        s.donations.leaders.controls(ui, lang);
    }
}

#[test]
fn disarmed_donations_track_both_services_without_replays_or_twitch_relays() {
    let mut alerts = super::Alerts::new(Default::default());
    let mut registry = Registry::default();
    alerts.register(&mut registry).unwrap();
    let text = registry.variables.compile(concat!(
        "{donation.name}|{donation.amount}|{donation.currency}|{donation.message}|",
        "{donation.service}|{donation.count}|{twitch.subs}"
    ));
    let snapshot = super::Snapshot::default();
    alerts.session.channel("1".into(), "first".into(), None);
    let mut tip = pixel_stream::sample(Provider::StreamElements, Kind::Donation);
    tip.event_id = "1".into();
    tip.amount = 2.75;
    tip.currency = "GBP".into();
    tip.message = "Hi {twitch.subs}".into();
    assert_eq!(text.render(100), "|||||0|0");
    alerts.receive(tip.clone(), &snapshot);
    alerts.receive(tip.clone(), &snapshot);
    let mut mirror = tip.clone();
    mirror.provider = Provider::Tipeee;
    mirror.event_id = "mirror".into();
    alerts.receive(mirror, &snapshot);
    alerts.receive(pixel_stream::sample(Provider::Tipeee, Kind::Sub), &snapshot);
    alerts.session.channel("2".into(), "next".into(), None);
    assert_eq!(
        text.render(100),
        "Alex|2.75|GBP|Hi {twitch.subs}|StreamElements|1|0"
    );
    let mut next = pixel_stream::sample(Provider::Tipeee, Kind::Donation);
    next.event_id = "1".into();
    next.name = "Jo".into();
    next.message.clear();
    alerts.receive(next.clone(), &snapshot);
    assert_eq!(text.render(100), "Jo|10.00|EUR||TipeeeStream|2|0");
    assert!(alerts.pending.is_empty());
    alerts.reset_session();
    alerts.receive(tip, &snapshot);
    alerts.receive(next, &snapshot);
    assert_eq!(text.render(100), "|||||0|0");
}

#[test]
fn guest_chat_during_authorization_does_not_follow_the_next_account() {
    let session = Session::default();
    let mut reg = Registry::default();
    session.register(&mut reg).unwrap();
    let t = reg
        .variables
        .compile("{twitch.channel}/{twitch.messages}/{twitch.message}");
    let mut e = pixel_stream::sample(Provider::Chat, Kind::Chat);
    e.chatter.channel = "10".into();
    session.record(&e);
    session.channel("10".into(), "guest".into(), None);
    assert_eq!(t.render(100), "guest/1/Hello!");
    session.channel("12".into(), "owner".into(), None);
    session.record(&e);
    assert_eq!(t.render(100), "owner/0/");
}

#[test]
fn templates_track_channel_peaks_and_session_totals_until_reset() {
    let session = Session::default();
    let mut reg = Registry::default();
    session.register(&mut reg).unwrap();
    let t = reg.variables.compile(concat!(
        "{twitch.viewers}/{twitch.peak_viewers} {twitch.bits} ",
        "{twitch.top_cheerer} {twitch.top_bits} {twitch.highest_cheer}"
    ));
    let update = |id: &str, n| {
        session.channel(
            id.into(),
            "channel".into(),
            Some(Channel {
                viewers: Some(n),
                ..Default::default()
            }),
        )
    };
    update("2", 80);
    for (name, amount) in [("Jo", 15.), ("Sam", 20.), ("Jo", 10.), ("Anonymous", 100.)] {
        let mut e = pixel_stream::sample(Provider::Twitch, Kind::Bits);
        e.name = name.into();
        e.amount = amount;
        session.record(&e);
    }
    update("2", 42);
    assert_eq!(t.render(100), "42/80 145 Jo 25 100");
    session.reset();
    assert_eq!(t.render(100), "42/42 0  0 0");
    session.record(&pixel_stream::sample(Provider::Twitch, Kind::Bits));
    update("3", 5);
    assert_eq!(t.render(100), "5/5 0  0 0");
}

#[test]
fn session_reset_keeps_channel_and_rejects_replayed_events() {
    let session = Session::default();
    let mut reg = Registry::default();
    session.register(&mut reg).unwrap();
    session.channel("42".into(), "channel".into(), None);
    let text = reg
        .variables
        .compile("{twitch.channel}/{twitch.messages}/{twitch.message}");
    let mut event = pixel_stream::sample(Provider::Twitch, Kind::Chat);
    event.event_id = "first".into();
    session.record(&event);
    assert_eq!(text.render(100), "channel/1/Hello!");
    session.reset();
    session.record(&event);
    assert_eq!(text.render(100), "channel/0/");
    event.event_id = "next".into();
    session.record(&event);
    assert_eq!(text.render(100), "channel/1/Hello!");
}
