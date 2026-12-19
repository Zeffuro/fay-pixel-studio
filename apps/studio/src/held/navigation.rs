use super::{Editor, Held, Request, Ui};
use crate::{Project, inspector::arrow};

impl Held {
    fn adjacent(&self, doc: &Project, playing: Option<&str>, forward: bool) -> Option<String> {
        let ids = doc.scene_ids();
        let base = if self.active() {
            self.scene_id()
        } else {
            playing
        };
        let index = base.and_then(|id| ids.iter().position(|&s| s == id));
        let target = match (index, forward) {
            (None, true) => ids.first()?,
            (None, false) | (Some(0), false) => ids.last()?,
            (Some(i), false) => ids.get(i - 1)?,
            (Some(i), true) => ids.get((i + 1) % ids.len())?,
        };
        Some((*target).to_owned())
    }
}

impl Editor {
    fn adjacent_scene(&self, forward: bool) -> Option<String> {
        let base = if self.snapshot.playing {
            self.running.playing_id(self.snapshot.index)
        } else {
            self.scene_id()
        };
        self.held.adjacent(&self.doc, base, forward)
    }

    pub fn step_scene(&mut self, forward: bool) -> bool {
        let Some(id) = self.adjacent_scene(forward) else {
            return false;
        };
        if self.busy() || self.snapshot.paused {
            return false;
        }
        self.message.clear();
        self.present(Request {
            scene: self.doc.scenes[&id].clone(),
            id: Some(id),
        });
        self.message.is_empty()
    }

    pub(super) fn scene_arrows(&mut self, ui: &mut Ui) {
        ui.add_enabled_ui(!self.busy() && !self.snapshot.paused, |ui| {
            for (forward, direction, key) in [
                (false, -1., "deck-previous-scene"),
                (true, 1., "deck-next-scene"),
            ] {
                let Some(id) = self.adjacent_scene(forward) else {
                    continue;
                };
                let hint = format!("{}\n{}", self.lang.t(key), self.doc.scenes[&id].name);
                if arrow(ui, direction, &hint) && self.step_scene(forward) {
                    self.select_library(id);
                    self.output = true;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Layer, Registry, Scene};
    use pixel_show::playback::Playback;

    #[test]
    fn step_uses_library_order_and_the_last_requested_scene_even_before_the_next_frame()
    -> anyhow::Result<()> {
        let mut held = Held::default();
        let mut doc = Project::default();
        assert_eq!(held.adjacent(&doc, None, true), None);
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let mut player = Playback::new(registry.into());
        let make = |name: &str| Scene {
            name: name.into(),
            layers: vec![Layer::new("clock", serde_json::json!({}))],
        };
        let a = doc.insert_scene(make("a"));
        assert_eq!(held.adjacent(&doc, Some(&a), true), Some(a.clone()));
        let b = doc.insert_scene(make("b"));
        let c = doc.insert_scene(make("c"));
        doc.scene_order = vec![b.clone(), a.clone(), c.clone()];
        let playlist = doc.playlist().clone();
        assert_eq!(held.adjacent(&doc, Some(&b), false), Some(c.clone()));
        assert_eq!(held.adjacent(&doc, Some(&c), true), Some(b.clone()));
        let handle = player.play_scene(doc.clone(), make("Quick"), vec![])?;
        held.attach(
            handle,
            Request {
                scene: make("Quick"),
                id: None,
            },
        );
        assert_eq!(held.direct_kind(), Some("clock"));
        assert!(!held.direct_eq());
        for expected in [&b, &a, &c, &b] {
            let id = held.adjacent(&doc, Some(&a), true).unwrap();
            assert_eq!(&id, expected);
            assert!(held.show(
                &player,
                player.status().playback_id,
                Request {
                    scene: doc.scenes[&id].clone(),
                    id: Some(id)
                }
            ));
        }
        doc.scenes.remove(&b);
        held.detach_missing(&doc);
        assert_eq!(held.adjacent(&doc, Some(&a), false), Some(c));
        assert_eq!(doc.playlist(), &playlist);
        held.stop();
        player.shutdown(true);
        Ok(())
    }
}
