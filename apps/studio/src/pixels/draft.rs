use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    pub drawing: Drawing,
    pub active: usize,
    pub frame: usize,
    pub selection: Option<Bounds>,
    pub separate: bool,
}

impl Draft {
    pub fn new(drawing: Drawing) -> Self {
        let active = drawing
            .layers
            .iter()
            .rposition(|(_, visible, _, _)| *visible)
            .unwrap_or(0);
        Self {
            drawing,
            active,
            frame: 0,
            selection: None,
            separate: false,
        }
    }

    pub fn clip(&self) -> &Clip {
        &self.drawing.layers[self.active].3
    }

    pub fn clip_mut(&mut self) -> &mut Clip {
        &mut self.drawing.layers[self.active].3
    }

    pub fn cost(&self) -> usize {
        self.drawing
            .layers
            .iter()
            .map(|(name, _, _, clip)| {
                clip.pixel_count() + clip.frames.len() * 4 + name.len().div_ceil(16)
            })
            .sum()
    }

    pub fn selected(&self) -> bool {
        if !self.drawing.layers[self.active].1 {
            return false;
        }
        let clip = self.clip();
        self.selection.is_some_and(|b| {
            clip.frames[self.frame]
                .pixels
                .keys()
                .any(|p| canvas::inside(b, [p % clip.width, p / clip.width]))
        })
    }

    pub fn select(&mut self, index: usize) {
        self.active = index;
        self.selection = None;
    }

    pub fn add_layer(&mut self, copy: bool) -> bool {
        if self.drawing.layers.len() >= MAX_LAYERS {
            return false;
        }
        let layer = if copy {
            if self.drawing.pixel_count() + self.clip().pixel_count() > MAX_PIXELS {
                return false;
            }
            self.drawing.layers[self.active].clone()
        } else {
            let old = self.clip();
            let frames = old
                .frames
                .iter()
                .map(|f| Frame {
                    ms: f.ms,
                    ..Default::default()
                })
                .collect();
            (
                String::new(),
                true,
                255,
                Clip {
                    width: old.width,
                    height: old.height,
                    frames,
                },
            )
        };
        self.drawing.layers.insert(self.active + 1, layer);
        self.select(self.active + 1);
        true
    }

    pub fn split(&mut self) -> bool {
        let Some(area) = self.selection else {
            return false;
        };
        if self.drawing.layers.len() >= MAX_LAYERS {
            return false;
        }
        let frame = self.frame;
        let (_, visible, opacity, clip) = &mut self.drawing.layers[self.active];
        let Some(split) = clip.split(frame, area) else {
            return false;
        };
        let next = (String::new(), *visible, *opacity, split);
        self.drawing.layers.insert(self.active + 1, next);
        self.select(self.active + 1);
        true
    }

    pub fn place(&self, layer: &mut Layer, wall: (u32, u32)) {
        let (w, h) = (self.clip().width, self.clip().height);
        let scale = (wall.0 as f64 / w as f64)
            .min(wall.1 as f64 / h as f64)
            .min(1.0);
        let fitted = |n| ((f64::from(n) * scale).round() as u32).max(1);
        let (w, h) = (fitted(w), fitted(h));
        layer.origin = [((wall.0 - w) / 2) as i32, ((wall.1 - h) / 2) as i32];
        layer.size = Some((w, h));
    }

    pub fn apply(
        &self,
        scene: &mut Scene,
        index: Option<usize>,
        original: &Layer,
        wall: (u32, u32),
    ) -> Option<usize> {
        let i = index.unwrap_or(scene.layers.len());
        if index.is_some() && (scene.layers.get(i) != Some(original) || original.locked) {
            return None;
        }
        let replace = usize::from(index.is_some());
        let separate = self.separate && self.drawing.layers.len() > 1;
        let count = if separate {
            self.drawing.layers.len()
        } else {
            1
        };
        if scene.layers.len() + count - replace > Scene::MAX_LAYERS {
            return None;
        }
        let mut placement = original.clone();
        if index.is_none() || (original.size.is_none() && original.fills_stage(wall)) {
            self.place(&mut placement, wall);
        }
        let mut layers = vec![];
        for n in 0..count {
            let mut layer = placement.clone();
            let data = if separate {
                let part = &self.drawing.layers[n];
                if n != 0 || !part.0.is_empty() {
                    layer.name.clone_from(&part.0);
                }
                Drawing {
                    layers: vec![part.clone()],
                }
                .encode()
            } else {
                self.drawing.encode()
            };
            layer.settings["clip"] = data.to_string().into();
            layers.push(layer);
        }
        scene.layers.splice(i..i + replace, layers);
        Some(i)
    }

    fn frame_cost(&self) -> usize {
        self.drawing
            .layers
            .iter()
            .map(|layer| layer.3.frames[self.frame].pixels.len())
            .sum()
    }

    pub fn insert(&mut self, duplicate: bool) -> bool {
        if self.clip().frames.len() >= MAX_FRAMES
            || (duplicate && self.drawing.pixel_count() + self.frame_cost() > MAX_PIXELS)
        {
            return false;
        }
        for (_, _, _, clip) in &mut self.drawing.layers {
            let frame = &clip.frames[self.frame];
            let next = if duplicate {
                frame.clone()
            } else {
                Frame {
                    ms: frame.ms,
                    ..Default::default()
                }
            };
            clip.frames.insert(self.frame + 1, next);
        }
        self.frame += 1;
        self.selection = None;
        true
    }

    pub fn remove(&mut self) {
        for (_, _, _, clip) in &mut self.drawing.layers {
            clip.frames.remove(self.frame);
            if clip.frames.is_empty() {
                clip.frames.push(Frame::default());
            }
        }
        self.frame = self.frame.min(self.clip().frames.len() - 1);
        self.selection = None;
    }

    pub fn set_time(&mut self, ms: u32) {
        for (_, _, _, clip) in &mut self.drawing.layers {
            clip.frames[self.frame].ms = ms;
        }
    }

    pub fn copy_next(&mut self) -> bool {
        let Some(area) = self.selection else {
            return false;
        };
        let frame = self.frame;
        let append = frame + 1 == self.clip().frames.len();
        let mut total = self.drawing.pixel_count() - self.clip().pixel_count();
        if append {
            total += self.frame_cost() - self.clip().frames[frame].pixels.len();
        }
        let mut clip = self.clip().clone();
        if !clip.copy_next(frame, area) || total + clip.pixel_count() > MAX_PIXELS {
            return false;
        }
        if append {
            for (i, layer) in self.drawing.layers.iter_mut().enumerate() {
                if i != self.active {
                    layer.3.frames.push(layer.3.frames[frame].clone());
                }
            }
        }
        *self.clip_mut() = clip;
        self.frame += 1;
        true
    }

    pub fn translate(&mut self, x: i32, y: i32, tween: usize) -> bool {
        let Some(area) = self.selection else {
            return false;
        };
        let frame = self.frame;
        if tween == 0 {
            self.selection = Some(self.clip_mut().move_selection(frame, area, x, y));
            return true;
        }
        let steps = tween.min(MAX_TWEEN) + 1;
        if self.clip().frames.len() + steps > MAX_FRAMES
            || self.drawing.pixel_count() + steps * self.frame_cost() > MAX_PIXELS
            || !self.selected()
        {
            return false;
        }
        self.selection = Some(self.clip_mut().tween(frame, area, x, y, tween));
        for (i, layer) in self.drawing.layers.iter_mut().enumerate() {
            if i != self.active {
                let copies = std::iter::repeat_n(layer.3.frames[frame].clone(), steps);
                layer.3.frames.splice(frame + 1..frame + 1, copies);
            }
        }
        self.frame += steps;
        true
    }
}
