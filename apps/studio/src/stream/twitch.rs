use super::Alerts;
use crate::I18n;
use eframe::egui::{self, Ui};
use pixel_stream::{Config, Feed, Provider, REDIRECT, SCOPES, Status};

#[derive(Default)]
pub(super) struct Login {
    owner: bool,
    forgetting: Option<std::thread::JoinHandle<bool>>,
    client: String,
    remember: bool,
    saved: bool,
    error: Option<&'static str>,
    pub(super) manual: String,
    url: Option<String>,
}

pub(super) fn secret(
    ui: &mut Ui,
    provider: Provider,
    value: &mut String,
    hint: String,
) -> egui::Response {
    let mut field = egui::TextEdit::singleline(value)
        .id_salt(("provider-secret", provider))
        .password(true)
        .hint_text(hint)
        .char_limit(8192)
        .desired_width(160.)
        .show(ui);
    field.state.clear_undoer();
    field.response.response
}

fn marker() -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::startup::dirs()?.config_dir().join("twitch-client"))
}

#[test]
fn primary_studio_defaults_to_remember_without_arming_or_signing_in() {
    let mut alerts = Alerts::new(Default::default());
    alerts.configure_twitch(true, None);
    assert!(alerts.twitch.remember && !alerts.twitch.saved);
    assert!(alerts.feeds.is_empty() && !alerts.armed);
}

#[test]
fn secondary_studio_never_opens_saved_twitch_sessions() {
    let mut alerts = Alerts::new(Default::default());
    alerts.init_twitch(false);
    assert!(!alerts.twitch.owner && !alerts.twitch.remember && !alerts.armed);
    assert!(alerts.feeds.is_empty());
}

fn mark(client: &str) -> anyhow::Result<()> {
    let path = marker()?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    pixel_show::atomic_write(&path, client.as_bytes())
}

impl Alerts {
    pub(super) fn twitch_busy(&self) -> bool {
        self.twitch.forgetting.is_some()
            || self
                .feeds
                .get(&Provider::Twitch)
                .is_some_and(|feed| feed.status() == Status::Authorizing)
    }

    pub fn init_twitch(&mut self, resume: bool) {
        self.configure_twitch(resume, marker().ok());
        if resume {
            self.init_accounts();
        }
    }

    fn configure_twitch(&mut self, resume: bool, path: Option<std::path::PathBuf>) {
        let t = &mut self.twitch;
        t.client = option_env!("FAY_TWITCH_CLIENT_ID")
            .unwrap_or_default()
            .into();
        t.owner = resume;
        t.remember = resume;
        if !resume {
            return;
        }
        if let Some(path) = path
            && path.metadata().is_ok_and(|m| m.len() <= 128)
            && let Ok(client) = std::fs::read_to_string(path)
            && pixel_stream::valid_client(&client)
        {
            t.client = client;
            t.saved = true;
            {
                match pixel_stream::resume(t.client.clone()) {
                    Ok(feed) => {
                        self.feeds.insert(Provider::Twitch, feed);
                    }
                    Err(_) => t.error = Some("stream-vault-error"),
                }
            }
        }
    }

    pub(super) fn twitch_storage(&mut self, ctx: &egui::Context) {
        let t = &mut self.twitch;
        if let Some(task) = &t.forgetting {
            if task.is_finished() {
                if t.forgetting.take().unwrap().join().unwrap_or(false) {
                    t.saved = false;
                    t.remember = false;
                    t.error = None;
                } else {
                    t.error = Some("stream-vault-error");
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if let Some(feed) = self.feeds.get(&Provider::Twitch) {
            if feed.status() != Status::Authorizing {
                t.url = None;
            }
            if let Some(ok) = feed.remembered() {
                if ok {
                    t.saved = true;
                    t.error = None;
                } else {
                    t.error = Some("stream-vault-error");
                }
            }
        }
    }

    pub(super) fn twitch_ui(&mut self, ui: &mut Ui, lang: &I18n) {
        let t = &mut self.twitch;
        let l = |k| lang.t(k);
        let source = Provider::Twitch;
        if t.forgetting.is_some() {
            ui.spinner();
            return;
        }
        if let Some(feed) = self.feeds.get(&source) {
            let name = feed.identity();
            if !name.is_empty() {
                ui.strong(format!("#{name}"));
            }
            if let Some(url) = &t.url {
                ui.hyperlink_to(l("stream-browser"), url);
            }
        } else {
            ui.horizontal_wrapped(|ui| {
                if t.saved && ui.button(l("stream-reconnect")).clicked() {
                    t.error = None;
                    if let Ok(feed) = pixel_stream::resume(t.client.clone()) {
                        self.feeds.insert(source, feed);
                    } else {
                        t.error = Some("stream-vault-error");
                    }
                }
                let client = t.client.trim().to_owned();
                if ui
                    .add_enabled(
                        pixel_stream::valid_client(&client),
                        egui::Button::new(l("stream-login")),
                    )
                    .clicked()
                {
                    t.error = None;
                    t.manual.clear();
                    t.client = client.clone();
                    match pixel_stream::sign_in(
                        client,
                        if t.remember && t.owner {
                            Some(|id| mark(id).is_ok())
                        } else {
                            None
                        },
                    ) {
                        Ok((feed, url)) => {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url.clone()));
                            t.url = Some(url);
                            self.feeds.insert(source, feed);
                        }
                        Err(_) => t.error = Some("stream-port-error"),
                    }
                }
                if t.owner && !t.saved {
                    ui.checkbox(&mut t.remember, l("stream-remember"))
                        .on_hover_text(l("stream-vault"));
                }
            });
            egui::CollapsingHeader::new(l("stream-setup"))
                .default_open(t.client.is_empty())
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Client ID");
                        ui.add_enabled(
                            !t.saved,
                            egui::TextEdit::singleline(&mut t.client).char_limit(128),
                        );
                        ui.hyperlink_to(l("stream-console"), "https://dev.twitch.tv/console/apps");
                    });
                    ui.weak(l("stream-public-app"));
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(REDIRECT);
                        if ui.small_button(l("stream-copy")).clicked() {
                            ui.ctx().copy_text(REDIRECT.into());
                        }
                    });
                    ui.weak(SCOPES.join(" / "));
                    if !t.saved {
                        ui.horizontal_wrapped(|ui| {
                            secret(ui, source, &mut t.manual, l("stream-token"))
                                .on_hover_text(l("stream-session"));
                            if ui
                                .add_enabled(
                                    pixel_stream::valid_client(t.client.trim())
                                        && !t.manual.trim().is_empty(),
                                    egui::Button::new(l("stream-manual")),
                                )
                                .clicked()
                            {
                                t.error = None;
                                self.feeds.insert(
                                    source,
                                    Feed::start(Config::Twitch {
                                        client: t.client.trim().into(),
                                        token: std::mem::take(&mut t.manual),
                                    }),
                                );
                            }
                        });
                    }
                });
        }
        let forget = (t.saved || t.error == Some("stream-vault-error"))
            && ui
                .horizontal_wrapped(|ui| {
                    if t.saved {
                        ui.weak(l("stream-remembered"));
                    }
                    ui.small_button(l("stream-forget")).clicked()
                })
                .inner;
        if forget {
            let client = t.client.clone();
            self.stop_provider(source);
            let t = &mut self.twitch;
            t.forgetting = std::thread::Builder::new()
                .name("Forget Twitch".into())
                .spawn(move || {
                    pixel_stream::forget(&client)
                        && marker().is_ok_and(|p| !p.exists() || std::fs::remove_file(p).is_ok())
                })
                .ok();
            if t.forgetting.is_none() {
                t.error = Some("stream-vault-error");
            }
        }
        if let Some(k) = self.twitch.error {
            ui.colored_label(ui.visuals().warn_fg_color, l(k));
        }
    }
}
