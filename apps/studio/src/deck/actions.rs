use super::{ACTIONS, Command, server::Event};
use crate::{Editor, I18n, Project, held::Request, preview::Timeline, stream::Alerts, tray::Tray};
use eframe::egui::Context;
use pixel_core::Scene;
use pixel_timeline::{Playlist, Target};

pub(super) fn targets(doc: &Project, action: &str, lang: &I18n) -> Vec<(String, String)> {
    match action {
        "playlist" => doc
            .playlists
            .iter()
            .filter(|(_, l)| !l.items.is_empty())
            .map(|(name, _)| (name.clone(), name.clone()))
            .collect(),
        "scene" => doc
            .scene_ids()
            .into_iter()
            .map(|id| {
                let name = &doc.scenes[id].name;
                (format!("{id} / {name}"), format!("{name} ({id})"))
            })
            .collect(),
        "cue" => doc
            .playlists
            .iter()
            .flat_map(|(name, list)| {
                list.items.iter().enumerate().map(move |(i, cue)| {
                    let key = format!("{name} / {}", i + 1);
                    let label = match &cue.target {
                        Target::Scene(id) => doc.scenes.get(id).map(|s| &s.name).unwrap_or(id),
                        Target::Playlist(name) => name,
                    };
                    (key.clone(), format!("{key} ({label})"))
                })
            })
            .collect(),
        "test-alert" => Alerts::deck_targets(lang),
        "social" => crate::social::targets(),
        _ => vec![],
    }
}

pub(super) fn program(doc: &Project, command: &Command) -> Option<Project> {
    let mut result = doc.clone();
    match command.action {
        "playlist" => {
            doc.playlists.get(&command.item)?;
            result.selected.clone_from(&command.item);
        }
        "cue" => {
            let (list, number) = command.item.rsplit_once(" / ")?;
            let index = number.parse::<usize>().ok()?.checked_sub(1)?;
            let cue = doc.playlists.get(list)?.items.get(index)?.clone();
            result.selected = list.to_owned();
            *result.playlist_mut() = Playlist {
                items: vec![cue],
                ..Default::default()
            };
        }
        "program-start" | "connect" | "resume-program" => {}
        _ => return None,
    }
    (!result.sequence().ok()?.items().is_empty()).then_some(result)
}

impl Editor {
    pub fn poll_deck(&mut self, ctx: &Context, tray: &Tray) {
        let Some(event) = self.deck.server.as_ref().and_then(super::Server::next) else {
            return;
        };
        let (command, reply) = match event {
            Event::Website(command, _) => (command, None),
            Event::Run(command, reply) => (command, Some(reply)),
            Event::Preview(item, reply) => {
                self.deck.preview(&self.doc, &self.registry, &item, reply);
                return;
            }
            Event::State(reply) => {
                let _ = reply.try_send(super::server::Toggles {
                    football: self.live_match.options.enabled,
                    alerts: self.stream.armed(),
                });
                return;
            }
            Event::Targets(action, reply) => {
                let _ = reply.try_send(targets(&self.doc, action, &self.lang));
                return;
            }
        };
        let success = if command.action == "show-app" {
            tray.show();
            true
        } else {
            !self.closing && self.pending.is_none() && self.run_deck(&command)
        };
        self.deck.last = ACTIONS
            .iter()
            .find(|(id, _)| *id == command.action)
            .map(|(_, key)| (*key, success));
        if let Some(reply) = reply {
            let _ = reply.try_send(success);
        }
        ctx.request_repaint();
    }

    fn run_deck(&mut self, command: &Command) -> bool {
        let status = &self.snapshot;
        let transport =
            status.playing && !self.held.active() && !self.busy() && status.schedule_pending == 0;
        let show = !self.busy() && !status.paused;
        match command.action {
            "program-stop" | "black" | "disconnect" => {
                self.scheduler.stop_waiting();
                self.stream.cancel_pending_output();
                if self.connecting() {
                    self.devices.cancel();
                }
                self.player.stop();
            }
            "pause" if transport && !status.paused => self.player.pause(),
            "resume" if transport && status.paused => self.player.resume(),
            "next" if transport => self.player.next(),
            "resume-program" if status.schedule_pending > 0 => self.cancel_inserts(),
            "resume-program" if self.held.active() && !self.held.standalone() => self.held.stop(),
            "resume-program" if self.live_match.automatic_active() => {
                self.live_match.dismiss_match()
            }
            "schedule-stop" => self.stop_schedule(),
            "rotation-start" if !self.doc.schedule.base.is_empty() && !self.busy() => {
                return status.schedule_pending == 0
                    && (status.event.is_none() || status.live_scene)
                    && self.start_rotation();
            }
            "program-start" | "connect" | "playlist" | "cue" | "resume-program" if !self.busy() => {
                let display = match command.action {
                    "connect" if !self.has_display() || self.devices.live => return false,
                    "connect" => true,
                    _ if status.playing => self.devices.live,
                    _ => self.has_display(),
                };
                let Some(project) = program(&self.doc, command) else {
                    return false;
                };
                if display {
                    if matches!(command.action, "playlist" | "cue") {
                        return self.play_temporary(project);
                    }
                    if !self.led_ready() {
                        return false;
                    }
                    self.request_playlist();
                } else {
                    let running = Timeline::new(&project);
                    if let Err(e) = self.player.play(project, vec![]) {
                        self.message = e.to_string();
                        return false;
                    }
                    self.running = running;
                    self.output = true;
                }
            }
            "previous-scene" | "next-scene" if show => {
                return self.step_scene(command.action == "next-scene");
            }
            "twitch-chat" => return self.connect_public_chat(),
            "weather-refresh" => return self.refresh_weather(),
            "social" if show => return self.show_social(&command.item),
            "formations" | "lineups" if show => {
                return self.show_lineup(command.action == "lineups");
            }
            "clock" | "date" | "weather" | "lamp" | "alarm" | "brightness-up"
            | "brightness-down" | "warmer" | "cooler"
                if show =>
            {
                return self.show_board(command.action);
            }
            "scene" if show => {
                let Some((id, scene)) = super::find_scene(&self.doc, &command.item) else {
                    return false;
                };
                return self.present_deck(Request {
                    scene: scene.clone(),
                    id: Some(id.clone()),
                });
            }
            "eq" if show && self.audio.can_show() => {
                let scene = Scene {
                    name: self.lang.t("audio-title"),
                    layers: vec![self.audio.layer()],
                };
                return self.present_deck(Request { scene, id: None });
            }
            "eq-stop" if self.held.direct_eq() => self.held.stop(),
            "football-toggle" => {
                self.live_match.options.enabled = !self.live_match.options.enabled;
                self.live_match.apply();
            }
            "scoreboard" | "repeat-goal" if show && status.playing && !status.uploading => {
                return self
                    .live_match
                    .deck_alert(status, command.action == "repeat-goal");
            }
            "alerts-toggle" | "skip-alert" | "test-alert" => {
                return self.deck_alert(command.action, &command.item);
            }
            _ => return false,
        }
        true
    }

    fn present_deck(&mut self, request: Request) -> bool {
        self.message.clear();
        self.present(request);
        self.message.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use pixel_timeline::Cue;

    #[test]
    fn named_nested_cues_keep_their_duration_and_invalid_positions_do_not_fall_back() {
        let mut doc = Project::default();
        doc.add_scene(
            Scene {
                name: "One".into(),
                layers: vec![],
            },
            5_000,
        );
        doc.playlists.insert(
            "Nested".into(),
            Playlist {
                items: vec![Cue {
                    target: Target::Playlist("Main".into()),
                    duration_ms: 2_000,
                }],
                looped: true,
                ..Default::default()
            },
        );
        let cue = |id: &str| Command {
            action: "cue",
            item: id.into(),
        };
        let selected = program(&doc, &cue("Nested / 1")).unwrap();
        assert_eq!(selected.sequence().unwrap().duration_ms(), 2_000);
        assert!(!selected.playlist().looped);
        let list = Command {
            action: "playlist",
            item: "Nested".into(),
        };
        assert!(program(&doc, &list).unwrap().playlist().looped);
        for id in [
            "Nested",
            "Nested / 0",
            "Nested / 2",
            "Nested / -1",
            "Unknown / 1",
        ] {
            assert!(program(&doc, &cue(id)).is_none());
        }
        assert_eq!(doc.selected, "Main");
    }

    #[test]
    fn every_button_and_provider_target_has_a_translated_label_and_unique_url() {
        let mut doc = Project::default();
        doc.add_scene(
            Scene {
                name: "Café".into(),
                layers: vec![],
            },
            5_000,
        );
        for language in Language::ALL {
            let lang = I18n::new(language);
            let mut ids = std::collections::BTreeSet::new();
            for &(action, label) in ACTIONS {
                assert!(ids.insert(action));
                assert_ne!(lang.t(label), label);
                let options = targets(&doc, action, &lang);
                assert_eq!(!options.is_empty(), crate::deck::named(action));
                let mut seen = std::collections::BTreeSet::new();
                for (id, label) in options {
                    assert!(!label.contains("stream-"));
                    assert!(crate::deck::server::button(action, &id).is_some());
                    assert!(seen.insert(id));
                }
            }
        }
    }
}
