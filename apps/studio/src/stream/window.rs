use super::rules::{kinds, route};
use super::{Alerts, Editor, I18n, Rule, default_rule, key, provider};
use eframe::egui::{self, Ui};
use pixel_stream::{Config, Feed, Kind, Provider, Status, sample};
use std::time::{Duration, Instant};

pub(super) const PROVIDERS: [Provider; 6] = [
    Provider::Twitch,
    Provider::Chat,
    Provider::Tipeee,
    Provider::StreamElements,
    Provider::YouTube,
    Provider::Streamlabs,
];

#[derive(Default)]
pub(super) struct Account {
    id: String,
    secret: String,
    token_type: String,
}

impl Account {
    fn connect(&mut self, source: Provider) -> Config {
        let id = self.id.trim().to_owned();
        let token = std::mem::take(&mut self.secret);
        match source {
            Provider::Chat => Config::Chat { channel: id },
            Provider::Twitch => Config::Twitch { client: id, token },
            Provider::Tipeee => Config::Tipeee { key: token },
            Provider::Streamlabs => Config::Streamlabs { token },
            Provider::YouTube => Config::YouTube {
                video: id,
                key: token,
            },
            Provider::StreamElements => Config::StreamElements {
                room: id,
                token,
                token_type: self.token_type.clone(),
            },
        }
    }
}

fn token_label(kind: &str) -> &'static str {
    match kind {
        "apikey" => "Overlay Token",
        "oauth2" => "OAuth 2",
        _ => "JWT Token",
    }
}

fn label(lang: &I18n, source: Provider) -> String {
    match source {
        Provider::Chat => lang.t("stream-public"),
        Provider::Twitch => "Twitch EventSub".into(),
        Provider::YouTube => "YouTube Live Chat".into(),
        _ => provider(source).into(),
    }
}

#[test]
fn restore_public_channel_only_populates_the_form() {
    let mut state = Alerts::new(Default::default());
    state.restore_chat("  #Example_TV  ");
    assert_eq!(state.accounts[&Provider::Chat].id, "example_tv");
    state.restore_chat("bad channel");
    assert_eq!(state.accounts[&Provider::Chat].id, "example_tv");
    assert!(state.feeds.is_empty() && !state.armed);
}

impl Alerts {
    pub fn restore_chat(&mut self, channel: &str) {
        if let Some(Config::Chat { channel }) = Config::public_chat(channel) {
            self.accounts.entry(Provider::Chat).or_default().id = channel;
        }
    }

    fn start_public_chat(&mut self, saved: &mut String) -> bool {
        let p = Provider::Chat;
        let account = self.accounts.entry(p).or_default();
        let Some(Config::Chat { channel }) = Config::public_chat(&account.id) else {
            return false;
        };
        account.id.clone_from(&channel);
        saved.clone_from(&channel);
        self.feeds.insert(p, Feed::start(Config::Chat { channel }));
        true
    }

    pub(super) fn stop_provider(&mut self, p: Provider) {
        if let Some(v) = self.vaults.get_mut(&p) {
            v.pending = None;
        }
        self.feeds.remove(&p);
        if matches!(p, Provider::Twitch | Provider::Chat) {
            self.session.channel(String::new(), String::new(), None);
        }
        self.pending.retain(|q| q.event.provider != p);
        self.senders.retain(|(source, _), sender| {
            if *source == p {
                sender.cancel_own();
            }
            *source != p
        });
        if self.feeds.is_empty() {
            self.armed = false;
        }
    }

    fn connections(&mut self, ui: &mut Ui, lang: &I18n, saved_chat: &mut String) {
        let t = |k| lang.t(k);
        ui.horizontal_wrapped(|ui| {
            for p in PROVIDERS {
                let name = label(lang, p);
                let name = if self.feeds.contains_key(&p) {
                    egui::RichText::new(name).color(crate::theme::accent(ui))
                } else {
                    name.into()
                };
                if ui.selectable_value(&mut self.source, p, name).changed() {
                    self.kind = kinds(p)[0];
                    self.notice = "";
                }
            }
        });
        let p = self.source;
        if p == Provider::Chat {
            ui.weak(t("stream-shared-chat"));
            ui.weak(t("deck-chat-saved"));
        }
        if p == Provider::StreamElements {
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("StreamElements", "https://streamelements.com/dashboard");
                ui.weak(t("stream-se-guide"));
            });
        }
        if p == Provider::Tipeee {
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("TipeeeStream", "https://www.tipeeestream.com/dashboard");
                ui.weak(t("stream-tipeee-guide"));
            });
        }
        if p == Provider::YouTube {
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to(
                    "YouTube Data API v3",
                    "https://console.cloud.google.com/apis/library/youtube.googleapis.com",
                );
                ui.weak(t("stream-yt-guide"));
            });
        }
        if p == Provider::Streamlabs {
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to(
                    "Streamlabs",
                    "https://streamlabs.com/dashboard#/settings/api-settings",
                );
                ui.weak(t("stream-sl-guide"));
            });
        }
        let busy = self.saved_account_ui(ui, lang, p);
        if let Some(feed) = self.feeds.get(&p) {
            let status = feed.status();
            ui.horizontal_wrapped(|ui| {
                ui.label(t(match status {
                    Status::Authorizing => "stream-authorizing",
                    Status::Expired => "stream-expired",
                    Status::Connecting => "stream-connecting",
                    Status::Connected => "stream-connected",
                    Status::PollingOnly => "stream-polling-only",
                    Status::Rejected if p == Provider::YouTube => "stream-yt-rejected",
                    Status::Rejected => "stream-rejected",
                    Status::Retrying => "stream-retry",
                    Status::Disconnected => "stream-offline",
                    Status::ChatOnly => "stream-chat-only",
                    Status::TipsOnly => "stream-tips-only",
                    Status::ChatAndTips => "stream-chat-tips",
                    Status::ActivitiesOnly => "stream-activities-only",
                }));
                if ui.button(t("stop")).clicked() {
                    self.stop_provider(p);
                }
            });
        } else if p != Provider::Twitch && !busy {
            let account = self.accounts.entry(p).or_default();
            if p == Provider::StreamElements && account.token_type.is_empty() {
                account.token_type = "apikey".into();
            }
            let mut connect_chat = false;
            ui.horizontal_wrapped(|ui| {
                let needs_id = !matches!(p, Provider::Tipeee | Provider::Streamlabs);
                if needs_id {
                    let hint = match p {
                        Provider::Chat => t("stream-channel"),
                        Provider::StreamElements => t("stream-room"),
                        Provider::YouTube => t("stream-video"),
                        _ => "Client ID".into(),
                    };
                    ui.add(
                        egui::TextEdit::singleline(&mut account.id)
                            .desired_width(160.)
                            .char_limit(if p == Provider::YouTube { 1024 } else { 128 })
                            .hint_text(hint),
                    );
                }
                if p == Provider::StreamElements {
                    egui::ComboBox::from_id_salt("token-type")
                        .width(120.)
                        .selected_text(token_label(&account.token_type))
                        .show_ui(ui, |ui| {
                            for ty in ["apikey", "jwt", "oauth2"] {
                                ui.selectable_value(
                                    &mut account.token_type,
                                    ty.into(),
                                    token_label(ty),
                                );
                            }
                        });
                }
                if p != Provider::Chat {
                    let hint = match p {
                        Provider::Tipeee | Provider::YouTube => t("stream-key"),
                        Provider::Streamlabs => "Socket API Token".into(),
                        _ => t("stream-token"),
                    };
                    super::twitch::secret(ui, p, &mut account.secret, hint);
                    if pixel_stream::accounts::temporary(p, &account.secret) {
                        ui.weak(t("stream-temporary"));
                    } else if let Some(v) = self.vaults.get_mut(&p) {
                        ui.checkbox(&mut v.remember, t("stream-remember"))
                            .on_hover_text(t("stream-vault"));
                    }
                }
                let ready = if p == Provider::Chat {
                    Config::public_chat(&account.id).is_some()
                } else {
                    (!needs_id || !account.id.trim().is_empty())
                        && !account.secret.trim().is_empty()
                };
                if ui
                    .add_enabled(ready, egui::Button::new(t("stream-connect")))
                    .clicked()
                {
                    if p == Provider::Chat {
                        connect_chat = true;
                        return;
                    }
                    let temporary = pixel_stream::accounts::temporary(p, &account.secret);
                    let config = account.connect(p);
                    if let Some(v) = self.vaults.get_mut(&p) {
                        v.pending = (v.remember && !temporary).then(|| config.clone());
                    }
                    self.feeds.insert(p, Feed::start(config));
                }
            });
            if connect_chat {
                self.start_public_chat(saved_chat);
            }
        }
        if p == Provider::Twitch {
            self.twitch_ui(ui, lang);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut self.armed, t("stream-arm")).changed() {
                self.set_armed(self.armed);
            }
            if !self.pending.is_empty() {
                ui.label(format!("{}  {}", t("stream-waiting"), self.pending.len()));
            }
        });
    }
}

fn style(
    ui: &mut Ui,
    lang: &I18n,
    source: Provider,
    kind: Kind,
    rule: &mut Rule,
    icons: &super::EventIcons,
) {
    let t = |k| lang.t(k);
    let draft = egui::Id::new(("stream-template", route(source, kind)));
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut rule.enabled, t("stream-enable"));
        if kind == Kind::Chat {
            ui.add(
                egui::TextEdit::singleline(&mut rule.prefix)
                    .hint_text(t("stream-prefix"))
                    .char_limit(100)
                    .desired_width(140.),
            );
        } else {
            ui.label(t("stream-min"));
            ui.add(
                egui::DragValue::new(&mut rule.min)
                    .range(0.0..=1e9)
                    .speed(0.1),
            );
        }
        ui.label(t("duration"));
        ui.add(
            egui::DragValue::new(&mut rule.duration)
                .range(1..=10)
                .suffix(" s"),
        );
        if ui.small_button(t("slot-delay-reset")).clicked() {
            crate::alert_template::discard(ui, draft);
            *rule = Rule {
                priority: rule.priority,
                ..default_rule(lang, kind)
            }
        }
    });
    super::template::editor(ui, draft, lang, icons, &mut rule.template, kind);
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut rule.native, false, t("live-built-in"));
        ui.selectable_value(&mut rule.native, true, t("live-panel-text"));
        if rule.native {
            let mut repeat = rule
                .lettering
                .get("repeat")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if ui
                .checkbox(&mut repeat, t("sources-repeat"))
                .on_hover_text(t("stream-native-repeat"))
                .changed()
            {
                rule.lettering.insert("repeat".into(), repeat.into());
            }
        }
        ui.allocate_ui(egui::vec2(110., 25.), |ui| {
            crate::inspector::edit_color(ui, lang, &mut rule.color);
        });
    });
    if rule.lettering.get("repeat").is_some_and(|v| v == false) {
        ui.checkbox(&mut rule.fit_pass, t("stream-fit-pass"))
            .on_hover_text(t("stream-fit-tip"));
    }
    if kind == Kind::Chat && !rule.native {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut rule.viewer_colors, t("stream-name-color"));
            ui.checkbox(&mut rule.moderators, t("stream-mod"));
            ui.checkbox(&mut rule.subscribers, t("stream-sub-icon"));
        });
        if source != Provider::YouTube {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut rule.twitch_emotes, t("stream-emotes"));
                ui.checkbox(&mut rule.third_party, t("stream-third"))
                    .on_hover_text(t("stream-emotes-tip"));
            });
        }
    }
}

impl Alerts {
    pub fn finish_frame(&mut self) {
        if !std::mem::take(&mut self.visible) {
            self.rehearsal = None;
            self.twitch.manual.clear();
            for a in self.accounts.values_mut() {
                a.secret.clear();
            }
        }
    }
}

#[test]
fn leaving_stream_tab_clears_unsent_tokens_only() {
    let mut alerts = Alerts::new(Default::default());
    alerts.visible = true;
    alerts.twitch.manual = "draft".into();
    alerts.accounts.entry(Provider::Tipeee).or_default().secret = "draft".into();
    alerts.sample_name = "Sam".into();
    alerts.finish_frame();
    assert_eq!(alerts.twitch.manual, "draft");
    alerts.finish_frame();
    assert!(alerts.twitch.manual.is_empty());
    assert!(alerts.accounts[&Provider::Tipeee].secret.is_empty());
    assert_eq!(alerts.sample_name, "Sam");
}

impl Editor {
    pub fn connect_public_chat(&mut self) -> bool {
        let state = &mut self.stream;
        if let Some(feed) = state.feeds.get(&Provider::Chat)
            && !matches!(
                feed.status(),
                Status::Disconnected | Status::Rejected | Status::Expired
            )
        {
            return true;
        }
        let mut channel = self.settings.defaults.public_chat.clone();
        if Config::public_chat(&channel).is_none() {
            state.source = Provider::Chat;
            state.kind = Kind::Chat;
            self.focus = Some(crate::Tab::Stream);
            self.message = self.lang.t("deck-chat-setup");
            return false;
        }
        state.restore_chat(&channel);
        state.start_public_chat(&mut channel)
    }

    pub fn stream_ui(&mut self, ui: &mut Ui) {
        self.stream.visible = true;
        let channel = &mut self.settings.defaults.public_chat;
        let previous = channel.clone();
        self.stream.connections(ui, &self.lang, channel);
        if *channel != previous {
            self.settings.mark_dirty();
        }
        ui.collapsing(self.lang.t("stream-session-heading"), |ui| {
            self.stream.session.controls(ui, &self.lang)
        });
        ui.separator();
        if ui.available_width() >= 800. {
            ui.columns(2, |cols| {
                self.stream_rules(&mut cols[0]);
                self.stream_preview(&mut cols[1]);
            });
        } else {
            self.stream_rules(ui);
            ui.separator();
            self.stream_preview(ui);
        }
    }

    fn stream_rules(&mut self, ui: &mut Ui) {
        let state = &mut self.stream;
        let lang = &self.lang;
        ui.horizontal_wrapped(|ui| {
            for &kind in kinds(state.source) {
                if ui
                    .selectable_value(
                        &mut state.kind,
                        kind,
                        lang.t(&format!("stream-{}", key(kind))),
                    )
                    .changed()
                {
                    state.notice = ""
                }
            }
        });
        let kind = state.kind;
        let rule = state
            .rules
            .entry(route(state.source, kind))
            .or_insert_with(|| default_rule(lang, kind));
        let previous = rule.policy;
        let mut video = None;
        ui.push_id(route(state.source, kind), |ui| {
            style(
                ui,
                lang,
                state.source,
                kind,
                rule,
                self.live_match.options.icons(),
            );
            ui.collapsing(lang.t("stream-routing"), |ui| {
                video = rule.routing(ui, lang, &self.doc);
            });
            if !rule.native {
                ui.collapsing(lang.t("stream-type"), |ui| {
                    let mut settings = rule.text_settings(&self.registry);
                    let previous = settings.clone();
                    crate::inspector::alert_text(ui, lang, &self.registry, &mut settings);
                    if previous != settings {
                        rule.speed = settings["speed"].as_u64().unwrap_or(23) as u16;
                        if let Some(fields) = settings.as_object_mut() {
                            fields.remove("speed");
                            fields.remove("color");
                            rule.lettering = std::mem::take(fields).into_iter().collect();
                        }
                    }
                });
            }
        });
        if previous != rule.policy {
            for (&(source, event), sender) in &state.senders {
                if event == Some(kind) && route(source, kind) == route(state.source, kind) {
                    sender.clear_pending();
                }
            }
        }
        if let Some(path) = video {
            let target = crate::video::Target::Intro(Box::new(state.intro_target()));
            self.import_media(vec![path], target);
        }
    }

    fn stream_preview(&mut self, ui: &mut Ui) {
        let state = &mut self.stream;
        let t = |k| self.lang.t(k);
        ui.strong(t("preview"));
        let mut e = sample(state.source, state.kind);
        if let Some((_, previous, _)) = &state.sample_key {
            e.received_at = previous.received_at;
        }
        if e.kind == Kind::Chat && state.source != Provider::YouTube {
            e.message = "Hi Kappa".into();
            e.chatter.channel = state
                .feeds
                .get(&state.source)
                .map(Feed::room)
                .unwrap_or_default();
            e.chatter.emotes.push(("Kappa".into(), "25".into()));
        }
        ui.collapsing(t("stream-sample"), |ui| {
            for (label, field, fallback, limit) in [
                ("name", &mut state.sample_name, &e.name, 80),
                (
                    "stream-sample-message",
                    &mut state.sample_message,
                    &e.message,
                    450,
                ),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.label(t(label));
                    ui.add(
                        egui::TextEdit::singleline(field)
                            .hint_text(fallback)
                            .char_limit(limit),
                    );
                });
            }
            if e.kind == Kind::Chat {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut state.sample_mod, t("stream-sample-mod"));
                    ui.checkbox(&mut state.sample_sub, t("stream-sample-sub"));
                });
            }
        });
        e.chatter.moderator = state.sample_mod;
        e.chatter.subscriber = state.sample_sub;
        if !state.sample_name.trim().is_empty() {
            e.name = state.sample_name.trim().to_owned();
        }
        if !state.sample_message.trim().is_empty() {
            e.message = state.sample_message.trim().to_owned();
        }
        let rule = &state.rules[&route(state.source, state.kind)];
        let size = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
        let icons = self.live_match.options.icons();
        let changed = *icons != state.sample_icons
            || state
                .sample_key
                .as_ref()
                .is_none_or(|(prev, event, dims)| prev != rule || event != &e || *dims != size);
        if changed {
            state.rehearsal = None;
        }
        if changed || state.retry_preview.is_some_and(|at| Instant::now() >= at) {
            let Some((alert, pending)) =
                rule.prepare(&e, &self.registry, &mut state.emotes, size, icons)
            else {
                ui.colored_label(ui.visuals().warn_fg_color, t("stream-invalid"));
                return;
            };
            state.sample_key = Some((rule.clone(), e.clone(), size));
            state.sample_icons.clone_from(icons);
            state.sample_duration = alert.duration_ms;
            state.retry_preview = pending.then(|| Instant::now() + Duration::from_millis(150));
            if state
                .preview
                .as_ref()
                .is_none_or(|(scene, prepared, _)| *scene != alert.scene || prepared.size() != size)
            {
                state.preview = alert
                    .scene
                    .prepare(&self.registry, size)
                    .ok()
                    .map(|p| (alert.scene, p, Instant::now()));
            }
        }
        if state.retry_preview.is_some() {
            ui.weak(t("stream-emote-loading"));
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
        let duration = state.sample_duration;
        if duration != u64::from(rule.duration) * 1000 {
            ui.weak(format!(
                "{}  {:.2} s",
                t("duration"),
                duration as f64 / 1000.
            ));
        }
        if let Some((sample, scene, clock)) = &state.preview {
            if rule.native
                && sample
                    .layers
                    .first()
                    .is_some_and(|layer| layer.settings.get("_runs").is_some())
            {
                ui.weak(t("stream-inline-rendered"));
            }
            if rule.opening != super::intro::Intro::None {
                let active = state.rehearsal.as_ref().is_some_and(|p| p.status().playing);
                if ui
                    .button(t(if active { "stop" } else { "stream-rehearse" }))
                    .clicked()
                {
                    if active {
                        state.rehearsal = None;
                    } else {
                        let player = pixel_show::playback::Playback::new(self.registry.clone());
                        let batch = rule.sequence(super::Interrupt {
                            scene: sample.clone(),
                            duration_ms: duration,
                            slot: None,
                        });
                        if player
                            .play_schedule(self.doc.clone(), batch, vec![], None)
                            .is_ok()
                        {
                            state.rehearsal = Some(player);
                        } else {
                            state.notice = "stream-missing";
                        }
                    }
                }
            }
            let rehearsal = state.rehearsal.as_ref().map(|p| p.status());
            if let Some(error) = rehearsal.as_ref().and_then(|s| s.error.as_ref()) {
                ui.colored_label(ui.visuals().warn_fg_color, error);
            }
            scene.render(
                clock.elapsed().as_millis() as u64 % duration,
                &mut state.canvas,
            );
            let dims = egui::vec2(size.0 as f32, size.1 as f32);
            let scale = ((ui.available_width() - 12.).max(1.) / dims.x).min(148. / dims.y);
            let (area, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), dims.y * scale + 12.),
                egui::Sense::hover(),
            );
            state.leds.spacing = self.preview.leds.spacing;
            state.leds.draw(
                &ui.painter_at(area),
                egui::Rect::from_center_size(area.center(), dims * scale),
                size.0 as usize,
                rehearsal
                    .as_ref()
                    .filter(|s| s.playing && s.size == size)
                    .map_or(&state.canvas.rgb, |s| s.frame.as_slice()),
            );
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        let s = &self.snapshot;
        let ready = state.preview.is_some()
            && s.playing
            && !s.paused
            && !s.uploading
            && (s.event.is_none() || s.live_scene);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    ready,
                    egui::Button::new(t(if self.devices.live {
                        "stream-test-led"
                    } else {
                        "stream-test"
                    })),
                )
                .clicked()
            {
                let alert = super::Interrupt {
                    scene: state.preview.as_ref().unwrap().0.clone(),
                    duration_ms: duration,
                    slot: None,
                };
                e.received_at = Instant::now();
                state.dispatch(&e, alert, &self.player, s.playback_id);
            }
            if !state.notice.is_empty() {
                ui.weak(t(state.notice));
            }
        });
        ui.separator();
        ui.strong(t("stream-recent"));
        if state.recent.is_empty() {
            ui.weak(t("stream-empty"));
        }
        state.recent_ui(ui);
    }
}
