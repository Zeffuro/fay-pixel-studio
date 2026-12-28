use super::{Editor, Profiles, save_new};
use crate::i18n::I18n;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local, Utc};
use eframe::egui::{self, Ui};
use pixel_show::Project;
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(test)]
mod tests;

const KEEP: usize = 10;
const INTERVAL: i64 = 5 * 60;

fn versions(dir: &Path) -> Result<Vec<i64>> {
    match dir.symlink_metadata() {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        info => ensure!(info?.is_dir(), "Invalid backup directory"),
    }
    let mut stamps: Vec<i64> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(stamp) = name
            .to_str()
            .and_then(|s| s.strip_prefix("version-"))
            .and_then(|s| s.strip_suffix(".pixelproject"))
            .filter(|s| s.len() == 10 && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse().ok())
            && entry.file_type()?.is_file()
        {
            stamps.push(stamp);
        }
    }
    stamps.sort_unstable_by(|a, b| b.cmp(a));
    Ok(stamps)
}

fn version_path(dir: &Path, stamp: i64) -> PathBuf {
    dir.join(format!("version-{stamp:010}.pixelproject"))
}

struct Capture {
    old: Project,
    dir: PathBuf,
    stamps: Vec<i64>,
}

impl Capture {
    fn prepare(path: &Path, doc: &Project, now: i64) -> Result<Option<Self>> {
        if !path.try_exists()? {
            return Ok(None);
        }
        let dir = path.with_extension("backups");
        let stamps = versions(&dir)?;
        if stamps
            .iter()
            .any(|stamp| (0..INTERVAL).contains(&(now - stamp)))
        {
            return Ok(None);
        }
        ensure!(path.symlink_metadata()?.is_file(), "Invalid profile file");
        let old = Project::load(path)?;
        Ok((old != *doc).then_some(Self { old, dir, stamps }))
    }

    fn write(self, now: i64) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        ensure!(
            self.dir.symlink_metadata()?.is_dir(),
            "Invalid backup directory"
        );
        // Retry any failed pruning before allowing the history to grow again.
        for &stamp in self.stamps.iter().skip(KEEP) {
            fs::remove_file(version_path(&self.dir, stamp))?;
        }
        save_new(&self.old, &version_path(&self.dir, now))?;
        if let Some(&stamp) = self.stamps.get(KEEP - 1) {
            fs::remove_file(version_path(&self.dir, stamp))?;
        }
        Ok(())
    }
}

impl Profiles {
    pub fn save(&mut self, doc: &Project) -> Result<()> {
        self.save_at(doc, Utc::now().timestamp())
    }

    fn save_at(&mut self, doc: &Project, now: i64) -> Result<()> {
        let path = self.path(self.catalog.ids[self.catalog.active])?;
        fs::create_dir_all(path.parent().unwrap())?;
        let backup = if self.owns_lock() && !self.catalog.backups_disabled {
            Capture::prepare(&path, doc, now)
        } else {
            Ok(None)
        };
        // A failed save must not consume a version or evict a good one.
        doc.save(&path)?;
        let result = match backup {
            Ok(None) => return Ok(()),
            Ok(Some(capture)) => capture.write(now),
            Err(error) => Err(error),
        };
        self.backup_error = result.err().map(|err| format!("{err:#}"));
        Ok(())
    }

    fn enable_backups(&mut self, enabled: bool) -> Result<()> {
        self.check_catalog()?;
        let mut next = self.catalog.clone();
        next.backups_disabled = !enabled;
        self.commit(next)?;
        self.backup_error = None;
        Ok(())
    }

    pub(super) fn backup_menu(&mut self, ui: &mut Ui, lang: &I18n) {
        let mut label = egui::RichText::new(lang.t("profile-backups"));
        if self.backup_error.is_some() {
            label = label.color(ui.visuals().warn_fg_color);
        }
        if ui
            .add_enabled(self.owns_lock(), egui::Button::new(label))
            .clicked()
        {
            let mut dialog = Dialog::default();
            dialog.select(self, self.catalog.active);
            self.backups = Some(dialog);
            ui.close();
        }
    }
}

#[derive(Default)]
pub(super) struct Dialog {
    index: usize,
    stamps: Vec<i64>,
    selected: usize,
    preview: Option<Box<Project>>,
    name: String,
    error: String,
}

impl Dialog {
    fn dir(&self, profiles: &Profiles) -> Result<PathBuf> {
        let id = profiles
            .catalog
            .ids
            .get(self.index)
            .context("Unknown profile")?;
        Ok(profiles.path(*id)?.with_extension("backups"))
    }

    fn read(&self, profiles: &Profiles) -> Result<Project> {
        let dir = self.dir(profiles)?;
        let stamp = *self.stamps.get(self.selected).context("Missing backup")?;
        let path = version_path(&dir, stamp);
        ensure!(
            dir.symlink_metadata()?.is_dir() && path.symlink_metadata()?.is_file(),
            "Invalid backup"
        );
        Project::load(&path)
    }

    fn select(&mut self, profiles: &Profiles, index: usize) {
        *self = Self {
            index,
            ..Default::default()
        };
        match self.dir(profiles).and_then(|dir| versions(&dir)) {
            Ok(stamps) => {
                self.stamps = stamps;
                if !self.stamps.is_empty() {
                    self.load(profiles, 0);
                }
            }
            Err(err) => self.error = format!("{err:#}"),
        }
    }

    fn load(&mut self, profiles: &Profiles, selected: usize) {
        self.selected = selected;
        self.preview = None;
        self.error.clear();
        match self.read(profiles) {
            Ok(doc) => self.preview = Some(Box::new(doc)),
            Err(err) => self.error = format!("{err:#}"),
        }
    }

    fn valid(&self, profiles: &Profiles) -> bool {
        let name = self.name.trim().to_lowercase();
        self.preview.is_some()
            && !name.is_empty()
            && !profiles
                .catalog
                .names
                .iter()
                .any(|n| n.to_lowercase() == name)
    }

    fn restore(&self, profiles: &mut Profiles) -> Result<()> {
        profiles.check_catalog()?;
        ensure!(self.valid(profiles), "Invalid profile name or backup");
        let mut doc = self.read(profiles)?;
        ensure!(Some(&doc) == self.preview.as_deref(), "Backup changed");
        crate::schedule::disarm(&mut doc);
        profiles.add_profile(self.name.trim().to_owned(), &doc, false)
    }

    fn body(&mut self, ui: &mut Ui, profiles: &mut Profiles, lang: &I18n) {
        let mut enabled = !profiles.catalog.backups_disabled;
        if ui
            .checkbox(&mut enabled, lang.t("profile-backup-enable"))
            .changed()
            && let Err(err) = profiles.enable_backups(enabled)
        {
            self.error = format!("{err:#}");
        }
        ui.weak(lang.t("profile-backup-hint"));
        if let Some(error) = &profiles.backup_error {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("{}  {error}", lang.t("profile-backup-error")),
            );
        }
        ui.separator();
        let names = &profiles.catalog.names;
        let mut index = self.index;
        egui::ComboBox::from_id_salt("backup-profile")
            .selected_text(&names[index])
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut index, i, name);
                }
            });
        if index != self.index {
            self.select(profiles, index);
        }
        if self.stamps.is_empty() {
            if self.error.is_empty() {
                ui.label(lang.t("profile-backup-empty"));
            }
            return;
        }
        let mut selected = self.selected;
        egui::ComboBox::from_id_salt("backup-version")
            .selected_text(date(self.stamps[selected]))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (i, &stamp) in self.stamps.iter().enumerate() {
                    ui.selectable_value(&mut selected, i, date(stamp));
                }
            });
        if selected != self.selected {
            self.load(profiles, selected);
        }
        if let Some(doc) = self.preview.as_deref() {
            summary(ui, lang, doc, true);
            ui.separator();
            ui.label(lang.t("pack-name"));
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .char_limit(48)
                    .desired_width(f32::INFINITY),
            );
        }
    }
}

fn date(stamp: i64) -> String {
    DateTime::from_timestamp(stamp, 0)
        .unwrap()
        .with_timezone(&Local)
        .format("%Y-%m-%d  %H:%M:%S %:z")
        .to_string()
}

pub(super) fn summary(ui: &mut Ui, lang: &I18n, doc: &Project, backup: bool) {
    ui.strong(lang.t("preview"));
    let names = doc
        .scene_ids()
        .into_iter()
        .take(6)
        .map(|id| doc.scenes[id].name.chars().take(48).collect::<String>())
        .collect::<Vec<_>>()
        .join(", ");
    let more = if doc.scenes.len() > 6 { "…" } else { "" };
    ui.label(format!(
        "{} ({})  {names}{more}",
        lang.t("scenes"),
        doc.scenes.len()
    ));
    ui.label(format!(
        "{} ({})  {}",
        lang.t("tray-playlists"),
        doc.playlists.len(),
        doc.selected.chars().take(96).collect::<String>()
    ));
    if let Ok(sequence) = doc.sequence() {
        ui.weak(lang.summary(sequence.items().len(), sequence.duration_ms()));
    }
    if !backup {
        if let Ok(wall) = doc.wall() {
            let (w, h) = wall.size();
            ui.label(format!("{}  {w}×{h}", lang.t("wall-canvas")));
        }
        return;
    }
    let sizes = doc
        .panels
        .iter()
        .map(|p| format!("{}×{} · {}%", p.width, p.height, p.brightness))
        .collect::<Vec<_>>()
        .join(", ");
    ui.label(format!("{}  {sizes}", lang.t("outputs")));
}

impl Editor {
    pub(super) fn backup_dialog(&mut self, ui: &mut Ui) -> bool {
        let Some(mut dialog) = self.profiles.backups.take() else {
            return false;
        };
        let mut close = false;
        let mut restore = false;
        let modal = egui::Modal::new("profile-backups".into()).show(ui.ctx(), |ui| {
            let size = ui.ctx().content_rect().size();
            ui.set_width((size.x - 60.).clamp(220., 470.));
            ui.heading(self.lang.t("profile-backups"));
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height((size.y - 165.).clamp(70., 475.))
                .show(ui, |ui| {
                    dialog.body(ui, &mut self.profiles, &self.lang);
                    if !dialog.error.is_empty() {
                        ui.colored_label(ui.visuals().error_fg_color, &dialog.error);
                    }
                });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                restore = ui
                    .add_enabled(
                        dialog.valid(&self.profiles) && self.pending.is_none() && !self.closing,
                        egui::Button::new(self.lang.t("profile-backup-restore")),
                    )
                    .clicked();
                close = ui.button(self.lang.t("close")).clicked();
            });
        });
        if !close && !modal.should_close() {
            if restore {
                match dialog.restore(&mut self.profiles) {
                    Ok(()) => {
                        self.message =
                            format!("{} · {}", self.lang.t("profile-new"), dialog.name.trim());
                        return true;
                    }
                    Err(err) => dialog.error = format!("{err:#}"),
                }
            }
            self.profiles.backups = Some(dialog);
        }
        true
    }
}
