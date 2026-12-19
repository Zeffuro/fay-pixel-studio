use super::*;

#[derive(Clone, Copy)]
enum Turn {
    Left,
    Right,
    Half,
}

impl Turn {
    fn size(self, w: u32, h: u32) -> (u32, u32) {
        if matches!(self, Self::Half) {
            (w, h)
        } else {
            (h, w)
        }
    }

    fn cell(self, x: u32, y: u32, w: u32, h: u32) -> (u32, u32) {
        match self {
            Self::Left => (y, w - 1 - x),
            Self::Right => (h - 1 - y, x),
            Self::Half => (w - 1 - x, h - 1 - y),
        }
    }
}

impl Draft {
    fn rotate(&mut self, turn: Turn) -> bool {
        if let Some([l, t, r, b]) = self.selection {
            let frame = self.frame;
            if !self.selected() {
                return false;
            }
            let clip = self.clip_mut();
            let (w, h) = (r - l, b - t);
            let (new_w, new_h) = turn.size(w, h);
            if new_w > clip.width || new_h > clip.height {
                return false;
            }
            let ox = ((l + r) / 2)
                .saturating_sub(new_w / 2)
                .min(clip.width - new_w);
            let oy = ((t + b) / 2)
                .saturating_sub(new_h / 2)
                .min(clip.height - new_h);
            let mut moved = Vec::new();
            clip.frames[frame].pixels.retain(|p, rgba| {
                let (x, y) = (*p % clip.width, *p / clip.width);
                if canvas::inside([l, t, r, b], [x, y]) {
                    let (u, v) = turn.cell(x - l, y - t, w, h);
                    moved.push(((v + oy) * clip.width + u + ox, *rgba));
                    false
                } else {
                    true
                }
            });
            clip.frames[frame].pixels.extend(moved);
            self.selection = Some([ox, oy, ox + new_w, oy + new_h]);
        } else {
            for (_, _, _, clip) in &mut self.drawing.layers {
                let (w, h) = (clip.width, clip.height);
                (clip.width, clip.height) = turn.size(w, h);
                for frame in &mut clip.frames {
                    frame.pixels = std::mem::take(&mut frame.pixels)
                        .into_iter()
                        .map(|(p, rgba)| {
                            let (x, y) = turn.cell(p % w, p / w, w, h);
                            (y * clip.width + x, rgba)
                        })
                        .collect();
                }
            }
        }
        true
    }
}

impl Editor {
    pub(super) fn transform_controls(&mut self, ui: &mut Ui, lang: &I18n) {
        const STEPS: [u16; 11] = [10, 25, 50, 75, 100, 125, 150, 200, 300, 500, 800];
        if ui
            .add_enabled(self.zoom > 10, egui::Button::new("-"))
            .clicked()
        {
            self.zoom = STEPS
                .into_iter()
                .rev()
                .find(|&n| n < self.zoom)
                .unwrap_or(10);
        }
        ui.add(
            egui::DragValue::new(&mut self.zoom)
                .range(10..=800)
                .suffix("%"),
        );
        if ui
            .add_enabled(self.zoom < 800, egui::Button::new("+"))
            .clicked()
        {
            self.zoom = STEPS.into_iter().find(|&n| n > self.zoom).unwrap_or(800);
        }
        if ui.button(lang.t("art-fit")).clicked() {
            self.zoom = 100;
        }
        ui.menu_button(lang.t("art-rotate"), |ui| {
            let selected = self.draft.selection.is_some();
            ui.weak(lang.t(if selected {
                "art-rotate-selection"
            } else {
                "art-rotate-all"
            }));
            for (turn, name) in [
                (Turn::Left, "-90°"),
                (Turn::Right, "+90°"),
                (Turn::Half, "180°"),
            ] {
                if ui
                    .add_enabled(!selected || self.draft.selected(), egui::Button::new(name))
                    .clicked()
                {
                    let mut next = self.draft.clone();
                    if next.rotate(turn) {
                        self.checkpoint();
                        self.draft = next;
                    } else {
                        self.error = lang.t("art-rotate-size");
                    }
                    ui.close();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_all_layers_and_frames_without_losing_alpha_or_timing() {
        let mut d = Draft::new(Clip::blank(4, 2).into());
        d.clip_mut().frames[0].pixels.insert(3, [7; 4]);
        assert!(d.add_layer(true));
        assert!(d.insert(true));
        d.set_time(145);
        let before = d.clone();
        assert!(d.rotate(Turn::Right));
        assert_eq!((d.clip().width, d.clip().height), (2, 4));
        for layer in &d.drawing.layers {
            for frame in &layer.3.frames {
                assert_eq!(frame.pixels[&7], [7; 4]);
            }
        }
        assert!(d.rotate(Turn::Left));
        assert_eq!(d, before);
    }

    #[test]
    fn selection_turns_stay_on_the_active_layer_and_reject_clipping() {
        let mut d = Draft::new(Clip::blank(4, 2).into());
        d.clip_mut().frames[0].pixels.insert(0, [42; 4]);
        assert!(d.add_layer(true));
        d.selection = Some([0, 0, 4, 1]);
        let before = d.clone();
        assert!(!d.rotate(Turn::Left));
        assert_eq!(d, before);
        d.selection = Some([0, 0, 2, 1]);
        assert!(d.rotate(Turn::Left));
        assert_eq!(d.selection, Some([1, 0, 2, 2]));
        assert_eq!(d.clip().frames[0].pixels[&5], [42; 4]);
        assert_eq!(d.drawing.layers[0], before.drawing.layers[0]);
    }
}
