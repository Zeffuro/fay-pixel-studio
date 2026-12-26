use super::feed::{Palette, styled_board, visuals::AlertMedia};
use pixel_core::{Descriptor, Prepare, Registry, Scene, Source};
use pixel_football::live::{self, Fixture, MatchEvent};
use pixel_show::playback::Snapshot;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub const ID: &str = "football.live";

const FIELDS: [(&str, &str); 13] = [
    ("home", "var-home"),
    ("away", "var-away"),
    ("home_score", "var-home-score"),
    ("away_score", "var-away-score"),
    ("score", "var-score"),
    ("clock", "var-match-clock"),
    ("event", "var-event"),
    ("event_team", "var-event-team"),
    ("player", "var-player"),
    ("second", "var-second"),
    ("minute", "var-minute"),
    ("scorer", "var-scorer"),
    ("assist", "var-assist"),
];

fn fill(events: &mut [String; 7], notice: &live::Notice) {
    let game = &notice.game;
    let [kind, team, player, second, minute, scorer, assist] = events;
    let play = notice.detail.as_ref();
    *kind = match notice.event {
        MatchEvent::Kickoff => "kickoff",
        MatchEvent::Goal { .. } => "goal",
        MatchEvent::HalfTime => "half_time",
        MatchEvent::Final => "final",
        MatchEvent::Detail => play.map(live::category).unwrap_or_default(),
    }
    .into();
    let away = match notice.event {
        MatchEvent::Goal { home } => Some(!home),
        _ => play.map(|e| e.away),
    };
    *team = away
        .map(|a| if a { &game.away } else { &game.home })
        .cloned()
        .unwrap_or_default();
    *minute = play
        .map(|e| &e.clock)
        .filter(|s| !s.is_empty())
        .unwrap_or(&game.clock)
        .clone();
    *player = play.map(|e| e.player.clone()).unwrap_or_default();
    *second = play.map(|e| e.second.clone()).unwrap_or_default();
    if matches!(notice.event, MatchEvent::Goal { .. }) {
        scorer.clone_from(player);
        *assist = play.map(|e| e.assist.clone()).unwrap_or_default();
    }
}

pub(super) fn freeze(
    scene: &mut pixel_core::Scene,
    notice: &live::Notice,
    mut events: [String; 7],
    palette: Option<Palette>,
) {
    let game = &notice.game;
    fill(&mut events, notice);
    let mut values = vec![
        game.home.clone(),
        game.away.clone(),
        game.home_score.to_string(),
        game.away_score.to_string(),
        format!("{}-{}", game.home_score, game.away_score),
        game.clock.clone(),
    ];
    values.extend(events);
    freeze_layers(scene, game, palette, &values);
}

fn freeze_layers(scene: &mut Scene, game: &Fixture, palette: Option<Palette>, values: &[String]) {
    for layer in &mut scene.layers {
        if let Some(component) = &mut layer.component {
            freeze_layers(component, game, palette, values);
        }
        if layer.kind == ID {
            layer.kind = "football.scoreboard".into();
            layer.settings = styled_board(game, palette).layers.remove(0).settings;
        }
        let template = layer.kind == "text" && layer.settings["input"] == "template";
        let progress = layer.kind == "progress" && layer.settings["timer"] != true;
        if !template && !progress {
            continue;
        }
        let Some(mut text) = layer.settings["text"].as_str() else {
            continue;
        };
        let mut result = String::new();
        while let Some((before, rest)) = text.split_once('{') {
            result.push_str(before);
            if let Some(after) = rest.strip_prefix('{') {
                result.push_str("{{");
                text = after;
                continue;
            }
            if let Some((name, after)) = rest.split_once('}')
                && let Some(key) = name.strip_prefix("football.")
                && let Some(i) = FIELDS.iter().position(|(field, _)| *field == key)
            {
                result.push_str(&values[i].replace('{', "{{"));
                text = after;
            } else {
                result.push('{');
                text = rest;
            }
        }
        result.push_str(text);
        layer.settings["text"] = result.into();
    }
}

#[derive(Default)]
struct Current {
    id: Option<String>,
    scorer_at: Option<(bool, u8)>,
    board: Option<Scene>,
    events: [String; 7],
}

#[derive(Clone, Default)]
pub struct Scores {
    pub(super) upcoming: super::prematch::Upcoming,
    data: Arc<Mutex<Current>>,
    pub(super) media: AlertMedia,
}

impl Scores {
    #[cfg(test)]
    pub fn set(&self, fixture: Option<&Fixture>) {
        self.set_styled(fixture, None);
    }

    pub(super) fn set_styled(&self, fixture: Option<&Fixture>, palette: Option<Palette>) {
        let next = fixture.map(|f| styled_board(f, palette));
        let mut current = self.data.lock().unwrap();
        if current.id.as_deref() != fixture.map(|f| f.id.as_str()) {
            current.id = fixture.map(|f| f.id.clone());
            current.events = Default::default();
            current.scorer_at = None;
        } else if let (Some((home, goals)), Some(game)) = (current.scorer_at, fixture)
            && (if home {
                game.home_score
            } else {
                game.away_score
            }) < goals
        {
            current.scorer_at = None;
            if current.events[0] == "goal" {
                current.events = Default::default();
            } else {
                current.events[5].clear();
                current.events[6].clear();
            }
        }
        current.board = next;
    }

    pub(super) fn status(&self, output: &Snapshot) -> Option<String> {
        if !output.playing || !output.source_kinds.iter().any(|kind| kind == ID) {
            return None;
        }
        let data = self.data.lock().unwrap();
        Some(data.board.as_ref()?.name.clone())
    }

    pub(super) fn clear_events(&self) {
        self.data.lock().unwrap().events = Default::default();
    }

    pub(super) fn observe(&self, notice: &live::Notice) {
        let game = &notice.game;
        let mut current = self.data.lock().unwrap();
        if current.id.as_ref() != Some(&game.id) {
            return;
        }
        fill(&mut current.events, notice);
        if let MatchEvent::Goal { home } = notice.event {
            current.scorer_at = Some((
                home,
                if home {
                    game.home_score
                } else {
                    game.away_score
                },
            ));
        }
    }

    pub(super) fn events_for(&self, game: &Fixture) -> [String; 7] {
        let data = self.data.lock().unwrap();
        if data.id.as_ref() == Some(&game.id) {
            data.events.clone()
        } else {
            Default::default()
        }
    }

    pub fn register(&self, registry: &mut Registry) -> anyhow::Result<()> {
        self.media.register(registry)?;
        self.upcoming.register(registry)?;
        let data = self.data.clone();
        registry.variables.register("football", FIELDS, move || {
            let data = data.lock().unwrap();
            let board = &data.board.as_ref()?.layers[0].settings;
            let [kind, team, player, second, minute, scorer, assist] = data.events.clone();
            Some([
                board["home"].as_str()?.to_owned(),
                board["away"].as_str()?.to_owned(),
                board["home_score"].to_string(),
                board["away_score"].to_string(),
                format!("{}-{}", board["home_score"], board["away_score"]),
                board["clock"].as_str().unwrap_or_default().to_owned(),
                kind,
                team,
                player,
                second,
                minute,
                scorer,
                assist,
            ])
        })?;
        let render = registry.get("football.scoreboard").unwrap().prepare;
        let scores = self.clone();
        let desc = Descriptor {
            id: ID,
            title: "live-scoreboard",
            defaults: json!({}),
            fields: vec![],
            prepare: render,
        };
        registry.bind_live(desc, move |_, size| {
            pixel_core::validate_size(size)?;
            Ok(Box::new(LiveBoard {
                scores: scores.clone(),
                size,
                render,
                cache: Mutex::default(),
            }))
        })
    }
}

struct LiveBoard {
    scores: Scores,
    size: (u32, u32),
    render: Prepare,
    cache: Mutex<Option<(Value, Box<dyn Source>)>>,
}

impl Source for LiveBoard {
    fn requires_live_input(&self) -> bool {
        true
    }
    fn retained_bytes(&self) -> usize {
        (self.size.0 * self.size.1 * 4) as usize
    }
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        let data = self.scores.data.lock().unwrap();
        let Some(board) = data.board.as_ref() else {
            return;
        };
        let value = &board.layers[0].settings;
        let mut cached = self.cache.lock().unwrap();
        if cached.as_ref().is_none_or(|(last, _)| last != value) {
            *cached = (self.render)(value, self.size)
                .ok()
                .map(|source| (value.clone(), source));
        }
        drop(data);
        if let Some((_, src)) = cached.as_ref() {
            src.paint(ms, pixels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_feed_reuses_the_prepared_board_until_the_score_changes() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static PREPARES: AtomicUsize = AtomicUsize::new(0);
        let board = LiveBoard {
            scores: Scores::default(),
            size: (64, 16),
            render: |settings, size| {
                PREPARES.fetch_add(1, Ordering::Relaxed);
                let mut registry = Registry::default();
                pixel_football::register(&mut registry)?;
                registry.prepare("football.scoreboard", settings, size)
            },
            cache: Mutex::default(),
        };
        let mut game = Fixture {
            home: "GVVV".into(),
            away: "Feyenoord".into(),
            away_score: 1,
            ..Default::default()
        };
        let mut first = vec![[0; 4]; 1024];
        let mut later = first.clone();
        board.scores.set(Some(&game));
        board.paint(0, &mut first);
        board.scores.set(Some(&game));
        board.paint(60_000, &mut later);
        assert_eq!(first, later);
        assert_eq!(PREPARES.load(Ordering::Relaxed), 1);
        game.home_score = 1;
        board.scores.set(Some(&game));
        board.paint(60_001, &mut later);
        assert_ne!(first, later);
        assert_eq!(PREPARES.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn live_status_follows_fixture_and_score_without_renaming_output() {
        let feed = Scores::default();
        let mut output = Snapshot {
            playing: true,
            scene: "Match night".into(),
            source_kinds: Arc::new(vec![ID.into()]),
            ..Default::default()
        };
        assert_eq!(feed.status(&output), None);
        let mut game = Fixture {
            id: "3".into(),
            home: "GVVV".into(),
            away: "Feyenoord".into(),
            away_score: 1,
            ..Default::default()
        };
        feed.set(Some(&game));
        assert_eq!(feed.status(&output).as_deref(), Some("GVVV 0-1 Feyenoord"));
        game.home_score = 1;
        feed.set(Some(&game));
        assert_eq!(feed.status(&output).as_deref(), Some("GVVV 1-1 Feyenoord"));
        output.live_scene = true;
        output.event = Some("Live board".into());
        game.id = "4".into();
        game.home = "AZ".into();
        feed.set(Some(&game));
        assert_eq!(feed.status(&output).as_deref(), Some("AZ 1-1 Feyenoord"));
        assert_eq!(output.scene, "Match night");
        assert_eq!(output.event.as_deref(), Some("Live board"));
        output.source_kinds = Arc::new(vec!["football.scoreboard".into()]);
        assert_eq!(feed.status(&output), None);
        output.source_kinds = Arc::new(vec![ID.into()]);
        feed.set(None);
        assert_eq!(feed.status(&output), None);
    }

    #[test]
    fn score_changes_reach_an_already_prepared_layer_and_unfollow_clears_it() {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        pixel_football::register(&mut registry).unwrap();
        let feed = Scores::default();
        feed.register(&mut registry).unwrap();
        let layer = registry.prepare(ID, &json!({}), (64, 16)).unwrap();
        assert!(layer.requires_live_input() && registry.is_live(ID));
        let paint = || {
            let mut p = vec![[0; 4]; 1024];
            layer.paint(0, &mut p);
            p
        };
        let off = paint();
        let template = registry
            .variables
            .compile("{football.home} {football.score} {football.away}");
        assert_eq!(template.render(100), "- - -");
        let mut game = Fixture {
            home: "FEY".into(),
            away: "AZ".into(),
            ..Default::default()
        };
        feed.set(Some(&game));
        let level = paint();
        assert_ne!(level, off);
        feed.set_styled(
            Some(&game),
            Some(Palette::new([2, 190, 20], [134, 28, 246])),
        );
        let colored = paint();
        assert_ne!(colored, level);
        assert!(colored.iter().any(|pixel| pixel[..3] == [134, 28, 246]));
        feed.set(Some(&game));
        assert_eq!(paint(), level);
        game.home_score = 1;
        feed.set(Some(&game));
        assert_eq!(template.render(100), "FEY 1-0 AZ");
        assert_ne!(paint(), level);
        let events = registry
            .variables
            .compile("{football.event} {football.event_team} {football.scorer}");
        feed.observe(&live::Notice {
            suppressed: false,
            game: game.clone(),
            event: MatchEvent::Goal { home: true },
            detail: Some(pixel_football::archive::Event {
                player: "Alex".into(),
                ..Default::default()
            }),
        });
        feed.set(Some(&game));
        assert_eq!(events.render(100), "goal FEY Alex");
        game.id = "another".into();
        feed.set(Some(&game));
        assert!(!events.render(100).contains("Alex"));
        feed.set(None);
        assert_eq!(paint(), off);
    }
}
