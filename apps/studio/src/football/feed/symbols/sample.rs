use super::*;
use pixel_core::{Canvas, PreparedScene, Registry};
use pixel_football::archive::Player;
use pixel_show::playback::Interrupt;
mod context;
pub(in crate::football) use context::{Examples, historical_score};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::football) enum PreviewMode {
    Live,
    Replay,
    Summary,
    Highlights,
    Cards,
}

pub(in crate::football) struct Preview<'a> {
    pub examples: Examples<'a>,
    pub registry: &'a Registry,
    pub size: (u32, u32),
    pub mode: PreviewMode,
    pub presentation: &'a mut Presentation,
    pub dwell: u64,
}

pub(in crate::football) fn sample(key: &str) -> (Match, Event) {
    let mut m = Match::default();
    m.game.home = "ABC".into();
    m.game.away = "XYZ".into();
    m.game.home_score = 1;
    m.half_score = "1-0".into();
    m.players = vec![
        Player {
            name: "Kim Vos".into(),
            jersey: "8".into(),
            ..Default::default()
        },
        Player {
            name: "Lee de Wit".into(),
            jersey: "10".into(),
            ..Default::default()
        },
    ];
    let mut event = Event {
        period: 1,
        clock: "42'".into(),
        player: "Kim Vos".into(),
        ..Default::default()
    };
    event.kind = match key {
        "goal" => Kind::Goal,
        "own_goal" => Kind::OwnGoal,
        "scored_penalty" => Kind::Penalty,
        "miss" => Kind::Miss,
        "substitution" => Kind::Substitution,
        "yellow" => Kind::Yellow,
        "red" => Kind::Red,
        "var" => Kind::Var,
        _ => Kind::Other,
    };
    event.code = match key {
        "half" => "halftime",
        "final" => "end-regular-time",
        "added_time" => "added-time",
        "extra_time" => "start-extra",
        "shootout" => "start-shootout",
        "free_kick" => "free-kick",
        "corner" => "corner-awarded",
        "shot" => "shot-on-target",
        v => v,
    }
    .into();
    match key {
        "goal" | "own_goal" | "scored_penalty" => {
            event.score = Some([1, 0]);
            if key == "goal" {
                event.assist = "Lee de Wit".into();
            }
        }
        "foul" | "substitution" => event.second = "Lee de Wit".into(),
        "added_time" => {
            event.detail = "Fourth official has announced 4 minutes of added time.".into();
            event.clock = "45'".into();
        }
        "kickoff" | "half" | "final" | "extra_time" | "shootout" => {
            event.player.clear();
            (event.period, event.clock) = match key {
                "kickoff" => (1, "0'".into()),
                "half" => (1, "HT".into()),
                "final" => (2, "FT".into()),
                "extra_time" => (3, "91'".into()),
                _ => (5, "PEN".into()),
            };
        }
        _ => (),
    }
    event.label = key.replace('_', " ").to_uppercase();
    if event.detail.is_empty() {
        event.detail = format!("{} {}", event.label, event.player);
    }
    (m, event)
}

#[derive(Clone, Copy)]
struct Clock {
    start: f64,
    paused: Option<f64>,
}

impl Clock {
    fn retime(self, now: f64, old: (f64, f64), new: (f64, f64)) -> Self {
        let pos = self.paused.unwrap_or(now - self.start).rem_euclid(old.1);
        let next = if pos < old.0 {
            pos / old.0 * new.0
        } else {
            new.0 + (pos - old.0) / (old.1 - old.0) * (new.1 - new.0)
        };
        Self {
            start: now - next,
            paused: self.paused.map(|_| next),
        }
    }
}

#[derive(PartialEq)]
struct Inputs {
    example: context::Stamp,
    size: (u32, u32),
    key: &'static str,
    styles: Styles,
    dwell: u64,
    presentation: Presentation,
    mode: PreviewMode,
}

struct Sample {
    cue: Interrupt,
    inputs: Inputs,
    card_end: f64,
    length: f64,
    scene: PreparedScene,
}

impl Preview<'_> {
    pub(super) fn draw(
        &self,
        ui: &mut Ui,
        lang: &I18n,
        styles: &Styles,
        key: &'static str,
    ) -> Option<Interrupt> {
        let size = match self.size {
            (w, h) if w > 0 && h > 0 && w.saturating_mul(h) <= 16384 => (w, h),
            _ => (64, 16),
        };
        let now = ui.input(|i| i.time);
        let id = ui.make_persistent_id("event-preview");
        let picked = self.examples.pick(ui, lang, key);
        let inputs = Inputs {
            example: picked.stamp.clone(),
            size,
            key,
            styles: styles.clone(),
            dwell: self.dwell,
            presentation: self.presentation.clone(),
            mode: self.mode,
        };
        let previous = ui.data(|d| d.get_temp::<Arc<Sample>>(id));
        let preview =
            if let Some(cached) = previous.as_ref().filter(|s| s.inputs == inputs).cloned() {
                cached
            } else {
                let (m, event) = picked.materialize(key);
                let score = [m.game.home_score, m.game.away_score];
                let mut presentation = self.presentation.clone();
                presentation.size = Some(size);
                let mut cue = if self.mode == PreviewMode::Replay {
                    presentation.replay_cue(styles, &m, &event, score, self.dwell)
                } else {
                    presentation.cue(
                        styles,
                        &m,
                        &event,
                        score,
                        self.dwell,
                        self.mode == PreviewMode::Live,
                    )
                };
                if self.mode == PreviewMode::Highlights {
                    pixel_football::cards::compact_highlight(&mut cue.scene);
                }
                crate::football::art::decorate(&mut cue.scene);
                let Ok(scene) = cue.scene.prepare(self.registry, size) else {
                    return None;
                };
                let card_end = cue.scene.layers[0].settings["card_ms"]
                    .as_u64()
                    .unwrap_or(cue.duration_ms) as f64
                    / 1000.;
                let cached = Arc::new(Sample {
                    inputs,
                    card_end,
                    length: cue.duration_ms as f64 / 1000.,
                    cue,
                    scene,
                });
                ui.data_mut(|d| {
                    let clock = match (previous, d.get_temp::<Clock>(id)) {
                        (Some(old), Some(clock))
                            if old.inputs.key == key
                                && old.inputs.presentation.same_mode(self.presentation) =>
                        {
                            clock.retime(
                                now,
                                (old.card_end, old.length),
                                (cached.card_end, cached.length),
                            )
                        }
                        _ => Clock {
                            start: now,
                            paused: None,
                        },
                    };
                    d.insert_temp(id, cached.clone());
                    d.insert_temp(id, clock);
                });
                cached
            };
        if self.presentation.prefers_panel() {
            ui.weak(lang.t(if preview.scene.native_text().is_some() {
                "live-banner-eligible"
            } else {
                "live-banner-rendered"
            }));
        }
        if !self.presentation.scrolling()
            && styles.style(key).is_some_and(|s| {
                !s.template.is_empty()
                    || !s.extra.is_empty()
                    || s.banner_color.is_some()
                    || s.font.is_some()
                    || s.speed.is_some()
                    || s.hold_ms.is_some()
                    || s.right
                    || s.motion != banner::Motion::Always
            })
        {
            ui.weak(lang.t("live-banner-inactive"));
        }
        let mut clock = ui.data(|d| d.get_temp::<Clock>(id)).unwrap_or(Clock {
            start: now,
            paused: None,
        });
        let length = preview.length;
        let mut pos = clock.paused.unwrap_or(now - clock.start).rem_euclid(length);
        let test = ui
            .horizontal_wrapped(|ui| {
                ui.weak(lang.t("live-style-preview"));
                if ui
                    .small_button(lang.t(if clock.paused.is_some() {
                        "resume"
                    } else {
                        "pause"
                    }))
                    .clicked()
                {
                    if clock.paused.take().is_some() {
                        clock.start = now - pos;
                    } else {
                        clock.paused = Some(pos);
                    }
                }
                if ui
                    .add(egui::Slider::new(&mut pos, 0.0..=length).show_value(false))
                    .changed()
                {
                    pos = pos.min(length - 0.001);
                    clock.paused = Some(pos);
                }
                ui.monospace(format!("{pos:.1} / {length:.1} s"));
                ui.add_enabled(
                    self.examples.ready,
                    egui::Button::new(lang.t("live-preview-test")),
                )
                .clicked()
                .then(|| preview.cue.clone())
            })
            .inner;
        ui.data_mut(|d| d.insert_temp(id, clock));
        let dims = vec2(size.0 as f32, size.1 as f32);
        let pitch = (ui.available_width().clamp(12., 448.) / dims.x).min(160. / dims.y);
        let (rect, _) = ui.allocate_exact_size(dims * pitch, Sense::hover());
        if !ui.is_rect_visible(rect) {
            return test;
        }
        let mut canvas = Canvas::default();
        preview.scene.render((pos * 1000.) as u64, &mut canvas);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0., Color32::BLACK);
        for (i, &[r, g, b]) in canvas.rgb.iter().enumerate() {
            if [r, g, b] == [0; 3] {
                continue;
            }
            let point = vec2((i as u32 % size.0) as f32, (i as u32 / size.0) as f32);
            painter.rect_filled(
                egui::Rect::from_min_size(rect.min + point * pitch, vec2(pitch, pitch)),
                0.,
                Color32::from_rgb(r, g, b),
            );
        }
        if clock.paused.is_none() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        test
    }
}

#[test]
fn editing_keeps_the_same_part_of_the_card_or_banner_visible() {
    let c = Clock {
        start: 0.,
        paused: Some(7.),
    };
    assert_eq!(c.retime(100., (4., 10.), (3., 7.)).paused, Some(5.));
    let c = Clock {
        start: 10.,
        paused: None,
    };
    assert_eq!(c.retime(22., (4., 10.), (6., 10.)).start, 19.);
    assert_eq!(c.retime(12., (0., 8.), (0., 12.)).start, 9.);
    assert_eq!(c.retime(12., (4., 4.), (2., 2.)).start, 11.);
}

#[test]
fn every_selectable_category_previews_its_own_template() {
    let mut registry = Registry::default();
    pixel_football::register(&mut registry).unwrap();
    let p: Presentation = ron::from_str("(mode:Both)").unwrap();
    for key in kinds() {
        let (m, e) = sample(key);
        assert_eq!(category(&e), key);
        let mut styles = Styles::default();
        styles.0.insert(
            key.into(),
            Style {
                template: concat!(
                    "{icon}{home_badge}{home_score}-{away_score}{away_badge}",
                    "{gap:5}{portrait}{player}{second_portrait}{second}"
                )
                .into(),
                banner_color: Some([10, 180, 4]),
                ..Default::default()
            },
        );
        for live in [true, false] {
            let cue = p.cue(&styles, &m, &e, [1, 0], 3600, live);
            let data = &cue.scene.layers[0].settings;
            assert_eq!(data["home_name"], "ABC");
            assert_eq!(data["away_name"], "XYZ");
            assert_eq!(data["away"], false);
            assert_eq!(data["ticker_color"], serde_json::json!([10, 180, 4]));
            for size in [(64, 16), (32, 32)] {
                let clip = cue.scene.prepare(&registry, size).unwrap();
                let mut frame = Canvas::default();
                clip.render((3600 + cue.duration_ms) / 2, &mut frame);
                assert!(frame.rgb.iter().any(|&p| p != [0; 3]), "{key}");
            }
        }
    }
}
