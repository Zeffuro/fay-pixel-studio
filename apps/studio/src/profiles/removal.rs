use super::{Editor, Profiles};
use crate::i18n::I18n;
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Ui};
use pixel_show::Project;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};

fn entry(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn reserved(path: &Path) -> Result<bool> {
    Ok(entry(path)?.is_some()
        || entry(&path.with_extension("fired.json"))?.is_some()
        || entry(&path.with_extension("obs.json"))?.is_some())
}

impl Profiles {
    fn inactive(&self, id: usize) -> Option<usize> {
        let index = self.catalog.ids.binary_search(&id).ok()?;
        (self.managed && self.owns_lock() && index != self.catalog.active).then_some(index)
    }

    fn remove_inactive(
        &mut self,
        id: usize,
        doc: &Project,
        saved: &mut Project,
    ) -> Result<Option<PathBuf>> {
        let index = self.inactive(id).context("Profile unavailable")?;
        let root = self.root.clone().context("Profiles unavailable")?;
        ensure!(
            Self::read(root)?.catalog == self.catalog,
            "Profile list changed"
        );
        let path = self.path(id)?;
        let recovery = entry(&path)?.filter(Metadata::is_file).map(|_| path);
        if doc != saved {
            self.flush(doc, saved)?;
        }
        let mut next = self.catalog.clone();
        next.ids.remove(index);
        next.names.remove(index);
        if index < next.active {
            next.active -= 1;
        }
        // Keep project and schedule files in place so relative media links still resolve.
        self.commit(next)?;
        Ok(recovery)
    }
}

fn confirm_removal(ui: &mut Ui, lang: &I18n, name: &str) -> Option<bool> {
    let mut decision = None;
    let modal = egui::Modal::new("remove-profile".into()).show(ui.ctx(), |ui| {
        let size = ui.ctx().content_rect().size();
        ui.set_width((size.x - 60.).clamp(180., 390.));
        ui.vertical(|ui| {
            ui.heading(lang.t("profile-remove"));
            egui::ScrollArea::vertical()
                .max_height((size.y - 135.).clamp(55., 240.))
                .show(ui, |ui| {
                    ui.strong(name);
                    ui.label(lang.t("profile-remove-confirm"));
                });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.button(lang.t("cancel")).clicked() {
                    decision = Some(false);
                }
                if ui.button(lang.t("remove")).clicked() {
                    decision = Some(true);
                }
            });
        });
    });
    if modal.should_close() {
        return Some(false);
    }
    decision
}

impl Editor {
    pub(super) fn remove_profile_dialog(&mut self, ui: &mut Ui, id: usize) {
        let p = &mut self.profiles;
        let Some(index) = p
            .inactive(id)
            .filter(|_| self.pending.is_none() && !self.closing)
        else {
            p.dialog = None;
            return;
        };
        let Some(remove) = confirm_removal(ui, &self.lang, &p.catalog.names[index]) else {
            return;
        };
        p.dialog = None;
        if remove {
            self.message = match p.remove_inactive(id, &self.doc, &mut self.saved) {
                Ok(Some(path)) => {
                    format!("{} · {}", self.lang.t("profile-removed"), path.display())
                }
                Ok(None) => self.lang.t("profile-removed"),
                Err(error) => format!("{error:#}"),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use egui::{Event, RawInput, Rect, Shape};

    fn setup() -> Result<(tempfile::TempDir, Profiles)> {
        let dir = tempfile::tempdir()?;
        let mut p = Profiles::acquire(dir.path().into(), true)?.unwrap();
        p.managed = true;
        Ok((dir, p))
    }

    #[test]
    fn removal_keeps_recovery_files_media_and_active_identity_across_restart() -> Result<()> {
        let (dir, mut p) = setup()?;
        let media = dir.path().join("photo.png");
        fs::write(&media, b"private")?;
        let mut original = Project::default();
        original.add_scene(Project::media_scene(&media), 3000);
        p.save(&original)?;
        let prior = p.path(0)?;
        let history = p.schedule_path().unwrap();
        fs::write(&history, b"prior schedule")?;
        let mut saved = Project::default();
        p.create("Current".into(), &saved)?;
        let current = p.schedule_path().unwrap();
        fs::write(&current, b"active schedule")?;
        let mut doc = saved.clone();
        doc.panels[0].brightness = 42;
        assert_eq!(p.remove_inactive(0, &doc, &mut saved)?, Some(prior.clone()));
        assert_eq!(saved, doc);
        assert_eq!(p.schedule_path().unwrap(), current);
        assert_eq!(fs::read(current)?, b"active schedule");
        assert_eq!(fs::read(history)?, b"prior schedule");
        assert_eq!(fs::read(media)?, b"private");
        assert_eq!(Project::load(&prior)?, original);
        drop(p);
        let p = Profiles::acquire(dir.path().into(), true)?.unwrap();
        assert_eq!(p.catalog.ids, [1]);
        assert_eq!(p.title(), "Current");
        assert_eq!(p.current(&Default::default())?, doc);
        fs::remove_file(p.path(1)?)?;
        assert!(p.current(&Default::default()).is_err());
        Ok(())
    }

    #[test]
    fn copying_a_profile_keeps_obs_links_with_the_original() -> Result<()> {
        let (_dir, mut profiles) = setup()?;
        let original = profiles.obs_path().unwrap();
        fs::write(&original, b"saved links")?;
        let doc = Project::default();
        profiles.save(&doc)?;
        profiles.create("Copy".into(), &doc)?;
        assert!(!profiles.obs_path().unwrap().exists());
        profiles.select(0, &Default::default())?;
        assert_eq!(fs::read(profiles.obs_path().unwrap())?, b"saved links");
        Ok(())
    }

    #[test]
    fn orphaned_obs_links_are_not_inherited_by_the_next_profile() -> Result<()> {
        let (_dir, mut profiles) = setup()?;
        let old = profiles.path(1)?.with_extension("obs.json");
        fs::write(&old, b"old mappings")?;
        profiles.create("New".into(), &Project::default())?;
        assert_eq!(profiles.catalog.ids, [0, 2]);
        assert!(!profiles.obs_path().unwrap().exists());
        assert_eq!(fs::read(old)?, b"old mappings");
        Ok(())
    }

    #[test]
    fn recovery_files_and_orphaned_schedule_ids_are_never_reused() -> Result<()> {
        let (dir, mut p) = setup()?;
        let doc = Project::default();
        let mut saved = doc.clone();
        let untouched = dir.path().join("private");
        fs::write(&untouched, b"keep")?;
        p.add_profile("../private".into(), &doc, false)?;
        let recovery = p.remove_inactive(1, &doc, &mut saved)?.unwrap();
        fs::write(p.path(2)?.with_extension("fired.json"), b"old")?;
        p.create("Next".into(), &doc)?;
        assert_eq!(p.catalog.ids, [0, 3]);
        assert_eq!(Project::load(&recovery)?, doc);
        assert_eq!(fs::read(untouched)?, b"keep");
        assert!(!p.schedule_path().unwrap().exists());
        assert!(p.remove_inactive(0, &doc, &mut saved)?.is_none());
        assert!(!p.path(0)?.exists());
        Ok(())
    }

    #[test]
    fn refuses_last_active_unknown_unmanaged_unlocked_and_stale_removals() -> Result<()> {
        let (dir, mut p) = setup()?;
        let doc = Project::default();
        let mut saved = doc.clone();
        assert!(p.remove_inactive(0, &doc, &mut saved).is_err());
        p.create("Current".into(), &doc)?;
        for id in [1, 999] {
            assert!(p.remove_inactive(id, &doc, &mut saved).is_err());
        }
        p.managed = false;
        assert!(p.remove_inactive(0, &doc, &mut saved).is_err());
        let mut unlocked = Profiles::read(dir.path().into())?;
        unlocked.managed = true;
        assert!(unlocked.remove_inactive(0, &doc, &mut saved).is_err());
        p.managed = true;
        let mut changed = p.catalog.clone();
        changed.names[0] = "Changed".into();
        let index = dir.path().join("profiles.json");
        let bytes = serde_json::to_vec(&changed)?;
        fs::write(&index, &bytes)?;
        assert!(p.remove_inactive(0, &doc, &mut saved).is_err());
        assert_eq!(fs::read(index)?, bytes);
        assert_eq!(p.catalog.ids, [0, 1]);
        Ok(())
    }

    #[test]
    fn save_and_catalog_failures_leave_both_profiles_available() -> Result<()> {
        let (dir, mut p) = setup()?;
        let mut saved = Project::default();
        p.save(&saved)?;
        p.create("Current".into(), &saved)?;
        let mut doc = saved.clone();
        doc.panels[0].brightness = 42;
        let index = dir.path().join("profiles.json");
        let original = fs::read(&index)?;
        for mut blocker in [p.path(1)?, index.clone()] {
            blocker.add_extension(format!("{}.tmp", std::process::id()));
            fs::write(&blocker, b"busy")?;
            assert!(p.remove_inactive(0, &doc, &mut saved).is_err());
            assert_eq!(p.catalog.ids, [0, 1]);
            assert_eq!(p.title(), "Current");
            assert_eq!(fs::read(&index)?, original);
            assert_eq!(Project::load(&p.path(0)?)?, Project::default());
            assert_eq!(Project::load(&p.path(1)?)?, saved);
            assert_eq!(fs::read(&blocker)?, b"busy");
            fs::remove_file(blocker)?;
        }
        assert_eq!(doc, saved);
        Ok(())
    }

    #[test]
    fn short_dialog_names_the_profile_and_requires_an_explicit_choice() {
        let lang = I18n::new(Language::English);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(350., 210.));
        for (button, expected) in [("cancel", false), ("remove", true)] {
            let ctx = egui::Context::default();
            let name = "Selected profile";
            let frame = |events| {
                let mut choice = None;
                let output = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ui| choice = confirm_removal(ui, &lang, name),
                );
                (choice, output)
            };
            frame(vec![]);
            frame(vec![]);
            let (choice, output) = frame(vec![]);
            assert_eq!(choice, None);
            let bounds = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::Text(t) if t.galley.text() == label => {
                            Some(Rect::from_min_size(t.pos, t.galley.size()))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing {label}"))
            };
            let title = bounds(&lang.t("profile-remove"));
            let profile = bounds(name);
            let message = bounds(&lang.t("profile-remove-confirm"));
            let action = bounds(&lang.t(button));
            assert!(screen.contains_rect(title) && screen.contains_rect(action));
            assert!(title.bottom() <= profile.top() && profile.bottom() <= message.top());
            assert!(message.bottom() <= action.top());
            let pos = action.center();
            let press = |pressed| Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            assert_eq!(frame(vec![Event::PointerMoved(pos), press(true)]).0, None);
            assert_eq!(frame(vec![press(false)]).0, Some(expected));
        }
    }
}
