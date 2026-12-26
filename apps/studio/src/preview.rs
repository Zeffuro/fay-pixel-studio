use crate::{Editor, INK, Tab};
use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Stroke, Ui, pos2, vec2};
use pixel_core::Registry;
#[cfg(test)]
use pixel_core::Scene;
use pixel_show::Project;
use std::sync::Arc;
mod handles;
pub mod led;
mod monitor;
pub(super) mod rehearsal;
mod render;
mod viewport;

pub struct Preview {
    pub leds: led::Leds,
    renderer: render::Renderer,
    viewport: viewport::Viewport,
    pub monitor: monitor::Monitor,
    pub bounds: bool,
    pub active: bool,
    pub drag_active: bool,
    pub drag_recorded: bool,
    drag: Option<handles::Drag>,
    texture: Option<egui::TextureHandle>,
    shown: Arc<Vec<[u8; 3]>>,
}

impl Preview {
    pub fn new(reg: Arc<Registry>) -> Self {
        Self {
            leds: Default::default(),
            renderer: render::Renderer::new(reg),
            viewport: Default::default(),
            bounds: true,
            monitor: Default::default(),
            active: false,
            drag_active: false,
            drag_recorded: false,
            drag: None,
            texture: None,
            shown: Arc::default(),
        }
    }

    pub fn clear(&mut self) {
        self.renderer.clear();
        self.drag = None;
        self.drag_active = false;
        self.drag_recorded = false;
        self.viewport = Default::default();
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        response: &egui::Response,
        size: (u32, u32),
        frame: Arc<Vec<[u8; 3]>>,
        grid: bool,
    ) -> Rect {
        let area = response.rect;
        let rect = self.viewport.rect(response, size);
        let scale = rect.width() / size.0 as f32;
        let lamps = self.leds.spacing.enabled && scale >= 3. && frame.len() <= 65_536;
        if !lamps && !Arc::ptr_eq(&self.shown, &frame) {
            let image = egui::ColorImage::from_rgb(
                [size.0 as usize, size.1 as usize],
                frame.as_flattened(),
            );
            if let Some(texture) = &mut self.texture {
                texture.set(image, egui::TextureOptions::NEAREST)
            } else {
                self.texture = Some(ui.ctx().load_texture(
                    "led wall",
                    image,
                    egui::TextureOptions::NEAREST,
                ));
            }
            self.shown = frame.clone();
        }
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 6., INK);
        painter.rect_stroke(
            rect.expand(5.),
            4.,
            Stroke::new(1., Color32::from_rgb(50, 65, 84)),
            egui::StrokeKind::Outside,
        );
        if lamps {
            self.leds.draw(&painter, rect, size.0 as usize, &frame);
        } else if let Some(tex) = &self.texture {
            painter.image(
                tex.id(),
                rect,
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        if grid && scale >= 4. {
            let line = Stroke::new((scale * 0.095).max(0.65), Color32::from_black_alpha(156));
            for x in 1..size.0 {
                painter.vline(rect.left() + x as f32 * scale, rect.y_range(), line);
            }
            for y in 1..size.1 {
                painter.hline(rect.x_range(), rect.top() + y as f32 * scale, line);
            }
        }
        rect
    }
}

impl Editor {
    pub fn stage(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let studio = self.settings.defaults.studio_mode;
            crate::theme::tab_value(
                ui,
                &mut self.output,
                false,
                self.lang.t(if studio { "preview" } else { "stage" }),
            );
            ui.add_enabled_ui(self.snapshot.playing, |ui| {
                crate::theme::tab_value(
                    ui,
                    &mut self.output,
                    true,
                    self.lang
                        .t(if studio { "studio-program" } else { "program" }),
                );
            });
            if studio {
                ui.separator();
                self.take_button(ui);
            }
            let spacing = &mut self.preview.leds.spacing;
            if spacing.enabled && ui.available_size_before_wrap().x < 490. {
                ui.end_row();
            }
            ui.checkbox(&mut self.grid, self.lang.t("grid"));
            ui.checkbox(&mut spacing.enabled, self.lang.t("gaps"));
            if spacing.enabled {
                ui.spacing_mut().slider_width = 72.;
                ui.add(egui::Slider::new(&mut spacing.gap, 10..=75).suffix("%"));
                if ui.available_size_before_wrap().x < 230. {
                    ui.end_row();
                }
                ui.label(self.lang.t("preview-light"));
                ui.add(egui::Slider::new(&mut spacing.light, 50..=250).suffix("%"))
                    .on_hover_text(self.lang.t("preview-light-hint"));
            }
            ui.separator();
            ui.colored_label(
                crate::theme::accent(ui),
                self.lang.t(if self.devices.live && self.output {
                    "live"
                } else {
                    "preview"
                }),
            );
        });
        let id = self.scene_id().map(String::from);
        self.preview.active = false;
        let mut waiting = false;
        let snap = if self.output && self.snapshot.playing {
            let mut snap = self.snapshot.clone();
            if !self.settings.defaults.studio_mode
                && self.settings.defaults.show_pending
                && let Some(pending) = snap.pending_frame.take()
            {
                snap.frame = pending.pixels;
                snap.scene = pending.name;
                snap.event = None;
                waiting = true;
            }
            snap
        } else if let Some(id) = &id {
            let duration = self.scene_duration();
            match self.preview.renderer.frame(&self.doc, id, duration) {
                Ok(Some(snapshot)) => snapshot,
                Ok(None) => {
                    self.preview.active = true;
                    ui.spinner();
                    return;
                }
                Err(error) => {
                    ui.colored_label(Color32::LIGHT_RED, format!("{error:#}"));
                    return;
                }
            }
        } else {
            self.preview.clear();
            ui.centered_and_justified(|ui| ui.weak(self.lang.t("empty")));
            return;
        };
        if let Some(err) = &snap.error {
            ui.colored_label(Color32::LIGHT_RED, err);
            return;
        }
        self.preview.active = snap.playing;
        if snap.frame.is_empty() {
            return;
        }
        let size = snap.size;
        let available = vec2(ui.available_width(), (ui.available_height() - 32.).max(40.));
        let (area, response) = ui.allocate_exact_size(available, egui::Sense::click_and_drag());
        let silent_eq = snap.source_kinds.iter().any(|k| k == crate::audio::ID)
            && snap.frame.iter().all(|pixel| *pixel == [0; 3]);
        let rect = self
            .preview
            .draw(ui, &response, size, snap.frame.clone(), self.grid);
        if silent_eq && area.width() > 200. {
            ui.painter_at(area).text(
                area.center(),
                Align2::CENTER_CENTER,
                self.lang.t(self.audio.preview_note()),
                FontId::proportional(14.),
                ui.visuals().text_color(),
            );
        }
        if !self.output
            && let Some(id) = &id
            && !self.native_rhythm(id)
            && let Some(scene) = self.doc.scenes.get_mut(id)
        {
            if self.preview.bounds
                && self.doc.panels.len() > 1
                && let Ok(wall) = pixel_outputs::Wall::new(self.doc.panels.clone())
            {
                draw_panels(&ui.painter_at(area), &wall, rect);
            }
            self.preview
                .interact(ui, &response, rect, scene, &mut self.layer, &snap);
            let mut action = None;
            response.context_menu(|ui| {
                if let Some(layer) = scene.layers.get(self.layer) {
                    if let Some(d) = self.registry.get(&layer.kind) {
                        ui.strong(crate::editing::layer_label(layer, &self.lang.t(d.title)));
                    }
                    action = crate::editing::layer::menu(
                        ui,
                        &self.lang,
                        layer,
                        self.layer,
                        scene.layers.len(),
                        self.copied_transform.is_some(),
                    );
                    ui.separator();
                }
                if ui.button(self.lang.t("add-layer")).clicked() {
                    self.dialog = Some(crate::editing::Dialog::Source(id.clone()));
                    self.filter.clear();
                    self.focus_filter = true;
                    ui.close();
                }
            });
            if let Some(op) = action {
                self.layer_command(id, self.layer, op);
            }
        } else {
            self.preview.drag = None;
            self.preview.drag_active = false;
            self.preview.drag_recorded = false;
        }
        ui.horizontal_wrapped(|ui| {
            self.preview.viewport.controls(
                ui,
                &self.lang.t("canvas-fit"),
                &self.lang.t("canvas-zoom-hint"),
            );
            if !self.output {
                ui.checkbox(&mut self.preview.bounds, self.lang.t("canvas-bounds"))
                    .on_hover_text(self.lang.t("crop-hint"));
            }
            ui.separator();
            ui.monospace(format!("{} × {} px", size.0, size.1));
            ui.separator();
            if self.output {
                ui.label(snap.event.as_ref().unwrap_or(&snap.scene));
                if waiting {
                    ui.weak(self.lang.t("preview-wait"));
                }
            } else {
                ui.weak(self.lang.t("editing"));
                ui.add(egui::Label::new(RichText::new(&snap.scene).strong()).truncate())
                    .on_hover_text(self.lang.t("crop-hint"));
            }
        });
    }

    pub fn timeline(&mut self, ui: &mut Ui) {
        let standalone = self.held.standalone() || self.snapshot.schedule_standalone;
        let running = self.snapshot.playing && !standalone;
        let current = (!running).then(|| Timeline::build(&self.doc, false));
        ui.horizontal_wrapped(|ui| {
            let list = current.as_ref().unwrap_or(&self.running);
            ui.label(RichText::new(&list.name).strong());
            ui.weak(self.lang.summary(list.items.len(), list.ms));
            if self.snapshot.slots_active
                && !self.snapshot.uploading
                && !self.held.active()
                && self.snapshot.schedule_pending == 0
            {
                ui.menu_button(self.lang.t("match-panel"), |ui| {
                    ui.set_max_width(260.);
                    ui.weak(self.lang.t("match-panel-hint"));
                    ui.separator();
                    for (i, (name, _)) in list.items.iter().enumerate() {
                        if self.snapshot.can_align(i)
                            && ui.button(format!("{:02}  {name}", i + 1)).clicked()
                        {
                            self.player.align_slots(self.snapshot.playback_id, i);
                            ui.close();
                        }
                    }
                });
                if let Some((name, _)) = self.snapshot.slot_pending.and_then(|i| list.items.get(i))
                {
                    ui.weak(format!("{}  {name}", self.lang.t("next")));
                }
            }
            let rotation = list.rotation;
            if rotation {
                if ui.button(self.lang.t("schedule")).clicked() {
                    self.focus = Some(Tab::Schedule);
                }
            } else if ui.button(self.lang.t("playlist-edit")).clicked() {
                self.show_playlist();
                self.focus = Some(Tab::Playlist);
            }
            if self.snapshot.schedule_pending > 0 {
                if ui.button(self.lang.t("schedule-playing")).clicked() {
                    self.focus = Some(Tab::Schedule);
                }
            } else if self.live_match.automatic_active() {
                if ui.button(self.lang.t("audio-return")).clicked() {
                    self.live_match.dismiss_match();
                }
            } else if self.held.active() {
                ui.colored_label(
                    crate::theme::accent(ui),
                    self.lang.t(if standalone {
                        "scene-held"
                    } else {
                        "playlist-paused"
                    }),
                );
                if !standalone && ui.button(self.lang.t("audio-return")).clicked() {
                    self.held.stop();
                    self.output = true;
                }
            }
            if !rotation {
                self.playlist_actions(ui);
            }
        });
        let list = current.as_ref().unwrap_or(&self.running);
        if standalone || list.items.is_empty() {
            return;
        }
        let width = ((ui.available_width() - 5. * (list.items.len() - 1) as f32)
            / list.items.len() as f32)
            .clamp(86., 220.);
        let height = (ui.available_height() - 14.).clamp(62., 106.);
        let mut select = None;
        egui::ScrollArea::horizontal().show(ui, |ui| {
            if self.held.active() || self.snapshot.schedule_pending > 0 {
                ui.set_opacity(0.48);
            }
            ui.spacing_mut().item_spacing.x = 5.;
            ui.horizontal(|ui| {
                let mut start = 0;
                for (i, (name, duration_ms)) in list.items.iter().enumerate() {
                    let playing =
                        self.snapshot.playing && !self.held.active() && i == self.snapshot.index;
                    let selected = if self.snapshot.playing {
                        playing
                    } else {
                        self.library_scene.is_none() && i == self.cue
                    };
                    let (r, response) =
                        ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
                    let pointer = response
                        .hover_pos()
                        .or_else(|| response.interact_pointer_pos());
                    let hover = pointer.map(|p| offset((p.x - r.left()) / r.width(), *duration_ms));
                    if response.clicked()
                        && !self.connecting()
                        && !self.held.active()
                        && self.snapshot.schedule_pending == 0
                    {
                        select = Some((i, hover.unwrap_or(0)));
                    }
                    if let Some(ms) = hover.filter(|_| !self.held.active()) {
                        let time = (start + ms) as f64 / 1000.;
                        response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(format!(
                                "{name} ({time:.2} s)\n{}",
                                self.lang.t("seek")
                            ));
                    }
                    start += *duration_ms;
                    let painter = ui.painter_at(r);
                    let tint = if selected {
                        crate::theme::accent(ui)
                    } else {
                        ui.visuals().weak_text_color()
                    };
                    painter.rect_filled(
                        r,
                        5.,
                        if selected {
                            ui.visuals().selection.bg_fill
                        } else {
                            ui.visuals().widgets.inactive.bg_fill
                        },
                    );
                    painter.rect_filled(Rect::from_min_size(r.min, vec2(width, 3.)), 2., tint);
                    painter.text(
                        r.min + vec2(8., 11.),
                        Align2::LEFT_TOP,
                        format!("{:02}", i + 1),
                        FontId::monospace(12.),
                        tint,
                    );
                    painter.text(
                        r.right_top() + vec2(-7., 11.),
                        Align2::RIGHT_TOP,
                        format!("{:.1}s", *duration_ms as f32 / 1000.),
                        FontId::monospace(11.),
                        tint,
                    );
                    let label = painter.layout(
                        name.to_string(),
                        FontId::proportional(13.),
                        ui.visuals().text_color(),
                        width - 14.,
                    );
                    painter.galley(r.min + vec2(8., 33.), label, ui.visuals().text_color());
                    if playing {
                        let x = r.left()
                            + width * self.snapshot.elapsed_ms as f32
                                / self.snapshot.duration_ms.max(1) as f32;
                        painter.vline(x, r.y_range(), Stroke::new(2., crate::theme::accent(ui)));
                    }
                    if let Some(ms) = hover {
                        let x = r.left() + width * ms as f32 / *duration_ms as f32;
                        painter.vline(x, r.y_range(), Stroke::new(1.5, Color32::WHITE));
                    }
                }
            });
        });
        if let Some((i, ms)) = select {
            if self.snapshot.playing {
                self.player.seek(i, ms);
                self.output = true;
            } else {
                match self.player.preview_at(self.doc.clone(), i, ms) {
                    Ok(()) => {
                        self.running = Timeline::new(&self.doc);
                        self.output = true;
                        self.message.clear();
                    }
                    Err(error) => self.message = error.to_string(),
                }
            }
        }
    }
}

fn draw_panels(painter: &egui::Painter, wall: &pixel_outputs::Wall, canvas: Rect) {
    let scale = canvas.width() / wall.size().0 as f32;
    for panel in wall.panels() {
        if let Some((x, y, w, h)) = wall.bounds(&panel.id) {
            let rect = Rect::from_min_size(
                canvas.min + vec2(x as f32, y as f32) * scale,
                vec2(w as f32, h as f32) * scale,
            );
            painter.rect_stroke(
                rect,
                0.,
                Stroke::new(1., Color32::from_white_alpha(160)),
                egui::StrokeKind::Inside,
            );
            if rect.width() > 32. && rect.height() > 26. {
                let badge = rect.min + vec2(12., 12.);
                painter.circle_filled(badge, 9., Color32::from_black_alpha(196));
                painter.text(
                    badge,
                    Align2::CENTER_CENTER,
                    (panel.slot + 1).to_string(),
                    FontId::monospace(11.),
                    Color32::WHITE,
                );
            }
        }
    }
}

#[derive(Default)]
pub struct Timeline {
    pub rotation: bool,
    pub temporary: bool,
    name: String,
    ms: u64,
    items: Vec<(String, u64)>,
    ids: Vec<String>,
    captured: Option<Box<Project>>,
}

impl Timeline {
    pub(crate) fn next_cue(&self, index: usize) -> Option<&str> {
        let next = index.checked_add(1)?;
        let looped = self.captured_program()?.playlist().looped;
        let index = if next == self.items.len() && looped {
            0
        } else {
            next
        };
        self.items.get(index).map(|(name, _)| name.as_str())
    }

    pub(crate) fn captured_program(&self) -> Option<&Project> {
        self.captured.as_deref()
    }

    pub fn playlist_name(&self, doc: &Project) -> Option<&str> {
        let captured = self.captured.as_ref()?;
        let playlist = doc.playlists.get(&self.name)?;
        (!self.rotation && captured.playlist() == playlist).then_some(&self.name)
    }

    pub fn new(doc: &Project) -> Self {
        Self::build(doc, true)
    }

    fn build(doc: &Project, capture: bool) -> Self {
        let Ok(seq) = doc.sequence() else {
            return Self {
                name: doc.selected.clone(),
                ..Default::default()
            };
        };
        let items = seq
            .items()
            .iter()
            .map(|clip| (doc.scenes[&clip.scene_id].name.clone(), clip.duration_ms))
            .collect();
        let ids = seq
            .items()
            .iter()
            .map(|clip| clip.scene_id.clone())
            .collect();
        Self {
            name: doc.selected.clone(),
            ms: seq.duration_ms(),
            items,
            ids,
            captured: capture.then(|| Box::new(doc.clone())),
            rotation: false,
            temporary: false,
        }
    }

    pub fn changed(&self, doc: &Project) -> bool {
        let Some(old) = &self.captured else {
            return true;
        };
        old.selected != doc.selected
            || old.panels != doc.panels
            || old.playlist().transition != doc.playlist().transition
            || (old.playlists != doc.playlists && old.sequence().ok() != doc.sequence().ok())
            || self.ids.iter().any(|id| !old.same_scene(id, doc))
    }

    pub fn playing_id(&self, index: usize) -> Option<&str> {
        self.ids.get(index).map(String::as_str)
    }

    pub fn stored_slot(
        &self,
        doc: &Project,
        id: &str,
        order: &[u8],
        duration: Option<u64>,
    ) -> Option<u8> {
        let original = self.captured.as_ref()?;
        if original.panels != doc.panels
            || doc.playlist().transition.active()
            || !original.same_scene(id, doc)
        {
            return None;
        }
        let mut slots =
            self.ids
                .iter()
                .zip(&self.items)
                .zip(order)
                .filter_map(|((scene, (_, ms)), slot)| {
                    (scene == id && duration.is_none_or(|d| d == *ms)).then_some(*slot)
                });
        let first = slots.next()?;
        (first != 0 && slots.all(|n| n == first)).then_some(first)
    }

    pub fn matches_row(&self, doc: &Project, index: usize) -> bool {
        self.name == doc.selected
            && self.items.len() == doc.playlist().items.len()
            && matches!(doc.playlist().items.get(index).map(|cue| &cue.target),
                Some(pixel_timeline::Target::Scene(id)) if self.ids.get(index) == Some(id))
    }
}

fn offset(fraction: f32, duration: u64) -> u64 {
    ((fraction.clamp(0., 1.) * duration as f32).round() as u64).min(duration.saturating_sub(1))
}

#[test]
fn layer_names_preserve_stored_slots_but_source_edits_invalidate_them() {
    let mut doc = Project::default();
    let layer = pixel_core::Layer::new("text", serde_json::json!({"text": "Hi"}));
    let id = doc.add_scene(
        Scene {
            name: "Greeting".into(),
            layers: vec![layer],
        },
        2000,
    );
    let list = Timeline::new(&doc);
    doc.scenes.get_mut(&id).unwrap().layers[0].name = "Caption".into();
    assert!(!list.changed(&doc));
    assert_eq!(list.stored_slot(&doc, &id, &[4], None), Some(4));
    doc.scenes.get_mut(&id).unwrap().layers[0].settings["text"] = "Bye".into();
    assert!(list.changed(&doc));
    assert_eq!(
        list.captured_program().unwrap().scenes[&id].layers[0].settings["text"],
        "Hi"
    );
    assert_eq!(list.stored_slot(&doc, &id, &[4], None), None);
}

#[test]
fn next_cue_uses_the_playing_copy_and_wraps_only_in_a_loop() {
    let mut doc = Project::default();
    for name in ["First", "Second"] {
        doc.add_scene(
            Scene {
                name: name.into(),
                layers: vec![],
            },
            8000,
        );
    }
    doc.playlist_mut().looped = false;
    let once = Timeline::new(&doc);
    doc.playlist_mut().looped = true;
    let looping = Timeline::new(&doc);
    doc.playlist_mut().items.reverse();
    assert_eq!(once.next_cue(0), Some("Second"));
    assert_eq!(once.next_cue(1), None);
    assert_eq!(looping.next_cue(1), Some("First"));
    assert_eq!(looping.next_cue(usize::MAX), None);
}

#[test]
fn repeated_scene_tags_match_the_sampled_duration() {
    let mut doc = Project::default();
    let id = doc.add_scene(
        Scene {
            name: "Animation".into(),
            layers: vec![],
        },
        2000,
    );
    let mut second = doc.playlist().items[0].clone();
    second.duration_ms = 8000;
    doc.playlist_mut().items.push(second);
    let list = Timeline::new(&doc);
    let slot = |duration| list.stored_slot(&doc, &id, &[4, 6], duration);
    assert_eq!(slot(None), None);
    assert_eq!(slot(Some(2000)), Some(4));
    assert_eq!(slot(Some(8000)), Some(6));
    assert_eq!(slot(Some(3000)), None);
}

#[test]
fn timeline_pointer_keeps_both_edges_inside_the_cue() {
    assert_eq!(offset(-0.2, 8000), 0);
    assert_eq!(offset(0.375, 8000), 3000);
    assert_eq!(offset(1., 8000), 7999);
    assert_eq!(offset(0.9, 1), 0);
}

#[test]
fn timeline_tracks_only_edits_affecting_the_playing_list() {
    let mut doc = Project::default();
    let scene = Scene {
        name: "EQ".into(),
        layers: vec![],
    };
    let id = doc.add_scene(scene.clone(), 8000);
    let list = Timeline::new(&doc);
    doc.insert_scene(scene.clone());
    assert!(!list.changed(&doc));
    doc.scenes.get_mut(&id).unwrap().name.push('!');
    assert!(list.changed(&doc));
    doc.scenes.insert(id, scene.clone());
    doc.playlist_mut().items[0].duration_ms = 4000;
    assert!(list.changed(&doc));
    doc.playlist_mut().items[0].duration_ms = 8000;
    doc.playlist_mut().looped ^= true;
    assert!(list.changed(&doc));
    doc.playlist_mut().looped ^= true;
    assert!(!list.changed(&doc));
    doc.add_scene(scene, 8000);
    assert!(list.changed(&doc));
    let list = Timeline::new(&doc);
    doc.playlist_mut().items.swap(0, 1);
    assert!(list.changed(&doc));
}
