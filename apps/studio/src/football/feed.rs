use eframe::egui;
use pixel_core::{Layer, Scene};
use pixel_football::live::{self, Fixture, MatchEvent, Tracker};
use pixel_show::playback::{Interrupt, InterruptSender, Playback, Snapshot};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const STALE: Duration = Duration::from_secs(100);

mod commentary;
mod conditions;
mod finals;
mod rehearsal;
pub(super) use rehearsal::Rehearsal;
pub(super) mod plan;
mod summary;
pub(super) mod symbols;
pub(crate) use symbols::{MatchMessages, Styles as EventIcons, label as stage_label};

impl Options {
    pub(crate) fn icons(&self) -> &EventIcons {
        &self.commentary.symbols
    }
}
#[cfg(test)]
mod tests;
mod upcoming;
pub(super) mod visuals;
mod watch;
pub(crate) use visuals::{GoalIntro, MEDIA as ALERT_MEDIA};
use visuals::{Step, Visuals};
use watch::{Job, Watch};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Target {
    Club {
        league: String,
        id: String,
        name: String,
    },
    Match {
        league: String,
        date: String,
        id: String,
        name: String,
    },
}

impl Target {
    pub fn main_club() -> Self {
        Self::Club {
            league: "ned.1".into(),
            id: "142".into(),
            name: "Feyenoord".into(),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Club { name, .. } | Self::Match { name, .. } => name,
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Club { id: a, .. }, Self::Club { id: b, .. })
            | (Self::Match { id: a, .. }, Self::Match { id: b, .. }) => a == b,
            _ => false,
        }
    }

    fn accepts(&self, fixture: &Fixture) -> bool {
        match self {
            Self::Club { id, .. } => fixture.home_id == *id || fixture.away_id == *id,
            Self::Match { id, .. } => fixture.id == *id,
        }
    }
}

mod palette;
mod typeface;
pub(crate) use palette::Palette;
pub(super) use palette::styled_board;
pub(crate) use typeface::Lettering;
pub(super) use typeface::edit as property;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub(super) prematch: super::prematch::Styles,
    #[serde(deserialize_with = "commentary::priorities")]
    pub priorities: [u8; 5],
    pub(super) commentary: commentary::Settings,
    pub enabled: bool,
    pub archive_finals: bool,
    pub archive_live: bool,
    pub final_report: bool,
    pub black_after_replay: bool,
    pub target: Option<Target>,
    additional: Vec<Target>,
    pub(super) secondary: plan::Secondary,
    pub(super) plan: plan::Plan,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    conditions: Vec<conditions::Rule>,
    pub goals: bool,
    pub club_only: bool,
    pub kickoff: bool,
    pub half: bool,
    pub end: bool,
    pub(super) visuals: Visuals,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            prematch: Default::default(),
            enabled: true,
            archive_finals: false,
            archive_live: false,
            final_report: false,
            black_after_replay: false,
            priorities: [7, 9, 7, 7, 6],
            commentary: Default::default(),
            target: None,
            additional: Vec::new(),
            secondary: Default::default(),
            plan: Default::default(),
            conditions: Vec::new(),
            goals: true,
            club_only: false,
            kickoff: true,
            half: true,
            end: true,
            visuals: Visuals::default(),
        }
    }
}

impl Options {
    pub(super) fn replay_end(&self) -> pixel_show::playback::SequenceEnd {
        use pixel_show::playback::SequenceEnd;
        if self.black_after_replay {
            SequenceEnd::Black
        } else {
            SequenceEnd::Direct
        }
    }

    pub(super) fn goal_banner(&self, f: &Fixture, home: bool) -> bool {
        let side = if home { &f.home_id } else { &f.away_id };
        !self.club_only
            || self.targets().any(|target| match target {
                Target::Club { id, .. } => id == side,
                Target::Match { .. } => target.accepts(f),
            })
    }

    fn priority(&self, step: Step) -> u8 {
        self.priorities[match step {
            Step::Kickoff => 0,
            Step::Intro | Step::Score => 1,
            Step::Half => 2,
            Step::End => 3,
        }]
    }
    pub(super) fn targets(&self) -> impl Iterator<Item = &Target> {
        self.target.iter().chain(&self.additional)
    }

    pub(super) fn following(&self, target: &Target) -> bool {
        self.targets().any(|t| t.same(target))
    }

    pub(super) fn follow(&mut self, target: Target) {
        if self.following(&target) {
            return;
        }
        if self.target.is_none() {
            self.target = Some(target);
        } else {
            self.additional.push(target);
        }
    }

    pub(super) fn unfollow(&mut self, target: &Target) {
        self.additional.retain(|t| !t.same(target));
        if self.target.as_ref().is_some_and(|t| t.same(target)) {
            self.target = (!self.additional.is_empty()).then(|| self.additional.remove(0));
        }
    }

    pub(super) fn move_up(&mut self, index: usize) {
        if index == 0 || index > self.additional.len() {
            return;
        }
        if index == 1 {
            if let Some(first) = &mut self.target {
                std::mem::swap(first, &mut self.additional[0]);
            }
        } else {
            self.additional.swap(index - 2, index - 1);
        }
    }
}

const INTRO_MS: u64 = 1600;

pub fn intro(slot: Option<u8>) -> Interrupt {
    Interrupt {
        scene: Scene {
            name: "GOAL!".into(),
            layers: vec![Layer::new("goal", json!({}))],
        },
        duration_ms: INTRO_MS,
        slot,
    }
}

pub fn board(f: &Fixture) -> Scene {
    let mut fields = json!({
        "home": f.home,
        "away": f.away,
        "clock": f.clock,
        "home_id": f.home_id,
        "away_id": f.away_id,
        "home_score": f.home_score,
        "away_score": f.away_score,
    });
    if let Some(time) = f.whistle_time() {
        fields["whistle"] = time.clock.clone().into();
        fields["period"] = time.period.into();
    } else if f.live && f.clock != "HT" {
        fields["period"] = f.period.into();
        if f.clock.is_empty() {
            fields["clock"] = "--".into();
        }
    }
    for (key, id) in [("home_color", &f.home_id), ("away_color", &f.away_id)] {
        if id == "142" {
            fields[key] = json!([255, 50, 59]);
        }
    }
    let mut scene = Scene {
        name: format!("{} {}-{} {}", f.home, f.home_score, f.away_score, f.away),
        layers: vec![Layer::new("football.scoreboard", fields)],
    };
    super::art::decorate(&mut scene);
    scene
}

fn alerts(
    options: &Options,
    f: &Fixture,
    events: &[MatchEvent],
    slot: Option<u8>,
) -> Vec<Interrupt> {
    let mut banner = false;
    let mut goal = false;
    let mut steps = Vec::new();
    for event in events {
        match *event {
            MatchEvent::Goal { home } if options.goals => {
                banner |= options.goal_banner(f, home);
                goal = true;
            }
            MatchEvent::Kickoff if options.kickoff => steps.push(Step::Kickoff),
            MatchEvent::HalfTime if options.half => steps.push(Step::Half),
            MatchEvent::Final if options.end => steps.push(Step::End),
            _ => {}
        }
    }
    let mut result = vec![];
    if goal {
        if let Some(batch) = options.plan.events(Step::Score, f, options.visuals.palette) {
            if banner {
                result = batch;
            } else {
                result.push(Interrupt {
                    scene: styled_board(f, options.visuals.palette),
                    duration_ms: 4000,
                    slot: None,
                });
            }
        } else {
            if banner {
                result.push(options.visuals.event(Step::Intro, f, slot));
            }
            result.push(options.visuals.event(Step::Score, f, None));
        }
    }
    for step in steps {
        let next = options
            .plan
            .events(step, f, options.visuals.palette)
            .unwrap_or_else(|| vec![options.phase(step, f)]);
        if next.len() == 1 && result.iter().any(|e| e.scene == next[0].scene) {
            continue;
        }
        if step == Step::Kickoff {
            result.splice(0..0, next);
        } else {
            result.extend(next);
        }
    }
    result
}

#[derive(Default, Clone)]
pub(super) struct Row {
    pub lineup: Option<Arc<[live::Lineup; 2]>>,
    pub next: Option<Fixture>,
    pub next_failed: bool,
    pub game: Option<Fixture>,
    pub checked: Option<Instant>,
    pub failed: Vec<String>,
}

#[derive(Default, Clone)]
pub(super) struct Report {
    pub prematch: super::prematch::Styles,
    pub size: Option<(u32, u32)>,
    pub palette: Option<Palette>,
    pub lettering: Lettering,
    pub pending_finals: Vec<Fixture>,
    pub rows: Vec<Row>,
    pub game: Option<Fixture>,
    pub lineups: Option<Result<Arc<[live::Lineup; 2]>, ()>>,
    pub last_goal: Option<Fixture>,
    pub last_card: Option<Interrupt>,
    pub summary: Option<Arc<live::Summary>>,
    pub activity: Arc<std::collections::VecDeque<Arc<str>>>,
    pub details_failed: bool,
    pub last_event: Option<String>,
    pub missed: bool,
}

#[derive(Default)]
struct State {
    replay: Option<InterruptSender>,
    watch: Watch,
    summary: summary::Summary,
    calendar: upcoming::Calendar,
    options: Options,
    report: Report,
    previous_live: Option<String>,
    last_home: bool,
    last_play: Option<pixel_football::archive::Event>,
    finishing: std::collections::BTreeMap<String, plan::Secondary>,
    finals: Vec<Fixture>,
    muted: bool,
}

impl State {
    fn use_output_size(&mut self, status: &Snapshot) {
        self.options.commentary.presentation.size = pixel_core::validate_size(status.size)
            .ok()
            .map(|_| status.size);
    }

    fn snapshot(&self) -> Report {
        let pending_finals = if self.muted || !self.options.end || self.finishing.is_empty() {
            Vec::new()
        } else {
            self.summary
                .pending_finals()
                .filter(|game| {
                    self.finishing
                        .get(&game.id)
                        .is_some_and(|role| *role != plan::Secondary::Silent)
                })
                .cloned()
                .collect()
        };
        Report {
            prematch: self.options.prematch.clone(),
            size: self.options.commentary.presentation.size,
            palette: self.options.visuals.palette,
            lettering: self.options.commentary.presentation.lettering,
            pending_finals,
            ..self.report.clone()
        }
    }

    fn secondary(&self, fixture: &Fixture) -> plan::Secondary {
        if fixture.finished
            && let Some(role) = self.finishing.get(&fixture.id)
        {
            return *role;
        }
        let current = self
            .report
            .game
            .as_ref()
            .filter(|g| g.live)
            .map(|g| g.id.as_str());
        let main = if fixture.finished || fixture.clock == "HT" {
            self.previous_live.as_deref().or(current)
        } else {
            current
        };
        if main.is_some_and(|id| id != fixture.id) {
            self.options.secondary
        } else {
            plan::Secondary::Full
        }
    }

    fn incoming(
        &mut self,
        fixture: &Fixture,
        events: &[MatchEvent],
        slot: Option<u8>,
    ) -> Vec<Interrupt> {
        if self.options.archive_finals && events.contains(&MatchEvent::Final) {
            self.finals.push(fixture.clone());
        }
        if let Some(MatchEvent::Goal { home }) = events
            .iter()
            .rev()
            .find(|e| matches!(e, MatchEvent::Goal { .. }))
        {
            self.report.last_goal = Some(fixture.clone());
            self.last_home = *home;
            self.last_play = None;
            self.report.last_card = None;
        }
        if self.muted {
            return vec![];
        }
        match self.secondary(fixture) {
            plan::Secondary::Full => alerts(&self.options, fixture, events, slot),
            plan::Secondary::Brief => plan::brief(&self.options, fixture, events),
            plan::Secondary::Silent => vec![],
        }
    }

    fn publish(&mut self, board: &super::score::Scores) {
        self.previous_live = self
            .report
            .game
            .as_ref()
            .filter(|g| g.live)
            .map(|g| g.id.clone());
        self.report.rows = self.watch.rows(&self.options);
        if let Some(current) = self
            .report
            .rows
            .iter()
            .filter_map(|r| r.game.as_ref())
            .find(|g| {
                (g.live || g.finished)
                    && self
                        .report
                        .last_goal
                        .as_ref()
                        .is_some_and(|last| g.id == last.id)
            })
            .cloned()
        {
            self.correct_replay(&current);
        }
        self.calendar.apply(&self.options, &mut self.report.rows);
        if self.options.prematch.notice.logos_enabled()
            && let Some(game) =
                super::prematch::next(&self.report.rows, chrono::Utc::now().timestamp())
        {
            super::art::teams(game);
        }
        board
            .upcoming
            .publish(&self.report.rows, &self.options.prematch.notice);
        self.report.game = self
            .report
            .rows
            .iter()
            .filter_map(|row| row.game.as_ref())
            .min_by_key(|game| (!game.live, game.clock == "HT", game.finished))
            .or_else(|| {
                self.report
                    .rows
                    .iter()
                    .filter_map(|row| row.next.as_ref())
                    .min_by_key(|g| g.kickoff_unix)
            })
            .cloned();
        self.summary.select(&mut self.report);
        if let Some(game) = &self.report.game {
            super::art::teams(game);
        }
        board.set_styled(self.report.game.as_ref(), self.options.visuals.palette);
    }
}

pub struct Feed {
    player: InterruptSender,
    automatic: InterruptSender,
    state: Arc<Mutex<State>>,
    refresh: mpsc::SyncSender<()>,
}

impl Feed {
    pub fn new(
        ctx: egui::Context,
        playback: &Playback,
        board: super::score::Scores,
    ) -> anyhow::Result<Self> {
        let state = Arc::new(Mutex::new(State {
            replay: Some(playback.interrupts()),
            ..Default::default()
        }));
        let (refresh, rx) = mpsc::sync_channel(1);
        let shared = state.clone();
        let player = playback.interrupts();
        let automatic = player.clone();
        std::thread::Builder::new()
            .name("match-watch".into())
            .spawn(move || {
                let mut jobs = Vec::<Job>::new();
                let mut delay = Duration::from_secs(3600);
                loop {
                    let refresh = match rx.recv_timeout(delay) {
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => false,
                        Ok(()) => true,
                    };
                    let now = Instant::now();
                    let today = live::today();
                    let mut s = shared.lock().unwrap();
                    let state = &mut *s;
                    let update = state.watch.tick(
                        &state.options,
                        &today,
                        now,
                        refresh,
                        &mut jobs,
                        live::fixtures,
                    );
                    delay = update.delay;
                    if state
                        .calendar
                        .tick(&state.options, now, refresh, &mut delay)
                        || update.changed
                    {
                        state.publish(&board);
                    }
                    for (fixture, events) in &update.events {
                        if events.contains(&MatchEvent::Final) {
                            state.correct_replay(fixture);
                            let role = state.secondary(fixture);
                            state.finishing.insert(fixture.id.clone(), role);
                        }
                    }
                    let mut notices = state.summary.tick(
                        &mut state.report,
                        now,
                        refresh,
                        &mut delay,
                        live::summary,
                        &update.events,
                    );
                    if state.muted {
                        state.summary.suppress_pending();
                    }
                    notices.sort_by_key(|notice| {
                        state.secondary(&notice.game) != plan::Secondary::Full
                    });
                    if !notices.is_empty() {
                        let Some(status) = player.status() else {
                            return;
                        };
                        state.dispatch(&notices, &player, &status, &board, now);
                        for notice in &notices {
                            if notice.event == MatchEvent::Final {
                                state.finishing.remove(&notice.game.id);
                            }
                        }
                    }
                    board.set_styled(state.report.game.as_ref(), state.options.visuals.palette);
                    drop(s);
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            state,
            refresh,
            player: playback.interrupts(),
            automatic,
        })
    }

    pub(super) fn allow_alerts(&self, allowed: bool) {
        let mut state = self.state.lock().unwrap();
        if !allowed && !state.muted {
            self.automatic.clear_pending();
            state.summary.suppress_pending();
        }
        state.muted = !allowed;
    }

    pub fn apply(&self, options: &Options, board: &super::score::Scores) {
        let mut s = self.state.lock().unwrap();
        let mut next = options.clone();
        next.commentary.presentation.size = s.options.commentary.presentation.size;
        if !next.enabled {
            next.target = None;
            next.additional.clear();
        }
        let changed = s.options.targets().ne(next.targets());
        let reordered = changed
            && s.options.targets().count() == next.targets().count()
            && s.options
                .targets()
                .all(|target| next.targets().any(|t| t == target));
        s.options.priorities = next.priorities;
        if s.options.prematch != next.prematch {
            s.options.prematch.clone_from(&next.prematch);
            if !changed {
                board
                    .upcoming
                    .publish(&s.report.rows, &next.prematch.notice);
            }
        }
        s.options.commentary.expiry_seconds = next.commentary.expiry_seconds;
        s.options.archive_finals = next.archive_finals;
        s.options.archive_live = next.archive_live;
        s.options.black_after_replay = next.black_after_replay;
        s.options.commentary.presentation.lettering = next.commentary.presentation.lettering;
        // Queued event cards already contain a snapshot of their text and artwork.
        s.options
            .commentary
            .symbols
            .clone_from(&next.commentary.symbols);
        if s.options.visuals.palette != next.visuals.palette {
            s.options.visuals.palette = next.visuals.palette;
            board.set_styled(s.report.game.as_ref(), next.visuals.palette);
        }
        if !next.enabled || !next.archive_finals {
            s.finals.clear();
        }
        if s.options != next {
            self.player.cancel_own();
            self.automatic.cancel_own();
            s.cancel_replay();
        }
        if changed && !reordered {
            s.watch.configure(&next, &live::today(), Instant::now());
            s.report = Report::default();
            s.finishing.clear();
            s.summary.retain(&next);
            board.clear_events();
        }
        s.options = next;
        if changed {
            s.publish(board);
            self.refresh();
        }
    }
    pub(super) fn take_finals(&self) -> Vec<Fixture> {
        std::mem::take(&mut self.state.lock().unwrap().finals)
    }
    pub(super) fn live_report(&self) -> Option<Arc<live::Summary>> {
        let mut state = self.state.lock().unwrap();
        if state.options.enabled && state.options.archive_finals && state.options.archive_live {
            state.summary.checkpoint(Instant::now())
        } else {
            None
        }
    }
    pub(super) fn cancel_alerts(&self) {
        let state = self.state.lock().unwrap();
        state.cancel_replay();
        self.player.cancel_own();
        self.automatic.cancel_own();
    }

    pub(super) fn show_board(&self, status: &Snapshot) -> bool {
        let state = self.state.lock().unwrap();
        let Some(game) = &state.report.game else {
            return false;
        };
        let event = Interrupt {
            scene: styled_board(game, state.options.visuals.palette),
            duration_ms: 4500,
            slot: None,
        };
        self.player.enqueue(
            status.playback_id,
            vec![event],
            state.options.priority(Step::Score),
            Duration::from_secs(30),
        )
    }
    pub fn refresh(&self) {
        let _ = self.refresh.try_send(());
    }
    pub(super) fn report(&self) -> Report {
        self.state.lock().unwrap().snapshot()
    }

    pub(super) fn play_lineup(
        &self,
        status: &Snapshot,
        sides: &Arc<[live::Lineup; 2]>,
        batch: Vec<Interrupt>,
    ) -> bool {
        let state = self.state.lock().unwrap();
        matches!(&state.report.lineups, Some(Ok(current)) if Arc::ptr_eq(current, sides))
            && self.player.enqueue_cards_with_end(
                status.playback_id,
                batch,
                state.options.replay_end(),
            )
    }

    pub(super) fn rehearse(&self, status: &Snapshot, batch: Vec<Interrupt>) -> bool {
        let state = self.state.lock().unwrap();
        state.options.enabled
            && self.player.enqueue_cards_with_end(
                status.playback_id,
                batch,
                state.options.replay_end(),
            )
    }

    pub(super) fn deck_alert(&self, status: &Snapshot, repeat: bool) -> bool {
        let mut s = self.state.lock().unwrap();
        s.use_output_size(status);
        let Some(game) = (if repeat {
            &s.report.last_goal
        } else {
            &s.report.game
        }) else {
            return false;
        };
        let step = if repeat { Step::Intro } else { Step::Score };
        let slot = status
            .event_slots
            .first()
            .copied()
            .filter(|_| s.options.reserve_intro());
        let (sender, events) = if repeat {
            let Some(replay) = s.replay.as_ref() else {
                return false;
            };
            (replay, s.repeat_goal(game, slot))
        } else {
            (
                &self.player,
                s.options.visuals.test(step, Some(game), slot, ""),
            )
        };
        sender.enqueue(
            status.playback_id,
            events,
            s.options.priority(step),
            Duration::from_secs(30),
        )
    }

    pub(super) fn play_test(&self, status: &Snapshot, step: Step, sample_label: &str) -> bool {
        let mut s = self.state.lock().unwrap();
        s.use_output_size(status);
        let events = s.options.test_visual(
            step,
            s.report.game.as_ref(),
            s.report.summary.as_deref(),
            status
                .event_slots
                .first()
                .copied()
                .filter(|_| s.options.reserve_intro()),
            sample_label,
        );
        self.player.enqueue(
            status.playback_id,
            events,
            s.options.priority(step),
            Duration::from_secs(30),
        )
    }
}

fn changes(
    tracker: &mut Tracker,
    last: &mut Option<Instant>,
    now: Instant,
    game: &Fixture,
) -> Vec<MatchEvent> {
    if last
        .replace(now)
        .is_some_and(|then| now.duration_since(then) > STALE)
    {
        *tracker = Tracker::default();
    }
    tracker.observe(game)
}
