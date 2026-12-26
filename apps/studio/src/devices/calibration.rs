use crate::{Editor, preview::led::Leds};
use eframe::egui::{self, Ui};
use pixel_core::{Layer, Scene};
use pixel_show::playback::{Interrupt, Snapshot};
use pixel_sources::art::{Clip, MAX_SIDE};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Guide {
    step: usize,
    leds: Leds,
    submitted: Option<Instant>,
}

const STEPS: [&str; 3] = ["calibrate-colors", "calibrate-gray", "calibrate-gap"];
const BANDS: [[u8; 3]; 3] = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
const GRAYS: [u8; 8] = [0, 8, 16, 32, 64, 128, 192, 255];

fn pattern((w, h): (u32, u32), step: usize) -> Vec<[u8; 3]> {
    (0..w * h)
        .map(|i| {
            let (x, y) = (i % w, i / w);
            match step {
                0 => BANDS[(x * 3 / w) as usize],
                1 => [GRAYS[(x * 8 / w) as usize]; 3],
                _ if x % 3 == 1 && y % 3 == 1 => BANDS[((x + y) / 3 % 3) as usize],
                _ => [0; 3],
            }
        })
        .collect()
}

fn event(name: String, (w, h): (u32, u32), pixels: &[[u8; 3]]) -> Interrupt {
    let mut clip = Clip::blank(w, h);
    clip.frames[0].pixels = pixels
        .iter()
        .enumerate()
        .map(|(i, &[r, g, b])| (i as u32, [r, g, b, 255]))
        .collect();
    Interrupt {
        scene: Scene {
            name,
            layers: vec![Layer::new(
                "pixel-art",
                serde_json::json!({"clip": clip.encode(), "repeat": true}),
            )],
        },
        duration_ms: 10_000,
        slot: None,
    }
}

fn ready(s: &Snapshot) -> bool {
    s.playing
        && !s.paused
        && !s.blanked
        && !s.suspension_requested
        && !s.uploading
        && !s.output_failed
        && s.event.is_none()
        && s.queued_alerts == 0
        && !s.scheduled
        && s.schedule_pending == 0
        && s.pending_frame.is_none()
}

impl Editor {
    pub(super) fn calibration_ui(&mut self, ui: &mut Ui) {
        let title = self.lang.t("calibrate-title");
        let Some(mut guide) = self.devices.calibration.take() else {
            if ui.button(title).clicked() {
                let mut guide = Guide::default();
                guide.leds.spacing = self.preview.leds.spacing;
                guide.leds.spacing.enabled = true;
                self.devices.calibration = Some(guide);
            }
            return;
        };
        let t = |key| self.lang.t(key);
        let busy = self.busy();
        let s = &self.snapshot;
        let size = if s.playing {
            Some(s.size)
        } else {
            self.doc.wall().ok().map(|w| w.size())
        };
        let mut close = false;
        ui.group(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&title);
                for i in 0..STEPS.len() {
                    crate::theme::tab_value(ui, &mut guide.step, i, (i + 1).to_string());
                }
            });
            ui.label(t(STEPS[guide.step]));
            if let Some((w, h)) = size.filter(|&(w, h)| {
                (3..=MAX_SIDE).contains(&w) && (2..=MAX_SIDE).contains(&h) && w * h <= 16384
            }) {
                let pixels = pattern((w, h), guide.step);
                let dims = egui::vec2(w as f32, h as f32);
                let scale = ((ui.available_width() - 12.).max(1.) / dims.x).min(130. / dims.y);
                let (area, _) = ui.allocate_exact_size(
                    dims * scale + egui::Vec2::splat(12.),
                    egui::Sense::hover(),
                );
                let painter = ui.painter_at(area);
                painter.rect_filled(area, 4., crate::INK);
                guide
                    .leds
                    .draw(&painter, area.shrink(6.), w as usize, &pixels);
                let available = ready(s)
                    && self.devices.live
                    && !busy
                    && guide
                        .submitted
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
                if ui
                    .add_enabled(available, egui::Button::new(t("calibrate-show")))
                    .clicked()
                {
                    if self.player.interrupts().enqueue(
                        s.playback_id,
                        vec![event(title, (w, h), &pixels)],
                        1,
                        Duration::from_secs(2),
                    ) {
                        guide.submitted = Some(Instant::now());
                    } else {
                        self.message = t("quick-busy");
                    }
                }
                if !available {
                    ui.weak(t("calibrate-live"));
                }
                let spacing = &mut guide.leds.spacing;
                match guide.step {
                    0 => {
                        ui.checkbox(&mut spacing.vivid, t("settings-vivid"));
                    }
                    1 => {
                        ui.checkbox(&mut spacing.dark_off, t("dark-off"));
                        ui.add(
                            egui::Slider::new(&mut spacing.light, 50..=250)
                                .suffix("%")
                                .text(t("preview-light")),
                        );
                    }
                    _ => {
                        ui.add(
                            egui::Slider::new(&mut spacing.gap, 10..=75)
                                .suffix("%")
                                .text(t("settings-gap")),
                        );
                        ui.add(
                            egui::Slider::new(&mut spacing.bloom, 0..=100)
                                .suffix("%")
                                .text(t("settings-bloom")),
                        );
                    }
                }
            } else {
                ui.weak(t("preflight-wall"));
            }
            ui.horizontal_wrapped(|ui| {
                if guide.step + 1 < STEPS.len() {
                    if ui.button(t("next")).clicked() {
                        guide.step += 1;
                    }
                } else if ui.button(t("art-apply")).clicked() {
                    self.preview.leds.spacing = guide.leds.spacing;
                    self.settings.mark_dirty();
                    close = true;
                }
                close |= ui.button(t("cancel")).clicked();
            });
        });
        if !close {
            self.devices.calibration = Some(guide);
        }
    }
}

#[test]
fn temporary_patterns_match_preview_and_yield_to_other_output() {
    let registry = crate::test_ui::registry();
    for size in [(64, 16), (32, 32)] {
        for step in 0..STEPS.len() {
            let pixels = pattern(size, step);
            assert!(pixels.contains(&[255, 0, 0]) || pixels.contains(&[255; 3]));
            let test = event("Test".into(), size, &pixels);
            assert_eq!(test.slot, None);
            let mut canvas = pixel_core::Canvas::default();
            test.scene
                .prepare(&registry, size)
                .unwrap()
                .render(9000, &mut canvas);
            assert_eq!(canvas.rgb, pixels);
        }
    }
    let mut s = Snapshot {
        playing: true,
        ..Default::default()
    };
    assert!(ready(&s));
    s.schedule_pending = 1;
    assert!(!ready(&s));
    s.schedule_pending = 0;
    s.queued_alerts = 1;
    assert!(!ready(&s));
}
