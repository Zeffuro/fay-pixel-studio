use super::*;
use canvas::Cell;

pub(super) const MAX_SIZE: u32 = 64;

pub(super) fn footprint([x, y]: Cell, size: u32, w: u32, h: u32) -> Bounds {
    let before = size / 2;
    let after = size - before;
    [
        x.saturating_sub(before),
        y.saturating_sub(before),
        (x + after).min(w),
        (y + after).min(h),
    ]
}

impl Editor {
    fn ink(&self) -> [u8; 4] {
        let [r, g, b] = self.color;
        [r, g, b, self.opacity]
    }

    pub(super) fn stroke(&mut self, from: Cell, to: Cell, erase: bool) -> bool {
        let mut left = MAX_PIXELS.saturating_sub(self.draft.drawing.pixel_count());
        let index = self.draft.frame;
        let color = self.ink();
        let c = self.draft.clip_mut();
        let pixels = &mut c.frames[index].pixels;
        let steps = from[0].abs_diff(to[0]).max(from[1].abs_diff(to[1]));
        let divisor = steps.max(1);
        let mut complete = true;
        let mut changed = false;
        let mut previous = [0; 4];
        for n in 0..=steps {
            let at =
                |axis: usize| (from[axis] * (divisor - n) + to[axis] * n + divisor / 2) / divisor;
            let area = footprint([at(0), at(1)], self.brush_size, c.width, c.height);
            let [l, t, r, b] = area;
            for y in t..b {
                for x in l..r {
                    if canvas::inside(previous, [x, y]) {
                        continue;
                    }
                    let p = y * c.width + x;
                    if erase || self.opacity == 0 {
                        changed |= pixels.remove(&p).is_some();
                    } else if let Some(rgb) = pixels.get_mut(&p) {
                        changed |= *rgb != color;
                        *rgb = color;
                    } else if left > 0 {
                        pixels.insert(p, color);
                        left -= 1;
                        changed = true;
                    } else {
                        complete = false;
                    }
                }
            }
            previous = area;
        }
        if changed {
            self.previews.invalidate(index);
        }
        complete
    }

    pub(super) fn fill(&mut self, [x, y]: Cell) -> bool {
        let frame = self.draft.frame;
        let clip = self.draft.clip();
        let (w, h) = (clip.width, clip.height);
        let pixels = &clip.frames[frame].pixels;
        let start = y * w + x;
        let target = pixels.get(&start).copied();
        let replacement = (self.opacity > 0).then(|| self.ink());
        if target == replacement {
            return true;
        }
        let left = MAX_PIXELS.saturating_sub(self.draft.drawing.pixel_count());
        let mut visited = vec![false; (w * h) as usize];
        let mut area = vec![start];
        visited[start as usize] = true;
        let mut i = 0;
        while i < area.len() {
            if target.is_none() && area.len() > left {
                return false;
            }
            let p = area[i];
            i += 1;
            let mut visit = |next: u32| {
                if !visited[next as usize] {
                    visited[next as usize] = true;
                    if pixels.get(&next).copied() == target {
                        area.push(next);
                    }
                }
            };
            if p % w > 0 {
                visit(p - 1);
            }
            if p % w + 1 < w {
                visit(p + 1);
            }
            if p >= w {
                visit(p - w);
            }
            if p + w < w * h {
                visit(p + w);
            }
        }
        self.checkpoint();
        let pixels = &mut self.draft.clip_mut().frames[frame].pixels;
        for p in area {
            if let Some(color) = replacement {
                pixels.insert(p, color);
            } else {
                pixels.remove(&p);
            }
        }
        true
    }
}
