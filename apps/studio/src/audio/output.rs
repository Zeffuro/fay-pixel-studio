use super::layer::{ID, Visual};
use crate::held::Request;
use pixel_core::{Layer, Scene};

pub(super) fn request(visual: Visual, title: String) -> Request {
    Request {
        id: None,
        scene: Scene {
            name: title,
            layers: vec![Layer::new(ID, serde_json::to_value(visual).unwrap())],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{capture::Feed, layer};
    use crate::held::Held;
    use pixel_core::{PanelProgram, Registry};
    use pixel_outputs::{ClipOutput, WireFrame};
    use pixel_show::playback::Playback;
    use pixel_show::{Project, playback::SlotPlan};
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };

    #[derive(Debug, PartialEq)]
    enum Command {
        Frame,
        Transition,
        Rhythm(u8),
        Recall(Vec<u8>),
    }

    struct Panel {
        commands: mpsc::Sender<Command>,
        fail_program: bool,
    }

    impl pixel_outputs::Output for Panel {
        fn send_transition(
            &mut self,
            previous: &WireFrame,
            next: &WireFrame,
        ) -> Result<(), String> {
            assert_ne!(previous.pixels, next.pixels);
            self.commands.send(Command::Transition).unwrap();
            Ok(())
        }

        fn send(&mut self, _: &WireFrame) -> Result<(), String> {
            self.commands.send(Command::Frame).unwrap();
            Ok(())
        }
    }

    impl ClipOutput for Panel {
        fn play_slots(&mut self, slots: &[u8]) -> Result<(), String> {
            self.commands.send(Command::Recall(slots.to_vec())).unwrap();
            Ok(())
        }

        fn send_clip(&mut self, _: &[(WireFrame, u16)]) -> Result<(), String> {
            Err("Unexpected clip".into())
        }

        fn supports_program(&self, program: &PanelProgram) -> bool {
            matches!(program, PanelProgram::Rhythm { .. })
        }

        fn send_program(&mut self, program: &PanelProgram) -> Result<(), String> {
            let PanelProgram::Rhythm { style, .. } = program else {
                unreachable!()
            };
            self.commands.send(Command::Rhythm(*style)).unwrap();
            if self.fail_program {
                return Err("Missing ACK".into());
            }
            Ok(())
        }
    }

    #[test]
    fn smooth_eq_requires_a_single_untransformed_studio_layer() -> anyhow::Result<()> {
        let mut registry = Registry::default();
        layer::register(&mut registry, Feed::default())?;
        let mut scene = request(Visual::default(), "EQ".into()).scene;
        let smooth = |scene: &Scene| scene.prepare(&registry, (64, 16)).unwrap().smooth_frames();
        scene.layers[0]
            .settings
            .as_object_mut()
            .unwrap()
            .remove("smooth");
        assert!(!smooth(&scene));
        scene.layers[0].settings["smooth"] = true.into();
        assert!(smooth(&scene));
        scene.layers[0].settings["native"] = true.into();
        assert!(!smooth(&scene));
        scene.layers[0].settings["native"] = false.into();
        scene.layers[0].origin[0] = 1;
        assert!(!smooth(&scene));
        scene.layers[0].origin[0] = 0;
        scene.layers.push(scene.layers[0].clone());
        assert!(!smooth(&scene));
        Ok(())
    }

    #[test]
    fn live_eq_blends_only_after_first_frame_in_each_playback_path() -> anyhow::Result<()> {
        for path in ["timed", "manual", "stream"] {
            let mut registry = Registry::default();
            let feed = Feed::default();
            layer::register(&mut registry, feed.clone())?;
            let scene = request(
                Visual {
                    smooth: true,
                    ..Visual::default()
                },
                "EQ".into(),
            )
            .scene;
            let mut project = Project::default();
            project.add_scene(scene.clone(), 15000);
            let mut player = Playback::new(Arc::new(registry));
            let (commands, rx) = mpsc::channel();
            let panel = Box::new(Panel {
                commands,
                fail_program: false,
            });
            let mut held = None;
            match path {
                "timed" => player.play_clips(project, panel)?,
                "manual" => held = Some(player.play_scene_clips(project, scene.clone(), panel)?),
                _ => player.play(project, vec![panel])?,
            }
            let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(next(), Command::Frame, "{path}");
            feed.set_test_level(1.);
            assert_eq!(next(), Command::Transition, "{path}");
            if let Some(held) = &mut held {
                let mut replacement = scene;
                replacement.layers[0].settings["palette"] = "solid".into();
                held.update(replacement);
                assert_eq!(next(), Command::Frame);
            }
            player.shutdown(true);
            assert!(player.status().error.is_none());
            assert_eq!(player.status().slot_writes, 0);
        }
        Ok(())
    }

    fn playing(fail_program: bool) -> anyhow::Result<(Playback, mpsc::Receiver<Command>)> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        layer::register(&mut registry, Feed::default())?;
        let mut project = Project::default();
        project.add_scene(
            Scene {
                name: "Original".into(),
                layers: vec![Layer::new(
                    "solid",
                    registry.get("solid").unwrap().defaults.clone(),
                )],
            },
            5000,
        );
        project.playlist_mut().looped = true;
        let (commands, rx) = mpsc::channel();
        let player = Playback::new(Arc::new(registry));
        player.play_slots(
            project,
            Box::new(Panel {
                commands,
                fail_program,
            }),
            SlotPlan::recall(vec![6]),
        )?;
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3))?,
            Command::Recall(vec![6])
        );
        Ok((player, rx))
    }

    #[test]
    fn held_scene_follows_rhythm_edits_without_switching_or_applying_drafts() -> anyhow::Result<()>
    {
        let (mut player, rx) = playing(false)?;
        let mut doc = Project::default();
        let mut req = request(
            Visual {
                native: true,
                style: 2,
                ..Visual::default()
            },
            "EQ".into(),
        );
        let id = doc.insert_scene(req.scene.clone());
        req.id = Some(id.clone());
        let mut output = Held::default();
        assert!(output.show(&player, player.status().playback_id, req));
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(next(), Command::Rhythm(2));
        let edit = &mut doc.scenes.get_mut(&id).unwrap().layers[0];
        edit.origin = [1, 0];
        edit.settings["style"] = 4.into();
        output.sync_rhythm(&doc);
        assert_eq!(next(), Command::Rhythm(4));
        output.sync_rhythm(&doc);
        let settings = &mut doc.scenes.get_mut(&id).unwrap().layers[0].settings;
        settings["native"] = false.into();
        output.sync_rhythm(&doc);
        assert_eq!(next(), Command::Frame);
        doc.scenes.get_mut(&id).unwrap().layers[0].settings["smooth"] = true.into();
        output.sync_rhythm(&doc);
        assert_eq!(next(), Command::Frame);
        doc.scenes.get_mut(&id).unwrap().layers[0]
            .settings
            .as_object_mut()
            .unwrap()
            .remove("smooth");
        output.sync_rhythm(&doc);
        assert_eq!(next(), Command::Frame);
        output.stop();
        assert_eq!(next(), Command::Recall(vec![6]));
        player.shutdown(true);
        Ok(())
    }

    #[test]
    fn returning_from_held_eq_recalls_the_current_slot_without_a_partial_upload()
    -> anyhow::Result<()> {
        let (mut player, rx) = playing(false)?;
        let mut output = Held::default();
        let native = Visual {
            native: true,
            style: 2,
            ..Visual::default()
        };
        let id = player.status().playback_id;
        std::thread::sleep(Duration::from_millis(120));
        assert!(output.show(&player, id, request(native, "EQ".into())));
        assert_eq!(rx.recv_timeout(Duration::from_secs(3))?, Command::Rhythm(2));
        output.stop();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(3))?,
            Command::Recall(vec![6])
        );
        player.shutdown(true);
        assert!(player.status().error.is_none());
        Ok(())
    }

    #[test]
    fn failed_eq_command_clears_the_panel_without_restarting_slots() -> anyhow::Result<()> {
        let (mut player, rx) = playing(true)?;
        let mut output = Held::default();
        let native = Visual {
            native: true,
            style: 2,
            ..Visual::default()
        };
        assert!(output.show(
            &player,
            player.status().playback_id,
            request(native, "EQ".into())
        ));
        assert_eq!(rx.recv_timeout(Duration::from_secs(3))?, Command::Rhythm(2));
        player.shutdown(true);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), vec![Command::Frame]);
        assert!(!output.active());
        assert!(player.status().error.unwrap().contains("Missing ACK"));
        Ok(())
    }

    #[test]
    fn eq_changes_live_and_quit_restores_the_confirmed_loop() -> anyhow::Result<()> {
        let (mut player, rx) = playing(false)?;
        let mut output = Held::default();
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let id = player.status().playback_id;
        let native = Visual {
            native: true,
            style: 2,
            ..Visual::default()
        };
        assert!(output.show(&player, id, request(native, "EQ".into())));
        assert_eq!(next(), Command::Rhythm(2));
        assert!(output.show(&player, id, request(native, "EQ".into())));
        assert!(output.show(
            &player,
            id,
            request(Visual { style: 4, ..native }, "EQ".into())
        ));
        assert_eq!(next(), Command::Rhythm(4));
        assert!(output.show(&player, id, request(Visual::default(), "EQ".into())));
        assert_eq!(next(), Command::Frame);
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(180)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        assert!(player.status().live_frames);
        assert!(output.show(
            &player,
            id,
            request(
                Visual {
                    mode: layer::Mode::Mirror,
                    ..Visual::default()
                },
                "EQ".into()
            )
        ));
        assert_eq!(next(), Command::Frame);
        assert!(output.active());
        player.shutdown(true);
        assert!(!output.active());
        output.stop();
        let remaining = rx.try_iter().collect::<Vec<_>>();
        assert_eq!(remaining.last(), Some(&Command::Recall(vec![6])));
        assert_eq!(player.status().slot_writes, 0);
        assert!(player.status().error.is_none());
        Ok(())
    }
}
