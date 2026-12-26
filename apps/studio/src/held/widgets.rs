use super::{Held, Request, Scene, Ui};
use crate::{i18n::I18n, settings::BOARD_MODES};

impl Request {
    pub(super) fn is_widget(&self) -> bool {
        let [layer] = self.scene.layers.as_slice() else {
            return false;
        };
        self.id.is_none()
            && (crate::music::is_widget(layer)
                || layer.kind == "social"
                || BOARD_MODES.contains(&layer.kind.as_str()))
    }
}

impl Held {
    pub fn live_edits(&mut self, ui: &mut Ui, lang: &I18n) {
        if let Some(s) = self.0.as_mut()
            && ui
                .checkbox(&mut s.auto, lang.t("live-edits"))
                .on_hover_text(lang.t("live-edits-hint"))
                .changed()
        {
            s.draft = None;
        }
    }

    pub fn matches_widget(&self, scene: &Scene) -> bool {
        let Some(s) = self.current().filter(|s| s.request.is_widget()) else {
            return false;
        };
        let [candidate] = scene.layers.as_slice() else {
            return false;
        };
        let current = &s.request.scene.layers[0];
        candidate.kind == current.kind
            && (current.kind != "social"
                || current.settings["platform"] == candidate.settings["platform"])
    }

    pub fn widget_current(&self, scene: &Scene) -> bool {
        self.current()
            .is_some_and(|s| s.request.scene.same_content(scene))
    }

    pub fn sync_widget(&mut self, scene: &Scene) {
        if self.matches_widget(scene)
            && let Some(s) = self.0.as_mut()
            && s.auto
            && !s.request.scene.same_content(scene)
        {
            s.handle.update(scene.clone());
            s.request.scene = scene.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Layer, Registry};
    use pixel_show::{Project, playback::Playback};
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn only_the_held_widget_follows_live_edits() -> anyhow::Result<()> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        pixel_sources::Counters::default().register(&mut registry)?;
        let player = Playback::new(Arc::new(registry));
        let lamp = |n| Scene {
            name: "Lamp".into(),
            layers: vec![Layer::new("lamp", json!({"brightness": n}))],
        };
        let social = |name: &str| Scene {
            name: name.into(),
            layers: vec![Layer::new("social", json!({"platform": name}))],
        };
        let mut held = Held::default();
        let handle = player.play_scene(Project::default(), lamp(40), vec![])?;
        held.attach(
            handle,
            Request {
                id: None,
                scene: lamp(40),
            },
        );
        held.sync_widget(&lamp(80));
        assert!(held.widget_current(&lamp(40)));
        held.0.as_mut().unwrap().auto = true;
        held.sync_widget(&lamp(80));
        held.sync_widget(&social("Twitch"));
        assert!(held.widget_current(&lamp(80)));
        let id = player.status().playback_id;
        assert!(held.show(
            &player,
            id,
            Request {
                id: None,
                scene: social("Twitch")
            }
        ));
        assert!(held.current().unwrap().auto);
        held.sync_widget(&social("YouTube"));
        assert!(held.widget_current(&social("Twitch")));
        let mut next = social("Twitch");
        next.layers[0].settings["size"] = 10.into();
        held.sync_widget(&next);
        assert!(held.widget_current(&next));
        assert!(held.show(
            &player,
            id,
            Request {
                id: Some("saved".into()),
                scene: lamp(20)
            }
        ));
        assert!(!held.current().unwrap().auto);
        held.sync_widget(&lamp(95));
        assert!(held.widget_current(&lamp(20)));
        held.stop();
        assert!(!held.matches_widget(&lamp(20)));
        Ok(())
    }
}
