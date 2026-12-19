use crate::{Editor, Studio};
use anyhow::{Result, ensure};
use eframe::egui;
use github::Release;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod archive;
mod github;
mod install;
mod ui;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Options {
    daily: bool,
    previews: bool,
    skipped: String,
    last_check: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            daily: true,
            previews: false,
            skipped: String::new(),
            last_check: 0,
        }
    }
}

impl Options {
    fn due(&self, now: u64) -> bool {
        self.daily && (self.last_check > now || now - self.last_check >= 86_400)
    }
}

pub(crate) struct Prepared {
    package: github::Package,
    bytes: Vec<u8>,
    root: PathBuf,
    error_title: String,
}

impl Prepared {
    fn stage(&self) -> Result<tempfile::TempDir> {
        let folder = tempfile::Builder::new()
            .prefix(".fay-update-")
            .tempdir_in(&self.root)?;
        archive::unpack(&self.package, &self.bytes, folder.path())?;
        Ok(folder)
    }

    pub fn install(self) {
        // Extract again from verified bytes so edits during a paused restart cannot be installed.
        if let Err(error) = self
            .stage()
            .and_then(|folder| install::apply(&self.root, folder.path()))
        {
            rfd::MessageDialog::new()
                .set_title(self.error_title)
                .set_description(format!("{error:#}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
    }
}

#[derive(Default)]
struct Progress {
    bytes: AtomicU64,
    cancelled: AtomicBool,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Checking(mpsc::Receiver<Result<Option<Release>>>),
    Current,
    Available,
    Failed,
    Downloading(Arc<Progress>, mpsc::Receiver<Result<Prepared>>),
    Refused,
    Cancelled,
    Ready(Prepared),
    SaveFailed(Prepared),
}

#[derive(Default)]
pub(crate) struct Updates {
    state: State,
    release: Option<Release>,
    notify: bool,
    manual: bool,
    portable: Option<bool>,
    pub restart: Option<mpsc::Sender<Prepared>>,
}

impl Updates {
    pub fn notify(&self) -> bool {
        self.notify && self.release.is_some() && !matches!(self.state, State::Downloading(..))
    }

    fn busy(&self) -> bool {
        matches!(
            self.state,
            State::Checking(_) | State::Downloading(..) | State::Ready(_) | State::SaveFailed(_)
        )
    }

    fn check(&mut self, ctx: &egui::Context, options: &mut Options, manual: bool) {
        if self.busy() {
            return;
        }
        self.notify = false;
        options.last_check = now_seconds();
        let previews = options.previews;
        self.release = None;
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("release check".into())
            .spawn(move || {
                let _ = tx.send(github::check(previews));
                ctx.request_repaint();
            });
        self.state = State::Checking(rx);
        self.manual = manual;
    }

    fn download(&mut self, ctx: &egui::Context, error_title: String) {
        let Some(release) = self.release.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        let task = progress.clone();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("studio update".into())
            .spawn(move || {
                let result = (|| {
                    let root = install::root()?;
                    let bytes = github::download(&release, |n| {
                        ensure!(!task.cancelled.load(Ordering::Relaxed), "Cancelled");
                        task.bytes.store(n, Ordering::Relaxed);
                        Ok(())
                    })?;
                    let Some(package) = release.package else {
                        anyhow::bail!("No package")
                    };
                    let prepared = Prepared {
                        package,
                        bytes,
                        root,
                        error_title,
                    };
                    let folder = prepared.stage()?;
                    install::preflight(&prepared.root, folder.path())?;
                    Ok(prepared)
                })();
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        self.state = State::Downloading(progress, rx);
    }

    fn poll(&mut self, skipped: &str) {
        use mpsc::TryRecvError::Empty;
        match &self.state {
            State::Checking(rx) => match rx.try_recv() {
                Ok(Ok(Some(release))) => {
                    self.notify = !self.manual && release.version.to_string() != skipped;
                    self.release = Some(release);
                    self.state = State::Available;
                }
                Ok(Ok(None)) => self.state = State::Current,
                Err(Empty) => {}
                _ => self.state = State::Failed,
            },
            State::Downloading(progress, rx) => match rx.try_recv() {
                Err(Empty) => {}
                _ if progress.cancelled.load(Ordering::Relaxed) => self.state = State::Cancelled,
                Ok(Ok(data)) => self.state = State::Ready(data),
                _ => self.state = State::Refused,
            },
            _ => {}
        }
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Editor {
    pub(crate) fn check_updates(&mut self, ctx: &egui::Context) {
        self.updates
            .check(ctx, &mut self.settings.defaults.updates, true);
        self.settings.mark_dirty();
    }

    pub(crate) fn poll_updates(&mut self, ctx: &egui::Context, setup_pending: bool) {
        let options = &mut self.settings.defaults.updates;
        self.updates.poll(&options.skipped);
        if matches!(
            self.updates.state,
            State::Downloading(..) | State::Checking(_)
        ) {
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        if setup_pending || self.closing || !self.profiles.owns_lock() || !options.daily {
            return;
        }
        if options.due(now_seconds()) && !self.updates.busy() {
            if *self
                .updates
                .portable
                .get_or_insert_with(|| install::root().is_ok())
            {
                self.updates.check(ctx, options, false);
                self.settings.mark_dirty();
            }
        } else {
            ctx.request_repaint_after(Duration::from_secs(3600));
        }
    }

    fn can_restart(&self) -> bool {
        self.profiles.owns_lock()
            && self.profiles.managed
            && !self.closing
            && self.pending.is_none()
            && self.pixels.is_none()
            && self.dialog.is_none()
            && self.media_prompt.is_none()
            && !self.video.busy()
            && !self.quick_text.open
            && !self.profiles.editing()
            && !self.devices.setup_open()
            && !self.archive.writing()
            && !self.social.saving_accounts()
            && !self.stream.saving_accounts()
            && !self.busy()
    }
}

impl Studio {
    pub(crate) fn request_update_restart(&mut self, ctx: &egui::Context) {
        if !matches!(self.editor.updates.state, State::Ready(_)) {
            return;
        }
        let can_restart = self.editor.can_restart() && self.editor.save_profile();
        self.capture_preferences();
        let e = &mut self.editor;
        let State::Ready(data) = std::mem::take(&mut e.updates.state) else {
            return;
        };
        if !can_restart || self.prefs.save().is_err() {
            e.updates.state = State::SaveFailed(data);
            e.updates.notify = true;
            return;
        }
        if let Some(restart) = e.updates.restart.take()
            && restart.send(data).is_ok()
        {
            e.settings.dismiss();
            e.closing = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_checks_handle_disabled_checks_and_clock_changes() {
        let mut options = Options {
            last_check: 100_000,
            ..Default::default()
        };
        assert!(!options.due(186_399));
        assert!(options.due(186_400));
        assert!(options.due(99_999));
        options.daily = false;
        assert!(!options.due(200_000));
    }

    #[test]
    fn skipped_releases_still_appear_in_manual_checks() {
        for (manual, skipped, notify) in [
            (true, "1.0.0", false),
            (false, "1.0.0", false),
            (false, "0.9.9", true),
        ] {
            let (tx, rx) = mpsc::channel();
            let mut updates = Updates {
                manual,
                state: State::Checking(rx),
                ..Default::default()
            };
            tx.send(Ok(Some(Release {
                version: semver::Version::new(1, 0, 0),
                preview: false,
                package: None,
            })))
            .unwrap();
            updates.poll(skipped);
            assert!(matches!(updates.state, State::Available));
            assert!(updates.release.is_some());
            assert_eq!(updates.notify(), notify);
        }
    }
}
