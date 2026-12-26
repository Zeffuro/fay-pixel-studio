use crate::{Editor, Tab, audio, theme};
use eframe::egui::{self, Ui};
use pixel_core::{Scene, Transition};
use pixel_show::playback::{LiveScene, Playback, Resume};

mod navigation;
#[cfg(test)]
mod tests;
mod widgets;

#[derive(Clone, PartialEq)]
pub struct Request {
    pub id: Option<String>,
    pub scene: Scene,
}

#[derive(Default)]
pub struct Held(Option<Session>);

struct Session {
    handle: LiveScene,
    request: Request,
    before_drawing: Option<(Request, bool, bool)>,
    standalone: bool,
    detached: bool,
    auto: bool,
    draft: Option<(Scene, Option<std::time::Instant>)>,
}

fn can_sync(live: &Scene, scene: &Scene) -> bool {
    if live.layers.len() != scene.layers.len()
        || live
            .layers
            .iter()
            .zip(&scene.layers)
            .any(|(a, b)| a.kind != b.kind)
    {
        return false;
    }
    let mut rhythm = scene.layers.iter().filter(|l| {
        matches!(
            l.kind.as_str(),
            audio::ID | "panel-rhythm" | "panel-rhythm-frame"
        )
    });
    rhythm
        .next()
        .is_some_and(|l| l.visible && !l.locked && l.opacity > 0)
        && rhythm.next().is_none()
}

#[test]
fn reordered_eq_layers_need_explicit_apply() {
    let eq = |n: u8| {
        pixel_core::Layer::new(
            audio::ID,
            serde_json::json!({
                "native": true,
                "style": n
            }),
        )
    };
    let live = Scene {
        name: "EQ".into(),
        layers: vec![eq(1), eq(2)],
    };
    let mut draft = live.clone();
    draft.layers.reverse();
    assert!(!can_sync(&live, &draft));
}

impl Held {
    pub fn drawing(&self) -> bool {
        self.current().is_some_and(|s| s.request.is_drawing())
    }

    pub fn end_drawing(&mut self) {
        if let Some(session) = self.0.as_mut().filter(|s| s.request.is_drawing()) {
            if let Some((request, auto, detached)) = session.before_drawing.take() {
                session.handle.update(request.scene.clone());
                session.request = request;
                session.auto = auto;
                session.detached = detached;
            } else {
                self.stop();
            }
        }
    }

    fn current(&self) -> Option<&Session> {
        self.0.as_ref().filter(|s| s.handle.active())
    }

    pub fn scene_id(&self) -> Option<&str> {
        self.current()
            .filter(|s| !s.detached)?
            .request
            .id
            .as_deref()
    }

    pub fn request(&self) -> Option<&Request> {
        self.current().filter(|s| !s.detached).map(|s| &s.request)
    }

    pub fn detach_missing(&mut self, doc: &pixel_show::Project) {
        if let Some((prior, _, detached)) = self.0.as_mut().and_then(|s| s.before_drawing.as_mut())
            && prior
                .id
                .as_ref()
                .is_some_and(|id| !doc.scenes.contains_key(id))
        {
            *detached = true;
        }
        if let Some(session) = self.0.as_mut()
            && session
                .request
                .id
                .as_ref()
                .is_some_and(|id| !doc.scenes.contains_key(id))
        {
            session.detached = true;
            session.draft = None;
        }
    }

    pub fn direct_eq(&self) -> bool {
        self.direct_kind() == Some(audio::ID)
    }

    pub fn direct_kind(&self) -> Option<&str> {
        let request = &self.current()?.request;
        match request.scene.layers.as_slice() {
            [layer] if request.id.is_none() && crate::music::is_widget(layer) => Some("music"),
            [layer] if request.id.is_none() => Some(&layer.kind),
            _ => None,
        }
    }

    pub fn active(&self) -> bool {
        self.current().is_some()
    }

    pub fn standalone(&self) -> bool {
        self.current().is_some_and(|s| s.standalone)
    }

    pub fn attach(&mut self, handle: LiveScene, request: Request) {
        self.0 = Some(Session {
            handle,
            request,
            before_drawing: None,
            auto: false,
            draft: None,
            standalone: true,
            detached: false,
        });
    }

    pub fn show(&mut self, player: &Playback, id: u64, request: Request) -> bool {
        self.show_with_transition(player, id, request, Transition::default())
    }

    fn show_with_transition(
        &mut self,
        player: &Playback,
        id: u64,
        request: Request,
        transition: Transition,
    ) -> bool {
        if let Some(session) = self.0.as_mut().filter(|s| s.handle.active()) {
            if !request.is_drawing() {
                session.before_drawing = None;
            } else if !session.request.is_drawing() {
                session.before_drawing =
                    Some((session.request.clone(), session.auto, session.detached));
            }
            session.detached = false;
            if session.request != request {
                if session.request.is_widget() != request.is_widget()
                    || (request.id.is_none() && !request.is_widget())
                {
                    session.auto = false;
                }
                session.draft = None;
                session
                    .handle
                    .update_with_transition(request.scene.clone(), transition);
                session.request = request;
            }
            return true;
        }
        let standalone = player.status().schedule_standalone;
        let Some(handle) = player.show_live_with_transition(
            id,
            request.scene.clone(),
            Resume::RecallSlot,
            transition,
        ) else {
            return false;
        };
        self.0 = Some(Session {
            handle,
            request,
            before_drawing: None,
            auto: false,
            draft: None,
            standalone,
            detached: false,
        });
        true
    }

    pub fn stop(&mut self) {
        self.0 = None;
    }

    pub fn sync_canvas(
        &mut self,
        staged: bool,
        doc: &pixel_show::Project,
        registry: &pixel_core::Registry,
        dragging: bool,
    ) {
        if staged {
            return;
        }
        self.sync_rhythm(doc);
        self.sync_edits(doc, registry, dragging);
    }

    pub fn sync_rhythm(&mut self, doc: &pixel_show::Project) {
        let Some(session) = self.0.as_mut().filter(|s| !s.detached && s.handle.active()) else {
            return;
        };
        let Some(scene) = session
            .request
            .id
            .as_ref()
            .and_then(|id| doc.scenes.get(id))
        else {
            return;
        };
        let live = &mut session.request.scene;
        if !can_sync(live, scene) {
            return;
        }
        let mut changed = false;
        for (old, edit) in live.layers.iter_mut().zip(&scene.layers) {
            if !edit.visible || !old.visible || edit.locked || old.settings == edit.settings {
                continue;
            }
            let keys: &[&str] = match edit.kind.as_str() {
                audio::ID => &[
                    "native", "smooth", "style", "mode", "palette", "color", "accent",
                ],
                "panel-rhythm" => &["native", "style", "levels"],
                "panel-rhythm-frame" => &["native", "style", "frame"],
                _ => continue,
            };
            for &key in keys {
                if key == "levels" {
                    let mut levels = edit.settings[key].as_str().unwrap_or("").split_whitespace();
                    if !(0..11).all(|_| {
                        levels
                            .next()
                            .and_then(|s| s.parse::<u8>().ok())
                            .is_some_and(|v| v <= 15)
                    }) || levels.next().is_some()
                    {
                        continue;
                    }
                }
                if old.settings[key] != edit.settings[key]
                    && let Some(map) = old.settings.as_object_mut()
                {
                    if let Some(value) = edit.settings.get(key) {
                        map.insert(key.into(), value.clone());
                    } else {
                        map.remove(key);
                    }
                    changed = true;
                }
            }
        }
        if changed {
            session.handle.update(live.clone());
        }
    }

    pub fn sync_edits(
        &mut self,
        doc: &pixel_show::Project,
        registry: &pixel_core::Registry,
        dragging: bool,
    ) {
        let Some(session) = self
            .0
            .as_mut()
            .filter(|s| s.auto && !s.detached && s.handle.active())
        else {
            return;
        };
        let Some(id) = session.request.id.as_ref() else {
            return;
        };
        let current = &session.request.scene;
        if doc.matches_snapshot(id, current) {
            session.draft = None;
            return;
        }
        if dragging {
            return;
        }
        let Ok(scene) = doc.resolved_scene(id) else {
            session.auto = false;
            return;
        };
        let visibility_changed = !scene
            .layers
            .iter()
            .map(|l| l.visible)
            .eq(current.layers.iter().map(|l| l.visible));
        match session
            .draft
            .as_ref()
            .filter(|(draft, _)| draft.same_content(&scene))
        {
            Some((_, None)) => return,
            Some((_, Some(at))) if at.elapsed().as_millis() < 200 => return,
            None if !visibility_changed => {
                session.draft = Some((scene.into_owned(), Some(std::time::Instant::now())));
                return;
            }
            _ => {}
        }
        if doc.prepare(registry, id).is_err() {
            session.draft = Some((scene.into_owned(), None));
            return;
        }
        session.request.scene = scene.into_owned();
        session.handle.update(session.request.scene.clone());
        session.draft = None;
    }

    pub fn release_key(&self) -> &'static str {
        if self.standalone() {
            "stop"
        } else {
            "audio-return"
        }
    }
}

impl Editor {
    pub fn panel_layer(&self, id: &str) -> Option<usize> {
        let [panel] = self.doc.panels.as_slice() else {
            return None;
        };
        if self.devices.startup.stream
            || panel.rotation != 0
            || panel.brightness == 0
            || panel.stage_size() != (64, 16)
        {
            return None;
        }
        let mut layers = self
            .doc
            .scenes
            .get(id)?
            .layers
            .iter()
            .enumerate()
            .filter(|(_, l)| l.visible && l.opacity > 0);
        let (index, layer) = layers.next()?;
        (layers.next().is_none()
            && layer.fills_stage(panel.stage_size())
            && layer.correction.is_neutral())
        .then_some(index)
    }

    pub fn native_rhythm(&self, id: &str) -> bool {
        self.panel_layer(id)
            .is_some_and(|i| audio::panel_rhythm(&self.doc.scenes[id].layers[i]))
    }

    pub fn delivery_tag(&self, id: &str, duration: Option<u64>) -> String {
        let Some(scene) = self.doc.scenes.get(id) else {
            return String::new();
        };
        if self.devices.live
            && self.snapshot.slots_confirmed
            && let Some(n) =
                self.running
                    .stored_slot(&self.doc, id, &self.snapshot.slot_order, duration)
        {
            return format!("{} {n}", self.lang.t("scene-slot"));
        }
        let key = if self.native_rhythm(id) {
            "scene-rhythm"
        } else if audio::uses_eq(scene)
            || self.devices.startup.stream
            || self.doc.panels.len() > 1
            || scene
                .layers
                .iter()
                .any(|l| l.visible && l.opacity > 0 && self.registry.is_live_layer(l))
        {
            "scene-frames"
        } else if self
            .panel_layer(id)
            .is_some_and(|i| scene.layers[i].settings["native"] == true)
        {
            "scene-effect"
        } else {
            "scene-media"
        };
        self.lang.t(key)
    }

    pub fn scene_delivery(&self, ui: &mut Ui, id: &str) {
        let Some(scene) = self.doc.scenes.get(id) else {
            return;
        };
        let s = &self.snapshot;
        let held = self.held.scene_id() == Some(id);
        let active = s.playing
            && self.devices.live
            && if s.event.is_some() {
                held && s.live_scene
            } else {
                !self.held.active() && self.running.playing_id(s.index) == Some(id)
            };
        let slot = if active {
            s.recalled_slot.or_else(|| {
                s.slots_active
                    .then(|| s.slot_order.get(s.index).copied())
                    .flatten()
                    .filter(|n| *n != 0)
            })
        } else {
            self.devices
                .live
                .then_some(())
                .filter(|_| s.slots_confirmed)
                .and_then(|_| {
                    self.running.stored_slot(
                        &self.doc,
                        id,
                        &s.slot_order,
                        self.library_scene.is_none().then(|| self.scene_duration()),
                    )
                })
        };
        let eq = audio::uses_eq(scene);
        let rhythm = self.native_rhythm(id);
        let mode = if active && s.uploading {
            "uploading"
        } else if slot.is_some() {
            if active { "slot-playing" } else { "scene-slot" }
        } else if active && s.native_text {
            "native-playing"
        } else if active && s.native_program {
            "program-playing"
        } else if active && (!s.native || s.live_frames) {
            "scene-frames"
        } else if active {
            "scene-clip"
        } else if rhythm {
            "scene-panel-rhythm"
        } else if eq
            || self.devices.startup.stream
            || self.doc.panels.len() > 1
            || scene
                .layers
                .iter()
                .any(|l| l.visible && l.opacity > 0 && self.registry.is_live_layer(l))
        {
            "scene-frames"
        } else if scene
            .layers
            .iter()
            .any(|l| l.visible && l.settings["native"] == true)
        {
            "scene-panel-request"
        } else {
            "scene-clip"
        };
        ui.horizontal_wrapped(|ui| {
            if active {
                ui.colored_label(theme::accent(ui), self.lang.t("live"));
            }
            let mut label = self.lang.t(mode);
            if let Some(slot) = slot {
                label.push_str(&format!(" {slot}"));
            }
            ui.label(label);
            if held
                && self
                    .held
                    .current()
                    .is_some_and(|h| can_sync(&h.request.scene, scene))
            {
                ui.weak(self.lang.t("scene-live-edit"));
            } else if active && !held && !self.running.rotation && self.running.changed(&self.doc) {
                ui.weak(self.lang.t("playlist-apply"));
            }
        });
    }

    pub fn scene_target(&self) -> &'static str {
        let display = if self.snapshot.playing {
            self.devices.live
        } else {
            self.has_display()
        };
        if display { "audio-send" } else { "audio-show" }
    }

    pub fn present(&mut self, request: Request) {
        self.present_on(request, self.has_display());
    }

    pub(crate) fn present_on(&mut self, request: Request, display: bool) {
        self.present_with_transition(request, display, Transition::default());
    }

    fn present_with_transition(
        &mut self,
        mut request: Request,
        display: bool,
        transition: Transition,
    ) {
        if self.busy() {
            return;
        }
        if let Some(id) = &request.id {
            match self.doc.resolved_scene(id) {
                Ok(scene) => request.scene = scene.into_owned(),
                Err(error) => {
                    self.message = error.to_string();
                    return;
                }
            }
        }
        self.send_to_program(request, display, transition);
    }

    pub(crate) fn present_resolved(&mut self, request: Request, display: bool) {
        self.send_to_program(request, display, Transition::default());
    }

    fn send_to_program(&mut self, request: Request, display: bool, transition: Transition) {
        if self.busy() {
            return;
        }
        if request.id.is_some()
            && let Err(error) = self
                .doc
                .wall()
                .and_then(|w| request.scene.prepare(&self.registry, w.size()))
        {
            self.message = format!("{error:#}");
            return;
        }
        self.live_match.dismiss_match();
        if self.snapshot.playing {
            if !self.held.show_with_transition(
                &self.player,
                self.snapshot.playback_id,
                request,
                transition,
            ) {
                self.message = self.lang.t("quick-busy");
                return;
            }
            self.cancel_inserts();
        } else if display {
            self.focus = Some(Tab::Stage);
            self.connect_scene(request);
            return;
        } else {
            match self
                .player
                .play_scene(self.doc.clone(), request.scene.clone(), vec![])
            {
                Ok(handle) => self.held.attach(handle, request),
                Err(err) => {
                    self.message = err.to_string();
                    return;
                }
            }
        }
        self.message.clear();
        if !self.settings.defaults.studio_mode {
            self.output = true;
            self.focus = Some(Tab::Stage);
        }
    }

    pub fn show_selected(&mut self) {
        self.take_selected(Transition::default());
    }

    fn take_selected(&mut self, transition: Transition) {
        let Some(id) = self.scene_id().map(String::from) else {
            return;
        };
        self.present_with_transition(
            Request {
                scene: self.doc.scenes[&id].clone(),
                id: Some(id),
            },
            self.has_display(),
            transition,
        );
    }

    pub fn output_mode(&mut self, ui: &mut Ui) {
        if !self.snapshot.playing || self.connecting() || self.snapshot.blanked {
            return;
        }
        let held = self.held.active();
        ui.separator();
        if self.snapshot.schedule_pending > 0 {
            if ui
                .selectable_label(true, self.lang.t("schedule-playing"))
                .clicked()
            {
                self.focus = Some(Tab::Schedule);
            }
            return;
        }
        ui.strong(self.lang.t(if self.devices.live {
            "display-mode"
        } else {
            "preview-mode"
        }));
        let select = ui
            .add_enabled(
                !self.busy()
                    && !self.snapshot.paused
                    && (held || (!self.settings.defaults.studio_mode && self.scene_id().is_some())),
                egui::RadioButton::new(held, self.lang.t("scene-mode")),
            )
            .on_hover_text(self.lang.t("scene-mode-hint"));
        if select.clicked() && (!self.settings.defaults.studio_mode || held) {
            self.show_scenes();
            if !held {
                self.show_selected();
            }
            self.focus = Some(Tab::Scenes);
            self.output = !self.settings.defaults.studio_mode;
        }
        let standalone = self.held.standalone();
        let list = ui
            .add_enabled(
                !self.busy() && (!standalone || !self.doc.playlist().items.is_empty()),
                egui::RadioButton::new(!held, self.lang.t("playlist-mode")),
            )
            .on_hover_text(self.lang.t("playlist-mode-hint"));
        if list.clicked() && held {
            self.return_to_playlist();
        }
    }

    pub(crate) fn return_to_playlist(&mut self) {
        if !self.held.standalone() {
            self.held.stop();
        } else if self.devices.live {
            self.request_playlist();
        } else {
            self.start(false);
        }
        self.output = !self.settings.defaults.studio_mode;
    }

    pub fn playlist_actions(&mut self, ui: &mut Ui) {
        if self.doc.playlist().items.is_empty() || self.busy() {
            return;
        }
        let playing = self.snapshot.playing;
        if playing && !self.held.standalone() && !self.running.changed(&self.doc) {
            return;
        }
        let display = if playing {
            self.devices.live
        } else {
            self.has_display()
        };
        let key = match (display, playing && !self.held.standalone()) {
            (true, true) => "playlist-apply",
            (true, false) => "playlist-run",
            (false, _) => "playlist-preview",
        };
        if ui.button(self.lang.t(key)).clicked() {
            if display {
                self.request_playlist();
            } else {
                self.start(false);
            }
        }
    }
}
