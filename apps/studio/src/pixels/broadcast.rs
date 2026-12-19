use super::*;
use crate::held::Request;

type Shift = Option<(Bounds, [i32; 2])>;

#[derive(Default)]
pub(super) struct Broadcast {
    visible: bool,
    start: bool,
    pub shift: Shift,
    sent: Option<(u64, usize, Shift)>,
    last: Option<Instant>,
}

impl Request {
    pub(crate) fn is_drawing(&self) -> bool {
        self.id.is_none()
            && matches!(self.scene.layers.as_slice(), [layer]
            if layer.kind == "pixel-art" && layer.settings["drawing"] == true)
    }
}

impl Editor {
    pub(crate) fn drawing_request(&self, name: String, wall: (u32, u32)) -> Request {
        let draft = &self.draft;
        let frame = match self.broadcast.shift {
            Some((area, delta)) => preview::shifted_frame(draft, area, delta),
            None => draft.drawing.composite(draft.frame),
        };
        let clip = Clip {
            width: draft.clip().width,
            height: draft.clip().height,
            frames: vec![frame],
        };
        let settings = json!({"clip": clip.encode(), "repeat": false, "drawing": true});
        let mut layer = self.original.clone();
        layer.settings = settings;
        layer.visible = true;
        if self.index.is_none() || (layer.size.is_none() && layer.fills_stage(wall)) {
            draft.place(&mut layer, wall);
        }
        Request {
            id: None,
            scene: Scene {
                name,
                layers: vec![layer],
            },
        }
    }
}

impl crate::Editor {
    pub(crate) fn drawing_shortcuts(&self) -> bool {
        self.pixels
            .as_ref()
            .is_some_and(|edit| edit.broadcast.visible && !edit.project_input)
    }

    pub(crate) fn begin_drawing_pass(&mut self) {
        if let Some(edit) = &mut self.pixels {
            edit.broadcast.visible = false;
            edit.broadcast.shift = None;
        }
    }

    fn end_drawing_output(&mut self) {
        if self.devices.connecting_drawing() {
            self.devices.cancel();
        }
        self.held.end_drawing();
        self.held.detach_missing(&self.doc);
    }

    pub(super) fn drawing_output(&mut self, ui: &mut Ui, edit: &mut Editor) {
        edit.broadcast.visible = true;
        let mut active = self.held.drawing() || self.devices.connecting_drawing();
        let available = !self.busy()
            && !self.snapshot.paused
            && self.snapshot.schedule_pending == 0
            && if self.snapshot.playing {
                self.devices.live
            } else {
                self.has_display()
            };
        let enabled = active || available;
        let button = egui::Checkbox::new(&mut active, self.lang.t("art-broadcast"));
        if ui
            .add_enabled(enabled, button)
            .on_hover_text(self.lang.t("art-broadcast-hint"))
            .on_disabled_hover_text(self.lang.t(
                if self.busy() || self.snapshot.paused || self.snapshot.schedule_pending > 0 {
                    "quick-busy"
                } else {
                    "art-connect"
                },
            ))
            .changed()
        {
            if active {
                edit.broadcast.start = true;
            } else {
                self.end_drawing_output();
            }
        }
    }

    pub(crate) fn finish_drawing_pass(&mut self, ctx: &egui::Context) {
        let active = self.held.drawing();
        let Some(edit) = self.pixels.as_mut().filter(|e| e.broadcast.visible) else {
            if active || self.devices.connecting_drawing() {
                self.end_drawing_output();
            }
            return;
        };
        let starting = std::mem::take(&mut edit.broadcast.start);
        if !starting && !active {
            return;
        }
        let version = (edit.previews.1, edit.draft.frame, edit.broadcast.shift);
        if !starting {
            if edit.broadcast.sent == Some(version) {
                return;
            }
            if let Some(last) = edit.broadcast.last {
                let wait = Duration::from_millis(50).saturating_sub(last.elapsed());
                if !wait.is_zero() {
                    ctx.request_repaint_after(wait);
                    return;
                }
            }
        }
        let wall = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
        let request = edit.drawing_request(self.lang.t("art-edit"), wall);
        edit.broadcast.sent = Some(version);
        edit.broadcast.last = Some(Instant::now());
        if starting && !self.snapshot.playing {
            self.connect_scene(request);
        } else if !self
            .held
            .show(&self.player, self.snapshot.playback_id, request)
        {
            self.message = self.lang.t("quick-busy");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::held::Held;
    use pixel_core::Registry;
    use pixel_show::{Project, playback::Playback};
    use std::sync::Arc;

    fn wait(player: &Playback, name: &str) {
        let started = Instant::now();
        loop {
            let s = player.status();
            if s.event.as_deref().unwrap_or(&s.scene) == name && !s.frame.is_empty() {
                return;
            }
            assert!(started.elapsed().as_secs() < 3, "{:?}", s.error);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn drawing_restores_manual_then_playlist_and_never_steals_a_switch() -> anyhow::Result<()> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let player = Playback::new(Arc::new(registry));
        let mut doc = Project::default();
        let layer = Layer::new("pixel-art", json!({}));
        let scene = |name: &str| Scene {
            name: name.into(),
            layers: vec![layer.clone()],
        };
        doc.add_scene(scene("Playlist"), 10000);
        player.play(doc, vec![])?;
        wait(&player, "Playlist");
        let id = player.status().playback_id;
        let mut held = Held::default();
        let mut editor = Editor::new("scene".into(), None, layer.clone(), Clip::blank(64, 16));
        editor.stroke([0, 0], [4, 0], false);
        let draw = || editor.drawing_request("Live".into(), (64, 16));
        let manual = || Request {
            id: Some("manual".into()),
            scene: scene("Manual"),
        };
        assert!(held.show(&player, id, manual()));
        assert!(held.show(&player, id, draw()));
        wait(&player, "Live");
        assert_eq!(player.status().frame[0], [255; 3]);
        held.end_drawing();
        wait(&player, "Manual");
        assert_eq!(held.scene_id(), Some("manual"));
        assert!(held.show(&player, id, draw()));
        assert!(held.show(&player, id, manual()));
        held.end_drawing();
        assert_eq!(held.scene_id(), Some("manual"));
        held.stop();
        assert!(held.show(&player, id, draw()));
        wait(&player, "Live");
        held.end_drawing();
        wait(&player, "Playlist");
        player.stop();
        Ok(())
    }

    #[test]
    fn portrait_draft_keeps_its_aspect_and_only_sends_current_composite() {
        let mut e = Editor::new(
            "".into(),
            None,
            Layer::new("pixel-art", json!({})),
            Clip::blank(16, 64),
        );
        e.stroke([0, 0], [0, 2], false);
        assert!(e.draft.insert(false));
        e.stroke([1, 1], [1, 1], false);
        e.broadcast.shift = Some(([1, 1, 2, 2], [2, 1]));
        let request = e.drawing_request("Test".into(), (64, 16));
        let l = &request.scene.layers[0];
        assert_eq!((l.size, l.origin), (Some((4, 16)), [30, 0]));
        let clip = Clip::decode(&l.settings["clip"]).unwrap();
        assert_eq!(clip.frames.len(), 1);
        assert_eq!(
            clip.frames[0].pixels.keys().copied().collect::<Vec<_>>(),
            [35]
        );
        assert!(e.draft.clip().frames[1].pixels.contains_key(&17));
    }
}
