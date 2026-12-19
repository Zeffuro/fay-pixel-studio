use super::{Audio, ID, Input, Options};
use crate::I18n;
use eframe::egui::{self, Ui};
use pixel_show::playback::Snapshot;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Follow {
    manual: bool,
    muted: bool,
    failed: bool,
}

impl Options {
    pub(super) fn follows(&self) -> bool {
        self.input.playback()
            && self
                .follow
                .unwrap_or(matches!(self.input, Input::Output(..)))
    }
}

fn on_air(s: &Snapshot) -> bool {
    s.playing && !s.paused && s.source_kinds.iter().any(|id| id == ID)
}

impl Follow {
    fn wanted(&mut self, cue: bool, enabled: bool) -> bool {
        if !cue {
            self.muted = false;
            self.failed = false;
        }
        self.manual || (cue && enabled && !self.muted && !self.failed)
    }
}

impl Audio {
    pub fn poll(&mut self, ctx: &egui::Context, snapshot: &Snapshot) {
        let scanned = self.capture.scanning();
        let finished = self.capture.busy() && !self.capture.stopping();
        self.capture.poll();
        if scanned
            && !self.capture.scanning()
            && let Some(device) = self
                .capture
                .inputs
                .iter()
                .find(|d| d.matches(&self.options.input))
        {
            self.options.input = device.clone();
        }
        if finished && !self.capture.busy() && self.capture.error.is_some() {
            self.follow.manual = false;
            self.follow.failed = true;
        }
        if !self.open {
            self.follow.manual = false;
        }
        let wanted = self.follow.wanted(on_air(snapshot), self.options.follows());
        if !wanted {
            self.capture.stop();
        } else if !self.capture.busy() && !self.capture.scanning() {
            self.begin();
        }
        if self.capture.busy()
            || self.capture.scanning()
            || (snapshot.playing && self.options.follows())
        {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn begin(&mut self) {
        let opts = &self.options;
        self.capture
            .feed
            .set_response(opts.gain, opts.smoothing, opts.auto);
        self.capture.start(opts.input.clone());
        if !self.capture.busy() {
            self.follow.failed = true;
            self.follow.manual = false;
        }
    }

    pub(super) fn listen(&mut self) {
        self.follow = Follow {
            manual: true,
            ..Default::default()
        };
        self.begin();
    }

    pub(super) fn stop(&mut self) {
        self.follow = Follow {
            muted: true,
            ..Default::default()
        };
        self.capture.stop();
    }

    pub(super) fn switch(&mut self, old: &Input) {
        self.capture.error = None;
        self.follow.failed = false;
        self.follow.manual &= old.playback() && self.options.input.playback();
        self.capture.stop();
    }

    pub fn can_show(&self) -> bool {
        (self.options.follows() && !self.follow.muted && !self.follow.failed) || self.listening()
    }

    pub fn preview_note(&self) -> &'static str {
        if self.listening() {
            "audio-waiting"
        } else if self.capture.error.is_some() {
            "audio-error"
        } else if self.can_show() {
            "audio-on-cue"
        } else {
            "audio-manual"
        }
    }

    pub(super) fn follow_toggle(&mut self, ui: &mut Ui, lang: &I18n) {
        if self.options.input.playback() {
            let mut follow = self.options.follows();
            if ui
                .checkbox(&mut follow, lang.t("audio-follow"))
                .on_hover_text(lang.t("audio-follow-hint"))
                .changed()
            {
                self.options.follow = Some(follow);
                self.follow.muted = false;
                self.follow.failed = false;
            }
        } else {
            ui.weak(lang.t("audio-manual"));
        }
    }

    pub fn listening(&self) -> bool {
        self.capture.name().is_some() && !self.capture.stopping()
    }

    pub fn inspector(&mut self, ui: &mut Ui, lang: &I18n) {
        let name = match &self.options.input {
            Input::Playback => lang.t("audio-system"),
            Input::Microphone => lang.t("audio-mic"),
            Input::Named(_, name) | Input::Output(_, name) => name.clone(),
        };
        ui.horizontal(|ui| {
            if ui.button(lang.t("audio-input")).clicked() {
                self.show();
            }
            ui.add(egui::Label::new(&name).truncate())
                .on_hover_text(&name);
        });
        if self.listening() {
            ui.colored_label(crate::theme::accent(ui), lang.t("audio-active"));
        } else if self.capture.error.is_some() {
            ui.colored_label(ui.visuals().warn_fg_color, lang.t("audio-error"));
        } else {
            ui.weak(lang.t(if self.options.follows() {
                "audio-on-cue"
            } else {
                "audio-manual"
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_selected_output_can_follow_automatically() {
        let mut opts = Options::default();
        assert!(!opts.follows());
        opts.input = Input::Output("a".into(), "Media".into());
        assert!(opts.follows());
        opts.follow = Some(false);
        assert!(!opts.follows());
        opts.follow = Some(true);
        for input in [Input::Named("mic".into(), "Mic".into()), Input::Microphone] {
            opts.input = input;
            assert!(!opts.follows());
        }
    }

    #[test]
    fn only_active_eq_cues_request_audio_and_stop_is_respected() {
        let mut f = Follow::default();
        let mut snap = Snapshot {
            playing: true,
            ..Default::default()
        };
        assert!(!on_air(&snap));
        snap.source_kinds = std::sync::Arc::new(vec![ID.into()]);
        assert!(f.wanted(on_air(&snap), true));
        f.muted = true;
        assert!(!f.wanted(on_air(&snap), true));
        snap.paused = true;
        assert!(!f.wanted(on_air(&snap), true));
        snap.paused = false;
        assert!(f.wanted(on_air(&snap), true));
        f.failed = true;
        assert!(!f.wanted(true, true));
        assert!(!f.wanted(false, true));
        assert!(f.wanted(true, true));
        snap.playing = false;
        assert!(!f.wanted(on_air(&snap), true));
        f.manual = true;
        assert!(f.wanted(false, false));
    }
}
