use super::{Editor, Entry, Feed, Metric, Platform, Vault, message};
use serde_json::Value;

fn applied(entry: &Entry, feed: &Feed, metric: Option<Metric>) -> Result<Entry, &'static str> {
    if entry.local_file {
        return Err("social-local");
    }
    if feed.busy() {
        return Err("social-updating");
    }
    let mut request = entry.clone();
    if let Some(metric) = metric {
        request.profile.metric = metric;
    }
    request
        .profile
        .normalized()
        .validate(&feed.credentials)
        .map_err(message)?;
    Ok(request)
}

impl Editor {
    fn request_social(&mut self, i: usize, metric: Option<Metric>) -> Result<(), &'static str> {
        let entry = &self.settings.defaults.social.0[i];
        let feed = &mut self.social.feeds[i];
        if !self.social.restored[i]
            || Vault::find(
                &mut self.social.vaults,
                entry.profile.platform,
                entry.profile.source,
            )
            .is_some_and(|v| v.busy())
        {
            return Err("social-updating");
        }
        let request = applied(entry, feed, metric)?;
        feed.start(&request, None);
        if let Some(error) = feed.error {
            return Err(message(error));
        }
        feed.report = true;
        Ok(())
    }

    pub(crate) fn refresh_socials(&mut self) {
        let started = (0..Platform::ALL.len())
            .filter(|&i| self.request_social(i, None).is_ok())
            .count();
        self.message = if started == 0 {
            self.lang.t("social-inactive")
        } else {
            format!("{} ({started})", self.lang.t("social-updating"))
        };
    }

    pub(crate) fn refresh_metric(&mut self, settings: &Value) {
        let name = settings["platform"].as_str().unwrap_or("YouTube");
        let Some(i) = Platform::ALL.iter().position(|p| p.name() == name) else {
            return;
        };
        let metric = Platform::ALL[i]
            .metrics()
            .iter()
            .find(|m| settings["metric"] == m.id())
            .copied();
        let key = self
            .request_social(i, metric)
            .err()
            .unwrap_or("social-updating");
        self.message = format!("{name}  {}", self.lang.t(key));
    }
}

#[test]
fn refresh_uses_selected_metric_without_changing_shared_or_contacting_local_accounts() {
    let feed = Feed::default();
    let mut entry = Entry::new(Platform::TikTok);
    assert!(applied(&entry, &feed, None).is_err());
    entry.profile.username = "example".into();
    let request = applied(&entry, &feed, Some(Metric::Likes)).unwrap();
    assert_eq!(request.profile.metric, Metric::Likes);
    assert_eq!(entry.profile.metric, Metric::Followers);
    entry.local_file = true;
    assert_eq!(applied(&entry, &feed, None).unwrap_err(), "social-local");
}
