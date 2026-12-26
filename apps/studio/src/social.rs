use crate::{Editor, Tab, held::Request, i18n::I18n, inspector};
use eframe::egui::{self, Ui};
use pixel_core::{Descriptor, Field, Layer, Scene};
use pixel_stream::social::{Credentials, Error, Metric, Platform, Profile, Source};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use state::{Feed, Reading};

mod accounts;
mod metrics;
mod state;
use accounts::Vault;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    profile: Profile,
    auto: bool,
    cache: Option<Reading>,
    #[serde(default)]
    previous: Vec<Reading>,
    #[serde(default)]
    local_file: bool,
    #[serde(default)]
    login: Option<u64>,
    style: Value,
}

impl Entry {
    fn new(platform: Platform) -> Self {
        Self {
            profile: Profile::new(platform),
            auto: false,
            cache: None,
            previous: Vec::new(),
            local_file: false,
            login: None,
            style: Value::Null,
        }
    }

    fn hide_estimate(&self) -> bool {
        self.style["hide_estimate"] == true
    }

    fn settings(&self, source: &Descriptor) -> Value {
        let mut settings = source.defaults.clone();
        for field in &source.fields {
            if let Some(value) = self.style.get(field.key) {
                settings[field.key] = value.clone();
            }
        }
        settings["platform"] = self.profile.platform.name().into();
        settings
    }

    fn scene(&self, source: &Descriptor) -> Scene {
        Scene {
            name: self.profile.platform.name().into(),
            layers: vec![Layer::new("social", self.settings(source))],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Options([Entry; 4]);

impl Options {
    pub(crate) fn styles(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().map(|entry| &entry.style)
    }

    pub(crate) fn styles_mut(&mut self) -> impl Iterator<Item = &mut Value> {
        self.0.iter_mut().map(|entry| &mut entry.style)
    }
}

impl Default for Options {
    fn default() -> Self {
        Self(Platform::ALL.map(Entry::new))
    }
}

#[derive(Default)]
pub struct Social {
    selected: usize,
    feeds: [Feed; 4],
    drafts: [Option<Draft>; 4],
    vaults: Vec<Vault>,
    restored: [bool; 4],
}

struct Draft {
    profile: Profile,
    credentials: Credentials,
    edited_secret: bool,
}

impl Draft {
    fn new(entry: &Entry, feed: &Feed) -> Self {
        Self {
            profile: entry.profile.clone(),
            credentials: feed.credentials.clone(),
            edited_secret: false,
        }
    }

    fn apply(&mut self, entry: &mut Entry, feed: &mut Feed) -> bool {
        if self.edited_secret || entry.profile.source != self.profile.source {
            entry.login = None;
        }
        entry.profile = self.profile.clone();
        let changed = feed.sync(entry, std::mem::take(&mut self.edited_secret));
        feed.credentials = self.credentials.clone();
        changed
    }
}

impl Social {
    pub(crate) fn saving_accounts(&self) -> bool {
        self.vaults.iter().any(Vault::busy)
            || self
                .feeds
                .iter()
                .any(|feed| feed.save_on_success && feed.busy())
    }

    pub fn init_accounts(&mut self) {
        self.vaults = Vault::all();
    }

    pub fn configure(&mut self, platform: &str) {
        self.selected = Platform::ALL
            .iter()
            .position(|p| p.name() == platform)
            .unwrap_or_default();
    }
}

pub fn targets() -> Vec<(String, String)> {
    Platform::ALL
        .into_iter()
        .map(|p| (p.name().into(), p.name().into()))
        .collect()
}

fn label(metric: Metric) -> &'static str {
    match metric {
        Metric::Followers => "social-followers",
        Metric::Following => "social-following",
        Metric::Posts => "social-posts",
        Metric::Subscribers => "social-subscribers",
        Metric::Views => "social-views",
        Metric::Videos => "social-videos",
        Metric::Likes => "social-likes",
    }
}

fn message(error: Error) -> &'static str {
    match error {
        Error::Unavailable => "social-unavailable",
        Error::Account => "social-account-error",
        Error::Handle => "social-handle-error",
        Error::Credentials => "social-credentials-error",
        Error::Network => "social-network-error",
        Error::Rounded => "social-rounded",
        Error::File => "social-file-error",
    }
}

fn secret(ui: &mut Ui, id: &str, value: &mut String) -> bool {
    let mut field = egui::TextEdit::singleline(value)
        .id_salt(id)
        .desired_width(ui.available_width())
        .password(true)
        .char_limit(8192)
        .show(ui);
    field.state.clear_undoer();
    field.response.response.changed()
}

fn controls(
    ui: &mut Ui,
    lang: &I18n,
    entry: &mut Entry,
    feed: &mut Feed,
    draft: &mut Draft,
    vaults: &mut [Vault],
) -> bool {
    let p = &mut draft.profile;
    let platform = p.platform;
    ui.horizontal_wrapped(|ui| {
        for &metric in platform.metrics() {
            ui.selectable_value(&mut p.metric, metric, lang.t(label(metric)));
        }
    });
    let old_source = p.source;
    if platform.sources().len() > 1 {
        ui.horizontal_wrapped(|ui| {
            for &source in platform.sources() {
                let key = match source {
                    Source::Public => "social-public",
                    Source::Official => "social-official",
                    Source::Blade => "social-blade",
                };
                ui.selectable_value(&mut p.source, source, lang.t(key));
            }
        });
    }
    if old_source != p.source {
        draft.credentials = if p.source == entry.profile.source {
            feed.credentials.clone()
        } else {
            Credentials::default()
        };
        draft.edited_secret = false;
    }
    let mut read = false;
    ui.horizontal(|ui| {
        ui.label(lang.t("social-username"));
        let response = ui.add(
            egui::TextEdit::singleline(&mut p.username)
                .desired_width(ui.available_width())
                .hint_text("@…")
                .char_limit(31),
        );
        read = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    });
    if p.source == Source::Official && platform == Platform::Instagram {
        ui.horizontal(|ui| {
            ui.label(lang.t("social-account"));
            ui.add(
                egui::TextEdit::singleline(&mut p.account)
                    .desired_width(ui.available_width())
                    .char_limit(30),
            );
        });
    }
    if p.source == Source::Blade {
        ui.horizontal(|ui| {
            ui.label("Client ID");
            draft.edited_secret |= secret(ui, "blade-client", &mut draft.credentials.client);
        });
    }
    if p.source != Source::Public {
        ui.horizontal(|ui| {
            ui.label(lang.t("social-token"));
            let id = if p.source == Source::Official {
                "api-token"
            } else {
                "blade-token"
            };
            draft.edited_secret |= secret(ui, id, &mut draft.credentials.token);
        });
    }
    let hint = match p.source {
        Source::Public => match platform {
            Platform::YouTube => "social-youtube",
            Platform::Twitch => "social-twitch",
            Platform::Instagram => "social-instagram",
            Platform::TikTok if p.metric == Metric::Followers => "social-tiktok",
            Platform::TikTok => "social-tiktok-direct",
        },
        Source::Official if platform == Platform::Instagram => "social-graph",
        Source::Official => "social-tiktok-api",
        Source::Blade => "social-blade-hint",
    };
    ui.weak(lang.t(hint));
    let source = p.source;
    let mut changed = false;
    let mut remember = false;
    if let Some(v) = Vault::find(vaults, platform, source) {
        changed = v.controls(ui, lang, draft, entry, feed);
        remember = v.remember;
    } else if source != Source::Public {
        ui.weak(lang.t("social-session"));
    }
    let pending = draft.profile != entry.profile || draft.edited_secret;
    let mut file = None;
    if pending && entry.auto {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{}  @{}",
                lang.t("social-active"),
                entry.profile.username
            ));
            if ui.button(lang.t("social-stop")).clicked() {
                entry.auto = false;
                feed.cancel();
            }
        });
    }
    let offline = entry.local_file && source == Source::Public;
    if offline {
        read = false;
        ui.weak(lang.t("social-local"));
    }
    let mut auto = !pending && entry.auto;
    ui.horizontal_wrapped(|ui| {
        let key = match source {
            Source::Public => "social-auto-public",
            Source::Official => "social-auto-api",
            Source::Blade => "social-auto-blade",
        };
        if ui
            .add_enabled(
                !offline && (!feed.busy() || !pending),
                egui::Checkbox::new(&mut auto, lang.t(key)),
            )
            .changed()
        {
            if auto {
                if feed.busy() {
                    entry.auto = true;
                } else {
                    read = true;
                }
            } else {
                entry.auto = false;
                feed.cancel();
            }
        }
        if feed.busy() {
            ui.spinner();
            if ui.button(lang.t("social-stop")).clicked() {
                entry.auto = false;
                feed.cancel();
            }
        } else {
            read |= ui
                .button(lang.t(if offline {
                    "social-online"
                } else if pending {
                    "social-apply"
                } else {
                    "social-read"
                }))
                .clicked();
            if platform == Platform::Instagram
                && source == Source::Public
                && ui.button(lang.t("social-file")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("HTML", &["htm", "html"])
                    .pick_file()
            {
                file = Some(path);
            }
        }
    });
    if (read || file.is_some()) && !feed.busy() {
        changed |= draft.apply(entry, feed);
        entry.auto = auto && file.is_none();
        entry.local_file = file.is_some();
        feed.start(entry, file);
        feed.save_on_success = remember && feed.busy() && source != Source::Public;
    } else if pending && ui.small_button(lang.t("social-revert")).clicked() {
        *draft = Draft::new(entry, feed);
    }
    let mut hide = entry.hide_estimate();
    if platform == Platform::YouTube
        && ui
            .checkbox(&mut hide, lang.t("social-hide-estimate"))
            .on_hover_text(lang.t("social-estimate-hint"))
            .changed()
    {
        entry.style["hide_estimate"] = hide.into();
        changed = true;
    }
    if let Some(reading) = &feed.reading {
        ui.strong(reading.status(lang, hide));
    }
    if let Some(error) = feed.error {
        ui.label(lang.t(message(error)));
    }
    changed
}

fn style(ui: &mut Ui, lang: &I18n, registry: &pixel_core::Registry, entry: &mut Entry) {
    let Some(source) = registry.get("social") else {
        return;
    };
    let mut settings = entry.settings(source);
    let before = settings.clone();
    let mut defaults = source.defaults.clone();
    defaults["platform"] = entry.profile.platform.name().into();
    defaults["hide_estimate"] = entry.hide_estimate().into();
    let desc = Descriptor {
        id: source.id,
        title: source.title,
        defaults,
        prepare: source.prepare,
        fields: source
            .fields
            .iter()
            .filter(|f| !matches!(f.key, "platform" | "metric" | "hide_estimate"))
            .map(|f| Field {
                key: f.key,
                title: f.title,
                kind: f.kind,
            })
            .collect(),
    };
    inspector::settings(ui, lang, registry, &desc, &mut settings);
    if settings != before {
        entry.style = settings;
    }
}

impl Editor {
    fn sync_social(&mut self, i: usize) {
        let platform = Platform::ALL[i];
        let entry = &mut self.settings.defaults.social.0[i];
        if entry.profile.platform != platform {
            *entry = Entry::new(platform);
        }
        let feed = &mut self.social.feeds[i];
        if feed.sync(entry, false) {
            feed.publish(&self.counters, entry);
        }
    }

    pub fn show_social(&mut self, platform: &str) -> bool {
        let Some(i) = Platform::ALL.iter().position(|p| p.name() == platform) else {
            return false;
        };
        if self.busy() || self.snapshot.paused {
            return false;
        }
        self.sync_social(i);
        self.social.selected = i;
        let feed = &self.social.feeds[i];
        if !feed.ready() {
            self.settings.board = Some("social");
            self.focus = Some(Tab::Widgets);
            return false;
        }
        let Some((scene, _)) = self.social_widget() else {
            return false;
        };
        self.settings.board = Some("social");
        self.message.clear();
        self.present(Request { id: None, scene });
        self.message.is_empty()
    }

    pub fn poll_social(&mut self, ctx: &egui::Context) {
        for vault in &mut self.social.vaults {
            vault.poll(ctx);
        }
        for (i, p) in Platform::ALL.into_iter().enumerate() {
            self.sync_social(i);
            let entry = &mut self.settings.defaults.social.0[i];
            let mut vault = Vault::find(&mut self.social.vaults, p, entry.profile.source);
            if vault.as_ref().is_some_and(|v| v.busy()) {
                continue;
            }
            let feed = &mut self.social.feeds[i];
            if !self.social.restored[i] {
                if let Some(v) = &vault {
                    feed.credentials = v.restore(entry.login);
                }
                self.social.restored[i] = true;
            }
            let busy = feed.busy();
            if feed.poll(entry, ctx) {
                if std::mem::take(&mut feed.save_on_success)
                    && let Some(v) = &mut vault
                {
                    entry.login = v.save_after_read(&feed.credentials);
                }
                feed.publish(&self.counters, entry);
                self.settings.mark_dirty();
            }
            if busy && !feed.busy() && feed.report {
                self.message = format!(
                    "{}  {}",
                    p.name(),
                    self.lang.t(feed.error.map_or("social-updated", message))
                );
                feed.report = false;
            }
        }
    }

    pub fn social_controls(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (i, p) in Platform::ALL.into_iter().enumerate() {
                crate::theme::tab_value(ui, &mut self.social.selected, i, p.name());
            }
        });
        ui.separator();
        let i = self.social.selected;
        if !self.social.restored[i] || self.social.vaults.iter().any(Vault::busy) {
            ui.spinner();
            return;
        }
        let entry = &mut self.settings.defaults.social.0[i];
        let feed = &mut self.social.feeds[i];
        let draft = self.social.drafts[i].get_or_insert_with(|| Draft::new(entry, feed));
        let before = entry.clone();
        let platform = Platform::ALL[i].name();
        ui.push_id(platform, |ui| {
            let was_ready = feed.ready();
            if controls(ui, &self.lang, entry, feed, draft, &mut self.social.vaults)
                || (was_ready && !feed.ready())
            {
                feed.publish(&self.counters, entry);
            }
            ui.collapsing(self.lang.t("text-style"), |ui| {
                style(ui, &self.lang, &self.registry, entry)
            });
        });
        if before != *entry {
            self.settings.mark_dirty();
        }
    }
    pub fn social_widget(&self) -> Option<(Scene, bool)> {
        let i = self.social.selected;
        let mut scene = self.settings.defaults.social.0[i].scene(self.registry.get("social")?);
        scene.layers[0].opacity = self.settings.defaults.widget_opacity(&scene.name);
        Some((scene, self.social.feeds[i].ready()))
    }
}

#[test]
fn deck_targets_and_scene_settings_survive_round_trip_without_account_data() -> anyhow::Result<()> {
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_sources::Counters::default().register(&mut registry)?;
    let source = registry.get("social").unwrap();
    let mut options = Options::default();
    for entry in &mut options.0 {
        assert_eq!(entry.scene(source).layers[0].settings["transparent"], true);
        entry.profile.username = "private-user".into();
        entry.profile.account = "123456789".into();
        entry.style = serde_json::json!({
            "color": [42, 17, 18],
            "size": 8,
            "platform": "wrong",
            "token": "blocked",
            "transparent": false
        });
    }
    let restored: Options = ron::from_str(&ron::to_string(&options)?)?;
    assert_eq!(restored, options);
    for ((id, title), entry) in targets().into_iter().zip(&restored.0) {
        let scene = entry.scene(source);
        assert_eq!(scene.name, title);
        assert_eq!(scene.layers[0].settings["platform"], id);
        assert_eq!(scene.layers[0].settings["transparent"], false);
        let serialized = serde_json::to_string(&scene)?;
        assert!(
            !serialized.contains("private-user")
                && !serialized.contains("123456789")
                && !serialized.contains("blocked")
        );
        scene.prepare(&registry, (64, 16))?;
    }
    Ok(())
}
