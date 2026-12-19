use super::{Style, kinds};
use crate::football::{
    feed::{Options, typeface::BannerType},
    prematch,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Message {
    label: String,
    extra: String,
    template: String,
    color: Option<[u8; 3]>,
    font: Option<BannerType>,
}

impl From<&Style> for Message {
    fn from(style: &Style) -> Self {
        Self {
            label: style.label.clone(),
            extra: style.extra.clone(),
            template: style.template.clone(),
            color: style.banner_color,
            font: style.font,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct MatchMessages {
    prematch: prematch::Styles,
    events: BTreeMap<String, Message>,
}

impl MatchMessages {
    pub(crate) fn capture(options: &Options) -> Self {
        let styles = &options.commentary.symbols;
        let events = kinds()
            .filter_map(|key| Some((key.to_owned(), Message::from(styles.0.get(key)?))))
            .filter(|(key, msg)| key == "scored_penalty" || *msg != Message::default())
            .collect();
        Self {
            prematch: options.prematch.clone(),
            events,
        }
    }

    pub(crate) fn recolor(&mut self, color: [u8; 3], accent: [u8; 3]) {
        self.prematch.recolor(color, accent);
        for key in kinds() {
            if key == "scored_penalty" && !self.events.contains_key(key) {
                continue;
            }
            let msg = self.events.entry(key.into()).or_default();
            msg.color = Some(color);
            if let Some(font) = &mut msg.font {
                font.use_tiny5();
            }
        }
    }

    pub(crate) fn apply(&self, options: &mut Options, wording: bool) {
        options.prematch.restore(&self.prematch, wording);
        let styles = &mut options.commentary.symbols;
        // A penalty without an override follows the goal, including its artwork and pacing.
        let penalty = styles.style("scored_penalty").cloned().unwrap_or_default();
        for key in kinds() {
            let is_penalty = key == "scored_penalty";
            let independent =
                is_penalty && (styles.0.contains_key(key) || self.events.contains_key(key));
            let mut current = if is_penalty {
                penalty.clone()
            } else {
                styles.0.get(key).cloned().unwrap_or_default()
            };
            let saved = self
                .events
                .get(key)
                .or_else(|| {
                    if is_penalty {
                        self.events.get("goal")
                    } else {
                        None
                    }
                })
                .cloned()
                .unwrap_or_default();
            current.font = saved.font;
            current.banner_color = saved.color;
            if wording {
                current.template = saved.template;
                current.label = saved.label;
                current.extra = saved.extra;
            }
            let default = if is_penalty {
                styles.0.get("goal").cloned().unwrap_or_default()
            } else {
                Style::default()
            };
            if !independent && current == default {
                styles.0.remove(key);
            } else {
                styles.0.insert(key.into(), current);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resetting_penalty_colors_preserves_independent_artwork_and_timing() {
        let mut options = Options::default();
        let saved = MatchMessages::capture(&options);
        let styles = &mut options.commentary.symbols.0;
        styles.insert(
            "scored_penalty".into(),
            Style {
                banner_color: Some([10, 20, 30]),
                ..Default::default()
            },
        );
        saved.apply(&mut options, false);
        let styles = &mut options.commentary.symbols;
        styles.0.insert(
            "goal".into(),
            Style {
                template: "Goal!".into(),
                speed: Some(51),
                icon: Some([12; 7]),
                ..Default::default()
            },
        );
        assert_eq!(styles.style("scored_penalty"), Some(&Style::default()));
        saved.apply(&mut options, false);
        assert_eq!(
            options.commentary.symbols.style("scored_penalty"),
            Some(&Style::default())
        );
    }
}
