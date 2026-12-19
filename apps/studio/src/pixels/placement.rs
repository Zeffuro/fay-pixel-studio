use super::*;
use canvas::Cell;
use egui::{DragAndDrop, PointerButton, Rect};

pub(super) struct Sprite {
    pub name: String,
    pub drawing: Option<Drawing>,
}

struct Step {
    frame: [usize; 2],
    ms: u32,
}

fn timeline(base: &Clip, sprite: &Clip) -> Result<Vec<Step>, &'static str> {
    let tracks = [base, sprite];
    let duration = match (base.frames.len(), sprite.frames.len()) {
        (_, 1) => base.duration_ms(),
        (1, _) => sprite.duration_ms(),
        _ => base.duration_ms().max(sprite.duration_ms()),
    };
    let mut steps = Vec::new();
    let mut frame = [0; 2];
    let mut next = tracks.map(|clip| u64::from(clip.frames[0].ms));
    let mut time = 0;
    while time < duration {
        if steps.len() == MAX_FRAMES {
            return Err("art-limit");
        }
        let mut end = duration;
        for i in 0..2 {
            if frame[i] + 1 < tracks[i].frames.len() {
                end = end.min(next[i]);
            }
        }
        let ms = (end - time) as u32;
        if !(50..=30_000).contains(&ms) {
            return Err("art-place-timing");
        }
        steps.push(Step { frame, ms });
        time = end;
        for i in 0..2 {
            if next[i] == end && frame[i] + 1 < tracks[i].frames.len() {
                frame[i] += 1;
                next[i] += u64::from(tracks[i].frames[frame[i]].ms);
            }
        }
    }
    Ok(steps)
}

impl Sprite {
    fn placed(
        &self,
        draft: &Draft,
        at: Option<Cell>,
        preview: bool,
    ) -> Result<(Draft, Bounds), &'static str> {
        let source = self.drawing.as_ref().ok_or("art-library-invalid")?;
        let sprite = &source.layers[0].3;
        let base = draft.clip();
        let (width, height) = (base.width, base.height);
        if sprite.width > width || sprite.height > height {
            return Err("art-place-size");
        }
        if draft.drawing.layers.len() + source.layers.len() > MAX_LAYERS {
            return Err("art-place-layers");
        }
        let origin = |size: u32, length: u32, axis: usize| {
            at.map_or((length - size) / 2, |cell| {
                cell[axis].saturating_sub(size / 2).min(length - size)
            })
        };
        let x = origin(sprite.width, width, 0);
        let y = origin(sprite.height, height, 1);
        let steps = timeline(base, sprite)?;
        let current = steps.partition_point(|step| step.frame[0] < draft.frame);
        let mut layers = Vec::new();
        let mut remaining = MAX_PIXELS;
        for (track, drawing) in [&draft.drawing, source].into_iter().enumerate() {
            for (name, visible, opacity, clip) in &drawing.layers {
                let mut frames = Vec::new();
                for (i, step) in steps.iter().enumerate() {
                    let pixels = &clip.frames[step.frame[track]].pixels;
                    remaining = remaining.checked_sub(pixels.len()).ok_or("art-limit")?;
                    if preview && i != current {
                        continue;
                    }
                    let pixels = if track == 0 {
                        pixels.clone()
                    } else {
                        pixels
                            .iter()
                            .map(|(&p, &color)| {
                                ((y + p / clip.width) * width + x + p % clip.width, color)
                            })
                            .collect()
                    };
                    frames.push(Frame {
                        ms: step.ms,
                        pixels,
                    });
                }
                let name = if track == 1 && name.is_empty() {
                    self.name.chars().take(128).collect()
                } else {
                    name.clone()
                };
                layers.push((
                    name,
                    *visible,
                    *opacity,
                    Clip {
                        width,
                        height,
                        frames,
                    },
                ));
            }
        }
        let active = draft.drawing.layers.len()
            + source.layers.iter().rposition(|layer| layer.1).unwrap_or(0);
        let drawing = Drawing { layers };
        let frame = if preview { 0 } else { current };
        let result = Draft {
            drawing,
            active,
            frame,
            selection: None,
            separate: draft.separate,
        };
        Ok((result, [x, y, x + sprite.width, y + sprite.height]))
    }
}

impl Editor {
    pub(super) fn insert_sprite(&mut self, sprite: &Sprite, at: Option<Cell>, lang: &I18n) {
        match sprite.placed(&self.draft, at, false) {
            Ok((draft, _)) => {
                self.checkpoint();
                self.draft = draft;
                self.drag = None;
                self.editing_name = false;
                self.reveal_frame = true;
            }
            Err(key) => self.error = lang.t(key),
        }
    }

    pub(super) fn sprite_target(
        &mut self,
        ui: &Ui,
        rect: Rect,
        side: f32,
        lang: &I18n,
    ) -> Option<(Frame, Bounds)> {
        let sprite = DragAndDrop::payload::<Sprite>(ui.ctx())?;
        let pos = ui.input(|i| i.pointer.interact_pos())?;
        if !ui.is_enabled() || !ui.rect_contains_pointer(rect) || !ui.input(|i| i.focused) {
            return None;
        }
        let cell = (pos - rect.min) / side;
        let at = Some([cell.x as u32, cell.y as u32]);
        if ui.input(|i| i.pointer.button_released(PointerButton::Primary)) {
            DragAndDrop::clear_payload(ui.ctx());
            self.insert_sprite(&sprite, at, lang);
            return None;
        }
        match sprite.placed(&self.draft, at, true) {
            Ok((draft, area)) => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                Some((draft.drawing.composite(0), area))
            }
            Err(_) => {
                ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests;
