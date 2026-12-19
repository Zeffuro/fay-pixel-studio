mod actions;
mod installer;
mod native;
mod picker;
mod server;
mod thumbnails;
use crate::{I18n, Project, startup};
use eframe::egui::{self, Context, Ui};
use serde::{Deserialize, Serialize};
use server::{PORT, Server};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

type Grants = BTreeSet<[u8; 32]>;

const ACTIONS: &[(&str, &str)] = &[
    ("program-start", "deck-start"),
    ("program-stop", "stop"),
    ("playlist", "deck-playlist"),
    ("scene", "deck-scene"),
    ("cue", "deck-cue"),
    ("pause", "pause"),
    ("resume", "resume"),
    ("next", "next"),
    ("resume-program", "deck-return"),
    ("black", "deck-black"),
    ("connect", "deck-connect"),
    ("disconnect", "deck-disconnect"),
    ("football-toggle", "deck-football"),
    ("scoreboard", "live-scoreboard"),
    ("formations", "deck-formations"),
    ("lineups", "deck-lineups"),
    ("repeat-goal", "deck-goal"),
    ("eq", "deck-eq"),
    ("eq-stop", "deck-eq-stop"),
    ("alerts-toggle", "deck-alerts"),
    ("twitch-chat", "deck-chat"),
    ("social", "deck-social"),
    ("test-alert", "deck-test"),
    ("skip-alert", "deck-skip"),
    ("show-app", "tray-show"),
    ("previous-scene", "deck-previous-scene"),
    ("next-scene", "deck-next-scene"),
    ("clock", "deck-clock"),
    ("date", "deck-date"),
    ("weather", "deck-weather"),
    ("weather-refresh", "deck-weather-refresh"),
    ("lamp", "deck-lamp"),
    ("alarm", "deck-alarm"),
    ("brightness-up", "deck-brightness-up"),
    ("brightness-down", "deck-brightness-down"),
    ("warmer", "deck-warmer"),
    ("cooler", "deck-cooler"),
    ("rotation-start", "schedule-start"),
    ("schedule-stop", "schedule-stop"),
];

fn find_scene<'a>(doc: &'a Project, item: &str) -> Option<(&'a String, &'a pixel_core::Scene)> {
    doc.scenes
        .iter()
        .find(|(id, scene)| format!("{id} / {}", scene.name) == item)
}

fn named(action: &str) -> bool {
    matches!(
        action,
        "scene" | "playlist" | "cue" | "test-alert" | "social"
    )
}

#[derive(Debug, PartialEq)]
struct Command {
    action: &'static str,
    item: String,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Config {
    enabled: bool,
    grants: Grants,
}

const LIMIT: usize = 1024;

impl Config {
    fn read(path: &Path) -> anyhow::Result<Self> {
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let metadata = path.metadata()?;
        anyhow::ensure!(metadata.is_file() && metadata.len() < 256 * 1024);
        let config: Self = serde_json::from_slice(&std::fs::read(path)?)?;
        anyhow::ensure!(config.grants.len() <= LIMIT);
        Ok(config)
    }
}

#[derive(Default)]
pub(crate) struct Deck {
    installer: installer::Installer,
    file: Option<PathBuf>,
    config: Config,
    server: Option<Server>,
    thumbnails: Option<thumbnails::Worker>,
    selected: usize,
    action_search: String,
    target_search: String,
    target: String,
    confirm: bool,
    notice: &'static str,
    last: Option<(&'static str, bool)>,
}

impl Deck {
    pub fn load(ctx: &Context) -> Self {
        let Ok(dirs) = startup::dirs() else {
            return Self::default();
        };
        let file = dirs.data_local_dir().join("stream-deck.json");
        let Ok(config) = Config::read(&file) else {
            return Self {
                notice: "deck-read-error",
                ..Default::default()
            };
        };
        let mut deck = Self {
            file: Some(file),
            config,
            ..Default::default()
        };
        if deck.config.enabled {
            deck.listen(ctx);
        }
        deck
    }

    fn listen(&mut self, ctx: &Context) {
        let Some(directory) = self.file.as_deref().and_then(Path::parent) else {
            return;
        };
        match Server::bind(ctx, PORT, self.config.grants.clone(), directory) {
            Ok(server) => {
                self.server = Some(server);
                self.notice = "";
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                self.notice = "deck-port-error"
            }
            Err(_) => self.notice = "deck-session-error",
        };
    }

    fn commit(&mut self, config: Config) -> bool {
        let save = || -> anyhow::Result<()> {
            let path = self
                .file
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("No local directory"))?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            pixel_show::atomic_write(path, &serde_json::to_vec(&config)?)
        };
        if save().is_err() {
            self.notice = "deck-save-error";
            return false;
        }
        if let Some(server) = &self.server {
            server.update(config.grants.clone());
        }
        self.config = config;
        self.notice = "";
        true
    }

    fn enable(&mut self, ctx: &Context, enabled: bool) {
        self.last = None;
        self.confirm = false;
        if enabled {
            self.listen(ctx);
            if self.server.is_none() {
                return;
            }
        } else {
            self.server = None;
            self.thumbnails = None;
        }
        if !self.commit(Config {
            enabled,
            ..self.config.clone()
        }) {
            self.server = None;
        }
    }

    fn copy(&mut self, ctx: &Context, action: &str) {
        if self.config.grants.len() >= LIMIT {
            self.notice = "deck-full";
            return;
        }
        let Some((path, digest)) = server::button(action, &self.target) else {
            self.notice = "deck-invalid";
            return;
        };
        let mut config = self.config.clone();
        config.grants.insert(digest);
        if self.commit(config) {
            ctx.copy_text(format!("http://127.0.0.1:{PORT}{path}"));
            self.notice = "deck-copied";
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, doc: &Project, lang: &I18n) {
        let t = |k| lang.t(k);
        self.installer.ui(ui, lang);
        ui.separator();
        if self.file.is_none() {
            ui.label(t(if self.notice.is_empty() {
                "deck-primary"
            } else {
                self.notice
            }));
            return;
        }
        let mut enabled = self.config.enabled || self.server.is_some();
        if ui.checkbox(&mut enabled, t("deck-enable")).changed() {
            self.enable(ui.ctx(), enabled);
        }
        ui.weak(t("deck-hint"));
        if self.server.is_some() {
            ui.colored_label(crate::theme::accent(ui), t("deck-ready"));
            ui.label(t("deck-help"));
            ui.separator();
            ui.strong(t("deck-website"));
            ui.weak(t("deck-website-help"));
            let action = self.pick_button(ui, doc, lang);
            if ui
                .add_enabled(action.is_some(), egui::Button::new(t("deck-copy")))
                .clicked()
                && let Some(action) = action
            {
                self.copy(ui.ctx(), action);
            }
            ui.weak(t("deck-private"));
        }
        if !self.config.grants.is_empty() {
            if self.confirm {
                ui.label(t("deck-revoke-hint"));
                ui.horizontal_wrapped(|ui| {
                    if ui.button(t("deck-confirm")).clicked()
                        && self.commit(Config {
                            grants: Grants::new(),
                            ..self.config.clone()
                        })
                    {
                        self.confirm = false;
                        self.notice = "deck-revoked";
                    }
                    if ui.button(t("cancel")).clicked() {
                        self.confirm = false;
                    }
                });
            } else if ui.small_button(t("deck-revoke")).clicked() {
                self.confirm = true;
            }
        }
        if !self.notice.is_empty() {
            ui.label(t(self.notice));
        }
        if let Some((action, ok)) = self.last {
            ui.weak(format!(
                "{} ({})",
                t(if ok { "deck-sent" } else { "deck-unavailable" }),
                t(action)
            ));
        }
    }
}
