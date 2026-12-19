use super::{Clip, Imports, MAX_BYTES, Request, Target, is_video};
use crate::I18n;
use anyhow::{Result, ensure};
use eframe::egui::{self, Ui};
use image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Prompt {
    pub request: Request,
    pub options: Options,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Fit {
    Contain,
    Cover,
    Stretch,
}

pub(super) struct Options {
    pub size: (u32, u32),
    pub start: f64,
    pub duration: f64,
    pub fps: u32,
    pub fit: Fit,
    pub nearest: bool,
    pub dither: bool,
    pub repeat: bool,
    pub match_cue: bool,
}

fn capacity((w, h): (u32, u32)) -> u64 {
    (MAX_BYTES / (u64::from(w) * u64::from(h) * 4)).min(1200)
}

impl Options {
    pub fn new(size: (u32, u32)) -> Self {
        let duration = capacity(size).min(30);
        Self {
            size,
            start: 0.,
            duration: duration as f64,
            fps: (capacity(size) / duration).min(20) as u32,
            fit: Fit::Contain,
            nearest: false,
            dither: true,
            repeat: true,
            match_cue: true,
        }
    }

    pub fn start_ms(&self) -> u64 {
        (self.start * 1000.).round() as u64
    }

    pub fn duration_ms(&self) -> u64 {
        (self.duration * 1000.).round() as u64
    }

    pub fn frames(&self) -> u64 {
        // Leave at least 40 ms for the last displayed GIF frame.
        let last = (self.duration_ms() / 10).saturating_sub(4);
        (last * u64::from(self.fps) / 100) + 1
    }

    pub fn final_delay(&self) -> u64 {
        let rate = u64::from(self.fps);
        let timestamp = ((self.frames() - 1) * 100 + rate / 2) / rate;
        self.duration_ms() / 10 - timestamp
    }

    pub fn validate(&self) -> Result<()> {
        pixel_core::validate_size(self.size)?;
        ensure!((0.0..=86400.).contains(&self.start), "Invalid video start");
        ensure!(
            (0.1..=120.).contains(&self.duration),
            "Invalid video duration"
        );
        ensure!((1..=25).contains(&self.fps), "Invalid frame rate");
        ensure!(
            self.frames() <= capacity(self.size),
            "Video exceeds the frame budget"
        );
        Ok(())
    }

    pub fn filter(&self) -> String {
        let (w, h) = self.size;
        let flags = if self.nearest { "neighbor" } else { "lanczos" };
        let dither = if self.dither { "bayer" } else { "none" };
        let scale = match self.fit {
            Fit::Contain => format!(
                "scale=w='max(1,round(min({w},{h}*dar)))':h='max(1,round(min({h},{w}/dar)))':flags={flags},\
                 format=rgb24,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"
            ),
            // Crop first to avoid allocating a huge intermediate for extreme aspect ratios.
            Fit::Cover => format!(
                "crop=w='max(1,round(iw*min(1,{w}/{h}/dar)))':h='max(1,round(ih*min(1,dar*{h}/{w})))':exact=1,\
                 scale={w}:{h}:flags={flags},format=rgb24"
            ),
            Fit::Stretch => format!("scale={w}:{h}:flags={flags},format=rgb24"),
        };
        format!(
            "setpts=PTS-STARTPTS,fps={}:eof_action=pass,{scale},setsar=1,split[a][b];\
             [a]palettegen=stats_mode=single[p];[b][p]paletteuse=new=1:dither={dither}",
            self.fps
        )
    }

    pub fn inspect(&self, bytes: &[u8], cancel: &AtomicBool) -> Result<u64> {
        let decoder = GifDecoder::new(Cursor::new(bytes))?;
        ensure!(
            decoder.dimensions() == self.size,
            "Unexpected video dimensions"
        );
        let mut duration = 0;
        for (index, frame) in decoder.into_frames().enumerate() {
            ensure!(!cancel.load(Ordering::Relaxed), "Import cancelled");
            ensure!((index as u64) < self.frames(), "Too many video frames");
            let (num, den) = frame?.delay().numer_denom_ms();
            ensure!(num >= den * 40, "Invalid video frame delay");
            duration += u64::from(num / den);
        }
        ensure!(duration > 0, "No video at the chosen start time");
        Ok(duration)
    }

    pub fn clip(&self, stage: (u32, u32), duration: u64) -> Clip {
        Clip {
            size: (self.size != stage).then_some(self.size),
            origin: [
                ((stage.0 - self.size.0) / 2) as i32,
                ((stage.1 - self.size.1) / 2) as i32,
            ],
            repeat: self.repeat,
            cue_ms: self.match_cue.then_some(duration.max(100)),
        }
    }
}

impl Imports {
    pub fn options_ui(&mut self, ui: &mut Ui, lang: &I18n) -> Result<bool> {
        let Some(prompt) = &mut self.pending else {
            return Ok(false);
        };
        let mut import = false;
        let mut cancel = false;
        let modal = egui::Modal::new("video-options".into()).show(ui.ctx(), |ui| {
            ui.set_width(410.);
            ui.heading(lang.t("video-title"));
            egui::ScrollArea::vertical().max_height(72.).show(ui, |ui| {
                for path in prompt.request.paths.iter().filter(|path| is_video(path)) {
                    ui.add(
                        egui::Label::new(path.file_name().unwrap_or_default().to_string_lossy())
                            .truncate(),
                    )
                    .on_hover_text(path.display().to_string());
                }
            });
            ui.weak(lang.t("video-hint"));
            ui.separator();
            prompt.controls(ui, lang);
            ui.separator();
            let valid = prompt.options.validate().is_ok();
            if !valid {
                ui.colored_label(ui.visuals().warn_fg_color, lang.t("video-budget"));
            }
            ui.horizontal(|ui| {
                import = ui
                    .add_enabled(valid, egui::Button::new(lang.t("import")))
                    .clicked();
                cancel = ui.button(lang.t("cancel")).clicked();
            });
        });
        if import {
            self.confirm()?;
        } else if cancel || modal.should_close() {
            self.cancel();
        }
        Ok(true)
    }

    pub(super) fn confirm(&mut self) -> Result<()> {
        let Prompt { request, options } = self.pending.take().unwrap();
        options.validate()?;
        self.launch(request, Some(options))
    }
}

impl Prompt {
    fn controls(&mut self, ui: &mut Ui, lang: &I18n) {
        let options = &mut self.options;
        let (w, h) = self.request.size;
        let replace = matches!(self.request.target, Target::Replace(..));
        let intro = matches!(self.request.target, Target::Intro(_) | Target::GoalIntro(_));
        let max_duration = if intro { 10.8 } else { 120. };
        egui::Grid::new("video-settings").show(ui, |ui| {
            for (key, value, range) in [
                ("video-start", &mut options.start, 0.0..=86400.),
                ("video-duration", &mut options.duration, 0.1..=max_duration),
            ] {
                ui.label(lang.t(key));
                ui.add(
                    egui::DragValue::new(value)
                        .speed(0.05)
                        .range(range)
                        .fixed_decimals(2)
                        .suffix(" s"),
                );
                ui.end_row();
            }
            ui.label(lang.t("video-fps"));
            ui.add(
                egui::DragValue::new(&mut options.fps)
                    .range(1..=25)
                    .suffix(" fps"),
            );
            ui.end_row();
            ui.label(lang.t("video-size"));
            ui.horizontal(|ui| {
                if replace {
                    ui.label(format!("{w} × {h} px"));
                } else {
                    ui.add(egui::DragValue::new(&mut options.size.0).range(1..=w));
                    ui.label("×");
                    ui.add(
                        egui::DragValue::new(&mut options.size.1)
                            .range(1..=h)
                            .suffix(" px"),
                    );
                    if ui.small_button(format!("{w} × {h}")).clicked() {
                        options.size = (w, h);
                    }
                }
            });
            ui.end_row();
            ui.label(lang.t("video-fit"));
            ui.horizontal(|ui| {
                for (value, label) in [
                    (Fit::Contain, "sources-fit"),
                    (Fit::Cover, "sources-cover"),
                    (Fit::Stretch, "sources-stretch"),
                ] {
                    ui.selectable_value(&mut options.fit, value, lang.t(label));
                }
            });
            ui.end_row();
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut options.nearest, lang.t("video-nearest"));
            ui.checkbox(&mut options.dither, lang.t("video-dither"));
        });
        if !replace {
            ui.checkbox(&mut options.repeat, lang.t("repeat"));
        }
        if matches!(self.request.target, Target::Playlist(_) | Target::Library) {
            ui.checkbox(&mut options.match_cue, lang.t("video-cue"));
        }
        if intro {
            ui.weak(lang.t("stream-intro-length"));
        } else if options.duration > 10. {
            ui.weak(lang.t("video-long"));
        }
    }
}
