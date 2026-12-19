mod details;
mod facts;
#[cfg(test)]
mod navigation;
use super::replay::{Mode, Options, Roster, event_text};
use crate::{I18n, INK, preview::led::Leds};
use eframe::egui::{self, Ui};
use pixel_core::Registry;
use pixel_football::archive::Match;
use pixel_show::playback::Interrupt;
use std::time::{Duration, Instant};

pub(super) enum Action {
    None,
    Refresh,
    Send,
    Test(Box<Interrupt>),
}

pub(super) struct Viewer {
    pub data: Match,
    revision: u64,
    pub json: Option<std::sync::Arc<String>>,
    inspector: crate::football::live::diagnostics::Inspector,
    pub clips: Vec<Interrupt>,
    pub leds: Leds,
    options: Options,
    page: u8,
    thumbnails: crate::football::rows::Thumbnails,
    reveal_player: bool,
    cursor: usize,
    prepared: Option<(usize, (u32, u32), pixel_core::PreparedScene)>,
    playing: Option<Instant>,
    offset: u64,
    search: String,
    art_version: u64,
    art: Option<crate::football::art::Artwork>,
    use_visuals: bool,
    style_limit: bool,
    style: Option<super::super::feed::Options>,
}

impl Viewer {
    fn next_revision() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    pub fn example(&self) -> (&Match, u64) {
        (&self.data, self.revision)
    }

    pub fn new(data: Match, defaults: &super::Playback) -> Self {
        let options = Options {
            board: defaults.board,
            speed: defaults.speed.clamp(25, 250),
            hidden: defaults.hidden.clone(),
            highlight_hidden: defaults.highlight_hidden.clone(),
            report_hidden: defaults.report_hidden.clone(),
            presentation: defaults.presentation.clone(),
            ..Default::default()
        };
        Self {
            clips: options.build(&data),
            data,
            revision: Self::next_revision(),
            json: None,
            inspector: Default::default(),
            options,
            leds: Default::default(),
            page: 0,
            thumbnails: Default::default(),
            reveal_player: false,
            cursor: 0,
            prepared: None,
            playing: None,
            offset: 0,
            search: String::new(),
            art_version: crate::football::art::generation(),
            art: None,
            use_visuals: defaults.use_visuals,
            style_limit: false,
            style: None,
        }
    }

    pub fn is_board(&self) -> bool {
        self.options.mode == Mode::Board
    }

    pub fn set_hold(&mut self, hold: super::target::Hold) {
        if self.options.board != hold {
            let before = self.options.clone();
            self.options.board = hold;
            if self.is_board() {
                self.replace_clips(&before, self.options.build(&self.data));
            }
        }
    }

    pub fn delivery(&self, registry: &Registry, size: (u32, u32)) -> Vec<Interrupt> {
        if matches!(self.options.mode, Mode::Lineups | Mode::Summary) {
            super::packing::pack(&self.clips, registry, size)
        } else {
            self.clips.clone()
        }
    }

    pub fn playback(&self) -> super::Playback {
        let mut presentation = self.options.presentation.clone();
        presentation.lettering = Default::default();
        presentation.size = None;
        super::Playback {
            board: self.options.board,
            speed: self.options.speed,
            hidden: self.options.hidden.clone(),
            highlight_hidden: self.options.highlight_hidden.clone(),
            report_hidden: self.options.report_hidden.clone(),
            presentation,
            use_visuals: self.use_visuals,
        }
    }

    fn seek(&mut self, cursor: usize) {
        self.cursor = cursor;
        self.offset = 0;
        self.playing = None;
    }

    fn replace_clips(&mut self, before: &Options, clips: Vec<Interrupt>) {
        let next = &self.options;
        let same_sequence = before.mode == next.mode
            && before.event == next.event
            && before.player == next.player
            && before.roster == next.roster
            && before.away == next.away
            && before.hidden == next.hidden
            && before.highlight_hidden == next.highlight_hidden
            && before.report_hidden == next.report_hidden
            && self.clips.len() == clips.len()
            && self
                .clips
                .iter()
                .zip(&clips)
                .all(|(a, b)| a.scene.name == b.scene.name);
        let elapsed = self.time();
        if same_sequence && let Some(clip) = clips.get(self.cursor) {
            let duration = self.clips[self.cursor].duration_ms.max(1);
            self.offset = (elapsed.saturating_mul(clip.duration_ms) / duration)
                .min(clip.duration_ms.saturating_sub(1));
            self.playing = self.playing.map(|_| Instant::now());
        } else {
            self.seek(0);
        }
        self.clips = clips;
        self.prepared = None;
    }

    fn time(&mut self) -> u64 {
        let Some(start) = self.playing else {
            return self.offset;
        };
        let mut ms = self.offset + start.elapsed().as_millis() as u64;
        while let Some(cue) = self.clips.get(self.cursor) {
            if ms < cue.duration_ms {
                break;
            }
            ms -= cue.duration_ms;
            if self.cursor + 1 == self.clips.len() {
                self.playing = None;
                self.offset = cue.duration_ms - 1;
                return self.offset;
            }
            self.cursor += 1;
            self.offset = ms;
            self.playing = Some(Instant::now());
        }
        ms
    }

    fn preview(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        registry: &Registry,
        size: (u32, u32),
    ) -> Action {
        if self.clips.is_empty() {
            ui.weak(lang.t("archive-no-data"));
            return Action::None;
        }
        let ms = self.time();
        if self
            .prepared
            .as_ref()
            .is_none_or(|(index, dims, _)| *index != self.cursor || *dims != size)
        {
            let Ok(source) = self.clips[self.cursor].scene.prepare(registry, size) else {
                ui.weak(lang.t("archive-no-data"));
                return Action::None;
            };
            self.prepared = Some((self.cursor, size, source));
        }
        let (_, _, source) = self.prepared.as_ref().unwrap();
        let mut frame = pixel_core::Canvas::default();
        source.render(ms, &mut frame);
        let dims = egui::vec2(size.0 as f32, size.1 as f32);
        let width = ui.available_width().max(1.);
        let pitch = ((width - 10.) / dims.x).min(106. / dims.y).max(0.01);
        let (area, _) = ui.allocate_exact_size(
            egui::vec2(width, pitch * dims.y + 10.),
            egui::Sense::hover(),
        );
        let target = egui::Rect::from_center_size(area.center(), dims * pitch);
        let paint = ui.painter_at(area);
        paint.rect_filled(area, 5., INK);
        if self.leds.spacing.enabled && pitch >= 3. {
            self.leds.draw(&paint, target, size.0 as usize, &frame.rgb);
        } else {
            for (p, [r, g, b]) in frame.rgb.into_iter().enumerate() {
                let i = p as u32;
                let min = target.min + egui::vec2((i % size.0) as f32, (i / size.0) as f32) * pitch;
                paint.rect_filled(
                    egui::Rect::from_min_size(min, egui::Vec2::splat(pitch)),
                    0.,
                    egui::Color32::from_rgb(r, g, b),
                );
            }
        }
        if self.playing.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
        let mut action = Action::None;
        let n = self.clips.len();
        let total = self.clips.iter().map(|c| c.duration_ms).sum::<u64>();
        ui.horizontal_wrapped(|ui| {
            if ui.button("|<").clicked() {
                self.seek(0);
            }
            if ui
                .add_enabled(self.cursor > 0, egui::Button::new("<"))
                .clicked()
            {
                self.seek(self.cursor - 1);
            }
            if ui
                .button(lang.t(if self.playing.is_some() {
                    "archive-pause"
                } else {
                    "archive-preview"
                }))
                .clicked()
            {
                if self.playing.is_some() {
                    self.offset = ms;
                    self.playing = None;
                } else {
                    if self.cursor + 1 == n
                        && self.offset + 1 >= self.clips[self.cursor].duration_ms
                    {
                        self.seek(0);
                    }
                    self.playing = Some(Instant::now());
                }
            }
            if ui
                .add_enabled(self.cursor + 1 < n, egui::Button::new(">"))
                .clicked()
            {
                self.seek(self.cursor + 1);
            }
            ui.label(format!(
                "{}/{}    {:.1} s",
                self.cursor + 1,
                n,
                total as f64 / 1000.
            ));
            if ui
                .button(lang.t("archive-send"))
                .on_hover_text(lang.t("archive-send-hint"))
                .clicked()
            {
                action = Action::Send;
            }
        });
        ui.weak(&self.clips[self.cursor].scene.name);
        action
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        registry: &Registry,
        size: (u32, u32),
        live: &mut super::super::feed::Options,
        ready: bool,
    ) -> Action {
        let t = |key| lang.t(key);
        let before = self.options.clone();
        let m = &self.data;
        let g = &m.game;
        let mut refresh = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!(
                "{}  {}-{}  {}",
                g.home_name, g.home_score, g.away_score, g.away_name
            ));
            ui.label(if g.finished {
                "FT"
            } else if g.live {
                &g.clock
            } else {
                &g.kickoff
            })
            .on_hover_text(&g.status);
            if !m.half_score.is_empty() {
                ui.weak(format!("HT {}", m.half_score));
            }
            refresh = ui
                .add_enabled(ready, egui::Button::new(t("archive-refresh")))
                .clicked();
            if ui
                .button(t("live-load-art"))
                .on_hover_text(t("live-art-hint"))
                .clicked()
            {
                self.art = Some(crate::football::art::Artwork::fetch(m));
            }
            if let Some(art) = &self.art {
                let (ready, total, busy) = art.status();
                if busy {
                    ui.spinner();
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                ui.weak(format!("{} {ready}/{total}", t("live-art-progress")))
                    .on_hover_text(t("live-art-fallback"));
            }
        });
        facts::show(ui, lang, m, self.json.as_ref(), &mut self.inspector);
        if m.reported_periods().next().is_some() {
            ui.horizontal_wrapped(|ui| {
                for (period, timing) in m.reported_periods() {
                    let mut line = lang.t(&format!("archive-period-{period}"));
                    if !timing.end_clock.is_empty() {
                        line.push_str(&format!(
                            "  {} {}",
                            t("archive-period-end"),
                            timing.end_clock
                        ));
                    }
                    if let Some(n) = timing.announced_minutes {
                        line.push_str(&format!("  (+{n} min {})", t("archive-announced")));
                    }
                    ui.label(line);
                }
            });
        }
        self.rows(ui, lang, live.icons());
        ui.separator();
        let opt = &mut self.options;
        ui.horizontal_wrapped(|ui| {
            for (mode, key) in [
                (Mode::Highlights, "archive-short"),
                (Mode::Summary, "archive-summary"),
                (Mode::Events, "archive-replay"),
                (Mode::Lineups, "archive-lineups"),
                (Mode::Board, "archive-board"),
            ] {
                ui.selectable_value(&mut opt.mode, mode, t(key));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if opt.mode == Mode::Board {
                opt.board.edit(ui, lang);
            } else {
                ui.label(t("archive-speed"));
                ui.add(
                    egui::DragValue::new(&mut opt.speed)
                        .speed(1.)
                        .range(25..=250)
                        .suffix("%"),
                );
            }
            ui.checkbox(&mut live.black_after_replay, t("live-return-black"))
                .on_hover_text(t("live-return-black-hint"));
            if opt.mode == Mode::One {
                ui.strong(t("archive-event"));
            }
            if matches!(opt.mode, Mode::Events | Mode::One) {
                ui.checkbox(&mut self.use_visuals, t("live-replay-style"));
            }
            if opt.mode == Mode::Player {
                ui.strong(t("archive-player"));
            }
        });
        if opt.mode == Mode::Lineups {
            let g = &self.data.game;
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut opt.away, None, t("lineup-both"));
                for (away, key, team, name) in [
                    (false, "football-side-home", &g.home, &g.home_name),
                    (true, "football-side-away", &g.away, &g.away_name),
                ] {
                    ui.selectable_value(&mut opt.away, Some(away), format!("{} · {team}", t(key)))
                        .on_hover_text(name);
                }
                ui.separator();
                ui.selectable_value(&mut opt.roster, Roster::Complete, t("archive-complete"));
                ui.selectable_value(&mut opt.roster, Roster::Formations, t("lineup-formations"));
                ui.selectable_value(&mut opt.roster, Roster::Starters, t("lineup-starters"));
            });
            let missing = facts::missing(&self.data, opt.away, opt.roster);
            if !missing.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!("{}  {missing}", t("archive-incomplete")));
                    refresh |= ui
                        .add_enabled(ready, egui::Button::new(t("archive-get-lineups")))
                        .clicked();
                });
            }
        }
        if opt.mode == Mode::Events {
            super::super::feed::symbols::filters(ui, lang, &self.data, &mut opt.hidden, false);
        } else if opt.mode == Mode::Summary {
            super::super::feed::symbols::filters(
                ui,
                lang,
                &self.data,
                &mut opt.report_hidden,
                true,
            );
        } else if opt.mode == Mode::Highlights {
            super::super::feed::symbols::filters(
                ui,
                lang,
                &self.data,
                &mut opt.highlight_hidden,
                true,
            );
        }
        if !matches!(opt.mode, Mode::Player | Mode::Lineups) {
            live.palette_ui(ui, lang);
        }
        opt.palette = live.visuals.palette;
        if opt.mode != Mode::Board {
            live.commentary.presentation.lettering.ui(ui, lang);
        }
        opt.presentation.lettering = live.commentary.presentation.lettering;
        opt.presentation.size = Some(size);
        if matches!(
            opt.mode,
            Mode::Events | Mode::One | Mode::Summary | Mode::Lineups
        ) {
            opt.presentation
                .ui(ui, lang, false, opt.mode == Mode::Lineups);
        }
        if opt.mode == Mode::Summary {
            opt.presentation.stats_ui(ui, lang);
        }
        let mut test = None;
        if !matches!(opt.mode, Mode::Board | Mode::Lineups) {
            use super::super::feed::symbols::PreviewMode;
            let mut cards = super::super::feed::symbols::Presentation::default();
            cards.lettering = opt.presentation.lettering;
            test = live.commentary.symbols.ui(
                ui,
                lang,
                super::super::feed::symbols::Preview {
                    examples: super::super::feed::symbols::Examples {
                        feed: None,
                        archive: Some((&self.data, self.revision)),
                        selected: (opt.mode == Mode::One).then_some(opt.event),
                        ready,
                    },
                    presentation: if matches!(opt.mode, Mode::Events | Mode::One | Mode::Summary) {
                        &mut opt.presentation
                    } else {
                        &mut cards
                    },
                    registry,
                    size,
                    mode: match opt.mode {
                        Mode::Events | Mode::One => PreviewMode::Replay,
                        Mode::Summary => PreviewMode::Summary,
                        Mode::Highlights => PreviewMode::Highlights,
                        _ => PreviewMode::Cards,
                    },
                    dwell: if opt.mode == Mode::One { 4200 } else { 3600 },
                },
            );
            opt.symbols.clone_from(&live.commentary.symbols);
        }
        let version = crate::football::art::generation();
        if version != self.art_version {
            for clip in &mut self.clips {
                crate::football::art::decorate(&mut clip.scene);
            }
            self.prepared = None;
            self.art_version = version;
        }
        let style =
            (self.use_visuals && matches!(opt.mode, Mode::Events | Mode::One)).then_some(&*live);
        if before != *opt || self.style.as_ref() != style {
            self.style = style.cloned();
            let result = opt.styled(&self.data, style);
            self.style_limit = result.is_none();
            let clips = result.unwrap_or_else(|| opt.build(&self.data));
            self.replace_clips(&before, clips);
        }
        if self.style_limit {
            ui.colored_label(egui::Color32::GOLD, t("live-replay-limit"));
        }
        let action = self.preview(ui, lang, registry, size);
        if refresh {
            Action::Refresh
        } else if let Some(cue) = test {
            Action::Test(Box::new(cue))
        } else {
            action
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_filters_apply_independently_on_match_change_and_restart() {
        use pixel_football::archive::{Event, Kind};

        let legacy = ron::from_str("(speed:125)").unwrap();
        let mut viewer = Viewer::new(Match::default(), &legacy);
        assert!(viewer.options.hidden.is_empty());
        assert_eq!(
            viewer.options.highlight_hidden,
            Options::default().highlight_hidden
        );
        viewer.options.hidden.insert("yellow");
        viewer.options.highlight_hidden.clear();
        let mut data = Match::default();
        data.game.id = "second".into();
        data.events.push(Event {
            kind: Kind::Yellow,
            ..Default::default()
        });
        let mut next = Viewer::new(data, &viewer.playback());
        assert_eq!(next.clips.len(), 3);
        next.options.mode = Mode::Events;
        assert!(next.options.build(&next.data).is_empty());
        let saved = ron::to_string(&next.playback()).unwrap();
        let restored = Viewer::new(next.data, &ron::from_str(&saved).unwrap());
        assert!(restored.options.highlight_hidden.is_empty());
        assert_eq!(restored.clips.len(), 3);
        assert_eq!(restored.options.hidden, ["yellow"].into());
    }

    #[test]
    fn legacy_short_choices_do_not_hide_report_goals_and_new_report_choices_persist() {
        use pixel_football::archive::{Event, Kind};

        let legacy = ron::from_str(r#"(highlight_hidden:["goal"])"#).unwrap();
        let goal = Event {
            kind: Kind::Goal,
            score: Some([1, 0]),
            ..Default::default()
        };
        let data = Match {
            events: vec![goal],
            ..Default::default()
        };
        let mut viewer = Viewer::new(data.clone(), &legacy);
        assert_eq!(viewer.clips.len(), 1);
        viewer.options.mode = Mode::Summary;
        assert_eq!(viewer.options.build(&data).len(), 4);
        viewer.options.report_hidden.insert("goal");
        viewer.options.highlight_hidden.clear();
        let saved = ron::to_string(&viewer.playback()).unwrap();
        let mut restored = Viewer::new(data.clone(), &ron::from_str(&saved).unwrap());
        assert_eq!(restored.clips.len(), 3);
        restored.options.mode = Mode::Summary;
        assert_eq!(restored.options.build(&data).len(), 2);
    }

    #[test]
    fn unknown_and_non_event_filter_keys_are_discarded() {
        let saved = r#"(hidden:["future","final","final"],highlight_hidden:["player","goal"])"#;
        let viewer = Viewer::new(Match::default(), &ron::from_str(saved).unwrap());
        assert_eq!(viewer.options.hidden, ["final"].into());
        assert_eq!(viewer.options.highlight_hidden, ["goal"].into());
    }

    #[test]
    fn archive_tempo_and_visuals_survive_switching_matches_without_carrying_over_team_or_fonts() {
        let mut viewer = Viewer::new(Match::default(), &Default::default());
        viewer.options.speed = 125;
        viewer.options.away = Some(true);
        viewer.options.presentation =
            ron::from_str("(mode:Both,speed:23,lettering:(banner_size:12))").unwrap();
        viewer.use_visuals = false;
        let saved = ron::to_string(&viewer.playback()).unwrap();
        let next = Viewer::new(Match::default(), &ron::from_str(&saved).unwrap());
        assert_eq!(next.options.speed, 125);
        assert_eq!(next.options.away, None);
        assert_eq!(
            next.options.presentation,
            ron::from_str("(mode:Both,speed:23)").unwrap()
        );
        assert!(!next.use_visuals);
        assert_eq!(next.clips[0].duration_ms, 4000);
    }

    #[test]
    fn restyling_keeps_the_paused_frame_but_a_different_event_resets() {
        let mut viewer = Viewer::new(Match::default(), &Default::default());
        let clip = Interrupt {
            scene: pixel_core::Scene {
                name: "Goal".into(),
                layers: vec![],
            },
            duration_ms: 4000,
            slot: None,
        };
        viewer.clips = vec![clip.clone(), clip];
        viewer.seek(1);
        viewer.offset = 1000;
        let before = viewer.options.clone();
        let mut changed = viewer.clips.clone();
        changed[1].duration_ms = 6000;
        viewer.replace_clips(&before, changed);
        assert_eq!((viewer.cursor, viewer.time()), (1, 1500));
        assert!(viewer.playing.is_none());
        viewer.options.event += 1;
        viewer.replace_clips(&before, viewer.clips.clone());
        assert_eq!((viewer.cursor, viewer.time()), (0, 0));
    }
}
