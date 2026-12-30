use crate::{Editor, Pending, startup};
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Ui};
use pixel_show::{Project, atomic_write};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod accounts;
mod autosave;
mod backups;
mod encrypted;
mod library;
mod package;
mod removal;
mod transfer;

fn save_new(doc: &Project, path: &Path) -> Result<()> {
    let dir = path.parent().context("Missing project directory")?;
    let temp = tempfile::NamedTempFile::new_in(dir)?.into_temp_path();
    doc.save(&temp)?;
    temp.persist_noclobber(path)?;
    Ok(())
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Catalog {
    active: usize,
    names: Vec<String>,
    ids: Vec<usize>,
    #[serde(default)]
    blank_default: bool,
    #[serde(default)]
    backups_disabled: bool,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            active: 0,
            names: vec!["Default".into()],
            ids: vec![0],
            blank_default: true,
            backups_disabled: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    New,
    Copy,
    Rename,
    Remove(usize),
}

#[derive(Default)]
pub struct Profiles {
    lock: Option<std::fs::File>,
    check_at: Option<std::time::Instant>,
    root: Option<PathBuf>,
    catalog: Catalog,
    pub managed: bool,
    autosave: autosave::Autosave,
    dialog: Option<Action>,
    transfer: Option<transfer::Dialog>,
    library: library::Library,
    backups: Option<backups::Dialog>,
    backup_error: Option<String>,
    sample: bool,
    name: String,
}

impl Profiles {
    pub(crate) fn editing(&self) -> bool {
        self.dialog.is_some() || self.transfer.is_some() || self.backups.is_some()
    }

    pub fn obs_path(&self) -> Option<PathBuf> {
        self.managed_path().map(|p| p.with_extension("obs.json"))
    }

    pub fn schedule_path(&self) -> Option<PathBuf> {
        self.managed_path().map(|p| p.with_extension("fired.json"))
    }

    fn managed_path(&self) -> Option<PathBuf> {
        (self.managed && self.owns_lock())
            .then(|| self.path(self.catalog.ids[self.catalog.active]).ok())
            .flatten()
    }

    pub fn owns_lock(&self) -> bool {
        self.lock.is_some()
    }

    pub fn load(accept_existing: bool) -> Result<Option<Self>> {
        Self::acquire(
            startup::dirs()?.data_local_dir().join("profiles"),
            accept_existing,
        )
    }

    fn acquire(root: PathBuf, accept_existing: bool) -> Result<Option<Self>> {
        std::fs::create_dir_all(&root)?;
        let lock = std::fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("studio.lock"))?;
        match lock.try_lock() {
            Ok(()) => {
                let first = !root.join("profiles.json").try_exists()?;
                let mut profiles = Self::read(root)?;
                profiles.lock = Some(lock);
                if first {
                    profiles.commit(profiles.catalog.clone())?;
                }
                Ok(Some(profiles))
            }
            Err(std::fs::TryLockError::WouldBlock) if accept_existing => {
                atomic_write(&root.join("show.request"), b"")?;
                Ok(None)
            }
            Err(std::fs::TryLockError::WouldBlock) => Ok(Some(Self::default())),
            Err(error) => Err(error.into()),
        }
    }

    pub fn restore_requested(&mut self, ctx: &egui::Context) -> bool {
        let Some(root) = &self.root else { return false };
        let now = std::time::Instant::now();
        let due = self.check_at.get_or_insert(now);
        let check = now >= *due;
        if check {
            *due = now + std::time::Duration::from_secs(1);
        }
        ctx.request_repaint_after(*due - now);
        check && std::fs::remove_file(root.join("show.request")).is_ok()
    }

    fn read(root: PathBuf) -> Result<Self> {
        let index = root.join("profiles.json");
        let catalog: Catalog = if index.try_exists()? {
            ensure!(
                index.metadata()?.len() <= 1024 * 1024,
                "Invalid profile list"
            );
            serde_json::from_slice(&std::fs::read(index)?)?
        } else {
            let mut catalog = Catalog::default();
            // Older installs saved profile zero before writing a catalog.
            if root.join("0.pixelproject").try_exists()? {
                catalog.names[0] = "North Pole".into();
            }
            catalog
        };
        ensure!(
            catalog.active < catalog.names.len()
                && catalog.ids.len() == catalog.names.len()
                && catalog.ids.windows(2).all(|pair| pair[0] < pair[1]),
            "Invalid profile list"
        );
        Ok(Self {
            root: Some(root),
            catalog,
            ..Default::default()
        })
    }

    fn path(&self, id: usize) -> Result<PathBuf> {
        Ok(self
            .root
            .as_ref()
            .context("Profiles unavailable")?
            .join(format!("{id}.pixelproject")))
    }

    fn check_catalog(&self) -> Result<()> {
        ensure!(self.owns_lock(), "Profiles unavailable");
        let root = self.root.as_ref().context("Profiles unavailable")?;
        ensure!(
            root.join("profiles.json").is_file()
                && Self::read(root.clone())?.catalog == self.catalog,
            "Profile list changed"
        );
        Ok(())
    }

    fn commit(&mut self, next: Catalog) -> Result<()> {
        let root = self.root.as_ref().context("Profiles unavailable")?;
        std::fs::create_dir_all(root)?;
        let bytes = serde_json::to_vec_pretty(&next)?;
        ensure!(bytes.len() <= 1024 * 1024, "Profile list too large");
        atomic_write(&root.join("profiles.json"), &bytes)?;
        self.catalog = next;
        Ok(())
    }

    fn read_project(&self, id: usize, startup: &startup::Startup) -> Result<Project> {
        ensure!(id < self.catalog.names.len(), "Unknown profile");
        let path = self.path(self.catalog.ids[id])?;
        if self.catalog.ids[id] == 0 && !path.try_exists()? {
            if self.catalog.blank_default {
                return Ok(Project::default());
            }
            let mut doc = startup::north_pole()?;
            startup.apply(&mut doc, false);
            Ok(doc)
        } else {
            Project::load(&path)
        }
    }

    pub fn current(&self, startup: &startup::Startup) -> Result<Project> {
        self.read_project(self.catalog.active, startup)
    }

    fn create(&mut self, name: String, doc: &Project) -> Result<()> {
        self.add_profile(name, doc, true)
    }

    fn add_profile(&mut self, name: String, doc: &Project, activate: bool) -> Result<()> {
        let mut next = self.catalog.clone();
        let mut id = *next.ids.last().context("Missing profile")?;
        let path = loop {
            id = id.checked_add(1).context("No profile ID available")?;
            let path = self.path(id)?;
            if !removal::reserved(&path)? {
                break path;
            }
        };
        next.ids.push(id);
        if activate {
            next.active = next.names.len();
        }
        next.names.push(name);
        ensure!(
            serde_json::to_vec_pretty(&next)?.len() <= 1024 * 1024,
            "Profile list too large"
        );
        std::fs::create_dir_all(path.parent().unwrap())?;
        save_new(doc, &path)?;
        if let Err(error) = self.commit(next) {
            std::fs::remove_file(&path).context("Failed to undo profile creation")?;
            return Err(error);
        }
        Ok(())
    }

    pub fn select(&mut self, id: usize, startup: &startup::Startup) -> Result<Project> {
        let doc = self.read_project(id, startup)?;
        self.commit(Catalog {
            active: id,
            ..self.catalog.clone()
        })?;
        Ok(doc)
    }

    pub fn title(&self) -> &str {
        &self.catalog.names[self.catalog.active]
    }
}

impl Editor {
    pub fn save_profile(&mut self) -> bool {
        if self.profiles.managed && self.dirty() {
            if let Err(error) = self.profiles.flush(&self.doc, &mut self.saved) {
                self.message = format!("{error:#}");
                return false;
            }
            self.message.clear();
        }
        true
    }

    pub fn profile_menu(&mut self, ui: &mut Ui) {
        let current = self.scene_id().map(str::to_owned);
        let p = &mut self.profiles;
        let label = if p.managed {
            format!("{}   {}", self.lang.t("profiles"), p.title())
        } else {
            self.lang.t("profiles")
        };
        crate::toolbar::Icon::Profile.menu(ui, label, |ui| {
            if p.root.is_none() {
                ui.label(self.lang.t("profile-error"));
                return;
            }
            ui.weak(self.lang.t("profiles"));
            let can_remove = p.managed && p.owns_lock();
            egui::ScrollArea::vertical()
                .max_height(240.)
                .show(ui, |ui| {
                    for (id, name) in p.catalog.names.iter().enumerate() {
                        let selected = p.managed && p.catalog.active == id;
                        ui.horizontal(|ui| {
                            let enabled = can_remove && !selected;
                            let hint = if enabled {
                                "profile-remove"
                            } else {
                                "profile-remove-switch"
                            };
                            if crate::toolbar::Icon::Delete
                                .compact(ui, self.lang.t(hint), enabled)
                                .clicked()
                            {
                                p.dialog = Some(Action::Remove(p.catalog.ids[id]));
                                ui.close();
                            }
                            if ui.selectable_label(selected, name).clicked() {
                                if !selected {
                                    self.pending = Some(Pending::Profile(id));
                                }
                                ui.close();
                            }
                        });
                    }
                });
            ui.separator();
            for (action, key) in [
                (Action::New, "profile-new"),
                (Action::Copy, "profile-copy"),
                (Action::Rename, "profile-rename"),
            ] {
                if ui
                    .add_enabled(
                        action != Action::Rename || p.managed,
                        egui::Button::new(self.lang.t(key)),
                    )
                    .clicked()
                {
                    p.name = if action == Action::Rename {
                        p.title().to_owned()
                    } else {
                        String::new()
                    };
                    p.sample = false;
                    p.dialog = Some(action);
                    ui.close();
                }
            }
            ui.separator();
            p.backup_menu(ui, &self.lang);
            if ui.button(self.lang.t("pack-export")).clicked() {
                p.transfer = Some(transfer::Dialog::export(&self.doc, current.as_deref()));
                ui.close();
            }
            if ui.button(self.lang.t("template-import")).clicked() {
                ui.close();
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(self.lang.t("pack-ext"), &["faypack"])
                    .pick_file()
                {
                    p.transfer = Some(transfer::Dialog::import(path));
                }
            }
        });
    }

    pub fn profile_dialog(&mut self, ui: &mut Ui) {
        if self.package_dialog(ui) || self.backup_dialog(ui) {
            return;
        }
        let p = &mut self.profiles;
        let Some(action) = p.dialog else { return };
        let heading = match action {
            Action::New => "profile-new",
            Action::Copy => "profile-copy",
            Action::Rename => "profile-rename",
            Action::Remove(id) => return self.remove_profile_dialog(ui, id),
        };
        let mut accept = false;
        let modal = egui::Modal::new("profile-name".into()).show(ui.ctx(), |ui| {
            ui.heading(self.lang.t(heading));
            if action == Action::New {
                ui.horizontal(|ui| {
                    ui.weak(self.lang.t("profile-template"));
                    ui.selectable_value(&mut p.sample, false, self.lang.t("profile-blank"));
                    ui.selectable_value(&mut p.sample, true, "North Pole");
                });
            }
            let field = ui.add(
                egui::TextEdit::singleline(&mut p.name)
                    .char_limit(48)
                    .hint_text(self.lang.t("name")),
            );
            if !field.lost_focus() && !ui.input(|i| i.pointer.any_down()) {
                field.request_focus();
            }
            let valid = !p.name.trim().is_empty()
                && !p
                    .catalog
                    .names
                    .iter()
                    .any(|n| n.to_lowercase() == p.name.trim().to_lowercase());
            ui.horizontal(|ui| {
                accept = ui
                    .add_enabled(valid, egui::Button::new(self.lang.t("save")))
                    .clicked()
                    || (valid
                        && field.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if ui.button(self.lang.t("cancel")).clicked() {
                    p.dialog = None;
                }
            });
        });
        if modal.should_close() {
            p.dialog = None;
            return;
        }
        if !accept {
            return;
        }
        p.dialog = None;
        let name = p.name.trim().to_owned();
        if action == Action::New {
            self.pending = Some(Pending::CreateProfile(name, p.sample));
            return;
        }
        if !self.save_profile() {
            return;
        }
        let p = &mut self.profiles;
        let result = if action == Action::Rename {
            let mut next = p.catalog.clone();
            next.names[next.active] = name;
            p.commit(next)
        } else {
            p.create(name, &self.doc)
        };
        match result {
            Ok(()) => {
                p.managed = true;
                self.imported_from = None;
                self.path = None;
                self.saved = self.doc.clone();
                self.message.clear();
                if action == Action::Copy {
                    p.reset_submission();
                    self.broadcast.reset_automation();
                    self.save_schedule_history();
                }
            }
            Err(error) => self.message = format!("{error:#}"),
        }
    }

    pub fn new_profile(&mut self, name: String, sample: bool) -> Result<Project> {
        let doc = if sample {
            startup::north_pole()?
        } else {
            Project::default()
        };
        self.profiles.create(name, &doc)?;
        Ok(doc)
    }
}

#[test]
fn legacy_first_profile_keeps_saved_content_and_title() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut doc = Project::default();
    doc.panels[0].brightness = 42;
    doc.save(&dir.path().join("0.pixelproject"))?;
    for _ in 0..2 {
        let p = Profiles::acquire(dir.path().into(), true)?.unwrap();
        assert_eq!(p.title(), "North Pole");
        assert_eq!(p.current(&Default::default())?, doc);
    }
    Ok(())
}

#[test]
fn profiles_keep_independent_projects_and_failed_switch_does_not_change_default() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("fay-profiles-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let mut p = Profiles::acquire(dir.clone(), true)?.unwrap();
    assert!(Profiles::acquire(dir.clone(), true)?.is_none());
    assert!(p.restore_requested(&egui::Context::default()));
    assert_eq!(p.title(), "Default");
    assert_eq!(p.current(&Default::default())?, Project::default());
    let mut a = Project::default();
    a.panels[0].brightness = 13;
    p.save(&a)?;
    let b = Project::default();
    std::fs::write(p.path(1)?, b"interrupted creation")?;
    p.create("../second".into(), &b)?;
    drop(p);
    let mut p = Profiles::acquire(dir.clone(), true)?.unwrap();
    let startup = startup::Startup {
        address: "panel".into(),
        autoplay: true,
        ..Default::default()
    };
    assert_eq!(p.current(&startup)?, b);
    assert_eq!(p.select(0, &startup)?, a);
    assert!(p.select(2, &startup).is_err());
    assert_eq!(std::fs::read(p.path(1)?)?, b"interrupted creation");
    std::fs::remove_file(p.path(1)?)?;
    std::fs::remove_file(p.path(2)?)?;
    assert!(p.select(1, &startup).is_err());
    assert_eq!(Profiles::read(dir.clone())?.current(&startup)?, a);
    std::fs::remove_file(p.path(0)?)?;
    drop(p);
    std::fs::remove_file(dir.join("studio.lock"))?;
    std::fs::remove_file(dir.join("profiles.json"))?;
    std::fs::remove_dir(dir)?;
    Ok(())
}
