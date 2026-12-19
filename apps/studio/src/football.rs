use crate::{Editor, I18n, INK, preview::led::Leds};
use eframe::egui::{self, Color32, RichText, TextEdit, Ui};
use pixel_core::{Layer, Registry, Scene, Source};
use pixel_football::Replay;
use pixel_show::Project;
use pixel_timeline::{Playlist, Target};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub mod archive;
mod art;
mod manual;
pub(crate) mod prematch;
mod rows;
use manual::teams;
pub mod feed;
pub mod live;
pub mod score;

const BOARD: &str = "football.scoreboard";
const REPLAY: &str = "football.replay";

#[derive(Default)]
pub struct FootballUi {
    cache: Option<manual::Prepared>,
    draft: Option<Draft>,
    loaded: Option<Saved>,
    event: Entry,
    playing: Option<(Instant, bool)>,
    leds: Leds,
}

#[derive(Clone, PartialEq)]
struct Draft {
    board: Value,
    replay: Value,
}

impl Draft {
    fn new(registry: &Registry, example: bool) -> Self {
        let mut board = registry.get(BOARD).unwrap().defaults.clone();
        let mut replay = registry.get(REPLAY).unwrap().defaults.clone();
        board["match_desk"] = json!(true);
        board["clock"] = json!(if example { "90+2" } else { "0" });
        if !example {
            replay["events"] = json!("");
        }
        let mut draft = Self { board, replay };
        draft.sync_score(draft.prepare((64, 16)).unwrap().score());
        draft
    }

    fn sync_score(&mut self, [home, away]: [u8; 2]) {
        self.board["home_score"] = home.into();
        self.board["away_score"] = away.into();
    }

    fn prepare(&self, size: (u32, u32)) -> anyhow::Result<Replay> {
        Replay::new(&self.replay, size)
    }

    fn valid_teams(&self) -> bool {
        ["home", "away"].iter().all(|key| {
            self.board[key]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
        })
    }

    fn append(&mut self, entry: &Entry) -> bool {
        let Ok(row) = pixel_football::event_line(
            text(&self.board["clock"]),
            entry.away,
            entry.kind(),
            &entry.player,
        ) else {
            return false;
        };
        let mut replay = self.replay.clone();
        let log = text(&replay["events"]).trim();
        replay["events"] = if log.is_empty() {
            row.into()
        } else {
            format!("{log}\n{row}").into()
        };
        let Ok(parsed) = Replay::new(&replay, (64, 16)) else {
            return false;
        };
        let current = self.prepare((64, 16)).map(|source| source.score());
        self.replay = replay;
        if let Ok([h, a]) = current
            && self.board["home_score"] == h
            && self.board["away_score"] == a
        {
            self.sync_score(parsed.score());
        }
        true
    }
}

#[derive(PartialEq)]
struct Saved {
    list: String,
    board: String,
    replay: Option<String>,
    draft: Draft,
}

impl Saved {
    fn selected(doc: &Project) -> Option<Self> {
        let items = &doc.playlist().items;
        if !(1..=2).contains(&items.len()) {
            return None;
        }
        let get = |i: usize, kind: &str| {
            let Target::Scene(id) = &items[i].target else {
                return None;
            };
            let [layer] = doc.scenes.get(id)?.layers.as_slice() else {
                return None;
            };
            (layer.kind == kind && layer.settings.is_object() && !layer.locked)
                .then(|| (id.clone(), layer.settings.clone()))
        };
        let (board, mut settings) = get(0, BOARD)?;
        if settings["match_desk"] != true {
            return None;
        }
        let (replay, options) = if items.len() == 2 {
            let (id, value) = get(1, REPLAY)?;
            (Some(id), value)
        } else {
            let value = settings.as_object_mut()?.remove("replay_draft")?;
            if !value.is_object() {
                return None;
            }
            (None, value)
        };
        Some(Self {
            list: doc.selected.clone(),
            board,
            replay,
            draft: Draft {
                board: settings,
                replay: options,
            },
        })
    }

    fn exclusive(&self, doc: &Project) -> bool {
        doc.playlists
            .iter()
            .filter(|(name, _)| **name != self.list)
            .flat_map(|(_, list)| &list.items)
            .all(|cue| match &cue.target {
                Target::Scene(id) => id != &self.board && Some(id) != self.replay.as_ref(),
                Target::Playlist(_) => true,
            })
    }
}

fn save_match(
    doc: &mut Project,
    lang: &I18n,
    draft: &Draft,
    update: Option<&Saved>,
    cue_ms: u64,
) -> bool {
    let Ok(prepared) = draft.prepare((64, 16)) else {
        return false;
    };
    if !draft.valid_teams() {
        return false;
    }
    let duration = prepared.playable_ms();
    let mut board = draft.board.clone();
    if duration.is_none() {
        board["replay_draft"] = draft.replay.clone();
    }
    let scene = |key, kind, settings| Scene {
        name: lang.t(key),
        layers: vec![Layer::new(kind, settings)],
    };
    if let Some(saved) = update {
        if Saved::selected(doc).as_ref() != Some(saved) || !saved.exclusive(doc) {
            return false;
        }
        let replace = |doc: &mut Project, id: &str, data: Value| {
            doc.scenes.get_mut(id).unwrap().layers[0].settings = data;
        };
        replace(doc, &saved.board, board);
        if let Some(id) = &saved.replay {
            if let Some(ms) = duration {
                replace(doc, id, draft.replay.clone());
                doc.playlist_mut().items[1].duration_ms = ms;
            } else {
                doc.playlist_mut().items.pop();
            }
            return true;
        }
    } else {
        let base = format!(
            "{} {} - {}",
            lang.t("football"),
            text(&board["home"]),
            text(&board["away"])
        );
        let mut name = base.clone();
        let mut number = 2;
        while doc.playlists.contains_key(&name) {
            name = format!("{base} ({number})");
            number += 1;
        }
        doc.playlists.insert(name.clone(), Playlist::default());
        doc.selected = name;
        doc.add_scene(scene("football-score", BOARD, board), cue_ms);
    }
    if let Some(ms) = duration {
        doc.add_scene(scene("football-replay", REPLAY, draft.replay.clone()), ms);
    }
    true
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

#[derive(Default)]
struct Entry {
    player: String,
    away: bool,
    kind: usize,
    invalid: bool,
}

impl Entry {
    fn kind(&self) -> &'static str {
        ["goal", "penalty-scored", "var", "var-no-goal"][self.kind]
    }

    fn controls(&mut self, ui: &mut Ui, lang: &I18n, draft: &mut Draft) {
        ui.strong(lang.t("football-log"))
            .on_hover_text(lang.t("football-log-help"));
        ui.horizontal_wrapped(|ui| {
            for (away, key) in [(false, "home"), (true, "away")] {
                ui.selectable_value(&mut self.away, away, text(&draft.board[key]));
            }
            let labels = [
                "football-goal",
                "football-penalty",
                "football-var",
                "football-disallowed",
            ];
            egui::ComboBox::from_id_salt("event-kind")
                .selected_text(lang.t(labels[self.kind]))
                .show_ui(ui, |ui| {
                    for (i, label) in labels.iter().enumerate() {
                        ui.selectable_value(&mut self.kind, i, lang.t(label));
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.player)
                    .char_limit(80)
                    .desired_width(120.)
                    .hint_text(lang.t("football-player")),
            );
            if ui.button(lang.t("football-append")).clicked() {
                self.invalid = !draft.append(self);
                if !self.invalid {
                    self.player.clear();
                }
            }
        });
        if self.invalid {
            ui.colored_label(Color32::LIGHT_RED, lang.t("football-invalid-entry"));
        }
        let mut events = text(&draft.replay["events"]).to_owned();
        if ui
            .add(
                TextEdit::multiline(&mut events)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text(lang.t("football-entry"))
                    .char_limit(16_384),
            )
            .on_hover_text(lang.t("football-event-format"))
            .changed()
        {
            draft.replay["events"] = events.into();
            self.invalid = false;
        }
        ui.collapsing(lang.t("football-options"), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (id, label) in [
                    ("slow", "football-slow"),
                    ("normal", "football-normal"),
                    ("fast", "football-fast"),
                ] {
                    ui.selectable_value(&mut draft.replay["speed"], json!(id), lang.t(label));
                }
            });
            let mut show = draft.replay["show_var"].as_bool().unwrap_or(true);
            if ui
                .checkbox(&mut show, lang.t("football-show-var"))
                .changed()
            {
                draft.replay["show_var"] = show.into();
            }
        });
    }
}

impl FootballUi {
    fn preview(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
        lang: &I18n,
        size: (u32, u32),
        draft: &mut Draft,
    ) -> bool {
        let cache = manual::prepared(&mut self.cache, registry, size, draft);
        let replay = &cache.replay;
        let source = replay.as_ref().ok();
        let duration = source.and_then(Replay::playable_ms);
        let goal = source.and_then(Replay::last_goal);
        let mut frame = vec![[0; 4]; (size.0 * size.1) as usize];
        let time = self.playing.and_then(|(start, last)| {
            let range = if last { goal.clone()? } else { 0..duration? };
            let ms = start.elapsed().as_millis() as u64 + range.start;
            range.contains(&ms).then_some(ms)
        });
        if let (Some(ms), Some(source)) = (time, source) {
            source.paint(ms, &mut frame);
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        } else {
            self.playing = None;
            cache.board.paint(0, &mut frame);
        }
        let pixels: Vec<_> = frame.into_iter().map(|[r, g, b, _]| [r, g, b]).collect();
        let dimensions = egui::vec2(size.0 as f32, size.1 as f32);
        let pitch = ((ui.available_width() - 14.) / dimensions.x)
            .min(145. / dimensions.y)
            .max(0.01);
        let (area, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), pitch * dimensions.y + 14.),
            egui::Sense::hover(),
        );
        let rect = egui::Rect::from_center_size(area.center(), dimensions * pitch);
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 5., INK);
        if self.leds.spacing.enabled && pitch >= 3. {
            self.leds.draw(&painter, rect, size.0 as usize, &pixels);
        } else {
            for (i, [r, g, b]) in pixels.into_iter().enumerate() {
                let col = i % size.0 as usize;
                let row = i / size.0 as usize;
                let corner = rect.min + egui::vec2(col as f32, row as f32) * pitch;
                painter.rect_filled(
                    egui::Rect::from_min_size(corner, egui::Vec2::splat(pitch)),
                    0.,
                    Color32::from_rgb(r, g, b),
                );
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(crate::theme::accent(ui), lang.t("football-local"));
            ui.weak(format!("{} × {}", size.0, size.1));
            if let Some(ms) = duration {
                ui.weak(format!("{:.1} s", ms as f32 / 1000.));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if self.playing.is_some() && ui.button(lang.t("football-score")).clicked() {
                self.playing = None;
            }
            for (last, key, enabled) in [
                (false, "football-play", duration.is_some()),
                (true, "football-last", goal.is_some()),
            ] {
                if ui
                    .add_enabled(enabled, egui::Button::new(lang.t(key)))
                    .clicked()
                {
                    self.playing = Some((Instant::now(), last));
                }
            }
        });
        if let Ok(replay) = replay {
            if duration.is_none() {
                ui.weak(lang.t("football-unplayable"));
            }
            let [h, a] = replay.score();
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{}  {h} - {a}", lang.t("football-result")));
                if (draft.board["home_score"] != h || draft.board["away_score"] != a)
                    && ui.button(lang.t("football-sync")).clicked()
                {
                    draft.sync_score([h, a]);
                }
            });
            true
        } else {
            ui.colored_label(
                Color32::LIGHT_RED,
                format!(
                    "{} ({:#})",
                    lang.t("football-invalid"),
                    replay.as_ref().err().unwrap()
                ),
            );
            false
        }
    }
}

impl Editor {
    pub fn football_ui(&mut self, ui: &mut Ui) {
        let live = self.live_match.show(ui, &self.lang);
        if self.live_match.archive {
            self.archive_ui(ui);
            return;
        }
        if live {
            self.live_football(ui);
            return;
        }
        let desk = &mut self.football;
        let lang = &self.lang;
        let selected = Saved::selected(&self.doc);
        if desk.draft.is_none() {
            desk.loaded = Saved::selected(&self.doc);
            desk.draft = Some(
                selected
                    .as_ref()
                    .map_or_else(|| Draft::new(&self.registry, true), |s| s.draft.clone()),
            );
        }
        ui.horizontal_wrapped(|ui| {
            for (key, example) in [("football-new", false), ("football-example", true)] {
                if ui.button(lang.t(key)).clicked() {
                    *desk = FootballUi {
                        draft: Some(Draft::new(&self.registry, example)),
                        ..Default::default()
                    };
                }
            }
            if selected.is_some() && ui.button(lang.t("football-load")).clicked() {
                *desk = Default::default();
                ui.ctx().request_repaint();
            }
        });
        let Some(mut draft) = desk.draft.take() else {
            return;
        };
        let size = self
            .doc
            .wall()
            .map(|wall| wall.size())
            .ok()
            .filter(|(w, h)| w * h <= 16_384)
            .unwrap_or((64, 16));
        desk.leds.spacing = self.preview.leds.spacing;
        ui.separator();
        let valid = if ui.available_width() >= 482. {
            ui.columns(2, |cols| {
                teams(&mut cols[0], lang, &mut draft, &self.registry);
                desk.event.controls(&mut cols[1], lang, &mut draft);
                desk.preview(&mut cols[0], &self.registry, lang, size, &mut draft)
            })
        } else {
            teams(ui, lang, &mut draft, &self.registry);
            let valid = desk.preview(ui, &self.registry, lang, size, &mut draft);
            desk.event.controls(ui, lang, &mut draft);
            valid
        };
        ui.separator();
        let can_update =
            selected == desk.loaded && selected.as_ref().is_some_and(|s| s.exclusive(&self.doc));
        let mut save = None;
        ui.add_enabled_ui(valid && draft.valid_teams(), |ui| {
            ui.horizontal_wrapped(|ui| {
                let create = egui::Button::new(
                    RichText::new(lang.t("football-create"))
                        .strong()
                        .color(crate::theme::on_accent(ui)),
                )
                .fill(crate::theme::accent(ui));
                if ui
                    .add(create)
                    .on_hover_text(lang.t("football-draft"))
                    .clicked()
                {
                    save = Some(false);
                }
                if can_update && ui.button(lang.t("football-update")).clicked() {
                    save = Some(true);
                }
            });
        });
        if !draft.valid_teams() {
            ui.colored_label(Color32::LIGHT_RED, lang.t("football-empty"));
        }
        if selected.is_some() && selected != desk.loaded {
            ui.weak(lang.t("football-reload"));
        }
        let saved = save.is_some_and(|update| {
            save_match(
                &mut self.doc,
                lang,
                &draft,
                if update { desk.loaded.as_ref() } else { None },
                self.settings.defaults.cue_ms,
            )
        });
        desk.draft = Some(draft);
        if saved {
            desk.loaded = Saved::selected(&self.doc);
            self.select(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;

    fn registry() -> Registry {
        let mut registry = Registry::default();
        pixel_football::register(&mut registry).unwrap();
        registry
    }

    #[test]
    fn new_match_round_trips_as_playable_scenes_and_preserves_existing_content() {
        let registry = registry();
        let lang = I18n::new(Language::English);
        let mut doc = Project::default();
        let existing = doc.add_scene(
            Scene {
                name: "Original".into(),
                layers: vec![],
            },
            7000,
        );
        let before = doc.clone();
        let draft = Draft::new(&registry, true);
        assert!(save_match(&mut doc, &lang, &draft, None, 5500));
        assert_eq!(doc.scenes[&existing], before.scenes[&existing]);
        assert_eq!(doc.playlists["Main"], before.playlists["Main"]);
        assert_eq!(doc.sequence().unwrap().duration_ms(), 5500 + 7504);
        let restored: Project = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        let saved = Saved::selected(&restored).unwrap();
        assert!(saved.draft == draft);
        for cue in restored.sequence().unwrap().items() {
            restored.prepare(&registry, &cue.scene_id).unwrap();
        }
        assert!(save_match(&mut doc, &lang, &draft, None, 5500));
        assert_ne!(saved.list, doc.selected);
        assert_eq!(restored.playlist(), &doc.playlists[&saved.list]);
    }

    #[test]
    fn manual_scores_survive_new_entries_and_scoreless_replays_do_not_insert_black_cues() {
        let mut doc = Project::default();
        let mut draft = Draft::new(&registry(), false);
        let lang = I18n::new(Language::Dutch);
        draft.board["clock"] = json!("45+2");
        draft.replay["show_var"] = json!(false);
        let mut entry = Entry {
            player: "Sky".into(),
            ..Default::default()
        };
        assert!(draft.append(&entry));
        assert_eq!(draft.board["home_score"], 1);
        entry.kind = 3;
        assert!(draft.append(&entry));
        assert_eq!(draft.board["home_score"], 0);
        assert!(save_match(&mut doc, &lang, &draft, None, 5000));
        assert_eq!(doc.playlist().items.len(), 1);
        let saved = Saved::selected(&doc).unwrap();
        assert!(saved.draft == draft);
        draft.sync_score([3, 0]);
        assert!(draft.append(&Entry {
            away: true,
            ..Default::default()
        }));
        assert_eq!(draft.board["home_score"], 3);
        assert!(save_match(&mut doc, &lang, &draft, Some(&saved), 4000));
        assert_eq!(doc.sequence().unwrap().duration_ms(), 5000 + 3962);
        assert!(Saved::selected(&doc).unwrap().draft == draft);
    }

    #[test]
    fn invalid_events_stale_edits_locks_and_shared_scenes_prevent_updates() {
        let mut doc = Project::default();
        let lang = I18n::new(Language::English);
        let mut draft = Draft::new(&registry(), true);
        assert!(save_match(&mut doc, &lang, &draft, None, 8000));
        let saved = Saved::selected(&doc).unwrap();
        for player in ["Sky; 4 H goal", "Sky 4-2"] {
            assert!(!draft.append(&Entry {
                player: player.into(),
                ..Default::default()
            }));
            assert!(draft == saved.draft);
        }
        let reject = |doc: &mut Project, draft: &Draft| {
            let before = doc.clone();
            assert!(!save_match(doc, &lang, draft, Some(&saved), 8000));
            assert_eq!(*doc, before);
        };
        draft.replay["events"] = json!("1000 A goal");
        reject(&mut doc, &draft);
        draft.replay["events"] = json!("4 H goal");
        doc.scenes.get_mut(&saved.board).unwrap().layers[0].locked = true;
        reject(&mut doc, &draft);
        doc.scenes.get_mut(&saved.board).unwrap().layers[0].locked = false;
        let mut shared = doc.clone();
        let cue = doc.playlist().items[1].clone();
        shared.playlists.get_mut("Main").unwrap().items.push(cue);
        reject(&mut shared, &draft);
        doc.scenes.get_mut(&saved.board).unwrap().layers[0].settings["home"] = json!("RED");
        reject(&mut doc, &draft);
    }
}
