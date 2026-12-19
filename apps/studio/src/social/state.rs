use super::*;
use pixel_stream::social::{Count, Credentials, Error};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Reading {
    profile: Profile,
    count: Count,
    updated: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Reading {
    pub fn status(&self, lang: &I18n, hide_estimate: bool) -> String {
        let marker = if self.count.approximate && !hide_estimate {
            "~"
        } else {
            ""
        };
        let minutes = now().saturating_sub(self.updated) / 60;
        format!(
            "{marker}{}   {minutes} {}",
            self.count.value,
            lang.t("social-age")
        )
    }
}

type Response = Result<Vec<(Metric, Count)>, Error>;

struct Job {
    rx: mpsc::Receiver<Response>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Feed {
    pub report: bool,
    readings: Vec<Reading>,
    pub save_on_success: bool,
    pub credentials: Credentials,
    pub error: Option<Error>,
    pub reading: Option<Reading>,
    identity: Option<Profile>,
    job: Option<Job>,
    due: Option<Instant>,
}

fn read_file(profile: &Profile, path: PathBuf) -> Response {
    let file = std::fs::File::open(path).map_err(|_| Error::File)?;
    let meta = file.metadata().map_err(|_| Error::File)?;
    const LIMIT: u64 = 16 * 1024 * 1024;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(Error::File);
    }
    let mut bytes = vec![];
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::File)?;
    profile
        .saved_instagram(&bytes)
        .map(|value| vec![(profile.metric, value)])
}

impl Feed {
    pub fn ready(&self) -> bool {
        self.reading.is_some()
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn cancel(&mut self) {
        self.report = false;
        self.save_on_success = false;
        if let Some(job) = &self.job {
            job.cancelled.store(true, Ordering::Relaxed);
        }
        self.due = None;
        self.error = None;
    }

    pub fn sync(&mut self, entry: &mut Entry, credentials_changed: bool) -> bool {
        let profile = entry.profile.normalized();
        if self.identity.as_ref() == Some(&profile) && !credentials_changed {
            return false;
        }
        self.cancel();
        if let Some(previous) = &self.identity {
            entry.auto = false;
            if previous.source != profile.source {
                self.credentials = Credentials::default();
            }
        }
        if self.identity.is_none() {
            self.readings = std::mem::take(&mut entry.previous);
            self.readings.extend(entry.cache.take());
        }
        let anonymous = profile.platform == Platform::TikTok && profile.username.is_empty();
        self.readings.retain(|r| {
            let metric = r.profile.metric;
            profile.platform.metrics().contains(&metric)
                && r.profile
                    == (Profile {
                        metric,
                        ..profile.clone()
                    })
                && (!r.count.approximate || metric == Metric::Subscribers)
                && !(anonymous && (credentials_changed || self.identity.is_none()))
        });
        self.cache(entry, &profile);
        self.identity = Some(profile);
        true
    }

    fn cache(&mut self, entry: &mut Entry, profile: &Profile) {
        self.reading = self
            .readings
            .iter()
            .find(|r| r.profile == *profile)
            .cloned();
        entry.cache = None;
        entry.previous.clear();
        if profile.platform != Platform::TikTok || !profile.username.is_empty() {
            entry.cache = self.reading.clone();
            entry.previous.extend(
                self.readings
                    .iter()
                    .filter(|r| r.profile != *profile)
                    .cloned(),
            );
        }
    }

    pub fn publish(&self, counters: &pixel_sources::Counters, entry: &Entry) {
        let platform = entry.profile.platform;
        counters.hide_variable_marker(platform.name(), entry.hide_estimate());
        counters.set(platform.name(), self.value());
        for &metric in platform.metrics() {
            let value = self
                .readings
                .iter()
                .find(|r| r.profile.metric == metric)
                .map(|r| (r.count.value, r.count.approximate));
            counters.set_metric(platform.name(), metric.id(), value);
        }
    }

    pub fn value(&self) -> Option<(u64, bool)> {
        self.reading
            .as_ref()
            .map(|r| (r.count.value, r.count.approximate))
    }

    pub fn start(&mut self, entry: &Entry, file: Option<PathBuf>) {
        if self.busy() {
            return;
        }
        let profile = entry.profile.normalized();
        self.due = Some(Instant::now() + profile.source.interval());
        if let Err(e) = profile.validate(&self.credentials) {
            self.error = Some(e);
            return;
        }
        let credentials = self.credentials.clone();
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        self.error = None;
        if std::thread::Builder::new()
            .name("social".into())
            .spawn(move || {
                let result = match file {
                    Some(path) => read_file(&profile, path),
                    None => profile.fetch_metrics(&credentials, || flag.load(Ordering::Relaxed)),
                };
                let _ = tx.send(result);
            })
            .is_err()
        {
            self.error = Some(Error::Unavailable);
            return;
        }
        self.job = Some(Job { rx, cancelled });
    }

    fn finish(&mut self, entry: &mut Entry, result: Response) -> bool {
        let profile = entry.profile.normalized();
        self.due = Some(Instant::now() + profile.source.interval());
        match result {
            Err(e) => {
                self.error = Some(e);
                false
            }
            Ok(values) => {
                self.error = None;
                for (metric, count) in values {
                    self.readings.retain(|r| r.profile.metric != metric);
                    self.readings.push(Reading {
                        profile: Profile {
                            metric,
                            ..profile.clone()
                        },
                        count,
                        updated: now(),
                    });
                }
                self.cache(entry, &profile);
                true
            }
        }
    }

    fn receive(&mut self, entry: &mut Entry) -> bool {
        let Some(job) = &self.job else {
            return false;
        };
        let result = match job.rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Disconnected) => Err(Error::Network),
            Err(mpsc::TryRecvError::Empty) => return false,
        };
        let cancelled = job.cancelled.load(Ordering::Relaxed);
        self.job = None;
        !cancelled
            && self.identity.as_ref() == Some(&entry.profile.normalized())
            && self.finish(entry, result)
    }

    pub fn poll(&mut self, entry: &mut Entry, ctx: &egui::Context) -> bool {
        let changed = self.receive(entry);
        if entry.auto
            && !entry.local_file
            && !self.busy()
            && self.due.is_none_or(|t| t <= Instant::now())
        {
            self.start(entry, None);
        }
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(150));
        } else if entry.auto
            && let Some(due) = self.due
        {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Feed, Entry) {
        let mut feed = Feed::default();
        let mut entry = Entry::new(Platform::Instagram);
        entry.profile.username = "Demo".into();
        feed.sync(&mut entry, false);
        feed.finish(
            &mut entry,
            Ok(vec![(
                Metric::Followers,
                Count {
                    value: 73,
                    approximate: false,
                },
            )]),
        );
        (feed, entry)
    }

    #[test]
    fn rounded_instagram_refresh_preserves_the_exact_count_and_its_timestamp() {
        let (mut feed, mut entry) = setup();
        let prior = entry.cache.clone();
        let html = br#"<meta property="og:description" content="45K Followers, 1,419 Following, 412 Posts - Name (@demo)">"#;
        let result = entry
            .profile
            .normalized()
            .saved_instagram(html)
            .map(|count| vec![(Metric::Followers, count)]);
        assert!(!feed.finish(&mut entry, result));
        assert_eq!(feed.error, Some(Error::Rounded));
        assert_eq!(feed.reading, prior);
        assert_eq!(entry.cache, prior);
        let mut restored: Entry = ron::from_str(&ron::to_string(&entry).unwrap()).unwrap();
        let mut feed = Feed::default();
        feed.sync(&mut restored, false);
        assert_eq!(feed.value(), Some((73, false)));
    }

    #[test]
    fn estimate_marker_changes_without_losing_cached_precision_or_refreshing() -> anyhow::Result<()>
    {
        let mut feed = Feed::default();
        let mut entry = Entry::new(Platform::YouTube);
        entry.profile.username = "Demo".into();
        feed.sync(&mut entry, false);
        feed.finish(
            &mut entry,
            Ok(vec![(
                Metric::Subscribers,
                Count {
                    value: 3090,
                    approximate: true,
                },
            )]),
        );
        let lang = I18n::new(crate::i18n::Language::English);
        let counters = pixel_sources::Counters::default();
        let mut registry = pixel_core::Registry::default();
        counters.register(&mut registry)?;
        let text = registry
            .variables
            .compile("{social.youtube}/{social.youtube_subscribers}");
        feed.publish(&counters, &entry);
        assert_eq!(text.render(32), "~3090/~3090");
        for (hide, expected) in [(true, "3090"), (false, "~3090")] {
            entry.style["hide_estimate"] = hide.into();
            feed.publish(&counters, &entry);
            assert_eq!(text.render(32), format!("{expected}/{expected}"));
            entry = ron::from_str(&ron::to_string(&entry)?)?;
            feed = Feed::default();
            feed.sync(&mut entry, false);
            feed.publish(&counters, &entry);
            assert_eq!(feed.value(), Some((3090, true)));
            assert!(
                feed.reading
                    .as_ref()
                    .unwrap()
                    .status(&lang, entry.hide_estimate())
                    .starts_with(expected)
            );
            assert_eq!(text.render(32), format!("{expected}/{expected}"));
            assert_eq!(
                entry.scene(registry.get("social").unwrap()).layers[0].settings["hide_estimate"],
                hide
            );
        }
        Ok(())
    }

    #[test]
    fn partial_refresh_and_rate_limit_keep_each_metric_only_for_the_same_handle() {
        let (mut feed, mut entry) = setup();
        let count = |value| Count {
            value,
            approximate: false,
        };
        feed.finish(
            &mut entry,
            Ok(vec![
                (Metric::Following, count(21)),
                (Metric::Posts, count(0)),
            ]),
        );
        assert!(!feed.finish(&mut entry, Err(Error::Network)));
        let mut entry: Entry = ron::from_str(&ron::to_string(&entry).unwrap()).unwrap();
        let mut feed = Feed::default();
        let counters = pixel_sources::Counters::default();
        let mut registry = pixel_core::Registry::default();
        counters.register(&mut registry).unwrap();
        let text = registry
            .variables
            .compile("{social.instagram}/{social.instagram_following}/{social.instagram_posts}");
        entry.profile.username = "@DEMO".into();
        feed.sync(&mut entry, false);
        feed.publish(&counters, &entry);
        assert_eq!(text.render(32), "73/21/0");
        entry.profile.metric = Metric::Following;
        feed.sync(&mut entry, false);
        assert_eq!(feed.value(), Some((21, false)));
        entry.profile.username = "other".into();
        feed.sync(&mut entry, false);
        feed.publish(&counters, &entry);
        assert!(entry.previous.is_empty() && entry.cache.is_none());
        assert_eq!(text.render(32), "//");
    }

    #[test]
    fn editing_a_draft_keeps_the_live_counter_until_applied() {
        let (mut feed, mut entry) = setup();
        entry.auto = true;
        let mut draft = Draft::new(&entry, &feed);
        draft.profile.username = "other".into();
        draft.profile.metric = Metric::Following;
        assert!(!feed.sync(&mut entry, false));
        assert_eq!(feed.value(), Some((73, false)));
        assert!(entry.auto);
        assert!(draft.apply(&mut entry, &mut feed));
        assert_eq!(feed.value(), None);
        assert!(!entry.auto);
        assert_eq!(entry.profile.username, "other");
    }

    #[test]
    fn failure_keeps_last_good_across_restart_but_account_or_metric_change_clears_it() {
        let (mut feed, mut entry) = setup();
        feed.finish(&mut entry, Err(Error::Network));
        assert_eq!(feed.value(), Some((73, false)));
        let mut restored: Entry = ron::from_str(&ron::to_string(&entry).unwrap()).unwrap();
        restored.profile.username = "@DEMO".into();
        let mut feed = Feed::default();
        feed.sync(&mut restored, false);
        assert_eq!(feed.value(), Some((73, false)));
        restored.profile.metric = Metric::Following;
        feed.sync(&mut restored, false);
        assert_eq!(feed.value(), None);
        entry.profile.username = "other".into();
        feed.sync(&mut entry, false);
        assert!(entry.cache.is_none());
    }

    #[test]
    fn saved_html_read_runs_in_worker_and_network_refresh_stays_off() {
        let (mut feed, mut entry) = setup();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.html");
        std::fs::write(
            &path,
            r#"<a href="/demo/followers/"><span title="332"></span></a>"#,
        )
        .unwrap();
        feed.start(&entry, Some(path));
        let deadline = Instant::now() + Duration::from_secs(5);
        while feed.busy() && Instant::now() < deadline {
            feed.receive(&mut entry);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(feed.value(), Some((332, false)));
        assert!(!entry.auto && !feed.busy());
        assert!(feed.due.unwrap() > Instant::now() + Duration::from_secs(290));
    }

    #[test]
    fn stop_and_edit_discard_completed_old_requests() {
        for edit in [true, false] {
            let (mut feed, mut entry) = setup();
            let (tx, rx) = mpsc::channel();
            feed.job = Some(Job {
                rx,
                cancelled: Arc::default(),
            });
            tx.send(Ok(vec![(
                Metric::Followers,
                Count {
                    value: 555,
                    approximate: false,
                },
            )]))
            .unwrap();
            if edit {
                entry.profile.username = "other".into();
                feed.sync(&mut entry, false);
                assert!(!feed.ready());
            } else {
                feed.cancel();
            }
            assert!(!feed.receive(&mut entry));
            assert_eq!(feed.value(), (!edit).then_some((73, false)));
        }
    }

    #[test]
    fn token_only_counts_and_credentials_never_survive_session_or_token_change() {
        let mut entry = Entry::new(Platform::TikTok);
        entry.profile.source = Source::Official;
        let mut feed = Feed::default();
        feed.credentials.token = "secret".into();
        feed.sync(&mut entry, true);
        feed.finish(
            &mut entry,
            Ok(vec![(
                Metric::Followers,
                Count {
                    value: 12345,
                    approximate: false,
                },
            )]),
        );
        assert_eq!(feed.value(), Some((12345, false)));
        let saved = ron::to_string(&entry).unwrap();
        assert!(!saved.contains("secret") && !saved.contains("12345"));
        feed.credentials.token = "other".into();
        feed.sync(&mut entry, true);
        assert_eq!(feed.value(), None);
    }
}
