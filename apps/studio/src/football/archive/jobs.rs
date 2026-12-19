use super::store::{self, Row, Store};
mod recover;
use anyhow::{Result, ensure};
use chrono::{Local, NaiveDate};
use eframe::egui;
use pixel_football::{
    archive,
    live::{self, Fixture},
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
};

pub(super) enum Task {
    List(Option<String>),
    Load(String),
    Import(Vec<PathBuf>),
    Refresh(String, String),
    Dates(Vec<&'static str>, NaiveDate, NaiveDate, String),
    Final(Box<Fixture>),
    Live(Arc<live::Summary>),
}

#[derive(Default)]
pub(super) struct Progress {
    pub cancel: AtomicBool,
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub failed: AtomicUsize,
}

pub(super) struct ResultSet {
    pub rows: Vec<Row>,
    pub selection: Option<store::LoadedReport>,
    pub issue: Option<String>,
    pub saved: usize,
    pub score_only: usize,
    pub unchanged: usize,
}

pub(super) struct Job {
    pub progress: Arc<Progress>,
    pub thread: JoinHandle<Result<ResultSet>>,
    pub auto: bool,
    pub interim: bool,
    pub reload: bool,
}

impl Job {
    pub fn spawn(task: Task, ctx: egui::Context) -> Result<Self> {
        let progress = Arc::new(Progress::default());
        let counter = progress.clone();
        let auto = matches!(task, Task::Final(_) | Task::Live(_));
        let interim = matches!(task, Task::Live(_));
        let reload = matches!(task, Task::List(_) | Task::Load(_));
        let thread = thread::Builder::new()
            .name("match-library".into())
            .spawn(move || {
                let run = || {
                    let path = crate::startup::dirs()?.data_local_dir().join("football");
                    std::fs::create_dir_all(&path)?;
                    let mut db = Store::open(&path.join("matches.sqlite3"))?;
                    run_task(task, &mut db, &counter)
                };
                let result = run();
                ctx.request_repaint();
                result
            })?;
        Ok(Self {
            progress,
            thread,
            auto,
            interim,
            reload,
        })
    }
}

#[derive(Default)]
struct Log {
    last: Option<String>,
    issue: Option<String>,
    saved: usize,
}

impl Log {
    fn record(&mut self, result: Result<String>, progress: &Progress) {
        match result {
            Ok(id) => {
                self.last = Some(id);
                self.saved += 1;
            }
            Err(e) => {
                progress.failed.fetch_add(1, Ordering::Relaxed);
                self.issue = Some(e.to_string());
            }
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
}

fn stamp(data: &mut serde_json::Value) {
    if data["header"]["competitions"][0].is_object() {
        data["studio_checked_at"] = chrono::Utc::now().to_rfc3339().into();
    }
}

fn download(db: &mut Store, code: &str, id: &str, progress: &Progress) -> Result<String> {
    let mut payload = archive::fetch(code, id).or_else(|err| {
        if code == "all" || progress.cancel.load(Ordering::Relaxed) {
            return Err(err);
        }
        archive::fetch("all", id)
    })?;
    ensure!(!progress.cancel.load(Ordering::Relaxed), "Stopped");
    stamp(&mut payload);
    db.put(code, payload, Some(id))
}

fn save_live(db: &mut Store, report: &live::Summary) -> Result<String> {
    let game = &report.game;
    let json = report
        .json
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Missing match report"))?;
    let mut data = serde_json::from_str(json)?;
    let parsed = archive::parse(&game.league, &data)?.game;
    ensure!(
        parsed.live
            && parsed.id == game.id
            && parsed.home_id == game.home_id
            && parsed.away_id == game.away_id,
        "Live match report changed"
    );
    data["studio_checked_at"] = report.received_at.to_rfc3339().into();
    db.put(&parsed.league, data, Some(&game.id))
}

pub(super) fn save_final(
    db: &mut Store,
    f: &Fixture,
    mut data: serde_json::Value,
) -> Result<Option<String>> {
    if !archive::confirms_final(&data, f) {
        return Ok(None);
    }
    archive::record_final_clock(&mut data, f);
    stamp(&mut data);
    db.put(&f.league, data, Some(&f.id)).map(Some)
}

fn final_report(db: &mut Store, f: &Fixture, p: &Progress) -> Result<String> {
    for attempt in 0..3 {
        if attempt > 0 {
            for _ in 0..(50 * attempt) {
                ensure!(!p.cancel.load(Ordering::Relaxed), "Stopped");
                thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        let data = match archive::fetch(&f.league, &f.id) {
            Ok(data) => data,
            Err(_) if attempt < 2 => continue,
            Err(err) => return Err(err),
        };
        ensure!(!p.cancel.load(Ordering::Relaxed), "Stopped");
        if let Some(id) = save_final(db, f, data)? {
            return Ok(id);
        }
    }
    anyhow::bail!(
        "Final report for {} - {} unavailable. Refresh from ESPN later.",
        f.home,
        f.away
    )
}

pub(super) fn run_task(task: Task, db: &mut Store, p: &Progress) -> Result<ResultSet> {
    let mut log = Log::default();
    let mut score_only = 0;
    let mut unchanged = 0;
    let mut selected = None;
    let cancelled = || p.cancel.load(Ordering::Relaxed);
    match task {
        Task::List(current) => selected = current,
        Task::Load(id) => log.last = Some(id),
        Task::Refresh(code, id) => log.record(download(db, &code, &id, p), p),
        Task::Final(f) => log.record(final_report(db, &f, p), p),
        Task::Live(report) => {
            log.record(save_live(db, &report), p);
            log.last = None;
        }
        Task::Import(paths) => {
            for path in paths {
                if cancelled() {
                    break;
                }
                let ext = path
                    .extension()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default();
                if ext.eq_ignore_ascii_case("json") {
                    let data = store::import_json(&path);
                    log.record(
                        data.and_then(|v| db.put(&store::league(&v, "all"), v, None)),
                        p,
                    );
                } else if let Err(e) = store::python(&path, |row| {
                    if cancelled() {
                        return false;
                    }
                    log.record(
                        row.and_then(|(id, v)| db.put(&store::league(&v, "all"), v, Some(&id))),
                        p,
                    );
                    true
                }) {
                    log.record(Err(e), p);
                }
            }
        }
        Task::Dates(leagues, day, until, filter) => {
            ensure!(
                until <= Local::now().date_naive(),
                "Choose a range ending today or earlier"
            );
            let mut pages = live::scoreboards(&leagues, day, until)?;
            p.total.store(pages.len(), Ordering::Relaxed);
            let mut ids = std::collections::BTreeSet::new();
            while !cancelled()
                && let Some(page) = pages.next()
            {
                match page {
                    Ok(fixtures) => {
                        for (f, row) in fixtures {
                            if cancelled() {
                                break;
                            }
                            if f.finished
                                && (filter.is_empty() || f.home_id == filter || f.away_id == filter)
                                && ids.insert(f.id.clone())
                            {
                                p.total.fetch_add(1, Ordering::Relaxed);
                                match recover::save(db, &f, row, cancelled, archive::fetch) {
                                    Ok(None) => {
                                        unchanged += usize::from(!cancelled());
                                        p.done.fetch_add(1, Ordering::Relaxed);
                                    }
                                    Ok(Some((id, partial))) => {
                                        score_only += usize::from(partial);
                                        log.record(Ok(id), p);
                                    }
                                    Err(e) => log.record(Err(e), p),
                                }
                            }
                        }
                    }
                    Err(e) => {
                        log.issue = Some(e.to_string());
                        p.failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                p.done.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    let rows = db.list()?;
    let selection = log
        .last
        .or_else(|| selected.filter(|id| rows.iter().any(|r| r.id == *id)))
        .as_deref()
        .map(|id| db.load_report(id))
        .transpose()?;
    Ok(ResultSet {
        rows,
        selection,
        issue: log.issue,
        saved: log.saved,
        score_only,
        unchanged,
    })
}
