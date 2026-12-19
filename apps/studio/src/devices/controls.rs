use crate::i18n::I18n;
use anyhow::{Result, ensure};
use eframe::egui::{self, Color32, Rect, Sense, Ui};
use pixel_bk_light::ble::{Display, Transfer};
use pixel_outputs::{Output, Panel, WireFrame};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

pub(super) struct RgbStream {
    display: Display,
    transient: bool,
}

impl RgbStream {
    pub fn new(display: Display) -> Self {
        Self {
            display,
            transient: false,
        }
    }
}

impl Output for RgbStream {
    fn send(&mut self, frame: &WireFrame) -> Result<(), String> {
        // Raw frames expire. Use an acknowledged PNG for black, including shutdown.
        self.transient = frame.pixels.iter().any(|rgb| *rgb != [0; 3]);
        if self.transient {
            self.display.send_rgb(frame).map_err(|e| format!("{e:#}"))
        } else {
            self.display.send(frame)
        }
    }
    fn refresh_interval(&self) -> Option<Duration> {
        self.transient.then_some(Duration::from_millis(650))
    }
}

enum Action {
    Brightness(u8),
    Power(bool),
    Draw(Vec<[u8; 3]>),
}

pub(super) struct Controls {
    worker: Option<JoinHandle<Result<()>>>,
    cancel: Arc<AtomicBool>,
    brightness: u8,
    ink: [u8; 3],
    pixels: Vec<[u8; 3]>,
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            worker: None,
            cancel: Arc::default(),
            brightness: 50,
            ink: [55, 201, 155],
            pixels: vec![[0; 3]; 1024],
        }
    }
}

impl Controls {
    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }
    pub fn finished(&self) -> bool {
        self.worker.as_ref().is_some_and(JoinHandle::is_finished)
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release)
    }
    pub fn join(&mut self) -> Option<Result<()>> {
        self.worker.take()?.join().ok()
    }

    pub fn show(&mut self, ui: &mut Ui, lang: &I18n, panel: &Panel, transfer: Transfer) {
        let t = |key| lang.t(key);
        let mut action = None;
        ui.collapsing(t("device-controls"), |ui| {
            ui.strong(panel.address.trim());
            ui.weak(t("device-physical"));
            ui.horizontal_wrapped(|ui| {
                if ui.button(t("device-on")).clicked() {
                    action = Some(Action::Power(true));
                }
                if ui.button(t("device-off")).clicked() {
                    action = Some(Action::Power(false));
                }
            });
            ui.add(egui::Slider::new(&mut self.brightness, 0..=100).suffix("%"));
            if ui.button(t("device-light")).clicked() {
                action = Some(Action::Brightness(self.brightness));
            }
            ui.collapsing(t("device-draw"), |ui| {
                ui.weak(t("device-draw-hint"));
                ui.horizontal_wrapped(|ui| {
                    ui.color_edit_button_srgb(&mut self.ink);
                    if ui.button(t("device-clear-pad")).clicked() {
                        self.pixels.fill([0; 3])
                    }
                });
                let step = (ui.available_width() / 64.).max(1.);
                let (area, response) =
                    ui.allocate_exact_size(egui::vec2(64., 16.) * step, Sense::click_and_drag());
                if (response.clicked() || response.dragged() || response.secondary_clicked())
                    && let Some(pos) = response
                        .interact_pointer_pos()
                        .filter(|pos| area.contains(*pos))
                {
                    let p = (pos - area.min) / step;
                    let index = (p.x as usize).min(63) + (p.y as usize).min(15) * 64;
                    self.pixels[index] = if response.secondary_clicked()
                        || response.dragged_by(egui::PointerButton::Secondary)
                    {
                        [0; 3]
                    } else {
                        self.ink
                    };
                }
                ui.painter().rect_filled(area, 0., Color32::BLACK);
                for (i, &[r, g, b]) in self.pixels.iter().enumerate() {
                    let pos = area.min + egui::vec2((i % 64) as f32, (i / 64) as f32) * step;
                    let color = if [r, g, b] == [0; 3] {
                        Color32::from_gray(29)
                    } else {
                        Color32::from_rgb(r, g, b)
                    };
                    ui.painter().rect_filled(
                        Rect::from_min_size(pos, egui::Vec2::splat(step * 0.88)),
                        0.,
                        color,
                    );
                }
                let count = self.pixels.iter().filter(|p| **p != [0; 3]).count();
                if ui
                    .add_enabled(
                        count > 0,
                        egui::Button::new(format!("{} ({count})", t("device-send-drawing"))),
                    )
                    .clicked()
                {
                    action = Some(Action::Draw(self.pixels.clone()));
                }
            });
        });
        if let Some(action) = action {
            let address = panel.address.trim().to_owned();
            self.cancel = Arc::default();
            let cancel = self.cancel.clone();
            self.worker = Some(thread::spawn(move || {
                let mut display = Display::connect_with(&address, transfer, &cancel)?;
                ensure!(display.info().family == 0x83, "Expected a 64×16 BK-Light");
                ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
                match action {
                    Action::Power(on) => display.set_power(on),
                    Action::Brightness(value) => display.set_brightness(value),
                    Action::Draw(pixels) => {
                        for (index, rgb) in pixels
                            .into_iter()
                            .enumerate()
                            .filter(|(_, rgb)| *rgb != [0; 3])
                        {
                            ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
                            display.draw_pixel((index % 64) as u8, (index / 64) as u8, rgb)?;
                            thread::sleep(Duration::from_millis(70));
                        }
                        Ok(())
                    }
                }
            }));
        }
    }
}
