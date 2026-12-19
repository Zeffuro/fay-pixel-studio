use super::*;
use crate::{
    preview::led::Leds,
    settings::{EditorDefaults, Settings},
};
use egui::{Painter, Rect, TextureHandle, TextureOptions, pos2};
use std::{collections::VecDeque, rc::Rc};

#[derive(Default)]
pub(super) struct View {
    pub editor: Surface,
    pub thumbs: Surface,
}

impl View {
    pub fn sync(&mut self, leds: &Leds, grid: bool, defaults: &EditorDefaults) {
        self.editor.enabled = defaults.drawing_leds;
        self.thumbs.enabled = defaults.thumbnail_leds;
        for surface in [&mut self.editor, &mut self.thumbs] {
            surface.leds.spacing = leds.spacing;
            surface.grid = grid;
        }
    }

    pub fn options(&self, ui: &mut Ui, lang: &I18n, settings: &mut Settings) {
        ui.horizontal_wrapped(|ui| {
            ui.weak(lang.t("gaps"))
                .on_hover_text(lang.t("art-use-canvas"));
            let mut changed = false;
            for (value, label, hint) in [
                (
                    &mut settings.defaults.drawing_leds,
                    "art-edit",
                    "drawing-leds-hint",
                ),
                (
                    &mut settings.defaults.thumbnail_leds,
                    "art-thumbs",
                    "thumbnail-leds-hint",
                ),
            ] {
                changed |= ui
                    .checkbox(value, lang.t(label))
                    .on_hover_text(lang.t(hint))
                    .changed();
            }
            if changed {
                settings.mark_dirty();
            }
        });
    }
}

#[derive(Default)]
pub(super) struct Surface {
    pub(super) enabled: bool,
    grid: bool,
    leds: Leds,
}

pub(super) struct Image {
    texture: TextureHandle,
    rgb: Vec<[u8; 3]>,
}

impl Surface {
    pub fn grid(&self) -> bool {
        !self.enabled || self.grid
    }

    pub fn background(&self, painter: &Painter, rect: Rect, cell: f32) {
        if self.enabled {
            painter.rect_filled(rect, 0., crate::INK);
        } else {
            checker(painter, rect, cell);
        }
    }

    pub fn paint(
        &mut self,
        painter: &Painter,
        rect: Rect,
        image: &Image,
        ghost: Option<&Rc<Image>>,
    ) {
        let w = image.texture.size()[0];
        if self.enabled
            && rect.width() * painter.ctx().pixels_per_point() >= 2. * w as f32
            && image.rgb.len() <= 65536
        {
            self.leds.draw(painter, rect, w, &image.rgb);
            if let Some(ghost) = ghost {
                paint(painter, rect, &ghost.texture, true);
            }
        } else {
            if let Some(ghost) = ghost {
                paint(painter, rect, &ghost.texture, true);
            }
            paint(painter, rect, &image.texture, false);
        }
    }
}

#[derive(Default)]
pub(super) struct Frames(VecDeque<(usize, Rc<Image>)>, pub u64);

impl Frames {
    pub fn clear(&mut self) {
        self.0.clear();
        self.1 = self.1.wrapping_add(1);
    }

    pub fn invalidate(&mut self, index: usize) {
        self.0.retain(|(id, _)| *id != index);
        self.1 = self.1.wrapping_add(1);
    }

    pub fn image(&mut self, ui: &Ui, draft: &Draft, index: usize) -> Rc<Image> {
        if let Some(i) = self.0.iter().position(|(id, _)| *id == index) {
            let hit = self.0.remove(i).unwrap();
            self.0.push_back(hit);
        } else {
            let frame = draft.drawing.composite(index);
            let image = texture(ui, draft.clip(), &frame);
            self.0.push_back((index, image));
            let area = (draft.clip().width * draft.clip().height) as usize;
            while self.0.len() > (4 * 1024 * 1024 / area).min(64) {
                self.0.pop_front();
            }
        }
        self.0.back().unwrap().1.clone()
    }
}

pub(super) fn texture(ui: &Ui, clip: &Clip, frame: &Frame) -> Rc<Image> {
    let size = [clip.width as usize, clip.height as usize];
    let mut image = egui::ColorImage::filled(size, Color32::TRANSPARENT);
    let mut rgb = vec![[0; 3]; image.pixels.len()];
    for (&pos, &[r, g, b, a]) in &frame.pixels {
        rgb[pos as usize] = [r, g, b].map(|v| ((u16::from(v) * u16::from(a) + 127) / 255) as u8);
        image.pixels[pos as usize] = Color32::from_rgba_unmultiplied(r, g, b, a);
    }
    Rc::new(Image {
        texture: ui
            .ctx()
            .load_texture("drawing", image, TextureOptions::NEAREST),
        rgb,
    })
}

pub(super) fn shifted(ui: &Ui, draft: &Draft, area: Bounds, delta: [i32; 2]) -> Rc<Image> {
    texture(ui, draft.clip(), &shifted_frame(draft, area, delta))
}

pub(super) fn shifted_frame(draft: &Draft, area: Bounds, [x, y]: [i32; 2]) -> Frame {
    let layers = draft
        .drawing
        .layers
        .iter()
        .map(|(_, visible, alpha, clip)| {
            let frame = clip.frames[draft.frame].clone();
            let copy = Clip {
                width: clip.width,
                height: clip.height,
                frames: vec![frame],
            };
            (String::new(), *visible, *alpha, copy)
        })
        .collect();
    let mut drawing = Drawing { layers };
    drawing.layers[draft.active].3.move_selection(0, area, x, y);
    drawing.composite(0)
}

pub(super) fn checker(painter: &Painter, rect: Rect, cell: f32) {
    let visible = painter.clip_rect().intersect(rect);
    if !visible.is_positive() {
        return;
    }
    let start = (visible.min - rect.min) / cell;
    let end = (visible.max - rect.min) / cell;
    painter.rect_filled(rect, 0., Color32::from_rgb(39, 45, 54));
    for y in start.y as u32..end.y.ceil() as u32 {
        for x in start.x as u32..end.x.ceil() as u32 {
            if (x + y) % 2 == 0 {
                let min = rect.min + vec2(x as f32, y as f32) * cell;
                let tile = Rect::from_min_size(min, vec2(cell, cell)).intersect(rect);
                painter.rect_filled(tile, 0., Color32::from_rgb(60, 67, 78));
            }
        }
    }
}

pub(super) fn paint(painter: &Painter, rect: Rect, texture: &TextureHandle, ghost: bool) {
    let tint = if ghost {
        Color32::from_white_alpha(67)
    } else {
        Color32::WHITE
    };
    painter.image(
        texture.id(),
        rect,
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        tint,
    );
}

#[test]
fn independent_led_views_follow_saved_choices_even_with_flat_canvas() {
    let mut defaults = EditorDefaults::default();
    let mut view = View::default();
    let mut leds = Leds::default();
    leds.spacing.enabled = false;
    leds.spacing.gap = 63;
    for (editor, thumbs) in [(false, false), (true, false), (false, true), (true, true)] {
        defaults.drawing_leds = editor;
        defaults.thumbnail_leds = thumbs;
        view.sync(&leds, false, &defaults);
        assert_eq!((view.editor.enabled, view.thumbs.enabled), (editor, thumbs));
        assert_eq!(view.editor.grid(), !editor);
        assert_eq!(view.thumbs.leds.spacing.gap, 63);
        assert_eq!(view.editor.leds.spacing.gap, 63);
    }
}
