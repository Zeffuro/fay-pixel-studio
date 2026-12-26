use super::{Layer, PreparedScene, Scene, Source};

impl Scene {
    pub const MAX_DEPTH: usize = 8;

    pub fn visible_kinds(&self) -> impl Iterator<Item = &str> {
        let mut kinds = Vec::new();
        for layer in self.visible_layers() {
            layer.collect_kinds(&mut kinds);
        }
        kinds.into_iter()
    }
}

impl Layer {
    pub(super) fn collect_kinds<'a>(&'a self, kinds: &mut Vec<&'a str>) {
        if let Some(scene) = &self.component {
            for layer in scene.visible_layers() {
                layer.collect_kinds(kinds);
            }
        } else {
            kinds.push(&self.kind);
        }
    }
}

impl Source for PreparedScene {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        self.paint_layers(ms, &mut Vec::new(), |i, src, alpha| {
            let dst = &mut pixels[i];
            // Keep the group in straight alpha until its own transform and opacity are applied.
            let background = u32::from(dst[3]) * (255 - alpha);
            let coverage = alpha * 255 + background;
            for (d, s) in dst[..3].iter_mut().zip(src) {
                *d = ((u32::from(s) * alpha * 255 + u32::from(*d) * background + coverage / 2)
                    / coverage) as u8;
            }
            dst[3] = ((coverage + 127) / 255) as u8;
        });
    }

    fn duration_ms(&self) -> Option<u64> {
        self.suggested_duration_ms()
    }

    fn begin_cue(&mut self) -> Option<u64> {
        self.begin_cue()
    }

    fn loop_duration_ms(&self) -> Option<u64> {
        self.loop_duration_ms()
    }

    fn holds_last_frame(&self) -> bool {
        self.holds_last_frame()
    }

    fn animated(&self) -> bool {
        self.animated()
    }

    fn requires_live_input(&self) -> bool {
        self.requires_live_input()
    }

    fn retained_bytes(&self) -> usize {
        self.retained_source_bytes()
    }
}
