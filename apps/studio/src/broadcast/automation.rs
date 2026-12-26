mod links;
mod obs;
mod rehearsal;
#[cfg(test)]
mod tests;
mod vault;

use crate::{I18n, Project};
use eframe::egui::{self, Ui};
use pixel_timeline::Target;
use std::{
    collections::BTreeMap,
    io,
    net::{Shutdown, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub(super) struct Automation {
    port: u16,
    password: Zeroizing<String>,
    remember: bool,
    vault: vault::Vault,
    path: Option<PathBuf>,
    link: Option<Link>,
    failure: Option<&'static str>,
}

impl Default for Automation {
    fn default() -> Self {
        Self {
            port: 4455,
            password: Zeroizing::default(),
            remember: false,
            vault: vault::Vault::default(),
            path: None,
            link: None,
            failure: None,
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Connecting,
    Connected,
    Retry,
    Failed(&'static str),
}

type SceneList = BTreeMap<String, Option<String>>;

#[derive(Default, Clone)]
struct View {
    phase: Phase,
    program: String,
    collection: String,
    scenes: SceneList,
    mappings: BTreeMap<String, Target>,
    follow: bool,
    rehearsal: bool,
    generation: u64,
}

#[derive(Default)]
struct State {
    socket: Option<TcpStream>,
    save: Option<(egui::Context, Zeroizing<String>)>,
    links: links::Links,
    view: View,
    pending: Option<(Instant, Target)>,
}

impl State {
    fn reset(&mut self, phase: Phase) {
        self.view.generation += 1;
        self.view.phase = phase;
        self.view.program.clear();
        self.pending = None;
        if matches!(phase, Phase::Failed(_)) {
            self.save = None;
        }
        if phase == Phase::Retry {
            self.view
                .mappings
                .retain(|name, _| self.view.scenes.get(name).is_some_and(Option::is_some));
        }
    }

    fn authenticated_password(&mut self) -> Option<(egui::Context, Zeroizing<String>)> {
        if self.view.phase == Phase::Connected {
            self.save.take()
        } else {
            None
        }
    }

    fn disarm(&mut self) {
        self.view.generation += 1;
        self.view.follow = false;
        self.view.rehearsal = false;
        self.view.mappings.clear();
        self.pending = None;
    }

    fn discover(&mut self, collection: String, scenes: SceneList, program: String) {
        if self.view.scenes != scenes {
            self.view.generation += 1;
        }
        if self.view.collection != collection
            || self.view.mappings.keys().any(|name| {
                scenes.contains_key(name) && self.view.scenes.get(name) != scenes.get(name)
            })
        {
            self.disarm();
        }
        if self.view.phase != Phase::Connected || self.view.program != program {
            self.pending = None;
        }
        self.view.phase = Phase::Connected;
        self.view.collection = collection;
        self.view
            .mappings
            .retain(|name, _| scenes.contains_key(name));
        self.view.scenes = scenes;
        self.view.program = program;
        self.links.restore(&mut self.view);
        if !self.view.follow {
            self.pending = None;
        }
    }

    fn program_changed(&mut self, name: &str) {
        if self.view.program == name {
            return;
        }
        self.view.program = name.to_owned();
        self.pending = if self.view.follow && !self.view.rehearsal {
            self.view
                .mappings
                .get(name)
                .cloned()
                .map(|target| (Instant::now(), target))
        } else {
            None
        };
    }

    fn take_target(&mut self, doc: &Project) -> Option<Target> {
        self.view.mappings.retain(|_, target| valid(doc, target));
        let (at, target) = self.pending.take()?;
        (self.view.phase == Phase::Connected
            && self.view.follow
            && !self.view.rehearsal
            && at.elapsed() < Duration::from_secs(2)
            && self.view.mappings.get(&self.view.program) == Some(&target))
        .then_some(target)
    }
}

struct Link {
    state: Arc<Mutex<State>>,
    stop: mpsc::Sender<()>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Link {
    fn start(
        ctx: egui::Context,
        port: u16,
        password: Zeroizing<String>,
        remember: bool,
        path: Option<PathBuf>,
    ) -> io::Result<Self> {
        let state = Arc::new(Mutex::new(State {
            links: links::Links::load(path, port),
            save: remember.then(|| (ctx.clone(), password.clone())),
            ..Default::default()
        }));
        let shared = state.clone();
        let (stop, rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("obs-websocket".into())
            .spawn(move || {
                let mut retry = Duration::from_secs(1);
                loop {
                    let failure = obs::listen(&shared, &ctx, port, &password, &rx);
                    let mut state = shared.lock().unwrap();
                    state.socket = None;
                    if state.view.phase == Phase::Connected {
                        retry = Duration::from_secs(1);
                    }
                    let phase = match failure {
                        Err(obs::Failure::Transport) => Phase::Retry,
                        Err(obs::Failure::Authentication) => Phase::Failed("obs-auth-error"),
                        Err(obs::Failure::Protocol) => Phase::Failed("obs-protocol-error"),
                        Ok(()) => return,
                    };
                    state.reset(phase);
                    drop(state);
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                    if phase != Phase::Retry
                        || !matches!(rx.recv_timeout(retry), Err(mpsc::RecvTimeoutError::Timeout))
                    {
                        return;
                    }
                    retry = (retry * 2).min(Duration::from_secs(30));
                }
            })?;
        Ok(Self {
            state,
            stop,
            handle: Some(handle),
        })
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(tcp) = self.state.lock().unwrap().socket.take() {
            let _ = tcp.shutdown(Shutdown::Both);
        }
        if let Some(thread) = self.handle.take() {
            let _ = thread.join();
        }
    }
}

impl super::Broadcast {
    pub(crate) fn link_checks(&self) -> (bool, Vec<Target>, Vec<Target>) {
        let Some(link) = &self.automation.link else {
            return Default::default();
        };
        let state = link.state.lock().unwrap();
        let orphaned = if state.view.phase == Phase::Connected {
            state.links.orphaned(&state.view)
        } else {
            vec![]
        };
        (
            state.links.failed,
            orphaned,
            state.view.mappings.values().cloned().collect(),
        )
    }
}

impl Automation {
    pub(super) fn prune(&self, doc: &Project, path: Option<PathBuf>) -> bool {
        if let Some(link) = &self.link {
            let mut state = link.state.lock().unwrap();
            state.view.mappings.retain(|_, target| valid(doc, target));
            if let Some(update) = state.links.prune(doc) {
                drop(state);
                let failed = !update.save();
                link.state.lock().unwrap().links.failed = failed;
                return !failed;
            }
            return !state.links.failed;
        }
        let mut links = links::Links::load(path, self.port);
        !links.failed && links.prune(doc).is_none_or(|update| update.save())
    }

    pub(super) fn active(&self) -> bool {
        self.link.is_some()
    }

    pub(super) fn take_target(&mut self, doc: &Project) -> Option<Target> {
        if let Some((ctx, password)) = self.vault.poll() {
            self.connect(ctx, password, false);
        }
        let link = self.link.as_ref()?;
        let mut state = link.state.lock().unwrap();
        if let Phase::Failed(key) = state.view.phase {
            drop(state);
            self.link = None;
            self.failure = Some(key);
            return None;
        }
        if let Some((ctx, password)) = state.authenticated_password() {
            self.vault
                .start(self.port, &ctx, vault::Request::Save(password));
        }
        state.take_target(doc)
    }

    fn connect(&mut self, ctx: egui::Context, password: Zeroizing<String>, remember: bool) {
        self.failure = None;
        self.vault.failed = false;
        self.remember = false;
        match Link::start(ctx, self.port, password, remember, self.path.clone()) {
            Ok(link) => self.link = Some(link),
            Err(_) => self.failure = Some("obs-protocol-error"),
        }
    }

    fn login(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.label(lang.t("obs-setup"));
        ui.horizontal_wrapped(|ui| {
            ui.label("127.0.0.1");
            ui.label(lang.t("obs-port"));
            if ui
                .add(egui::DragValue::new(&mut self.port).range(1..=u16::MAX))
                .changed()
            {
                self.failure = None;
                self.vault.failed = false;
                self.password = Zeroizing::default();
                self.remember = false;
            }
            if ui.available_size_before_wrap().x < 140. {
                ui.end_row();
            }
            let mut field = egui::TextEdit::singleline(&mut *self.password)
                .password(true)
                .id_salt("obs-password")
                .hint_text(lang.t("obs-password"))
                .desired_width(ui.available_size_before_wrap().x.min(340.))
                .char_limit(1024)
                .show(ui);
            field.state.clear_undoer();
        });
        if self.password.is_empty() && self.vault.saved(self.port) {
            ui.horizontal_wrapped(|ui| {
                if ui.button(lang.t("obs-saved")).clicked() {
                    self.password = Zeroizing::default();
                    self.remember = false;
                    self.failure = None;
                    self.vault
                        .start(self.port, ui.ctx(), vault::Request::Connect);
                }
                if ui.small_button(lang.t("obs-forget")).clicked() {
                    self.failure = None;
                    self.remember = false;
                    self.vault
                        .start(self.port, ui.ctx(), vault::Request::Forget);
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.remember, lang.t("obs-remember"));
            if ui
                .add_enabled(
                    !self.vault.busy() && !self.password.is_empty(),
                    egui::Button::new(lang.t("stream-connect")),
                )
                .clicked()
            {
                let password = std::mem::take(&mut self.password);
                self.connect(ui.ctx().clone(), password, self.remember);
            }
        });
        if let Some(key) = self.failure {
            ui.colored_label(ui.visuals().warn_fg_color, lang.t(key));
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, lang: &I18n, doc: &Project, path: Option<PathBuf>) {
        if self.path != path {
            *self = Self {
                path,
                ..Default::default()
            };
        }
        ui.heading(lang.t("obs-automation"));
        if self.vault.failed {
            ui.colored_label(ui.visuals().warn_fg_color, lang.t("stream-vault-error"));
        }
        if self.vault.busy() {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                if self.vault.connecting && ui.button(lang.t("cancel")).clicked() {
                    self.vault.cancel_login();
                }
            });
        }
        let Some(link) = &self.link else {
            if !self.vault.busy() {
                self.login(ui, lang);
            }
            return;
        };
        let (mut view, failed) = {
            let state = link.state.lock().unwrap();
            (state.view.clone(), state.links.failed)
        };
        let status = match view.phase {
            Phase::Connecting => "stream-connecting",
            Phase::Connected => "stream-connected",
            Phase::Retry => "stream-retry",
            Phase::Failed(key) => key,
        };
        let stop = ui.horizontal_wrapped(|ui| {
            ui.label(format!("127.0.0.1:{} · {}", self.port, lang.t(status)));
            ui.button(lang.t("obs-disconnect")).clicked()
        });
        if stop.inner {
            self.link = None;
            return;
        }
        if view.phase != Phase::Connected {
            return;
        }
        ui.strong(format!(
            "{} · {} · {}",
            lang.t("obs-program"),
            view.collection,
            view.program
        ));
        rehearsal::controls(ui, lang, doc, link, &mut view);
        if failed {
            ui.colored_label(ui.visuals().warn_fg_color, lang.t("obs-map-error"));
        } else if self.path.is_none() || view.scenes.values().any(Option::is_none) {
            ui.weak(lang.t("obs-session"));
        }
        let scenes = doc.scene_ids();
        for name in view.scenes.keys() {
            let mut selected = view.mappings.get(name).cloned();
            let row = |ui: &mut Ui| {
                ui.add(egui::Label::new(name).truncate())
                    .on_hover_text(name);
            };
            let mut picker = |ui: &mut Ui| {
                egui::ComboBox::from_id_salt(("obs-map", view.generation, name))
                    .width(ui.available_width().max(1.))
                    .truncate()
                    .selected_text(label(lang, doc, selected.as_ref()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut selected, None, lang.t("stream-none"));
                        for target in scenes.iter().map(|id| Target::Scene((*id).into())).chain(
                            doc.playlists
                                .iter()
                                .filter(|(_, list)| !list.items.is_empty())
                                .map(|(name, _)| Target::Playlist(name.clone())),
                        ) {
                            let text = label(lang, doc, Some(&target));
                            ui.selectable_value(&mut selected, Some(target), text);
                        }
                    });
            };
            if ui.available_width() >= 370. {
                ui.columns(2, |cols| {
                    row(&mut cols[0]);
                    picker(&mut cols[1]);
                });
            } else {
                row(ui);
                picker(ui);
            }
            if selected.as_ref() != view.mappings.get(name) {
                let mut state = link.state.lock().unwrap();
                if state.view.phase == Phase::Connected
                    && view.generation == state.view.generation
                    && state.view.scenes.contains_key(name)
                {
                    if let Some(target) = selected {
                        state.view.mappings.insert(name.clone(), target);
                    } else {
                        state.view.mappings.remove(name);
                    }
                    if state.view.program == *name {
                        state.pending = None;
                    }
                    let State { links, view, .. } = &mut *state;
                    if let Some(update) = links.change(view, name) {
                        drop(state);
                        let failed = !update.save();
                        link.state.lock().unwrap().links.failed = failed;
                    }
                }
            }
        }
    }
}

fn valid(doc: &Project, target: &Target) -> bool {
    match target {
        Target::Scene(id) => doc.scenes.contains_key(id),
        Target::Playlist(name) => doc.playlists.get(name).is_some_and(|p| !p.items.is_empty()),
    }
}

fn label(lang: &I18n, doc: &Project, target: Option<&Target>) -> String {
    match target {
        Some(Target::Scene(id)) if let Some(scene) = doc.scenes.get(id) => {
            format!("{} · {} ({id})", lang.t("schedule-scene"), scene.name)
        }
        Some(Target::Playlist(name)) => format!("{} · {name}", lang.t("playlist")),
        _ => lang.t("stream-none"),
    }
}
