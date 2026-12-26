use super::{Editor, Preview, Project, Registry, Ui, egui, vec2};
use crate::i18n::I18n;
use anyhow::{Context, Result};
use pixel_show::playback::Snapshot;
use pixel_timeline::Sequence;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) struct Rehearsal {
    project: Project,
    sequence: Sequence,
    preview: Preview,
    index: usize,
    start: Instant,
    elapsed: Duration,
    last: Option<Instant>,
    paused: bool,
    ended: bool,
}

impl Rehearsal {
    fn new(mut project: Project, row: Option<usize>, registry: Arc<Registry>) -> Result<Self> {
        if let Some(i) = row {
            let list = project.playlist_mut();
            let cue = list.items.get(i).context("Missing cue")?.clone();
            list.items = vec![cue];
            list.limit_ms = 0;
        }
        let sequence = project.sequence()?;
        anyhow::ensure!(!sequence.items().is_empty(), "Empty playlist");
        Ok(Self {
            project,
            sequence,
            preview: Preview::new(registry),
            index: 0,
            start: Instant::now(),
            elapsed: Duration::ZERO,
            last: None,
            paused: false,
            ended: false,
        })
    }

    fn jump(&mut self, index: usize) {
        self.index = index;
        self.elapsed = Duration::ZERO;
        self.last = None;
        self.ended = false;
        self.paused = false;
        self.preview.renderer.clear();
    }

    fn frame(&mut self, now: Instant) -> Result<Option<Snapshot>> {
        if !self.paused
            && !self.ended
            && let Some(last) = self.last
        {
            self.elapsed += now.saturating_duration_since(last);
            let duration = Duration::from_millis(self.sequence.items()[self.index].duration_ms);
            if self.elapsed >= duration {
                if self.index + 1 < self.sequence.items().len() {
                    self.jump(self.index + 1);
                } else {
                    self.ended = true;
                    self.elapsed = duration.saturating_sub(Duration::from_millis(1));
                }
            }
        }
        let clip = &self.sequence.items()[self.index];
        // Start each cue's clock when its decoder has produced the first frame.
        let frame = self.preview.renderer.render(
            &self.project,
            &clip.scene_id,
            clip.duration_ms,
            self.start + self.elapsed,
            Some((&self.sequence, self.index)),
        )?;
        self.last = frame.as_ref().map(|_| now);
        Ok(frame)
    }

    fn show(&mut self, ui: &mut Ui, lang: &I18n) -> bool {
        let available = ui.ctx().content_rect().size();
        let width = (available.x - 56.).clamp(180., 760.);
        ui.set_width(width);
        ui.heading(&self.project.selected);
        ui.weak(lang.t("rehearse-hint"));
        let frame = self.frame(Instant::now());
        let height = (available.y * 0.48).clamp(64., 360.);
        let (_, response) =
            ui.allocate_exact_size(vec2(width, height), egui::Sense::click_and_drag());
        match frame {
            Ok(Some(s)) => {
                self.preview.draw(ui, &response, s.size, s.frame, false);
            }
            Ok(None) => {
                ui.spinner();
            }
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, error.to_string());
            }
        }
        if !self.paused && !self.ended && self.last.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let count = self.sequence.items().len();
        let clip = &self.sequence.items()[self.index];
        let name = &self.project.scenes[&clip.scene_id].name;
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{}/{}   {}", self.index + 1, count, name));
            ui.weak(format!(
                "{:.1} / {:.1} s",
                self.elapsed.as_secs_f32(),
                clip.duration_ms as f32 / 1000.
            ));
            if self.ended {
                ui.label(lang.t("rehearse-end"));
            }
        });
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.index > 0,
                    egui::Button::new(lang.t("rehearse-previous")),
                )
                .clicked()
            {
                self.jump(self.index - 1);
            }
            if ui.button(lang.t("rehearse-restart")).clicked() {
                self.jump(self.index);
            }
            if ui
                .add_enabled(
                    !self.ended,
                    egui::Button::new(lang.t(if self.paused { "resume" } else { "pause" })),
                )
                .clicked()
            {
                self.paused = !self.paused;
                self.last = None;
            }
            if ui
                .add_enabled(self.index + 1 < count, egui::Button::new(lang.t("next")))
                .clicked()
            {
                self.jump(self.index + 1);
            }
            ui.separator();
            ui.checkbox(&mut self.preview.leds.spacing.enabled, lang.t("gaps"));
            self.preview
                .viewport
                .controls(ui, &lang.t("canvas-fit"), &lang.t("canvas-zoom-hint"));
            close = ui.button(lang.t("close")).clicked();
        });
        close
    }
}

impl Editor {
    pub(crate) fn rehearse(&mut self, row: Option<usize>) {
        match Rehearsal::new(self.doc.clone(), row, self.registry.clone()) {
            Ok(mut rehearsal) => {
                rehearsal.preview.leds.spacing = self.preview.leds.spacing;
                self.rehearsal = Some(rehearsal);
            }
            Err(e) => self.message = e.to_string(),
        }
    }

    pub(crate) fn rehearsal_window(&mut self, ui: &mut Ui) {
        if let Some(rehearsal) = &mut self.rehearsal {
            let modal = egui::Modal::new("rehearsal".into())
                .show(ui.ctx(), |ui| rehearsal.show(ui, &self.lang));
            if modal.inner || modal.should_close() {
                self.rehearsal = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Layer, Scene};
    use pixel_timeline::{Cue, Target};
    use serde_json::json;

    fn ready(r: &mut Rehearsal, now: Instant) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(frame) = r.frame(now).unwrap() {
                return frame;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn rehearsal_reads_linked_scene_and_fades_without_extending_the_cue() -> Result<()> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let mut project = Project::default();
        let swatch = |color: [u8; 3]| Scene {
            name: format!("{color:?}"),
            layers: vec![Layer::new("solid", json!({"color":color}))],
        };
        let child = project.insert_scene(swatch([200, 0, 0]));
        let parent = project.add_scene(
            Scene {
                name: "Parent".into(),
                layers: vec![],
            },
            1000,
        );
        project.add_component(&parent, &child)?;
        project.add_scene(swatch([0, 0, 100]), 1000);
        project.playlist_mut().transition.style = pixel_core::TransitionStyle::Fade;
        let mut rehearsal = Rehearsal::new(project, None, Arc::new(registry))?;
        let now = Instant::now();
        for (ms, expected) in [
            (0, [200, 0, 0]),
            (1000, [200, 0, 0]),
            (1250, [100, 0, 50]),
            (1500, [0, 0, 100]),
        ] {
            assert_eq!(
                ready(&mut rehearsal, now + Duration::from_millis(ms)).frame[0],
                expected
            );
        }
        assert_eq!(rehearsal.sequence.duration_ms(), 2000);
        Ok(())
    }

    #[test]
    fn preview_isolated_nested_cue_preserves_timing_and_holds_last_frame() -> Result<()> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let mut project = Project::default();
        for color in [[255, 0, 0], [0, 0, 255]] {
            project.add_scene(
                Scene {
                    name: format!("{color:?}"),
                    layers: vec![Layer::new("solid", json!({"color": color}))],
                },
                500,
            );
        }
        project
            .playlists
            .insert("Nested".into(), project.playlist().clone());
        project.playlist_mut().items.push(Cue {
            target: Target::Playlist("Nested".into()),
            duration_ms: 750,
        });
        project.playlist_mut().limit_ms = 250;
        let mut r = Rehearsal::new(project.clone(), Some(2), Arc::new(registry))?;
        assert_eq!(project.sequence()?.duration_ms(), 250);
        assert_eq!(r.sequence.duration_ms(), 750);
        let start = Instant::now();
        assert!(r.frame(start)?.is_none());
        let loaded = start + Duration::from_secs(1);
        assert_eq!(ready(&mut r, loaded).frame[0], [255, 0, 0]);
        assert_eq!(
            ready(&mut r, loaded + Duration::from_millis(501)).frame[0],
            [0, 0, 255]
        );
        assert_eq!(
            ready(&mut r, loaded + Duration::from_secs(2)).elapsed_ms,
            249
        );
        assert!(r.ended);
        r.jump(0);
        assert_eq!(ready(&mut r, loaded + Duration::from_secs(3)).elapsed_ms, 0);
        assert!(!r.ended);
        Ok(())
    }
}
