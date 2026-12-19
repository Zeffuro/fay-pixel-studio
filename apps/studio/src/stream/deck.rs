use super::{
    Alerts, Editor, I18n, Kind, Provider, default_rule,
    rules::{key, kinds, provider, route},
};

fn samples() -> impl Iterator<Item = (Provider, Kind)> {
    super::window::PROVIDERS
        .into_iter()
        .filter(|&source| source != Provider::Chat)
        .flat_map(|source| kinds(source).iter().map(move |&kind| (source, kind)))
}

impl Alerts {
    pub fn armed(&self) -> bool {
        self.armed
    }

    pub fn deck_targets(lang: &I18n) -> Vec<(String, String)> {
        samples()
            .map(|(source, kind)| {
                let label = lang.t(&format!("stream-{}", key(kind)));
                (
                    route(source, kind),
                    format!("{} / {label}", provider(source)),
                )
            })
            .collect()
    }
}

impl Editor {
    pub fn deck_alert(&mut self, action: &str, item: &str) -> bool {
        let state = &mut self.stream;
        let s = &self.snapshot;
        match action {
            "alerts-toggle" => state.set_armed(!state.armed),
            "skip-alert" => state.stop_stream_alerts(),
            "test-alert"
                if s.playing
                    && !s.paused
                    && !s.uploading
                    && (s.event.is_none() || s.live_scene) =>
            {
                let Some((source, kind)) =
                    samples().find(|&(source, kind)| route(source, kind) == item)
                else {
                    return false;
                };
                let e = pixel_stream::sample(source, kind);
                let rule = state
                    .rules
                    .entry(item.into())
                    .or_insert_with(|| default_rule(&self.lang, kind));
                let size = self.doc.wall().map(|w| w.size()).unwrap_or((64, 16));
                let Some((alert, _)) = rule.prepare(
                    &e,
                    &self.registry,
                    &mut state.emotes,
                    size,
                    self.live_match.options.icons(),
                ) else {
                    return false;
                };
                state.dispatch(&e, alert, &self.player, s.playback_id);
                return state.notice == "stream-queued";
            }
            _ => return false,
        }
        true
    }
}
