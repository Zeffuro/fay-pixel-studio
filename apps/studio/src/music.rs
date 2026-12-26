use crate::Editor;
use eframe::egui;
use pixel_core::{Layer, Registry, Scene};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const FORMAT: &str = "{music.track}";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Source {
    #[default]
    Off,
    Windows,
    File(String),
}

#[derive(Default, Debug, PartialEq)]
struct Track {
    title: String,
    artist: String,
    album: String,
}

fn clean(value: &str) -> String {
    value
        .split_whitespace()
        .take(120)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(256)
        .collect()
}

impl Track {
    fn label(&self) -> String {
        if self.artist.is_empty() || self.title.is_empty() {
            self.title.clone()
        } else {
            format!("{} – {}", self.artist, self.title)
        }
    }

    fn from_file(path: &str) -> Option<Self> {
        let text = pixel_sources::read_text_file(path).ok()?;
        let mut lines = text.lines().map(clean);
        let title = lines.next()?;
        (!title.is_empty()).then(|| Self {
            title,
            artist: lines.next().unwrap_or_default(),
            album: lines.next().unwrap_or_default(),
        })
    }

    #[cfg(windows)]
    fn windows() -> Option<Self> {
        use windows::Media::Control::{
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
        };
        let manager = Manager::RequestAsync().ok()?.get().ok()?;
        let session = manager.GetCurrentSession().ok()?;
        if session.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? != Status::Playing {
            return None;
        }
        let info = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
        let title = clean(&info.Title().ok()?.to_string_lossy());
        (!title.is_empty()).then(|| Self {
            title,
            artist: info
                .Artist()
                .map(|s| clean(&s.to_string_lossy()))
                .unwrap_or_default(),
            album: info
                .AlbumTitle()
                .map(|s| clean(&s.to_string_lossy()))
                .unwrap_or_default(),
        })
    }
}

impl Source {
    fn current(&self) -> Option<Track> {
        match self {
            Self::File(path) => Track::from_file(path),
            #[cfg(windows)]
            Self::Windows => Track::windows(),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Music {
    data: Arc<Mutex<Track>>,
    source: Source,
    job: Option<JoinHandle<Option<Track>>>,
    last: Option<Instant>,
}

impl Music {
    pub fn new(registry: &mut Registry) -> anyhow::Result<Self> {
        let state = Self::default();
        let data = state.data.clone();
        registry.variables.register(
            "music",
            [
                ("track", "music-title"),
                ("title", "music-song"),
                ("artist", "music-artist"),
                ("album", "music-album"),
            ],
            move || {
                let t = data.lock().unwrap();
                Some([
                    t.label(),
                    t.title.clone(),
                    t.artist.clone(),
                    t.album.clone(),
                ])
            },
        )?;
        Ok(state)
    }

    pub(crate) fn available(&self) -> bool {
        !self.data.lock().unwrap().title.is_empty()
    }

    fn switch(&mut self, source: &Source) {
        if self.source != *source {
            self.source = source.clone();
            self.job = None;
            self.last = None;
            *self.data.lock().unwrap() = Track::default();
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if self.source == Source::Off {
            return;
        }
        if self.job.as_ref().is_some_and(JoinHandle::is_finished) {
            let track = self.job.take().unwrap().join().ok().flatten();
            *self.data.lock().unwrap() = track.unwrap_or_default();
        }
        if self.job.is_none()
            && self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            let source = self.source.clone();
            self.last = Some(Instant::now());
            self.job = thread::Builder::new()
                .name("Now playing".into())
                .spawn(move || source.current())
                .ok();
        }
        if self
            .last
            .is_some_and(|t| t.elapsed() > Duration::from_secs(5))
        {
            *self.data.lock().unwrap() = Track::default();
        }
        ctx.request_repaint_after(Duration::from_millis(if self.job.is_some() {
            250
        } else {
            1000
        }));
    }
}

fn configure(layer: &mut Layer) {
    layer.settings["input"] = "template".into();
    layer.settings["text"] = FORMAT.into();
    layer.settings["scroll"] = true.into();
    layer.settings["repeat"] = true.into();
}

pub fn is_widget(layer: &Layer) -> bool {
    layer.kind == "text"
        && layer.settings["input"] == "template"
        && layer.settings["text"] == FORMAT
}

impl Editor {
    pub(super) fn poll_music(&mut self, ctx: &egui::Context) {
        if self.profiles.owns_lock() {
            self.music.switch(&self.settings.defaults.music);
            self.music.poll(ctx);
        }
    }

    pub(crate) fn music_scene(&self) -> Option<Scene> {
        let mut layer =
            self.source_layer("text", self.doc.wall().ok()?.size(), self.lang.locale())?;
        configure(&mut layer);
        layer.opacity = self.settings.defaults.widget_opacity("music");
        Some(Scene {
            name: self.lang.t("music-title"),
            layers: vec![layer],
        })
    }

    pub(crate) fn music_controls(&mut self, ui: &mut egui::Ui) {
        let t = |key| self.lang.t(key);
        if !self.profiles.owns_lock() {
            ui.weak(t("profile-error"));
            return;
        }
        ui.weak(t("music-hint"));
        let source = &mut self.settings.defaults.music;
        let old = source.clone();
        ui.horizontal_wrapped(|ui| {
            crate::theme::tab_value(ui, source, Source::Off, t("settings-off"));
            #[cfg(windows)]
            crate::theme::tab_value(ui, source, Source::Windows, "Windows");
            if ui
                .button(t("inspector-browse"))
                .on_hover_text("UTF-8 · .txt")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("UTF-8", &["txt"])
                    .pick_file()
                && let Some(raw) = path.to_str()
            {
                *source = Source::File(raw.into());
            }
        });
        if let Source::File(path) = source {
            ui.weak(
                std::path::Path::new(path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy(),
            );
        }
        if *source != old {
            self.music.switch(source);
            self.settings.mark_dirty();
        }
        if self.music.available() {
            ui.strong(self.music.data.lock().unwrap().label());
        } else if self.music.source != Source::Off {
            ui.weak(t("music-empty"));
        }
    }
}

#[test]
fn track_ticker_keeps_running_with_single_pass_text_defaults() {
    let mut layer = Layer::new(
        "text",
        serde_json::json!({"repeat": false, "scroll": false}),
    );
    configure(&mut layer);
    assert!(is_widget(&layer));
    assert_eq!(layer.settings["repeat"], true);
    assert_eq!(layer.settings["scroll"], true);
}

#[test]
fn text_feed_updates_a_prepared_template_and_off_clears_all_fields() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("song.txt");
    std::fs::write(&path, "\u{feff}Song\r\nAn  artist\r\nAlbum")?;
    let mut reg = crate::test_ui::registry();
    let mut state = Music::new(&mut reg)?;
    state.switch(&Source::File(path.to_string_lossy().into()));
    let template = reg
        .variables
        .compile("{music.track}|{music.title}|{music.artist}|{music.album}");
    *state.data.lock().unwrap() = state.source.current().unwrap();
    assert_eq!(
        template.render(100),
        "An artist – Song|Song|An artist|Album"
    );
    std::fs::write(&path, "Next")?;
    *state.data.lock().unwrap() = state.source.current().unwrap();
    assert_eq!(template.render(100), "Next|Next||");
    state.switch(&Source::Off);
    assert_eq!(template.render(100), "|||");
    std::fs::write(&path, [0xff])?;
    assert!(Track::from_file(path.to_str().unwrap()).is_none());
    Ok(())
}
