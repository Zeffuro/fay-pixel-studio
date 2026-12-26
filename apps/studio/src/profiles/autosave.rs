use super::{Editor, Profiles};
use anyhow::Result;
use eframe::egui;
use pixel_show::Project;
use std::time::{Duration, Instant};

const DELAY: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Autosave {
    pending: Option<(Project, Instant)>,
    error: Option<String>,
}

impl Profiles {
    pub(crate) fn flush(&mut self, doc: &Project, saved: &mut Project) -> Result<()> {
        self.save(doc)?;
        *saved = match self.autosave.pending.take() {
            Some((pending, _)) if pending == *doc => pending,
            _ => doc.clone(),
        };
        Ok(())
    }

    fn tick(
        &mut self,
        now: Instant,
        dragging: bool,
        doc: &Project,
        saved: &mut Project,
    ) -> Result<Option<Duration>> {
        if !self.managed || !self.owns_lock() || doc == saved {
            self.autosave.pending = None;
            return Ok(None);
        }
        let pending = &mut self.autosave.pending;
        if dragging {
            if let Some((_, due)) = pending {
                *due = (*due).max(now + DELAY);
            }
            return Ok(None);
        }
        if pending.as_ref().is_none_or(|(snapshot, _)| snapshot != doc) {
            *pending = Some((doc.clone(), now + DELAY));
        }
        let (_, due) = pending.as_mut().unwrap();
        if *due > now {
            return Ok(Some(*due - now));
        }
        *due = now + RETRY;
        self.flush(doc, saved)?;
        Ok(None)
    }
}

impl Editor {
    pub fn autosave_profile(&mut self, ctx: &egui::Context) {
        if self.closing
            || self.pending.is_some()
            || self.path.is_some()
            || self.imported_from.is_some()
        {
            self.profiles.autosave = Autosave::default();
            return;
        }
        let dragging = ctx.input(|i| i.pointer.any_down());
        let queued = self.profiles.autosave.pending.is_some();
        match self
            .profiles
            .tick(Instant::now(), dragging, &self.doc, &mut self.saved)
        {
            Ok(Some(delay)) => ctx.request_repaint_after(delay),
            Ok(None) => {
                if !dragging && self.profiles.autosave.error.take().as_ref() == Some(&self.message)
                {
                    self.message.clear();
                }
                if queued && !dragging {
                    ctx.request_repaint();
                }
            }
            Err(error) => {
                self.message = format!("{}  {error:#}", self.lang.t("unsaved"));
                self.profiles.autosave.error = Some(self.message.clone());
                ctx.request_repaint();
                ctx.request_repaint_after(RETRY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn saved_profile() -> Result<(tempfile::TempDir, Profiles, Project)> {
        let dir = tempfile::tempdir()?;
        let mut p = Profiles::acquire(dir.path().into(), true)?.unwrap();
        p.managed = true;
        let saved = Project::default();
        p.save(&saved)?;
        Ok((dir, p, saved))
    }

    #[test]
    fn drag_pause_undo_and_redo_only_write_the_final_dirty_document() -> Result<()> {
        let (_dir, mut p, mut saved) = saved_profile()?;
        let mut doc = saved.clone();
        let now = Instant::now();
        doc.panels[0].brightness = 12;
        assert_eq!(p.tick(now, false, &doc, &mut saved)?, Some(DELAY));
        assert_eq!(p.tick(now + DELAY, true, &doc, &mut saved)?, None);
        doc.panels[0].brightness = 23;
        assert_eq!(p.tick(now + DELAY * 3, true, &doc, &mut saved)?, None);
        assert_eq!(
            p.tick(now + DELAY * 4, false, &doc, &mut saved)?,
            Some(DELAY)
        );
        let undo = saved.clone();
        assert_eq!(p.tick(now + DELAY * 5, false, &undo, &mut saved)?, None);
        assert_eq!(Project::load(&p.path(0)?)?, undo);
        assert_eq!(
            p.tick(now + DELAY * 6, false, &doc, &mut saved)?,
            Some(DELAY)
        );
        let final_edit = now + DELAY * 6 + DELAY / 2;
        doc.panels[0].brightness = 34;
        assert_eq!(p.tick(final_edit, false, &doc, &mut saved)?, Some(DELAY));
        assert_eq!(
            p.tick(now + DELAY * 7, false, &doc, &mut saved)?,
            Some(DELAY / 2)
        );
        assert_eq!(p.tick(final_edit + DELAY, false, &doc, &mut saved)?, None);
        assert_eq!(Project::load(&p.path(0)?)?, doc);
        assert_eq!(saved, doc);
        assert_eq!(
            p.tick(now + DELAY * 8, false, &undo, &mut saved)?,
            Some(DELAY)
        );
        p.flush(&undo, &mut saved)?;
        assert_eq!(p.tick(now + DELAY * 9, false, &undo, &mut saved)?, None);
        assert_eq!(Project::load(&p.path(0)?)?, undo);
        Ok(())
    }

    #[test]
    fn autosave_backs_up_the_prior_manifest_and_survives_unavailable_history() -> Result<()> {
        let (_dir, mut p, mut saved) = saved_profile()?;
        let history = p.path(0)?.with_extension("backups");
        fs::write(&history, b"private")?;
        let mut doc = saved.clone();
        let now = Instant::now();
        doc.panels[0].brightness = 13;
        p.tick(now, false, &doc, &mut saved)?;
        p.tick(now + DELAY, false, &doc, &mut saved)?;
        assert_eq!(saved, doc);
        assert_eq!(Project::load(&p.path(0)?)?, doc);
        assert!(p.backup_error.is_some());
        assert_eq!(fs::read(&history)?, b"private");
        fs::remove_file(&history)?;

        let prior = saved.clone();
        doc.panels[0].brightness = 23;
        p.tick(now + DELAY * 2, false, &doc, &mut saved)?;
        p.tick(now + DELAY * 3, false, &doc, &mut saved)?;
        assert!(p.backup_error.is_none());
        let file = fs::read_dir(&history)?.next().unwrap()?.path();
        assert_eq!(Project::load(&file)?, prior);
        assert_eq!(Project::load(&p.path(0)?)?, doc);
        Ok(())
    }

    #[test]
    fn failed_atomic_save_preserves_previous_file_and_retries_after_backoff() -> Result<()> {
        let (_dir, mut p, mut saved) = saved_profile()?;
        let mut doc = saved.clone();
        doc.panels[0].brightness = 12;
        let path = p.path(0)?;
        let mut blocker = path.clone();
        blocker.add_extension(format!("{}.tmp", std::process::id()));
        fs::write(&blocker, b"busy")?;
        let now = Instant::now();
        p.tick(now, false, &doc, &mut saved)?;
        assert!(p.tick(now + DELAY, false, &doc, &mut saved).is_err());
        assert_ne!(saved, doc);
        assert_eq!(Project::load(&path)?, saved);
        assert_eq!(fs::read(&blocker)?, b"busy");
        fs::remove_file(blocker)?;
        assert_eq!(p.tick(now + DELAY * 2, true, &doc, &mut saved)?, None);
        assert_eq!(
            p.tick(now + DELAY * 2, false, &doc, &mut saved)?,
            Some(RETRY - DELAY)
        );
        assert_eq!(p.tick(now + DELAY + RETRY, false, &doc, &mut saved)?, None);
        assert_eq!(saved, doc);
        assert_eq!(Project::load(&path)?, doc);
        Ok(())
    }

    #[test]
    fn standalone_projects_and_non_owners_never_queue_profile_writes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut p = Profiles::acquire(dir.path().into(), true)?.unwrap();
        let mut saved = Project::default();
        let mut doc = saved.clone();
        doc.panels[0].brightness = 18;
        let now = Instant::now();
        assert_eq!(p.tick(now, false, &doc, &mut saved)?, None);
        let mut other = Profiles::acquire(dir.path().into(), false)?.unwrap();
        other.managed = true;
        assert_eq!(other.tick(now, false, &doc, &mut saved)?, None);
        assert_eq!(other.tick(now + DELAY, false, &doc, &mut saved)?, None);
        assert!(!p.path(0)?.exists());
        assert_ne!(saved, doc);
        Ok(())
    }
}
