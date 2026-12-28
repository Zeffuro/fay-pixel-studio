use super::{
    accounts, encrypted,
    package::{self, Scope},
};
use crate::{Editor, Project, i18n::I18n};
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Ui};
use pixel_timeline::Target;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    thread::JoinHandle,
};
use zeroize::Zeroizing;

type Secret = Zeroizing<String>;
type Restore = JoinHandle<Result<(usize, crate::social::Options)>>;
#[cfg(test)]
mod tests;

mod review;

struct Loaded {
    scope: Scope,
    doc: Project,
    assets: tempfile::TempDir,
    logins: Option<Zeroizing<Vec<u8>>>,
}

#[derive(Default)]
pub(super) struct Dialog {
    path: Option<PathBuf>,
    name: String,
    merge: bool,
    backup: bool,
    kind: usize,
    scene: String,
    playlist: String,
    event: usize,
    pub(super) revision: Option<(String, u32)>,
    protected: bool,
    accounts: bool,
    password: Secret,
    confirm: Secret,
    error: String,
    review: Option<Box<Loaded>>,
    job: Option<JoinHandle<Result<Option<Loaded>>>>,
    restore: Option<Restore>,
}

impl Dialog {
    pub fn export(doc: &Project, selected: Option<&str>) -> Self {
        let scene = selected.or_else(|| doc.scene_ids().first().copied());
        Self {
            scene: scene.unwrap_or_default().into(),
            playlist: doc.selected.clone(),
            ..Default::default()
        }
    }

    pub fn import(path: PathBuf) -> Self {
        Self {
            protected: encrypted::protected(&path),
            name: path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: Some(path),
            ..Default::default()
        }
    }

    pub(super) fn from_library(
        name: String,
        merge: bool,
        root: &std::path::Path,
        bytes: &[u8],
        size: (u32, u32),
        kind: &str,
    ) -> Result<Self> {
        let assets = tempfile::Builder::new().prefix("media-").tempdir_in(root)?;
        let (doc, scope) = package::decode(bytes, assets.path())?;
        let valid = match scope {
            Scope::Backup => false,
            Scope::Scene(_) => matches!(kind, "scene" | "widget"),
            Scope::Playlist(_) => kind == "playlist",
            Scope::Event => kind == "event",
            Scope::All => kind == "collection",
        };
        ensure!(
            valid && doc.wall()?.size() == size,
            "Package does not match the catalog"
        );
        Ok(Self {
            name,
            merge,
            review: Some(Box::new(Loaded {
                scope,
                doc,
                assets,
                logins: None,
            })),
            ..Default::default()
        })
    }

    fn scope(&self) -> Scope {
        if self.backup {
            return Scope::Backup;
        }
        match self.kind {
            1 => Scope::Scene(self.scene.clone()),
            2 => Scope::Playlist(self.playlist.clone()),
            3 => Scope::Event,
            _ => Scope::All,
        }
    }

    fn sharing(&mut self, ui: &mut Ui, lang: &I18n, doc: &Project) -> bool {
        let t = |k| lang.t(k);
        ui.horizontal_wrapped(|ui| {
            crate::theme::tab_value(ui, &mut self.backup, false, t("pack-share"));
            crate::theme::tab_value(ui, &mut self.backup, true, t("pack-backup"));
        });
        if self.backup {
            ui.label(t("pack-private"));
            ui.checkbox(&mut self.protected, t("pack-encrypt"));
            if self.protected {
                ui.checkbox(&mut self.accounts, t("pack-accounts"));
                if self.accounts {
                    ui.weak(t("pack-privacy"));
                }
            } else {
                self.accounts = false;
                ui.weak(t("pack-encrypt-hint"));
            }
            return true;
        }
        self.protected = false;
        self.accounts = false;
        ui.label(t("pack-public"));
        for (i, key) in ["pack-all", "pack-scene", "pack-list", "calendar-title"]
            .iter()
            .enumerate()
        {
            ui.radio_value(&mut self.kind, i, t(key));
        }
        match self.kind {
            1 => {
                let name = doc
                    .scenes
                    .get(&self.scene)
                    .map(|s| s.name.as_str())
                    .unwrap_or_default();
                egui::ComboBox::from_id_salt("pack-scenes")
                    .selected_text(name)
                    .width(ui.available_width())
                    .truncate()
                    .show_ui(ui, |ui| {
                        for id in doc.scene_ids() {
                            ui.selectable_value(
                                &mut self.scene,
                                id.to_owned(),
                                &doc.scenes[id].name,
                            );
                        }
                    });
                doc.scenes.contains_key(&self.scene)
            }
            2 => {
                egui::ComboBox::from_id_salt("pack-lists")
                    .selected_text(&self.playlist)
                    .width(ui.available_width())
                    .truncate()
                    .show_ui(ui, |ui| {
                        for name in doc.playlists.keys() {
                            ui.selectable_value(&mut self.playlist, name.clone(), name);
                        }
                    });
                doc.playlists.contains_key(&self.playlist)
            }
            3 => {
                for (i, event) in doc.schedule.calendar.iter().enumerate() {
                    let name = match &event.cue.target {
                        Target::Playlist(key) => key,
                        Target::Scene(key) => doc.scenes.get(key).map(|s| &s.name).unwrap_or(key),
                    };
                    ui.radio_value(&mut self.event, i, format!("{} · {name}", event.at));
                }
                ui.weak(t("calendar-import"));
                self.event < doc.schedule.calendar.len()
            }
            _ => true,
        }
    }

    fn importing(&mut self, ui: &mut Ui, editor: &Editor) -> bool {
        let t = |k| editor.lang.t(k);
        ui.label(t("pack-warning"));
        if let Some(loaded) = &self.review {
            loaded.review(ui, editor);
        } else {
            if self.protected {
                ui.checkbox(&mut self.accounts, t("pack-restore"));
            }
            return true;
        }
        ui.radio_value(&mut self.merge, false, t("pack-recover"));
        ui.add_enabled_ui(editor.profiles.managed, |ui| {
            ui.radio_value(&mut self.merge, true, t("pack-merge"))
                .on_hover_text(t("pack-merge-hint"));
        });
        if self.merge {
            ui.weak(t("pack-merge-hint"));
            return editor.profiles.managed && editor.pixels.is_none() && !editor.video.busy();
        }
        ui.label(t("pack-name"));
        ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY));
        let name = self.name.trim();
        !name.is_empty()
            && !editor
                .profiles
                .catalog
                .names
                .iter()
                .any(|a| a.to_lowercase() == name.to_lowercase())
    }

    fn passwords(&mut self, ui: &mut Ui, lang: &I18n) -> bool {
        if !self.protected {
            self.password = Secret::default();
            self.confirm = Secret::default();
            return true;
        }
        ui.separator();
        let field = |ui: &mut Ui, key: &str, value: &mut Secret| {
            ui.label(lang.t(key));
            let mut field = egui::TextEdit::singleline(&mut **value)
                .password(true)
                .id_salt(key)
                .desired_width(f32::INFINITY)
                .char_limit(1024)
                .show(ui);
            field.state.clear_undoer();
        };
        field(ui, "pack-password", &mut self.password);
        if self.path.is_some() {
            return !self.password.is_empty();
        }
        field(ui, "pack-repeat", &mut self.confirm);
        ui.weak(lang.t("pack-length"));
        if !self.confirm.is_empty() && self.password != self.confirm {
            ui.colored_label(ui.visuals().warn_fg_color, lang.t("pack-password-mismatch"));
        }
        self.password.trim().chars().count() >= 12 && self.password == self.confirm
    }

    fn begin(&mut self, editor: &Editor) -> Result<()> {
        ensure!(editor.profiles.owns_lock(), "Profiles unavailable");
        let importing = self.path.is_some();
        let scope = self.scope();
        let Some(path) = self.path.clone().or_else(|| {
            rfd::FileDialog::new()
                .add_filter(editor.lang.t("pack-ext"), &["faypack"])
                .set_file_name(if self.backup {
                    "backup.faypack"
                } else {
                    "scenes.faypack"
                })
                .save_file()
        }) else {
            return Ok(());
        };
        let parent = editor
            .profiles
            .root
            .as_ref()
            .context("Profiles unavailable")?
            .clone();
        let mut doc = editor.doc.clone();
        if !importing && scope == Scope::Event {
            doc.schedule.calendar = vec![
                doc.schedule
                    .calendar
                    .get(self.event)
                    .context("Missing event")?
                    .clone(),
            ];
        }
        let protected = self.protected;
        let password = std::mem::take(&mut self.password);
        self.confirm = Secret::default();
        let logins = self.accounts && protected;
        let social = editor.settings.defaults.social.clone();
        let unlock_error = editor.lang.t("pack-unlock-error");
        self.job = Some(
            std::thread::Builder::new()
                .name("Profile transfer".into())
                .spawn(move || {
                    if importing {
                        let assets = tempfile::Builder::new()
                            .prefix("media-")
                            .tempdir_in(parent)?;
                        let ((doc, scope), credentials) = if protected {
                            let (plain, secrets) = encrypted::open(&path, &password)
                                .map_err(|_| anyhow::anyhow!(unlock_error))?;
                            let decoded = package::decode(&plain, assets.path())?;
                            ensure!(decoded.1 == Scope::Backup, "Expected a personal backup");
                            (decoded, (logins && !secrets.is_empty()).then_some(secrets))
                        } else {
                            (package::import(&path, assets.path())?, None)
                        };
                        return Ok(Some(Loaded {
                            scope,
                            doc,
                            assets,
                            logins: credentials,
                        }));
                    }
                    if protected {
                        ensure!(
                            scope == Scope::Backup,
                            "Only personal backups may include accounts"
                        );
                        let project = package::encode(&doc, &scope)?;
                        let secrets = if logins {
                            accounts::collect(&social)?
                        } else {
                            Zeroizing::default()
                        };
                        encrypted::seal(&path, &password, &project, &secrets)?;
                    } else {
                        package::export(&doc, &scope, &path)?;
                    }
                    Ok(None)
                })?,
        );
        Ok(())
    }

    fn finish(&mut self, editor: &mut Editor, loaded: Loaded) -> Result<()> {
        let Loaded {
            scope,
            doc,
            assets,
            logins,
        } = loaded;
        editor.profiles.check_catalog()?;
        if self.merge {
            ensure!(
                editor.profiles.managed && editor.pixels.is_none() && !editor.video.busy(),
                "Profile busy"
            );
            let next = merge(&editor.doc, doc, &scope)?;
            editor.profiles.flush(&next, &mut editor.saved)?;
            if editor.history.len() >= 32 {
                editor.history.remove(0);
            }
            editor
                .history
                .push(std::mem::replace(&mut editor.doc, next));
            editor.future.clear();
            editor.message = editor.lang.t("pack-merged");
            if scope == Scope::Event {
                editor.open_calendar();
            }
        } else {
            editor
                .profiles
                .add_profile(self.name.trim().to_owned(), &doc, false)?;
            editor.message = format!("{} · {}", editor.lang.t("pack-loaded"), self.name.trim());
        }
        if assets
            .path()
            .read_dir()
            .map_or(true, |mut it| it.next().is_some())
        {
            let _ = assets.keep();
        }
        if let Some(rev) = self.revision.take() {
            editor
                .profiles
                .library
                .record(editor.profiles.root.as_deref(), rev);
        }
        if let Some(bytes) = logins {
            let mut social = editor.settings.defaults.social.clone();
            match std::thread::Builder::new()
                .name("Restore saved accounts".into())
                .spawn(move || {
                    let count = accounts::restore(&bytes, &mut social)?;
                    Ok((count, social))
                }) {
                Ok(job) => self.restore = Some(job),
                Err(_) => editor.message = editor.lang.t("pack-vault-error"),
            }
        }
        Ok(())
    }
}

impl Editor {
    pub(crate) fn transferring(&self) -> bool {
        self.profiles
            .transfer
            .as_ref()
            .is_some_and(|d| d.job.is_some() || d.restore.is_some())
    }

    pub(super) fn package_dialog(&mut self, ui: &mut Ui) -> bool {
        let Some(mut dialog) = self.profiles.transfer.take() else {
            return false;
        };
        let mut close = false;
        if dialog.restore.as_ref().is_some_and(JoinHandle::is_finished) {
            let task = dialog.restore.take().unwrap();
            let status = match task.join() {
                Ok(Ok((n, social))) => {
                    self.settings.defaults.social = social;
                    self.settings.mark_dirty();
                    format!("{} · {n}", self.lang.t("pack-restored"))
                }
                _ => self.lang.t("pack-vault-error"),
            };
            self.message.push_str(&format!(" · {status}"));
            return true;
        }
        if dialog.job.as_ref().is_some_and(JoinHandle::is_finished) {
            let task = dialog.job.take().unwrap();
            let result = task
                .join()
                .unwrap_or_else(|_| anyhow::bail!("Transfer interrupted"));
            match result {
                Ok(Some(loaded)) => dialog.review = Some(Box::new(loaded)),
                Ok(None) => {
                    self.message = self.lang.t("pack-saved");
                    return true;
                }
                Err(err) => dialog.error = format!("{err:#}"),
            }
        }
        let importing = dialog.path.is_some() || dialog.review.is_some();
        let t = |k| self.lang.t(k);
        let mut accept = false;
        let response = egui::Modal::new("profile-transfer".into()).show(ui.ctx(), |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 60.).clamp(240., 475.));
            ui.spacing_mut().item_spacing.y = 7.;
            ui.spacing_mut().button_padding = egui::vec2(10., 5.);
            ui.heading(t(if importing {
                "pack-import"
            } else {
                "pack-export"
            }));
            ui.separator();
            if dialog.job.is_some() || dialog.restore.is_some() {
                ui.spinner();
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            let body = (ui.ctx().content_rect().height() - 160.).clamp(96., 460.);
            let mut valid = false;
            egui::ScrollArea::vertical()
                .max_height(body)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    valid = if importing {
                        dialog.importing(ui, self)
                    } else {
                        dialog.sharing(ui, &self.lang, &self.doc)
                    };
                    if dialog.review.is_none() {
                        valid &= dialog.passwords(ui, &self.lang);
                    }
                    if !dialog.error.is_empty() {
                        ui.colored_label(ui.visuals().error_fg_color, &dialog.error);
                    }
                });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        valid,
                        egui::Button::new(t(if !importing {
                            "pack-save"
                        } else if dialog.review.is_none() {
                            "preview"
                        } else if dialog.merge {
                            "pack-merge"
                        } else {
                            "pack-recover"
                        }))
                        .selected(true),
                    )
                    .clicked()
                {
                    dialog.error.clear();
                    accept = true;
                }
                close = ui.button(t("cancel")).clicked();
            });
        });
        if accept {
            if let Some(loaded) = dialog.review.take() {
                match dialog.finish(self, *loaded) {
                    Ok(()) if dialog.restore.is_none() => return true,
                    Ok(()) => {}
                    Err(err) if dialog.path.is_none() => {
                        self.message = format!("{err:#}");
                        return true;
                    }
                    Err(err) => dialog.error = format!("{err:#}"),
                }
            } else if let Err(e) = dialog.begin(self) {
                dialog.error = format!("{e:#}");
            }
        }
        if dialog.job.is_some() || dialog.restore.is_some() || (!close && !response.should_close())
        {
            self.profiles.transfer = Some(dialog);
        }
        true
    }
}

fn merge(current: &Project, mut incoming: Project, scope: &Scope) -> Result<Project> {
    let mut next = current.clone();
    next.scene_order = next.scene_ids().into_iter().map(str::to_owned).collect();
    let mut scenes = HashMap::new();
    next.scene_library
        .folders
        .extend(incoming.scene_library.folders.iter().cloned());
    let mut used: HashSet<_> = next.scenes.values().map(|s| s.name.clone()).collect();
    for old in incoming
        .scene_ids()
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>()
    {
        let mut scene = incoming.scenes.remove(&old).context("Scene missing")?;
        scene.name = unique(scene.name, &mut used);
        let id = next.insert_scene(scene);
        if incoming.scene_library.favorites.contains(&old) {
            next.scene_library.favorites.insert(id.clone());
        }
        if let Some(folder) = incoming.scene_library.assignments.remove(&old) {
            next.scene_library.assignments.insert(id.clone(), folder);
        }
        if next.scene_order.is_empty() {
            next.scene_order.push(id.clone());
        }
        scenes.insert(old, id);
    }
    for id in scenes.values() {
        for layer in &mut next.scenes.get_mut(id).unwrap().layers {
            if let Some(old) = layer.component_id() {
                layer.settings["id"] = scenes.get(old).context("Unknown component")?.clone().into();
            }
        }
    }
    let mut used: HashSet<_> = next.playlists.keys().cloned().collect();
    let lists: HashMap<_, _> = incoming
        .playlists
        .keys()
        .map(|key| (key.clone(), unique(key.clone(), &mut used)))
        .collect();
    let mut scene_only = matches!(scope, Scope::Scene(_));
    if *scope == Scope::Event {
        ensure!(
            next.schedule.calendar.len() < 128,
            "Too many calendar events"
        );
        let mut event = incoming.schedule.calendar.pop().context("Missing event")?;
        event.enabled = false;
        scene_only = matches!(event.cue.target, Target::Scene(_));
        match &mut event.cue.target {
            Target::Scene(key) => *key = scenes.get(key).context("Missing scene")?.clone(),
            Target::Playlist(key) => *key = lists.get(key).context("Missing playlist")?.clone(),
        }
        next.schedule.calendar.push(event);
    }
    if !scene_only {
        for (old, mut list) in incoming.playlists {
            for item in &mut list.items {
                let (target, ids) = match &mut item.target {
                    Target::Scene(key) => (key, &scenes),
                    Target::Playlist(key) => (key, &lists),
                };
                *target = ids.get(target).context("Unknown target")?.clone();
            }
            next.playlists.insert(lists[&old].clone(), list);
        }
    }
    for (name, data) in incoming.pixel_library.iter() {
        next.save_sprite(name, data.to_string())?;
    }
    next.validate()?;
    Ok(next)
}

fn unique(base: String, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    (2..)
        .map(|i| format!("{base} ({i})"))
        .find(|s| used.insert(s.clone()))
        .unwrap()
}
