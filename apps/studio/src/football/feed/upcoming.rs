use super::{Fixture, Options, Row, Target};
use std::collections::BTreeMap;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Entry {
    job: Option<JoinHandle<anyhow::Result<Option<Fixture>>>>,
    due: Option<Instant>,
    game: Option<Fixture>,
    failed: bool,
}

#[derive(Default)]
pub(super) struct Calendar(BTreeMap<String, Entry>);

impl Calendar {
    pub fn tick(
        &mut self,
        options: &Options,
        now: Instant,
        refresh: bool,
        delay: &mut Duration,
    ) -> bool {
        let clubs: Vec<_> = options
            .targets()
            .filter_map(|t| match t {
                Target::Club { id, .. } => Some(id),
                _ => None,
            })
            .collect();
        self.0.retain(|id, _| clubs.contains(&id));
        let mut changed = false;
        let mut busy = self.0.values().filter(|v| v.job.is_some()).count();
        let unix = chrono::Utc::now().timestamp();
        for id in clubs {
            let item = self.0.entry(id.clone()).or_default();
            if item.job.as_ref().is_some_and(|job| job.is_finished()) {
                busy -= 1;
                match item.job.take().unwrap().join().ok().and_then(Result::ok) {
                    Some(game) => {
                        item.failed = false;
                        item.game = game;
                    }
                    None => item.failed = true,
                }
                item.due = Some(now + Duration::from_secs(if item.failed { 300 } else { 1800 }));
                changed = true;
            }
            if item.game.as_ref().is_some_and(|g| g.kickoff_unix <= unix) {
                item.game = None;
                item.due = None;
                changed = true;
            }
            if refresh {
                item.due = None
            }
            if item.job.is_none() && item.due.is_none_or(|t| now >= t) && busy < 2 {
                let id = id.clone();
                item.job = std::thread::Builder::new()
                    .name("club-schedule".into())
                    .spawn(move || pixel_football::upcoming::next(&id))
                    .ok();
                if item.job.is_some() {
                    busy += 1;
                } else {
                    item.failed = true;
                    item.due = Some(now + Duration::from_secs(300));
                    changed = true;
                }
            }
        }
        if busy > 0 {
            *delay = (*delay).min(Duration::from_millis(250))
        }
        changed
    }

    pub fn apply(&self, options: &Options, rows: &mut [Row]) {
        for (target, row) in options.targets().zip(rows) {
            if let Target::Club { id, .. } = target
                && let Some(entry) = self.0.get(id)
            {
                row.next_failed = entry.failed;
                row.next = entry
                    .game
                    .clone()
                    .filter(|next| row.game.as_ref().is_none_or(|g| g.id != next.id));
            }
        }
    }
}

#[test]
fn today_keeps_priority_and_duplicate_kickoffs_are_hidden() {
    let mut options = Options::default();
    options.follow(Target::main_club());
    let future = Fixture {
        id: "11".into(),
        ..Default::default()
    };
    let mut cal = Calendar::default();
    cal.0.insert(
        "142".into(),
        Entry {
            game: Some(future.clone()),
            ..Default::default()
        },
    );
    let mut rows = vec![Row {
        game: Some(Fixture {
            id: "10".into(),
            ..Default::default()
        }),
        ..Default::default()
    }];
    cal.apply(&options, &mut rows);
    assert_eq!(rows[0].next, Some(future.clone()));
    assert_eq!(rows[0].game.as_ref().unwrap().id, "10");
    rows[0].game = Some(future);
    cal.apply(&options, &mut rows);
    assert!(rows[0].next.is_none());
}
