use super::{Credentials, Draft, Entry, Feed, I18n, Platform, Source, Ui, egui};
use pixel_stream::social::vault::Account;
use std::{path::PathBuf, thread::JoinHandle, time::Duration};

enum Change {
    Login(u64, Credentials),
    Forgot,
}

pub(super) struct Vault {
    service: Account,
    stored: Option<(u64, Credentials)>,
    job: Option<JoinHandle<Option<Change>>>,
    failed: bool,
    pub remember: bool,
}

fn marker(service: Account) -> Option<PathBuf> {
    Some(
        crate::startup::dirs()
            .ok()?
            .config_dir()
            .join(pixel_stream::accounts::Saved::Counter(service).marker()?),
    )
}

fn store(service: Account, id: u64, credentials: Credentials) -> Option<Change> {
    let path = marker(service)?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    let exists = path.try_exists().ok()?;
    if exists && !path.is_file() {
        return None;
    }
    if !exists {
        pixel_show::atomic_write(&path, b"1").ok()?;
    }
    if !service.save(id, &credentials) {
        if !exists {
            let _ = std::fs::remove_file(path);
        }
        return None;
    }
    Some(Change::Login(id, credentials))
}

impl Vault {
    fn start(&mut self, work: impl FnOnce(Account) -> Option<Change> + Send + 'static) {
        let service = self.service;
        self.job = std::thread::Builder::new()
            .name("Counter account".into())
            .spawn(move || work(service))
            .ok();
        self.failed = self.job.is_none();
    }

    pub fn all() -> Vec<Self> {
        [Account::Instagram, Account::TikTok, Account::SocialBlade]
            .into_iter()
            .map(|service| {
                let mut v = Self {
                    service,
                    stored: None,
                    job: None,
                    failed: false,
                    remember: true,
                };
                if marker(service).is_some_and(|p| p.is_file()) {
                    v.start(|s| s.load().map(|(id, c)| Change::Login(id, c)));
                }
                v
            })
            .collect()
    }

    pub fn find(vaults: &mut [Self], platform: Platform, source: Source) -> Option<&mut Self> {
        let id = Account::for_source(platform, source)?;
        vaults.iter_mut().find(|v| v.service == id)
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        if self.job.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.job.take().unwrap().join().ok().flatten() {
                Some(Change::Login(id, c)) => self.stored = Some((id, c)),
                Some(Change::Forgot) => self.stored = None,
                None => self.failed = true,
            }
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn restore(&self, login: Option<u64>) -> Credentials {
        self.stored
            .as_ref()
            .filter(|(id, _)| Some(*id) == login)
            .map(|(_, c)| c.clone())
            .unwrap_or_default()
    }

    pub fn save_after_read(&mut self, credentials: &Credentials) -> Option<u64> {
        if self.busy() || credentials.token.is_empty() {
            return None;
        }
        if let Some((id, c)) = &self.stored
            && c.token == credentials.token
            && c.client == credentials.client
        {
            return Some(*id);
        }
        let mut bytes = [0; 8];
        if getrandom::fill(&mut bytes).is_err() {
            self.failed = true;
            return None;
        }
        let id = u64::from_le_bytes(bytes);
        let credentials = credentials.clone();
        self.start(move |s| store(s, id, credentials));
        Some(id)
    }

    pub fn controls(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        draft: &mut Draft,
        entry: &mut Entry,
        feed: &mut Feed,
    ) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            if let Some((_, c)) = &self.stored
                && draft.credentials.token.is_empty()
                && ui.button(lang.t("social-use-saved")).clicked()
            {
                draft.credentials = c.clone();
                draft.edited_secret = true;
                self.remember = true;
            }
            if self.stored.is_none() || draft.edited_secret || draft.credentials.token.is_empty() {
                ui.checkbox(&mut self.remember, lang.t("stream-remember"))
                    .on_hover_text(lang.t("social-vault"));
            }
            if (self.stored.is_some() || self.failed)
                && ui.button(lang.t("stream-forget")).clicked()
            {
                self.remember = false;
                self.stored = None;
                draft.credentials = Credentials::default();
                draft.edited_secret = false;
                if entry.profile.source == draft.profile.source {
                    feed.cancel();
                    feed.credentials = Credentials::default();
                    entry.auto = false;
                    entry.login = None;
                    changed = feed.sync(entry, true);
                }
                self.start(|service| {
                    let path = marker(service)?;
                    if !service.forget() {
                        return None;
                    }
                    if path.try_exists().ok()? {
                        std::fs::remove_file(path).ok()?;
                    }
                    Some(Change::Forgot)
                });
            }
            if self.failed {
                ui.label(lang.t("stream-vault-error"));
            }
        });
        changed
    }
}

#[test]
fn rejected_or_unsaved_replacement_never_restores_the_previous_token() {
    let vault = Vault {
        service: Account::TikTok,
        stored: Some((
            13,
            Credentials {
                token: "example".into(),
                ..Default::default()
            },
        )),
        job: None,
        failed: false,
        remember: true,
    };
    assert!(vault.restore(None).token.is_empty());
    assert!(vault.restore(Some(14)).token.is_empty());
    assert_eq!(vault.restore(Some(13)).token, "example");
}

impl super::Options {
    pub(crate) fn saved_profile(
        &self,
        service: Account,
        login: u64,
    ) -> Option<pixel_stream::social::Profile> {
        let entry = self.0.iter().find(|entry| {
            !entry.local_file
                && entry.login == Some(login)
                && Account::for_source(entry.profile.platform, entry.profile.source)
                    == Some(service)
        })?;
        Some(entry.profile.normalized())
    }

    pub(crate) fn restore_profile(&mut self, profile: pixel_stream::social::Profile, login: u64) {
        let Some(entry) = self
            .0
            .iter_mut()
            .find(|entry| entry.profile.platform == profile.platform)
        else {
            return;
        };
        if entry.login.is_none()
            && !entry.auto
            && !entry.local_file
            && entry.cache.is_none()
            && entry.previous.is_empty()
            && entry.profile == pixel_stream::social::Profile::new(profile.platform)
        {
            entry.profile = profile;
            entry.login = Some(login);
        }
    }
}
