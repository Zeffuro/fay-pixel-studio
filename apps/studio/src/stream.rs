mod accounts;
mod deck;
#[cfg(test)]
mod expiry;
mod idle;
mod intro;
mod order;
mod queue;
mod recent;
mod rich;
mod rules;
mod session;
mod simulation;
pub(crate) use simulation::StreamSample;
mod template;
mod twitch;
mod window;
use crate::football::feed::EventIcons;
use crate::{Editor, I18n, preview::led::Leds};
use eframe::egui;
pub(crate) use idle::IdleRequest;
pub(crate) use intro::IntroTarget;
use pixel_core::{Canvas, PreparedScene, Scene};
use pixel_show::playback::history::{Decision, History, Ticket};
use pixel_show::playback::{EnqueueResult, Interrupt, Playback, Snapshot};
use pixel_stream::{Event, Feed, Kind, Provider, Router};
use pixel_timeline::AlertPolicy;
pub(crate) use rules::Rules;
use rules::{Rule, key, provider, route};
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

struct Queued {
    ticket: Ticket,
    event: Event,
    playback: u64,
    lifetime: Duration,
    wait: bool,
    retry: bool,
    policy: AlertPolicy,
    priority: u8,
}

impl Rule {
    fn lifetime(&self) -> Duration {
        match self.expiry {
            0 => Duration::MAX,
            seconds => Duration::from_secs(u64::from(seconds.min(3600))),
        }
    }

    fn remaining(&self, event: &Event) -> Duration {
        self.lifetime().saturating_sub(event.received_at.elapsed())
    }
}

pub(crate) struct Alerts {
    pub(crate) history: History,
    session: session::Session,
    emotes: pixel_stream::emotes::Emotes,
    sample_mod: bool,
    sample_sub: bool,
    sample_key: Option<(Rule, Event, (u32, u32))>,
    sample_icons: EventIcons,
    sample_duration: u64,
    retry_preview: Option<Instant>,
    twitch: twitch::Login,
    visible: bool,
    sample_name: String,
    sample_message: String,
    pub rules: Rules,
    feeds: BTreeMap<Provider, Feed>,
    senders: BTreeMap<(Provider, Option<Kind>), pixel_show::playback::InterruptSender>,
    accept_after: Instant,
    accounts: BTreeMap<Provider, window::Account>,
    vaults: BTreeMap<Provider, accounts::Vault>,
    armed: bool,
    source: Provider,
    kind: Kind,
    router: Router,
    pending: VecDeque<Queued>,
    recent: VecDeque<Event>,
    icons: recent::Icons,
    output_router: Router,
    previous: (u64, usize, u64, u64, bool),
    was_playing: bool,
    allowed: pixel_show::schedule::Sources,
    last_dispatch: Option<Instant>,
    preview: Option<(Scene, PreparedScene, Instant)>,
    rehearsal: Option<pixel_show::playback::Playback>,
    leds: Leds,
    canvas: Canvas,
    notice: &'static str,
}

impl Alerts {
    pub fn reset_session(&self) {
        self.session.reset();
    }

    pub fn register(&self, registry: &mut pixel_core::Registry) -> anyhow::Result<()> {
        self.session.register(registry)
    }

    pub fn new(mut rules: Rules) -> Self {
        rules::migrate(&mut rules);
        Self {
            history: Default::default(),
            session: Default::default(),
            emotes: Default::default(),
            sample_mod: true,
            sample_sub: true,
            sample_key: None,
            sample_icons: EventIcons::default(),
            sample_duration: 1000,
            retry_preview: None,
            twitch: Default::default(),
            visible: false,
            sample_name: String::new(),
            sample_message: String::new(),
            rules,
            feeds: Default::default(),
            accounts: Default::default(),
            vaults: Default::default(),
            armed: false,
            senders: Default::default(),
            accept_after: Instant::now(),
            source: Provider::Twitch,
            kind: Kind::Chat,
            router: Default::default(),
            pending: VecDeque::new(),
            recent: VecDeque::new(),
            icons: Default::default(),
            output_router: Default::default(),
            previous: Default::default(),
            was_playing: false,
            allowed: Default::default(),
            last_dispatch: None,
            preview: None,
            rehearsal: None,
            leds: Default::default(),
            canvas: Default::default(),
            notice: "",
        }
    }

    pub fn reset_output(&mut self) {
        self.set_armed(false);
    }

    pub(crate) fn cancel_pending_output(&mut self) {
        self.pending.clear();
        self.accept_after = Instant::now();
    }

    fn set_armed(&mut self, enabled: bool) {
        self.armed = enabled;
        if enabled {
            self.cancel_pending_output();
        } else {
            self.stop_stream_alerts();
        }
    }

    fn stop_stream_alerts(&mut self) {
        self.cancel_pending_output();
        for sender in self.senders.values() {
            sender.cancel_own();
        }
    }

    #[cfg(test)]
    fn receive(&mut self, e: Event, snapshot: &Snapshot) {
        self.receive_live(e, snapshot, false);
    }

    fn dispatch(&mut self, e: &Event, alert: Interrupt, player: &Playback, id: u64) {
        let rule = &self.rules[&route(e.provider, e.kind)];
        let batch = rule.sequence(alert);
        let sender = self
            .senders
            .entry((e.provider, None))
            .or_insert_with(|| player.interrupts());
        self.notice = if sender.enqueue(id, batch, rule.priority, rule.remaining(e)) {
            self.last_dispatch = Some(Instant::now());
            "stream-queued"
        } else {
            "quick-busy"
        };
    }
}

fn policy_applies(policy: AlertPolicy, snapshot: &Snapshot) -> bool {
    if snapshot.blanked {
        return false;
    }
    match policy {
        AlertPolicy::IgnoreDuringPlayback => !snapshot.playing,
        AlertPolicy::Interrupt | AlertPolicy::WaitForCue => snapshot.playing,
    }
}

fn allowed(sources: &pixel_show::schedule::Sources, provider: Provider) -> bool {
    match provider {
        Provider::Twitch | Provider::Chat => sources.twitch,
        Provider::Tipeee => sources.tipeee,
        Provider::StreamElements => sources.streamelements,
        Provider::YouTube => sources.youtube,
        Provider::Streamlabs => sources.streamlabs,
    }
}

impl Editor {
    pub fn poll_stream(&mut self, ctx: &egui::Context) {
        let sources = self.alert_sources();
        let idle_blocked =
            !self.snapshot.playing && (self.busy() || self.closing || self.player.status().playing);
        let state = &mut self.stream;
        if state.allowed != sources {
            state.allowed = sources;
            state.pending.retain(|q| {
                let keep = allowed(&state.allowed, q.event.provider);
                if !keep {
                    q.ticket.set(Decision::Skipped("history-filtered"));
                }
                keep
            });
            for (&(provider, kind), sender) in &state.senders {
                if kind.is_some() && !allowed(&state.allowed, provider) {
                    sender.cancel_own()
                }
            }
        }
        state.twitch_storage(ctx);
        state.poll_accounts(ctx);
        if let Some(feed) = state
            .feeds
            .get(&Provider::Twitch)
            .filter(|feed| !feed.room().is_empty())
        {
            let current = (feed.status() == pixel_stream::Status::Connected)
                .then(|| feed.channel())
                .flatten();
            state.session.channel(feed.room(), feed.identity(), current);
        } else if let Some(feed) = state.feeds.get(&Provider::Chat) {
            state.session.channel(feed.room(), feed.identity(), None);
        }
        if state.feeds.is_empty() && state.pending.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(150));
        if self.snapshot.playback_id != state.previous.0
            || (state.was_playing && !self.snapshot.playing)
        {
            state.accept_after = Instant::now();
        }
        state.was_playing = self.snapshot.playing;
        let match_live = state.armed
            && state
                .rules
                .values()
                .any(|r| r.enabled && r.hold_during_match)
            && self.live_match.match_active();
        for provider in window::PROVIDERS {
            for _ in 0..16 {
                let Some(event) = state.feeds.get(&provider).and_then(Feed::try_recv) else {
                    break;
                };
                state.receive_live(event, &self.snapshot, match_live);
            }
        }
        for (&(p, kind), sender) in &state.senders {
            let Some(kind) = kind else { continue };
            match state.rules.get(&route(p, kind)) {
                Some(r) if r.enabled => sender.hold_pending(match_live && r.hold_during_match),
                _ => sender.clear_pending(),
            }
        }
        if idle_blocked || self.closing || self.snapshot.blanked {
            state.cancel_pending_output();
            return;
        }
        if let Some(index) = state.next_index(&self.snapshot, match_live) {
            let e = &state.pending[index].event;
            let size = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
            if let Some((alert, _)) = state.rules[&route(e.provider, e.kind)].prepare(
                e,
                &self.registry,
                &mut state.emotes,
                size,
                self.live_match.options.icons(),
            ) {
                if self.snapshot.playing {
                    state.enqueue_live(index, alert, &self.player);
                } else {
                    let q = state.pending.remove(index).unwrap();
                    self.idle_stream(q.event, alert, q.ticket);
                }
            } else {
                state
                    .pending
                    .remove(index)
                    .unwrap()
                    .ticket
                    .set(Decision::Failed);
                state.notice = "stream-invalid";
            }
        }
    }
}

pub(crate) fn visit_styles(lang: &I18n, rules: &mut Rules, mut visit: impl FnMut(&str, &mut Rule)) {
    for service in [
        Provider::Twitch,
        Provider::Tipeee,
        Provider::StreamElements,
        Provider::Streamlabs,
        Provider::YouTube,
    ] {
        for &kind in rules::kinds(service) {
            let id = route(service, kind);
            visit(
                &id,
                rules
                    .entry(id.clone())
                    .or_insert_with(|| default_rule(lang, kind)),
            );
        }
    }
}

fn default_rule(lang: &I18n, kind: Kind) -> Rule {
    Rule {
        fit_pass: true,
        priority: if kind == Kind::Chat { 1 } else { 5 },
        template: lang.t(&format!("stream-format-{}", key(kind))),
        ..Default::default()
    }
}

#[test]
fn localized_rules_render_and_persist_intro_scenes() -> anyhow::Result<()> {
    use crate::i18n::Language;
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    for language in Language::ALL {
        let lang = I18n::new(language);
        for kind in [
            Kind::Chat,
            Kind::Sub,
            Kind::Gift,
            Kind::Bits,
            Kind::Donation,
        ] {
            let mut rule = Rule {
                third_party: false,
                ..default_rule(&lang, kind)
            };
            let e = pixel_stream::sample(Provider::Twitch, kind);
            let text = rule.text(&e).unwrap();
            assert!(text.contains(&e.name), "{text}");
            let alert = rule.alert(&e, &registry).unwrap();
            alert.scene.prepare(&registry, (64, 16))?;
            rule.opening = intro::Intro::Scene(alert.scene);
            let saved = ron::to_string(&rule)?;
            assert!(rule == ron::from_str::<Rule>(&saved)?);
        }
    }
    Ok(())
}

#[test]
fn mirrored_alerts_count_native_twitch_once_even_when_relay_arrives_first() {
    let mut state = Alerts::new(Default::default());
    let mut registry = pixel_core::Registry::default();
    state.register(&mut registry).unwrap();
    let field = registry.variables.compile("{twitch.bits}");
    for service in [Provider::StreamElements, Provider::Twitch, Provider::Twitch] {
        let mut event = pixel_stream::sample(service, Kind::Bits);
        event.event_id = "same".into();
        state.receive(event, &Snapshot::default());
    }
    assert_eq!(state.recent.len(), 1);
    assert_eq!(field.render(30), "100");
}

#[test]
fn legacy_settings_migrate_once_and_a_disabled_relay_cannot_mask_live_alerts() {
    let rule = Rule {
        enabled: true,
        template: "custom".into(),
        ..Default::default()
    };
    let mut state = Alerts::new([("bits".into(), rule)].into());
    let se = route(Provider::StreamElements, Kind::Bits);
    let twitch = route(Provider::Twitch, Kind::Bits);
    assert_eq!(state.rules[&se].template, "custom");
    state.rules.get_mut(&se).unwrap().enabled = false;
    state = Alerts::new(state.rules);
    assert!(!state.rules[&se].enabled && state.rules[&twitch].enabled);
    assert_eq!(
        route(Provider::Chat, Kind::Chat),
        route(Provider::Twitch, Kind::Chat)
    );
    assert_eq!(
        rules::kinds(Provider::Tipeee),
        [Kind::Donation, Kind::Sub, Kind::Gift, Kind::Bits]
    );
    assert!(
        !state
            .rules
            .contains_key(&route(Provider::Tipeee, Kind::Bits))
    );
    assert_eq!(rules::kinds(Provider::Chat), [Kind::Chat]);
    assert!(!rules::kinds(Provider::Twitch).contains(&Kind::Donation));
    state.set_armed(true);
    let status = Snapshot {
        playing: true,
        playback_id: 1,
        ..Default::default()
    };
    for service in [Provider::StreamElements, Provider::Twitch] {
        state.receive(pixel_stream::sample(service, Kind::Bits), &status);
    }
    assert_eq!(state.recent.len(), 1);
    assert_eq!(
        state.next(&status, false).unwrap().provider,
        Provider::Twitch
    );
}

#[test]
fn expired_bits_do_not_mask_a_fresh_relay() {
    let rule = Rule {
        enabled: true,
        expiry: 1,
        ..Default::default()
    };
    let mut state = Alerts::new([("bits".into(), rule)].into());
    state.set_armed(true);
    state.accept_after -= Duration::from_secs(5);
    let status = Snapshot {
        playing: true,
        playback_id: 1,
        ..Default::default()
    };
    let mut event = pixel_stream::sample(Provider::Twitch, Kind::Bits);
    event.received_at -= Duration::from_secs(2);
    state.receive(event, &status);
    assert!(state.pending.is_empty());
    assert_eq!(state.recent.len(), 1);
    state.receive(
        pixel_stream::sample(Provider::StreamElements, Kind::Bits),
        &status,
    );
    assert_eq!(
        state.next(&status, false).unwrap().provider,
        Provider::StreamElements
    );
}

#[test]
fn tipeee_gifts_and_cheers_have_distinct_styles_and_respect_relay_deduplication() {
    let lang = I18n::new(crate::i18n::Language::English);
    let mut state = Alerts::new(Default::default());
    let mut seen = Vec::new();
    visit_styles(&lang, &mut state.rules, |id, rule| {
        if id.starts_with("TipeeeStream.") {
            assert!(!rule.enabled);
            seen.push(id.to_owned());
        }
    });
    assert_eq!(
        seen,
        [
            "TipeeeStream.donation",
            "TipeeeStream.sub",
            "TipeeeStream.gift",
            "TipeeeStream.bits"
        ]
    );
    state.set_armed(true);
    let status = Snapshot {
        playing: true,
        playback_id: 1,
        ..Default::default()
    };
    for kind in [Kind::Gift, Kind::Bits] {
        for service in [Provider::Tipeee, Provider::Twitch] {
            let rule = state.rules.get_mut(&route(service, kind)).unwrap();
            rule.enabled = true;
            let event = pixel_stream::sample(service, kind);
            assert!(rule.text(&event).unwrap().contains(&event.name));
            state.receive(event, &status);
        }
        let next = state.next(&status, false).unwrap();
        assert_eq!((next.kind, next.provider), (kind, Provider::Tipeee));
        assert!(state.next(&status, false).is_none());
    }
}

#[test]
fn scheduled_boundary_releases_waiting_alerts_and_source_filters_preserve_history() {
    let mut state = Alerts::new(Default::default());
    state.armed = true;
    state.rules.insert(
        route(Provider::Twitch, Kind::Bits),
        Rule {
            enabled: true,
            policy: AlertPolicy::WaitForCue,
            ..Default::default()
        },
    );
    let mut s = Snapshot {
        playing: true,
        playback_id: 1,
        ..Default::default()
    };
    state.allowed.twitch = false;
    assert!(!allowed(&state.allowed, Provider::Chat));
    state.receive(pixel_stream::sample(Provider::Twitch, Kind::Bits), &s);
    assert_eq!(state.recent.len(), 1);
    assert!(state.pending.is_empty());
    state.allowed.twitch = true;
    state.receive(pixel_stream::sample(Provider::Twitch, Kind::Bits), &s);
    assert!(state.next(&s, false).is_none());
    s.schedule_cue = 1;
    s.schedule_pending = 1;
    assert!(state.next(&s, false).is_some());
    state.receive(pixel_stream::sample(Provider::Twitch, Kind::Bits), &s);
    assert!(state.next(&s, false).is_none());
    s.schedule_pending = 0;
    assert!(state.next(&s, false).is_some());
}

#[test]
fn alerts_received_before_arming_are_history_only() {
    let mut state = Alerts::new(Default::default());
    state.armed = true;
    state.rules.insert(
        route(Provider::Twitch, Kind::Bits),
        Rule {
            enabled: true,
            ..Default::default()
        },
    );
    let mut e = pixel_stream::sample(Provider::Twitch, Kind::Bits);
    e.received_at = state.accept_after - Duration::from_secs(1);
    state.receive(
        e,
        &Snapshot {
            playing: true,
            playback_id: 1,
            ..Default::default()
        },
    );
    assert_eq!(state.recent.len(), 1);
    assert!(state.pending.is_empty());
}

#[test]
fn blanked_output_keeps_chat_history_without_replaying_messages() {
    let mut state = Alerts::new(Default::default());
    state.armed = true;
    let mut status = Snapshot {
        playing: true,
        blanked: true,
        ..Default::default()
    };
    let rule = Rule {
        enabled: true,
        third_party: false,
        policy: AlertPolicy::Interrupt,
        ..Default::default()
    };
    state
        .rules
        .insert(route(Provider::Twitch, Kind::Chat), rule);
    state.receive(pixel_stream::sample(Provider::Twitch, Kind::Chat), &status);
    assert_eq!(state.recent.len(), 1);
    assert!(state.pending.is_empty());
    status.blanked = false;
    assert!(state.next(&status, false).is_none());
}

#[test]
fn financial_alerts_precede_chat_and_cannot_leak_to_another_show() {
    let mut state = Alerts::new(Default::default());
    state.armed = true;
    let mut status = Snapshot {
        playing: true,
        playback_id: 1,
        ..Default::default()
    };
    for kind in [Kind::Chat, Kind::Bits] {
        let r = Rule {
            enabled: true,
            third_party: false,
            priority: if kind == Kind::Chat { 1 } else { 5 },
            policy: if kind == Kind::Chat {
                AlertPolicy::WaitForCue
            } else {
                AlertPolicy::Interrupt
            },
            ..Default::default()
        };
        state.rules.insert(route(Provider::Twitch, kind), r);
        state.receive(pixel_stream::sample(Provider::Twitch, kind), &status);
    }
    assert_eq!(state.next(&status, false).unwrap().kind, Kind::Bits);
    assert!(state.next(&status, false).is_none());
    status.index = 1;
    assert_eq!(state.next(&status, false).unwrap().kind, Kind::Chat);
    state.receive(pixel_stream::sample(Provider::Twitch, Kind::Gift), &status);
    state.receive(pixel_stream::sample(Provider::Twitch, Kind::Chat), &status);
    assert_eq!(state.pending.len(), 1);
    status.playback_id += 1;
    assert!(state.next(&status, false).is_none());
    assert!(state.pending.is_empty());
}
