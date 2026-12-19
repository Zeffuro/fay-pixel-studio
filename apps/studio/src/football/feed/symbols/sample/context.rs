use super::*;
use pixel_football::live::{Fixture, Summary};

#[derive(Clone, Copy, Default)]
pub(in crate::football) struct Examples<'a> {
    pub feed: Option<&'a Summary>,
    pub archive: Option<(&'a Match, u64)>,
    pub selected: Option<usize>,
    pub ready: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Feed,
    Archive,
    Example,
}

#[derive(Clone, PartialEq)]
pub(super) struct Stamp {
    source: Source,
    id: String,
    index: usize,
    updated: Option<chrono::NaiveDateTime>,
    revision: u64,
    art: u64,
    detail: String,
    score: [u8; 2],
}

pub(super) struct Pick<'a> {
    pub stamp: Stamp,
    fixture: Option<&'a Fixture>,
    players: &'a [Player],
    events: &'a [Event],
    half: &'a str,
}

fn index(events: &[Event], key: &str, preferred: Option<usize>) -> Option<usize> {
    let fits = |e: &Event| event_category(events, e) == key;
    preferred
        .filter(|&i| events.get(i).is_some_and(fits))
        .or_else(|| events.iter().rposition(fits))
}

impl<'a> Examples<'a> {
    pub(super) fn pick(&self, ui: &mut Ui, lang: &I18n, key: &str) -> Pick<'a> {
        let feed = self
            .feed
            .and_then(|m| Some((m, index(&m.events, key, None)?)));
        let archive = self
            .archive
            .and_then(|(m, _)| Some((m, index(&m.events, key, self.selected)?)));
        let id = ui.make_persistent_id("event-example-source");
        let preferred = ui.data(|d| d.get_temp::<Source>(id));
        let mut source = match preferred {
            Some(Source::Example) => Source::Example,
            Some(Source::Archive) if archive.is_some() => Source::Archive,
            _ if feed.is_some() => Source::Feed,
            _ if archive.is_some() => Source::Archive,
            _ => Source::Example,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("live-preview-source"));
            for (choice, label, available) in [
                (Source::Feed, "live-preview-feed", feed.is_some()),
                (Source::Archive, "live-preview-archive", archive.is_some()),
                (Source::Example, "live-sample", true),
            ] {
                if ui
                    .add_enabled(
                        available,
                        egui::Button::selectable(choice == source, lang.t(label)),
                    )
                    .clicked()
                {
                    source = choice;
                    ui.data_mut(|d| d.insert_temp(id, source));
                }
            }
        });
        let (fixture, events, players, half, updated, i) = match source {
            Source::Feed => {
                let (m, i) = feed.unwrap();
                (
                    Some(&m.game),
                    &m.events[..],
                    &m.players[..],
                    "",
                    Some(m.received_at.naive_utc()),
                    i,
                )
            }
            Source::Archive => {
                let (m, i) = archive.unwrap();
                (
                    Some(&m.game),
                    &m.events[..],
                    &m.players[..],
                    m.half_score.as_str(),
                    m.checked_at,
                    i,
                )
            }
            Source::Example => (None, &[][..], &[][..], "", None, 0),
        };
        let mut stamp = Stamp {
            source,
            id: String::new(),
            index: i,
            updated,
            revision: if source == Source::Archive {
                self.archive.unwrap().1
            } else {
                0
            },
            art: crate::football::art::generation(),
            detail: String::new(),
            score: [1, 0],
        };
        if let Some(game) = fixture {
            let play = &events[i];
            stamp.id.clone_from(&game.id);
            stamp.detail.clone_from(&play.detail);
            stamp.score = historical_score(game, events, i);
            if key == "half"
                && let Some((home, away)) = half.split_once(['-', '–'])
                && let (Ok(h), Ok(a)) = (home.trim().parse(), away.trim().parse())
            {
                stamp.score = [h, a];
            }
            let [h, a] = stamp.score;
            ui.weak(format!(
                "{} {h}–{a} {}   {}  {}",
                game.home, game.away, play.clock, play.player
            ));
        } else {
            ui.weak(lang.t("live-preview-demo"));
        }
        Pick {
            stamp,
            fixture,
            events,
            players,
            half,
        }
    }
}

pub(in crate::football) fn historical_score(game: &Fixture, events: &[Event], i: usize) -> [u8; 2] {
    match event_category(events, &events[i]) {
        "kickoff" => [0, 0],
        "final" => [game.home_score, game.away_score],
        _ => events[..=i]
            .iter()
            .rev()
            .find_map(|e| e.score)
            .unwrap_or_default(),
    }
}

impl Pick<'_> {
    pub(super) fn materialize(&self, key: &str) -> (Match, Event) {
        let Some(fixture) = self.fixture else {
            return sample(key);
        };
        let event = self.events[self.stamp.index].clone();
        let mut m = Match {
            game: fixture.clone(),
            players: self.players.to_vec(),
            half_score: self.half.into(),
            ..Default::default()
        };
        if category(&event) == "final" {
            m.events = self.events.to_vec();
        }
        [m.game.home_score, m.game.away_score] = self.stamp.score;
        m.game.clock.clone_from(&event.clock);
        m.game.period = event.period;
        (m, event)
    }
}

#[test]
fn event_picker_uses_the_open_report_and_invalidates_same_match_corrections() {
    let lang = I18n::new(crate::i18n::Language::English);
    let ctx = egui::Context::default();
    let (mut m, mut goal) = sample("goal");
    goal.player = "Morgan".into();
    m.half_score = "0–1".into();
    m.events = vec![sample("half").1, goal];
    let show = |revision, report: &Match, key: &str| {
        let mut result = None;
        let _ = ctx.run_ui(Default::default(), |ui| {
            let examples = Examples {
                archive: Some((report, revision)),
                ..Default::default()
            };
            let picked = examples.pick(ui, &lang, key);
            result = Some((picked.stamp.clone(), picked.materialize(key)));
        });
        result.unwrap()
    };
    let (before, (_, play)) = show(1, &m, "goal");
    assert_eq!(play.player, "Morgan");
    m.events[1].player = "Taylor".into();
    let (after, (_, play)) = show(2, &m, "goal");
    assert!(before != after);
    assert_eq!(play.player, "Taylor");
    assert_eq!(show(2, &m, "half").0.score, [0, 1]);
    assert!(show(2, &m, "red").0.source == Source::Example);
}

#[test]
fn rehearsal_prefers_the_selected_incident_and_excludes_later_goals() {
    let mut m = sample("goal").0;
    m.game.away_score = 1;
    let card = sample("yellow").1;
    let goal = sample("goal").1;
    let mut equalizer = goal.clone();
    equalizer.score = Some([1, 1]);
    m.events = vec![card.clone(), goal, card, equalizer, sample("final").1];
    assert_eq!(index(&m.events, "yellow", Some(0)), Some(0));
    assert_eq!(index(&m.events, "yellow", Some(1)), Some(2));
    assert_eq!(index(&m.events, "red", None), None);
    for (i, score) in [[0, 0], [1, 0], [1, 0], [1, 1], [1, 1]]
        .into_iter()
        .enumerate()
    {
        assert_eq!(historical_score(&m.game, &m.events, i), score);
    }
}
