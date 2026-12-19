use pixel_core::{Control, Field};
use pixel_sources::Counters;
use serde_json::Value;

fn choices(settings: &Value) -> &'static [(&'static str, &'static str)] {
    Counters::metrics(settings["platform"].as_str().unwrap_or("YouTube"))
}

pub(super) fn field(field: &Field, settings: &Value) -> Field {
    Field {
        key: field.key,
        title: field.title,
        kind: Control::Choice(choices(settings)),
    }
}

pub(super) fn specific(settings: &Value) -> bool {
    choices(settings)
        .iter()
        .any(|&(id, _)| !id.is_empty() && settings["metric"] == id)
}

pub(super) fn update_metric(settings: &mut Value) {
    if !specific(settings) {
        settings["metric"] = "".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_stream::social::Platform;

    #[test]
    fn metric_choices_match_each_provider_including_the_shared_default() {
        for platform in Platform::ALL {
            let options = Counters::metrics(platform.name());
            assert_eq!(options[0], ("", "sources-social-current"));
            assert!(
                options[1..]
                    .iter()
                    .map(|&(id, _)| id)
                    .eq(platform.metrics().iter().map(|m| m.id()))
            );
        }
    }

    #[test]
    fn platform_change_keeps_compatible_explicit_metrics_and_resets_unsupported_ones() {
        let mut settings = serde_json::json!({"platform": "TikTok", "metric": "videos"});
        assert!(specific(&settings));
        settings["platform"] = "YouTube".into();
        update_metric(&mut settings);
        assert_eq!(settings["metric"], "videos");
        settings["platform"] = "Instagram".into();
        update_metric(&mut settings);
        assert_eq!(settings["metric"], "");
        assert!(!specific(&settings));
        assert!(!specific(&serde_json::json!({"platform": "Twitch"})));
    }
}
