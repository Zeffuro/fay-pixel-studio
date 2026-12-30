use super::{Editor, Entry, Ui, egui};
use anyhow::Result;
use pixel_show::{Project, schedule::CalendarEvent};
use pixel_timeline::Target;
use std::{path::PathBuf, thread::JoinHandle, time::Duration};
use submission::Submission;

mod submission;
#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq)]
enum Choice {
    Scene(String),
    Playlist(String),
    Event(CalendarEvent),
}

impl Choice {
    fn label(&self, doc: &Project) -> String {
        let scene = |id: &str| {
            doc.scenes
                .get(id)
                .map(|s| s.name.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
                .to_owned()
        };
        match self {
            Self::Scene(id) => scene(id),
            Self::Playlist(name) => name.clone(),
            Self::Event(event) => {
                let name = match &event.cue.target {
                    Target::Scene(id) => scene(id),
                    Target::Playlist(name) => name.clone(),
                };
                format!("{} · {name}", event.at)
            }
        }
    }
}

enum Job {
    Preview(JoinHandle<Result<Submission>>),
    Export(JoinHandle<Result<PathBuf>>),
}

#[derive(Default)]
pub(super) struct Wizard {
    category: usize,
    filter: String,
    choice: Option<Choice>,
    job: Option<Job>,
    review: Option<Submission>,
    checked: bool,
    saved: Option<PathBuf>,
    error: String,
}

impl Wizard {
    pub fn new(editor: &Editor) -> Self {
        Self {
            choice: editor.scene_id().map(|id| Choice::Scene(id.into())),
            ..Default::default()
        }
    }

    pub fn exporting(&self) -> bool {
        matches!(&self.job, Some(Job::Export(handle)) if !handle.is_finished())
    }

    fn poll(&mut self, ui: &mut Ui) -> Result<()> {
        let busy = match &self.job {
            Some(Job::Preview(job)) => !job.is_finished(),
            Some(Job::Export(job)) => !job.is_finished(),
            None => return Ok(()),
        };
        if busy {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            return Ok(());
        }
        let stopped = |_| anyhow::anyhow!("Submission worker stopped");
        match self.job.take().unwrap() {
            Job::Preview(job) => self.review = Some(job.join().map_err(stopped)??),
            Job::Export(job) => self.saved = Some(job.join().map_err(stopped)??),
        }
        Ok(())
    }

    pub fn show(&mut self, ui: &mut Ui, editor: &mut Editor, remote: &[Entry]) -> bool {
        let t = |k| editor.lang.t(k);

        if let Err(err) = self.poll(ui) {
            self.error = format!("{err:#}");
        }
        if self.job.is_some() {
            return false;
        }
        if let Some(path) = &self.saved {
            ui.strong(t("pack-saved"));
            ui.label(path.display().to_string());
            if ui.button(t("publish-path")).clicked() {
                ui.ctx().copy_text(path.display().to_string());
            }
            ui.label(t("publish-submit"));
            ui.hyperlink_to(
                t("publish-guide"),
                "https://github.com/Zeffuro/fay-pixel-community/blob/main/CONTRIBUTING.md",
            );
            return ui.button(t("close")).clicked();
        }
        let reviewing = self.review.is_some();
        let back = ui
            .horizontal_wrapped(|ui| {
                let back = if reviewing {
                    t("setup-back")
                } else {
                    t("gallery-title")
                };
                let clicked = ui.button(format!("<  {back}")).clicked();
                ui.separator();
                let step = if reviewing {
                    (2, "publish-check")
                } else {
                    (1, "publish-choose")
                };
                ui.heading(format!("{} / 2   {}", step.0, t(step.1)));
                clicked
            })
            .inner;
        ui.weak(t("publish-local"));
        ui.separator();
        if back {
            if self.review.take().is_none() {
                return true;
            }
            self.checked = false;
            self.error.clear();
        }
        let result = if self.review.is_some() {
            self.review(ui, editor, remote)
        } else {
            self.choose(ui, editor)
        };
        if let Err(err) = result {
            self.error = format!("{err:#}");
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        false
    }

    fn choose(&mut self, ui: &mut Ui, editor: &Editor) -> Result<()> {
        let doc = &editor.doc;
        let t = |k| editor.lang.t(k);
        ui.horizontal_wrapped(|ui| {
            for (index, key) in ["schedule-scene", "playlist", "calendar-title"]
                .iter()
                .enumerate()
            {
                if ui
                    .selectable_value(&mut self.category, index, t(key))
                    .changed()
                {
                    self.error.clear();
                    self.filter.clear();
                    self.choice = match index {
                        0 => editor.scene_id().map(|id| Choice::Scene(id.into())),
                        1 => Some(Choice::Playlist(doc.selected.clone())),
                        _ => None,
                    };
                }
            }
        });
        let choices: Vec<_> = match self.category {
            0 => doc
                .scene_ids()
                .into_iter()
                .map(|id| Choice::Scene(id.into()))
                .collect(),
            1 => doc
                .playlists
                .keys()
                .cloned()
                .map(Choice::Playlist)
                .collect(),
            _ => doc
                .schedule
                .calendar
                .iter()
                .cloned()
                .map(Choice::Event)
                .collect(),
        };
        if choices.is_empty() {
            self.choice = None;
            ui.weak(t("publish-empty"));
            return Ok(());
        }
        if choices.len() > 6 || !self.filter.is_empty() {
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .desired_width(f32::INFINITY)
                    .hint_text(t("schedule-search")),
            );
        }
        let query = self.filter.trim().to_lowercase();
        let rows: Vec<_> = choices
            .into_iter()
            .filter_map(|item| {
                let label = item.label(doc);
                (query.is_empty() || label.to_lowercase().contains(&query)).then_some((item, label))
            })
            .collect();
        if rows.is_empty() {
            ui.weak(t("publish-matches"));
            return Ok(());
        }
        if self.choice.is_none() {
            self.choice = Some(rows[0].0.clone());
        }
        egui::ScrollArea::vertical()
            .id_salt(("publish-source", self.category, &query))
            .max_height(178.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                for (item, label) in &rows {
                    let selected = self.choice.as_ref() == Some(item);
                    if ui
                        .add(egui::Button::selectable(selected, label).truncate())
                        .on_hover_text(label)
                        .clicked()
                    {
                        self.choice = Some(item.clone());
                        self.error.clear();
                    }
                }
            });
        ui.separator();
        let Some((choice, label)) = rows
            .iter()
            .find(|(row, _)| Some(row) == self.choice.as_ref())
        else {
            ui.weak(t("inspector-select"));
            return Ok(());
        };
        ui.add(egui::Label::new(egui::RichText::new(label).strong()).truncate())
            .on_hover_text(label);
        let (w, h) = doc.wall()?.size();
        ui.label(format!("{} · {w} × {h}", t("wall-canvas")));
        if w > 256 || h > 256 {
            ui.colored_label(ui.visuals().error_fg_color, t("publish-size"));
            return Ok(());
        }
        ui.label(t("publish-privacy"));
        if ui.button(t("publish-review")).clicked() {
            let choice = choice.clone();
            let doc = doc.clone();
            self.error.clear();
            self.job = Some(Job::Preview(
                std::thread::Builder::new()
                    .name("Pack preview".into())
                    .spawn(move || Submission::prepare(doc, choice))?,
            ));
        }
        Ok(())
    }

    fn review(&mut self, ui: &mut Ui, editor: &mut Editor, remote: &[Entry]) -> Result<()> {
        let submission = self.review.as_mut().unwrap();
        let changed = if ui.available_width() >= 640. {
            ui.columns(2, |cols| {
                submission.summary(&mut cols[0], editor);
                submission.metadata(&mut cols[1], &editor.lang)
            })
        } else {
            submission.summary(ui, editor);
            ui.separator();
            submission.metadata(ui, &editor.lang)
        };
        if changed {
            self.checked = false;
            self.error.clear();
        }
        ui.separator();
        let t = |k| editor.lang.t(k);
        if !submission.valid() {
            ui.colored_label(ui.visuals().error_fg_color, t("publish-rules"));
            return Ok(());
        }
        let entry = &submission.entry;
        if remote
            .iter()
            .any(|e| e.id == entry.id && e.revision >= entry.revision)
        {
            ui.colored_label(ui.visuals().error_fg_color, t("publish-conflict"));
            return Ok(());
        }
        ui.weak(format!(
            "{}-v{} / {} + entry.json",
            entry.id,
            entry.revision,
            entry.file()
        ));
        ui.label(t("publish-privacy"));
        ui.checkbox(&mut self.checked, t("publish-consent"));
        if ui
            .add_enabled(self.checked, egui::Button::new(t("publish-export")))
            .clicked()
            && let Some(parent) = rfd::FileDialog::new().pick_folder()
        {
            let submission = submission.clone();
            self.error.clear();
            self.job = Some(Job::Export(
                std::thread::Builder::new()
                    .name("Pack export".into())
                    .spawn(move || submission.export(&parent))?,
            ));
        }
        Ok(())
    }
}

impl Submission {
    fn summary(&self, ui: &mut Ui, editor: &mut Editor) {
        let t = |k| editor.lang.t(k);
        let entry = &self.entry;
        let (w, h) = entry.size;
        ui.strong(format!(
            "{} · {w} × {h} · {} KiB",
            t("preview"),
            self.pack.len().div_ceil(1024)
        ));
        entry.display(ui, &mut editor.preview.leds);
        if self.media > 0 {
            ui.label(format!("{} ({})", t("sources-media"), self.media));
        }
        if let Some(at) = &self.event {
            ui.label(format!("{} · {at}", t("calendar-title")));
            ui.weak(t("calendar-import"));
        }
        for (key, names) in [
            ("scenes", &self.scenes),
            ("tray-playlists", &self.playlists),
        ] {
            ui.collapsing(format!("{} ({})", t(key), names.len()), |ui| {
                for name in names {
                    ui.label(name);
                }
            });
        }
    }

    fn metadata(&mut self, ui: &mut Ui, lang: &crate::I18n) -> bool {
        let t = |k| lang.t(k);
        let entry = &mut self.entry;
        let mut changed = false;
        for (label, field, limit) in [
            (t("name"), &mut entry.name, 128),
            ("ID".into(), &mut entry.id, 64),
            (t("publish-tags"), &mut entry.tags, 256),
        ] {
            ui.horizontal_wrapped(|ui| {
                ui.label(label);
                let count = format!("{} / {limit} B", field.len());
                if field.len() > limit {
                    ui.colored_label(ui.visuals().error_fg_color, count);
                } else {
                    ui.weak(count);
                }
            });
            if ui
                .add(
                    egui::TextEdit::singleline(field)
                        .desired_width(f32::INFINITY)
                        .char_limit(256),
                )
                .changed()
            {
                changed = true;
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(t("publish-revision"));
            if ui
                .add(egui::DragValue::new(&mut entry.revision).range(1..=u32::MAX))
                .changed()
            {
                changed = true;
            }
        });
        changed
    }
}
