use super::Alerts;
use crate::I18n;
use eframe::egui;
use pixel_stream::{Config, Feed, Provider, Status, accounts};
use std::{path::PathBuf, thread::JoinHandle, time::Duration};

#[derive(Default)]
pub(super) struct Vault {
    pub remember: bool,
    saved: bool,
    failed: bool,
    pub pending: Option<Config>,
    job: Option<JoinHandle<Option<Change>>>,
}

enum Change {
    Login(Config),
    Stored,
    Removed,
}

fn marker(p: Provider) -> Option<PathBuf> {
    let name = accounts::Saved::Alert(p).marker()?;
    Some(crate::startup::dirs().ok()?.config_dir().join(name))
}

impl Vault {
    fn start(&mut self, work: impl FnOnce() -> Option<Change> + Send + 'static) {
        self.job = std::thread::Builder::new()
            .name("Alert account".into())
            .spawn(work)
            .ok();
        self.failed = self.job.is_none();
    }

    fn resume(&mut self, p: Provider) {
        self.start(move || accounts::load(p).map(Change::Login));
    }

    fn store(&mut self, p: Provider, config: Config) {
        self.start(move || {
            let path = marker(p)?;
            std::fs::create_dir_all(path.parent()?).ok()?;
            let existing = path.try_exists().ok()?;
            if existing && !path.is_file() {
                return None;
            }
            if !existing {
                pixel_show::atomic_write(&path, b"1").ok()?;
            }
            if !accounts::save(config) {
                if !existing {
                    let _ = std::fs::remove_file(path);
                }
                return None;
            }
            Some(Change::Stored)
        });
    }

    fn forget(&mut self, p: Provider) {
        self.pending = None;
        self.start(move || {
            let path = marker(p)?;
            if !accounts::forget(p) {
                return None;
            }
            if path.try_exists().ok()? {
                std::fs::remove_file(path).ok()?;
            }
            Some(Change::Removed)
        });
    }
}

impl Alerts {
    pub(crate) fn saving_accounts(&self) -> bool {
        self.vaults
            .values()
            .any(|v| v.job.is_some() || v.pending.is_some())
            || self.twitch_busy()
    }

    pub(super) fn init_accounts(&mut self) {
        for p in super::window::PROVIDERS
            .into_iter()
            .filter(|p| marker(*p).is_some())
        {
            let vault = self.vaults.entry(p).or_default();
            if marker(p).is_some_and(|path| path.is_file()) {
                vault.saved = true;
                vault.resume(p);
            }
        }
    }

    pub(super) fn poll_accounts(&mut self, ctx: &egui::Context) {
        for (&p, v) in &mut self.vaults {
            if let Some(config) = v.pending.take() {
                match self.feeds.get(&p).map(Feed::status) {
                    Some(
                        Status::ActivitiesOnly
                        | Status::PollingOnly
                        | Status::Connected
                        | Status::ChatOnly
                        | Status::TipsOnly
                        | Status::ChatAndTips,
                    ) => v.store(p, config),
                    Some(Status::Connecting | Status::Retrying) => v.pending = Some(config),
                    _ => {}
                }
            }
            let Some(job) = &v.job else { continue };
            if !job.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(100));
                continue;
            }
            match v.job.take().unwrap().join().ok().flatten() {
                Some(Change::Login(config)) => {
                    self.feeds.insert(p, Feed::start(config));
                }
                Some(Change::Stored) => v.saved = true,
                Some(Change::Removed) => {
                    v.saved = false;
                    v.remember = false;
                }
                None => v.failed = true,
            }
        }
    }

    pub(super) fn saved_account_ui(&mut self, ui: &mut egui::Ui, lang: &I18n, p: Provider) -> bool {
        let Some(v) = self.vaults.get_mut(&p) else {
            return false;
        };
        if v.job.is_some() {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return true;
        }
        let connected = self.feeds.contains_key(&p);
        let mut forget = false;
        ui.horizontal_wrapped(|ui| {
            if v.saved {
                ui.weak(lang.t("stream-remembered"));
                if !connected && ui.button(lang.t("stream-reconnect")).clicked() {
                    v.resume(p);
                }
            }
            if v.failed {
                ui.colored_label(ui.visuals().warn_fg_color, lang.t("stream-vault-error"));
            }
            if (v.saved || v.failed)
                && v.job.is_none()
                && ui.small_button(lang.t("stream-forget")).clicked()
            {
                v.forget(p);
                forget = true;
            }
        });
        let busy = v.job.is_some();
        if forget {
            self.stop_provider(p);
        }
        busy
    }
}
