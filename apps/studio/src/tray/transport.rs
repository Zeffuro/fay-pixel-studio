use super::Action;
use crate::{Editor, Project, held::Request};
use pixel_outputs::Panel;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Menu {
    pub manual: bool,
    pub timed: bool,
    pub can_manual: bool,
    pub can_timed: bool,
    pub can_stop: bool,
    pub can_blank: bool,
    pub can_resume: bool,
    pub blanked: bool,
    pub scenes: Vec<Entry>,
    pub playlists: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry {
    pub id: String,
    pub label: String,
    pub active: bool,
    pub enabled: bool,
}

impl Menu {
    pub(super) fn new(e: &Editor) -> Self {
        let s = &e.snapshot;
        let manual = e.held.active();
        let ready = !e.busy() && !e.closing && e.pending.is_none() && !e.profiles.editing();
        let switch = ready
            && !s.blanked
            && !s.paused
            && s.schedule_pending == 0
            && (!s.playing || manual || s.duration_ms != 0);
        let playing = s.playing && !e.connecting();
        let mut menu = Self {
            manual,
            timed: playing && !manual && !s.schedule_standalone && s.duration_ms != 0,
            can_manual: switch && !e.doc.scenes.is_empty(),
            can_timed: switch
                && ((playing && !e.held.standalone()) || !e.doc.playlist().items.is_empty()),
            can_stop: !e.closing && !e.devices.setup_open() && (s.playing || e.connecting()),
            can_blank: ready && playing && !s.blanked,
            can_resume: ready
                && if playing {
                    s.blanked || s.paused
                } else {
                    e.stopped.as_ref().is_some_and(|stop| stop.valid(e))
                },
            blanked: s.blanked,
            ..Default::default()
        };
        let list = if menu.timed {
            e.running.playlist_name(&e.doc)
        } else {
            None
        };
        menu.targets(&e.doc, e.held.scene_id(), list, switch);
        menu
    }

    fn targets(&mut self, doc: &Project, scene: Option<&str>, list: Option<&str>, enabled: bool) {
        let mut counts = HashMap::new();
        for item in doc.scenes.values() {
            *counts.entry(&item.name).or_insert(0) += 1;
        }
        self.scenes = doc
            .scene_ids()
            .into_iter()
            .map(|id| {
                let name = &doc.scenes[id].name;
                let label = if name.trim().is_empty() {
                    id.to_owned()
                } else if counts[name] > 1 {
                    format!("{name} ({id})")
                } else {
                    name.clone()
                };
                Entry {
                    id: id.into(),
                    label: label.replace(char::is_control, " "),
                    active: scene == Some(id),
                    enabled,
                }
            })
            .collect();
        self.playlists = doc
            .playlists
            .iter()
            .map(|(name, playlist)| Entry {
                id: name.clone(),
                label: name.replace(char::is_control, " "),
                active: list == Some(name),
                enabled: enabled && !playlist.items.is_empty(),
            })
            .collect();
    }

    fn allows(&self, action: &Action) -> bool {
        match action {
            Action::Stop => self.can_stop,
            Action::Blank => self.can_blank,
            Action::Resume => self.can_resume,
            Action::Manual => self.can_manual,
            Action::Timed => self.can_timed,
            Action::Scene(id) => self.scenes.iter().any(|e| e.enabled && e.id == *id),
            Action::Playlist(id) => self.playlists.iter().any(|e| e.enabled && e.id == *id),
            Action::Show | Action::Quit => false,
        }
    }
}

pub(crate) struct Stopped {
    playback: u64,
    panels: Option<Vec<Panel>>,
    target: Target,
}

enum Target {
    Scene(Request),
    Playlist { name: String, temporary: bool },
    Rotation,
}

impl Stopped {
    fn capture(e: &Editor) -> Option<Self> {
        let s = &e.snapshot;
        if !s.playing || e.connecting() || e.held.drawing() {
            return None;
        }
        let target = if let Some(request) = e.held.request() {
            Target::Scene(request.clone())
        } else if s.schedule_standalone || s.duration_ms == 0 {
            return None;
        } else if e.running.rotation {
            Target::Rotation
        } else {
            Target::Playlist {
                name: e.running.playlist_name(&e.doc)?.to_owned(),
                temporary: e.running.temporary,
            }
        };
        Some(Self {
            playback: s.playback_id,
            panels: e.devices.live.then(|| e.doc.panels.clone()),
            target,
        })
    }

    fn valid(&self, e: &Editor) -> bool {
        self.playback == e.snapshot.playback_id
            && self
                .panels
                .as_ref()
                .is_none_or(|saved| *saved == e.doc.panels && e.has_display())
            && match &self.target {
                Target::Scene(r) => r.id.as_ref().is_none_or(|id| e.doc.scenes.contains_key(id)),
                Target::Playlist { name, .. } => e.running.playlist_name(&e.doc) == Some(name),
                Target::Rotation => !e.doc.schedule.base.is_empty(),
            }
    }
}

impl Editor {
    pub(crate) fn stop_playback(&mut self) {
        self.stopped = Stopped::capture(self);
        self.scheduler.stop_waiting();
        self.stream.cancel_pending_output();
        if self.connecting() {
            self.devices.cancel();
        }
        self.player.stop();
    }

    pub(crate) fn blank_display(&mut self) {
        self.scheduler.stop_waiting();
        self.stream.cancel_pending_output();
        self.player.blank();
    }

    fn resume_output(&mut self) {
        if self.snapshot.playing {
            self.player.resume();
        } else if let Some(stop) = self.stopped.take().filter(|s| s.valid(self)) {
            match stop.target {
                Target::Scene(mut request) => {
                    if let Some(id) = &request.id {
                        request.scene = self.doc.scenes[id].clone();
                    }
                    self.present_on(request, stop.panels.is_some());
                }
                Target::Playlist { name, temporary } => {
                    self.tray_playlist(name, stop.panels.is_some(), temporary)
                }
                Target::Rotation => {
                    self.start_rotation_on(stop.panels.is_some());
                }
            }
        }
    }

    fn tray_playlist(&mut self, name: String, display: bool, temporary: bool) {
        if !temporary && name == self.doc.selected {
            if display {
                self.request_playlist();
            } else {
                self.start(false);
            }
            return;
        }
        let mut project = self.doc.clone();
        project.selected = name;
        if display {
            self.play_temporary(project);
        } else {
            self.preview_program(project);
        }
    }

    pub(super) fn tray_action(&mut self, action: Action) {
        if matches!(action, Action::Show | Action::Quit) || !Menu::new(self).allows(&action) {
            return;
        }
        match action {
            Action::Stop => self.stop_playback(),
            Action::Blank => self.blank_display(),
            Action::Resume => self.resume_output(),
            Action::Manual if !self.held.active() => {
                self.show_scenes();
                self.show_selected();
            }
            Action::Timed if self.held.active() => self.return_to_playlist(),
            Action::Timed if !self.snapshot.playing => {
                self.tray_playlist(self.doc.selected.clone(), self.has_display(), false)
            }
            Action::Scene(id) => {
                self.select_library(id);
                self.show_selected();
            }
            Action::Playlist(name) => {
                let display = if self.snapshot.playing {
                    self.devices.live
                } else {
                    self.has_display()
                };
                self.tray_playlist(name, display, true);
            }
            _ => {}
        }
    }
}

#[test]
fn temporary_cue_is_not_a_saved_playlist_even_with_the_same_name() {
    use crate::preview::Timeline;
    let mut doc = Project::default();
    for name in ["Rain", "Clouds"] {
        doc.add_scene(
            pixel_core::Scene {
                name: name.into(),
                layers: vec![],
            },
            2000,
        );
    }
    let mut single = doc.clone();
    single.playlist_mut().items.pop();
    assert_eq!(Timeline::new(&single).playlist_name(&doc), None);
    let run = Timeline::new(&doc);
    doc.playlists.insert("Other".into(), Default::default());
    doc.selected = "Other".into();
    assert_eq!(run.playlist_name(&doc), Some("Main"));
    doc.playlists.remove("Main");
    assert_eq!(run.playlist_name(&doc), None);
}

#[test]
fn menu_preserves_scene_order_and_checks_the_running_playlist() {
    let mut doc = Project::default();
    let scene = pixel_core::Scene {
        name: "A & B\t".into(),
        layers: vec![],
    };
    let first = doc.add_scene(scene.clone(), 1000);
    let second = doc.insert_scene(scene);
    doc.scene_order = vec![second.clone(), first.clone()];
    doc.playlists.insert("Other".into(), doc.playlist().clone());
    doc.playlists.insert("Empty".into(), Default::default());
    let mut menu = Menu::default();
    menu.targets(&doc, Some(&second), Some("Other"), true);
    assert_eq!(menu.scenes[0].id, second);
    assert!(menu.scenes[0].active);
    assert_ne!(menu.scenes[0].label, menu.scenes[1].label);
    assert!(!menu.scenes[0].label.contains('\t'));
    assert!(menu.allows(&Action::Scene(first)));
    assert!(!menu.allows(&Action::Scene("deleted".into())));
    assert!(menu.allows(&Action::Playlist("Other".into())));
    assert!(!menu.allows(&Action::Playlist("Empty".into())));
    assert_eq!(
        menu.playlists.iter().find(|row| row.active).unwrap().id,
        "Other"
    );
    menu.targets(&doc, None, None, false);
    assert!(!menu.allows(&Action::Scene(second)));
    assert!(!menu.allows(&Action::Playlist("Other".into())));
}
