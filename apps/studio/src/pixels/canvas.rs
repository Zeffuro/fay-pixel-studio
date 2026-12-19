use super::*;
use egui::{Pos2, Rect, Stroke, StrokeKind};

pub(super) type Cell = [u32; 2];

pub(super) enum Drag {
    Stroke(Cell, bool),
    Select(Cell),
    Move(Bounds, Cell),
}

pub(super) fn inside([l, t, r, b]: Bounds, [x, y]: Cell) -> bool {
    (l..r).contains(&x) && (t..b).contains(&y)
}

fn bounds([x, y]: Cell, [u, v]: Cell) -> Bounds {
    [x.min(u), y.min(v), x.max(u) + 1, y.max(v) + 1]
}

fn shift([l, t, r, b]: Bounds, from: Cell, to: Cell, w: u32, h: u32) -> [i32; 2] {
    [
        (to[0] as i32 - from[0] as i32).clamp(-(l as i32), (w - r) as i32),
        (to[1] as i32 - from[1] as i32).clamp(-(t as i32), (h - b) as i32),
    ]
}

impl Editor {
    pub(super) fn selection_target(&mut self, ui: &Ui, button: egui::Response) -> bool {
        if !matches!(self.drag, Some(Drag::Move(..))) || !ui.rect_contains_pointer(button.rect) {
            return button.clicked();
        }
        if button.enabled() {
            ui.painter().rect_stroke(
                button.rect,
                3.,
                (2., crate::theme::accent(ui)),
                StrokeKind::Inside,
            );
        }
        if ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary)) {
            self.drag = None;
            return button.enabled() && ui.input(|i| i.focused);
        }
        false
    }

    fn pointer_tool(&self, erase: bool, alt: bool) -> Tool {
        if erase {
            Tool::Erase
        } else if alt {
            Tool::Pick
        } else {
            self.tool
        }
    }

    fn begin(&mut self, at: Cell, erase: bool, alt: bool, lang: &I18n) {
        self.playing = None;
        match self.pointer_tool(erase, alt) {
            Tool::Select => {
                if let Some(b) = self.draft.selection.filter(|&b| inside(b, at)) {
                    self.drag = Some(Drag::Move(b, at));
                } else {
                    self.draft.selection = Some(bounds(at, at));
                    self.drag = Some(Drag::Select(at));
                }
            }
            Tool::Pick => {
                let p = at[1] * self.draft.clip().width + at[0];
                if let Some(&[r, g, b, a]) =
                    self.draft.clip().frames[self.draft.frame].pixels.get(&p)
                {
                    self.color = [r, g, b];
                    self.opacity = a;
                    if !alt {
                        self.choose_tool(Tool::Pen);
                    }
                }
            }
            Tool::Fill => {
                if !self.fill(at) {
                    self.error = lang.t("art-limit");
                }
            }
            tool => {
                self.checkpoint();
                self.draft.selection = None;
                self.drag = Some(Drag::Stroke(at, tool == Tool::Erase));
            }
        }
    }

    fn advance(&mut self, at: Cell, released: bool, lang: &I18n) -> [i32; 2] {
        let mut offset = [0, 0];
        let Some(mut drag) = self.drag.take() else {
            return offset;
        };
        match &mut drag {
            Drag::Stroke(prev, erase) => {
                if !self.stroke(*prev, at, *erase) {
                    self.error = lang.t("art-limit");
                }
                *prev = at;
            }
            Drag::Select(from) => self.draft.selection = Some(bounds(*from, at)),
            Drag::Move(area, from) => {
                let clip = self.draft.clip();
                let [x, y] = shift(*area, *from, at, clip.width, clip.height);
                if !released {
                    offset = [x, y];
                } else if (x != 0 || y != 0) && self.draft.selected() {
                    let tween = self.tween;
                    self.change(lang, |d| d.translate(x, y, tween));
                } else if at == *from {
                    self.draft.selection = None;
                }
            }
        }
        if !released {
            self.drag = Some(drag);
        }
        offset
    }

    pub(super) fn canvas(&mut self, ui: &mut Ui, height: f32, lang: &I18n) {
        let (w, h) = (self.draft.clip().width, self.draft.clip().height);
        let width = ui.available_width();
        let side =
            (width / w as f32).min(height / h as f32).clamp(0.1, 40.) * f32::from(self.zoom) / 100.;
        let size = vec2(w as f32, h as f32) * side;
        if let Some(start) = self.playing {
            let ms = start.elapsed().as_millis() as u64;
            self.draft.frame = self.draft.clip().frame_index(ms, true);
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        egui::ScrollArea::both()
            .id_salt("drawing")
            .max_height(height)
            .auto_shrink([false, true])
            .scroll_source(egui::scroll_area::ScrollSource {
                scroll_bar: true,
                ..egui::scroll_area::ScrollSource::MOUSE_WHEEL
            })
            .show(ui, |ui| {
                let (space, response) = ui.allocate_exact_size(
                    vec2(width.max(size.x), size.y),
                    egui::Sense::click_and_drag(),
                );
                let rect = Rect::from_center_size(space.center(), size);
                let to_cell = |pos: Pos2| {
                    let v = (pos - rect.min) / side;
                    [(v.x as u32).min(w - 1), (v.y as u32).min(h - 1)]
                };
                let mut delta = [0, 0];
                ui.input(|i| {
                    let p = &i.pointer;
                    if response.contains_pointer()
                        && self.drag.is_none()
                        && let Some(origin) = p.press_origin().or(p.interact_pos())
                        && rect.contains(origin)
                        && (p.primary_pressed() || p.secondary_pressed())
                    {
                        if self.draft.drawing.layers[self.draft.active].1 {
                            self.begin(
                                to_cell(origin),
                                p.secondary_pressed(),
                                i.modifiers.alt,
                                lang,
                            );
                        } else {
                            self.error = lang.t("art-hidden");
                        }
                    }
                    if let Some(pos) = p.interact_pos() {
                        delta = self.advance(
                            to_cell(pos),
                            !p.primary_down() && !p.secondary_down(),
                            lang,
                        );
                    } else if !p.any_down() {
                        self.drag = None;
                    }
                });
                let placement = self.sprite_target(ui, rect, side, lang);
                if response.hovered() && placement.is_none() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                }
                let painter = ui.painter_at(rect);
                self.view.editor.background(&painter, rect, 10.);
                let select = if let Some((_, area)) = &placement {
                    Some(*area)
                } else if self.tool == Tool::Select && self.playing.is_none() {
                    self.draft.selection
                } else {
                    None
                };
                let coord = |x: u32, y: u32| rect.min + vec2(x as f32, y as f32) * side;
                let offset = vec2(delta[0] as f32, delta[1] as f32) * side;
                let d = &self.draft;
                self.broadcast.shift = select.filter(|_| delta != [0, 0]).map(|area| (area, delta));
                let image = if let Some((frame, _)) = &placement {
                    preview::texture(ui, d.clip(), frame)
                } else if let Some(area) = select.filter(|_| delta != [0, 0]) {
                    preview::shifted(ui, d, area, delta)
                } else {
                    self.previews.image(ui, d, d.frame)
                };
                let ghost = (self.onion && d.frame > 0 && self.playing.is_none())
                    .then(|| self.previews.image(ui, d, d.frame - 1));
                self.view
                    .editor
                    .paint(&painter, rect, &image, ghost.as_ref());
                if self.view.editor.grid() && side >= 6. && self.playing.is_none() {
                    let stroke = Stroke::new(1., Color32::from_white_alpha(34));
                    for x in 0..=w {
                        painter.line_segment([coord(x, 0), coord(x, h)], stroke);
                    }
                    for y in 0..=h {
                        painter.line_segment([coord(0, y), coord(w, y)], stroke);
                    }
                }
                if let Some([l, t, r, b]) = select {
                    let outline = Rect::from_min_max(coord(l, t), coord(r, b)).translate(offset);
                    painter.rect_stroke(outline, 0., (3., Color32::BLACK), StrokeKind::Inside);
                    painter.rect_stroke(
                        outline,
                        0.,
                        (1.5, crate::theme::accent(ui)),
                        StrokeKind::Inside,
                    );
                }
                if response.hovered()
                    && placement.is_none()
                    && self.playing.is_none()
                    && let Some(pos) = response.hover_pos().filter(|p| rect.contains(*p))
                {
                    let tool = ui
                        .input(|i| self.pointer_tool(i.pointer.secondary_down(), i.modifiers.alt));
                    let size = if matches!(tool, Tool::Pen | Tool::Erase) {
                        self.brush_size
                    } else {
                        1
                    };
                    let [l, t, r, b] = brush::footprint(to_cell(pos), size, w, h);
                    let outline = Rect::from_min_max(coord(l, t), coord(r, b));
                    painter.rect_stroke(outline, 0., (3., Color32::BLACK), StrokeKind::Inside);
                    painter.rect_stroke(outline, 0., (1., Color32::WHITE), StrokeKind::Inside);
                }
            });
    }
}
