use super::*;
use egui::{Rect, StrokeKind};

impl Editor {
    pub(super) fn toggle_animation(&mut self) {
        self.playing = if self.playing.is_some() {
            None
        } else {
            self.draft.selection = None;
            Some(Instant::now())
        };
    }

    pub(super) fn step_frame(&mut self, forward: bool) {
        let count = self.draft.clip().frames.len();
        let step = if forward { 1 } else { count - 1 };
        self.playing = None;
        self.draft.frame = (self.draft.frame + step) % count;
        self.draft.selection = None;
        self.reveal_frame = true;
    }

    pub(super) fn timeline(&mut self, ui: &mut Ui, lang: &I18n) {
        let t = |key| lang.t(key);
        ui.horizontal_wrapped(|ui| {
            let count = self.draft.clip().frames.len();
            if ui
                .button(t(if self.playing.is_some() {
                    "stop"
                } else {
                    "art-play"
                }))
                .on_hover_text("Enter")
                .clicked()
            {
                self.toggle_animation();
            }
            let i = self.draft.frame;
            ui.label(format!("{}/{}", i + 1, count))
                .on_hover_text(t("art-frames-hint"));
            let mut ms = self.draft.clip().frames[i].ms;
            let change = ui.add(
                egui::DragValue::new(&mut ms)
                    .range(50..=30000)
                    .speed(5.)
                    .suffix(" ms"),
            );
            if change.changed() {
                if !self.timing_drag {
                    self.checkpoint();
                }
                self.timing_drag = change.dragged();
                self.playing = None;
                self.draft.set_time(ms);
            }
            if !change.dragged() {
                self.timing_drag = false;
            }
            for (duplicate, key) in [(false, "art-add"), (true, "duplicate")] {
                if ui
                    .add_enabled(count < MAX_FRAMES, egui::Button::new(t(key)))
                    .clicked()
                {
                    self.change(lang, |d| d.insert(duplicate));
                }
            }
            if ui.button(t("art-remove")).clicked() {
                self.checkpoint();
                self.draft.remove();
            }
        });
        let clip = self.draft.clip();
        let thumb = if self.view.thumbs.enabled {
            crate::preview::led::mini_size((clip.width, clip.height), vec2(192., 72.))
                .max(vec2(76., 29.))
        } else {
            vec2(76., 29.)
        };
        egui::ScrollArea::horizontal()
            .id_salt("frames")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for index in 0..self.draft.clip().frames.len() {
                        let (rect, response) =
                            ui.allocate_exact_size(thumb + vec2(10., 27.), egui::Sense::click());
                        if response.clicked() {
                            self.playing = None;
                            self.draft.frame = index;
                            self.draft.selection = None;
                        }
                        let active = index == self.draft.frame;
                        if active && (self.playing.is_some() || self.reveal_frame) {
                            self.reveal_frame = false;
                            response.scroll_to_me(None);
                        }
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let p = ui.painter_at(rect);
                        let stroke = if active {
                            egui::Stroke::new(1.5, crate::theme::accent(ui))
                        } else {
                            ui.style().interact(&response).bg_stroke
                        };
                        p.rect_stroke(rect, 4., stroke, StrokeKind::Inside);
                        let clip = self.draft.clip();
                        let dims = vec2(clip.width as f32, clip.height as f32);
                        let scale = (thumb / dims).min_elem();
                        let area = Rect::from_center_size(
                            rect.center_top() + vec2(0., 5. + thumb.y * 0.5),
                            (dims * scale).max(vec2(1., 1.)),
                        );
                        self.view.thumbs.background(&p, area, 5.);
                        let image = self.previews.image(ui, &self.draft, index);
                        self.view.thumbs.paint(&p, area, &image, None);
                        let label = format!("{}   {} ms", index + 1, clip.frames[index].ms);
                        p.text(
                            rect.center_bottom() - vec2(0., 5.),
                            egui::Align2::CENTER_BOTTOM,
                            label,
                            egui::FontId::proportional(11.),
                            ui.visuals().text_color(),
                        );
                    }
                });
            });
    }
}
