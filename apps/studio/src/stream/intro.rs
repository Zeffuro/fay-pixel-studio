use super::{Alerts, I18n, Interrupt, Rule, route};
use eframe::egui::{self, Ui};
use pixel_core::{Layer, Scene};
use pixel_show::Project;
use pixel_timeline::AlertPolicy;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) enum Intro {
    #[default]
    None,
    Scene(Scene),
    Image {
        path: String,
        fit: String,
        repeat: bool,
    },
    Playlist {
        name: String,
        clips: Vec<(Scene, u64)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IntroTarget {
    key: String,
    previous: Intro,
}

impl Alerts {
    pub(crate) fn intro_checks(&self, sources: &pixel_show::schedule::Sources) -> Vec<IntroCheck> {
        let mut checks = Vec::new();
        for source in super::window::PROVIDERS {
            if source == pixel_stream::Provider::Chat {
                continue;
            }
            for &kind in super::rules::kinds(source) {
                let Some(rule) = self.rules.get(&route(source, kind)).filter(|r| r.enabled) else {
                    continue;
                };
                let scenes = match &rule.opening {
                    Intro::None => vec![],
                    Intro::Image { path, .. } => vec![Project::media_scene(path.as_ref())],
                    Intro::Scene(scene) => vec![scene.clone()],
                    Intro::Playlist { clips, .. } => clips.iter().map(|(s, _)| s.clone()).collect(),
                };
                let sample = pixel_stream::sample(source, kind);
                checks.push(IntroCheck {
                    provider: super::provider(source),
                    kind: super::key(kind),
                    allowed: super::allowed(sources, source),
                    valid: super::template::format_alert(&rule.template, &sample)
                        .is_ok_and(|f| !f.text.trim().is_empty()),
                    scenes,
                });
            }
        }
        checks
    }

    pub(crate) fn intro_target(&self) -> IntroTarget {
        let key = route(self.source, self.kind);
        IntroTarget {
            previous: self.rules[&key].opening.clone(),
            key,
        }
    }

    pub(crate) fn accepts_intro(&self, target: &IntroTarget) -> bool {
        route(self.source, self.kind) == target.key
            && self
                .rules
                .get(&target.key)
                .is_some_and(|rule| rule.opening == target.previous)
    }

    pub(crate) fn install_intro(&mut self, target: &IntroTarget, scene: Scene) {
        if self.accepts_intro(target)
            && let Some(rule) = self.rules.get_mut(&target.key)
        {
            rule.opening = Intro::Scene(scene);
        }
    }
}

pub(crate) struct IntroCheck {
    pub provider: &'static str,
    pub kind: &'static str,
    pub allowed: bool,
    pub valid: bool,
    pub scenes: Vec<Scene>,
}

enum Choice {
    Selected,
    CopyFailed,
    Video(PathBuf),
}

impl Intro {
    fn copy(doc: &Project, name: &str) -> Option<Self> {
        let sequence = pixel_timeline::compile_once(&doc.playlists, name).ok()?;
        // The text after the intro needs the eighth interrupt slot.
        if !(1..=7).contains(&sequence.items().len()) {
            return None;
        }
        let mut budget = 256 * 1024usize;
        let mut clips = Vec::new();
        for cue in sequence.items() {
            let scene = doc.resolved_scene(&cue.scene_id).ok()?;
            if !(10..=10_000).contains(&cue.duration_ms) {
                return None;
            }
            budget = budget.checked_sub(ron::to_string(&scene).ok()?.len())?;
            clips.push((scene.into_owned(), cue.duration_ms));
        }
        Some(Self::Playlist {
            name: name.into(),
            clips,
        })
    }

    fn name(&self, lang: &I18n) -> String {
        match self {
            Self::None => lang.t("stream-none"),
            Self::Scene(scene) => scene.name.clone(),
            Self::Image { path, .. } => file_name(path).to_owned(),
            Self::Playlist { name, clips } => format!("{name} · {}", clips.len()),
        }
    }

    fn media(&self) -> bool {
        match self {
            Self::Image { .. } => true,
            Self::Scene(scene) => crate::media::is_intro(scene),
            _ => false,
        }
    }

    fn choose(&mut self, ui: &mut Ui, lang: &I18n, doc: &Project) -> Option<Choice> {
        let t = |k| lang.t(k);
        let mut choice = None;
        let mut browse = false;
        egui::ComboBox::from_id_salt("intro")
            .width(165.)
            .truncate()
            .selected_text(self.name(lang))
            .show_ui(ui, |ui| {
                if ui
                    .selectable_value(self, Self::None, t("stream-none"))
                    .clicked()
                {
                    choice = Some(Choice::Selected);
                }
                browse = ui
                    .selectable_label(self.media(), t("stream-intro-media"))
                    .clicked();
                ui.separator();
                ui.weak(t("live-copy-playlist"));
                for name in doc.playlists.keys() {
                    let selected =
                        matches!(self, Self::Playlist { name: saved, .. } if saved == name);
                    if ui.selectable_label(selected, name).clicked() {
                        if let Some(copy) = Self::copy(doc, name) {
                            *self = copy;
                            choice = Some(Choice::Selected);
                        } else {
                            choice = Some(Choice::CopyFailed);
                        }
                    }
                }
                ui.separator();
                ui.weak(t("live-copy-scene"));
                for id in doc.scene_ids() {
                    let Ok(scene) = doc.resolved_scene(id) else {
                        continue;
                    };
                    let selected = matches!(self, Self::Scene(s) if s == scene.as_ref());
                    if ui.selectable_label(selected, &scene.name).clicked() {
                        if ron::to_string(&scene).is_ok_and(|s| s.len() <= 256 * 1024) {
                            *self = Self::Scene(scene.into_owned());
                            choice = Some(Choice::Selected);
                        } else {
                            choice = Some(Choice::CopyFailed);
                        }
                    }
                }
            });
        if browse
            && let Some(file) = rfd::FileDialog::new()
                .add_filter(
                    t("stream-intro-media"),
                    &[crate::drops::IMAGES, crate::video::VIDEOS].concat(),
                )
                .add_filter(t("images"), crate::drops::IMAGES)
                .add_filter(t("video-files"), crate::video::VIDEOS)
                .pick_file()
        {
            if crate::video::is_video(&file) {
                return Some(Choice::Video(file));
            }
            choice = Some(Choice::Selected);
            *self = Self::Image {
                path: file.to_string_lossy().into_owned(),
                fit: "fit".into(),
                repeat: false,
            };
        }
        choice
    }
}

fn file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
}

impl Rule {
    pub(crate) fn sequence(&self, alert: Interrupt) -> Vec<Interrupt> {
        let duration_ms = self.intro_ms.clamp(100, 10_000);
        let single = |mut scene: Scene| {
            crate::media::set_intro_trim(&mut scene, self.trim_intro);
            vec![Interrupt {
                scene,
                duration_ms,
                slot: None,
            }]
        };
        let mut batch = match &self.opening {
            Intro::None => vec![],
            Intro::Scene(scene) => single(scene.clone()),
            Intro::Image { path, fit, repeat } => single(Scene {
                name: file_name(path).to_owned(),
                layers: vec![Layer::new(
                    "media",
                    json!({"path": path, "fit": fit, "repeat": repeat}),
                )],
            }),
            Intro::Playlist { clips, .. } => clips
                .iter()
                .map(|(scene, ms)| Interrupt {
                    scene: scene.clone(),
                    duration_ms: *ms,
                    slot: None,
                })
                .collect(),
        };
        batch.push(alert);
        batch
    }

    pub(super) fn routing(&mut self, ui: &mut Ui, lang: &I18n, doc: &Project) -> Option<PathBuf> {
        let t = |key| lang.t(key);
        let policy = |value| {
            t(match value {
                AlertPolicy::Interrupt => "stream-interrupt",
                AlertPolicy::WaitForCue => "stream-boundary",
                AlertPolicy::IgnoreDuringPlayback => "stream-idle",
            })
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(t("stream-policy"));
            egui::ComboBox::from_id_salt("policy")
                .selected_text(policy(self.policy))
                .width(180.)
                .show_ui(ui, |ui| {
                    for p in [
                        AlertPolicy::Interrupt,
                        AlertPolicy::WaitForCue,
                        AlertPolicy::IgnoreDuringPlayback,
                    ] {
                        ui.selectable_value(&mut self.policy, p, policy(p));
                    }
                });
        });
        if self.policy == AlertPolicy::IgnoreDuringPlayback {
            ui.weak(t("stream-idle-hint"));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(t("stream-expire"));
            ui.add(
                egui::DragValue::new(&mut self.expiry)
                    .range(0..=3600)
                    .suffix(" s"),
            );
            ui.checkbox(&mut self.hold_during_match, t("stream-hold"));
        });
        ui.weak(t("stream-expire-hint"));
        let id = ui.id().with("copy-failed");
        let mut video = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(t("stream-intro"));
            if let Some(choice) = self.opening.choose(ui, lang, doc) {
                ui.data_mut(|d| d.insert_temp(id, matches!(choice, Choice::CopyFailed)));
                if let Choice::Video(path) = choice {
                    video = Some(path);
                }
            }
            if matches!(self.opening, Intro::Scene(_) | Intro::Image { .. }) {
                let mut seconds = self.intro_ms as f64 / 1000.;
                if ui
                    .add(
                        egui::DragValue::new(&mut seconds)
                            .range(0.1..=10.)
                            .speed(0.1)
                            .suffix(" s"),
                    )
                    .changed()
                {
                    self.intro_ms = (seconds * 1000.).round() as u64;
                }
            }
        });
        if ui.data(|d| d.get_temp::<bool>(id)).unwrap_or_default() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, t("stream-copy-error"));
                if ui.small_button("×").clicked() {
                    ui.data_mut(|d| d.remove::<bool>(id));
                }
            });
        }
        if let Intro::Image { path, fit, repeat } = &mut self.opening {
            ui.horizontal_wrapped(|ui| {
                ui.weak(t("media-linked")).on_hover_text(path.as_str());
                for (value, label) in [
                    ("fit", "sources-fit"),
                    ("cover", "sources-cover"),
                    ("stretch", "sources-stretch"),
                ] {
                    ui.selectable_value(fit, value.to_owned(), t(label));
                }
                ui.checkbox(repeat, t("sources-repeat"));
            });
        }
        if self.opening.media() {
            ui.checkbox(&mut self.trim_intro, t("stream-trim-intro"));
        }
        video
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::{Alerts, Rules};
    use pixel_timeline::{Cue, Playlist, Target};

    fn message() -> Interrupt {
        Interrupt {
            scene: Scene {
                name: "message".into(),
                layers: vec![],
            },
            duration_ms: 4100,
            slot: None,
        }
    }

    #[test]
    fn stale_video_result_cannot_replace_another_provider_or_edited_intro() {
        let mut alerts = Alerts::new(
            [
                ("Twitch.chat".into(), Rule::default()),
                ("YouTube.chat".into(), Rule::default()),
            ]
            .into(),
        );
        let target = alerts.intro_target();
        assert!(alerts.accepts_intro(&target));
        alerts.source = pixel_stream::Provider::YouTube;
        assert!(!alerts.accepts_intro(&target));
        alerts.install_intro(&target, message().scene);
        assert!(
            alerts
                .rules
                .values()
                .all(|rule| rule.opening == Intro::None)
        );
        alerts.source = pixel_stream::Provider::Twitch;
        let selected = Intro::Image {
            path: "other.gif".into(),
            fit: "fit".into(),
            repeat: false,
        };
        alerts.rules.get_mut("Twitch.chat").unwrap().opening = selected.clone();
        alerts.install_intro(&target, message().scene);
        assert_eq!(alerts.rules["Twitch.chat"].opening, selected);
        alerts.rules.remove("Twitch.chat");
        assert!(!alerts.accepts_intro(&target));
    }

    #[test]
    fn trim_is_opt_in_for_existing_animations_and_only_affects_intro_playback() -> anyhow::Result<()>
    {
        use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("intro.gif");
        let mut encoder = GifEncoder::new(std::fs::File::create_new(&path)?);
        for color in [[0, 0, 0, 255], [0, 250, 0, 255]] {
            let buffer = RgbaImage::from_pixel(1, 1, Rgba(color));
            encoder.encode_frame(Frame::from_parts(
                buffer,
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            ))?;
        }
        drop(encoder);
        let original = std::fs::read(&path)?;
        let mut rule: Rule = ron::from_str(&format!(
            r#"(opening:Image(path:{:?},fit:"fit",repeat:false),intro_ms:1400)"#,
            path.to_str().unwrap()
        ))?;
        assert!(!rule.trim_intro);
        let mut registry = pixel_core::Registry::default();
        pixel_sources::register(&mut registry)?;
        for (trim, expected) in [(false, [0; 3]), (true, [0, 250, 0])] {
            rule.trim_intro = trim;
            let saved: Rule = ron::from_str(&ron::to_string(&rule)?)?;
            let mut alert = message();
            alert.scene = Project::media_scene(&path);
            let sequence = saved.sequence(alert);
            assert_eq!(sequence[0].duration_ms, 1400);
            assert_eq!(sequence[1].scene, Project::media_scene(&path));
            let mut canvas = pixel_core::Canvas::default();
            let prepared = sequence[0].scene.prepare(&registry, (1, 1))?;
            prepared.render(0, &mut canvas);
            assert_eq!(canvas.rgb, [expected]);
            prepared.render(1399, &mut canvas);
            assert_eq!(canvas.rgb, [[0, 250, 0]]);
        }
        let mut copy = Project::media_scene(&path);
        copy.layers[0].settings["trim_intro"] = true.into();
        rule.opening = Intro::Scene(copy);
        rule.trim_intro = false;
        let seq = rule.sequence(message());
        assert!(seq[0].scene.layers[0].settings.get("trim_intro").is_none());
        assert_eq!(std::fs::read(path)?, original);
        Ok(())
    }

    #[test]
    fn legacy_wait_and_single_scene_migrate_once_and_keep_timing() -> anyhow::Result<()> {
        let old: Rules =
            ron::from_str(r#"{"Twitch.bits":(wait:true,intro:Some((name:"old",layers:[])))}"#)?;
        let mut state = Alerts::new(old);
        let r = state.rules.get_mut("Twitch.bits").unwrap();
        assert_eq!(r.policy, AlertPolicy::WaitForCue);
        assert_eq!(r.sequence(message())[0].duration_ms, 3000);
        r.policy = AlertPolicy::Interrupt;
        r.intro_ms = 1750;
        let restored = Alerts::new(ron::from_str(&ron::to_string(&state.rules)?)?);
        let r = &restored.rules["Twitch.bits"];
        assert_eq!(r.policy, AlertPolicy::Interrupt);
        let batch = r.sequence(message());
        assert_eq!(batch[0].scene.name, "old");
        assert_eq!(batch[0].duration_ms, 1750);
        assert_eq!(batch[1].duration_ms, 4100);
        Ok(())
    }

    #[test]
    fn capped_playlist_intro_runs_once_before_a_styled_gift_or_tip() -> anyhow::Result<()> {
        use pixel_stream::{Kind, Provider, sample};
        let mut registry = pixel_core::Registry::default();
        pixel_sources::register(&mut registry)?;
        let mut doc = Project::default();
        doc.add_scene(
            Scene {
                name: "Heart".into(),
                layers: vec![Layer::new(
                    "heart",
                    registry.get("heart").unwrap().defaults.clone(),
                )],
            },
            3000,
        );
        doc.playlist_mut().looped = true;
        doc.playlist_mut().limit_ms = 12000;
        for (service, kind, amount, template, expected) in [
            (Provider::Twitch, Kind::Gift, 5., "GIFT {amount}", "GIFT 5"),
            (
                Provider::Tipeee,
                Kind::Donation,
                10.,
                "{name} €{amount}",
                "Lee €10",
            ),
        ] {
            let mut event = sample(service, kind);
            event.name = "Lee".into();
            event.amount = amount;
            let mut rule = Rule {
                opening: Intro::copy(&doc, "Main").unwrap(),
                speed: 45,
                duration: 2,
                template: template.into(),
                ..Default::default()
            };
            rule.lettering.insert("repeat".into(), false.into());
            rule.lettering.insert("ticker".into(), true.into());
            let saved: Rule = ron::from_str(&ron::to_string(&rule)?)?;
            let batch = saved.sequence(saved.alert(&event, &registry).unwrap());
            let [opening, message] = batch.as_slice() else {
                panic!("expected exactly one intro and message")
            };
            assert_eq!(opening.scene.layers[0].kind, "heart");
            assert_eq!((opening.duration_ms, message.duration_ms), (3000, 2000));
            let text = &message.scene.layers[0].settings;
            assert_eq!(text["text"], expected);
            assert_eq!(text["speed"], 45);
            assert_eq!(text["repeat"], false);
            assert!(
                message
                    .scene
                    .prepare(&registry, (64, 16))?
                    .holds_last_frame()
            );
        }
        Ok(())
    }

    #[test]
    fn copied_nested_playlist_plays_once_with_caps_even_after_original_deletion()
    -> anyhow::Result<()> {
        let mut doc = Project::default();
        for (name, ms) in [("First", 1500), ("Second", 3000)] {
            doc.add_scene(
                Scene {
                    name: name.into(),
                    layers: vec![],
                },
                ms,
            );
        }
        let nested = |duration_ms| Cue {
            target: Target::Playlist("Main".into()),
            duration_ms,
        };
        doc.playlists.insert(
            "Intro".into(),
            Playlist {
                items: vec![nested(1900), nested(9000)],
                looped: true,
                limit_ms: 30_000,
                ..Default::default()
            },
        );
        let opening = Intro::copy(&doc, "Intro").unwrap();
        doc.scenes.clear();
        doc.playlists.clear();
        let rule = Rule {
            opening,
            ..Default::default()
        };
        let saved: Rule = ron::from_str(&ron::to_string(&rule)?)?;
        let batch = saved.sequence(message());
        assert_eq!(
            batch
                .iter()
                .map(|i| (i.scene.name.as_str(), i.duration_ms))
                .collect::<Vec<_>>(),
            [
                ("First", 1500),
                ("Second", 400),
                ("First", 1500),
                ("Second", 3000),
                ("message", 4100)
            ]
        );
        assert!(batch.iter().all(|i| i.slot.is_none()));
        Ok(())
    }

    #[test]
    fn invalid_or_oversized_intros_are_rejected_without_truncating_the_text() {
        let mut doc = Project::default();
        assert!(Intro::copy(&doc, "Main").is_none());
        let id = doc.add_scene(message().scene, 10_000);
        let cue = doc.playlist().items[0].clone();
        doc.playlist_mut().items = vec![cue.clone(); 7];
        assert!(Intro::copy(&doc, "Main").is_some());
        doc.playlist_mut().items.push(cue.clone());
        assert!(Intro::copy(&doc, "Main").is_none());
        doc.playlist_mut().items = vec![Cue {
            duration_ms: 10_001,
            ..cue.clone()
        }];
        assert!(Intro::copy(&doc, "Main").is_none());
        doc.playlist_mut().items[0].target = Target::Playlist("Main".into());
        assert!(Intro::copy(&doc, "Main").is_none());
        doc.playlist_mut().items[0] = cue;
        doc.scenes.get_mut(&id).unwrap().name = "x".repeat(256 * 1024);
        assert!(Intro::copy(&doc, "Main").is_none());
        doc.scenes.remove(&id);
        assert!(Intro::copy(&doc, "Main").is_none());
    }

    #[test]
    fn linked_intro_is_prepared_as_an_animation_with_saved_fit_and_repeat() -> anyhow::Result<()> {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../projects/north-pole/01 Winter Village.gif"
        );
        let mut registry = pixel_core::Registry::default();
        pixel_sources::register(&mut registry)?;
        let rule = Rule {
            opening: Intro::Image {
                path: path.into(),
                fit: "cover".into(),
                repeat: true,
            },
            intro_ms: 1600,
            ..Default::default()
        };
        let saved: Rule = ron::from_str(&ron::to_string(&rule)?)?;
        let batch = saved.sequence(message());
        assert_eq!(batch[0].scene.layers[0].settings["fit"], "cover");
        assert_eq!(batch[0].duration_ms, 1600);
        assert!(
            batch[0]
                .scene
                .prepare(&registry, (32, 32))?
                .loop_duration_ms()
                .is_some()
        );
        assert_eq!(batch[1].scene.name, "message");
        Ok(())
    }
}
