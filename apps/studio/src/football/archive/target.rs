use super::{I18n, Library, Ui, egui, replay};
use crate::football::score;
use pixel_core::{Layer, Scene};
use pixel_show::{Project, playback::Interrupt};

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Hold(u64);

impl Default for Hold {
    fn default() -> Self {
        Self(12_000)
    }
}

impl Hold {
    pub fn millis(self) -> u64 {
        self.0.clamp(1_000, 3_600_000)
    }

    pub fn edit(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.label(lang.t("duration"));
        let mut seconds = self.millis() as f64 / 1000.;
        if ui
            .add(
                egui::DragValue::new(&mut seconds)
                    .range(1.0..=3600.0)
                    .speed(0.1)
                    .max_decimals(3)
                    .suffix(" s"),
            )
            .changed()
        {
            self.0 = (seconds * 1000.).round() as u64;
        }
    }

    fn live(self, lang: &I18n) -> Interrupt {
        Interrupt {
            scene: Scene {
                name: lang.t("live-scoreboard"),
                layers: vec![Layer::new(score::ID, serde_json::json!({}))],
            },
            duration_ms: self.millis(),
            slot: None,
        }
    }
}

pub(super) fn picker(ui: &mut Ui, lang: &I18n, doc: &Project, key: &mut String) {
    if !doc.playlists.contains_key(key) {
        key.clone_from(&doc.selected);
    }
    ui.label(lang.t("playlist"));
    egui::ComboBox::from_id_salt("football-playlist")
        .width(156.)
        .truncate()
        .selected_text(key.as_str())
        .show_ui(ui, |ui| {
            for name in doc.playlists.keys() {
                ui.selectable_value(key, name.clone(), name);
            }
        })
        .response
        .on_hover_text(key.as_str());
}

impl Library {
    pub(in crate::football) fn live_board(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        doc: &mut Project,
        enabled: bool,
    ) -> Option<anyhow::Result<String>> {
        let (board, fixture) = ui
            .horizontal_wrapped(|ui| {
                picker(ui, lang, doc, &mut self.playlist);
                self.playback.board.edit(ui, lang);
                let board = ui
                    .add_enabled(enabled, egui::Button::new(lang.t("live-add")))
                    .on_hover_text(lang.t("live-help"))
                    .clicked();
                let fixture = ui
                    .add_enabled(enabled, egui::Button::new(lang.t("fixture-add")))
                    .on_hover_text(lang.t("fixture-help"))
                    .clicked();
                (board, fixture)
            })
            .inner;
        (board || fixture).then(|| {
            let cue = if fixture {
                crate::football::prematch::Upcoming::cue(
                    lang.t("fixture-title"),
                    self.playback.board.millis(),
                )
            } else {
                self.playback.board.live(lang)
            };
            replay::append(doc, &self.playlist, &[cue])?;
            Ok(self.playlist.clone())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Playback,
        replay::{Mode, Options},
    };
    use super::*;
    use pixel_timeline::Target;

    #[test]
    fn narrow_dutch_picker_inserts_a_live_score_only_in_the_visible_target() {
        check_live_button("live-add", score::ID);
    }

    #[test]
    fn narrow_dutch_picker_adds_a_dynamic_fixture_to_the_chosen_playlist() {
        check_live_button("fixture-add", crate::football::prematch::ID);
    }

    fn check_live_button(button: &str, kind: &str) {
        use egui::{Context, Event, PointerButton, Pos2, RawInput, Rect, Shape};
        let ctx = Context::default();
        let lang = I18n::new(crate::i18n::Language::Dutch);
        let key = "Opstellingen en uitslagen van de eerste en tweede helft";
        let mut doc = Project::default();
        doc.playlists.insert(key.to_owned(), Default::default());
        let mut library = Library::default();
        library.playlist = key.to_owned();
        library.playback.board = Hold(8_500);
        let bounds = Rect::from_min_size(Pos2::ZERO, egui::vec2(340., 400.));
        let mut frame = |events, enabled| {
            ctx.run_ui(
                RawInput {
                    events,
                    screen_rect: Some(bounds),
                    ..Default::default()
                },
                |ui| {
                    if let Some(result) = library.live_board(ui, &lang, &mut doc, enabled) {
                        assert!(enabled);
                        assert_eq!(result.unwrap(), key);
                    }
                    assert!(ui.min_rect().width() <= bounds.width() + 1.);
                },
            )
        };
        let output = frame(vec![], false);
        let pos = output
            .shapes
            .iter()
            .find_map(|s| {
                if let Shape::Text(label) = &s.shape
                    && label.galley.text() == lang.t(button)
                {
                    return Some(label.pos + label.galley.size() * 0.5);
                }
                None
            })
            .expect("add button");
        for enabled in [false, true] {
            frame(vec![Event::PointerMoved(pos)], enabled);
            for pressed in [true, false] {
                frame(
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    enabled,
                );
            }
        }
        assert!(doc.playlist().items.is_empty());
        assert_eq!(doc.playlists[key].items.len(), 1);
        assert_eq!(doc.playlists[key].items[0].duration_ms, 8500);
        let Target::Scene(id) = &doc.playlists[key].items[0].target else {
            panic!()
        };
        assert_eq!(doc.scenes[id].layers[0].kind, kind);
    }

    #[test]
    fn archived_score_stays_fixed_while_the_live_scene_tracks_a_goal() {
        use pixel_core::{Canvas, Registry};
        let lang = I18n::new(crate::i18n::Language::English);
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        pixel_football::register(&mut registry).unwrap();
        let feed = score::Scores::default();
        feed.register(&mut registry).unwrap();
        let mut m = pixel_football::archive::Match::default();
        m.game.home = "FEY".into();
        m.game.away = "AZ".into();
        m.game.clock = "42'".into();
        feed.set(Some(&m.game));
        let opts = Options {
            mode: Mode::Board,
            ..Default::default()
        };
        let recorded = opts.build(&m)[0]
            .scene
            .prepare(&registry, (64, 16))
            .unwrap();
        let live = opts
            .board
            .live(&lang)
            .scene
            .prepare(&registry, (64, 16))
            .unwrap();
        let pixels = |scene: &pixel_core::PreparedScene, time| {
            let mut canvas = Canvas::default();
            scene.render(time, &mut canvas);
            canvas.rgb
        };
        let before = pixels(&recorded, 0);
        assert_eq!(before, pixels(&live, 0));
        m.game.home_score = 1;
        feed.set(Some(&m.game));
        assert_eq!(before, pixels(&recorded, 8_000));
        assert_ne!(before, pixels(&live, 8_000));
    }

    #[test]
    fn archived_whistle_survives_playlist_insertion_and_matches_live_output() -> anyhow::Result<()>
    {
        use pixel_core::{Canvas, Registry};
        use serde_json::json;
        let data = pixel_football::archive::parse(
            "all",
            &json!({
                "header": {
                    "id": "123",
                    "competitions": [
                        {
                            "date": "2026-12-16T17:45Z",
                            "status": {
                                "period": 2,
                                "type": {
                                    "name": "STATUS_FULL_TIME",
                                    "state": "post",
                                    "completed": true
                                }
                            },
                            "competitors": [
                                {
                                    "homeAway": "away",
                                    "team": {"id": 20, "displayName": "Away"},
                                    "score": 1
                                },
                                {
                                    "homeAway": "home",
                                    "team": {"id": 10, "displayName": "Home"},
                                    "score": 0
                                }
                            ]
                        }
                    ]
                },
                "commentary": [
                    {
                        "time": {"displayValue": "90'+7'"},
                        "text": "Second Half ends, Home 0, Away 1."
                    }
                ]
            }),
        )?;
        let lang = I18n::new(crate::i18n::Language::English);
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        pixel_football::register(&mut registry)?;
        let feed = score::Scores::default();
        feed.register(&mut registry)?;
        let mut options = Options {
            mode: Mode::Events,
            ..Default::default()
        };
        let events = options.build(&data);
        assert!(events[0].scene.layers[0].settings["whistle"].is_null());
        assert_eq!(
            events.last().unwrap().scene.layers[0].settings["whistle"],
            "90+7'"
        );
        options.mode = Mode::Board;
        let mut clips = options.build(&data);
        clips.push(options.board.live(&lang));
        let mut doc = Project::default();
        let selected = doc.selected.clone();
        replay::append(&mut doc, &selected, &clips)?;
        for size in [(64, 16), (32, 32)] {
            let mut scenes = Vec::new();
            for cue in &doc.playlist().items {
                let Target::Scene(id) = &cue.target else {
                    panic!()
                };
                scenes.push(doc.scenes[id].prepare(&registry, size)?);
            }
            let pixels = |index: usize| {
                let mut canvas = Canvas::default();
                scenes[index].render(1200, &mut canvas);
                canvas.rgb
            };
            feed.set(Some(&data.game));
            let snapshot = pixels(0);
            assert!(snapshot.contains(&[255, 55, 50]));
            assert_eq!(snapshot, pixels(1));
            let mut unknown = data.game.clone();
            unknown.whistle = None;
            feed.set(Some(&unknown));
            assert_ne!(snapshot, pixels(1));
            assert_eq!(snapshot, pixels(0));
        }
        Ok(())
    }

    #[test]
    fn saved_duration_is_shared_by_live_and_recorded_scores_without_retiming_highlights() {
        let lang = I18n::new(crate::i18n::Language::English);
        let mut prefs: Playback = ron::from_str("(speed:200)").unwrap();
        assert_eq!(prefs.board.millis(), 12_000);
        assert_eq!(Hold(0).millis(), 1_000);
        assert_eq!(Hold(u64::MAX).millis(), 3_600_000);
        prefs.board = Hold(17_250);
        let prefs: Playback = ron::from_str(&ron::to_string(&prefs).unwrap()).unwrap();
        let mut doc = Project::default();
        doc.playlists.insert("Scores".into(), Default::default());
        let mut opts = Options {
            mode: Mode::Board,
            speed: prefs.speed,
            board: prefs.board,
            ..Default::default()
        };
        let mut data = pixel_football::archive::Match::default();
        data.game.home_score = 3;
        data.game.finished = true;
        let mut clips = opts.build(&data);
        clips.push(prefs.board.live(&lang));
        replay::append(&mut doc, "Scores", &clips).unwrap();
        assert!(doc.playlist().items.is_empty());
        let saved = &doc.playlists["Scores"].items;
        assert_eq!(saved.len(), 2);
        for (cue, kind) in saved.iter().zip(["football.scoreboard", score::ID]) {
            assert_eq!(cue.duration_ms, 17_250);
            let Target::Scene(id) = &cue.target else {
                panic!()
            };
            assert_eq!(doc.scenes[id].layers[0].kind, kind);
        }
        assert_eq!(clips[0].scene.layers[0].settings["home_score"], 3);
        opts.mode = Mode::Highlights;
        let before = opts.build(&data);
        opts.board = Hold(900_000);
        assert_eq!(before[0].duration_ms, opts.build(&data)[0].duration_ms);
    }
}
